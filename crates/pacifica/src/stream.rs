//! What the open socket already knows, so an order needn't ask for it first, and order entry over
//! that socket. All of it is dropped the moment the socket is.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use desk_model::{Decimal, Error, OpenOrder, Pubkey, Result};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::Pacifica;
use crate::canonical::Built;
use crate::parse;
use crate::rest::{self, Kind};

/// Prices come every 1 to 3 seconds. An older one is asked for instead.
const MARKS_FRESH: Duration = Duration::from_secs(5);
/// The socket's task takes an order at once unless it is stuck: then REST is faster.
const PICK_UP: Duration = Duration::from_millis(if cfg!(test) { 100 } else { 250 });
const ANSWER: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 10_000 });

#[derive(Default)]
struct Known {
    owner: Option<Pubkey>,
    marks: HashMap<String, Decimal>,
    marks_at: Option<Instant>,
    /// `/account/settings`, kept up by the leverage stream. None = ask.
    settings: Option<Value>,
    /// `settings` while a leverage change is on its way, and `changes` then.
    aside: Option<(Value, u64)>,
    /// Counts leverage changes: a read that began before one is too old to keep.
    changes: u64,
    /// Open order id → is it a stop or TP/SL.
    triggers: HashMap<String, bool>,
    orders: Option<mpsc::UnboundedSender<Sending>>,
}

#[derive(Default)]
pub(crate) struct Live(Mutex<Known>);

const WAITING: u8 = 0;
const SENT: u8 = 1;
const WITHDRAWN: u8 = 2;

/// One order on its way to the socket's task.
pub(crate) struct Sending {
    pub id: String,
    pub text: String,
    state: Arc<AtomicU8>,
    pub answer: oneshot::Sender<Value>,
}

fn claim(state: &AtomicU8, as_what: u8) -> bool {
    state
        .compare_exchange(WAITING, as_what, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}

impl Sending {
    /// Right before it is written. False: its sender gave up and uses REST, so it must not go.
    pub fn may_send(&self) -> bool {
        claim(&self.state, SENT)
    }
}

/// How an order over the socket ended.
pub(crate) enum Entry {
    Answered(Result<Value>),
    /// Not sent, or not understood by the venue: nothing was placed, so REST may send it.
    NotTaken,
}

fn set_leverage(settings: &mut Value, symbol: &str, leverage: &Value) {
    if !settings["margin_settings"].is_array() {
        *settings = json!({"margin_settings": []});
    }
    let rows = settings["margin_settings"].as_array_mut();
    let rows = rows.expect("made above");
    match rows.iter_mut().find(|r| r["symbol"] == symbol) {
        Some(r) => r["leverage"] = leverage.clone(),
        None => rows.push(json!({"symbol": symbol, "leverage": leverage})),
    }
}

/// Clears everything when the session ends.
pub(crate) struct Session<'a>(&'a Live);

impl Drop for Session<'_> {
    fn drop(&mut self) {
        *self.0.known() = Known::default();
    }
}

impl Live {
    fn known(&self) -> MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn begin(&self) -> (Session<'_>, mpsc::UnboundedReceiver<Sending>) {
        let (tx, rx) = mpsc::unbounded_channel();
        *self.known() = Known {
            orders: Some(tx),
            ..Known::default()
        };
        (Session(self), rx)
    }

    /// The account streamed now; another one's settings and orders are forgotten.
    pub fn set_owner(&self, owner: Option<Pubkey>) {
        let mut k = self.known();
        if k.owner != owner {
            k.owner = owner;
            k.settings = None;
            k.changes += 1;
            k.triggers.clear();
        }
    }

    /// Takes in a stream message.
    pub fn note(&self, v: &Value) {
        let d = &v["data"];
        match v["channel"].as_str() {
            Some("prices") => {
                let mut k = self.known();
                for r in d.as_array().into_iter().flatten() {
                    if let (Some(s), Some(m)) = (r["symbol"].as_str(), parse::dec(r, "mark")) {
                        k.marks.insert(s.to_owned(), m);
                    }
                }
                k.marks_at = Some(Instant::now());
            }
            Some("account_leverage") => {
                if let Some(s) = d["s"].as_str() {
                    self.leverage_changed(s, Some(&d["l"]));
                }
            }
            _ => {}
        }
    }

    pub fn set_orders(&self, orders: &[OpenOrder]) {
        let row = |o: &OpenOrder| (o.venue_order_id.clone(), o.order_type.is_trigger());
        self.known().triggers = orders.iter().map(row).collect();
    }

    pub fn mark(&self, symbol: &str) -> Option<Decimal> {
        let k = self.known();
        let is_fresh = k.marks_at.is_some_and(|t| t.elapsed() < MARKS_FRESH);
        k.marks.get(symbol).copied().filter(|_| is_fresh)
    }

    pub fn is_trigger(&self, account: &Pubkey, id: &str) -> Option<bool> {
        let k = self.known();
        k.triggers
            .get(id)
            .copied()
            .filter(|_| k.owner == Some(*account))
    }

    pub fn settings(&self, account: &Pubkey) -> Option<Value> {
        let k = self.known();
        k.settings.clone().filter(|_| k.owner == Some(*account))
    }

    pub fn changes(&self) -> u64 {
        self.known().changes
    }

    /// `/account/settings` as read, unless leverage changed since the read began.
    pub fn set_settings(&self, account: &Pubkey, read: &Value, changes_then: u64) {
        let mut k = self.known();
        if k.owner == Some(*account) && k.changes == changes_then {
            k.settings = Some(read.clone());
        }
    }

    /// None: a change was sent and nobody knows how it ended.
    pub fn leverage_changed(&self, symbol: &str, now: Option<&Value>) {
        let mut k = self.known();
        k.changes += 1;
        match (now, &mut k.settings) {
            (Some(l), Some(s)) => set_leverage(s, symbol, l),
            _ => {
                let changes = k.changes;
                k.aside = k.settings.take().map(|s| (s, changes));
            }
        }
    }

    /// Our own change was accepted and nothing else changed meanwhile.
    pub fn leverage_landed(&self, symbol: &str, leverage: u32) {
        let mut k = self.known();
        if let Some((mut s, changes)) = k.aside.take()
            && k.changes == changes
        {
            set_leverage(&mut s, symbol, &leverage.into());
            k.settings = Some(s);
        }
    }

    /// Never sends twice: once the socket's task has claimed the order, only its answer or
    /// `Unknown` comes back.
    pub async fn enter(&self, op: &str, body: &Value) -> Entry {
        let Some(tx) = self.known().orders.clone() else {
            return Entry::NotTaken;
        };
        let mut body = body.clone();
        if let Some(m) = body.as_object_mut() {
            m.retain(|_, v| !v.is_null());
        }
        let id = request_id();
        let state = Arc::new(AtomicU8::new(WAITING));
        let (answer, mut reply) = oneshot::channel();
        let sending = Sending {
            text: json!({"id": id, "params": {op: body}}).to_string(),
            id,
            state: state.clone(),
            answer,
        };
        if tx.send(sending).is_err() {
            return Entry::NotTaken;
        }
        let first = tokio::time::timeout(PICK_UP, &mut reply).await;
        let v = match first {
            Ok(r) => r.ok(),
            Err(_) if claim(&state, WITHDRAWN) => return Entry::NotTaken,
            Err(_) => (tokio::time::timeout(ANSWER, reply).await)
                .ok()
                .and_then(|r| r.ok()),
        };
        match v {
            Some(v) => answered(&v),
            // the socket closed before this was written
            None if claim(&state, WITHDRAWN) => Entry::NotTaken,
            None => Entry::Answered(Err(Error::Unknown(
                "the connection closed or gave no answer".into(),
            ))),
        }
    }
}

fn answered(v: &Value) -> Entry {
    let code = v["code"].as_u64().unwrap_or(0);
    if code == 200 {
        let mut d = v["data"].clone();
        if let Some(i) = d.get("i").filter(|i| !i.is_null()).cloned() {
            d["order_id"] = i;
        }
        return Entry::Answered(Ok(d));
    }
    // the request itself wasn't taken (shape, signature, access): REST says it better
    if (400..=405).contains(&code) {
        return Entry::NotTaken;
    }
    let Some(why) = v["err"].as_str() else {
        return Entry::Answered(Err(Error::Unknown(format!("unreadable answer: {v}"))));
    };
    let envelope = json!({"success": false, "error": why, "code": code}).to_string();
    let reset = v["rl"]["t"].as_u64().unwrap_or(60_000);
    let status = u16::try_from(code).unwrap_or(500);
    Entry::Answered(rest::parse_envelope(status, &envelope, Kind::Write, reset))
}

/// A UUID-shaped id, unique in this process: it only pairs an answer with its request.
fn request_id() -> String {
    use std::sync::atomic::AtomicU64;
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed) & 0xffff_ffff_ffff;
    format!("{:08x}-0000-4000-8000-{n:012x}", std::process::id())
}

impl Pacifica {
    /// The documented socket operations go over the socket; anything else, and whatever the
    /// socket didn't take, over REST with the same signed body and client id.
    pub(crate) async fn deliver(&self, op: &Built, body: &Value) -> Result<Value> {
        let is_streamed = matches!(
            op.op,
            "create_order" | "create_market_order" | "cancel_order"
        );
        if is_streamed && let Entry::Answered(r) = self.live.enter(op.op, body).await {
            return r;
        }
        self.rest.post(op.path, body).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wrong leverage kept here would skip the change an order depends on.
    #[test]
    fn leverage_is_known_only_while_nothing_is_in_doubt() {
        let me = Pubkey([1; 32]);
        let live = Live::default();
        let (session, _rx) = live.begin();
        live.set_owner(Some(me));
        let of = |live: &Live| {
            let s = live.settings(&me)?;
            Some(parse::leverages(&s)["SOL"])
        };
        let read = json!({"margin_settings":[{"symbol":"SOL","leverage":5}]});
        live.set_settings(&me, &read, live.changes());
        assert_eq!(of(&live), Some(5.0));
        assert!(live.settings(&Pubkey([2; 32])).is_none());
        live.note(&json!({"channel":"account_leverage","data":{"s":"SOL","l":7}}));
        assert_eq!(of(&live), Some(7.0));
        // on its way: unknown, and a read that began before is no help
        let before = live.changes();
        live.leverage_changed("SOL", None);
        live.set_settings(&me, &read, before);
        assert_eq!(of(&live), None);
        live.leverage_landed("SOL", 9);
        assert_eq!(of(&live), Some(9.0));
        drop(session);
        assert_eq!(of(&live), None);
    }
}
