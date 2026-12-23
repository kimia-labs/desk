//! Funding-arb pairs: a long perp on one venue and an equal short on another, opened and closed
//! together.
//!
//! - `prepare` checks both venues before anything is sent; a failed check sends nothing.
//! - Both legs go out at once as market orders capped at `max_slippage_bps` (marketable IOC).
//! - A leg that failed outright (the venue said no, or `order_status` proved it never ran) is
//!   retried once. Then the bigger leg is trimmed reduce-only down to the smaller one.
//! - A result still unknown after `order_status` is never re-sent and nothing is unwound on a
//!   guess: the pair goes `Unhedged` for the user to check. So does a failed trim.
//! - Funding per leg: the venue's own payments where it has them, else an hourly estimate.
//! - `auto_close` (opt-in): the app closes an open pair once `spread_flipped`.
//! - The long leg may be spot (venue `solana`, a Jupiter swap): no leverage or margin check, no
//!   funding, and its trim/close is a plain sell of the tokens held.

#[cfg(test)]
mod tests;

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use desk_model::{
    Decimal, Error, Market, MarketKind, OrderKind, OrderRequest, OrderSide, OrderStatus, Pubkey,
    Result, Signer, Size, Venue, VenueId,
};
use serde::{Deserialize, Serialize};

use crate::algo::plan::{Rng, child_id, dec, float, floor_to, uuid};

/// Same asset under two names, (Pacifica, Phoenix). Checked live 2026-12-08: same underlying,
/// USD quote, 1 unit = 1 unit (prices within 0.01%). SKHYNIX / SKHY is left out: Phoenix SKHY is
/// an ADS priced 7.36× below Pacifica's share, not a clean multiple.
pub const ALIASES: &[(&str, &str)] = &[("XAU", "GOLD"), ("XAG", "SILVER"), ("CL", "WTIOIL")];

pub const MAX_SLIPPAGE_BPS: u32 = 500;
const HOUR_MS: i64 = 3_600_000;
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

fn venue_name(v: VenueId) -> &'static str {
    match v {
        VenueId::Pacifica => "Pacifica",
        VenueId::Phoenix => "Phoenix",
        VenueId::JupiterPredict => "Jupiter",
        VenueId::Solana => "Solana",
    }
}

fn is_spot(m: &Market) -> bool {
    m.kind == MarketKind::Spot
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

    fn from_result(r: &desk_model::OrderResult) -> Self {
        let error = match r.status {
            OrderStatus::Rejected | OrderStatus::Cancelled => Some(
                r.message
                    .clone()
                    .unwrap_or_else(|| format!("{:?}", r.status)),
            ),
            _ => None,
        };
        Self {
            filled: dec(r.filled_size),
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

/// Place one order; an `Unknown` answer is looked up by client id before anyone acts on it.
/// No order = nothing filled, no error.
async fn settle(leg: &LegExec, req: Option<OrderRequest>, owner: &Pubkey) -> Outcome {
    let Some(req) = req else {
        return Ok(Sent {
            filled: Decimal::ZERO,
            price: None,
            error: None,
        });
    };
    match leg.venue.place_order(&req, leg.signer.as_ref()).await {
        Ok(r) => Ok(Sent::from_result(&r)),
        Err(Error::Unknown(why)) => match leg.venue.order_status(owner, &req.client_id).await {
            Ok(Some(r)) => Ok(Sent::from_result(&r)),
            Ok(None) => Ok(Sent::failed(format!("never executed ({why})"))),
            Err(e) => Err(format!(
                "{} order {} result unknown: {e}",
                venue_name(leg.market.venue),
                req.client_id
            )),
        },
        Err(e) => Ok(Sent::failed(e)),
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

/// Open the pair: both legs at once, one retry of a leg that failed outright, then trim.
/// `publish` sees every state change. `size` comes from `prepare`.
pub async fn open(
    id: String,
    spec: &PairSpec,
    size: Decimal,
    x: &PairExec,
    publish: &(dyn Fn(&PairState) + Send + Sync),
) -> PairState {
    let mut s = PairState::new(id, spec);
    publish(&s);
    let (lm, sm) = (&x.long.market, &x.short.market);
    let lo = s.order(lm, OrderSide::Buy, size, false);
    let so = s.order(sm, OrderSide::Sell, size, false);
    let (a, b) = tokio::join!(
        settle(&x.long, lo, &x.owner),
        settle(&x.short, so, &x.owner)
    );
    let mut errors = vec![];
    for (leg, r) in [(&mut s.long, &a), (&mut s.short, &b)] {
        match r {
            Ok(r) => {
                add_fill(leg, r);
                errors.extend(r.error.clone());
            }
            Err(e) => errors.push(e.clone()),
        }
    }
    if let Some(e) = [&a, &b].into_iter().find_map(|o| o.as_ref().err()) {
        s.unhedged(e);
        publish(&s);
        return s;
    }
    // One retry for a leg that filled nothing while the other filled.
    let retry = if s.long.size.is_zero() && !s.short.size.is_zero() {
        Some((&x.long, OrderSide::Buy, s.short.size))
    } else if s.short.size.is_zero() && !s.long.size.is_zero() {
        Some((&x.short, OrderSide::Sell, s.long.size))
    } else {
        None
    };
    if let Some((leg, side, want)) = retry {
        let o = s.order(&leg.market, side, want, false);
        match settle(leg, o, &x.owner).await {
            Ok(r) => {
                errors.extend(r.error.clone());
                add_fill(
                    if side == OrderSide::Buy {
                        &mut s.long
                    } else {
                        &mut s.short
                    },
                    &r,
                );
            }
            Err(e) => {
                s.unhedged(&e);
                publish(&s);
                return s;
            }
        }
    }
    trim(&mut s, x, errors).await;
    publish(&s);
    s
}

/// Bring the bigger leg down to the smaller one (reduce-only) and set the final status.
async fn trim(s: &mut PairState, x: &PairExec, mut errors: Vec<String>) {
    if s.long.size != s.short.size {
        let (leg, side, diff) = if s.long.size > s.short.size {
            (&x.long, OrderSide::Sell, s.long.size - s.short.size)
        } else {
            (&x.short, OrderSide::Buy, s.short.size - s.long.size)
        };
        // Whole lots only: a sub-lot remainder can't be traded and stays as residual delta.
        let diff = floor_to(diff, dec(leg.market.lot.unwrap_or(0.0)));
        let o = s.order(&leg.market, side, diff, true);
        match settle(leg, o, &x.owner).await {
            Ok(r) => {
                errors.extend(r.error.clone().map(|e| format!("trim: {e}")));
                remove_fill(
                    if side == OrderSide::Sell {
                        &mut s.long
                    } else {
                        &mut s.short
                    },
                    &r,
                );
            }
            Err(e) => return s.unhedged(&format!("trim: {e}")),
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
/// rest. Works from `Unhedged` too (legs of different sizes).
pub async fn close(
    mut s: PairState,
    x: &PairExec,
    publish: &(dyn Fn(&PairState) + Send + Sync),
) -> PairState {
    s.set(PairStatus::Closing, None);
    publish(&s);
    let mut errors = vec![];
    for _ in 0..2 {
        let (lm, sm) = (&x.long.market, &x.short.market);
        let lo = s.order(lm, OrderSide::Sell, s.long.size, true);
        let so = s.order(sm, OrderSide::Buy, s.short.size, true);
        if lo.is_none() && so.is_none() {
            break;
        }
        let (a, b) = tokio::join!(
            settle(&x.long, lo, &x.owner),
            settle(&x.short, so, &x.owner)
        );
        for (leg, r) in [(&mut s.long, &a), (&mut s.short, &b)] {
            if let Ok(r) = r {
                remove_fill(leg, r);
                errors.extend(r.error.clone());
            }
        }
        if let Some(e) = [&a, &b].into_iter().find_map(|o| o.as_ref().err()) {
            s.unhedged(e);
            publish(&s);
            return s;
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
