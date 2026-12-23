//! WebSocket: one connection, desired-set diffing, own reconnect (the SDK has none).
//!
//! - `l2Book`: full snapshot per message; drop anything not newer than the last (slot, slotIndex).
//! - `marketStatsV2`: one all-markets subscription (~1 Hz), filtered locally to wanted tickers.
//!   Funding fields are in percent (live), so /100 -> fraction.
//! - `traderState`: used only as a trigger; the account is re-read over REST (margin numbers are
//!   HTTP-only), throttled, so delta gaps cannot drift the UI.
//! - `trades`: one message per taker order (`numFills` aggregated), price = quote / base.
//! - Acks arrive as `subscriptionStatus` (docs say `subscriptionConfirmed`).

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use desk_model::{
    Decimal, Error, Event, Market, OrderSide, Pubkey, Result, Subscription, Ticker, Trade, VenueId,
    VenueStatus,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;

use crate::Phoenix;
use crate::rest::{ApiCandle, background, book_to_model, snap, snap_candle, snap_price, snap_size};
use crate::units::Units;

const PING_EVERY: Duration = Duration::from_secs(15);
const STALE_AFTER: Duration = Duration::from_secs(20);
const DEAD_AFTER: Duration = Duration::from_secs(60);
const ACCOUNT_MIN_GAP: Duration = Duration::from_secs(3);
/// An account known to have changed but still unread after this can't be shown as live.
const ACCOUNT_STALE_AFTER: Duration = Duration::from_secs(if cfg!(test) { 4 } else { 15 });
const ACCOUNT_RECONCILE: Duration = Duration::from_secs(60);
const BACKOFF_BASE_MS: u64 = 500;
const BACKOFF_MAX_MS: u64 = 30_000;
const HEALTHY_FOR: Duration = Duration::from_secs(30);
/// Upper bound on one account refresh (REST 429 retries included).
const ACCOUNT_FETCH_TIMEOUT: Duration = Duration::from_secs(20);
/// Min gap between market-meta loads kicked by books with unknown units.
const META_MIN_GAP: Duration = Duration::from_secs(10);
/// Under the 90 s after which an unused RPC connection is dropped.
const WARM_EVERY: Duration = Duration::from_secs(60);

type AccountFetch<'a> = std::pin::Pin<
    Box<
        dyn std::future::Future<Output = Vec<(Pubkey, Result<desk_model::VenueAccount>)>>
            + Send
            + 'a,
    >,
>;
type MetaFetch<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>>;

/// Full-jitter exponential backoff. `jitter` in [0, 1).
pub fn backoff(attempt: u32, jitter: f64) -> Duration {
    let cap = BACKOFF_BASE_MS
        .saturating_mul(1u64 << attempt.min(16))
        .min(BACKOFF_MAX_MS);
    Duration::from_millis(((cap as f64) * jitter.clamp(0.0, 1.0)) as u64 + 100)
}

fn jitter() -> f64 {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    // xorshift the nanos so consecutive calls don't correlate.
    let mut x = n as u64 | 1;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    (x % 10_000) as f64 / 10_000.0
}

// ---------- desired subscriptions ----------

#[derive(Debug, Default, PartialEq)]
pub struct Desired {
    /// Wire subscription JSON keyed by its canonical string.
    pub wire: HashMap<String, Value>,
    pub tickers: HashSet<String>,
    pub owners: HashSet<Pubkey>,
}

pub fn desired(subs: &[Subscription]) -> Desired {
    let mut d = Desired::default();
    let mut add = |v: Value| {
        d.wire.insert(v.to_string(), v);
    };
    for s in subs {
        match s {
            Subscription::Ticker { symbol } => {
                d.tickers.insert(symbol.clone());
            }
            Subscription::Book { symbol } => add(json!({"channel": "l2Book", "coin": symbol})),
            Subscription::Candles { symbol, interval } => {
                add(json!({"channel": "candles", "symbol": symbol, "timeframe": interval}))
            }
            Subscription::Trades { symbol } => {
                add(json!({"channel": "trades", "marketSymbol": symbol}))
            }
            Subscription::Account { owner } => {
                d.owners.insert(*owner);
                add(
                    json!({"channel": "traderState", "authority": owner.to_string(), "traderPdaIndex": 0}),
                )
            }
        }
    }
    if !d.tickers.is_empty() {
        add(json!({"channel": "marketStatsV2"}));
    }
    d
}

/// (to subscribe, to unsubscribe)
pub fn diff(
    active: &HashMap<String, Value>,
    want: &HashMap<String, Value>,
) -> (Vec<Value>, Vec<Value>) {
    let add = want
        .iter()
        .filter(|(k, _)| !active.contains_key(*k))
        .map(|(_, v)| v.clone())
        .collect();
    let del = active
        .iter()
        .filter(|(k, _)| !want.contains_key(*k))
        .map(|(_, v)| v.clone())
        .collect();
    (add, del)
}

fn frame(kind: &str, sub: &Value) -> Message {
    Message::Text(
        json!({"type": kind, "subscription": sub})
            .to_string()
            .into(),
    )
}

// ---------- inbound ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsRow {
    pub symbol: String,
    pub timestamp: i64,
    pub mark_price: f64,
    #[serde(default)]
    pub oracle_price: f64,
    pub prev_day_mark_price: f64,
    pub day_volume_usd: f64,
    /// Base units (dayVolumeBase/dayVolumeUsd ratio says so), not USD.
    #[serde(default)]
    pub open_interest: f64,
    /// Hourly, in percent.
    pub current_funding_rate: f64,
    /// 8h, in percent.
    pub eight_hour_funding_rate: f64,
}

impl StatsRow {
    pub fn to_ticker(&self) -> Ticker {
        let f = self.current_funding_rate / 100.0;
        Ticker {
            market_id: Market::make_id(VenueId::Phoenix, &self.symbol),
            last: self.mark_price,
            mark: Some(self.mark_price),
            change24h: if self.prev_day_mark_price > 0.0 {
                self.mark_price / self.prev_day_mark_price - 1.0
            } else {
                0.0
            },
            // Filled from cached 1h candles (`HiLoCache`); stats feed has none.
            high24h: None,
            low24h: None,
            volume24h: Some(self.day_volume_usd),
            open_interest_usd: (self.open_interest > 0.0)
                .then_some(self.open_interest * self.mark_price),
            funding_long: Some(f),
            funding_short: Some(-f),
            index_price: (self.oracle_price > 0.0).then_some(self.oracle_price),
            next_funding_at: None,
            market_cap_usd: None,
            fdv_usd: None,
            liquidity_usd: None,
            updated_at: self.timestamp * 1000,
        }
    }

    /// Live data is percent with 8h = 8 × hourly. If this breaks, units changed upstream.
    pub fn funding_units_ok(&self) -> bool {
        (self.eight_hour_funding_rate - 8.0 * self.current_funding_rate).abs()
            <= 1e-6 + 0.05 * self.eight_hour_funding_rate.abs()
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradeRow {
    /// Unix seconds, as a string.
    pub timestamp: String,
    /// Taker: "bid" | "ask".
    pub side: String,
    pub base_amount: f64,
    pub quote_amount: f64,
}

/// Stats tickers with `last` driven by the live book mid (stats are ~1 Hz mark only).
#[derive(Default)]
struct LiveTickers {
    stats: HashMap<String, Ticker>,
    mids: HashMap<String, f64>,
}

impl LiveTickers {
    fn on_stats(&mut self, symbol: &str, mut t: Ticker) -> Ticker {
        self.stats.insert(symbol.to_string(), t.clone());
        if let Some(mid) = self.mids.get(symbol) {
            t.last = *mid;
        }
        t
    }

    /// A ticker only when the mid moved and the symbol's stats are known.
    fn on_mid(&mut self, symbol: &str, mid: f64, now_ms: i64) -> Option<Ticker> {
        if self.mids.insert(symbol.to_string(), mid) == Some(mid) {
            return None;
        }
        let mut t = self.stats.get(symbol)?.clone();
        t.last = mid;
        t.updated_at = now_ms;
        Some(t)
    }
}

/// Top-of-book mid on the half-tick grid.
fn book_mid(b: &desk_model::Book, u: &Units) -> Option<f64> {
    let mid = (b.bids.first()?.price + b.asks.first()?.price) / 2.0;
    Some(snap(mid, u.tick_usd() / Decimal::TWO))
}

fn snap_trade(t: Trade, u: &Units) -> Trade {
    Trade {
        price: snap_price(t.price, u),
        size: snap_size(t.size, u),
        ..t
    }
}

impl TradeRow {
    pub fn to_model(&self) -> Option<Trade> {
        (self.base_amount > 0.0).then(|| Trade {
            price: self.quote_amount / self.base_amount,
            size: self.base_amount,
            side: if self.side == "bid" {
                OrderSide::Buy
            } else {
                OrderSide::Sell
            },
            time: self.timestamp.parse::<i64>().unwrap_or(0) * 1000,
            liquidation: false,
            usd: None,
            trader: None,
            tx: None,
        })
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "channel")]
pub enum WsMsg {
    #[serde(rename = "l2Book", rename_all = "camelCase")]
    Book {
        coin: String,
        slot: u64,
        #[serde(default)]
        slot_index: u32,
        bids: Vec<(f64, f64)>,
        asks: Vec<(f64, f64)>,
    },
    #[serde(rename = "candle", alias = "candles")]
    Candle {
        symbol: String,
        timeframe: String,
        candle: ApiCandle,
    },
    #[serde(rename = "marketStatsV2")]
    Stats { stats: Vec<StatsRow> },
    #[serde(rename = "trades")]
    Trades {
        symbol: String,
        trades: Vec<TradeRow>,
    },
    #[serde(rename = "traderState")]
    Trader { authority: String },
    #[serde(rename = "subscriptionStatus")]
    Ack { status: String },
    #[serde(rename = "error")]
    Error { error: String },
    #[serde(other)]
    Other,
}

pub fn parse(text: &str) -> Option<WsMsg> {
    serde_json::from_str(text).ok()
}

// ---------- one-shot ----------

pub async fn snapshot_tickers(url: &str) -> Result<Vec<Ticker>> {
    let fut = async {
        let (mut ws, _) = tokio_tungstenite::connect_async(url)
            .await
            .map_err(|e| Error::Network(e.to_string()))?;
        ws.send(frame("subscribe", &json!({"channel": "marketStatsV2"})))
            .await
            .map_err(|e| Error::Network(e.to_string()))?;
        while let Some(m) = ws.next().await {
            let m = m.map_err(|e| Error::Network(e.to_string()))?;
            if let Message::Text(t) = m
                && let Some(WsMsg::Stats { stats }) = parse(&t)
            {
                let _ = ws.close(None).await;
                if let Some(bad) = stats.iter().find(|s| !s.funding_units_ok()) {
                    tracing::warn!(symbol = %bad.symbol, "phoenix funding units look changed");
                }
                return Ok(stats.iter().map(StatsRow::to_ticker).collect());
            }
        }
        Err(Error::Network("ws closed before stats".into()))
    };
    tokio::time::timeout(Duration::from_secs(10), fut)
        .await
        .map_err(|_| Error::Timeout)?
}

// ---------- supervisor ----------

enum Exit {
    Done,
    Reconnect,
}

pub async fn run(
    px: &Phoenix,
    mut subs: watch::Receiver<Vec<Subscription>>,
    tx: mpsc::Sender<Event>,
) -> Result<()> {
    let mut attempt = 0u32;
    loop {
        let started = Instant::now();
        match session(px, &mut subs, &tx).await {
            Exit::Done => return Ok(()),
            Exit::Reconnect => {
                if tx.send(status(VenueStatus::Disconnected)).await.is_err() {
                    return Ok(());
                }
                attempt = reset_attempt(attempt, started.elapsed());
                let wait = backoff(attempt, jitter());
                attempt = attempt.saturating_add(1);
                tracing::info!(?wait, attempt, "phoenix ws reconnecting");
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    r = subs.changed() => if r.is_err() { return Ok(()) },
                }
            }
        }
    }
}

/// Backoff only resets after a session that stayed up a while; a server that sends one
/// message and drops must not cause a tight reconnect loop.
pub fn reset_attempt(attempt: u32, lived: Duration) -> u32 {
    if lived >= HEALTHY_FOR { 0 } else { attempt }
}

fn status(s: VenueStatus) -> Event {
    Event::Status {
        venue: VenueId::Phoenix,
        status: s,
    }
}

async fn session(
    px: &Phoenix,
    subs: &mut watch::Receiver<Vec<Subscription>>,
    tx: &mpsc::Sender<Event>,
) -> Exit {
    let (ws, _) = match tokio_tungstenite::connect_async(&px.cfg.ws_url).await {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(%e, "phoenix ws connect failed");
            return Exit::Reconnect;
        }
    };
    let (mut sink, mut stream) = ws.split();
    let mut active: HashMap<String, Value> = HashMap::new();
    let mut want = desired(&subs.borrow_and_update());
    let mut last_book: HashMap<String, (u64, u32)> = HashMap::new();
    let mut live = LiveTickers::default();
    let mut last_msg = Instant::now();
    let mut healthy = false;
    let mut stale = false;
    // Account refresh bookkeeping: owners needing a REST re-read, and when we last read.
    let mut dirty: HashSet<Pubkey> = want.owners.clone();
    let mut last_account = Instant::now() - ACCOUNT_RECONCILE;
    // When the read that hasn't succeeded yet was first tried.
    let mut unread_since: Option<Instant> = None;
    // Runs concurrently with the socket so slow/429'd REST never stalls WS reads.
    let mut fetching: Option<AccountFetch<'_>> = None;
    // Single-flight meta load; books drop until units cached.
    let mut meta_fetch: Option<MetaFetch<'_>> = None;
    let mut need_meta = false;
    let mut last_meta: Option<Instant> = None;
    // Single-flight 24h high/low refresh, one symbol at a time.
    let mut hilo_fetch: Option<MetaFetch<'_>> = None;
    let mut warming: Option<MetaFetch<'_>> = None;
    let mut last_warm: Option<Instant> = None;
    let mut ping = tokio::time::interval(PING_EVERY);
    let mut tick = tokio::time::interval(Duration::from_secs(1));

    macro_rules! send {
        ($m:expr) => {
            if sink.send($m).await.is_err() {
                return Exit::Reconnect;
            }
        };
    }
    macro_rules! emit {
        ($e:expr) => {
            if tx.send($e).await.is_err() {
                return Exit::Done;
            }
        };
    }

    loop {
        // Reconcile subscriptions with the desired set.
        let (add, del) = diff(&active, &want.wire);
        for v in del {
            send!(frame("unsubscribe", &v));
            active.remove(&v.to_string());
        }
        for v in add {
            send!(frame("subscribe", &v));
            active.insert(v.to_string(), v);
        }

        tokio::select! {
            r = subs.changed() => {
                if r.is_err() { return Exit::Done; }
                want = desired(&subs.borrow_and_update());
                dirty.extend(want.owners.iter().copied());
                last_book.retain(|k, _| want.wire.contains_key(&json!({"channel": "l2Book", "coin": k}).to_string()));
                live.mids.retain(|k, _| last_book.contains_key(k));
            }
            _ = ping.tick() => send!(Message::Ping(Vec::new().into())),
            _ = tick.tick() => {
                let idle = last_msg.elapsed();
                if idle > DEAD_AFTER { return Exit::Reconnect; }
                // prices flowing says nothing about the account, which is read over REST
                let now_stale = idle > STALE_AFTER
                    || !want.owners.is_empty() && unread_since.is_some_and(|t| t.elapsed() > ACCOUNT_STALE_AFTER);
                if healthy && std::mem::replace(&mut stale, now_stale) != now_stale {
                    emit!(status(if now_stale { VenueStatus::Stale } else { VenueStatus::Ok }));
                }
                if last_account.elapsed() >= ACCOUNT_RECONCILE {
                    dirty.extend(want.owners.iter().copied());
                }
                if !want.owners.is_empty() && warming.is_none() && last_warm.is_none_or(|t| t.elapsed() >= WARM_EVERY) {
                    last_warm = Some(Instant::now());
                    warming = Some(Box::pin(async { px.rpc.warm().await; Ok(()) }));
                }
                if hilo_fetch.is_none() && let Some(sym) = px.hilo.stale(&want.tickers) {
                    hilo_fetch = Some(Box::pin(background(px.refresh_hilo(sym))));
                }
                if fetching.is_none() && !dirty.is_empty() && last_account.elapsed() >= ACCOUNT_MIN_GAP {
                    last_account = Instant::now();
                    unread_since.get_or_insert(last_account);
                    let owners: Vec<Pubkey> = std::mem::take(&mut dirty).into_iter().filter(|o| want.owners.contains(o)).collect();
                    fetching = Some(Box::pin(async move {
                        let mut out = Vec::with_capacity(owners.len());
                        for o in owners {
                            out.push((o, tokio::time::timeout(ACCOUNT_FETCH_TIMEOUT, px.fetch_account(&o)).await.unwrap_or(Err(Error::Timeout))));
                        }
                        out
                    }));
                }
            }
            r = async { meta_fetch.as_mut().expect("guarded").await }, if meta_fetch.is_some() => {
                meta_fetch = None;
                if let Err(e) = r { tracing::warn!(%e, "phoenix market meta load failed"); }
            }
            r = async { hilo_fetch.as_mut().expect("guarded").await }, if hilo_fetch.is_some() => {
                hilo_fetch = None;
                if let Err(e) = r { tracing::debug!(%e, "phoenix 24h high/low load failed"); }
            }
            _ = async { warming.as_mut().expect("guarded").await }, if warming.is_some() => warming = None,
            accounts = async { fetching.as_mut().expect("guarded").await }, if fetching.is_some() => {
                fetching = None;
                let mut failed = false;
                for (owner, r) in accounts {
                    match r {
                        Ok(a) => emit!(Event::Account(a)),
                        Err(Error::NotOnboarded) => {}
                        Err(e) => {
                            tracing::warn!(%e, "phoenix account refresh failed; retrying");
                            failed = true;
                            dirty.insert(owner);
                        }
                    }
                }
                if !failed { unread_since = None; }
            }
            m = stream.next() => {
                let Some(Ok(m)) = m else { return Exit::Reconnect; };
                last_msg = Instant::now();
                if !std::mem::replace(&mut healthy, true) {
                    emit!(status(VenueStatus::Ok));
                }
                let text = match m {
                    Message::Text(t) => t,
                    Message::Ping(p) => { send!(Message::Pong(p)); continue; }
                    Message::Close(_) => return Exit::Reconnect,
                    _ => continue,
                };
                for e in handle(px, &text, &want, &mut last_book, &mut live, &mut dirty, &mut need_meta) {
                    emit!(e);
                }
                if std::mem::take(&mut need_meta) && meta_fetch.is_none() && last_meta.is_none_or(|t| t.elapsed() >= META_MIN_GAP) {
                    last_meta = Some(Instant::now());
                    meta_fetch = Some(Box::pin(background(px.refresh_meta())));
                }
            }
        }
    }
}

fn handle(
    px: &Phoenix,
    text: &str,
    want: &Desired,
    last_book: &mut HashMap<String, (u64, u32)>,
    live: &mut LiveTickers,
    dirty: &mut HashSet<Pubkey>,
    need_meta: &mut bool,
) -> Vec<Event> {
    let Some(msg) = parse(text) else {
        tracing::debug!(len = text.len(), "phoenix ws: unparsed message");
        return vec![];
    };
    match msg {
        WsMsg::Book {
            coin,
            slot,
            slot_index,
            bids,
            asks,
        } => {
            let Some(u) = px.cached_units(&coin) else {
                *need_meta = true;
                return vec![];
            };
            if !accept_book(last_book, &coin, slot, slot_index) {
                return vec![];
            }
            let now = now_ms();
            let book = book_to_model(&bids, &asks, &u, now);
            let best =
                |side: &[desk_model::Level]| side.first().and_then(|l| u.f64_to_ticks(l.price));
            let top = crate::Top {
                bid: best(&book.bids),
                ask: best(&book.asks),
                slot,
                at: std::time::Instant::now(),
            };
            px.tops().insert(coin.clone(), top);
            let ticker = want
                .tickers
                .contains(&coin)
                .then(|| book_mid(&book, &u))
                .flatten()
                .and_then(|mid| live.on_mid(&coin, mid, now))
                .map(|mut t| {
                    px.hilo.fill(&coin, &mut t);
                    Event::Ticker(t)
                });
            let mut out = vec![Event::Book {
                market_id: Market::make_id(VenueId::Phoenix, &coin),
                book,
            }];
            out.extend(ticker);
            out
        }
        WsMsg::Candle {
            symbol,
            timeframe,
            candle,
        } => {
            let mut candle = candle.to_model(1);
            if let Some(u) = px.cached_units(&symbol) {
                candle = snap_candle(candle, &u);
            }
            vec![Event::Candle {
                market_id: Market::make_id(VenueId::Phoenix, &symbol),
                interval: timeframe,
                candle,
            }]
        }
        WsMsg::Stats { stats } => stats
            .iter()
            .filter(|s| want.tickers.contains(&s.symbol))
            .map(|s| {
                let mut t = live.on_stats(&s.symbol, s.to_ticker());
                px.hilo.fill(&s.symbol, &mut t);
                px.fill_next_funding(&s.symbol, &mut t);
                Event::Ticker(t)
            })
            .collect(),
        WsMsg::Trades { symbol, trades } => {
            let key = json!({"channel": "trades", "marketSymbol": symbol}).to_string();
            let units = px.cached_units(&symbol);
            let trades: Vec<_> = trades
                .iter()
                .filter_map(TradeRow::to_model)
                .map(|t| match &units {
                    Some(u) => snap_trade(t, u),
                    None => t,
                })
                .collect();
            if !want.wire.contains_key(&key) || trades.is_empty() {
                return vec![];
            }
            vec![Event::Trades {
                market_id: Market::make_id(VenueId::Phoenix, &symbol),
                trades,
            }]
        }
        WsMsg::Trader { authority } => {
            if let Ok(pk) = Pubkey::from_base58(&authority) {
                dirty.insert(pk);
            }
            vec![]
        }
        WsMsg::Ack { status } => {
            tracing::debug!(%status, "phoenix ws ack");
            vec![]
        }
        WsMsg::Error { error } => {
            tracing::warn!(%error, "phoenix ws error");
            vec![]
        }
        WsMsg::Other => vec![],
    }
}

/// Monotonic (slot, slotIndex) guard per coin.
pub fn accept_book(
    last: &mut HashMap<String, (u64, u32)>,
    coin: &str,
    slot: u64,
    idx: u32,
) -> bool {
    match last.get(coin) {
        Some(prev) if *prev >= (slot, idx) => false,
        _ => {
            last.insert(coin.to_string(), (slot, idx));
            true
        }
    }
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_caps_and_jitters() {
        assert_eq!(backoff(0, 0.0), Duration::from_millis(100));
        assert_eq!(backoff(0, 0.999_9), Duration::from_millis(599));
        assert_eq!(backoff(3, 0.5), Duration::from_millis(2_100));
        assert_eq!(backoff(40, 0.999_9), Duration::from_millis(30_097));
        let j = jitter();
        assert!((0.0..1.0).contains(&j));
    }

    #[test]
    fn desired_and_diff() {
        let owner = Pubkey([1; 32]);
        let subs = vec![
            Subscription::Ticker {
                symbol: "SOL".into(),
            },
            Subscription::Ticker {
                symbol: "BTC".into(),
            },
            Subscription::Book {
                symbol: "SOL".into(),
            },
            Subscription::Candles {
                symbol: "SOL".into(),
                interval: "1m".into(),
            },
            Subscription::Account { owner },
        ];
        let d = desired(&subs);
        assert_eq!(d.wire.len(), 4, "one shared marketStatsV2 for both tickers");
        assert!(
            d.wire
                .values()
                .any(|v| v["channel"] == "traderState" && v["traderPdaIndex"] == 0)
        );
        let (add, del) = diff(&HashMap::new(), &d.wire);
        assert_eq!((add.len(), del.len()), (4, 0));

        let d2 = desired(&subs[2..3]);
        let (add, del) = diff(&d.wire, &d2.wire);
        assert!(add.is_empty());
        assert_eq!(del.len(), 3);
        assert!(!del.iter().any(|v| v["channel"] == "l2Book"));
        assert_eq!(
            frame("subscribe", &json!({"channel":"l2Book","coin":"SOL"}))
                .into_text()
                .unwrap()
                .as_str(),
            r#"{"subscription":{"channel":"l2Book","coin":"SOL"},"type":"subscribe"}"#
        );
    }

    /// Fake server: each connection reads the subscribe frame, sends one stats message, then
    /// drops. `run` must report Ok -> Ticker -> Disconnected, reconnect, resubscribe, repeat.
    #[tokio::test]
    async fn reconnects_and_resubscribes_against_fake_server() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (sub_tx, mut sub_rx) = mpsc::channel::<String>(8);
        tokio::spawn(async move {
            loop {
                let (sock, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
                if let Some(Ok(Message::Text(t))) = ws.next().await {
                    sub_tx.send(t.to_string()).await.unwrap();
                }
                let stats = r#"{"channel":"marketStatsV2","stats":[{"symbol":"SOL","timestamp":1,"markPrice":60.0,"prevDayMarkPrice":50.0,"dayVolumeUsd":1.0,"currentFundingRate":0.001,"eightHourFundingRate":0.008}]}"#;
                ws.send(Message::Text(stats.into())).await.unwrap();
                drop(ws);
            }
        });
        let px = Phoenix::new(crate::Config {
            ws_url: format!("ws://{addr}"),
            ..Default::default()
        });
        let (_keep, srx) = watch::channel(vec![Subscription::Ticker {
            symbol: "SOL".into(),
        }]);
        let (tx, mut rx) = mpsc::channel(32);
        let check = async {
            let mut seen = Vec::new();
            while seen.len() < 6 {
                match rx.recv().await.unwrap() {
                    Event::Status { status, .. } => seen.push(format!("{status:?}")),
                    Event::Ticker(t) => seen.push(t.market_id),
                    _ => {}
                }
            }
            seen
        };
        let seen = tokio::select! {
            _ = run(&px, srx, tx) => panic!("run exited"),
            s = tokio::time::timeout(Duration::from_secs(10), check) => s.unwrap(),
        };
        assert_eq!(
            seen,
            [
                "Ok",
                "phoenix:SOL",
                "Disconnected",
                "Ok",
                "phoenix:SOL",
                "Disconnected"
            ]
        );
        for _ in 0..2 {
            assert_eq!(
                sub_rx.recv().await.unwrap(),
                r#"{"subscription":{"channel":"marketStatsV2"},"type":"subscribe"}"#
            );
        }
    }

    #[test]
    fn attempt_resets_only_after_long_session() {
        assert_eq!(reset_attempt(5, Duration::from_millis(50)), 5);
        assert_eq!(reset_attempt(5, Duration::from_secs(29)), 5);
        assert_eq!(reset_attempt(5, HEALTHY_FOR), 0);
    }

    /// Account REST hangs (server accepts, never answers); tickers must keep flowing.
    #[tokio::test]
    async fn slow_account_refresh_does_not_stall_socket() {
        let hang = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = hang.local_addr().unwrap();
        tokio::spawn(async move {
            let mut held = Vec::new();
            loop {
                held.push(hang.accept().await.unwrap().0);
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
            let stats = r#"{"channel":"marketStatsV2","stats":[{"symbol":"SOL","timestamp":1,"markPrice":60.0,"prevDayMarkPrice":50.0,"dayVolumeUsd":1.0,"currentFundingRate":0.001,"eightHourFundingRate":0.008}]}"#;
            loop {
                if ws.send(Message::Text(stats.into())).await.is_err() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        let px = Phoenix::new(crate::Config {
            ws_url: format!("ws://{addr}"),
            api_url: format!("http://{api}"),
            ..Default::default()
        });
        let (_keep, srx) = watch::channel(vec![
            Subscription::Ticker {
                symbol: "SOL".into(),
            },
            Subscription::Account {
                owner: Pubkey([2; 32]),
            },
        ]);
        let (tx, mut rx) = mpsc::channel(64);
        let count = async {
            let mut n = 0;
            while n < 15 {
                if let Some(Event::Ticker(_)) = rx.recv().await {
                    n += 1;
                }
            }
        };
        tokio::select! {
            _ = run(&px, srx, tx) => panic!("run exited"),
            r = tokio::time::timeout(Duration::from_secs(4), count) => r.expect("ticker stream stalled behind account REST"),
        }
    }

    /// A failed account read is tried again soon, and meanwhile the account must not look live.
    #[tokio::test]
    async fn a_failed_account_read_is_retried_and_turns_stale() {
        let api = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api_url = format!("http://{}", api.local_addr().unwrap());
        let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = reads.clone();
        tokio::spawn(async move {
            loop {
                drop(api.accept().await);
                seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
            while ws.send(Message::Text("{}".into())).await.is_ok() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        let px = Phoenix::new(crate::Config {
            ws_url: format!("ws://{addr}"),
            api_url,
            ..Default::default()
        });
        let (_keep, srx) = watch::channel(vec![Subscription::Account {
            owner: Pubkey([2; 32]),
        }]);
        let (tx, mut rx) = mpsc::channel(64);
        let stale = async {
            loop {
                if let Some(Event::Status { status, .. }) = rx.recv().await
                    && status == VenueStatus::Stale
                {
                    return;
                }
            }
        };
        tokio::select! {
            _ = run(&px, srx, tx) => panic!("run exited"),
            r = tokio::time::timeout(Duration::from_secs(12), stale) => r.expect("never stale"),
        }
        assert!(
            reads.load(std::sync::atomic::Ordering::SeqCst) >= 2,
            "retried"
        );
    }

    /// Meta REST hangs; a burst of books must start at most one load and not stall the socket.
    #[tokio::test]
    async fn books_without_units_fetch_meta_once() {
        let hang = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = hang.local_addr().unwrap();
        let (conn_tx, mut conn_rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut held = Vec::new();
            loop {
                held.push(hang.accept().await.unwrap().0);
                conn_tx.send(()).unwrap();
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (sock, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
            for i in 0..20 {
                let book = format!(
                    r#"{{"channel":"l2Book","coin":"SOL","timestamp":1,"slot":{i},"slotIndex":0,"bids":[[61.0,1.0]],"asks":[[61.1,1.0]]}}"#
                );
                ws.send(Message::Text(book.into())).await.unwrap();
            }
            let stats = r#"{"channel":"marketStatsV2","stats":[{"symbol":"SOL","timestamp":1,"markPrice":60.0,"prevDayMarkPrice":50.0,"dayVolumeUsd":1.0,"currentFundingRate":0.001,"eightHourFundingRate":0.008}]}"#;
            ws.send(Message::Text(stats.into())).await.unwrap();
            std::future::pending::<()>().await;
        });
        let px = Phoenix::new(crate::Config {
            ws_url: format!("ws://{addr}"),
            api_url: format!("http://{api}"),
            ..Default::default()
        });
        let (_keep, srx) = watch::channel(vec![
            Subscription::Ticker {
                symbol: "SOL".into(),
            },
            Subscription::Book {
                symbol: "SOL".into(),
            },
        ]);
        let (tx, mut rx) = mpsc::channel(64);
        let until_ticker = async {
            loop {
                match rx.recv().await.unwrap() {
                    Event::Ticker(_) => return,
                    Event::Book { .. } => panic!("book emitted without units"),
                    _ => {}
                }
            }
        };
        tokio::select! {
            _ = run(&px, srx, tx) => panic!("run exited"),
            r = tokio::time::timeout(Duration::from_secs(4), until_ticker) => r.expect("socket stalled behind meta REST"),
        }
        let mut conns = 0;
        while conn_rx.try_recv().is_ok() {
            conns += 1;
        }
        assert!(conns <= 1, "{conns} meta fetches");
    }

    #[tokio::test]
    async fn run_returns_when_subs_sender_dropped() {
        let px = Phoenix::new(crate::Config {
            ws_url: "ws://127.0.0.1:9".into(),
            ..Default::default()
        });
        let (stx, srx) = watch::channel(vec![]);
        let (tx, _rx) = mpsc::channel(8);
        drop(stx);
        tokio::time::timeout(Duration::from_secs(5), run(&px, srx, tx))
            .await
            .unwrap()
            .unwrap();
    }

    #[test]
    fn book_mid_drives_last_and_mark_stays() {
        let u = Units {
            tick_size: 100,
            base_lots_decimals: 2,
        };
        let book = book_to_model(&[(61.06, 1.0)], &[(61.07, 1.0)], &u, 0);
        let mid = book_mid(&book, &u).unwrap();
        assert_eq!(mid, 61.065);

        let mut live = LiveTickers::default();
        assert!(live.on_mid("SOL", mid, 5).is_none(), "no stats yet");
        let stats = r#"{"symbol":"SOL","timestamp":1,"markPrice":60.0,"prevDayMarkPrice":50.0,"dayVolumeUsd":1.0,"currentFundingRate":0.001,"eightHourFundingRate":0.008}"#;
        let row: StatsRow = serde_json::from_str(stats).unwrap();
        let t = live.on_stats("SOL", row.to_ticker());
        assert_eq!((t.last, t.mark), (61.065, Some(60.0)));
        assert!(live.on_mid("SOL", mid, 6).is_none(), "unchanged mid");
        let t = live.on_mid("SOL", 61.07, 7).unwrap();
        assert_eq!((t.last, t.mark, t.updated_at), (61.07, Some(60.0), 7));
        let trade = snap_trade(
            TradeRow {
                timestamp: "1".into(),
                side: "bid".into(),
                base_amount: 0.3,
                quote_amount: 18.333,
            }
            .to_model()
            .unwrap(),
            &u,
        );
        assert_eq!((trade.price, trade.size), (61.11, 0.3));
    }

    #[test]
    fn book_guard_drops_old_and_equal() {
        let mut m = HashMap::new();
        assert!(accept_book(&mut m, "SOL", 10, 5));
        assert!(!accept_book(&mut m, "SOL", 10, 5));
        assert!(!accept_book(&mut m, "SOL", 9, 100));
        assert!(accept_book(&mut m, "SOL", 10, 6));
        assert!(accept_book(&mut m, "BTC", 1, 0));
    }

    /// Shapes captured live (trimmed).
    #[test]
    fn parses_live_messages() {
        let ack = r#"{"channel":"subscriptionStatus","status":"subscribed","subscription":{"channel":"l2Book","coin":"SOL"},"clientId":"56fc150f"}"#;
        assert!(matches!(parse(ack), Some(WsMsg::Ack { status }) if status == "subscribed"));
        let book = r#"{"channel":"l2Book","coin":"SOL","timestamp":1796653048,"slot":478617536,"slotIndex":378,"bids":[[61.06,58.0]],"asks":[[61.07,144.13]]}"#;
        assert!(matches!(
            parse(book),
            Some(WsMsg::Book {
                slot: 478617536,
                slot_index: 378,
                ..
            })
        ));
        let candle = r#"{"channel":"candle","candle":{"time":1796653020,"low":61.06,"high":61.06,"open":61.06,"close":61.06,"markOpen":61.06,"volume":0.04,"volumeQuote":2.4424,"tradeCount":1},"symbol":"SOL","timeframe":"1m"}"#;
        match parse(candle) {
            Some(WsMsg::Candle {
                candle, timeframe, ..
            }) => {
                assert_eq!(timeframe, "1m");
                assert_eq!(candle.to_model(1).time, 1796653020);
            }
            m => panic!("{m:?}"),
        }
        let trades = r#"{"channel":"trades","symbol":"SOL","trades":[{"slot":"478674048","slotIndex":144,"timestamp":"1796665073","symbol":"SOL","taker":"4GV5","tradeSequenceNumber":"2484058","side":"bid","baseLotsFilled":"946","quoteLotsFilled":"566843200","feeInQuoteLots":"198396","baseAmount":9.46,"quoteAmount":566.8432,"numFills":1}]}"#;
        match parse(trades) {
            Some(WsMsg::Trades { symbol, trades }) => {
                assert_eq!(symbol, "SOL");
                let t = trades[0].to_model().unwrap();
                assert_eq!(t.side, OrderSide::Buy);
                assert_eq!(t.time, 1796665073000);
                assert!((t.price - 59.92).abs() < 1e-9);
            }
            m => panic!("{m:?}"),
        }
        let err = r#"{"channel":"error","error":"unknown variant","code":400}"#;
        assert!(matches!(parse(err), Some(WsMsg::Error { .. })));
        let ts = r#"{"channel":"traderState","authority":"DuyJffWSmNtaauW2UDiULLUeT1J57UQWphUoZCwvvDdm","traderPdaIndex":0,"slot":1,"messageType":"delta","deltas":[]}"#;
        assert!(matches!(parse(ts), Some(WsMsg::Trader { .. })));
        assert!(matches!(
            parse(r#"{"channel":"exchange"}"#),
            Some(WsMsg::Other)
        ));
    }

    /// Sign pinned by live probe 2026-12-08: across 115 markets the rate follows the premium
    /// (26/27 strong cases agree), so positive = longs pay, same as Pacifica.
    #[test]
    fn funding_sign_follows_premium() {
        for (rate, mark, oracle) in [(0.006996, 285.86, 285.01), (-0.008521, 82.15, 82.28)] {
            let s = format!(
                r#"{{"channel":"marketStatsV2","stats":[{{"symbol":"X","timestamp":1,"markPrice":{mark},"oraclePrice":{oracle},"prevDayMarkPrice":1,"dayVolumeUsd":1,"currentFundingRate":{rate},"eightHourFundingRate":{}}}]}}"#,
                rate * 8.0
            );
            let Some(WsMsg::Stats { stats }) = parse(&s) else {
                panic!()
            };
            let t = stats[0].to_ticker();
            let premium = t.mark.unwrap() - t.index_price.unwrap();
            assert_eq!(t.funding_long.unwrap() > 0.0, premium > 0.0, "{s}");
        }
    }

    #[test]
    fn stats_to_ticker_percent_to_fraction() {
        let s = r#"{"channel":"marketStatsV2","slot":1,"slotIndex":2,"stats":[{"cumulativeFundingQuoteLotsPerBaseLot":"-6356","symbol":"ZRO","timestamp":1796653048,"openInterest":68230.7,"markPrice":0.6831,"midPrice":0.6836,"oraclePrice":0.6839,"prevDayMarkPrice":0.7036,"dayVolumeUsd":60852.83,"dayVolumeBase":86882.9,"currentFundingRate":-0.004817905300997087,"eightHourFundingRate":-0.0385432424079767,"annualizedFundingRate":-42.20485043673449}]}"#;
        let Some(WsMsg::Stats { stats }) = parse(s) else {
            panic!()
        };
        assert!(stats[0].funding_units_ok());
        let t = stats[0].to_ticker();
        assert_eq!(t.market_id, "phoenix:ZRO");
        assert!((t.funding_long.unwrap() + 0.00004817905300997087).abs() < 1e-15);
        assert_eq!(t.funding_short, t.funding_long.map(|f| -f));
        assert!((t.change24h - (0.6831 / 0.7036 - 1.0)).abs() < 1e-12);
        assert_eq!(t.updated_at, 1796653048000);
        assert!((t.open_interest_usd.unwrap() - 68230.7 * 0.6831).abs() < 1e-6);
        assert_eq!(t.index_price, Some(0.6839));
    }
}
