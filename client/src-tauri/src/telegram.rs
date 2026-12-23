//! Alerts to the user's own Telegram bot. The token stays in this process and in a file only
//! the user can read; it is part of every request URL, so URLs are never logged or returned.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use desk_model::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::dto::TelegramStatus;
use crate::files;

const FILE: &str = "telegram.json";
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Bot {
    token: String,
    chat_id: i64,
    chat: String,
    /// The chat may send commands (`telegram_commands.rs`).
    #[serde(default)]
    commands: bool,
    /// Telegram's id of the next update; everything before it was handled.
    #[serde(default)]
    next_update: i64,
}

impl Bot {
    pub fn chat_id(&self) -> i64 {
        self.chat_id
    }
}

pub struct Telegram {
    path: PathBuf,
    bot: Mutex<Option<Bot>>,
    problem: Mutex<Option<String>>,
}

fn reject(message: impl Into<String>) -> Error {
    Error::Rejected {
        code: "telegram".into(),
        message: message.into(),
    }
}

/// "123456:ABC-def_…": anything else would change the request URL.
fn is_token(t: &str) -> bool {
    t.split_once(':').is_some_and(|(id, key)| {
        !id.is_empty()
            && id.bytes().all(|b| b.is_ascii_digit())
            && key.len() >= 20
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })
}

/// Newest private chat in a getUpdates answer: (id, name).
fn latest_chat(updates: &Value) -> Option<(i64, String)> {
    updates.as_array()?.iter().rev().find_map(|u| {
        let chat = &u["message"]["chat"];
        if chat["type"] != "private" {
            return None;
        }
        let name = match chat["username"].as_str() {
            Some(u) => format!("@{u}"),
            None => chat["first_name"].as_str().unwrap_or("your chat").into(),
        };
        Some((chat["id"].as_i64()?, name))
    })
}

async fn call(token: &str, method: &str, body: Value) -> Result<Value> {
    call_within(TIMEOUT, token, method, body).await
}

async fn call_within(timeout: Duration, token: &str, method: &str, body: Value) -> Result<Value> {
    // without_url: reqwest puts the URL, token included, in its errors.
    let net = |e: reqwest::Error| Error::Network(format!("telegram: {}", e.without_url()));
    let http = reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(net)?;
    let res = http
        .post(format!("https://api.telegram.org/bot{token}/{method}"))
        .json(&body)
        .send()
        .await
        .map_err(net)?;
    let mut v: Value = res.json().await.map_err(net)?;
    if v["ok"] == true {
        return Ok(v["result"].take());
    }
    let why = v["description"].as_str().unwrap_or("no reason given");
    Err(reject(format!("Telegram refused: {why}")))
}

impl Telegram {
    pub fn new(dir: &Path) -> Self {
        let path = dir.join(FILE);
        let bot = std::fs::read(&path)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok());
        Self {
            path,
            bot: Mutex::new(bot),
            problem: Mutex::default(),
        }
    }

    fn bot(&self) -> Option<Bot> {
        self.bot.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn status(&self) -> TelegramStatus {
        TelegramStatus {
            commands: self.bot().is_some_and(|b| b.commands),
            chat: self.bot().map(|b| b.chat),
            problem: (self.problem.lock().unwrap_or_else(|e| e.into_inner())).clone(),
        }
    }

    pub fn set_commands(&self, on: bool) -> Result<TelegramStatus> {
        self.change(|b| b.commands = on)?;
        self.set_problem(None);
        Ok(self.status())
    }

    /// Changes the connected bot, on disk first.
    fn change(&self, f: impl FnOnce(&mut Bot)) -> Result<()> {
        let mut cur = self.bot.lock().unwrap_or_else(|e| e.into_inner());
        let Some(mut bot) = cur.clone() else {
            return Err(reject("connect your bot first"));
        };
        f(&mut bot);
        self.save(&bot)
            .map_err(|e| Error::Other(format!("telegram settings not saved: {e}")))?;
        *cur = Some(bot);
        Ok(())
    }

    /// The bot, when its chat may send commands.
    pub(crate) fn listening(&self) -> Option<Bot> {
        self.bot().filter(|b| b.commands)
    }

    pub(crate) fn set_problem(&self, why: Option<String>) {
        *self.problem.lock().unwrap_or_else(|e| e.into_inner()) = why;
    }

    /// New updates, waiting up to `secs` for one. `last_only`: just the newest, which makes
    /// Telegram drop all before it.
    pub(crate) async fn updates(
        &self,
        bot: &Bot,
        last_only: bool,
        secs: u64,
    ) -> Result<Vec<Value>> {
        let body = json!({
            "offset": if last_only { -1 } else { bot.next_update },
            "timeout": secs,
            "allowed_updates": ["message", "callback_query"],
        });
        let within = TIMEOUT + Duration::from_secs(secs);
        let all = call_within(within, &bot.token, "getUpdates", body).await?;
        Ok(all.as_array().cloned().unwrap_or_default())
    }

    /// Notes the update as handled, on disk. False: it was before, or commands were switched off
    /// or the bot changed meanwhile.
    pub(crate) fn take(&self, bot: &Bot, update: &Value) -> Result<bool> {
        let id = (update["update_id"].as_i64()).ok_or_else(|| reject("an update without an id"))?;
        let is_on = self
            .listening()
            .is_some_and(|b| b.token == bot.token && id >= b.next_update);
        if is_on {
            self.change(|b| b.next_update = id + 1)?;
        }
        Ok(is_on)
    }

    pub(crate) async fn reply(&self, bot: &Bot, text: &str, button: Option<&str>) -> Result<()> {
        let mut body = message(bot, text);
        if let Some(code) = button {
            let yes = json!({ "text": "Yes, do it", "callback_data": code });
            body["reply_markup"] = json!({ "inline_keyboard": [[yes]] });
        }
        call(&bot.token, "sendMessage", body).await.map(drop)
    }

    /// Ends the button's spinner.
    pub(crate) async fn pressed(&self, bot: &Bot, id: &str) {
        let body = json!({ "callback_query_id": id, "text": "Desk is on it" });
        if let Err(e) = call(&bot.token, "answerCallbackQuery", body).await {
            tracing::debug!(error = %e, "Telegram button not answered");
        }
    }

    pub async fn connect(&self, token: &str) -> Result<TelegramStatus> {
        if !is_token(token) {
            return Err(reject("that doesn't look like a bot token"));
        }
        let updates = call(token, "getUpdates", json!({})).await?;
        let (chat_id, chat) = latest_chat(&updates)
            .ok_or_else(|| reject("open your bot in Telegram, press Start, then connect again"))?;
        let bot = Bot {
            token: token.into(),
            chat_id,
            chat,
            commands: false,
            next_update: 0,
        };
        send(&bot, "Desk is connected. Alerts will arrive here.").await?;
        self.save(&bot)
            .map_err(|e| Error::Other(format!("telegram settings not saved: {e}")))?;
        *self.bot.lock().unwrap_or_else(|e| e.into_inner()) = Some(bot);
        Ok(self.status())
    }

    pub fn disconnect(&self) -> Result<TelegramStatus> {
        files::remove(&self.path)
            .map_err(|e| Error::Other(format!("telegram settings not removed: {e}")))?;
        *self.bot.lock().unwrap_or_else(|e| e.into_inner()) = None;
        Ok(self.status())
    }

    /// No-op when not connected.
    pub async fn send(&self, text: &str) -> Result<()> {
        match self.bot() {
            Some(bot) => send(&bot, text).await,
            None => Ok(()),
        }
    }

    /// `files` creates it private, so the token is never readable by others.
    fn save(&self, bot: &Bot) -> std::io::Result<()> {
        files::save(&self.path, bot)
    }
}

/// Telegram takes 4096 characters.
fn message(bot: &Bot, text: &str) -> Value {
    let mut text = text.to_owned();
    if let Some((cut, _)) = text.char_indices().nth(3_900) {
        text.truncate(cut);
        text += "\n… more in Desk";
    }
    json!({ "chat_id": bot.chat_id, "text": text })
}

async fn send(bot: &Bot, text: &str) -> Result<()> {
    call(&bot.token, "sendMessage", message(bot, text))
        .await
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_shape_is_checked() {
        assert!(is_token("123456:AAbbCCddEEffGGhhIIjj-_12"));
        for bad in [
            "",
            "123456",
            "abc:AAbbCCddEEffGGhhIIjj",
            "1:AAbbCCddEEffGGhhIIjj/../x",
        ] {
            assert!(!is_token(bad), "{bad}");
        }
    }

    #[test]
    fn picks_the_newest_private_chat() {
        let u = json!([
            {"message": {"chat": {"id": 1, "type": "private", "first_name": "A"}}},
            {"message": {"chat": {"id": 2, "type": "private", "username": "me"}}},
            {"message": {"chat": {"id": -3, "type": "group"}}},
        ]);
        assert_eq!(latest_chat(&u), Some((2, "@me".into())));
        assert_eq!(latest_chat(&json!([])), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_token_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("desk-telegram-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let t = Telegram::new(&dir);
        let bot = Bot {
            token: "1:x".into(),
            chat_id: 5,
            chat: "@me".into(),
            commands: false,
            next_update: 0,
        };
        t.save(&bot).unwrap();
        let mode = std::fs::metadata(&t.path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(Telegram::new(&dir).status().chat.as_deref(), Some("@me"));
        // a second save leaves no copy of the token behind
        t.save(&bot).unwrap();
        t.disconnect().unwrap();
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert!(left.is_empty(), "{left:?}");
        assert!(Telegram::new(&dir).status().chat.is_none());
    }

    #[test]
    fn an_update_is_taken_once_also_after_a_restart_and_only_while_on() {
        let dir = std::env::temp_dir().join(format!("desk-telegram-once-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // saved by a Desk from before commands
        let old = r#"{"token":"1:x","chat_id":5,"chat":"@me"}"#;
        std::fs::write(dir.join(FILE), old).unwrap();
        let t = Telegram::new(&dir);
        assert!(t.listening().is_none(), "off by default");
        assert!(t.set_commands(true).unwrap().commands);
        let bot = t.listening().unwrap();
        let u = |id: i64| json!({ "update_id": id });
        assert!(t.take(&bot, &u(10)).unwrap());
        assert!(!t.take(&bot, &u(10)).unwrap());
        let t = Telegram::new(&dir);
        assert!(!t.take(&bot, &u(10)).unwrap(), "after a restart");
        assert!(t.take(&bot, &u(11)).unwrap());
        t.set_commands(false).unwrap();
        assert!(
            !t.take(&bot, &u(12)).unwrap(),
            "switched off while it was on its way"
        );
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(t.set_commands(true).is_err(), "not saved, not on");
        assert!(t.listening().is_none());
    }
}
