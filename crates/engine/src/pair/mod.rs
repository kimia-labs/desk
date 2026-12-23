//! Funding-arb pairs: a long perp on one venue and an equal short on another, opened and closed
//! together.
//!
//! - `prepare` checks both venues before anything is sent; a failed check sends nothing.
//! - Both legs go out at once as market orders capped at `max_slippage_bps` (marketable IOC).
//! - A leg that failed outright (the venue said no, or `order_status` proved it never ran) is
//!   retried once. Then the bigger leg is trimmed reduce-only down to the smaller one.
//! - Every order is saved on its leg before it is sent and leaves it once its result is final. A
//!   result still unknown after `order_status` is never re-sent and nothing is unwound on a
//!   guess: the pair goes `Unhedged` for the user to check. So does a failed trim. `close` first
//!   finds out what such an order did, and never says `Closed` before it knows.
//! - Funding per leg: the venue's own payments where it has them, else an hourly estimate.
//! - `auto_close` (opt-in): the app closes an open pair once `spread_flipped`.
//! - The long leg may be spot (venue `solana`, a Jupiter swap): no leverage or margin check, no
//!   funding, and its trim/close is a plain sell of the tokens held.

#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_model::{
    Decimal, Error, Market, MarketKind, OrderKind, OrderRequest, OrderResult, OrderSide,
    OrderStatus, Pubkey, Result, Side, Signer, Size, Venue, VenueId,
};
use serde::{Deserialize, Serialize};

use crate::algo::plan::{Rng, child_id, dec, float, floor_to, uuid};
use crate::algo::venue_name;

/// Same asset under two names, (Pacifica, Phoenix). Checked live 2026-12-08: same underlying,
/// USD quote, 1 unit = 1 unit (prices within 0.01%). SKHYNIX / SKHY is left out: Phoenix SKHY is
/// an ADS priced 7.36× below Pacifica's share, not a clean multiple.
pub const ALIASES: &[(&str, &str)] = &[("XAU", "GOLD"), ("XAG", "SILVER"), ("CL", "WTIOIL")];

pub const MAX_SLIPPAGE_BPS: u32 = 500;
const HOUR_MS: i64 = 3_600_000;
/// `order_status` checks of an order without a final result, and the time between them.
const SETTLE_CHECKS: u32 = 5;
const SETTLE_EVERY: Duration = Duration::from_secs(2);
/// An order that moved nothing for this long never will: its signature expired minutes ago.
const LOST_AFTER_MS: i64 = 5 * 60_000;
/// Margin check when a venue's fees are unknown: above every real tier, so it never under-reserves.
const FALLBACK_TAKER_FEE: f64 = 0.001;

pub fn same_coin(a: &str, b: &str) -> bool {
    a == b
        || ALIASES
            .iter()
            .any(|&(x, y)| (a, b) == (x, y) || (a, b) == (y, x))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PairLegSpec {
    pub venue: VenueId,
    /// The venue's own symbol ("XAU" on Pacifica, "GOLD" on Phoenix).
    pub symbol: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields = nullable))]
pub struct PairSpec {
    pub long: PairLegSpec,
    pub short: PairLegSpec,
    /// Base units per leg. Rounded down to the coarser lot of the two venues.
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub size: Decimal,
    /// Capped at each venue's max. Phoenix margins cross-account, so there it only sizes the
    /// free-margin check.
    pub leverage: u32,
    pub max_slippage_bps: u32,
    /// Close both legs at an hour boundary once the funding spread turns against the pair.
    #[serde(default)]
    pub auto_close: bool,
    /// CoinGecko id resolved when the spot leg was picked; must match the spot market's.
    /// Legs are also matched by symbol (`ALIASES`).
    #[serde(default)]
    pub coin_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum PairStatus {
    Opening,
    Open,
    Closing,
    Closed,
    /// Nothing held: the open failed (and any filled leg was closed).
    Failed,
    /// Legs differ (a trim or close failed, or an order's result is unknown). Never retried on
    /// its own: the user checks positions and closes.
    Unhedged,
}

impl PairStatus {
    /// Holds positions the desk should watch (funding, alerts).
    pub fn is_held(self) -> bool {
        matches!(self, Self::Open | Self::Unhedged)
    }
}

/// An order whose result isn't known yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields = nullable))]
pub struct PendingOrder {
    pub client_id: String,
    /// Adds to the leg (open), or takes from it (trim, close).
    pub is_open: bool,
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub size: Decimal,
    /// The wallet's whole position in the leg's direction just before; None: unreadable.
    #[cfg_attr(feature = "ts", ts(type = "string | null"))]
    pub held_before: Option<Decimal>,
    /// Unix ms.
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields = nullable))]
pub struct PairLeg {
    pub venue: VenueId,
    pub symbol: String,
    /// What this pair holds on the venue now, base units.
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub size: Decimal,
    /// Average entry of what is held.
    pub entry: Option<f64>,
    /// USD, positive = received.
    pub funding_usd: f64,
    /// True when `funding_usd` is the hourly estimate, not the venue's own payments.
    pub funding_estimated: bool,
    #[serde(default)]
    pub pending: Option<PendingOrder>,
}

/// Streamed as `{"type":"pair","data":...}` on every change; saved in the state dir.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields = nullable))]
pub struct PairState {
    pub id: String,
    pub long: PairLeg,
    pub short: PairLeg,
    pub leverage: u32,
    pub max_slippage_bps: u32,
    #[serde(default)]
    pub auto_close: bool,
    pub status: PairStatus,
    pub message: Option<String>,
    /// Orders sent so far; also the next client-id sequence number.
    pub orders: u32,
    /// Unix ms.
    pub opened_at: i64,
    pub updated_at: i64,
    /// Last hour boundary (unix ms) funding was accrued for.
    pub funding_hour: i64,
}

/// One leg's venue, the key that signs for it, and its market.
#[derive(Clone)]
pub struct LegExec {
    pub venue: Arc<dyn Venue>,
    pub signer: Arc<dyn Signer>,
    pub market: Market,
}

#[derive(Clone)]
pub struct PairExec {
    pub long: LegExec,
    pub short: LegExec,
    /// Wallet that owns both accounts (for `account` / `order_status`).
    pub owner: Pubkey,
}

fn reject(message: String) -> Error {
    Error::Rejected {
        code: "pair".into(),
        message,
    }
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<()> {
    if ok { Ok(()) } else { Err(reject(why())) }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// A token bought with a swap. A venue's own spot market is not one: it can't be a leg.
fn is_spot(m: &Market) -> bool {
    m.kind == MarketKind::Spot && m.venue == VenueId::Solana
}

/// Spot markets are keyed by mint; their coin is the "BONK" of "BONK-SPOT".
fn coin(m: &Market) -> &str {
    if is_spot(m) {
        m.name.trim_end_matches("-SPOT")
    } else {
        &m.symbol
    }
}

fn check_market(m: &Market, leverage: u32) -> Result<Decimal> {
    if !is_spot(m) {
        let name = venue_name(m.venue);
        check(m.kind == MarketKind::Perp, || {
            format!("{} is not a perp", m.id)
        })?;
        check(!m.isolated_only, || {
            format!(
                "{name} {} is isolated-margin only; Desk trades cross margin",
                m.symbol
            )
        })?;
        let max = m.max_leverage.unwrap_or(1);
        check((1..=max).contains(&leverage), || {
            format!("leverage {leverage}x: {name} {} allows 1–{max}x", m.symbol)
        })?;
    }
    m.lot
        .map(dec)
        .filter(|l| *l > Decimal::ZERO)
        .ok_or_else(|| reject(format!("{} has no lot size", m.id)))
}

/// Checks both venues and returns the size both legs will trade. Sends nothing.
pub async fn prepare(spec: &PairSpec, x: &PairExec) -> Result<Decimal> {
    let (lm, sm) = (&x.long.market, &x.short.market);
    check(spec.long.venue != spec.short.venue, || {
        "long and short must be on different venues".into()
    })?;
    check(!is_spot(sm), || "spot only as the long leg".into())?;
    // coin_id pins the spot token to CoinGecko's canonical mint; the symbol still pins the perp.
    let canonical = !is_spot(lm) || spec.coin_id.is_none() || lm.coin_id == spec.coin_id;
    check(canonical && same_coin(coin(lm), coin(sm)), || {
        format!("{} and {} are not the same asset", coin(lm), coin(sm))
    })?;
    check(
        (1..=MAX_SLIPPAGE_BPS).contains(&spec.max_slippage_bps),
        || format!("slippage must be 1 to {MAX_SLIPPAGE_BPS} bps"),
    )?;
    let (ll, sl) = (
        check_market(lm, spec.leverage)?,
        check_market(sm, spec.leverage)?,
    );
    let size = floor_to(spec.size, ll.max(sl));
    check((size % ll.min(sl)).is_zero(), || {
        format!("lot sizes {ll} and {sl} don't line up")
    })?;
    for m in [lm, sm] {
        let min = dec(m.min_size.unwrap_or(0.0)).max(dec(m.lot.unwrap_or(0.0)));
        check(size >= min && size > Decimal::ZERO, || {
            format!(
                "size {} is below {}'s minimum {min}",
                spec.size,
                venue_name(m.venue)
            )
        })?;
    }
    let (l, s) = tokio::join!(
        check_margin(&x.long, &x.owner, true, size, spec.leverage),
        check_margin(&x.short, &x.owner, false, size, spec.leverage),
    );
    l.and(s).map(|_| size)
}

/// Perp legs: venue minimum and free margin at the touch. Spot legs skip it: Jupiter's quote
/// and simulation refuse a swap the wallet can't pay for.
async fn check_margin(
    leg: &LegExec,
    owner: &Pubkey,
    buy: bool,
    size: Decimal,
    leverage: u32,
) -> Result<()> {
    let m = &leg.market;
    if is_spot(m) {
        return Ok(());
    }
    let name = venue_name(m.venue);
    let (book, acct) = tokio::join!(leg.venue.book(&m.symbol), leg.venue.account(owner));
    let book = book?;
    let touch = if buy { &book.asks } else { &book.bids };
    let px = touch
        .first()
        .map(|l| l.price)
        .ok_or_else(|| reject(format!("{name} {} has no book", m.symbol)))?;
    let acct = acct.map_err(|e| match e {
        Error::NotOnboarded => reject(format!("{name}: no account yet, set it up first")),
        e => e,
    })?;
    let notional = float(size) * px;
    let min = m.min_notional_usd.unwrap_or(0.0);
    check(notional >= min, || {
        format!("{name}: ${notional:.2} is below the ${min} minimum order")
    })?;
    let fee = m.costs.map_or(FALLBACK_TAKER_FEE, |c| c.taker_fee);
    let need = notional / f64::from(leverage) + notional * fee;
    let free = acct.available_usd.unwrap_or(0.0);
    check(free >= need, || {
        format!("{name}: needs ${need:.2} free margin, has ${free:.2}")
    })
}

/// What one order did. `Err` = still unknown after `order_status`: never re-send.
type Outcome = std::result::Result<Sent, String>;

#[derive(Debug, Clone, PartialEq)]
struct Sent {
    filled: Decimal,
    price: Option<f64>,
    /// Why it filled nothing (or not all).
    error: Option<String>,
}

impl Sent {
    fn failed(e: impl ToString) -> Self {
        Self {
            filled: Decimal::ZERO,
            price: None,
            error: Some(e.to_string()),
        }
    }

    /// `size`: what was ordered. "Filled" without an amount means all of it.
    fn from_result(r: &OrderResult, size: Decimal) -> Self {
        let error = match r.status {
            OrderStatus::Rejected | OrderStatus::Cancelled => Some(
                r.message
                    .clone()
                    .unwrap_or_else(|| format!("{:?}", r.status)),
            ),
            _ => None,
        };
        let is_all = r.status == OrderStatus::Filled && r.filled_size <= 0.0;
        Self {
            filled: if is_all { size } else { dec(r.filled_size) },
            price: r.avg_price,
            error,
        }
    }
}

impl PairState {
    pub fn new(id: String, spec: &PairSpec) -> Self {
        let leg = |l: &PairLegSpec| PairLeg {
            venue: l.venue,
            symbol: l.symbol.clone(),
            size: Decimal::ZERO,
            entry: None,
            funding_usd: 0.0,
            funding_estimated: false,
            pending: None,
        };
        let now = now_ms();
        Self {
            id,
            long: leg(&spec.long),
            short: leg(&spec.short),
            leverage: spec.leverage,
            max_slippage_bps: spec.max_slippage_bps,
            auto_close: spec.auto_close,
            status: PairStatus::Opening,
            message: None,
            orders: 0,
            opened_at: now,
            updated_at: now,
            funding_hour: now / HOUR_MS * HOUR_MS,
        }
    }

    fn set(&mut self, status: PairStatus, message: Option<String>) {
        self.status = status;
        self.message = message;
        self.updated_at = now_ms();
    }

    fn unhedged(&mut self, unknown: &str) {
        let m = format!("{unknown}. Check both positions, then close");
        self.set(PairStatus::Unhedged, Some(m));
    }

    /// A marketable order with a fresh client id; `None` for a zero size (nothing to send).
    fn order(
        &mut self,
        market: &Market,
        side: OrderSide,
        size: Decimal,
        reduce_only: bool,
    ) -> Option<OrderRequest> {
        if size.is_zero() {
            return None;
        }
        let client_id = child_id(&self.id, self.orders);
        self.orders += 1;
        // Spot holds tokens, not a position: a sell just sells them.
        let reduce_only = reduce_only && !is_spot(market);
        Some(OrderRequest {
            client_id,
            symbol: market.symbol.clone(),
            side,
            outcome: None,
            kind: OrderKind::Market {
                slippage_bps: Some(self.max_slippage_bps),
            },
            size: Size::Base(size),
            reduce_only,
            leverage: (!reduce_only && !is_spot(market)).then_some(self.leverage),
            take_profit: None,
            stop_loss: None,
        })
    }
}

/// Place one order. Any answer that isn't final is looked up by client id before anyone acts on
/// it. No order = nothing filled, no error.
async fn settle(leg: &LegExec, req: Option<OrderRequest>, owner: &Pubkey) -> Outcome {
    let Some(req) = req else {
        return Ok(Sent {
            filled: Decimal::ZERO,
            price: None,
            error: None,
        });
    };
    let Size::Base(size) = req.size else {
        return Ok(Sent::failed("size must be in base units"));
    };
    let (mut seen, mut why) = match leg.venue.place_order(&req, leg.signer.as_ref()).await {
        Ok(r) if is_final(r.status) => return Ok(Sent::from_result(&r, size)),
        Ok(r) => (Some(r), String::new()),
        Err(Error::Unknown(why)) => (None, why),
        Err(e) => return Ok(Sent::failed(e)),
    };
    for i in 0..SETTLE_CHECKS {
        if i > 0 {
            tokio::time::sleep(SETTLE_EVERY).await;
        }
        match leg.venue.order_status(owner, &req.client_id).await {
            Ok(Some(r)) => {
                // Venues keep saying "partly filled" for a market order that ran out of book.
                let is_same = i > 0
                    && (seen.as_ref()).is_some_and(|s| s.filled_size == r.filled_size)
                    && r.status == OrderStatus::PartiallyFilled;
                if is_final(r.status) || is_same {
                    return Ok(Sent::from_result(&r, size));
                }
                why = format!("still {:?}", r.status);
                seen = Some(r);
            }
            Ok(None) => return Ok(Sent::failed(format!("never executed ({why})"))),
            Err(e) => why = e.to_string(),
        }
    }
    if let Some(r) = seen.filter(|r| r.status == OrderStatus::PartiallyFilled) {
        return Ok(Sent::from_result(&r, size));
    }
    Err(format!(
        "{} order {} result unknown: {why}",
        venue_name(leg.market.venue),
        req.client_id
    ))
}

fn is_final(s: OrderStatus) -> bool {
    use OrderStatus::{Cancelled, Filled, Rejected};
    matches!(s, Filled | Rejected | Cancelled)
}

/// The wallet's whole position in the leg's market: positive in the leg's direction, negative
/// against it. None: unreadable.
async fn held(leg: &LegExec, side: Side, owner: &Pubkey) -> Option<Decimal> {
    let account = leg.venue.account(owner).await.ok()?;
    Some(
        (account.positions.iter())
            .filter(|p| p.symbol == leg.market.symbol)
            .map(|p| {
                if p.side == side {
                    dec(p.size)
                } else {
                    -dec(p.size)
                }
            })
            .sum(),
    )
}

/// Orders to send on the two legs; zero sends nothing.
struct Trade {
    is_open: bool,
    long: Decimal,
    short: Decimal,
}

/// Sends both orders at once and applies their fills. An order whose result stays unknown
/// remains on its leg as `pending`.
async fn trade(
    s: &mut PairState,
    x: &PairExec,
    t: Trade,
    publish: Publish<'_>,
) -> (Outcome, Outcome) {
    let (buy, sell) = match t.is_open {
        true => (OrderSide::Buy, OrderSide::Sell),
        false => (OrderSide::Sell, OrderSide::Buy),
    };
    let lo = s.order(&x.long.market, buy, t.long, !t.is_open);
    let so = s.order(&x.short.market, sell, t.short, !t.is_open);
    let read = |leg, side, is_sent: bool| async move {
        match is_sent {
            true => held(leg, side, &x.owner).await,
            false => None,
        }
    };
    let (lh, sh) = tokio::join!(
        read(&x.long, Side::Long, lo.is_some()),
        read(&x.short, Side::Short, so.is_some())
    );
    for (leg, o, size, held_before) in [
        (&mut s.long, &lo, t.long, lh),
        (&mut s.short, &so, t.short, sh),
    ] {
        if let Some(o) = o {
            leg.pending = Some(PendingOrder {
                client_id: o.client_id.clone(),
                is_open: t.is_open,
                size,
                held_before,
                at: now_ms(),
            });
        }
    }
    // Saved before anything is sent: a crash from here on leaves a trace.
    publish(s);
    let (a, b) = tokio::join!(
        settle(&x.long, lo, &x.owner),
        settle(&x.short, so, &x.owner)
    );
    for (leg, r) in [(&mut s.long, &a), (&mut s.short, &b)] {
        if let Ok(sent) = r {
            apply(leg, t.is_open, sent);
        }
    }
    (a, b)
}

fn apply(leg: &mut PairLeg, is_open: bool, sent: &Sent) {
    leg.pending = None;
    if is_open {
        add_fill(leg, sent);
    } else {
        remove_fill(leg, sent);
    }
}

/// Finds out what the leg's pending order did: from the venue's record of it, else from how the
/// position moved. Err: still unknown.
/// shortcut: a hand-made trade in the same market since then counts as the order's fill, up to
/// its size; only a venue that records orders by client id can tell them apart.
async fn resolve(
    leg: &mut PairLeg,
    x: &LegExec,
    side: Side,
    owner: &Pubkey,
) -> std::result::Result<(), String> {
    let Some(p) = leg.pending.clone() else {
        return Ok(());
    };
    let status = x.venue.order_status(owner, &p.client_id).await;
    match &status {
        Ok(Some(r)) if is_final(r.status) => {
            apply(leg, p.is_open, &Sent::from_result(r, p.size));
            return Ok(());
        }
        Ok(None) => {
            leg.pending = None;
            return Ok(());
        }
        _ => {}
    }
    let is_old = now_ms() - p.at > LOST_AFTER_MS;
    let moved = match (held(x, side, owner).await, p.held_before) {
        (Some(now), Some(before)) => {
            let moved = if p.is_open {
                now - before
            } else {
                before - now
            };
            let moved = moved.clamp(Decimal::ZERO, p.size);
            // A swap is all or nothing, and network fees blur the SOL balance.
            match is_spot(&x.market) {
                true if moved * Decimal::TWO >= p.size => Some(p.size),
                true => Some(Decimal::ZERO),
                false => Some(moved),
            }
        }
        // No position at all: whatever the order did, nothing of it is left.
        (Some(now), None) if now <= Decimal::ZERO && is_old => {
            leg.pending = None;
            leg.size = Decimal::ZERO;
            return Ok(());
        }
        _ => None,
    };
    match moved {
        Some(filled) if filled > Decimal::ZERO || is_old => {
            let sent = Sent {
                filled,
                price: None,
                error: None,
            };
            apply(leg, p.is_open, &sent);
            Ok(())
        }
        _ => Err(format!(
            "{} order {} result still unknown",
            venue_name(leg.venue),
            p.client_id
        )),
    }
}

fn add_fill(leg: &mut PairLeg, s: &Sent) {
    if s.filled <= Decimal::ZERO {
        return;
    }
    let total = leg.size + s.filled;
    leg.entry = match (leg.entry, s.price) {
        (Some(e), Some(p)) => Some((e * float(leg.size) + p * float(s.filled)) / float(total)),
        (e, p) => p.or(e),
    };
    leg.size = total;
}

fn remove_fill(leg: &mut PairLeg, s: &Sent) {
    leg.size = (leg.size - s.filled).max(Decimal::ZERO);
}

type Publish<'a> = &'a (dyn Fn(&PairState) + Send + Sync);

/// Open the pair: both legs at once, one retry of a leg that failed outright, then trim.
/// `publish` sees every state change. `size` comes from `prepare`.
pub async fn open(
    id: String,
    spec: &PairSpec,
    size: Decimal,
    x: &PairExec,
    publish: Publish<'_>,
) -> PairState {
    let mut s = PairState::new(id, spec);
    publish(&s);
    let both = Trade {
        is_open: true,
        long: size,
        short: size,
    };
    let (a, b) = trade(&mut s, x, both, publish).await;
    let mut errors = vec![];
    for r in [&a, &b] {
        match r {
            Ok(r) => errors.extend(r.error.clone()),
            Err(e) => errors.push(e.clone()),
        }
    }
    if let Some(e) = [&a, &b].into_iter().find_map(|o| o.as_ref().err()) {
        s.unhedged(e);
        publish(&s);
        return s;
    }
    // One retry for a leg that filled nothing while the other filled.
    if s.long.size.is_zero() != s.short.size.is_zero() {
        let missing = |own: Decimal, other: Decimal| match own.is_zero() {
            true => other,
            false => Decimal::ZERO,
        };
        let retry = Trade {
            is_open: true,
            long: missing(s.long.size, s.short.size),
            short: missing(s.short.size, s.long.size),
        };
        let (a, b) = trade(&mut s, x, retry, publish).await;
        for r in [a, b] {
            match r {
                Ok(r) => errors.extend(r.error),
                Err(e) => {
                    s.unhedged(&e);
                    publish(&s);
                    return s;
                }
            }
        }
    }
    trim(&mut s, x, errors, publish).await;
    publish(&s);
    s
}

/// Bring the bigger leg down to the smaller one (reduce-only) and set the final status.
async fn trim(s: &mut PairState, x: &PairExec, mut errors: Vec<String>, publish: Publish<'_>) {
    if s.long.size != s.short.size {
        // Whole lots only: a sub-lot remainder can't be traded and stays as residual delta.
        let excess = |own: Decimal, other: Decimal, leg: &LegExec| {
            let lot = dec(leg.market.lot.unwrap_or(0.0));
            floor_to((own - other).max(Decimal::ZERO), lot)
        };
        let t = Trade {
            is_open: false,
            long: excess(s.long.size, s.short.size, &x.long),
            short: excess(s.short.size, s.long.size, &x.short),
        };
        let (a, b) = trade(s, x, t, publish).await;
        for r in [a, b] {
            match r {
                Ok(r) => errors.extend(r.error.map(|e| format!("trim: {e}"))),
                Err(e) => return s.unhedged(&format!("trim: {e}")),
            }
        }
    }
    let msg = (!errors.is_empty()).then(|| errors.join("; "));
    let lot = |l: &LegExec| dec(l.market.lot.unwrap_or(0.0));
    let residual = (s.long.size - s.short.size).abs();
    if residual >= lot(&x.long).max(lot(&x.short)) {
        s.set(PairStatus::Unhedged, msg);
    } else if s.long.size.is_zero() || s.short.size.is_zero() {
        s.set(PairStatus::Failed, msg);
    } else if residual.is_zero() {
        s.set(PairStatus::Open, msg);
    } else {
        errors.push(format!("residual delta {residual} (under one lot)"));
        s.set(PairStatus::Open, Some(errors.join("; ")));
    }
}

/// Close both legs reduce-only. A leg still open after its first try gets one retry for the
/// rest. Works from `Unhedged` too (legs of different sizes, orders with unknown results).
pub async fn close(mut s: PairState, x: &PairExec, publish: Publish<'_>) -> PairState {
    let had_record = [&s.long, &s.short]
        .iter()
        .any(|l| l.pending.is_some() || !l.size.is_zero());
    s.set(PairStatus::Closing, None);
    publish(&s);
    let mut unknown = settle_pending(&mut s, x).await;
    if !had_record && let Some(why) = unrecorded(x).await {
        s.set(PairStatus::Unhedged, Some(why));
        publish(&s);
        return s;
    }
    let mut errors = vec![];
    for _ in 0..2 {
        // A leg with an unknown order is never sent another one.
        let left = |l: &PairLeg| match l.pending {
            Some(_) => Decimal::ZERO,
            None => l.size,
        };
        let t = Trade {
            is_open: false,
            long: left(&s.long),
            short: left(&s.short),
        };
        if t.long.is_zero() && t.short.is_zero() {
            break;
        }
        let (a, b) = trade(&mut s, x, t, publish).await;
        for r in [a, b] {
            match r {
                Ok(r) => errors.extend(r.error),
                Err(e) => unknown.push(e),
            }
        }
    }
    if !unknown.is_empty() {
        s.unhedged(&unknown.join("; "));
        publish(&s);
        return s;
    }
    // Refused although the pair says it holds something: closed or liquidated elsewhere?
    for (leg, x, side, owner) in [
        (&mut s.long, &x.long, Side::Long, &x.owner),
        (&mut s.short, &x.short, Side::Short, &x.owner),
    ] {
        if leg.size > Decimal::ZERO
            && let Some(now) = held(x, side, owner).await
        {
            leg.size = leg.size.min(now.max(Decimal::ZERO));
        }
    }
    let msg = (!errors.is_empty()).then(|| format!("close: {}", errors.join("; ")));
    if s.long.size.is_zero() && s.short.size.is_zero() {
        s.set(PairStatus::Closed, None);
    } else if s.long.size == s.short.size {
        s.set(PairStatus::Open, msg.map(|m| format!("{m}. Still hedged")));
    } else {
        s.set(PairStatus::Unhedged, msg);
    }
    publish(&s);
    s
}

/// Resolves both legs' pending orders; the ones still unknown.
async fn settle_pending(s: &mut PairState, x: &PairExec) -> Vec<String> {
    let (a, b) = tokio::join!(
        resolve(&mut s.long, &x.long, Side::Long, &x.owner),
        resolve(&mut s.short, &x.short, Side::Short, &x.owner)
    );
    [a, b]
        .into_iter()
        .filter_map(std::result::Result::err)
        .collect()
}

/// A pair that knows of nothing it holds (saved by an older Desk that quit while opening): why
/// it can't be called closed. Its size was never written down, so nothing is sent on a guess.
async fn unrecorded(x: &PairExec) -> Option<String> {
    for (leg, side) in [(&x.long, Side::Long), (&x.short, Side::Short)] {
        // A token balance says nothing about this pair.
        if is_spot(&leg.market) {
            continue;
        }
        let name = venue_name(leg.market.venue);
        let symbol = &leg.market.symbol;
        match held(leg, side, &x.owner).await {
            Some(n) if n <= Decimal::ZERO => {}
            Some(n) => {
                return Some(format!(
                    "{name} holds {n} {symbol} and this pair has no record of its size. Close it \
                     from Positions, then close the pair"
                ));
            }
            None => return Some(format!("{name} can't be read right now. Try again")),
        }
    }
    None
}

/// A fresh pair id.
pub fn new_id() -> String {
    let mut r = Rng::from_entropy();
    uuid(r.next_u64(), r.next_u64())
}

/// Funding per hour boundary passed. Payments venues (Pacifica): exact since open, pro rata.
/// Others (Phoenix): estimate from settled rates of missed hours, current rate for the rest.
pub async fn accrue_funding(
    s: &mut PairState,
    long: &dyn Venue,
    short: &dyn Venue,
    owner: &Pubkey,
    now: i64,
) -> bool {
    let hour = now / HOUR_MS * HOUR_MS;
    if hour <= s.funding_hour || !s.status.is_held() {
        return false;
    }
    let (opened_at, since) = (s.opened_at, s.funding_hour);
    for (leg, venue, sign) in [(&mut s.long, long, 1.0), (&mut s.short, short, -1.0)] {
        if leg.size.is_zero() || leg.venue == VenueId::Solana {
            continue;
        }
        match venue.funding_payments(owner, opened_at).await {
            Ok(rows) => {
                let size = float(leg.size);
                leg.funding_usd = rows
                    .iter()
                    .filter(|r| r.symbol == leg.symbol && r.position_size > 0.0)
                    .map(|r| r.payout_usd * (size / r.position_size).min(1.0))
                    .sum();
                leg.funding_estimated = false;
            }
            Err(Error::Rejected { code, .. }) if code == "unsupported" => {
                let Some((rate, mark)) = rate_and_mark(venue, leg).await else {
                    continue;
                };
                let settled: Vec<f64> = venue
                    .funding_history(&leg.symbol, since + 1, hour)
                    .await
                    .map(|r| r.iter().map(|r| r.rate).collect())
                    .unwrap_or_default();
                let unsettled = ((hour - since) / HOUR_MS - settled.len() as i64).max(0);
                let rates = settled.iter().sum::<f64>() + rate * unsettled as f64;
                // Positive rate: longs pay shorts.
                leg.funding_usd -= sign * rates * float(leg.size) * mark;
                leg.funding_estimated = true;
            }
            // Read failed: Pacifica's next pass re-sums from scratch.
            Err(e) => tracing::debug!(error = %e, "pair funding read failed"),
        }
    }
    s.funding_hour = hour;
    s.updated_at = now;
    true
}

/// Current hourly rate (positive: longs pay) and mark of a leg's market.
async fn rate_and_mark(venue: &dyn Venue, leg: &PairLeg) -> Option<(f64, f64)> {
    let id = Market::make_id(leg.venue, &leg.symbol);
    let t = venue
        .tickers()
        .await
        .ok()?
        .into_iter()
        .find(|t| t.market_id == id)?;
    Some((t.funding_long?, t.mark.unwrap_or(t.last)))
}

/// Pair now pays funding on net (long rate above short; spot pays none). Unknown rates: not
/// flipped.
pub async fn spread_flipped(s: &PairState, long: &dyn Venue, short: &dyn Venue) -> bool {
    let l = async {
        if s.long.venue == VenueId::Solana {
            Some(0.0)
        } else {
            rate_and_mark(long, &s.long).await.map(|(r, _)| r)
        }
    };
    let (l, r) = tokio::join!(l, rate_and_mark(short, &s.short));
    matches!((l, r), (Some(l), Some((r, _))) if l > r)
}
