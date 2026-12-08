//! One algo's task: the per-kind state machines and the order plumbing they share.
//!
//! Safety rules:
//! - Order calls are never interrupted: pause/cancel are only noticed while waiting.
//! - An order whose outcome is unknown is reconciled with `order_status`; if that can't
//!   settle it the algo fails instead of re-placing.
//! - When unsure whether a resting order filled, assume it did: that underfills, never overfills.
//! - A market/IOC child is sized from the previous one only once its fill is final.
//! - A quote older than `QUOTE_MAX_AGE` never starts an algo.

use std::sync::Arc;
use std::time::Duration;

use desk_model::{
    Decimal, Error, OpenOrder, OrderKind, OrderRequest, OrderResult, OrderStatus, Size,
    TimeInForce, VenueAccount,
};
use tokio::sync::watch;
use tokio::time::Instant;

use super::plan::{
    Rng, beyond_limit, chase_limit, child_id, dec, far_side, float, floor_to, jittered,
    ladder_prices, ladder_weights, lot_weights, needs_reprice, own_side, round_to, slice_scale,
    split, twap_slice,
};
use super::{
    AlgoKind, AlgoState, AlgoStatus, Control, Curve, Exec, Fallback, Quote, Resting, Schedule,
    Shared, Stamped, TwapSlice, now_ms,
};

/// Minimum gap between two placements of a chase. Insilico doesn't publish one (GUESS 250ms);
/// a re-quote is a cancel plus a place, and Pacifica allows ~100 requests a minute.
pub(super) const REPRICE_MIN: Duration = Duration::from_secs(1);
const QUOTE_WAIT: Duration = Duration::from_secs(30);
const RECONCILE_AFTER: Duration = Duration::from_secs(2);
/// `order_status` checks (RECONCILE_AFTER apart) before an unsettled child fails the algo.
const SETTLE_CHECKS: u32 = 5;
/// The first quote an algo acts on must be at most this old: a cached book can be hours old.
const QUOTE_MAX_AGE: Duration = Duration::from_secs(5);
/// Consecutive refused chase placements (post-only crossing, rate limits) before giving up.
const MAX_REJECTS: u32 = 5;
/// Waits without a deadline still wake this often to re-check state.
const IDLE_WAKE: Duration = Duration::from_secs(60);

pub(super) enum Halt {
    Stop(Control),
    Fail(String),
}

type Step<T> = std::result::Result<T, Halt>;

fn fail(e: impl std::fmt::Display) -> Halt {
    Halt::Fail(e.to_string())
}

/// A venue answer the caller may retry; anything else ends the algo.
enum Placed {
    Ok(OrderResult),
    Refused(Error),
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

/// New fill on `r` from an open-orders list. Once seen, an order missing from it is filled.
fn track(r: &mut Resting, open: &[OpenOrder], lot: Decimal) -> Decimal {
    let found = open.iter().find(|o| {
        (!r.venue_order_id.is_empty() && o.venue_order_id == r.venue_order_id)
            || o.client_id.as_deref() == Some(r.client_id.as_str())
    });
    let filled_now = match found {
        Some(o) => {
            r.seen = true;
            if r.venue_order_id.is_empty() {
                r.venue_order_id = o.venue_order_id.clone();
            }
            floor_to((r.size - dec(o.size)).max(Decimal::ZERO), lot)
        }
        None if r.seen => r.size,
        None => return Decimal::ZERO,
    };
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
    rng: Rng,
}

pub(super) async fn drive(mut ctx: Ctx) {
    let (status, message) = match run(&mut ctx).await {
        Ok(msg) => (AlgoStatus::Done, msg),
        Err(Halt::Stop(Control::Pause)) => (AlgoStatus::Paused, None),
        Err(Halt::Stop(_)) => (AlgoStatus::Cancelled, None),
        Err(Halt::Fail(m)) => (AlgoStatus::Failed, Some(m)),
    };
    match ctx.cancel_resting().await {
        Err(Halt::Fail(m)) => {
            let leftover = format!("resting order not cancelled: {m}");
            ctx.finish(AlgoStatus::Failed, message.or(Some(leftover)));
        }
        _ => ctx.finish(status, message),
    }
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
    }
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
        ctx.check_ctl()?;
        let remaining = ctx.remaining();
        if remaining < rules.min_order() {
            break;
        }
        let slices_left = s.slices - ctx.state.slices_done;
        let scale = slice_scale(s.irregular, &mut ctx.rng);
        let qty = twap_slice(remaining, slices_left, rules.lot, rules.min_order(), scale);
        let next_at = Instant::now() + jittered(interval, s.jitter_pct, &mut ctx.rng);
        match &slicer {
            Slicer::Plain(TwapSlice::Market) => ctx.market(qty).await?,
            Slicer::Plain(TwapSlice::Touch) => ctx.touch(qty).await?,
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
    let note = if ctx.state.ladder.is_empty() {
        Some(place_ladder(ctx, l).await?)
    } else {
        None
    };
    loop {
        ctx.sync_resting();
        if ctx.state.ladder.is_empty() {
            return Ok(note);
        }
        ctx.wait(None).await?;
    }
}

async fn place_ladder(ctx: &mut Ctx, l: Ladder) -> Step<String> {
    ctx.refuse_interrupted_batch()?;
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
    let tif = if l.post_only {
        TimeInForce::PostOnly
    } else {
        TimeInForce::Gtc
    };
    let reqs: Vec<OrderRequest> = prices
        .into_iter()
        .zip(sizes)
        .map(|(price, q)| ctx.request(OrderKind::Limit { price, tif }, q))
        .collect();
    let results = ctx.send_batch(&reqs).await?;
    ctx.state.ladder = reqs
        .iter()
        .zip(&results)
        .filter_map(|(req, r)| {
            let r = r.as_ref().filter(|r| is_resting(r.status))?;
            Some(Resting {
                venue_order_id: r.venue_order_id.clone().unwrap_or_default(),
                client_id: req.client_id.clone(),
                price: limit_price(&req.kind)?,
                size: base_size(&req.size),
                filled: floor_to(dec(r.filled_size), rules.lot),
                seen: false,
            })
        })
        .collect();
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
        (n > 0).then(|| format!("{n} of {} orders failed", results.len()))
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
        tokio::select! {
            () = changed(&mut self.ctl) => {}
            () = changed(&mut self.quotes) => {}
            () = changed(&mut self.account) => {}
            () = tokio::time::sleep_until(until) => {}
        }
        self.quotes.borrow_and_update();
        self.account.borrow_and_update();
        self.check_ctl()
    }

    async fn sleep_until(&mut self, at: Instant) -> Step<()> {
        loop {
            tokio::select! {
                () = changed(&mut self.ctl) => self.check_ctl()?,
                () = tokio::time::sleep_until(at) => return self.check_ctl(),
            }
        }
    }

    /// The latest quote; the first one this task acts on must be fresh.
    async fn quote(&mut self) -> Step<Quote> {
        let give_up = Instant::now() + QUOTE_WAIT;
        loop {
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
                return Err(fail(format!(
                    "no live order book for {}",
                    self.state.spec.symbol
                )));
            }
            tokio::select! {
                () = changed(&mut self.ctl) => {}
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
            Err(Error::Unknown(_)) => match self.reconcile(client_id).await? {
                Some(r) => Ok(Placed::Ok(r)),
                None => Ok(Placed::Refused(Error::Other("order never landed".into()))),
            },
            Err(e @ (Error::Rejected { .. } | Error::RateLimited { .. })) => Ok(Placed::Refused(e)),
            Err(e) => Err(fail(e)),
        }
    }

    async fn reconcile(&mut self, client_id: &str) -> Step<Option<OrderResult>> {
        tokio::time::sleep(RECONCILE_AFTER).await;
        self.exec
            .venue
            .order_status(&self.exec.owner, client_id)
            .await
            .map_err(|e| {
                fail(format!(
                    "order {client_id} outcome unknown ({e}): check open orders"
                ))
            })
    }

    /// Sends all at once (one signature batch where the venue supports it). One answer per
    /// request, `None` when it never landed; fills are recorded.
    async fn send_batch(&mut self, reqs: &[OrderRequest]) -> Step<Vec<Option<OrderResult>>> {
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
                Err(Error::Unknown(_)) => self.reconcile(&req.client_id).await?,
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

    /// Re-reads `order_status` until `settled` holds or the checks run out; the latest answer.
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
                r = now;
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

    async fn market(&mut self, qty: Decimal) -> Step<()> {
        let kind = OrderKind::Market { slippage_bps: None };
        self.fill_now(kind, qty).await
    }

    /// IOC limit at the far touch.
    async fn touch(&mut self, qty: Decimal) -> Step<()> {
        let price = far_side(self.state.spec.side, &self.quote().await?);
        let kind = OrderKind::Limit {
            price,
            tif: TimeInForce::Ioc,
        };
        self.fill_now(kind, qty).await
    }

    /// Market/IOC child. Its fill must be final before the next child is sized from it.
    async fn fill_now(&mut self, kind: OrderKind, qty: Decimal) -> Step<()> {
        let client_id = child_id(&self.state.id, self.state.child_orders);
        let r = match self.place(kind.clone(), qty).await? {
            Placed::Ok(r) => self.poll_status(&client_id, r, is_final).await,
            Placed::Refused(e) => return Err(fail(e)),
        };
        self.record_result(&r, &kind);
        self.publish();
        if !is_final(r.status) {
            return Err(fail(format!(
                "order {client_id} still {:?} after {SETTLE_CHECKS} checks: check positions",
                r.status
            )));
        }
        Ok(())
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
            self.market(rest).await?;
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
            self.sync_resting();
            let left = goal - self.state.filled;
            if left < rules.min_order() {
                self.cancel_resting().await?;
                return Ok(ChaseEnd::Filled);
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
                    if let Some(wait) = self.post(target, qty).await? {
                        rejects += 1;
                        next_place = now + REPRICE_MIN.max(wait);
                        if rejects > MAX_REJECTS {
                            return Err(fail("chase order refused too many times"));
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

    /// Post-only limit at `price`. `Some(backoff)` when the venue refused it.
    async fn post(&mut self, price: Decimal, qty: Decimal) -> Step<Option<Duration>> {
        let kind = OrderKind::Limit {
            price,
            tif: TimeInForce::PostOnly,
        };
        let client_id = child_id(&self.state.id, self.state.child_orders);
        let r = match self.place(kind, qty).await? {
            Placed::Ok(r) => r,
            Placed::Refused(Error::RateLimited { retry_after_ms }) => {
                return Ok(Some(Duration::from_millis(retry_after_ms)));
            }
            Placed::Refused(_) => return Ok(Some(Duration::ZERO)),
        };
        let filled = floor_to(dec(r.filled_size), self.exec.rules.lot);
        let px = Some(r.avg_price.unwrap_or(float(price)));
        match r.status {
            OrderStatus::Cancelled | OrderStatus::Rejected => return Ok(Some(Duration::ZERO)),
            OrderStatus::Filled => {
                self.record_fill(if filled > Decimal::ZERO { filled } else { qty }, px)
            }
            OrderStatus::Open | OrderStatus::PartiallyFilled | OrderStatus::Pending => {
                self.record_fill(filled, px);
                self.state.resting = Some(Resting {
                    venue_order_id: r.venue_order_id.unwrap_or_default(),
                    client_id,
                    price,
                    size: qty,
                    filled,
                    seen: false,
                });
            }
        }
        self.publish();
        Ok(None)
    }

    /// Fills of the resting orders from the latest account snapshot.
    fn sync_resting(&mut self) {
        let open = match self.account.borrow().as_ref() {
            Some(a) => a.open_orders.clone(),
            None => return,
        };
        self.apply_open_orders(&open);
    }

    /// Records new fills on every tracked order and drops the fully filled ones.
    fn apply_open_orders(&mut self, open: &[OpenOrder]) {
        let lot = self.exec.rules.lot;
        let fills: Vec<(Decimal, f64)> = (self.state.resting.iter_mut())
            .chain(self.state.ladder.iter_mut())
            .map(|r| (track(r, open, lot), float(r.price)))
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
        self.state.resting.take_if(|r| r.client_id == client_id);
        self.state.ladder.retain(|r| r.client_id != client_id);
    }

    /// Cancel every tracked order. Errors end the algo with the order still recorded.
    // ponytail: a fill landing between the last account snapshot and the cancel is missed
    // (bounded by one re-quote); a venue fills feed would close that gap.
    async fn cancel_resting(&mut self) -> Step<()> {
        self.sync_resting();
        let orders: Vec<Resting> = (self.state.resting.iter())
            .chain(&self.state.ladder)
            .cloned()
            .collect();
        for r in orders {
            let res = self
                .exec
                .venue
                .cancel_order(
                    &self.state.spec.symbol,
                    &r.venue_order_id,
                    self.exec.signer.as_ref(),
                )
                .await;
            match res {
                Ok(()) => self.forget(&r.client_id),
                Err(e @ Error::Rejected { .. }) => self.confirm_gone(&r, e).await?,
                Err(e) => return Err(fail(e)),
            }
            self.publish();
        }
        Ok(())
    }

    /// A refused cancel proves nothing (bad signature, fee, rate): the order counts as filled
    /// only if a fresh account read no longer lists it.
    async fn confirm_gone(&mut self, r: &Resting, refused: Error) -> Step<()> {
        let acct = self
            .exec
            .venue
            .account(&self.exec.owner)
            .await
            .map_err(|e| {
                fail(format!(
                    "cancel refused ({refused}); can't check the book: {e}"
                ))
            })?;
        for t in self.state.resting.iter_mut().chain(&mut self.state.ladder) {
            if t.client_id == r.client_id {
                t.seen = true;
            }
        }
        self.apply_open_orders(&acct.open_orders);
        let still_open = (self.state.resting.iter())
            .chain(&self.state.ladder)
            .any(|t| t.client_id == r.client_id);
        if still_open {
            return Err(fail(format!(
                "cancel refused ({refused}): order {} is still on the book",
                r.venue_order_id
            )));
        }
        Ok(())
    }
}
