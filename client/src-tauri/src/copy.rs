//! Copy trading: follows public wallets and repeats their trades within hard caps. Solana spot
//! swaps are read from the chain and copied with USDC; Hyperliquid perp fills come from its
//! public API and are copied on Hyperliquid.
//!
//! The rules that keep the money safe:
//! - Caps live here, not in the window. What a trade spends is on disk before it is sent.
//! - A source trade is noted as seen before it is copied, so it is copied at most once, and a
//!   failed copy is not tried again.
//! - Only trades made while Desk runs and the follow is on count. Older ones are never replayed.
//! - Exits only sell what was copied from the same wallet.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use desk_engine::algo::plan::{dec, float, floor_to};
use desk_engine::pair::new_id;
use desk_model::{
    Decimal, Error, OrderKind, OrderRequest, OrderResult, OrderSide, OrderStatus, Pubkey, Result,
    Side, Size, SpotMoney, SpotQuote, SpotQuoteRequest, TpSl,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::app::{App, unix_ms};
use crate::auto::{Check, World, check_quote, effective, reason};
use crate::dto::{PriorityFee, SwapOutcome};
use crate::files;
use crate::guard::day_start;
use crate::order_log::{OrderFrom, sent_from};

pub(crate) mod source;

pub(crate) const FILE: &str = "copy.json";
const EVERY: Duration = Duration::from_secs(5);
const MAX_FOLLOWS: usize = 5;
/// A trade noticed later than this is not copied: the price is gone.
const LATE_MS: i64 = 90_000;
/// How far back the source is asked; what is older is not even listed.
const LOOK_BACK_MS: i64 = 10 * 60_000;
/// Seen trades are kept far longer than they can come back.
const KEEP_SEEN_MS: i64 = 60 * 60_000;
const KEEP_LOG: usize = 200;
const MIN_USD: f64 = 1.0;
const MAX_SLIPPAGE_BPS: u32 = 500;
/// Of a buy, lost if it were sold right away: more means the token can hardly be sold.
const MAX_ROUND_TRIP: f64 = 0.1;
const MAX_STOP_PCT: f64 = 50.0;
/// Closing at least this share is closing all.
const ALL: f64 = 0.999;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CopySource {
    /// Spot swaps of a Solana wallet.
    Solana,
    /// Perp trades of a Hyperliquid account.
    Hyperliquid,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum CopySize {
    /// USD per trade.
    Fixed(f64),
    /// Percent of what they trade.
    Percent(f64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CopyConfig {
    pub source: CopySource,
    pub address: String,
    pub name: String,
    pub size: CopySize,
    /// USD. Perps count with their full size, not their margin.
    pub max_trade_usd: f64,
    /// USD a day (UTC), across new trades.
    pub max_day_usd: f64,
    /// USD in copied trades that are still open, at what they cost.
    pub max_open_usd: f64,
    /// How far the price may be from theirs, percent.
    pub max_drift_pct: f64,
    pub slippage_bps: u32,
    /// Also copy their sells and closes.
    pub copy_exits: bool,
    /// Perps: how far the price may go against the position before a stop-loss closes it,
    /// percent of what it cost on average. None, also in follows saved before this was here: no
    /// stop-loss.
    #[serde(default)]
    pub stop_loss_pct: Option<f64>,
    /// Mints, tickers or coins never bought.
    pub blocklist: Vec<String>,
    /// Priority fee of the swaps.
    pub fee: PriorityFee,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum CopyStatus {
    Skipped,
    /// On its way.
    Sending,
    Copied,
    /// Nothing was traded.
    Failed,
    /// Sent, outcome not known. Counts as spent and is never sent again.
    Unknown,
}

/// One trade of a followed wallet and what Desk did with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CopyEntry {
    pub id: String,
    pub follow_id: String,
    /// Unix ms of their trade.
    pub at: i64,
    /// "Buy BONK", "Close SOL long".
    pub what: String,
    /// Of Desk's own trade.
    pub usd: Option<f64>,
    pub status: CopyStatus,
    pub note: Option<String>,
    /// Mint or coin.
    #[serde(default)]
    pub symbol: String,
    /// It opens or adds.
    #[serde(default)]
    pub opens: bool,
    /// Perps: long side. Spot: always.
    #[serde(default)]
    pub long: bool,
    /// Quote id of the swap, or client id of the order.
    #[serde(default)]
    pub order_id: Option<String>,
}

/// A follow as the window shows it.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CopyFollow {
    pub id: String,
    pub config: CopyConfig,
    pub on: bool,
    pub spent_today_usd: f64,
    pub open_usd: f64,
    /// Why their trades can't be read right now.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CopyState {
    pub follows: Vec<CopyFollow>,
    /// Newest first.
    pub log: Vec<CopyEntry>,
}

/// What Desk holds because of one follow.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Held {
    amount: f64,
    cost_usd: f64,
    long: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Follow {
    id: String,
    config: CopyConfig,
    on: bool,
    /// `day_start` that `spent_usd` belongs to.
    day: i64,
    spent_usd: f64,
    held: HashMap<String, Held>,
    /// Their trades already dealt with, and when they were made.
    seen: Vec<(String, i64)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Saved {
    follows: Vec<Follow>,
    log: Vec<CopyEntry>,
}

#[derive(Default)]
struct State {
    /// The wallet folder `saved` belongs to.
    dir: PathBuf,
    saved: Saved,
    /// When each follow began to listen in this run of Desk.
    since: HashMap<String, i64>,
    problems: HashMap<String, String>,
}

/// A trade of a followed wallet.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Did {
    /// They gave or got `stable` dollars plus `sol` for `amount` of the token.
    Swap {
        mint: String,
        is_buy: bool,
        amount: f64,
        stable: f64,
        sol: f64,
        /// Sells: of what they held.
        share: f64,
    },
    Perp {
        coin: String,
        long: bool,
        opens: bool,
        size: f64,
        px: f64,
        /// Closes: of their position.
        share: f64,
        /// They turned around: this is the closing half.
        flips: bool,
    },
    /// A trade Desk doesn't copy, and why.
    Other(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Seen {
    pub key: String,
    pub at_ms: i64,
    /// None: not a trade.
    pub did: Option<Did>,
}

/// A Hyperliquid market now, and Desk's own position there (short: negative).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PerpNow {
    pub bid: f64,
    pub ask: f64,
    pub lot: f64,
    pub min_size: f64,
    pub min_usd: f64,
    pub held: f64,
}

#[async_trait]
pub(crate) trait CopyWorld: World {
    /// Their trades since `since_ms` that aren't in `known`.
    async fn recent(
        &self,
        source: CopySource,
        address: &str,
        since_ms: i64,
        known: &HashSet<String>,
    ) -> Result<Vec<Seen>>;
    /// Ticker, and whether Jupiter flags the token as suspicious.
    async fn token(&self, mint: &str) -> Result<(String, bool)>;
    async fn perp(&self, coin: &str) -> Result<PerpNow>;
    async fn perp_order(&self, req: &OrderRequest) -> Result<OrderResult>;
    /// One stop-loss for the whole position, in place of those it has.
    async fn perp_stop(&self, coin: &str, long: bool, at: Decimal) -> Result<()>;
    async fn perp_status(&self, client_id: &str) -> Result<Option<OrderResult>>;
    /// Keeps the wallet of `dir` in use while the answer lives. None: it changed.
    fn stay(&self, dir: &Path) -> Option<Box<dyn Send>>;
}

fn reject(message: impl Into<String>) -> Error {
    Error::Rejected {
        code: "copy".into(),
        message: message.into(),
    }
}

impl CopyConfig {
    fn check(&self) -> Result<()> {
        let is_address = match self.source {
            CopySource::Solana => Pubkey::from_base58(&self.address).is_ok(),
            CopySource::Hyperliquid => (self.address.strip_prefix("0x"))
                .is_some_and(|h| h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit())),
        };
        if !is_address {
            return Err(reject("that is not an address of this kind"));
        }
        let above_0 = |x: f64| x.is_finite() && x > 0.0;
        let size = match self.size {
            CopySize::Fixed(usd) => usd,
            CopySize::Percent(pct) if pct > 100.0 => {
                return Err(reject("copy at most 100% of their size"));
            }
            CopySize::Percent(pct) => pct,
        };
        let caps = [self.max_trade_usd, self.max_day_usd, self.max_open_usd];
        if !above_0(size) || !caps.iter().all(|c| above_0(*c)) {
            return Err(reject("every amount has to be above 0"));
        }
        if self.max_trade_usd > self.max_day_usd || self.max_trade_usd > self.max_open_usd {
            return Err(reject(
                "the most per trade can't be over the most per day or the most open",
            ));
        }
        if !(above_0(self.max_drift_pct) && self.max_drift_pct <= 20.0) {
            return Err(reject(
                "the price difference must be above 0 and at most 20%",
            ));
        }
        if !(1..=MAX_SLIPPAGE_BPS).contains(&self.slippage_bps) {
            return Err(reject("slippage must be 0.01% to 5%"));
        }
        if let Some(pct) = self.stop_loss_pct {
            if self.source == CopySource::Solana {
                return Err(reject("only copied perps can have a stop-loss"));
            }
            if !(above_0(pct) && pct <= MAX_STOP_PCT) {
                return Err(reject("the stop-loss must be above 0 and at most 50%"));
            }
        }
        crate::spot::check_fee(self.fee)
    }

    fn blocks(&self, names: &[&str]) -> bool {
        (self.blocklist.iter()).any(|b| {
            names
                .iter()
                .any(|n| b.trim().eq_ignore_ascii_case(n.trim()))
        })
    }

    /// USD to trade for their trade of `theirs`.
    fn amount(&self, theirs: f64) -> f64 {
        let want = match self.size {
            CopySize::Fixed(usd) => usd,
            CopySize::Percent(pct) => theirs * pct / 100.0,
        };
        want.min(self.max_trade_usd)
    }
}

/// `pct` of the price against a position that opened at `entry`. The venue rounds it to its steps.
fn stop_at(entry: f64, pct: f64, long: bool) -> Decimal {
    let part = if long { -pct } else { pct };
    dec(entry * (1.0 + part / 100.0))
}

/// The stop-loss closes the whole position, so all of it has to be this follow's.
fn check_own(c: &CopyConfig, h: Option<&Held>, m: &PerpNow, long: bool) -> Check<()> {
    let own = h.filter(|h| h.long == long).map_or(0.0, |h| h.amount);
    if c.stop_loss_pct.is_some() && m.held.abs() > own + m.lot / 2.0 {
        return Err(
            "you hold some of it that wasn't copied from this wallet, and the stop-loss would \
             close that too"
                .into(),
        );
    }
    Ok(())
}

/// Off by how much from their price; None when it is within the limit.
fn drift(now: f64, theirs: f64, max_pct: f64) -> Option<String> {
    let moved = (now / theirs - 1.0) * 100.0;
    // not `>`: a price that isn't a number is no price
    if moved.abs() <= max_pct {
        return None;
    }
    Some(format!(
        "the price is {moved:+.1}% from theirs, over your {max_pct}%"
    ))
}

impl Follow {
    fn spent(&self, now: i64) -> f64 {
        if self.day == day_start(now) {
            self.spent_usd
        } else {
            0.0
        }
    }

    fn spend(&mut self, usd: f64, now: i64) {
        self.spent_usd = (self.spent(now) + usd).max(0.0);
        self.day = day_start(now);
    }

    fn has_seen(&self, key: &str) -> bool {
        self.seen.iter().any(|(k, _)| k == key)
    }
}

impl Saved {
    fn follow(&mut self, id: &str) -> Option<&mut Follow> {
        self.follows.iter_mut().find(|f| f.id == id)
    }

    /// At cost, with what is on its way or not known.
    fn open_usd(&self, f: &Follow) -> f64 {
        let on_its_way = (self.log.iter())
            .filter(|e| e.follow_id == f.id && e.opens)
            .filter(|e| matches!(e.status, CopyStatus::Sending | CopyStatus::Unknown))
            .filter_map(|e| e.usd);
        f.held.values().map(|h| h.cost_usd).chain(on_its_way).sum()
    }

    /// Why `usd` more doesn't fit; None: it does.
    fn over_cap(&self, f: &Follow, usd: f64, now: i64) -> Option<String> {
        let (day, open) = (f.spent(now) + usd, self.open_usd(f) + usd);
        // a cent of slack for float sums
        if day > f.config.max_day_usd + 0.01 {
            return Some(format!("over your ${} a day", f.config.max_day_usd));
        }
        (open > f.config.max_open_usd + 0.01)
            .then(|| format!("over your ${} open", f.config.max_open_usd))
    }

    fn log(&mut self, e: CopyEntry) {
        self.log.insert(0, e);
        let mut n = 0;
        self.log.retain(|e| {
            n += 1;
            n <= KEEP_LOG || matches!(e.status, CopyStatus::Sending | CopyStatus::Unknown)
        });
    }

    /// Books the end of a trade that was sent: `size` at `px`, nothing for None.
    fn settle(&mut self, entry_id: &str, fill: Option<(f64, f64)>, note: Option<String>, now: i64) {
        let Some(e) = self.log.iter_mut().find(|e| e.id == entry_id) else {
            return;
        };
        let claimed = e.usd.unwrap_or(0.0);
        let real = fill.map_or(0.0, |(size, px)| size * px);
        e.status = match fill {
            Some(_) => CopyStatus::Copied,
            None => CopyStatus::Failed,
        };
        e.note = note;
        if fill.is_some() {
            e.usd = Some(real);
        }
        let e = e.clone();
        let Some(f) = self.follows.iter_mut().find(|f| f.id == e.follow_id) else {
            return;
        };
        if e.opens && f.day == day_start(now) {
            f.spend(real - claimed, now);
        }
        let Some((size, _)) = fill else { return };
        let h = f.held.entry(e.symbol.clone()).or_default();
        if e.opens {
            h.amount += size;
            h.cost_usd += real;
            h.long = e.long;
        } else {
            scale(h, h.amount - size);
        }
        f.held.retain(|_, h| h.amount > 1e-9);
    }
}

/// The holding is `amount` now; its cost goes down with it.
fn scale(h: &mut Held, amount: f64) {
    let amount = amount.clamp(0.0, h.amount);
    if h.amount > 0.0 {
        h.cost_usd *= amount / h.amount;
    }
    h.amount = amount;
}

/// One trade Desk is about to make.
struct Plan {
    what: String,
    symbol: String,
    opens: bool,
    long: bool,
    usd: f64,
    order: Order,
}

enum Order {
    Swap(SpotQuote),
    Perp(OrderRequest),
}

/// Why a trade isn't copied. `urgent`: Desk still holds what they sold.
struct Skip {
    why: String,
    urgent: bool,
}

impl From<String> for Skip {
    fn from(why: String) -> Self {
        Self { why, urgent: false }
    }
}

impl From<&str> for Skip {
    fn from(why: &str) -> Self {
        why.to_owned().into()
    }
}

impl From<Error> for Skip {
    fn from(e: Error) -> Self {
        reason(&e).into()
    }
}

fn urgent(why: impl Into<String>) -> Skip {
    Skip {
        why: why.into(),
        urgent: true,
    }
}

type Planned = std::result::Result<Plan, Skip>;

fn short(address: &str) -> String {
    match address.get(..4) {
        Some(head) if address.len() > 10 => format!("{head}…{}", &address[address.len() - 4..]),
        _ => address.into(),
    }
}

/// What they did, for the log.
fn what(did: &Did) -> String {
    match did {
        Did::Swap { mint, is_buy, .. } => {
            format!("{} {}", if *is_buy { "Buy" } else { "Sell" }, short(mint))
        }
        Did::Perp {
            coin, long, opens, ..
        } => {
            let side = if *long { "long" } else { "short" };
            format!("{} {coin} {side}", if *opens { "Open" } else { "Close" })
        }
        Did::Other(_) => "Trade".into(),
    }
}

#[derive(Default)]
pub(crate) struct Copier {
    state: Mutex<State>,
    awake: crate::awake::Awake,
}

impl Copier {
    /// The state of the wallet whose folder is `dir`, read from disk when that changed.
    fn of(&self, dir: &Path) -> MutexGuard<'_, State> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.dir != dir {
            let loaded = files::load::<Saved>(&dir.join(FILE), "copy trading");
            let mut saved = loaded.value.unwrap_or_default();
            for e in &mut saved.log {
                if e.status == CopyStatus::Sending {
                    e.status = CopyStatus::Unknown;
                    e.note = Some("Desk was closed while it was sent".into());
                }
            }
            // an older copy of the file may not know what was spent since: ask again
            if loaded.problem.is_some() {
                saved.follows.iter_mut().for_each(|f| f.on = false);
            }
            *s = State {
                dir: dir.to_owned(),
                saved,
                ..State::default()
            };
        }
        s
    }

    /// Changes what is saved, on disk first: nothing is true that wouldn't survive a crash.
    fn change<T>(&self, dir: &Path, f: impl FnOnce(&mut Saved) -> Result<T>) -> Result<T> {
        let mut s = self.of(dir);
        let mut next = s.saved.clone();
        let out = f(&mut next)?;
        files::save(&dir.join(FILE), &next)
            .map_err(|e| Error::Other(format!("copy trading not saved: {e}")))?;
        s.saved = next;
        self.awake.set(s.saved.follows.iter().any(|f| f.on));
        Ok(out)
    }

    pub fn list(&self, dir: &Path) -> CopyState {
        let s = self.of(dir);
        let now = unix_ms();
        let follows = s.saved.follows.iter().map(|f| CopyFollow {
            id: f.id.clone(),
            config: f.config.clone(),
            on: f.on,
            spent_today_usd: f.spent(now),
            open_usd: s.saved.open_usd(f),
            problem: s.problems.get(&f.id).filter(|_| f.on).cloned(),
        });
        CopyState {
            follows: follows.collect(),
            log: s.saved.log.clone(),
        }
    }

    /// New, and switched off.
    pub fn add(&self, dir: &Path, mut config: CopyConfig) -> Result<()> {
        config.address = config.address.trim().to_owned();
        config.check()?;
        self.change(dir, |s| {
            if s.follows.len() >= MAX_FOLLOWS {
                return Err(reject(format!(
                    "Desk follows at most {MAX_FOLLOWS} wallets"
                )));
            }
            let same = |f: &Follow| f.config.address.eq_ignore_ascii_case(&config.address);
            if s.follows.iter().any(same) {
                return Err(reject("you follow that wallet already"));
            }
            s.follows.push(Follow {
                id: new_id(),
                config,
                on: false,
                day: 0,
                spent_usd: 0.0,
                held: HashMap::new(),
                seen: vec![],
            });
            Ok(())
        })
    }

    /// New limits for a follow; whom it follows stays.
    pub fn update(&self, dir: &Path, id: &str, config: CopyConfig) -> Result<()> {
        config.check()?;
        self.change(dir, |s| {
            let f = s.follow(id).ok_or_else(|| reject("no such follow"))?;
            if (f.config.source, &f.config.address) != (config.source, &config.address) {
                return Err(reject("remove it and follow the other wallet instead"));
            }
            f.config = config;
            Ok(())
        })
    }

    pub fn set_on(&self, dir: &Path, id: &str, on: bool) -> Result<()> {
        self.change(dir, |s| {
            s.follow(id).ok_or_else(|| reject("no such follow"))?.on = on;
            Ok(())
        })?;
        // from now on, not from when it was on before
        self.of(dir).since.remove(id);
        Ok(())
    }

    pub fn remove(&self, dir: &Path, id: &str) -> Result<()> {
        self.change(dir, |s| {
            let is_sent = |e: &CopyEntry| e.follow_id == id && e.status == CopyStatus::Sending;
            if s.log.iter().any(is_sent) {
                return Err(reject("a trade is on its way. Try again in a moment"));
            }
            s.follows.retain(|f| f.id != id);
            s.log.retain(|e| e.follow_id != id);
            Ok(())
        })
    }

    pub fn running(&self, dir: &Path) -> usize {
        self.of(dir).saved.follows.iter().filter(|f| f.on).count()
    }

    /// Panic: every follow is switched off. Returns what is already on its way.
    pub fn stop_all(&self, dir: &Path) -> Vec<String> {
        if self.running(dir) > 0 {
            let off = self.change(dir, |s| {
                s.follows.iter_mut().for_each(|f| f.on = false);
                Ok(())
            });
            if let Err(e) = off {
                // off in this run at least
                (self.of(dir).saved.follows.iter_mut()).for_each(|f| f.on = false);
                return vec![format!("copy trading is off, but {}", reason(&e))];
            }
        }
        let s = self.of(dir);
        (s.saved.log.iter())
            .filter(|e| e.status == CopyStatus::Sending)
            .map(|e| format!("copied trade \"{}\" is already sent", e.what))
            .collect()
    }

    /// The outcome of a swap that was unknown, from its lookup on the chain. Returns what to tell.
    pub fn resolved(
        &self,
        dir: &Path,
        order_id: &str,
        outcome: SwapOutcome,
        fill: Option<(f64, f64)>,
    ) -> Option<String> {
        let is_it = |e: &&CopyEntry| {
            e.status == CopyStatus::Unknown && e.order_id.as_deref() == Some(order_id)
        };
        let e = self.of(dir).saved.log.iter().find(is_it).cloned()?;
        let (fill, note) = match outcome {
            SwapOutcome::Pending => return None,
            SwapOutcome::Filled => (Some(fill?), None),
            SwapOutcome::Dropped => (None, Some("It did not go through".to_owned())),
        };
        let text = match fill {
            Some(_) => format!("Copied trade \"{}\" went through after all", e.what),
            None => format!("Copied trade \"{}\" did not go through", e.what),
        };
        let booked = self.change(dir, |s| {
            s.settle(&e.id, fill, note, unix_ms());
            Ok(())
        });
        booked.is_ok().then_some(text)
    }

    /// Outcomes nobody could tell when they were sent.
    async fn settle_unknown(
        &self,
        dir: &Path,
        world: &dyn CopyWorld,
        is_sent: impl Fn(&str) -> bool,
    ) {
        let (unknown, sources): (Vec<CopyEntry>, HashMap<String, CopySource>) = {
            let s = self.of(dir);
            let open = s
                .saved
                .log
                .iter()
                .filter(|e| e.status == CopyStatus::Unknown);
            let of = (s.saved.follows.iter()).map(|f| (f.id.clone(), f.config.source));
            (open.cloned().collect(), of.collect())
        };
        for e in unknown {
            let Some(id) = &e.order_id else { continue };
            let told = match sources.get(&e.follow_id) {
                // closed before it was signed
                Some(CopySource::Solana) if !is_sent(id) => {
                    self.resolved(dir, id, SwapOutcome::Dropped, None)
                }
                Some(CopySource::Hyperliquid) => match world.perp_status(id).await {
                    Ok(None) => self.resolved(dir, id, SwapOutcome::Dropped, None),
                    Ok(Some(r)) if is_final(&r) => {
                        let fill = r.avg_price.map(|px| (r.filled_size, px));
                        let outcome = match r.filled_size > 0.0 {
                            true => SwapOutcome::Filled,
                            false => SwapOutcome::Dropped,
                        };
                        self.resolved(dir, id, outcome, fill)
                    }
                    _ => None,
                },
                _ => None,
            };
            let Some(told) = told else { continue };
            world.tell(told);
            // the venue drops the stop-loss of an entry that ended part-filled
            let doubt = "The position may have NO stop-loss: check it now";
            let is_perp = sources.get(&e.follow_id) == Some(&CopySource::Hyperliquid);
            let is_copied =
                |s: &Saved| (s.log.iter()).any(|x| x.id == e.id && x.status == CopyStatus::Copied);
            // while this lives the wallet can't change under the stop
            if is_perp
                && is_copied(&self.of(dir).saved)
                && let Some(_held) = world.stay(dir)
                && let Some(problem) = self.join_stops(dir, world, &e, Some(doubt.into())).await
            {
                world.tell(format!("{}: {problem}", e.what));
            }
        }
    }

    /// One look at every followed wallet. `is_sent`: the quote is on record as signed.
    pub async fn tick(
        &self,
        dir: &Path,
        world: &dyn CopyWorld,
        now: i64,
        is_sent: impl Fn(&str) -> bool,
    ) {
        let began = Instant::now();
        self.settle_unknown(dir, world, is_sent).await;
        let on: Vec<(Follow, i64)> = {
            let mut s = self.of(dir);
            let on: Vec<Follow> = s.saved.follows.iter().filter(|f| f.on).cloned().collect();
            let since = |f: Follow| {
                let since = *s.since.entry(f.id.clone()).or_insert(now);
                (f, since.max(now - LOOK_BACK_MS))
            };
            on.into_iter().map(since).collect()
        };
        self.awake.set(!on.is_empty());
        for (f, since) in on {
            let known: HashSet<String> = f.seen.iter().map(|(k, _)| k.clone()).collect();
            let c = &f.config;
            let mut trades = match world.recent(c.source, &c.address, since, &known).await {
                Ok(t) => t,
                Err(e) => {
                    self.of(dir).problems.insert(f.id.clone(), reason(&e));
                    continue;
                }
            };
            self.of(dir).problems.remove(&f.id);
            trades.sort_by_key(|t| t.at_ms);
            for t in trades {
                if t.at_ms < since || known.contains(&t.key) {
                    continue;
                }
                // while this lives the wallet can't change under the trade
                let Some(_held) = world.stay(dir) else { return };
                let now = now + began.elapsed().as_millis() as i64;
                self.handle(dir, world, &f.id, t, now).await;
            }
        }
    }

    async fn handle(&self, dir: &Path, world: &dyn CopyWorld, id: &str, t: Seen, now: i64) {
        let Some(did) = t.did.clone() else {
            // not a trade: remembered in this run only, it does no harm twice
            note_seen(&mut self.of(dir).saved, id, &t, now);
            return;
        };
        // switched off or its limits changed meanwhile
        let Some(f) = self.of(dir).saved.follow(id).filter(|f| f.on).cloned() else {
            return;
        };
        if f.has_seen(&t.key) {
            return;
        }
        let late = now - t.at_ms;
        let planned = match late > LATE_MS {
            true => Err(format!("Desk saw it {} min late", late / 60_000).into()),
            false => self.plan(dir, world, &f, &did, now).await,
        };
        let entry = CopyEntry {
            id: new_id(),
            follow_id: f.id.clone(),
            at: t.at_ms,
            what: what(&did),
            usd: None,
            status: CopyStatus::Skipped,
            note: None,
            symbol: String::new(),
            opens: false,
            long: true,
            order_id: None,
        };
        match planned {
            Ok(p) => self.send(dir, world, &t, entry, p, now).await,
            Err(skip) => {
                let text = format!(
                    "{} of {} not copied: {}",
                    entry.what, f.config.name, skip.why
                );
                let noted = self.change(dir, |s| {
                    s.log(CopyEntry {
                        note: Some(skip.why),
                        ..entry
                    });
                    note_seen(s, id, &t, now);
                    Ok(())
                });
                if let Err(e) = noted {
                    tracing::warn!(error = %e, "skipped copy trade not saved");
                }
                if skip.urgent {
                    world.tell(format!("{text}. You still hold it"));
                }
            }
        }
    }

    async fn plan(
        &self,
        dir: &Path,
        world: &dyn CopyWorld,
        f: &Follow,
        did: &Did,
        now: i64,
    ) -> Planned {
        match did {
            Did::Other(why) => Err(why.clone().into()),
            Did::Swap { is_buy: true, .. } => self.plan_buy(dir, world, f, did, now).await,
            Did::Swap { .. } => self.plan_sell(dir, world, f, did).await,
            Did::Perp { opens: true, .. } => self.plan_open(dir, world, f, did, now).await,
            Did::Perp { .. } => self.plan_close(dir, world, f, did).await,
        }
    }

    /// Room for `usd` more. What the user sold or closed himself first makes room.
    async fn fits(
        &self,
        dir: &Path,
        world: &dyn CopyWorld,
        f: &Follow,
        usd: f64,
        now: i64,
    ) -> Check<()> {
        let over = |c: &Self| {
            let s = c.of(dir);
            let f = s.saved.follows.iter().find(|x| x.id == f.id);
            f.and_then(|f| s.saved.over_cap(f, usd, now))
        };
        if over(self).is_none() {
            return Ok(());
        }
        for (symbol, h) in &f.held {
            let real = match f.config.source {
                CopySource::Solana => world.held(symbol).await.map(float),
                CopySource::Hyperliquid => (world.perp(symbol).await)
                    .map(|p| if h.long { p.held } else { -p.held }.max(0.0)),
            };
            if let Ok(real) = real
                && let Some(h) =
                    (self.of(dir).saved.follow(&f.id)).and_then(|f| f.held.get_mut(symbol))
            {
                scale(h, real);
            }
        }
        over(self).map_or(Ok(()), Err)
    }

    async fn plan_buy(
        &self,
        dir: &Path,
        world: &dyn CopyWorld,
        f: &Follow,
        did: &Did,
        now: i64,
    ) -> Planned {
        let Did::Swap {
            mint,
            amount,
            stable,
            sol,
            ..
        } = did
        else {
            return Err("not a buy".into());
        };
        let c = &f.config;
        if c.blocks(&[mint]) {
            return Err("it is on your blocklist".into());
        }
        if let Some(why) = world.blocked(true) {
            return Err(why.into());
        }
        let prices = world.prices(std::slice::from_ref(mint)).await?;
        let px = prices.trusted(mint)?.usd;
        let theirs = stable + sol * prices.sol()?;
        if let Some(why) = drift(px, theirs / amount, c.max_drift_pct) {
            return Err(why.into());
        }
        let spend = floor_to(dec(c.amount(theirs)), Decimal::new(1, 2));
        let usd = float(spend);
        if usd < MIN_USD {
            return Err(format!("${usd} is too small to swap").into());
        }
        self.fits(dir, world, f, usd, now).await?;
        let (ticker, is_flagged) =
            (world.token(mint).await).map_err(|_| Skip::from("its safety check didn't load"))?;
        if is_flagged {
            return Err("Jupiter flags the token as suspicious".into());
        }
        if c.blocks(&[&ticker]) {
            return Err("it is on your blocklist".into());
        }
        let quote = world.quote(swap_request(mint, None, spend, c.slippage_bps));
        let quote = quote.await?;
        check_quote(&quote, true, px, c.slippage_bps)?;
        // a token that can't be sold back is a trap
        let back = swap_request(mint, Some(dec(quote.out_amount)), spend, c.slippage_bps);
        let back = (world.quote(back).await).map_err(|_| Skip::from("it can't be sold again"))?;
        let lost = 1.0 - back.out_usd / usd;
        if lost.is_nan() || lost > MAX_ROUND_TRIP {
            return Err("selling it right away would lose over 10%".into());
        }
        Ok(Plan {
            what: format!("Buy {ticker}"),
            symbol: mint.clone(),
            opens: true,
            long: true,
            usd,
            order: Order::Swap(quote),
        })
    }

    async fn plan_sell(&self, dir: &Path, world: &dyn CopyWorld, f: &Follow, did: &Did) -> Planned {
        let Did::Swap {
            mint,
            amount,
            stable,
            sol,
            share,
            ..
        } = did
        else {
            return Err("not a sell".into());
        };
        let c = &f.config;
        let Some(h) = f.held.get(mint) else {
            return Err("Desk holds none of it from this wallet".into());
        };
        if !c.copy_exits {
            return Err(urgent("you copy its buys only"));
        }
        if let Some(why) = world.blocked(false) {
            return Err(urgent(why));
        }
        let late = |e: Error| urgent(reason(&e));
        let real = world.held(mint).await.map_err(late)?;
        if real <= Decimal::ZERO {
            if let Some(f) = self.of(dir).saved.follow(&f.id) {
                f.held.remove(mint);
            }
            return Err("it is gone from your wallet already".into());
        }
        let part = if *share >= ALL { 1.0 } else { *share };
        let size = dec(h.amount * part).min(real);
        let prices = world
            .prices(std::slice::from_ref(mint))
            .await
            .map_err(late)?;
        let theirs = (stable + sol * prices.sol().map_err(urgent)?) / amount;
        // a thin or old price must not hold up an exit: their own price stands in
        let px = prices.trusted(mint).map_or(theirs, |p| p.usd);
        let ask = swap_request(mint, Some(size), Decimal::ZERO, c.slippage_bps);
        let quote = world.quote(ask).await.map_err(late)?;
        check_quote(&quote, false, px, c.slippage_bps).map_err(urgent)?;
        // better than theirs is fine
        let got = effective(&quote, false).min(theirs);
        if let Some(why) = drift(got, theirs, c.max_drift_pct) {
            return Err(urgent(why));
        }
        let ticker = world.token(mint).await.map_or(short(mint), |t| t.0);
        Ok(Plan {
            what: format!("Sell {ticker}"),
            symbol: mint.clone(),
            opens: false,
            long: true,
            usd: quote.out_usd,
            order: Order::Swap(quote),
        })
    }

    async fn plan_open(
        &self,
        dir: &Path,
        world: &dyn CopyWorld,
        f: &Follow,
        did: &Did,
        now: i64,
    ) -> Planned {
        let Did::Perp {
            coin,
            long,
            size,
            px,
            ..
        } = did
        else {
            return Err("not a perp trade".into());
        };
        let c = &f.config;
        if c.blocks(&[coin]) {
            return Err("it is on your blocklist".into());
        }
        if let Some(why) = world.blocked(true) {
            return Err(why.into());
        }
        let m = world.perp(coin).await?;
        if m.held != 0.0 && (m.held > 0.0) != *long {
            return Err("you hold the other side of it".into());
        }
        check_own(c, f.held.get(coin), &m, *long)?;
        let at = if *long { m.ask } else { m.bid };
        if let Some(why) = drift(at, *px, c.max_drift_pct) {
            return Err(why.into());
        }
        // sized at the worst price it may fill at, so the caps hold
        let worst = at * (1.0 + f64::from(c.slippage_bps) / 10_000.0);
        let want = c.amount(size * px);
        let lots = floor_to(dec(want / worst), dec(m.lot));
        let usd = float(lots) * worst;
        if float(lots) < m.min_size || float(lots) * at < m.min_usd {
            return Err(format!("${want:.2} is under the venue's smallest order").into());
        }
        self.fits(dir, world, f, usd, now).await?;
        let mut order = perp_order(coin, *long, lots, false, c.slippage_bps);
        // goes out with the entry, so the position is never without one
        order.stop_loss = c.stop_loss_pct.map(|pct| TpSl {
            trigger_price: stop_at(at, pct, *long),
            limit_price: None,
        });
        Ok(Plan {
            what: what(did),
            symbol: coin.clone(),
            opens: true,
            long: *long,
            usd,
            order: Order::Perp(order),
        })
    }

    async fn plan_close(
        &self,
        dir: &Path,
        world: &dyn CopyWorld,
        f: &Follow,
        did: &Did,
    ) -> Planned {
        let Did::Perp {
            coin,
            long,
            px,
            share,
            ..
        } = did
        else {
            return Err("not a perp trade".into());
        };
        let c = &f.config;
        let Some(h) = f.held.get(coin).filter(|h| h.long == *long) else {
            return Err("Desk holds none of it from this wallet".into());
        };
        if !c.copy_exits {
            return Err(urgent("you copy its opens only"));
        }
        if let Some(why) = world.blocked(false) {
            return Err(urgent(why));
        }
        let m = (world.perp(coin).await).map_err(|e| urgent(reason(&e)))?;
        let real = if *long { m.held } else { -m.held };
        if real <= 0.0 {
            if let Some(f) = self.of(dir).saved.follow(&f.id) {
                f.held.remove(coin);
            }
            return Err("you closed it already".into());
        }
        let part = if *share >= ALL { 1.0 } else { *share };
        let lots = floor_to(dec((h.amount * part).min(real)), dec(m.lot));
        if lots <= Decimal::ZERO {
            return Err("their close is under one lot of yours".into());
        }
        let at = if *long { m.bid } else { m.ask };
        // better than theirs is fine
        let worse = if *long { at.min(*px) } else { at.max(*px) };
        if let Some(why) = drift(worse, *px, c.max_drift_pct) {
            return Err(urgent(why));
        }
        Ok(Plan {
            what: what(did),
            symbol: coin.clone(),
            opens: false,
            long: *long,
            usd: float(lots) * at,
            order: Order::Perp(perp_order(coin, !*long, lots, true, c.slippage_bps)),
        })
    }

    /// Claims the trade on disk, sends it once, books what came of it.
    async fn send(
        &self,
        dir: &Path,
        world: &dyn CopyWorld,
        t: &Seen,
        entry: CopyEntry,
        p: Plan,
        now: i64,
    ) {
        let order_id = match &p.order {
            Order::Swap(q) => q.quote_id.clone(),
            Order::Perp(r) => r.client_id.clone(),
        };
        let e = CopyEntry {
            what: p.what,
            usd: Some(p.usd),
            status: CopyStatus::Sending,
            symbol: p.symbol,
            opens: p.opens,
            long: p.long,
            order_id: Some(order_id),
            ..entry
        };
        let flips = matches!(&t.did, Some(Did::Perp { flips: true, .. }));
        let mut fee = None;
        let mut name = String::new();
        let claimed = self.change(dir, |s| {
            // Panic or the switch may have come since the plan
            let Some(f) = s.follow(&e.follow_id).filter(|f| f.on) else {
                return Err(reject("copy trading was switched off"));
            };
            fee = Some(f.config.fee);
            name = f.config.name.clone();
            if e.opens {
                let f = f.clone();
                if let Some(why) = s.over_cap(&f, p.usd, now) {
                    return Err(reject(why));
                }
                if let Some(f) = s.follow(&e.follow_id) {
                    f.spend(p.usd, now);
                }
            }
            note_seen(s, &e.follow_id, t, now);
            s.log(e.clone());
            Ok(())
        });
        let (Ok(()), Some(fee)) = (&claimed, fee) else {
            if let Err(err) = claimed {
                world.tell(format!("{} not copied: {}", e.what, reason(&err)));
            }
            return;
        };
        let sent = match &p.order {
            Order::Swap(q) => world.swap(&q.quote_id, fee).await.map(|r| r.result),
            Order::Perp(r) => world.perp_order(r).await,
        };
        let told = match sent {
            Ok(r) if is_final(&r) && r.filled_size > 0.0 => {
                let px = r.avg_price.unwrap_or(p.usd / r.filled_size);
                let note = flips.then(|| "They turned around; the other side is not copied".into());
                self.book(dir, &e.id, Some((r.filled_size, px)), note);
                let usd = r.filled_size * px;
                let told = format!("Copied {name}: {} for ${usd:.2}", e.what);
                match self.join_stops(dir, world, &e, r.message).await {
                    Some(problem) => format!("{told}. {problem}"),
                    None => told,
                }
            }
            Ok(r) if is_final(&r) => {
                let why = r.message.unwrap_or_else(|| "nothing filled".into());
                self.book(dir, &e.id, None, Some(why.clone()));
                format!("{} of {name} not copied: {why}", e.what)
            }
            Ok(_) | Err(Error::Unknown(_)) => {
                let note = "Sent, not confirmed yet. Desk keeps checking and doesn't send it again";
                self.mark(dir, &e.id, CopyStatus::Unknown, note.into());
                format!("{} of {name} was sent but isn't confirmed", e.what)
            }
            // every other error: nothing traded
            Err(err) => {
                let why = reason(&err);
                self.book(dir, &e.id, None, Some(why.clone()));
                let held = if e.opens { "" } else { ". You still hold it" };
                format!("{} of {name} not copied: {why}{held}", e.what)
            }
        };
        world.tell(told);
    }

    /// Each copied entry brings a stop-loss of its own. This makes them one for the whole position:
    /// adding doesn't pile them up, and the venue shrinks and drops it with the position.
    /// `refused`: what the venue said about the entry's own. Returns what is wrong now, also noted.
    async fn join_stops(
        &self,
        dir: &Path,
        world: &dyn CopyWorld,
        e: &CopyEntry,
        refused: Option<String>,
    ) -> Option<String> {
        let (config, h) = {
            let mut s = self.of(dir);
            let f = s.saved.follow(&e.follow_id)?;
            (f.config.clone(), f.held.get(&e.symbol)?.clone())
        };
        let pct = config.stop_loss_pct.filter(|_| e.opens)?;
        let set = async {
            // time passes while an order isn't confirmed
            let m = world.perp(&e.symbol).await.map_err(|e| reason(&e))?;
            check_own(&config, Some(&h), &m, h.long)?;
            let at = stop_at(h.cost_usd / h.amount, pct, h.long);
            let set = world.perp_stop(&e.symbol, h.long, at).await;
            set.map_err(|e| reason(&e))
        };
        let why: String = set.await.err()?;
        let problem = match refused {
            Some(refused) => format!("{refused}. Desk tried again: {why}"),
            None => format!(
                "Check the {} stop-loss: Desk could not set one for the whole position, only the \
                 one sent with this trade ({why})",
                e.symbol
            ),
        };
        self.mark(dir, &e.id, CopyStatus::Copied, problem.clone());
        Some(problem)
    }

    fn mark(&self, dir: &Path, entry: &str, status: CopyStatus, note: String) {
        let marked = self.change(dir, |s| {
            if let Some(e) = s.log.iter_mut().find(|e| e.id == entry) {
                (e.status, e.note) = (status, Some(note));
            }
            Ok(())
        });
        if let Err(e) = marked {
            tracing::warn!(error = %e, "note on a copied trade not saved");
        }
    }

    fn book(&self, dir: &Path, entry: &str, fill: Option<(f64, f64)>, note: Option<String>) {
        let now = unix_ms();
        let booked = self.change(dir, |s| {
            s.settle(entry, fill, note.clone(), now);
            Ok(())
        });
        if let Err(e) = booked {
            // right in this run; after a restart it is looked up like a lost one
            tracing::warn!(error = %e, "copied trade not saved");
            self.of(dir).saved.settle(entry, fill, note, now);
        }
    }
}

fn is_final(r: &OrderResult) -> bool {
    !matches!(r.status, OrderStatus::Pending | OrderStatus::Open)
}

fn note_seen(s: &mut Saved, id: &str, t: &Seen, now: i64) {
    if let Some(f) = s.follow(id) {
        f.seen.retain(|(_, at)| now - at < KEEP_SEEN_MS);
        f.seen.push((t.key.clone(), t.at_ms));
    }
}

/// Sells `tokens`, or with None buys for `spend` USDC.
fn swap_request(
    mint: &str,
    tokens: Option<Decimal>,
    spend: Decimal,
    slippage_bps: u32,
) -> SpotQuoteRequest {
    SpotQuoteRequest {
        mint: mint.into(),
        side: match tokens {
            Some(_) => OrderSide::Sell,
            None => OrderSide::Buy,
        },
        size: match tokens {
            Some(t) => Size::Base(t),
            None => Size::Usd(spend),
        },
        slippage_bps,
        money: SpotMoney::Usdc,
        spend: tokens.is_none().then_some(spend),
    }
}

fn perp_order(coin: &str, buy: bool, size: Decimal, reduce: bool, slippage: u32) -> OrderRequest {
    OrderRequest {
        client_id: new_id(),
        symbol: coin.into(),
        side: if buy { OrderSide::Buy } else { OrderSide::Sell },
        outcome: None,
        kind: OrderKind::Market {
            slippage_bps: Some(slippage),
        },
        size: Size::Base(size),
        reduce_only: reduce,
        leverage: None,
        take_profit: None,
        stop_loss: None,
    }
}

pub(crate) async fn run(app: Arc<App>) {
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        if app.owner().is_err() {
            continue;
        }
        let dir = app.wallet_dir();
        let is_sent = |id: &str| crate::spot::is_on_record(&app, id);
        let tick = app.copier.tick(&dir, &app, unix_ms(), is_sent);
        sent_from(Some(OrderFrom::Copy), tick).await;
    }
}

/// Which side a Hyperliquid position is on.
pub(crate) fn signed(side: Side, size: f64) -> f64 {
    if side == Side::Short { -size } else { size }
}

#[cfg(test)]
mod tests;
