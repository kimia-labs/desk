//! Algo orders (Chase, TWAP, Chase TWAP, Swarm, Scale Side, Trail) run as one tokio task each.
//!
//! - The runner is venue-agnostic: it places child orders through `desk_model::Venue` with the
//!   signer handed to it at start/resume, and drops that signer when the task ends (done,
//!   cancelled, failed or paused). Nothing signs for a paused algo.
//! - Quotes and own open orders come from `Feeds`, which the app fills from its stream.
//! - Every change is sent on the channel returned by `Runner::new` so the app can push it to the
//!   UI and persist it. Saved algos come back as `Paused`; only the user resumes them.

mod exec;
pub mod plan;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_model::{
    Book, Decimal, Error, Market, OrderSide, Pubkey, Result, Signer, Venue, VenueAccount, VenueId,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use plan::{Rng, dec, floor_to, uuid};

const TWAP_MIN_SECS: u64 = 5 * 60;
const TWAP_MAX_SECS: u64 = 12 * 60 * 60;
const MAX_SLICES: u32 = 1_000;
const MAX_JITTER_PCT: u8 = 50;
const MAX_LOTS: u32 = 50;
const TRAIL_MIN_BPS: u32 = 10;
const SCALE_MIN_ORDERS: u32 = 2;
const SCALE_MAX_ORDERS: u32 = 50;
const MAX_CHASE_BPS: u32 = 5_000;
/// Offset + range must stay under 100% or buy prices go negative.
const MAX_LADDER_BPS: u32 = 9_000;
const SETTLE_POLL: Duration = Duration::from_millis(20);
/// An account snapshot older than the order must not make it look gone.
const FORGET_AFTER_MS: i64 = 60_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AlgoSpec {
    pub venue: VenueId,
    /// Canonical perp symbol ("SOL").
    pub symbol: String,
    pub side: OrderSide,
    /// Total, base units. Rounded down to the lot on start.
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub size: Decimal,
    #[serde(default)]
    pub reduce_only: bool,
    pub kind: AlgoKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum AlgoKind {
    /// One post-only limit on the own-side best quote, re-quoted when it moves a tick.
    Chase {
        /// Stop when the quote moves this far against the start quote ("Chase To").
        #[cfg_attr(feature = "ts", ts(optional = nullable))]
        max_distance_bps: Option<u32>,
        #[cfg_attr(feature = "ts", ts(optional = nullable))]
        timeout_secs: Option<u64>,
    },
    Twap {
        schedule: Schedule,
        slice: TwapSlice,
    },
    /// TWAP whose slices are chases lasting `chase_pct` of the interval.
    ChaseTwap {
        schedule: Schedule,
        chase_pct: u8,
        /// What happens to a slice's unfilled part when its chase ends. The last slice always
        /// goes to market.
        fallback: Fallback,
        #[cfg_attr(feature = "ts", ts(optional = nullable))]
        max_distance_bps: Option<u32>,
    },
    /// All lots sent at once as market orders.
    Swarm { lots: u32, irregular: bool },
    /// A fixed ladder on one side: below the bid for buys, above the ask for sells.
    ScaleSide {
        orders: u32,
        /// Gap from the quote to the nearest order.
        offset_bps: u32,
        /// From the nearest to the farthest order.
        range_bps: u32,
        price_curve: Curve,
        size_curve: Curve,
        post_only: bool,
    },
    /// Moves the open position's venue stop-loss this far behind the best price seen, only ever
    /// tighter. The stop lives on the venue: if the app dies, the last one still protects. It
    /// rests there before the algo runs; when that fails, nothing starts.
    Trail { distance_bps: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Schedule {
    pub duration_secs: u64,
    pub slices: u32,
    /// Each fire time moves by a random ±this % of the interval. 0 = off.
    pub jitter_pct: u8,
    /// Random slice sizes (0.5–1.5× the even share).
    pub irregular: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum TwapSlice {
    Market,
    /// IOC limit at the far touch: fills what is there, never walks the book.
    Touch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Fallback {
    Market,
    AddToNext,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Shape {
    Linear,
    Cubic,
    Exponential,
}

/// Skew 0..=1: 0 bunches toward the quote, 1 toward the far end. Ignored for linear.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Curve {
    pub shape: Shape,
    pub skew: f64,
}

impl Curve {
    pub const LINEAR: Self = Self {
        shape: Shape::Linear,
        skew: 0.5,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum AlgoStatus {
    Running,
    /// Not trading, no orders resting, no signer held. `algo_resume` needs a fresh Touch ID.
    /// Exception: one restored after a crash, or paused while its orders couldn't be cancelled
    /// (Desk locked, venue down), keeps them until resumed or cancelled. Its message says so.
    Paused,
    Done,
    Cancelled,
    Failed,
}

impl AlgoStatus {
    /// Still owns work: persisted and restored.
    pub fn is_live(self) -> bool {
        matches!(self, Self::Running | Self::Paused)
    }
}

/// The child limit order an algo has on the book.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Resting {
    pub venue_order_id: String,
    pub client_id: String,
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub price: Decimal,
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub size: Decimal,
    /// Filled so far (already counted in `AlgoState::filled`).
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub filled: Decimal,
    /// Seen in an account snapshot: from then on, missing from the book = ask the venue.
    pub seen: bool,
    /// Unix ms; 0 when saved by an older Desk.
    #[serde(default)]
    pub placed_at: i64,
}

/// Progress and everything needed to resume. Streamed as `{"type":"algo","data":...}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields = nullable))]
pub struct AlgoState {
    pub id: String,
    pub spec: AlgoSpec,
    pub status: AlgoStatus,
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub filled: Decimal,
    pub avg_price: Option<f64>,
    /// Child orders sent; also the next child client-id sequence number.
    pub child_orders: u32,
    pub slices_done: u32,
    pub resting: Option<Resting>,
    /// Scale Side orders still on the book, cancelled with the algo.
    #[serde(default)]
    pub ladder: Vec<Resting>,
    /// Chase start quote, kept so "Chase To" survives pause/resume.
    #[cfg_attr(feature = "ts", ts(as = "Option<String>"))]
    pub anchor: Option<Decimal>,
    /// The stop this trail set on the venue, removed when the position closes. None while a
    /// tighter one the user set protects the position.
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(as = "Option<String>"))]
    pub stop: Option<Decimal>,
    pub message: Option<String>,
    /// Unix ms.
    pub started_at: i64,
    pub updated_at: i64,
}

/// Best bid / ask from the venue book.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quote {
    pub bid: Decimal,
    pub ask: Decimal,
}

impl Quote {
    pub fn from_book(b: &Book) -> Option<Self> {
        Some(Self {
            bid: dec(b.bids.first()?.price),
            ask: dec(b.asks.first()?.price),
        })
    }
}

/// Tick, lot and minimum order of one perp market, as exact decimals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarketRules {
    pub tick: Decimal,
    pub lot: Decimal,
    pub min_size: Decimal,
}

impl MarketRules {
    pub fn from_market(m: &Market) -> Result<Self> {
        let lot = m
            .lot
            .ok_or_else(|| reject(format!("{}: algos need a perp market", m.id)))?;
        Ok(Self {
            tick: dec(m.tick).normalize(),
            lot: dec(lot).normalize(),
            min_size: dec(m.min_size.unwrap_or(0.0)).normalize(),
        })
    }

    pub fn min_order(&self) -> Decimal {
        self.lot.max(self.min_size)
    }
}

/// What a running algo trades with. The signer lives exactly as long as the algo's task.
#[derive(Clone)]
pub struct Exec {
    pub venue: Arc<dyn Venue>,
    pub signer: Arc<dyn Signer>,
    pub owner: Pubkey,
    pub rules: MarketRules,
}

pub fn venue_name(v: VenueId) -> &'static str {
    match v {
        VenueId::Pacifica => "Pacifica",
        VenueId::Phoenix => "Phoenix",
        VenueId::JupiterPredict => "Jupiter",
        VenueId::Hyperliquid => "Hyperliquid",
        VenueId::Solana => "Solana",
    }
}

fn reject(message: String) -> Error {
    Error::Rejected {
        code: "algo".into(),
        message,
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<()> {
    if ok { Ok(()) } else { Err(reject(why())) }
}

fn check_schedule(s: &Schedule, size: Decimal, rules: &MarketRules) -> Result<()> {
    check(
        (TWAP_MIN_SECS..=TWAP_MAX_SECS).contains(&s.duration_secs),
        || "duration must be 5 minutes to 12 hours".into(),
    )?;
    check((1..=MAX_SLICES).contains(&s.slices), || {
        format!("slices must be 1 to {MAX_SLICES}")
    })?;
    check(s.jitter_pct <= MAX_JITTER_PCT, || {
        format!("jitter must be at most {MAX_JITTER_PCT}%")
    })?;
    check_lots(size, s.slices, rules)
}

fn check_lots(size: Decimal, n: u32, rules: &MarketRules) -> Result<()> {
    check(size / Decimal::from(n) >= rules.min_order(), || {
        format!(
            "{size} over {n} parts is below the minimum order {}",
            rules.min_order()
        )
    })
}

fn check_bps(bps: Option<u32>) -> Result<()> {
    check(bps.is_none_or(|b| (1..=MAX_CHASE_BPS).contains(&b)), || {
        format!("chase limit must be 1 to {MAX_CHASE_BPS} bps")
    })
}

fn check_curve(c: &Curve) -> Result<()> {
    check((0.0..=1.0).contains(&c.skew), || {
        "skew must be 0 to 1".into()
    })
}

impl AlgoSpec {
    /// Refuses specs the runner can't execute safely; returns the size rounded to the lot.
    pub fn validate(&self, rules: &MarketRules) -> Result<Decimal> {
        check(self.venue.is_perp(), || {
            "algos run on perp venues only".into()
        })?;
        let size = floor_to(self.size, rules.lot);
        check(size >= rules.min_order(), || {
            format!(
                "size {} is below the minimum order {}",
                self.size,
                rules.min_order()
            )
        })?;
        match &self.kind {
            AlgoKind::Chase {
                max_distance_bps,
                timeout_secs,
            } => {
                check_bps(*max_distance_bps)?;
                check(timeout_secs.is_none_or(|t| t > 0), || {
                    "timeout must be positive".into()
                })?;
            }
            AlgoKind::Twap { schedule, .. } => check_schedule(schedule, size, rules)?,
            AlgoKind::ChaseTwap {
                schedule,
                chase_pct,
                max_distance_bps,
                ..
            } => {
                check_schedule(schedule, size, rules)?;
                check((1..=100).contains(chase_pct), || {
                    "chase duration must be 1 to 100% of the interval".into()
                })?;
                check_bps(*max_distance_bps)?;
            }
            AlgoKind::Swarm { lots, .. } => {
                check((1..=MAX_LOTS).contains(lots), || {
                    format!("lots must be 1 to {MAX_LOTS}")
                })?;
                check_lots(size, *lots, rules)?;
            }
            AlgoKind::ScaleSide {
                orders,
                offset_bps,
                range_bps,
                price_curve,
                size_curve,
                ..
            } => {
                check(
                    (SCALE_MIN_ORDERS..=SCALE_MAX_ORDERS).contains(orders),
                    || format!("orders must be {SCALE_MIN_ORDERS} to {SCALE_MAX_ORDERS}"),
                )?;
                check(
                    *range_bps > 0 && offset_bps + range_bps <= MAX_LADDER_BPS,
                    || "range must be positive and offset + range at most 90%".into(),
                )?;
                check_curve(price_curve)?;
                check_curve(size_curve)?;
                check_lots(size, *orders, rules)?;
            }
            AlgoKind::Trail { distance_bps } => {
                check(
                    (TRAIL_MIN_BPS..=MAX_CHASE_BPS).contains(distance_bps),
                    || "trailing distance must be 0.1% to 50%".into(),
                )?;
                check(self.reduce_only, || {
                    "a trailing stop only closes a position".into()
                })?;
            }
        }
        Ok(size)
    }
}

impl AlgoState {
    fn has_orders(&self) -> bool {
        self.resting.is_some() || !self.ladder.is_empty()
    }

    /// Worth keeping across a restart: it can go on, or it left orders on the venue.
    pub fn is_saved(&self) -> bool {
        self.status.is_live() || self.has_orders()
    }

    /// Each order it has on the book: "buy 1 SOL at 100".
    pub fn order_lines(&self) -> Vec<String> {
        let side = match self.spec.side {
            OrderSide::Buy => "buy",
            OrderSide::Sell => "sell",
        };
        (self.resting.iter())
            .chain(&self.ladder)
            .map(|r| {
                let left = (r.size - r.filled).normalize();
                let price = r.price.normalize();
                format!("{side} {left} {} at {price}", self.spec.symbol)
            })
            .collect()
    }

    fn new(id: String, spec: AlgoSpec) -> Self {
        let now = now_ms();
        Self {
            id,
            spec,
            status: AlgoStatus::Running,
            filled: Decimal::ZERO,
            avg_price: None,
            child_orders: 0,
            slices_done: 0,
            resting: None,
            ladder: vec![],
            anchor: None,
            stop: None,
            message: None,
            started_at: now,
            updated_at: now,
        }
    }
}

/// A quote and when it arrived.
#[derive(Debug, Clone, Copy)]
struct Stamped {
    quote: Quote,
    at: Instant,
}

type QuoteFeed = watch::Sender<Option<Stamped>>;

/// Latest quote per market and latest account per venue, fed by the app's stream.
#[derive(Default)]
pub struct Feeds {
    quotes: Mutex<HashMap<(VenueId, String), QuoteFeed>>,
    accounts: Mutex<HashMap<VenueId, watch::Sender<Option<VenueAccount>>>>,
}

impl Feeds {
    /// Kept for every streamed book, so an algo started on a watched market quotes at once.
    pub fn book(&self, venue: VenueId, symbol: &str, book: &Book) {
        let stamped = Quote::from_book(book).map(|quote| Stamped {
            quote,
            at: Instant::now(),
        });
        lock(&self.quotes)
            .entry((venue, symbol.to_owned()))
            .or_insert_with(|| watch::channel(None).0)
            .send_replace(stamped);
    }

    /// The venue's books stopped (disconnect): its cached quotes are no longer prices.
    pub fn clear_venue(&self, venue: VenueId) {
        for ((v, _), feed) in lock(&self.quotes).iter() {
            if *v == venue {
                feed.send_replace(None);
            }
        }
    }

    pub fn account(&self, a: &VenueAccount) {
        lock(&self.accounts)
            .entry(a.venue)
            .or_insert_with(|| watch::channel(None).0)
            .send_replace(Some(a.clone()));
    }

    /// Another wallet: the last one's positions must not steer its algos.
    fn clear_accounts(&self) {
        for feed in lock(&self.accounts).values() {
            feed.send_replace(None);
        }
    }

    fn quotes(&self, venue: VenueId, symbol: &str) -> watch::Receiver<Option<Stamped>> {
        lock(&self.quotes)
            .entry((venue, symbol.to_owned()))
            .or_insert_with(|| watch::channel(None).0)
            .subscribe()
    }

    fn account_rx(&self, venue: VenueId) -> watch::Receiver<Option<VenueAccount>> {
        lock(&self.accounts)
            .entry(venue)
            .or_insert_with(|| watch::channel(None).0)
            .subscribe()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    Run,
    Pause,
    Cancel,
}

struct Entry {
    state: AlgoState,
    /// Some while the task runs.
    ctl: Option<watch::Sender<Control>>,
}

struct Shared {
    algos: Mutex<HashMap<String, Entry>>,
    feeds: Feeds,
    changes: mpsc::UnboundedSender<AlgoState>,
    /// True while Desk is about to lock: algos pull their opening orders and wait.
    locking: watch::Sender<bool>,
    /// Algos that did.
    standing: Mutex<HashSet<String>>,
}

impl Shared {
    fn stood_by(&self, id: &str) {
        lock(&self.standing).insert(id.to_owned());
    }

    fn publish(&self, state: &AlgoState, task_ended: bool) {
        if let Some(e) = lock(&self.algos).get_mut(&state.id) {
            e.state = state.clone();
            if task_ended {
                e.ctl = None;
            }
        }
        let _ = self.changes.send(state.clone());
    }
}

pub struct Runner {
    shared: Arc<Shared>,
}

impl Runner {
    /// The receiver gets every state change, in order.
    pub fn new() -> (Self, mpsc::UnboundedReceiver<AlgoState>) {
        let (changes, rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            algos: Mutex::default(),
            feeds: Feeds::default(),
            changes,
            locking: watch::channel(false).0,
            standing: Mutex::default(),
        });
        (Self { shared }, rx)
    }

    pub fn feeds(&self) -> &Feeds {
        &self.shared.feeds
    }

    /// Saved algos come back paused, never trading on their own.
    pub fn restore(&self, saved: Vec<AlgoState>) {
        let mut algos = lock(&self.shared.algos);
        for mut state in saved.into_iter().filter(AlgoState::is_saved) {
            if state.status == AlgoStatus::Running {
                state.status = AlgoStatus::Paused;
                state.message = Some(if state.has_orders() {
                    "restored after restart with orders still on the book: resume to manage them, \
                     or cancel them from Orders"
                        .into()
                } else {
                    "restored after restart: resume to continue".into()
                });
            }
            algos.insert(state.id.clone(), Entry { state, ctl: None });
        }
    }

    /// Drops every algo and takes over `saved` (another wallet's). Only while none runs.
    pub fn replace(&self, saved: Vec<AlgoState>) {
        lock(&self.shared.algos).clear();
        self.shared.feeds.clear_accounts();
        self.restore(saved);
    }

    /// Must be called inside a tokio runtime. A trailing stop first gets its stop onto the
    /// venue; any failure there is this call's error and no algo exists.
    pub async fn start(&self, mut spec: AlgoSpec, exec: Exec) -> Result<AlgoState> {
        spec.size = spec.validate(&exec.rules)?;
        let mut rng = Rng::from_entropy();
        let mut state = AlgoState::new(uuid(rng.next_u64(), rng.next_u64()), spec);
        check_alone(&lock(&self.shared.algos), &state.spec)?;
        check(exec::protect(&mut state, &exec).await?, || {
            format!("no open {} position to protect", state.spec.symbol)
        })?;
        let mut algos = lock(&self.shared.algos);
        check_alone(&algos, &state.spec)?;
        Ok(self.spawn(&mut algos, state, exec))
    }

    /// Check and spawn under one lock, so two concurrent resumes can't both start a task.
    pub async fn resume(&self, id: &str, exec: Exec) -> Result<AlgoState> {
        let paused = |algos: &HashMap<String, Entry>| {
            let e = algos.get(id).ok_or_else(|| unknown(id))?;
            check(
                e.state.status == AlgoStatus::Paused && e.ctl.is_none(),
                || format!("algo is {:?}, not paused", e.state.status),
            )?;
            Ok(e.state.clone())
        };
        let mut state = paused(&lock(&self.shared.algos))?;
        // A position closed meanwhile: the task cleans up and ends.
        exec::protect(&mut state, &exec).await?;
        let mut algos = lock(&self.shared.algos);
        paused(&algos)?;
        Ok(self.spawn(&mut algos, state, exec))
    }

    pub fn pause(&self, id: &str) -> Result<()> {
        self.signal(id, Control::Pause)?
            .then_some(())
            .ok_or_else(|| reject("algo is not running".into()))
    }

    /// Running: the task cancels its resting order and ends. Paused: ends at once.
    pub fn cancel(&self, id: &str) -> Result<()> {
        if self.signal(id, Control::Cancel)? {
            return Ok(());
        }
        let mut algos = lock(&self.shared.algos);
        let e = algos.get_mut(id).ok_or_else(|| unknown(id))?;
        if e.state.status != AlgoStatus::Paused {
            return Ok(());
        }
        e.state.status = AlgoStatus::Cancelled;
        let left: Vec<&str> = (e.state.resting.iter().chain(&e.state.ladder))
            .map(|r| r.venue_order_id.as_str())
            .collect();
        if !left.is_empty() {
            e.state.message = Some(format!(
                "orders {} may still rest on the book: cancel them from Orders",
                left.join(", ")
            ));
        }
        e.state.updated_at = now_ms();
        let _ = self.shared.changes.send(e.state.clone());
        Ok(())
    }

    /// Stops every algo that places orders. Trailing stops go on: they only protect, and end by
    /// themselves once the position is closed. Waits up to `within` for orders on their way;
    /// returns the algos still busy then, or with an order left on the venue.
    pub async fn stop_all(&self, within: Duration) -> Vec<AlgoState> {
        let ids: Vec<String> = (self.list().into_iter())
            .filter(|a| a.status.is_live() && !matches!(a.spec.kind, AlgoKind::Trail { .. }))
            .map(|a| a.id)
            .collect();
        for id in &ids {
            let _ = self.cancel(id);
        }
        let give_up = Instant::now() + within;
        loop {
            let left: Vec<AlgoState> = (ids.iter())
                .filter_map(|id| self.get(id))
                .filter(|a| a.status == AlgoStatus::Running || a.has_orders())
                .collect();
            let is_busy = left.iter().any(|a| a.status == AlgoStatus::Running);
            if !is_busy || Instant::now() >= give_up {
                return left;
            }
            tokio::time::sleep(SETTLE_POLL).await;
        }
    }

    /// Call before the keys go: opening orders are pulled while that can still be signed.
    /// Returns the running algos that keep an order on the venue or are still busy. Nothing new
    /// is sent until `lock_done`.
    pub async fn before_lock(&self, within: Duration) -> Vec<AlgoState> {
        lock(&self.shared.standing).clear();
        self.shared.locking.send_replace(true);
        let give_up = Instant::now() + within;
        loop {
            let running: Vec<AlgoState> = (self.list().into_iter())
                .filter(|a| {
                    a.status == AlgoStatus::Running
                        && !matches!(a.spec.kind, AlgoKind::Trail { .. })
                })
                .collect();
            let standing = lock(&self.shared.standing).clone();
            let is_busy = |a: &AlgoState| !standing.contains(&a.id);
            if !running.iter().any(is_busy) || Instant::now() >= give_up {
                let left = running.into_iter();
                return left.filter(|a| a.has_orders() || is_busy(a)).collect();
            }
            tokio::time::sleep(SETTLE_POLL).await;
        }
    }

    pub fn lock_done(&self) {
        self.shared.locking.send_replace(false);
    }

    /// Ended algos drop orders the venue no longer lists, so they aren't reported again.
    pub fn forget_gone(&self, a: &VenueAccount) {
        let is_listed = |r: &Resting| {
            (a.open_orders.iter()).any(|o| {
                o.venue_order_id == r.venue_order_id || o.client_id.as_ref() == Some(&r.client_id)
            })
        };
        for e in lock(&self.shared.algos).values_mut() {
            let s = &mut e.state;
            let is_old = now_ms() - s.updated_at > FORGET_AFTER_MS;
            if s.spec.venue != a.venue || s.status.is_live() || !s.has_orders() || !is_old {
                continue;
            }
            s.resting.take_if(|r| !is_listed(r));
            s.ladder.retain(is_listed);
            if !s.has_orders() {
                let _ = self.shared.changes.send(s.clone());
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<AlgoState> {
        lock(&self.shared.algos).get(id).map(|e| e.state.clone())
    }

    /// Oldest first.
    pub fn list(&self) -> Vec<AlgoState> {
        let mut out: Vec<AlgoState> = lock(&self.shared.algos)
            .values()
            .map(|e| e.state.clone())
            .collect();
        out.sort_by(|a, b| a.started_at.cmp(&b.started_at).then(a.id.cmp(&b.id)));
        out
    }

    /// Markets whose books running algos need.
    pub fn active_markets(&self) -> Vec<(VenueId, String)> {
        let mut out: Vec<(VenueId, String)> = lock(&self.shared.algos)
            .values()
            .filter(|e| e.ctl.is_some())
            .map(|e| (e.state.spec.venue, e.state.spec.symbol.clone()))
            .collect();
        out.sort_by(|a, b| (a.0.as_str(), &a.1).cmp(&(b.0.as_str(), &b.1)));
        out.dedup();
        out
    }

    /// True if a running task got the signal.
    fn signal(&self, id: &str, c: Control) -> Result<bool> {
        let algos = lock(&self.shared.algos);
        let e = algos.get(id).ok_or_else(|| unknown(id))?;
        Ok(e.ctl.as_ref().is_some_and(|tx| tx.send(c).is_ok()))
    }

    fn spawn(
        &self,
        algos: &mut HashMap<String, Entry>,
        mut state: AlgoState,
        exec: Exec,
    ) -> AlgoState {
        state.status = AlgoStatus::Running;
        state.message = state.stop.map(|s| format!("stop at {s}"));
        state.updated_at = now_ms();
        let (ctl, ctl_rx) = watch::channel(Control::Run);
        algos.insert(
            state.id.clone(),
            Entry {
                state: state.clone(),
                ctl: Some(ctl),
            },
        );
        let _ = self.shared.changes.send(state.clone());
        let ctx = exec::Ctx::new(self.shared.clone(), state.clone(), exec, ctl_rx);
        tokio::spawn(exec::drive(ctx));
        state
    }
}

/// Two trails would fight over the position's one stop.
fn check_alone(algos: &HashMap<String, Entry>, spec: &AlgoSpec) -> Result<()> {
    let is_trail = |s: &AlgoSpec| matches!(s.kind, AlgoKind::Trail { .. });
    let twin = algos.values().map(|e| &e.state).any(|s| {
        s.status.is_live()
            && is_trail(&s.spec)
            && (s.spec.venue, &s.spec.symbol, s.spec.side) == (spec.venue, &spec.symbol, spec.side)
    });
    check(!(is_trail(spec) && twin), || {
        "this position already has a trailing stop: cancel it in Algos first".into()
    })
}

fn unknown(id: &str) -> Error {
    reject(format!("no algo {id}"))
}
