//! Exits from the user's own Telegram chat: /positions, /close, /cancel, /panic. Nothing here can
//! open or grow a position, change a setting, move money out or show a secret, and it never
//! unlocks Desk.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use desk_engine::algo::AlgoStatus;
use desk_engine::pair::new_id;
use desk_model::{MarketKind, Position};
use serde_json::Value;
use tauri::State;

use crate::app::{App, unix_ms};
use crate::auto::{blocked, reason};
use crate::commands::R;
use crate::dto::TelegramStatus;
use crate::exits::{Report, amount, is_sellable};
use crate::strategies::Strategies;
use crate::telegram::Telegram;

/// An older message is not obeyed: the market has moved on.
const MAX_AGE_MS: i64 = 60_000;
const CONFIRM_MS: i64 = 60_000;
/// How long Telegram holds a request open while nothing arrives.
const POLL_SECS: u64 = 25;
const RETRY: Duration = Duration::from_secs(5);
const OFF_CHECK: Duration = Duration::from_secs(2);

const HELP: &str = "/positions - what is open\n\
    /close SOL - close that market\n\
    /cancel - cancel all orders and stop algos (TP/SL and stop-losses stay)\n\
    /panic - cancel all, then close everything\n\
    Desk asks before it acts. Commands work only while Desk is open and unlocked, and only \
    within a minute of sending.";

/// What the commands need of Desk, so tests can stand in for it.
#[async_trait]
trait Exits: Send + Sync {
    /// Names the wallet a confirmation belongs to.
    fn wallet(&self) -> String;
    /// Why nothing can be signed now.
    fn blocked(&self) -> Option<String>;
    /// Open positions, and the venues that can't be read.
    async fn positions(&self) -> (Vec<Position>, Vec<String>);
    /// What the user should know before closing this one.
    fn warning(&self, p: &Position) -> Option<String>;
    async fn close(&self, targets: Vec<Position>) -> Report;
    async fn cancel(&self) -> Report;
    async fn panic(&self) -> Report;
}

struct Desk {
    app: Arc<App>,
    strategies: Arc<Strategies>,
}

impl Desk {
    /// Ends what trades by itself; without that it could trade again after the exit.
    async fn stop(&self) -> Report {
        let mut done = vec![];
        let left = self.app.auto_stop_all();
        match self.strategies.stop_live().await {
            0 => {}
            n => done.push(format!("{n} live strategies stopped")),
        }
        let mut report = Report { done, left };
        report.left.extend(self.app.algo_stop_all().await);
        report
    }
}

fn joined(mut a: Report, b: Report) -> Report {
    a.done.extend(b.done);
    a.left.extend(b.left);
    a
}

#[async_trait]
impl Exits for Desk {
    fn wallet(&self) -> String {
        self.app.owner().map(|p| p.to_string()).unwrap_or_default()
    }
    fn blocked(&self) -> Option<String> {
        blocked(&self.app, false)
    }
    async fn positions(&self) -> (Vec<Position>, Vec<String>) {
        self.app.exit_positions().await
    }
    fn warning(&self, p: &Position) -> Option<String> {
        if self.app.exit_pair_of(p) {
            return Some("It is one leg of a pair, the other leg stays open".into());
        }
        let is_on = |s: &AlgoStatus| *s == AlgoStatus::Running;
        (self.app.algo_list().iter())
            .any(|a| is_on(&a.status) && (a.spec.venue, &a.spec.symbol) == (p.venue, &p.symbol))
            .then(|| "An algo still runs there and may trade it again. /panic stops it".into())
    }
    async fn close(&self, targets: Vec<Position>) -> Report {
        self.app.exit_close_each(targets).await
    }
    async fn cancel(&self) -> Report {
        joined(self.stop().await, self.app.exit_cancel_all().await)
    }
    async fn panic(&self) -> Report {
        joined(self.stop().await, self.app.exit_everything().await)
    }
}

#[derive(Debug, PartialEq)]
enum Asked {
    Text {
        text: String,
        at_ms: i64,
    },
    /// A button under one of our messages.
    Press {
        code: String,
        id: String,
    },
}

/// The update, when the connected person sent it in the connected private chat. Everything else
/// is None and gets no answer. In a private chat Telegram gives chat and person the same id.
fn from_owner(u: &Value, owner: i64) -> Option<Asked> {
    let is_ours = |from: &Value, chat: &Value| {
        from["id"].as_i64() == Some(owner)
            && chat["id"].as_i64() == Some(owner)
            && chat["type"] == "private"
    };
    let (m, press) = (&u["message"], &u["callback_query"]);
    if is_ours(&m["from"], &m["chat"]) {
        return Some(Asked::Text {
            text: m["text"].as_str()?.into(),
            at_ms: m["date"].as_i64()? * 1_000,
        });
    }
    if is_ours(&press["from"], &press["message"]["chat"]) {
        return Some(Asked::Press {
            code: press["data"].as_str()?.into(),
            id: press["id"].as_str()?.into(),
        });
    }
    None
}

enum Action {
    Close(Vec<Position>),
    Cancel,
    Panic,
}

/// Waits for its button, once.
struct Waiting {
    code: String,
    at_ms: i64,
    wallet: String,
    action: Action,
}

#[derive(Debug, PartialEq)]
struct Reply {
    text: String,
    /// Code of the confirm button.
    button: Option<String>,
    /// Desk acted: the window hears it too.
    is_done: bool,
}

fn say(text: impl Into<String>) -> Reply {
    Reply {
        text: text.into(),
        button: None,
        is_done: false,
    }
}

fn told(what: &str, r: Report) -> Reply {
    let list = |title: &str, lines: &[String]| match lines.is_empty() {
        true => String::new(),
        false => format!("\n{title}\n- {}", lines.join("\n- ")),
    };
    let empty = r.done.is_empty() && r.left.is_empty();
    let text = format!(
        "{what} from Telegram:{}{}{}",
        list("Done:", &r.done),
        list("NOT done, check in Desk:", &r.left),
        if empty {
            " there was nothing to do"
        } else {
            ""
        }
    );
    Reply {
        text,
        button: None,
        is_done: true,
    }
}

/// "SOL" finds SOL on every venue, "SOL-PERP" too; predictions go by the id /positions shows.
fn is_market(p: &Position, asked: &str) -> bool {
    p.symbol.eq_ignore_ascii_case(asked)
        || (p.kind == MarketKind::Perp
            && (asked.to_ascii_uppercase().strip_suffix("-PERP"))
                .is_some_and(|coin| p.symbol.eq_ignore_ascii_case(coin)))
}

#[derive(Default)]
struct Remote {
    waiting: Option<Waiting>,
}

impl Remote {
    async fn answer(&mut self, asked: Asked, now: i64, desk: &dyn Exits) -> Reply {
        let (text, at_ms) = match asked {
            Asked::Press { code, .. } => return self.confirmed(&code, now, desk).await,
            Asked::Text { text, at_ms } => (text, at_ms),
        };
        // abs: a Mac clock that runs behind must not make old messages look fresh
        if (now - at_ms).abs() > MAX_AGE_MS {
            return say("Not done: that message is over a minute old. Send it again");
        }
        let mut words = text.split_whitespace();
        let first = words.next().unwrap_or_default().to_ascii_lowercase();
        let arg = words.next();
        match first.split('@').next().unwrap_or_default() {
            "/positions" => say(positions_text(desk).await),
            "/close" => match arg {
                Some(market) => self.ask_close(market, now, desk).await,
                None => say("Which market? For example: /close SOL"),
            },
            "/cancel" => self.ask(
                "Cancel all orders and stop every algo, live strategy and waiting spot order? \
                 TP/SL and stop-losses stay.",
                Action::Cancel,
                now,
                desk,
            ),
            "/panic" => {
                let open = positions_text(desk).await;
                self.ask(
                    &format!(
                        "Stop everything that trades by itself, cancel all orders and close ALL \
                         of this at market? Spot tokens are not sold.\n\n{open}"
                    ),
                    Action::Panic,
                    now,
                    desk,
                )
            }
            "/help" | "/start" => say(HELP),
            _ => say("Desk doesn't know that command. /help lists them"),
        }
    }

    fn ask(&mut self, text: &str, action: Action, now: i64, desk: &dyn Exits) -> Reply {
        if let Some(why) = desk.blocked() {
            return say(cannot(&why));
        }
        let code = new_id();
        self.waiting = Some(Waiting {
            code: code.clone(),
            at_ms: now,
            wallet: desk.wallet(),
            action,
        });
        Reply {
            text: format!("{text}\n\nThe button works once, for 60 seconds."),
            button: Some(code),
            is_done: false,
        }
    }

    async fn ask_close(&mut self, market: &str, now: i64, desk: &dyn Exits) -> Reply {
        let (all, unread) = desk.positions().await;
        let targets: Vec<Position> = (all.into_iter())
            .filter(|p| is_sellable(p) && is_market(p, market))
            .collect();
        let not_read = match unread.is_empty() {
            true => String::new(),
            false => format!("\n{} can't be read now", unread.join(", ")),
        };
        if targets.is_empty() {
            return say(format!("No open position in {market}{not_read}"));
        }
        let lines: Vec<String> = (targets.iter())
            .map(|p| match desk.warning(p) {
                Some(w) => format!("{}. {w}", amount(p)),
                None => amount(p),
            })
            .collect();
        let text = format!("Close at market?\n- {}{not_read}", lines.join("\n- "));
        self.ask(&text, Action::Close(targets), now, desk)
    }

    async fn confirmed(&mut self, code: &str, now: i64, desk: &dyn Exits) -> Reply {
        let is_it = (self.waiting.as_ref())
            .is_some_and(|w| w.code == code && (0..=CONFIRM_MS).contains(&(now - w.at_ms)));
        // taken before it runs, so no second press can run it again
        let Some(w) = self.waiting.take_if(|_| is_it) else {
            return say(
                "Not done: that button is used or older than 60 seconds. Send the command again",
            );
        };
        if let Some(why) = desk.blocked() {
            return say(cannot(&why));
        }
        if w.wallet != desk.wallet() {
            return say("Not done: Desk shows another wallet now. Send the command again");
        }
        match w.action {
            Action::Close(targets) => {
                // what is open now, never more than was confirmed
                let (now_open, unread) = desk.positions().await;
                let mut left = vec![];
                let mut close = vec![];
                for t in targets {
                    let is_it = |p: &&Position| {
                        (p.venue, &p.symbol, p.side) == (t.venue, &t.symbol, t.side)
                    };
                    match now_open.iter().find(is_it) {
                        Some(p) => close.push(Position {
                            size: p.size.min(t.size),
                            ..p.clone()
                        }),
                        None if unread.is_empty() => {}
                        None => left.push(format!("{}: can't be read now", amount(&t))),
                    }
                }
                let done = desk.close(close).await;
                told("Close", joined(Report { done: vec![], left }, done))
            }
            Action::Cancel => told("Cancel all", desk.cancel().await),
            Action::Panic => told("Panic", desk.panic().await),
        }
    }
}

fn cannot(why: &str) -> String {
    format!("Not done: {why}. Nothing was sent. It has to be changed on the Mac")
}

async fn positions_text(desk: &dyn Exits) -> String {
    let (all, unread) = desk.positions().await;
    let mut lines: Vec<String> = (all.iter())
        .map(|p| {
            let more = match is_sellable(p) {
                true => format!(
                    "PnL {}{:.2} USD",
                    if p.u_pnl < 0.0 { "-" } else { "+" },
                    p.u_pnl.abs()
                ),
                false => "won, claim it in Desk".into(),
            };
            format!("{}, entry {}, now {}, {more}", amount(p), p.entry, p.mark)
        })
        .collect();
    if lines.is_empty() {
        lines.push("No open positions".into());
    }
    lines.extend(unread.iter().map(|v| format!("{v} can't be read now")));
    lines.join("\n")
}

pub(crate) async fn run(app: Arc<App>, strategies: Arc<Strategies>, telegram: Arc<Telegram>) {
    let desk = Desk {
        app: app.clone(),
        strategies,
    };
    let mut remote = Remote::default();
    // what was sent while Desk was closed or commands were off is skipped, whatever its age
    let mut is_caught_up = false;
    'poll: loop {
        let Some(bot) = telegram.listening() else {
            (remote, is_caught_up) = (Remote::default(), false);
            tokio::time::sleep(OFF_CHECK).await;
            continue;
        };
        let wait = if is_caught_up { POLL_SECS } else { 0 };
        let updates = match telegram.updates(&bot, !is_caught_up, wait).await {
            Ok(u) => u,
            Err(e) => {
                telegram.set_problem(Some(reason(&e)));
                tokio::time::sleep(RETRY).await;
                continue;
            }
        };
        telegram.set_problem(None);
        for u in updates {
            // stored before it is obeyed, so a crash can't run it twice
            match telegram.take(&bot, &u) {
                Ok(true) if is_caught_up => {}
                Ok(_) => continue,
                Err(e) => {
                    telegram.set_problem(Some(reason(&e)));
                    tokio::time::sleep(RETRY).await;
                    continue 'poll;
                }
            }
            let Some(asked) = from_owner(&u, bot.chat_id()) else {
                continue;
            };
            if let Asked::Press { id, .. } = &asked {
                telegram.pressed(&bot, id).await;
            }
            let reply = remote.answer(asked, unix_ms(), &desk).await;
            if reply.is_done {
                app.notice(reply.text);
                continue;
            }
            if let Err(e) = telegram
                .reply(&bot, &reply.text, reply.button.as_deref())
                .await
            {
                tracing::warn!(error = %e, "Telegram answer not sent");
            }
        }
        is_caught_up = true;
    }
}

/// Lets the connected chat send commands, or stops that.
#[tauri::command]
pub fn telegram_commands_set(telegram: State<'_, Arc<Telegram>>, on: bool) -> R<TelegramStatus> {
    Ok(telegram.set_commands(on)?)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use desk_model::{Side, VenueId};
    use serde_json::json;

    use super::*;
    use crate::exits::tests::{fake, position};

    const ME: i64 = 7;
    const NOW: i64 = 1_700_000_000_000;

    #[derive(Default)]
    struct Fake {
        blocked: Mutex<Option<String>>,
        wallet: Mutex<String>,
        positions: Mutex<Vec<Position>>,
        did: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl Exits for Fake {
        fn wallet(&self) -> String {
            self.wallet.lock().unwrap().clone()
        }
        fn blocked(&self) -> Option<String> {
            self.blocked.lock().unwrap().clone()
        }
        async fn positions(&self) -> (Vec<Position>, Vec<String>) {
            (self.positions.lock().unwrap().clone(), vec![])
        }
        fn warning(&self, _: &Position) -> Option<String> {
            None
        }
        async fn close(&self, targets: Vec<Position>) -> Report {
            let done: Vec<String> = targets.iter().map(amount).collect();
            self.did.lock().unwrap().push(format!("close {done:?}"));
            Report { done, left: vec![] }
        }
        async fn cancel(&self) -> Report {
            self.did.lock().unwrap().push("cancel".into());
            Report::default()
        }
        async fn panic(&self) -> Report {
            self.did.lock().unwrap().push("panic".into());
            Report {
                done: vec!["1 SOL long on Pacifica".into()],
                left: vec!["Phoenix can't be read, check it".into()],
            }
        }
    }

    impl Fake {
        fn did(&self) -> usize {
            self.did.lock().unwrap().len()
        }
    }

    fn text(t: &str) -> Asked {
        Asked::Text {
            text: t.into(),
            at_ms: NOW,
        }
    }

    fn press(r: &Reply) -> Asked {
        Asked::Press {
            code: r.button.clone().unwrap(),
            id: "x".into(),
        }
    }

    fn update(from: i64, chat: i64, kind: &str) -> Value {
        json!({"update_id": 1, "message": {"date": NOW / 1000, "text": "/panic",
            "from": {"id": from}, "chat": {"id": chat, "type": kind}}})
    }

    #[test]
    fn only_the_connected_person_in_the_private_chat_is_heard() {
        assert_eq!(
            from_owner(&update(ME, ME, "private"), ME),
            Some(text("/panic"))
        );
        for (from, chat, kind) in [
            (8, ME, "private"),
            (ME, 8, "private"),
            (8, 8, "private"),
            (ME, -5, "group"),
            (ME, ME, "group"),
        ] {
            assert_eq!(from_owner(&update(from, chat, kind), ME), None);
        }
        let press = |from: i64, chat: i64| {
            json!({"callback_query": {"id": "q", "data": "c", "from": {"id": from},
                "message": {"chat": {"id": chat, "type": "private"}}}})
        };
        assert!(from_owner(&press(ME, ME), ME).is_some());
        assert_eq!(from_owner(&press(8, ME), ME), None);
        assert_eq!(from_owner(&press(ME, 8), ME), None);
        // an edited message or a channel post
        assert_eq!(
            from_owner(
                &json!({"edited_message": update(ME, ME, "private")["message"]}),
                ME
            ),
            None
        );
    }

    #[tokio::test]
    async fn exits_need_the_button_which_works_once_and_expires() {
        let (desk, mut r) = (Fake::default(), Remote::default());
        for cmd in ["/panic", "/cancel", "/PANIC@my_bot"] {
            let before = desk.did();
            let asked = r.answer(text(cmd), NOW, &desk).await;
            assert_eq!(desk.did(), before, "{cmd} alone does nothing");
            let done = r.answer(press(&asked), NOW + 59_000, &desk).await;
            assert!(done.is_done);
            assert_eq!(desk.did(), before + 1);
            let again = r.answer(press(&asked), NOW + 59_500, &desk).await;
            assert!(!again.is_done && desk.did() == before + 1, "once");
        }
        let asked = r.answer(text("/panic"), NOW, &desk).await;
        r.answer(press(&asked), NOW + 60_001, &desk).await;
        assert_eq!(desk.did(), 3, "expired");
        // a newer question replaces the older one
        let old = r.answer(text("/panic"), NOW, &desk).await;
        r.answer(text("/cancel"), NOW, &desk).await;
        r.answer(press(&old), NOW, &desk).await;
        assert_eq!(desk.did(), 3);
    }

    #[tokio::test]
    async fn old_messages_do_nothing() {
        let (desk, mut r) = (Fake::default(), Remote::default());
        assert!(
            r.answer(text("/panic"), NOW + 60_001, &desk)
                .await
                .button
                .is_none()
        );
        assert!(
            r.answer(text("/panic"), NOW + 59_000, &desk)
                .await
                .button
                .is_some()
        );
    }

    #[tokio::test]
    async fn a_locked_desk_refuses_before_and_after_the_button() {
        let (desk, mut r) = (Fake::default(), Remote::default());
        let asked = r.answer(text("/panic"), NOW, &desk).await;
        *desk.blocked.lock().unwrap() = Some("Desk is locked".into());
        let a = r.answer(press(&asked), NOW, &desk).await;
        let b = r.answer(text("/cancel"), NOW, &desk).await;
        for x in [a, b] {
            assert!(x.text.contains("Desk is locked") && x.button.is_none());
        }
        assert_eq!(desk.did(), 0);
    }

    #[tokio::test]
    async fn close_names_its_targets_and_never_grows_past_them() {
        let (desk, mut r) = (Fake::default(), Remote::default());
        let sol = position(VenueId::Pacifica, "SOL", Side::Long, 2.0);
        *desk.positions.lock().unwrap() = vec![
            sol.clone(),
            position(VenueId::Phoenix, "BTC", Side::Long, 1.0),
        ];
        assert!(
            r.answer(text("/close ETH"), NOW, &desk)
                .await
                .button
                .is_none()
        );
        assert!(r.answer(text("/close"), NOW, &desk).await.button.is_none());
        let asked = r.answer(text("/close sol-perp"), NOW, &desk).await;
        assert!(asked.text.contains("2 SOL long on Pacifica") && !asked.text.contains("BTC"));
        desk.positions.lock().unwrap()[0].size = 9.0;
        r.answer(press(&asked), NOW, &desk).await;
        assert_eq!(
            *desk.did.lock().unwrap(),
            [r#"close ["2 SOL long on Pacifica"]"#]
        );
    }

    #[tokio::test]
    async fn a_confirmation_doesnt_reach_another_wallet() {
        let (desk, mut r) = (Fake::default(), Remote::default());
        let asked = r.answer(text("/panic"), NOW, &desk).await;
        *desk.wallet.lock().unwrap() = "other".into();
        r.answer(press(&asked), NOW, &desk).await;
        assert_eq!(desk.did(), 0);
    }

    #[tokio::test]
    async fn the_answer_says_what_closed_and_what_didnt() {
        let (desk, mut r) = (Fake::default(), Remote::default());
        let asked = r.answer(text("/panic"), NOW, &desk).await;
        let t = r.answer(press(&asked), NOW, &desk).await.text;
        assert!(
            t.contains("Done:\n- 1 SOL long") && t.contains("NOT done, check in Desk:\n- Phoenix")
        );
    }

    #[tokio::test]
    async fn panic_closes_on_the_real_app_and_only_reduces() {
        use VenueId::Pacifica;
        let v = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        let (app, dir) = crate::tests::trading_app(vec![v.clone()]).await;
        let strategies = Strategies::new(&dir, "python3".into(), |_| {});
        let desk = Desk { app, strategies };
        let mut r = Remote::default();
        let asked = r.answer(text("/panic"), NOW, &desk).await;
        assert!(asked.text.contains("1 SOL long on Pacifica"));
        let done = r.answer(press(&asked), NOW, &desk).await;
        assert!(
            done.text.contains("1 SOL long") && !done.text.contains("NOT"),
            "{}",
            done.text
        );
        assert!(v.placed.lock().unwrap().iter().all(|o| o.reduce_only));
        assert!(v.positions.lock().unwrap().is_empty());
    }
}
