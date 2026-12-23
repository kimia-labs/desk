//! WebSocket stream: subscription diffing, JSON ping, stale/dead detection,
//! jittered reconnect, `li` stale-drop, full-snapshot Book/Account events.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::time::Duration;

use desk_model::{Event, Market, Pubkey, Result, Subscription, VenueId, VenueStatus};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, interval, interval_at, sleep};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

use crate::Pacifica;
use crate::parse::{self, AccountState};

/// Server drops a socket 60s after the client's last send; ping well inside that.
const PING_EVERY: Duration = Duration::from_secs(25);
/// Book ticks every ~250ms, prices every ~1–3s: silence this long means stale.
const STALE_AFTER: Duration = Duration::from_secs(5);
/// Pongs alone arrive every 25s; past this the socket is dead.
const DEAD_AFTER: Duration = Duration::from_secs(40);
/// Hard server cap is 24h; recycle before it.
const MAX_LIFETIME: Duration = Duration::from_secs(23 * 3600);
/// A `/kline` costs 12 of the 100 credits/min IP quota: one hi/lo read per gap caps
/// background use at ~36%, so user reads (chart candles, book) never queue behind it.
const HILO_MIN_GAP: Duration = Duration::from_secs(20);
/// Upper bound on the REST account seed (5 parallel reads, limiter queue included).
const ACCOUNT_SEED_TIMEOUT: Duration = Duration::from_secs(20);
/// Account events wait for the seed, so a failed one is retried after this.
const ACCOUNT_SEED_RETRY: Duration = Duration::from_secs(5);
/// Open orders come as changes only: a full re-read heals a missed one. 5 of 100 credits.
const ACCOUNT_REREAD: Duration = Duration::from_millis(if cfg!(test) { 500 } else { 60_000 });
/// No Pacifica account yet (never deposited): re-check rarely, it only changes on a deposit.
const NOT_ONBOARDED_RETRY: Duration = Duration::from_secs(60);
type HiLoFetch<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>>;
type AccountSeed<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = (Pubkey, Result<AccountState>)> + Send + 'a>,
>;
/// Pacifica: max 20 subscriptions per channel per connection.
const MAX_PER_CHANNEL: usize = 20;
/// Gap between subscribe/unsubscribe messages. A burst gets `429 Too many subscribe/unsubscribe
/// messages` and the rejected subs are silently lost. Doubles on each 429, up to the max.
const SUB_GAP: Duration = Duration::from_millis(100);
const SUB_GAP_MAX: Duration = Duration::from_secs(2);
const BACKOFF_BASE_MS: u64 = 500;
const BACKOFF_CAP_MS: u64 = 30_000;

/// Equal jitter: half the exponential delay fixed, half random. `r` is any random u64.
pub(crate) fn backoff(attempt: u32, r: u64) -> Duration {
    let exp = BACKOFF_BASE_MS
        .saturating_mul(1u64 << attempt.min(16))
        .min(BACKOFF_CAP_MS);
    let half = exp / 2;
    Duration::from_millis(half + r % (half + 1))
}

fn random() -> u64 {
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

/// Drops wire subs past `MAX_PER_CHANNEL` per source (Pacifica rejects them anyway), with a warning.
fn cap_per_channel(wire: BTreeSet<String>) -> BTreeSet<String> {
    let mut per: HashMap<String, usize> = HashMap::new();
    let mut dropped = 0;
    let kept = wire
        .into_iter()
        .filter(|s| {
            let source = serde_json::from_str::<Value>(s)
                .ok()
                .and_then(|v| v["source"].as_str().map(str::to_owned))
                .unwrap_or_default();
            let n = per.entry(source).or_default();
            *n += 1;
            let keep = *n <= MAX_PER_CHANNEL;
            dropped += usize::from(!keep);
            keep
        })
        .collect();
    if dropped > 0 {
        tracing::warn!(
            dropped,
            max = MAX_PER_CHANNEL,
            "pacifica ws: over the per-channel cap"
        );
    }
    kept
}

/// What the desired subscriptions mean on the wire, plus routing for incoming data.
#[derive(Default)]
pub(crate) struct WsState {
    tickers: HashSet<String>,
    books: HashSet<String>,
    candles: HashSet<(String, String)>,
    trades: HashSet<String>,
    pub account: Option<Pubkey>,
    last_li: HashMap<String, i64>,
    pub acct: AccountState,
    have_info: bool,
    have_positions: bool,
    /// The REST seed landed, so `acct.orders` is the real open-orders list. Until then no
    /// account goes out: an empty list would read as "every order filled".
    seeded: bool,
    /// Order updates streamed while a REST read is in flight: the read may be older than them.
    streamed: Vec<Value>,
    rereading: bool,
    /// Set by `handle` on a subscribe 429; the session takes it and resends slower.
    pub rate_limited: bool,
}

impl WsState {
    /// Sets desired subs; returns the wire `params` set (JSON strings, so diffable).
    pub fn set_desired(&mut self, subs: &[Subscription]) -> BTreeSet<String> {
        self.tickers.clear();
        self.books.clear();
        self.candles.clear();
        self.trades.clear();
        let mut account = None;
        let mut wire = BTreeSet::new();
        for s in subs {
            match s {
                // The shared `prices` channel already carries every symbol: no wire sub.
                Subscription::Ticker { symbol } => {
                    self.tickers.insert(symbol.clone());
                }
                Subscription::Book { symbol } => {
                    self.books.insert(symbol.clone());
                    wire.insert(json!({"source":"book","symbol":symbol,"agg_level":1}).to_string());
                }
                Subscription::Candles { symbol, interval } => {
                    self.candles.insert((symbol.clone(), interval.clone()));
                    wire.insert(
                        json!({"source":"candle","symbol":symbol,"interval":interval}).to_string(),
                    );
                }
                Subscription::Trades { symbol } => {
                    self.trades.insert(symbol.clone());
                    wire.insert(json!({"source":"trades","symbol":symbol}).to_string());
                }
                // ponytail: one account per connection; account_* messages carry no owner, so a
                // second owner can't be told apart. Desk is single-wallet. Add a socket per owner if not.
                Subscription::Account { owner } => {
                    if account.is_none() {
                        account = Some(*owner);
                    } else if account != Some(*owner) {
                        tracing::warn!(%owner, "pacifica ws: only one account stream supported; ignoring");
                    }
                }
            }
        }
        if let Some(owner) = account {
            let a = owner.to_string();
            wire.insert(json!({"source":"account_info","account":a}).to_string());
            wire.insert(json!({"source":"account_positions","account":a}).to_string());
            wire.insert(json!({"source":"account_order_updates","account":a}).to_string());
            wire.insert(json!({"source":"account_leverage","account":a}).to_string());
        }
        if account != self.account {
            self.account = account;
            self.have_info = false;
            self.have_positions = false;
            self.seeded = false;
            self.streamed.clear();
            self.acct.info = Default::default();
            self.acct.positions.clear();
            self.acct.orders.clear();
        }
        // Always on: one sub streams every symbol's ticker (so the server keeps them all) and the
        // account marks (uPnL).
        wire.insert(json!({"source":"prices"}).to_string());
        cap_per_channel(wire)
    }

    /// REST snapshot under whatever the stream already delivered (the stream is newer).
    pub fn seed(&mut self, st: AccountState) {
        if !self.have_info {
            self.acct.info = st.info;
        }
        if !self.have_positions {
            self.acct.positions = st.positions;
        }
        for (symbol, mark) in st.marks {
            self.acct.marks.entry(symbol).or_insert(mark);
        }
        self.acct.leverage = st.leverage;
        self.acct.orders = st.orders;
        for d in std::mem::take(&mut self.streamed) {
            // it parsed when it came in
            let _ = parse::apply_order_updates(&mut self.acct.orders, &d);
        }
        self.have_info = true;
        self.have_positions = true;
        self.seeded = true;
        self.rereading = false;
    }

    fn account_event(&self) -> Option<Event> {
        (self.account.is_some() && self.seeded && self.have_info && self.have_positions)
            .then(|| Event::Account(self.acct.snapshot()))
    }

    #[cfg(test)]
    pub fn handle(&mut self, text: &str) -> Vec<Event> {
        serde_json::from_str(text).map_or(vec![], |v| self.take(&v))
    }

    pub fn take(&mut self, v: &Value) -> Vec<Event> {
        let d = &v["data"];
        match v.get("channel").and_then(Value::as_str) {
            Some("book") => {
                let Some(sym) = d.get("s").and_then(Value::as_str) else {
                    return vec![];
                };
                if !self.books.contains(sym) {
                    return vec![];
                }
                if let Some(li) = d.get("li").and_then(Value::as_i64) {
                    let last = self.last_li.entry(sym.to_string()).or_insert(i64::MIN);
                    if li <= *last {
                        return vec![]; // out of order
                    }
                    *last = li;
                }
                match parse::book(d) {
                    Ok(book) => vec![Event::Book {
                        market_id: Market::make_id(VenueId::Pacifica, sym),
                        book,
                    }],
                    Err(e) => {
                        tracing::warn!(%e, "pacifica ws: bad book");
                        vec![]
                    }
                }
            }
            Some("prices") => {
                let rows = d.as_array().map(Vec::as_slice).unwrap_or_default();
                // Every symbol, wanted or not: the server hub keeps the latest of each.
                let mut out: Vec<Event> = rows
                    .iter()
                    .filter_map(parse::ticker)
                    .map(Event::Ticker)
                    .collect();
                if self.account.is_some() {
                    self.acct.marks.extend(parse::marks(d));
                    out.extend(self.account_event());
                }
                out
            }
            Some("candle") => {
                let (Some(s), Some(i)) = (
                    d.get("s").and_then(Value::as_str),
                    d.get("i").and_then(Value::as_str),
                ) else {
                    return vec![];
                };
                if !self.candles.contains(&(s.to_string(), i.to_string())) {
                    return vec![];
                }
                parse::candle(d)
                    .map(|candle| {
                        vec![Event::Candle {
                            market_id: Market::make_id(VenueId::Pacifica, s),
                            interval: i.to_string(),
                            candle,
                        }]
                    })
                    .unwrap_or_default()
            }
            Some("trades") => {
                let rows = d.as_array().map(Vec::as_slice).unwrap_or_default();
                let Some(sym) = rows
                    .first()
                    .and_then(|r| r.get("s"))
                    .and_then(Value::as_str)
                else {
                    return vec![];
                };
                if !self.trades.contains(sym) {
                    return vec![];
                }
                let trades: Vec<_> = rows.iter().filter_map(parse::trade).collect();
                if trades.is_empty() {
                    return vec![];
                }
                vec![Event::Trades {
                    market_id: Market::make_id(VenueId::Pacifica, sym),
                    trades,
                }]
            }
            Some("account_info") if self.account.is_some() => {
                self.acct.info = parse::info_ws(d);
                self.have_info = true;
                self.account_event().into_iter().collect()
            }
            Some("account_positions") if self.account.is_some() => match parse::positions_ws(d) {
                Ok(p) => {
                    self.acct.positions = p;
                    self.have_positions = true;
                    self.account_event().into_iter().collect()
                }
                Err(e) => {
                    tracing::warn!(%e, "pacifica ws: bad positions");
                    vec![]
                }
            },
            Some("account_order_updates") if self.account.is_some() => {
                match parse::apply_order_updates(&mut self.acct.orders, d) {
                    Ok(()) => {
                        if !self.seeded || self.rereading {
                            self.streamed.push(d.clone());
                        }
                        self.account_event().into_iter().collect()
                    }
                    Err(e) => {
                        tracing::warn!(%e, "pacifica ws: bad orders");
                        vec![]
                    }
                }
            }
            Some(_) => vec![], // subscribe acks, pong
            None => {
                match v.get("code").and_then(Value::as_i64) {
                    Some(429) => self.rate_limited = true,
                    Some(_) => tracing::warn!(%v, "pacifica ws: error"),
                    None => {}
                }
                vec![]
            }
        }
    }
}

enum Exit {
    Done,
    Reconnect { healthy: bool },
}

pub(crate) async fn run(
    p: &Pacifica,
    mut subs: watch::Receiver<Vec<Subscription>>,
    tx: mpsc::Sender<Event>,
) -> Result<()> {
    let mut attempt = 0u32;
    loop {
        match session(p, &mut subs, &tx).await {
            Exit::Done => return Ok(()),
            Exit::Reconnect { healthy } => {
                if status(&tx, VenueStatus::Disconnected).await.is_err() {
                    return Ok(());
                }
                if healthy {
                    attempt = 0;
                }
                let wait = backoff(attempt, random());
                attempt = attempt.saturating_add(1);
                tracing::info!(?wait, "pacifica ws: reconnecting");
                tokio::select! {
                    _ = sleep(wait) => {}
                    _ = tx.closed() => return Ok(()),
                    r = subs.changed() => if r.is_err() { return Ok(()) },
                }
            }
        }
    }
}

async fn status(tx: &mpsc::Sender<Event>, s: VenueStatus) -> std::result::Result<(), ()> {
    tx.send(Event::Status {
        venue: VenueId::Pacifica,
        status: s,
    })
    .await
    .map_err(drop)
}

async fn session(
    p: &Pacifica,
    subs: &mut watch::Receiver<Vec<Subscription>>,
    tx: &mpsc::Sender<Event>,
) -> Exit {
    let Ok(mut req) = p.cfg.ws_url.as_str().into_client_request() else {
        tracing::error!(url = %p.cfg.ws_url, "pacifica ws: bad url");
        return Exit::Reconnect { healthy: false };
    };
    if let Some(k) = p.cfg.api_key.as_deref().and_then(|k| k.parse().ok()) {
        req.headers_mut().insert("PF-API-KEY", k);
    }
    let ws = match tokio_tungstenite::connect_async(req).await {
        Ok((ws, _)) => ws,
        Err(e) => {
            tracing::warn!(%e, "pacifica ws: connect failed");
            return Exit::Reconnect { healthy: false };
        }
    };
    let (mut w, mut r) = ws.split();
    if status(tx, VenueStatus::Ok).await.is_err() {
        return Exit::Done;
    }

    let (_live, mut orders) = p.live.begin();
    // Orders written, waiting for the venue's answer.
    let mut entered: HashMap<String, oneshot::Sender<Value>> = HashMap::new();
    let mut st = WsState::default();
    // `wire`: what we want upstream. `sent`: what we told Pacifica. One message per `gap`
    // closes the difference.
    let mut wire: BTreeSet<String> = BTreeSet::new();
    let mut sent: BTreeSet<String> = BTreeSet::new();
    let mut gap = SUB_GAP;
    let mut next_send = Instant::now();
    let started = Instant::now();
    let mut last_msg = Instant::now();
    let mut stale = false;
    let mut got_any = false;
    // First ping one period in, so it never races the first subscribe.
    let mut ping = interval_at(Instant::now() + PING_EVERY, PING_EVERY);
    let mut check = interval(Duration::from_secs(1));
    let mut changed = true; // apply the current set on connect
    // Single-flight 24h high/low refresh, one symbol at a time.
    let mut hilo_fetch: Option<HiLoFetch<'_>> = None;
    let mut last_hilo: Option<Instant> = None;
    // Runs beside the socket so a slow/queued REST seed never stalls WS reads.
    let mut account_seed: Option<AccountSeed<'_>> = None;
    let mut last_read = Instant::now();

    loop {
        if changed {
            changed = false;
            let desired = subs.borrow_and_update().clone();
            let prev_owner = st.account;
            wire = st.set_desired(&desired);
            p.live.set_owner(st.account);
            // Fresh REST snapshot for a new account stream (and on every reconnect, since state is per session).
            if st.account != prev_owner {
                account_seed = st
                    .account
                    .map(|owner| seed_future(p, owner, Duration::ZERO));
            }
        }
        tokio::select! {
            Some(o) = orders.recv() => {
                if o.may_send() {
                    entered.retain(|_, a| !a.is_closed());
                    entered.insert(o.id, o.answer);
                    if w.send(Message::text(o.text)).await.is_err() {
                        return Exit::Reconnect { healthy: got_any };
                    }
                }
            }
            _ = tokio::time::sleep_until(next_send), if sent != wire => {
                let m = if let Some(s) = sent.difference(&wire).next().cloned() {
                    sent.remove(&s);
                    format!(r#"{{"method":"unsubscribe","params":{s}}}"#)
                } else {
                    let s = wire.difference(&sent).next().cloned().expect("sets differ");
                    let m = format!(r#"{{"method":"subscribe","params":{s}}}"#);
                    sent.insert(s);
                    m
                };
                if w.send(Message::text(m)).await.is_err() {
                    return Exit::Reconnect { healthy: got_any };
                }
                next_send = Instant::now() + gap;
            }
            m = r.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    last_msg = Instant::now();
                    got_any = true;
                    if stale {
                        stale = false;
                        if status(tx, VenueStatus::Ok).await.is_err() { return Exit::Done; }
                    }
                    let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else {
                        tracing::warn!(text = t.as_str(), "pacifica ws: non-json");
                        continue;
                    };
                    if let Some(answer) = v["id"].as_str().and_then(|id| entered.remove(id)) {
                        let _ = answer.send(v);
                        continue;
                    }
                    p.live.note(&v);
                    for mut e in st.take(&v) {
                        if let Event::Account(a) = &e { p.live.set_orders(&a.open_orders); }
                        if let Event::Ticker(t) = &mut e { p.fill_hilo(t); }
                        if tx.send(e).await.is_err() { return Exit::Done; }
                    }
                    if std::mem::take(&mut st.rate_limited) {
                        // The 429 doesn't say which sub it rejected: slow down and send them all
                        // again (a repeat subscribe is harmless).
                        gap = (gap * 2).min(SUB_GAP_MAX);
                        sent.clear();
                        next_send = Instant::now() + gap;
                        tracing::warn!(?gap, "pacifica ws: subscribe rate limited; resending slower");
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return Exit::Reconnect { healthy: got_any },
                Some(Ok(_)) => last_msg = Instant::now(), // ws-level ping/pong
            },
            _ = ping.tick() => {
                if w.send(Message::text(r#"{"method":"ping"}"#)).await.is_err() {
                    return Exit::Reconnect { healthy: got_any };
                }
            }
            _ = check.tick() => {
                let quiet = last_msg.elapsed();
                if quiet > DEAD_AFTER || started.elapsed() > MAX_LIFETIME {
                    return Exit::Reconnect { healthy: got_any };
                }
                if !stale && !sent.is_empty() && quiet > STALE_AFTER {
                    stale = true;
                    if status(tx, VenueStatus::Stale).await.is_err() { return Exit::Done; }
                }
                if st.seeded && account_seed.is_none() && last_read.elapsed() > ACCOUNT_REREAD {
                    st.rereading = true;
                    account_seed = st.account.map(|o| seed_future(p, o, Duration::ZERO));
                }
                let hilo_due = last_hilo.is_none_or(|t| t.elapsed() >= HILO_MIN_GAP);
                if hilo_fetch.is_none() && hilo_due && let Some(sym) = p.hilo.stale(&st.tickers) {
                    last_hilo = Some(Instant::now());
                    hilo_fetch = Some(Box::pin(p.refresh_hilo(sym)));
                }
            }
            (owner, r) = async { account_seed.as_mut().expect("guarded").await }, if account_seed.is_some() => {
                account_seed = None;
                match r {
                    Ok(s) if st.account == Some(owner) => {
                        last_read = Instant::now();
                        st.seed(s);
                        p.live.set_orders(&st.acct.orders);
                        if let Some(e) = st.account_event()
                            && tx.send(e).await.is_err()
                        {
                            return Exit::Done;
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        let retry = seed_retry_after(&e);
                        tracing::warn!(%e, ?retry, "pacifica ws: account seed failed; retrying");
                        account_seed = st.account.map(|o| seed_future(p, o, retry));
                    }
                }
            }
            r = async { hilo_fetch.as_mut().expect("guarded").await }, if hilo_fetch.is_some() => {
                hilo_fetch = None;
                if let Err(e) = r { tracing::debug!(%e, "pacifica 24h high/low load failed"); }
            }
            r = subs.changed() => {
                if r.is_err() {
                    let _ = w.close().await;
                    return Exit::Done;
                }
                changed = true;
            }
            _ = tx.closed() => return Exit::Done,
        }
    }
}

fn seed_retry_after(e: &desk_model::Error) -> Duration {
    match e {
        desk_model::Error::NotOnboarded => NOT_ONBOARDED_RETRY,
        _ => ACCOUNT_SEED_RETRY,
    }
}

fn seed_future(p: &Pacifica, owner: Pubkey, delay: Duration) -> AccountSeed<'_> {
    Box::pin(async move {
        sleep(delay).await;
        let r = tokio::time::timeout(ACCOUNT_SEED_TIMEOUT, p.account_state(&owner)).await;
        (owner, r.unwrap_or(Err(desk_model::Error::Timeout)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_onboarded_seed_retries_slowly() {
        assert_eq!(
            seed_retry_after(&desk_model::Error::NotOnboarded),
            NOT_ONBOARDED_RETRY
        );
        assert_eq!(
            seed_retry_after(&desk_model::Error::Timeout),
            ACCOUNT_SEED_RETRY
        );
    }
    use crate::Config;
    use desk_model::Venue;
    use tokio::net::TcpListener;

    fn book_msg(sym: &str, li: i64, bid: &str) -> String {
        format!(
            r#"{{"channel":"book","data":{{"s":"{sym}","l":[[{{"p":"{bid}","a":"1","n":1}}],[{{"p":"99","a":"2","n":1}}]],"t":1,"li":{li}}}}}"#
        )
    }

    #[test]
    fn backoff_grows_capped_and_jittered() {
        assert_eq!(backoff(0, 0), Duration::from_millis(250));
        assert_eq!(
            backoff(0, u64::MAX),
            Duration::from_millis(250 + u64::MAX % 251)
        );
        assert!(backoff(0, 7) <= Duration::from_millis(500));
        assert_eq!(backoff(3, 0), Duration::from_millis(2000));
        assert_eq!(backoff(20, 0), Duration::from_millis(15_000));
        assert!(backoff(u32::MAX, u64::MAX) <= Duration::from_millis(30_000));
    }

    #[test]
    fn diffs_wire_subscriptions() {
        let mut st = WsState::default();
        let owner = Pubkey([1; 32]);
        let w1 = st.set_desired(&[
            Subscription::Book {
                symbol: "SOL".into(),
            },
            Subscription::Ticker {
                symbol: "BTC".into(),
            },
            Subscription::Ticker {
                symbol: "SOL".into(),
            },
        ]);
        assert_eq!(w1.len(), 2); // book SOL + the shared prices (tickers need no own sub)
        let w2 = st.set_desired(&[
            Subscription::Candles {
                symbol: "SOL".into(),
                interval: "1m".into(),
            },
            Subscription::Account { owner },
            Subscription::Account {
                owner: Pubkey([2; 32]),
            },
        ]);
        assert_eq!(st.account, Some(owner));
        let added: Vec<_> = w2.difference(&w1).collect();
        let removed: Vec<_> = w1.difference(&w2).collect();
        assert_eq!(
            removed,
            [&json!({"source":"book","symbol":"SOL","agg_level":1}).to_string()]
        );
        assert_eq!(added.len(), 5); // candle + account_info/positions/orders/leverage; prices kept
        assert!(w2.contains(&json!({"source":"prices"}).to_string()));
        assert_eq!(
            st.set_desired(&[]),
            BTreeSet::from([json!({"source":"prices"}).to_string()]),
            "prices is always on"
        );
    }

    #[test]
    fn caps_each_channel_at_twenty() {
        let mut st = WsState::default();
        let books: Vec<_> = (0..25)
            .map(|i| Subscription::Book {
                symbol: format!("S{i}"),
            })
            .collect();
        let wire = st.set_desired(&books);
        assert_eq!(wire.len(), MAX_PER_CHANNEL + 1, "20 books + prices");
    }

    #[test]
    fn flags_subscribe_rate_limit() {
        let mut st = WsState::default();
        st.handle(
            r#"{"code":429,"err":"Too many subscribe/unsubscribe messages. Please slow down."}"#,
        );
        assert!(st.rate_limited);
    }

    #[test]
    fn drops_out_of_order_and_unsubscribed() {
        let mut st = WsState::default();
        st.set_desired(&[Subscription::Book {
            symbol: "SOL".into(),
        }]);
        assert_eq!(st.handle(&book_msg("SOL", 10, "98")).len(), 1);
        assert!(st.handle(&book_msg("SOL", 9, "97")).is_empty());
        assert!(st.handle(&book_msg("SOL", 10, "97")).is_empty());
        assert!(st.handle(&book_msg("BTC", 11, "97")).is_empty());
        match &st.handle(&book_msg("SOL", 11, "98.5"))[..] {
            [Event::Book { market_id, book }] => {
                assert_eq!(market_id, "pacifica:SOL");
                assert_eq!(book.bids[0].price, 98.5);
                assert_eq!(book.asks[0].size, 2.0);
            }
            x => panic!("{x:?}"),
        }
        assert!(st.handle(r#"{"channel":"pong"}"#).is_empty());
        assert!(
            st.handle(r#"{"code":400,"err":"Invalid subscription parameters.","t":1}"#)
                .is_empty()
        );
        assert!(st.handle("garbage").is_empty());
    }

    #[test]
    fn routes_trades() {
        let mut st = WsState::default();
        let w = st.set_desired(&[Subscription::Trades {
            symbol: "BTC".into(),
        }]);
        assert!(w.contains(&json!({"source":"trades","symbol":"BTC"}).to_string()));
        // Shape captured live; second row a liquidation.
        let msg = r#"{"channel":"trades","data":[{"h":1,"s":"BTC","a":"0.00025","p":"47314","d":"open_long","tc":"normal","t":1796665046334,"li":1,"it":0},{"h":2,"s":"BTC","a":"1","p":"47000","d":"close_long","tc":"market_liquidation","t":1796665046335,"li":2,"it":0}]}"#;
        match &st.handle(msg)[..] {
            [Event::Trades { market_id, trades }] => {
                assert_eq!(market_id, "pacifica:BTC");
                assert_eq!(trades[0].side, desk_model::OrderSide::Buy);
                assert!(!trades[0].liquidation);
                assert_eq!(trades[1].side, desk_model::OrderSide::Sell);
                assert!(trades[1].liquidation);
            }
            x => panic!("{x:?}"),
        }
        assert!(st.handle(&msg.replace("BTC", "SOL")).is_empty());
    }

    #[test]
    fn routes_tickers_candles_and_account() {
        let mut st = WsState::default();
        let owner = Pubkey([1; 32]);
        st.set_desired(&[
            Subscription::Ticker {
                symbol: "SOL".into(),
            },
            Subscription::Candles {
                symbol: "SOL".into(),
                interval: "1m".into(),
            },
            Subscription::Account { owner },
        ]);
        let prices = r#"{"channel":"prices","data":[{"symbol":"SOL","mark":"110","funding":"0.0000125","yesterday_price":"100","volume_24h":"5","timestamp":5},{"symbol":"BTC","mark":"50000"}]}"#;
        // No account event until both info and positions arrived.
        let ev = st.handle(prices);
        assert!(
            matches!(&ev[..], [Event::Ticker(t), Event::Ticker(_)] if t.market_id == "pacifica:SOL"),
            "every symbol, held or not"
        );
        assert!(st.handle(r#"{"channel":"account_info","data":{"b":"1000","ae":"1010","as":"900","mu":"100"}}"#).is_empty());
        let positions = r#"{"channel":"account_positions","data":[{"s":"SOL","d":"bid","a":"1","p":"100","m":"0","i":false,"l":null,"li":3}]}"#;
        assert!(
            st.handle(positions).is_empty(),
            "open orders unknown until the REST seed: no account yet"
        );
        st.seed(AccountState::default());
        match &st.account_event().into_iter().collect::<Vec<_>>()[..] {
            [Event::Account(a)] => {
                assert_eq!(a.equity_usd, 1010.0);
                assert_eq!(a.positions[0].u_pnl, 10.0);
            }
            x => panic!("{x:?}"),
        }
        let ev = st.handle(r#"{"channel":"account_order_updates","data":[{"i":9,"I":"c","s":"SOL","d":"ask","ip":"130","a":"1","f":"0","os":"open","ct":1}]}"#);
        assert!(matches!(&ev[..], [Event::Account(a)] if a.open_orders[0].venue_order_id == "9"));
        // Price tick re-emits the account with the new mark.
        let ev = st.handle(&prices.replace("\"110\"", "\"120\""));
        assert!(matches!(ev.last(), Some(Event::Account(a)) if a.positions[0].u_pnl == 20.0));
        let ev = st.handle(r#"{"channel":"candle","data":{"t":1796601600000,"T":1796601660000,"s":"SOL","i":"1m","o":"1","c":"2","h":"3","l":"0.5","v":"10","n":3}}"#);
        assert!(
            matches!(&ev[..], [Event::Candle { interval, candle, .. }] if interval == "1m" && candle.time == 1796601600)
        );
        assert!(st.handle(r#"{"channel":"candle","data":{"t":1,"s":"SOL","i":"5m","o":"1","c":"2","h":"3","l":"0.5","v":"10"}}"#).is_empty());
        // Dropping the account sub clears its state.
        st.set_desired(&[]);
        assert!(
            st.handle(r#"{"channel":"account_info","data":{"b":"1"}}"#)
                .is_empty()
        );
    }

    #[test]
    fn prices_emit_every_symbol_without_a_ticker_sub() {
        let mut st = WsState::default();
        let prices = r#"{"channel":"prices","data":[{"symbol":"SOL","mark":"59.7","yesterday_price":"50","timestamp":5},{"symbol":"BTC","mark":"47000","yesterday_price":"46000","timestamp":5}]}"#;
        let out = st.handle(prices);
        assert_eq!(
            out.len(),
            2,
            "nobody subscribed, both still come out for the hub"
        );
        assert!(
            matches!(&out[0], Event::Ticker(t) if t.market_id == "pacifica:SOL" && t.mark == Some(59.7))
        );
    }

    #[test]
    fn seed_keeps_streamed_account_parts() {
        let mut st = WsState::default();
        st.set_desired(&[Subscription::Account {
            owner: Pubkey([1; 32]),
        }]);
        st.handle(r#"{"channel":"account_info","data":{"b":"5","ae":"7","as":"6","mu":"1"}}"#);
        st.handle(r#"{"channel":"prices","data":[{"symbol":"SOL","mark":"120"}]}"#);
        st.seed(AccountState {
            info: parse::Info {
                equity: 1.0,
                ..Default::default()
            },
            marks: HashMap::from([("SOL".into(), 100.0), ("BTC".into(), 1.0)]),
            ..Default::default()
        });
        assert_eq!(st.acct.info.equity, 7.0);
        assert_eq!(st.acct.marks["SOL"], 120.0);
        assert_eq!(st.acct.marks["BTC"], 1.0);
        assert!(st.account_event().is_some());
    }

    /// Updates that land while REST answers are newer than that answer.
    #[test]
    fn seed_keeps_streamed_order_updates() {
        let mut st = WsState::default();
        st.set_desired(&[Subscription::Account {
            owner: Pubkey([1; 32]),
        }]);
        let update = |id: u64, status: &str| {
            json!({"channel":"account_order_updates","data":[{"i":id,"s":"SOL","d":"ask","ip":"1",
                   "a":"1","f":"0","os":status,"ot":"stop_market","sp":"9","r":true,"ct":1}]})
            .to_string()
        };
        let mut listed = vec![];
        let rows = json!([{"i":1,"s":"SOL","d":"ask","a":"1","os":"open"}]);
        parse::apply_order_updates(&mut listed, &rows).unwrap();
        let rest = || AccountState {
            orders: listed.clone(),
            ..Default::default()
        };
        let ids = |st: &WsState| -> Vec<String> {
            let o = st.acct.orders.iter();
            o.map(|o| o.venue_order_id.clone()).collect()
        };
        st.handle(&update(1, "cancelled"));
        st.handle(&update(2, "open"));
        st.seed(rest());
        assert_eq!(ids(&st), ["2"], "1 was a ghost, 2 was lost");
        assert!(st.acct.orders[0].is_protective());
        // the periodic read wins over the past, not over what streams meanwhile
        st.rereading = true;
        st.handle(&update(3, "open"));
        st.seed(rest());
        assert_eq!(ids(&st), ["1", "3"]);
    }

    /// Fake server: conn 1 sends a book, goes silent (→ Stale), closes (→ Disconnected);
    /// client reconnects and resubscribes on conn 2.
    #[tokio::test]
    async fn stale_disconnect_reconnect_with_fake_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut subs_seen = vec![];
            for conn in 0..2 {
                let (sock, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
                let Some(Ok(Message::Text(t))) = ws.next().await else {
                    panic!("no subscribe")
                };
                subs_seen.push(t.to_string());
                ws.send(Message::text(book_msg("SOL", 10 + conn, "98")))
                    .await
                    .unwrap();
                ws.send(Message::text(book_msg("SOL", 5, "1")))
                    .await
                    .unwrap(); // stale li, dropped
                if conn == 0 {
                    sleep(STALE_AFTER + Duration::from_secs(2)).await;
                    ws.close(None).await.unwrap();
                } else {
                    sleep(Duration::from_secs(1)).await;
                }
            }
            subs_seen
        });

        let p = Pacifica::new(Config {
            ws_url: url,
            rest_url: "http://127.0.0.1:9".into(),
            ..Config::default()
        });
        let (stx, srx) = watch::channel(vec![Subscription::Book {
            symbol: "SOL".into(),
        }]);
        let (tx, mut rx) = mpsc::channel(64);
        let client = tokio::spawn(async move { p.run(srx, tx).await });

        let mut seen = vec![];
        while seen
            .iter()
            .filter(|s: &&String| s.starts_with("book"))
            .count()
            < 2
        {
            let e = tokio::time::timeout(Duration::from_secs(20), rx.recv())
                .await
                .expect("event")
                .expect("open");
            seen.push(match e {
                Event::Book { book, .. } => format!("book {}", book.bids[0].price),
                Event::Status { status, .. } => format!("{status:?}"),
                x => format!("{x:?}"),
            });
        }
        assert_eq!(
            seen,
            ["Ok", "book 98", "Stale", "Disconnected", "Ok", "book 98"]
        );
        drop(stx);
        tokio::time::timeout(Duration::from_secs(5), client)
            .await
            .expect("run returns")
            .unwrap()
            .unwrap();
        let subs = server.await.unwrap();
        assert!(
            subs.iter()
                .all(|s| s.contains(r#""method":"subscribe""#) && s.contains(r#""source":"book""#)),
            "{subs:?}"
        );
    }
}
