//! One algo's task: the per-kind state machines and the order plumbing they share.
//!
//! Safety rules:
//! - Order calls are never interrupted: pause/cancel are only noticed while waiting.
//! - An order whose outcome is unknown is reconciled with `order_status`; if that can't
//!   settle it the algo fails instead of re-placing.
//! - A resting order that left the book is filled only if the venue says so. Until it does,
//!   nothing else is placed; if it never does, the algo pauses.
//! - A refused order or a network error before sending is retried a few times, then the algo
//!   pauses: the user can resume it.
//! - A market/IOC child is sized from the previous one only once its fill is final.
//! - A quote older than `QUOTE_MAX_AGE` never starts an algo.
//! - Before Desk locks, opening orders are pulled and placed again after the unlock. Closing
//!   orders and stops stay. While it is locked nothing is sent.
//! - A trail runs only with a stop on the venue, and moves it only toward the price.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use desk_model::{
    Decimal, Error, OpenOrder, OpenOrderType, OrderKind, OrderRequest, OrderResult, OrderSide,
    OrderStatus, Side, Size, TimeInForce, TpSl, VenueAccount,
};
use tokio::sync::watch;
use tokio::time::Instant;

use super::plan::{
    Rng, beyond_limit, chase_limit, child_id, dec, far_side, float, floor_to, jittered,
    ladder_prices, ladder_weights, lot_weights, needs_reprice, own_side, round_to, slice_scale,
    split, twap_slice,
};
use super::{
    AlgoKind, AlgoSpec, AlgoState, AlgoStatus, Control, Curve, Exec, Fallback, Quote, Resting,
    Schedule, Shared, Stamped, TwapSlice, now_ms, reject, venue_name,
};

/// Minimum gap between two placements of a chase. Insilico doesn't publish one (GUESS 250ms);
/// a re-quote is a cancel plus a place, and Pacifica allows ~100 requests a minute.
pub(super) const REPRICE_MIN: Duration = Duration::from_secs(1);
const QUOTE_WAIT: Duration = Duration::from_secs(30);
const RECONCILE_AFTER: Duration = Duration::from_secs(2);
/// Checks of an order whose answer was lost. Venues can prove "never landed" only once its
/// signature expired (60 to 90 s), so this covers that.
const LOST_CHECKS: u32 = 12;
const LOST_EVERY: Duration = Duration::from_secs(10);
/// Tries of one order (each proven not to have landed) or of one cancel.
const TRIES: u32 = 5;
/// `order_status` checks (RECONCILE_AFTER apart) before an unsettled child fails the algo.
const SETTLE_CHECKS: u32 = 5;
/// The first quote an algo acts on must be at most this old: a cached book can be hours old.
const QUOTE_MAX_AGE: Duration = Duration::from_secs(5);
/// Consecutive refused chase placements (post-only crossing, rate limits) before giving up.
const MAX_REJECTS: u32 = 5;
/// Minimum gap between two moves of a trailing stop (each is a signed venue request).
pub(super) const TRAIL_EVERY: Duration = Duration::from_secs(5);
/// How often a stop missing from the account stream is looked up at the venue, and how long a
/// new one gets to show up there.
pub(super) const STOP_RECHECK: Duration = Duration::from_secs(15);
/// Moves smaller than this share of the price aren't worth a request.
const TRAIL_STEP_BPS: i64 = 5;
/// Waits without a deadline still wake this often to re-check state.
const IDLE_WAKE: Duration = Duration::from_secs(60);
/// How often a waiting algo looks whether Desk was unlocked.
const LOCK_POLL: Duration = Duration::from_secs(1);

pub(super) enum Halt {
    Stop(Control),
    /// Can go on later: the algo pauses with this message.
    Hold(String),
    Fail(String),
}

type Step<T> = std::result::Result<T, Halt>;

fn fail(e: impl std::fmt::Display) -> Halt {
    Halt::Fail(e.to_string())
}

/// `Refused`: the order is proven not to be on the venue.
enum Placed {
    Ok(OrderResult),
    Refused(Error),
}

/// Worth another try as it is: the venue or the network was busy, not the order wrong.
fn is_transient(e: &Error) -> bool {
    matches!(
        e,
        Error::RateLimited { .. } | Error::Network(_) | Error::Timeout | Error::Http { .. }
    )
}

/// 1, 2, 4, 8… seconds, or longer when the venue asks for it.
fn backoff(e: &Error, tries: u32) -> Duration {
    let wait = Duration::from_secs(1 << tries.min(5));
    match e {
        Error::RateLimited { retry_after_ms } => {
            wait.max(Duration::from_millis(*retry_after_ms).min(IDLE_WAKE))
        }
        _ => wait,
    }
}

/// What became of an order that left the book.
enum Gone {
    /// Still there, under this venue id: the stream was late.
    Listed(String),
    Ended {
        filled: Decimal,
    },
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChaseEnd {
    Filled,
    Timeout,
    Limit,
}

enum Slicer {
    Plain(TwapSlice),
    Chase {
        pct: u8,
        fallback: Fallback,
        max_distance_bps: Option<u32>,
    },
}

/// No further fills can come: market/IOC children are settled.
fn is_final(s: OrderStatus) -> bool {
    matches!(
        s,
        OrderStatus::Filled | OrderStatus::Cancelled | OrderStatus::Rejected
    )
}

fn is_resting(s: OrderStatus) -> bool {
    matches!(
        s,
        OrderStatus::Open | OrderStatus::PartiallyFilled | OrderStatus::Pending
    )
}

fn listed<'a>(r: &Resting, open: &'a [OpenOrder]) -> Option<&'a OpenOrder> {
    open.iter().find(|o| {
        (!r.venue_order_id.is_empty() && o.venue_order_id == r.venue_order_id)
            || o.client_id.as_deref() == Some(r.client_id.as_str())
    })
}

/// New fill on `r` from its row in the open orders.
fn track(r: &mut Resting, row: &OpenOrder, lot: Decimal) -> Decimal {
    r.seen = true;
    if r.venue_order_id.is_empty() {
        r.venue_order_id = row.venue_order_id.clone();
    }
    let filled_now = floor_to((r.size - dec(row.size)).max(Decimal::ZERO), lot);
    let delta = (filled_now - r.filled).max(Decimal::ZERO);
    r.filled += delta;
    delta
}

/// A batch child that neither rests nor filled anything.
fn failed(r: &Option<OrderResult>) -> bool {
    r.as_ref().is_none_or(|r| {
        matches!(r.status, OrderStatus::Rejected | OrderStatus::Cancelled) && r.filled_size <= 0.0
    })
}

fn limit_price(kind: &OrderKind) -> Option<Decimal> {
    match kind {
        OrderKind::Limit { price, .. } => Some(*price),
        _ => None,
    }
}

fn base_size(size: &Size) -> Decimal {
    match size {
        Size::Base(q) | Size::Usd(q) => *q,
    }
}

async fn changed<T>(rx: &mut watch::Receiver<T>) {
    if rx.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

pub(super) struct Ctx {
    shared: Arc<Shared>,
    exec: Exec,
    state: AlgoState,
    ctl: watch::Receiver<Control>,
    quotes: watch::Receiver<Option<Stamped>>,
    /// A fresh quote was seen: later ones are live updates of the same subscription.
    quoted: bool,
    account: watch::Receiver<Option<VenueAccount>>,
    /// The last `wait` saw a new account snapshot.
    account_changed: bool,
    /// Desk is about to lock.
    locking: watch::Receiver<bool>,
    /// Orders missing from the stream: failed lookups so far, and when to ask next.
    gone: HashMap<String, (u32, Instant)>,
    /// Somebody else cancelled an order of this algo.
    dropped: u32,
    /// Ladder orders pulled for a lock, to be placed again: (price, size).
    pulled: Vec<(Decimal, Decimal)>,
    rng: Rng,
}

pub(super) async fn drive(mut ctx: Ctx) {
    let (status, message) = match run(&mut ctx).await {
        Ok(msg) => (AlgoStatus::Done, msg),
        Err(Halt::Stop(Control::Pause)) => (AlgoStatus::Paused, None),
        Err(Halt::Stop(_)) => (AlgoStatus::Cancelled, None),
        Err(Halt::Hold(m)) => (AlgoStatus::Paused, Some(m)),
        Err(Halt::Fail(m)) => (AlgoStatus::Failed, Some(m)),
    };
    let left = match ctx.cancel_resting().await {
        Err(Halt::Fail(m) | Halt::Hold(m)) => m,
        _ => return ctx.finish(status, message),
    };
    // Paused: the order stays recorded and a resume takes it over.
    let status = match status {
        AlgoStatus::Paused => AlgoStatus::Paused,
        _ => AlgoStatus::Failed,
    };
    let left = format!(
        "{} may still be on {}: {left}",
        ctx.state.order_lines().join(", "),
        venue_name(ctx.state.spec.venue)
    );
    let said: Vec<String> = message.into_iter().chain([left]).collect();
    ctx.finish(status, Some(said.join(". ")));
}

async fn run(ctx: &mut Ctx) -> Step<Option<String>> {
    match ctx.state.spec.kind.clone() {
        AlgoKind::Chase {
            max_distance_bps,
            timeout_secs,
        } => chase_algo(ctx, max_distance_bps, timeout_secs).await,
        AlgoKind::Twap { schedule, slice } => twap(ctx, schedule, Slicer::Plain(slice)).await,
        AlgoKind::ChaseTwap {
            schedule,
            chase_pct,
            fallback,
            max_distance_bps,
        } => {
            let slicer = Slicer::Chase {
                pct: chase_pct,
                fallback,
                max_distance_bps,
            };
            twap(ctx, schedule, slicer).await
        }
        AlgoKind::Swarm { lots, irregular } => swarm(ctx, lots, irregular).await,
        AlgoKind::ScaleSide {
            orders,
            offset_bps,
            range_bps,
            price_curve,
            size_curve,
            post_only,
        } => {
            let ladder = Ladder {
                orders,
                offset_bps,
                range_bps,
                price_curve,
                size_curve,
                post_only,
            };
            scale_side(ctx, ladder).await
        }
        AlgoKind::Trail { distance_bps } => trail(ctx, distance_bps).await,
    }
}

/// The position a trail protects, and where its stop belongs.
struct Trailed {
    symbol: String,
    is_long: bool,
    distance: Decimal,
    tick: Decimal,
}

impl Trailed {
    fn new(spec: &AlgoSpec, distance_bps: u32, tick: Decimal) -> Self {
        Self {
            symbol: spec.symbol.clone(),
            is_long: spec.side == OrderSide::Sell,
            distance: Decimal::from(distance_bps) / Decimal::from(10_000),
            tick,
        }
    }

    fn side(&self) -> Side {
        if self.is_long {
            Side::Long
        } else {
            Side::Short
        }
    }

    fn tighter(&self, a: Decimal, b: Decimal) -> bool {
        if self.is_long { a > b } else { a < b }
    }

    /// Outer None: no such position. Inner: its stop.
    fn stop_in(&self, a: &VenueAccount) -> Option<Option<Decimal>> {
        a.positions
            .iter()
            .find(|p| p.symbol == self.symbol && p.side == self.side())
            .map(|p| p.stop_loss.map(dec))
    }

    /// The best price so far and the stop it asks for. When the price fell past that stop while
    /// it couldn't be moved, trailing starts over from here: a stop on the wrong side of the
    /// market would be refused, or close the position at once.
    fn target(&self, anchor: Option<Decimal>, q: &Quote) -> (Decimal, Decimal) {
        let now = if self.is_long { q.bid } else { q.ask };
        let factor = if self.is_long {
            Decimal::ONE - self.distance
        } else {
            Decimal::ONE + self.distance
        };
        let stop_for = |best: Decimal| round_to(best * factor, self.tick).normalize();
        match anchor {
            Some(a) if self.tighter(a, now) && self.tighter(now, stop_for(a)) => (a, stop_for(a)),
            _ => (now, stop_for(now)),
        }
    }

    async fn set(&self, x: &Exec, at: Decimal) -> desk_model::Result<()> {
        let leg = TpSl {
            trigger_price: at,
            limit_price: None,
        };
        x.venue
            .set_position_tpsl(
                &self.symbol,
                self.side(),
                None,
                Some(&leg),
                x.signer.as_ref(),
            )
            .await
    }

    /// A stop at `level` still listed after the position closed.
    fn orphan(&self, a: &VenueAccount, closing: OrderSide, level: Decimal) -> Option<String> {
        let near = |t: f64| (dec(t) - level).abs() <= self.tick.max(level * Decimal::new(1, 4));
        a.open_orders
            .iter()
            .find(|o| {
                o.symbol == self.symbol
                    && o.side == closing
                    && matches!(
                        o.order_type,
                        OpenOrderType::StopMarket | OpenOrderType::StopLimit
                    )
                    && o.trigger_price.is_some_and(near)
            })
            .map(|o| o.venue_order_id.clone())
    }
}

/// Before a trail runs: its stop must rest on the venue, or this fails. A tighter one already
/// there is kept. `false` = no such position. Other algos need nothing.
pub(super) async fn protect(state: &mut AlgoState, x: &Exec) -> desk_model::Result<bool> {
    let AlgoKind::Trail { distance_bps } = state.spec.kind else {
        return Ok(true);
    };
    let t = Trailed::new(&state.spec, distance_bps, x.rules.tick);
    let Some(held) = t.stop_in(&x.venue.account(&x.owner).await?) else {
        return Ok(false);
    };
    let book = x.venue.book(&t.symbol).await?;
    let quote = Quote::from_book(&book)
        .ok_or_else(|| reject(format!("no live order book for {}", t.symbol)))?;
    let (best, want) = t.target(state.anchor, &quote);
    state.anchor = Some(best);
    if held.is_some_and(|s| !t.tighter(want, s)) {
        return Ok(true);
    }
    if let Err(e) = t.set(x, want).await {
        // The answer may be lost while the stop landed: only the venue can say.
        tokio::time::sleep(RECONCILE_AFTER).await;
        let now = x.venue.account(&x.owner).await;
        let landed =
            matches!(now.as_ref().map(|a| t.stop_in(a)), Ok(Some(Some(s))) if !t.tighter(want, s));
        if !landed {
            return Err(reject(format!(
                "the stop could not be set, not trailing: {e}"
            )));
        }
    }
    state.stop = Some(want);
    Ok(true)
}

/// Ends when the position is gone. Cancel, pause and failure all leave the last stop in place.
async fn trail(ctx: &mut Ctx, distance_bps: u32) -> Step<Option<String>> {
    let t = Trailed::new(&ctx.state.spec, distance_bps, ctx.exec.rules.tick);
    // Read now: the streamed snapshot may predate the position.
    let mut stop = match ctx.exec.venue.account(&ctx.exec.owner).await {
        Ok(a) => match t.stop_in(&a) {
            Some(s) => s,
            None => return trail_closed(ctx, &t).await,
        },
        Err(_) => ctx.state.stop,
    };
    let mut next_at = Instant::now();
    let mut recheck_at = Instant::now();
    let mut gone_at = Instant::now();
    let mut refused = 0;
    let mut is_fresh = false;
    // Only snapshots that arrive from here on can say the position is gone.
    ctx.account.borrow_and_update();
    loop {
        ctx.wait(Some(next_at.max(Instant::now() + TRAIL_EVERY)))
            .await?;
        is_fresh |= ctx.account_changed;
        if is_fresh {
            let held = ctx.account.borrow().as_ref().map(|a| t.stop_in(a));
            match held {
                // A missing row in the stream is no proof: ending here would stop protecting.
                Some(None) if Instant::now() >= gone_at => {
                    gone_at = Instant::now() + RECONCILE_AFTER;
                    let now = ctx.exec.venue.account(&ctx.exec.owner).await;
                    if let Ok(None) = now.as_ref().map(|a| t.stop_in(a)) {
                        return trail_closed(ctx, &t).await;
                    }
                }
                // A stop the user tightened by hand is never loosened.
                Some(Some(Some(s))) if stop.is_none_or(|cur| t.tighter(s, cur)) => stop = Some(s),
                // Cancelled by hand? The stream can lag a stop just set, so ask the venue.
                Some(Some(None)) if stop.is_some() && Instant::now() >= recheck_at => {
                    recheck_at = Instant::now() + STOP_RECHECK;
                    let now = ctx.exec.venue.account(&ctx.exec.owner).await;
                    if let Ok(Some(None)) = now.as_ref().map(|a| t.stop_in(a)) {
                        stop = None;
                    }
                }
                _ => {}
            }
        }
        let kept = stop.map_or("no stop is set".into(), |s| format!("stop stays at {s}"));
        // Nobody may be there to unlock: wait, don't prompt or give up.
        let is_locked = ctx.exec.signer.is_locked();
        ctx.say(match (is_locked, stop) {
            (true, _) => format!("Desk is locked, {kept}"),
            (false, Some(s)) => format!("stop at {s}"),
            (false, None) => kept.clone(),
        });
        // A dropped feed is no reason to give up: the venue holds the stop meanwhile.
        let live = (*ctx.quotes.borrow()).filter(|s| s.at.elapsed() <= QUOTE_MAX_AGE);
        let Some(quote) = live.map(|s| s.quote) else {
            continue;
        };
        let (best, want) = t.target(ctx.state.anchor, &quote);
        ctx.state.anchor = Some(best);
        let step = t.tick.max(best * Decimal::new(TRAIL_STEP_BPS, 4));
        let worth_moving = stop.is_none_or(|s| t.tighter(want, s) && (want - s).abs() >= step);
        if !worth_moving || is_locked || Instant::now() < next_at {
            continue;
        }
        // The stream may lag a stop the user just tightened: look before replacing it.
        let sent = match ctx.exec.venue.account(&ctx.exec.owner).await {
            Ok(a) => match t.stop_in(&a) {
                None => return trail_closed(ctx, &t).await,
                Some(Some(s)) if !t.tighter(want, s) => {
                    stop = Some(s);
                    continue;
                }
                Some(_) => t.set(&ctx.exec, want).await,
            },
            Err(e) => Err(e),
        };
        next_at = Instant::now() + TRAIL_EVERY;
        match sent {
            Ok(()) => {
                refused = 0;
                stop = Some(want);
                recheck_at = Instant::now() + STOP_RECHECK;
                ctx.state.stop = stop;
                ctx.state.message = Some(format!("stop at {want}"));
                ctx.publish();
            }
            Err(e) if is_transient(&e) => {}
            // Setting the same stop again is harmless, so an unknown outcome is retried too.
            Err(e) => {
                refused += 1;
                if refused >= MAX_REJECTS {
                    return Err(fail(format!("trailing stopped, {kept}: {e}")));
                }
            }
        }
    }
}

/// Venues drop a closed position's stop themselves; one that is still listed is cancelled, so it
/// can't hit a later position.
async fn trail_closed(ctx: &mut Ctx, t: &Trailed) -> Step<Option<String>> {
    let done = Ok(Some("position closed".into()));
    let Some(level) = ctx.state.stop else {
        return done;
    };
    let closing = ctx.state.spec.side;
    let mut tries = 0;
    let why = loop {
        ctx.sleep_until(Instant::now() + RECONCILE_AFTER).await?;
        let failure = match ctx.exec.venue.account(&ctx.exec.owner).await {
            // Opened again: that stop may be all that protects it.
            Ok(a) if t.stop_in(&a).is_some() => {
                return Ok(Some(
                    "position closed; a new one is open, check its stop-loss".into(),
                ));
            }
            Ok(a) => match t.orphan(&a, closing, level) {
                None => return done,
                Some(_) if ctx.exec.signer.is_locked() => {
                    ctx.say(format!(
                        "position closed; its stop at {level} is removed when you unlock"
                    ));
                    continue;
                }
                Some(id) => {
                    let signer = ctx.exec.signer.as_ref();
                    match ctx.exec.venue.cancel_order(&t.symbol, &id, signer).await {
                        Ok(()) => "still listed".into(),
                        Err(e) => e.to_string(),
                    }
                }
            },
            Err(e) => e.to_string(),
        };
        tries += 1;
        if tries >= SETTLE_CHECKS {
            break failure;
        }
    };
    Err(fail(format!(
        "position closed, but its stop at {level} may still be on the venue: cancel it in Open orders ({why})"
    )))
}

async fn chase_algo(
    ctx: &mut Ctx,
    max_distance_bps: Option<u32>,
    timeout_secs: Option<u64>,
) -> Step<Option<String>> {
    // ponytail: the timeout restarts on resume; store a wall-clock deadline if that matters.
    let deadline = timeout_secs.map(|s| Instant::now() + Duration::from_secs(s));
    let anchor = match ctx.state.anchor {
        Some(a) => a,
        None => {
            let a = own_side(ctx.state.spec.side, &ctx.quote().await?);
            ctx.state.anchor = Some(a);
            ctx.publish();
            a
        }
    };
    let limit = max_distance_bps.map(|b| chase_limit(ctx.state.spec.side, anchor, b));
    let size = ctx.remaining();
    Ok(match ctx.chase(size, deadline, limit).await? {
        ChaseEnd::Filled => None,
        ChaseEnd::Timeout => Some("timed out".into()),
        ChaseEnd::Limit => Some("price passed the chase limit".into()),
    })
}

async fn twap(ctx: &mut Ctx, s: Schedule, slicer: Slicer) -> Step<Option<String>> {
    let interval = Duration::from_secs(s.duration_secs) / s.slices;
    let rules = ctx.exec.rules;
    while ctx.state.slices_done < s.slices {
        ctx.unlocked().await?;
        let remaining = ctx.remaining();
        if remaining < rules.min_order() {
            break;
        }
        let slices_left = s.slices - ctx.state.slices_done;
        let scale = slice_scale(s.irregular, &mut ctx.rng);
        let qty = twap_slice(remaining, slices_left, rules.lot, rules.min_order(), scale);
        let next_at = Instant::now() + jittered(interval, s.jitter_pct, &mut ctx.rng);
        match &slicer {
            Slicer::Plain(slice) => ctx.take(qty, *slice).await?,
            Slicer::Chase {
                pct,
                fallback,
                max_distance_bps,
            } => {
                let chase_for = interval.mul_f64(f64::from(*pct) / 100.0);
                let last = slices_left == 1;
                ctx.chase_slice(qty, chase_for, *fallback, *max_distance_bps, last)
                    .await?
            }
        }
        ctx.state.slices_done += 1;
        ctx.publish();
        if ctx.state.slices_done < s.slices {
            ctx.sleep_until(next_at).await?;
        }
    }
    Ok(ctx.unfilled_note())
}

async fn swarm(ctx: &mut Ctx, lots: u32, irregular: bool) -> Step<Option<String>> {
    ctx.refuse_interrupted_batch()?;
    let rules = ctx.exec.rules;
    let remaining = ctx.remaining();
    let mut sizes = split(
        remaining,
        &lot_weights(lots, irregular, &mut ctx.rng),
        rules.lot,
    );
    if sizes.iter().any(|q| *q < rules.min_order()) {
        sizes = split(
            remaining,
            &lot_weights(lots, false, &mut ctx.rng),
            rules.lot,
        );
    }
    let market = OrderKind::Market { slippage_bps: None };
    let reqs: Vec<OrderRequest> = sizes
        .into_iter()
        .map(|q| ctx.request(market.clone(), q))
        .collect();
    let results = ctx.send_batch(&reqs).await?;
    Ok(ctx.batch_note(&results).or_else(|| ctx.unfilled_note()))
}

struct Ladder {
    orders: u32,
    offset_bps: u32,
    range_bps: u32,
    price_curve: Curve,
    size_curve: Curve,
    post_only: bool,
}

/// Places the ladder (or adopts one restored after a restart), then tracks it until every order
/// filled; cancelling the algo pulls what still rests.
async fn scale_side(ctx: &mut Ctx, l: Ladder) -> Step<Option<String>> {
    let post_only = l.post_only;
    let note = if ctx.state.ladder.is_empty() {
        Some(place_ladder(ctx, l).await?)
    } else {
        None
    };
    loop {
        let is_settled = ctx.sync_resting().await?;
        if !ctx.pulled.is_empty() {
            ctx.unlocked().await?;
            let again = std::mem::take(&mut ctx.pulled);
            let kept = std::mem::take(&mut ctx.state.ladder);
            ctx.rest_batch(again, post_only).await?;
            ctx.state.ladder.extend(kept);
            ctx.publish();
            continue;
        }
        if ctx.state.ladder.is_empty() {
            return Ok(match ctx.dropped {
                0 => note.or_else(|| ctx.unfilled_note()),
                n => Some(format!(
                    "{n} of its orders were cancelled outside this algo, {} left unfilled",
                    ctx.remaining()
                )),
            });
        }
        let until = (!is_settled).then(|| Instant::now() + RECONCILE_AFTER);
        ctx.wait(until).await?;
    }
}

async fn place_ladder(ctx: &mut Ctx, l: Ladder) -> Step<String> {
    ctx.refuse_interrupted_batch()?;
    ctx.unlocked().await?;
    let rules = ctx.exec.rules;
    let side = ctx.state.spec.side;
    let quote = own_side(side, &ctx.quote().await?);
    let prices = ladder_prices(
        side,
        quote,
        l.orders,
        l.offset_bps,
        l.range_bps,
        l.price_curve,
        rules.tick,
    );
    if prices.windows(2).any(|w| w[0] == w[1]) || prices.iter().any(|p| *p <= Decimal::ZERO) {
        return Err(fail(format!(
            "range too narrow for {} orders at tick {}",
            l.orders, rules.tick
        )));
    }
    let sizes = split(
        ctx.remaining(),
        &ladder_weights(l.orders, l.size_curve),
        rules.lot,
    );
    if sizes.iter().any(|q| *q < rules.min_order()) {
        return Err(fail(format!(
            "size too small for {} orders with this size curve",
            l.orders
        )));
    }
    let results = ctx
        .rest_batch(prices.into_iter().zip(sizes).collect(), l.post_only)
        .await?;
    ctx.publish();
    let placed = results.iter().filter(|r| !failed(r)).count();
    Ok(ctx
        .batch_note(&results)
        .unwrap_or_else(|| format!("{placed} orders placed")))
}

impl Ctx {
    pub(super) fn new(
        shared: Arc<Shared>,
        state: AlgoState,
        exec: Exec,
        ctl: watch::Receiver<Control>,
    ) -> Self {
        let venue = state.spec.venue;
        Self {
            quotes: shared.feeds.quotes(venue, &state.spec.symbol),
            quoted: false,
            account: shared.feeds.account_rx(venue),
            account_changed: false,
            locking: shared.locking.subscribe(),
            gone: HashMap::new(),
            dropped: 0,
            pulled: vec![],
            shared,
            exec,
            state,
            ctl,
            rng: Rng::from_entropy(),
        }
    }

    // ---------- state ----------

    fn publish(&mut self) {
        self.state.updated_at = now_ms();
        self.shared.publish(&self.state, false);
    }

    /// Publishes `message` if it says something new.
    fn say(&mut self, message: String) {
        if self.state.message.as_ref() != Some(&message) {
            self.state.message = Some(message);
            self.publish();
        }
    }

    fn finish(&mut self, status: AlgoStatus, message: Option<String>) {
        self.state.status = status;
        self.state.message = message;
        self.state.updated_at = now_ms();
        self.shared.publish(&self.state, true);
    }

    fn remaining(&self) -> Decimal {
        (self.state.spec.size - self.state.filled).max(Decimal::ZERO)
    }

    /// Without a price the fill is assumed at the running average (or leaves it unset).
    fn record_fill(&mut self, qty: Decimal, price: Option<f64>) {
        if qty <= Decimal::ZERO {
            return;
        }
        if let Some(px) = price.or(self.state.avg_price) {
            let (old, add) = (float(self.state.filled), float(qty));
            let avg = self.state.avg_price.unwrap_or(px);
            self.state.avg_price = Some((avg * old + px * add) / (old + add));
        }
        self.state.filled += qty;
    }

    fn unfilled_note(&self) -> Option<String> {
        let left = self.remaining();
        (left > Decimal::ZERO).then(|| format!("{left} left unfilled"))
    }

    fn batch_note(&self, results: &[Option<OrderResult>]) -> Option<String> {
        let n = results.iter().filter(|r| failed(r)).count();
        let is_lost = |r: &&Option<OrderResult>| {
            (r.as_ref()).is_some_and(|r| r.status == OrderStatus::Pending)
        };
        match (n, results.iter().filter(is_lost).count()) {
            (0, 0) => None,
            (n, 0) => Some(format!("{n} of {} orders failed", results.len())),
            (n, lost) => Some(format!(
                "{n} of {} orders failed, {lost} not confirmed: check your positions",
                results.len()
            )),
        }
    }

    /// A batch has no per-lot progress to resume from: re-sending could double it.
    fn refuse_interrupted_batch(&self) -> Step<()> {
        if self.state.child_orders > 0 {
            return Err(fail(
                "its orders were already sent (or pulled on pause): \
                 check positions and open orders, then start a new one",
            ));
        }
        Ok(())
    }

    // ---------- waiting ----------

    fn check_ctl(&self) -> Step<()> {
        match *self.ctl.borrow() {
            Control::Run => Ok(()),
            c => Err(Halt::Stop(c)),
        }
    }

    /// Until a quote or account update, `until`, or a pause/cancel.
    async fn wait(&mut self, until: Option<Instant>) -> Step<()> {
        let until = until.unwrap_or_else(|| Instant::now() + IDLE_WAKE);
        let mut account_fired = false;
        tokio::select! {
            () = changed(&mut self.ctl) => {}
            () = changed(&mut self.locking) => {}
            () = changed(&mut self.quotes) => {}
            () = changed(&mut self.account) => account_fired = true,
            () = tokio::time::sleep_until(until) => {}
        }
        self.quotes.borrow_and_update();
        // `changed` marks the snapshot seen; a failed check means it already was.
        self.account_changed = account_fired || self.account.has_changed().unwrap_or(false);
        self.account.borrow_and_update();
        self.stand_by().await?;
        self.check_ctl()
    }

    /// Desk is about to lock, so the key is still there: opening orders come off the book now.
    /// Closing ones and stops stay. Returns once the lock is done.
    async fn stand_by(&mut self) -> Step<()> {
        self.check_ctl()?;
        let is_trail = matches!(self.state.spec.kind, AlgoKind::Trail { .. });
        if is_trail || !*self.locking.borrow_and_update() {
            return Ok(());
        }
        if !self.state.spec.reduce_only {
            let before = self.state.ladder.clone();
            // What can't be pulled stays recorded: whoever locks Desk names it.
            let _ = self
                .cancel_with(|ctx, r| {
                    if before.iter().any(|b| b.client_id == r.client_id) {
                        ctx.pulled.push((r.price, r.size - r.filled));
                    }
                })
                .await;
        }
        self.shared.stood_by(&self.state.id);
        while *self.locking.borrow() {
            tokio::select! {
                () = changed(&mut self.ctl) => self.check_ctl()?,
                () = changed(&mut self.locking) => {}
            }
        }
        Ok(())
    }

    /// Holds the algo while Desk is locked: signing then would prompt an empty chair and fail it.
    async fn unlocked(&mut self) -> Step<()> {
        self.stand_by().await?;
        if !self.exec.signer.is_locked() {
            return Ok(());
        }
        let before = self.state.message.clone();
        self.say("Desk is locked: waiting for you to unlock".into());
        while self.exec.signer.is_locked() {
            self.wait(Some(Instant::now() + LOCK_POLL)).await?;
        }
        self.state.message = before;
        self.publish();
        Ok(())
    }

    async fn sleep_until(&mut self, at: Instant) -> Step<()> {
        loop {
            self.stand_by().await?;
            tokio::select! {
                () = changed(&mut self.ctl) => {}
                () = changed(&mut self.locking) => {}
                () = tokio::time::sleep_until(at) => return self.check_ctl(),
            }
        }
    }

    /// The latest quote; the first one this task acts on must be fresh.
    async fn quote(&mut self) -> Step<Quote> {
        let give_up = Instant::now() + QUOTE_WAIT;
        loop {
            self.stand_by().await?;
            let latest = *self.quotes.borrow_and_update();
            if let Some(s) = latest.filter(|s| self.quoted || s.at.elapsed() <= QUOTE_MAX_AGE) {
                self.quoted = true;
                let tick = self.exec.rules.tick;
                return Ok(Quote {
                    bid: round_to(s.quote.bid, tick),
                    ask: round_to(s.quote.ask, tick),
                });
            }
            if Instant::now() >= give_up {
                return Err(Halt::Hold(format!(
                    "no live order book for {}: resume when it is back",
                    self.state.spec.symbol
                )));
            }
            tokio::select! {
                () = changed(&mut self.ctl) => {}
                () = changed(&mut self.locking) => {}
                () = changed(&mut self.quotes) => {}
                () = tokio::time::sleep_until(give_up) => {}
            }
            self.check_ctl()?;
        }
    }

    // ---------- orders ----------

    fn request(&mut self, kind: OrderKind, qty: Decimal) -> OrderRequest {
        let client_id = child_id(&self.state.id, self.state.child_orders);
        self.state.child_orders += 1;
        let spec = &self.state.spec;
        OrderRequest {
            client_id,
            symbol: spec.symbol.clone(),
            side: spec.side,
            outcome: None,
            kind,
            size: Size::Base(qty),
            reduce_only: spec.reduce_only,
            leverage: None,
            take_profit: None,
            stop_loss: None,
        }
    }

    /// The child id is published before sending, so a crash mid-send never reuses it.
    async fn place(&mut self, kind: OrderKind, qty: Decimal) -> Step<Placed> {
        self.unlocked().await?;
        let req = self.request(kind, qty);
        self.publish();
        let res = self
            .exec
            .venue
            .place_order(&req, self.exec.signer.as_ref())
            .await;
        self.settle(&req.client_id, res).await
    }

    async fn settle(
        &mut self,
        client_id: &str,
        res: desk_model::Result<OrderResult>,
    ) -> Step<Placed> {
        match res {
            Ok(r) => Ok(Placed::Ok(r)),
            Err(Error::Unknown(_)) => Ok(match self.reconcile(client_id).await? {
                Some(r) => Placed::Ok(r),
                None => Placed::Refused(Error::Network("the order never landed".into())),
            }),
            // Venues say `Unknown` whenever it may have been sent, so these never landed.
            Err(e) => Ok(Placed::Refused(e)),
        }
    }

    /// Looks up an order whose answer was lost. None: proven never to have landed. Fails when
    /// the venue can't tell for longer than the order could still land.
    async fn reconcile(&mut self, client_id: &str) -> Step<Option<OrderResult>> {
        let mut wait = RECONCILE_AFTER;
        let mut why = String::new();
        for _ in 0..LOST_CHECKS {
            tokio::time::sleep(wait).await;
            wait = LOST_EVERY;
            let venue = &self.exec.venue;
            match venue.order_status(&self.exec.owner, client_id).await {
                Ok(r) => return Ok(r),
                Err(e) => why = e.to_string(),
            }
        }
        Err(fail(format!(
            "order {client_id} outcome unknown ({why}): check open orders"
        )))
    }

    /// Sends all at once (one signature batch where the venue supports it). One answer per
    /// request, `None` when it never landed; fills are recorded.
    async fn send_batch(&mut self, reqs: &[OrderRequest]) -> Step<Vec<Option<OrderResult>>> {
        self.unlocked().await?;
        self.publish();
        let results = self
            .exec
            .venue
            .place_orders(reqs, self.exec.signer.as_ref())
            .await;
        let mut out = Vec::with_capacity(reqs.len());
        for (req, res) in reqs.iter().zip(results) {
            let r = match res {
                Ok(r) if r.status == OrderStatus::Pending => Some(
                    self.poll_status(&req.client_id, r, |s| s != OrderStatus::Pending)
                        .await,
                ),
                Ok(r) => Some(r),
                // Unsettled: tracked like a resting order, never sent again.
                Err(Error::Unknown(why)) => match self.reconcile(&req.client_id).await {
                    Ok(r) => r,
                    Err(_) => Some(OrderResult {
                        client_id: req.client_id.clone(),
                        venue_order_id: None,
                        status: OrderStatus::Pending,
                        filled_size: 0.0,
                        avg_price: None,
                        tx_signature: None,
                        message: Some(why),
                    }),
                },
                Err(_) => None,
            };
            if let Some(r) = &r {
                self.record_result(r, &req.kind);
            }
            out.push(r);
        }
        self.publish();
        Ok(out)
    }

    /// Places limits as one batch and tracks those that rest as the ladder.
    async fn rest_batch(
        &mut self,
        orders: Vec<(Decimal, Decimal)>,
        post_only: bool,
    ) -> Step<Vec<Option<OrderResult>>> {
        let tif = if post_only {
            TimeInForce::PostOnly
        } else {
            TimeInForce::Gtc
        };
        let lot = self.exec.rules.lot;
        let reqs: Vec<OrderRequest> = orders
            .into_iter()
            .map(|(price, q)| self.request(OrderKind::Limit { price, tif }, q))
            .collect();
        let results = self.send_batch(&reqs).await?;
        self.state.ladder = reqs
            .iter()
            .zip(&results)
            .filter_map(|(req, r)| {
                let r = r.as_ref().filter(|r| is_resting(r.status))?;
                Some(Resting {
                    venue_order_id: r.venue_order_id.clone().unwrap_or_default(),
                    client_id: req.client_id.clone(),
                    price: limit_price(&req.kind)?,
                    size: base_size(&req.size),
                    filled: floor_to(dec(r.filled_size), lot),
                    seen: false,
                    placed_at: now_ms(),
                })
            })
            .collect();
        Ok(results)
    }

    /// Re-reads `order_status` until `settled` holds or the checks run out; the latest answer.
    /// A part fill that stays the same counts as settled: venues keep saying "partly filled"
    /// for a market order that ran out of book.
    async fn poll_status(
        &mut self,
        client_id: &str,
        mut r: OrderResult,
        settled: impl Fn(OrderStatus) -> bool,
    ) -> OrderResult {
        for _ in 0..SETTLE_CHECKS {
            if settled(r.status) {
                break;
            }
            tokio::time::sleep(RECONCILE_AFTER).await;
            let st = self
                .exec
                .venue
                .order_status(&self.exec.owner, client_id)
                .await;
            if let Ok(Some(now)) = st {
                let is_same = now.filled_size == r.filled_size && now.status == r.status;
                r = now;
                if is_same && r.status == OrderStatus::PartiallyFilled {
                    break;
                }
            }
        }
        r
    }

    fn record_result(&mut self, r: &OrderResult, kind: &OrderKind) {
        let px = r.avg_price.or_else(|| self.price_hint(kind));
        self.record_fill(floor_to(dec(r.filled_size), self.exec.rules.lot), px);
    }

    /// Best guess at a fill price when the venue gives none: the limit, else the far touch.
    fn price_hint(&self, kind: &OrderKind) -> Option<f64> {
        let side = self.state.spec.side;
        limit_price(kind)
            .or_else(|| (*self.quotes.borrow()).map(|s| far_side(side, &s.quote)))
            .map(float)
    }

    /// One market (or touch-priced IOC) child. Busy venue or network: tried again a few times.
    /// Refused for good: the algo pauses, and a resume goes on from here.
    async fn take(&mut self, qty: Decimal, slice: TwapSlice) -> Step<()> {
        for tries in 0.. {
            self.unlocked().await?;
            let kind = match slice {
                TwapSlice::Market => OrderKind::Market { slippage_bps: None },
                TwapSlice::Touch => OrderKind::Limit {
                    price: far_side(self.state.spec.side, &self.quote().await?),
                    tif: TimeInForce::Ioc,
                },
            };
            let Some(e) = self.fill_now(kind, qty).await? else {
                break;
            };
            if self.exec.signer.is_locked() {
                continue;
            }
            if !is_transient(&e) || tries + 1 >= TRIES {
                return Err(Halt::Hold(format!("order refused, resume to go on: {e}")));
            }
            self.say(format!("trying again: {e}"));
            self.sleep_until(Instant::now() + backoff(&e, tries))
                .await?;
        }
        Ok(())
    }

    /// Market/IOC child; the error of one that never landed. Its fill must be final before the
    /// next child is sized from it.
    async fn fill_now(&mut self, kind: OrderKind, qty: Decimal) -> Step<Option<Error>> {
        let client_id = child_id(&self.state.id, self.state.child_orders);
        let r = match self.place(kind.clone(), qty).await? {
            Placed::Ok(r) => self.poll_status(&client_id, r, is_final).await,
            Placed::Refused(e) => return Ok(Some(e)),
        };
        self.record_result(&r, &kind);
        self.state.message = None;
        self.publish();
        if !is_final(r.status) && r.status != OrderStatus::PartiallyFilled {
            return Err(fail(format!(
                "order {client_id} still {:?} after {SETTLE_CHECKS} checks: check positions",
                r.status
            )));
        }
        Ok(None)
    }

    // ---------- chase ----------

    async fn chase_slice(
        &mut self,
        qty: Decimal,
        chase_for: Duration,
        fallback: Fallback,
        max_distance_bps: Option<u32>,
        last: bool,
    ) -> Step<()> {
        let side = self.state.spec.side;
        let limit = match max_distance_bps {
            Some(b) => Some(chase_limit(side, own_side(side, &self.quote().await?), b)),
            None => None,
        };
        let before = self.state.filled;
        let end = self
            .chase(qty, Some(Instant::now() + chase_for), limit)
            .await?;
        if end == ChaseEnd::Filled && !last {
            return Ok(());
        }
        let rest = if last {
            self.remaining()
        } else {
            qty - (self.state.filled - before)
        };
        let rest = floor_to(rest, self.exec.rules.lot);
        if (last || fallback == Fallback::Market) && rest >= self.exec.rules.min_order() {
            self.take(rest, TwapSlice::Market).await?;
        }
        Ok(())
    }

    /// Keeps one post-only limit at the own-side best quote until `size` more is filled, the
    /// deadline passes, or the quote moves past `limit`. A resting order adopted from before a
    /// pause counts toward `size`.
    async fn chase(
        &mut self,
        size: Decimal,
        deadline: Option<Instant>,
        limit: Option<Decimal>,
    ) -> Step<ChaseEnd> {
        let goal = self.state.filled + size;
        let (side, rules) = (self.state.spec.side, self.exec.rules);
        let mut next_place = Instant::now();
        let mut rejects = 0;
        loop {
            self.unlocked().await?;
            if !self.sync_resting().await? {
                self.wait(Some(Instant::now() + RECONCILE_AFTER)).await?;
                continue;
            }
            let left = goal - self.state.filled;
            if left < rules.min_order() {
                self.cancel_resting().await?;
                return Ok(ChaseEnd::Filled);
            }
            if self.dropped > 0 {
                return Err(Halt::Hold(
                    "its order was cancelled outside this algo: resume to go on".into(),
                ));
            }
            let now = Instant::now();
            if deadline.is_some_and(|d| now >= d) {
                self.cancel_resting().await?;
                return Ok(ChaseEnd::Timeout);
            }
            let target = own_side(side, &self.quote().await?);
            if limit.is_some_and(|l| beyond_limit(side, target, l)) {
                self.cancel_resting().await?;
                return Ok(ChaseEnd::Limit);
            }
            let ready = now >= next_place;
            let stale = self
                .state
                .resting
                .as_ref()
                .map(|r| needs_reprice(r.price, target, rules.tick));
            match stale {
                Some(true) if ready => {
                    self.cancel_resting().await?;
                    continue;
                }
                None if ready => {
                    next_place = now + REPRICE_MIN;
                    let qty = floor_to(left, rules.lot);
                    if let Some(e) = self.post(target, qty).await? {
                        rejects += 1;
                        if rejects > MAX_REJECTS {
                            return Err(Halt::Hold(format!(
                                "order refused {rejects} times, resume to go on: {e}"
                            )));
                        }
                        if is_transient(&e) {
                            next_place = Instant::now() + backoff(&e, rejects - 1);
                        }
                    } else {
                        rejects = 0;
                    }
                    continue;
                }
                Some(false) => self.wait(deadline).await?,
                _ => {
                    let until = deadline.map_or(next_place, |d| d.min(next_place));
                    self.wait(Some(until)).await?;
                }
            }
        }
    }

    /// Post-only limit at `price`. The reason when the venue refused it.
    async fn post(&mut self, price: Decimal, qty: Decimal) -> Step<Option<Error>> {
        let kind = OrderKind::Limit {
            price,
            tif: TimeInForce::PostOnly,
        };
        let client_id = child_id(&self.state.id, self.state.child_orders);
        let rests = |venue_order_id, filled| Resting {
            venue_order_id,
            client_id: client_id.clone(),
            price,
            size: qty,
            filled,
            seen: false,
            placed_at: now_ms(),
        };
        let placed = self.place(kind, qty).await;
        if matches!(placed, Err(Halt::Fail(_))) {
            // it may be on the book: kept on record, so it is cancelled or named to the user
            self.state.resting = Some(rests(String::new(), Decimal::ZERO));
        }
        let r = match placed? {
            Placed::Ok(r) => r,
            // Nobody approved it: asking again would only prompt again.
            Placed::Refused(e @ Error::Signer(_)) if !self.exec.signer.is_locked() => {
                return Err(Halt::Hold(e.to_string()));
            }
            Placed::Refused(e) => return Ok(Some(e)),
        };
        let filled = floor_to(dec(r.filled_size), self.exec.rules.lot);
        let px = Some(r.avg_price.unwrap_or(float(price)));
        match r.status {
            OrderStatus::Cancelled | OrderStatus::Rejected => {
                self.record_fill(filled, px);
                let why = r
                    .message
                    .unwrap_or_else(|| "post-only order refused".into());
                return Ok(Some(reject(why)));
            }
            OrderStatus::Filled => {
                self.record_fill(if filled > Decimal::ZERO { filled } else { qty }, px)
            }
            OrderStatus::Open | OrderStatus::PartiallyFilled | OrderStatus::Pending => {
                self.record_fill(filled, px);
                self.state.resting = Some(rests(r.venue_order_id.unwrap_or_default(), filled));
            }
        }
        self.publish();
        Ok(None)
    }

    fn orders(&self) -> Vec<Resting> {
        (self.state.resting.iter())
            .chain(&self.state.ladder)
            .cloned()
            .collect()
    }

    /// Fills of the resting orders from the latest account snapshot. False while the venue
    /// hasn't said what became of one that left the book; pauses when it can't.
    async fn sync_resting(&mut self) -> Step<bool> {
        let open = match self.account.borrow().as_ref() {
            Some(a) => a.open_orders.clone(),
            None => return Ok(true),
        };
        self.apply_open_orders(&open);
        let mut is_settled = true;
        for r in self.orders() {
            if !r.seen || listed(&r, &open).is_some() {
                self.gone.remove(&r.client_id);
                continue;
            }
            let (tries, ask_at) = (self.gone.get(&r.client_id)).map_or((0, Instant::now()), |g| *g);
            if Instant::now() < ask_at {
                is_settled &= tries == 0;
                continue;
            }
            match self.look_up(&r).await {
                Gone::Ended { filled } => self.ended(&r, filled, false),
                Gone::Listed(_) => {
                    let next = (0, Instant::now() + STOP_RECHECK);
                    self.gone.insert(r.client_id, next);
                }
                // Nothing is sized from a ladder order, so the rest of the ladder may stay.
                Gone::Unknown if tries + 1 >= LOST_CHECKS && self.state.resting.is_none() => {
                    self.say(format!(
                        "order {} left the book and {} can't say whether it filled",
                        r.venue_order_id,
                        venue_name(self.state.spec.venue)
                    ));
                    let next = (tries, Instant::now() + STOP_RECHECK);
                    self.gone.insert(r.client_id, next);
                }
                Gone::Unknown if tries + 1 >= LOST_CHECKS => {
                    return Err(Halt::Hold(format!(
                        "order {} left the book and {} can't say whether it filled: check your \
                         position before you resume",
                        r.venue_order_id,
                        venue_name(self.state.spec.venue)
                    )));
                }
                Gone::Unknown => {
                    is_settled = false;
                    let next = (tries + 1, Instant::now() + RECONCILE_AFTER);
                    self.gone.insert(r.client_id, next);
                }
            }
        }
        Ok(is_settled)
    }

    /// Asks the venue about an order that is missing from the open orders.
    async fn look_up(&self, r: &Resting) -> Gone {
        let (venue, owner) = (&self.exec.venue, &self.exec.owner);
        let lot = self.exec.rules.lot;
        let ended = |filled: Decimal| Gone::Ended {
            filled: floor_to(filled, lot).clamp(Decimal::ZERO, r.size),
        };
        let status = venue.order_status(owner, &r.client_id).await.ok().flatten();
        if let Some(s) = status.as_ref().filter(|s| is_final(s.status)) {
            let is_all = s.status == OrderStatus::Filled;
            return ended(if is_all { r.size } else { dec(s.filled_size) });
        }
        let Ok(account) = venue.account(owner).await else {
            return Gone::Unknown;
        };
        if let Some(row) = listed(r, &account.open_orders) {
            return Gone::Listed(row.venue_order_id.clone());
        }
        let Ok(fills) = venue.fills(owner).await else {
            return Gone::Unknown;
        };
        // Phoenix reports an order as it was when placed, and its fills name no order: only a
        // full set of fills at the order's own price proves anything there.
        let names_orders = fills.iter().any(|f| f.order_id.is_some());
        let half_tick = self.exec.rules.tick / Decimal::TWO;
        let filled: Decimal = fills
            .iter()
            .filter(|f| match names_orders {
                true => f.order_id.as_deref() == Some(r.venue_order_id.as_str()),
                false => {
                    f.symbol == self.state.spec.symbol
                        && f.side == self.state.spec.side
                        && f.at >= r.placed_at.max(self.state.started_at)
                        && (dec(f.price) - r.price).abs() < half_tick
                }
            })
            .map(|f| dec(f.size))
            .sum();
        match status {
            _ if filled + lot / Decimal::TWO >= r.size => ended(r.size),
            Some(s) if names_orders && s.status == OrderStatus::PartiallyFilled => {
                ended(filled.max(dec(s.filled_size)))
            }
            _ => Gone::Unknown,
        }
    }

    /// The venue's last word on an order. `ours`: this algo cancelled it.
    fn ended(&mut self, r: &Resting, filled: Decimal, ours: bool) {
        self.forget(&r.client_id);
        self.record_fill((filled - r.filled).max(Decimal::ZERO), Some(float(r.price)));
        if filled < r.size && !ours {
            self.dropped += 1;
        }
        self.publish();
    }

    /// Records new fills on every tracked order and drops the fully filled ones.
    fn apply_open_orders(&mut self, open: &[OpenOrder]) {
        let lot = self.exec.rules.lot;
        let fills: Vec<(Decimal, f64)> = (self.state.resting.iter_mut())
            .chain(self.state.ladder.iter_mut())
            .filter_map(|r| {
                let row = listed(r, open)?;
                Some((track(r, row, lot), float(r.price)))
            })
            .filter(|(q, _)| *q > Decimal::ZERO)
            .collect();
        if fills.is_empty() {
            return;
        }
        self.state.resting.take_if(|r| r.filled >= r.size);
        self.state.ladder.retain(|r| r.filled < r.size);
        for (q, px) in fills {
            self.record_fill(q, Some(px));
        }
        self.publish();
    }

    fn forget(&mut self, client_id: &str) {
        self.gone.remove(client_id);
        self.state.resting.take_if(|r| r.client_id == client_id);
        self.state.ladder.retain(|r| r.client_id != client_id);
    }

    async fn cancel_resting(&mut self) -> Step<()> {
        self.cancel_with(|_, _| {}).await
    }

    /// Cancel every tracked order; `on_cancelled` sees each one the venue took off the book.
    /// One that can't be cancelled stays recorded and the others still go; the error names why.
    // ponytail: a fill landing between the last account snapshot and the cancel is missed
    // (bounded by one re-quote); a venue fills feed would close that gap.
    async fn cancel_with(&mut self, on_cancelled: impl Fn(&mut Self, &Resting)) -> Step<()> {
        let snapshot = (self.account.borrow().as_ref()).map(|a| a.open_orders.clone());
        self.apply_open_orders(&snapshot.unwrap_or_default());
        let mut left = None;
        for r in self.orders() {
            match self.cancel_one(&r).await {
                Ok(true) => on_cancelled(self, &r),
                Ok(false) => {}
                Err(Halt::Fail(m)) => left = Some(m),
                Err(h) => return Err(h),
            }
        }
        left.map_or(Ok(()), |m| Err(Halt::Fail(m)))
    }

    /// True once the venue confirmed the cancel; false when the order had already ended.
    async fn cancel_one(&mut self, r: &Resting) -> Step<bool> {
        let mut was_lost = false;
        let mut id = r.venue_order_id.clone();
        for tries in 0.. {
            if self.exec.signer.is_locked() {
                return Err(fail("Desk is locked"));
            }
            let (venue, signer) = (&self.exec.venue, self.exec.signer.as_ref());
            let symbol = &self.state.spec.symbol;
            match venue.cancel_order(symbol, &id, signer).await {
                Ok(()) => {
                    self.forget(&r.client_id);
                    self.publish();
                    return Ok(true);
                }
                Err(e @ Error::Rejected { .. }) => {
                    match self.confirm_gone(r, &e, was_lost).await? {
                        None => return Ok(false),
                        Some(found) if id.is_empty() => id = found,
                        Some(_) => {
                            return Err(fail(format!(
                                "cancel refused ({e}): order {id} is still on the book"
                            )));
                        }
                    }
                }
                // Cancelling twice is harmless, so a lost answer is tried again too.
                Err(e) if (is_transient(&e) || matches!(e, Error::Unknown(_))) => {
                    if tries + 1 >= TRIES {
                        return Err(fail(e));
                    }
                    was_lost |= matches!(e, Error::Unknown(_));
                    tokio::time::sleep(backoff(&e, tries)).await;
                }
                Err(e) => return Err(fail(e)),
            }
        }
        unreachable!("the loop returns")
    }

    /// A refused cancel proves nothing (bad signature, fee, rate): the venue has to say what
    /// became of the order. `was_lost`: an earlier cancel of ours may have worked.
    /// The order's venue id when it is still there.
    async fn confirm_gone(
        &mut self,
        r: &Resting,
        refused: &Error,
        was_lost: bool,
    ) -> Step<Option<String>> {
        for _ in 0..SETTLE_CHECKS {
            match self.look_up(r).await {
                Gone::Ended { filled } => {
                    self.ended(r, filled, was_lost);
                    return Ok(None);
                }
                Gone::Listed(id) => return Ok(Some(id)),
                Gone::Unknown => tokio::time::sleep(RECONCILE_AFTER).await,
            }
        }
        Err(fail(format!(
            "cancel refused ({refused}) and the venue can't say whether order {} filled",
            r.venue_order_id
        )))
    }
}
