//! Hyperliquid's scheduled cancel as a dead man's switch: the venue cancels every open order,
//! stop-losses included, unless Desk keeps moving the time. Off by default. Desk turns it off
//! itself whenever it stops on purpose (lock, sleep, wallet change, quit), so only a crash, a
//! power cut or a lost connection sets it off.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use desk_model::{Error, Result, VenueId};
use desk_signer::KeySigner;
use serde::{Deserialize, Serialize};

use crate::app::{App, unix_ms};
use crate::dto::DeadManStatus;
use crate::files;

const FILE: &str = "dead-man.json";
const VENUE: VenueId = VenueId::Hyperliquid;
/// The venue wants 5 seconds or more; less than this would go off on a short network loss.
const MINUTES: std::ops::RangeInclusive<u32> = 5..=120;
const TICK: Duration = Duration::from_secs(10);
/// How long turning it off may hold up a lock or a quit.
pub const CLEAR_WITHIN: Duration = Duration::from_secs(3);
/// After it was turned off on purpose, or refused, before it is set again.
const REST_MS: i64 = 60_000;
const REFUSED_MS: i64 = 10 * 60_000;

#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved {
    minutes: Option<u32>,
    #[serde(default)]
    on_quit: bool,
    /// Per Hyperliquid account: when its orders go (unix ms). Saved, so that a launch after a
    /// crash can tell.
    #[serde(default)]
    until: HashMap<String, i64>,
}

#[derive(Default)]
struct State {
    saved: Saved,
    problem: Option<String>,
    /// Not set again before this.
    rest_until: i64,
}

pub struct DeadMan {
    path: PathBuf,
    state: Mutex<State>,
    /// One request at a time: a renewal overtaking a clear would undo it.
    sending: tokio::sync::Mutex<()>,
}

impl DeadMan {
    /// Second: what to tell the user when the setting couldn't be read. It is off then.
    pub fn new(dir: &Path) -> (Self, Option<String>) {
        let path = dir.join(FILE);
        let loaded = files::load::<Saved>(&path, "auto-cancel setting");
        let state = State {
            saved: loaded.value.unwrap_or_default(),
            ..State::default()
        };
        let it = Self {
            path,
            state: Mutex::new(state),
            sending: tokio::sync::Mutex::default(),
        };
        (it, loaded.problem)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change(&self, f: impl FnOnce(&mut Saved)) -> Result<()> {
        let mut s = self.state();
        f(&mut s.saved);
        files::save(&self.path, &s.saved)
            .map_err(|e| Error::Other(format!("auto-cancel setting not saved: {e}")))
    }

    fn note(&self, account: &str, until: Option<i64>) {
        let saved = self.change(|s| {
            match until {
                Some(t) => s.until.insert(account.to_owned(), t),
                None => s.until.remove(account),
            };
        });
        if let Err(e) = saved {
            tracing::warn!(error = %e, "auto-cancel time not saved");
        }
    }
}

fn refuse(message: &str) -> Error {
    Error::Rejected {
        code: "dead_man".into(),
        message: message.into(),
    }
}

const STILL_SET: &str = "Hyperliquid's auto-cancel could not be turned off, so it will cancel \
                         every order there, stop-losses included";

impl App {
    fn dead_man_account(&self) -> Option<String> {
        self.wallet_status().hyperliquid
    }

    /// Signs only what needs no prompt.
    async fn quiet_signer(&self) -> Option<KeySigner> {
        let key = self.trade_key(VENUE).ok()?;
        self.signer(key).await.ok()?.quiet()
    }

    pub(crate) fn start_dead_man(self: &std::sync::Arc<Self>) {
        let app = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                app.dead_man_tick(unix_ms()).await;
            }
        });
    }

    /// Does the venue hold a time for this wallet's orders?
    pub(crate) fn is_dead_man_set(&self) -> bool {
        (self.dead_man_account())
            .is_some_and(|a| self.dead_man.state().saved.until.contains_key(&a))
    }

    pub fn dead_man_status(&self) -> DeadManStatus {
        let account = self.dead_man_account();
        let s = self.dead_man.state();
        DeadManStatus {
            minutes: s.saved.minutes,
            on_quit: s.saved.on_quit,
            cancels_at: account.and_then(|a| s.saved.until.get(&a).copied()),
            problem: s.problem.clone(),
        }
    }

    /// Turning it on asks the venue right away, so a refusal is seen here and it stays off.
    pub async fn dead_man_set(&self, minutes: Option<u32>, on_quit: bool) -> Result<DeadManStatus> {
        let Some(minutes) = minutes else {
            self.dead_man.change(|s| s.minutes = None)?;
            if self.is_dead_man_set() && !self.clear_dead_man().await {
                self.notice(format!("{STILL_SET}. Unlock Desk to try again"));
            }
            self.dead_man.state().problem = None;
            return Ok(self.dead_man_status());
        };
        if !MINUTES.contains(&minutes) {
            return Err(refuse("choose 5 to 120 minutes"));
        }
        let account = self.dead_man_account().ok_or(Error::NotOnboarded)?;
        let signer = self.quiet_signer().await.ok_or_else(|| {
            refuse("Desk can't renew it while locked, or when every trade needs approval")
        })?;
        self.dead_man.state().rest_until = 0;
        self.renew_dead_man(&account, minutes, &signer, unix_ms())
            .await?;
        self.dead_man.change(|s| {
            s.minutes = Some(minutes);
            s.on_quit = on_quit;
        })?;
        Ok(self.dead_man_status())
    }

    async fn renew_dead_man(
        &self,
        account: &str,
        minutes: u32,
        signer: &KeySigner,
        now: i64,
    ) -> Result<()> {
        let _one = self.dead_man.sending.lock().await;
        // turned off on purpose while this waited
        if self.dead_man.state().rest_until > now {
            return Ok(());
        }
        let until = now + i64::from(minutes) * 60_000;
        let sent = self
            .venue(VENUE)?
            .schedule_cancel(Some(until), signer)
            .await;
        // without an answer it may be set: believe that, so it gets turned off later
        if matches!(sent, Ok(()) | Err(Error::Unknown(_))) {
            self.dead_man.note(account, Some(until));
        }
        sent
    }

    pub(crate) async fn dead_man_tick(&self, now: i64) {
        self.tell_missed(now);
        let (minutes, until, rests) = {
            let s = self.dead_man.state();
            let account = self.dead_man_account();
            let until = account.as_ref().and_then(|a| s.saved.until.get(a)).copied();
            (s.saved.minutes, until, s.rest_until > now)
        };
        let Some(account) = self.dead_man_account().filter(|_| !rests) else {
            return;
        };
        let Some(minutes) = minutes else {
            if until.is_some() {
                self.clear_dead_man().await;
            }
            return;
        };
        let window = i64::from(minutes) * 60_000;
        if until.is_some_and(|t| t - now > window * 4 / 5) {
            return;
        }
        let Some(signer) = self.quiet_signer().await else {
            let why = "Off while Desk is locked or every trade needs approval";
            self.dead_man.state().problem = Some(why.into());
            return;
        };
        let sent = self.renew_dead_man(&account, minutes, &signer, now).await;
        let mut s = self.dead_man.state();
        let had_problem = s.problem.is_some();
        s.problem = sent.as_ref().err().map(ToString::to_string);
        if let Err(Error::Rejected { message, .. }) = sent {
            s.rest_until = now + REFUSED_MS;
            drop(s);
            if !had_problem {
                self.notice(format!("Hyperliquid refused the auto-cancel: {message}"));
            }
        }
    }

    /// The time passed: the venue acted, or Desk wouldn't know.
    fn tell_missed(&self, now: i64) {
        let is_past = |t: &i64| *t <= now;
        let missed = self.dead_man.state().saved.until.values().any(is_past);
        if !missed {
            return;
        }
        if let Err(e) = self.dead_man.change(|s| s.until.retain(|_, t| !is_past(t))) {
            tracing::warn!(error = %e, "auto-cancel time not saved");
        }
        self.notice(
            "Desk could not renew the auto-cancel in time, so Hyperliquid cancelled every open \
             order there, stop-losses included. Check your positions"
                .into(),
        );
    }

    /// False when it may still be set.
    async fn clear_dead_man(&self) -> bool {
        let Some(account) = self.dead_man_account() else {
            return true;
        };
        let clear = async {
            let _one = self.dead_man.sending.lock().await;
            if !self.is_dead_man_set() {
                return true;
            }
            let Some(signer) = self.quiet_signer().await else {
                return false;
            };
            let Ok(venue) = self.venue(VENUE) else {
                return false;
            };
            match venue.schedule_cancel(None, &signer).await {
                Ok(()) => {
                    self.dead_man.note(&account, None);
                    true
                }
                Err(e) => {
                    tracing::warn!(error = %e, "auto-cancel not turned off");
                    false
                }
            }
        };
        (tokio::time::timeout(CLEAR_WITHIN, clear).await).unwrap_or(false)
    }

    /// Before Desk stops being able to renew it: orders and stop-losses stay.
    pub(crate) async fn rest_dead_man(&self) {
        self.dead_man.state().rest_until = unix_ms() + REST_MS;
        if !self.clear_dead_man().await {
            self.notice(format!("{STILL_SET}. Unlock Desk to renew it"));
        }
    }

    /// `rest_dead_man` for quitting, unless the trader wants it to go off then. Returns what to
    /// tell when it is still set.
    pub(crate) async fn end_dead_man(&self) -> Option<String> {
        if self.dead_man.state().saved.on_quit {
            return None;
        }
        self.dead_man.state().rest_until = unix_ms() + REST_MS;
        (!self.clear_dead_man().await).then(|| STILL_SET.to_owned())
    }
}
