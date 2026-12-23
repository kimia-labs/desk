//! Cancel, close and flatten: the Panic menu, the daily loss limit and Telegram all end here, so
//! none of them needs the window. Only exits: nothing here can open or grow a position.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use desk_engine::algo::plan::{dec, float, floor_to};
use desk_engine::algo::venue_name;
use desk_engine::pair::{PairStatus, new_id};
use desk_model::{
    Decimal, Error, MarketKind, OpenOrder, OrderKind, OrderRequest, OrderResult, OrderSide,
    OrderStatus, Position, Result, Side, Size, VenueAccount, VenueId, VenueTwap,
};
use desk_signer::TouchIdMode;
use serde::{Deserialize, Serialize};
use tauri::State;
use tokio::sync::oneshot;
use tokio::task::JoinSet;
use ts_rs::TS;

use crate::app::{App, lock, unix_ms};
use crate::auto::{Check, blocked, reason};
use crate::commands::{R, S, Shown};
use crate::dto::{WalletKind, WalletStorage};
use crate::files;
use crate::order_log::{OrderAction, OrderFrom, OrderOutcomeKind, sent_from};
use crate::strategies::Strategies;

/// An exit has to fill in a fast market: never held to less than this, whatever the setting.
const MIN_SLIPPAGE_BPS: u32 = 300;
/// The widest the setting goes (`SLIPPAGE_RANGE_BPS` in lib/trading.ts).
const MAX_SLIPPAGE_BPS: u32 = 500;
const CLOSE_TRIES: u32 = 3;
const STATUS_CHECKS: u32 = 5;
const RETRY: Duration = Duration::from_millis(500);
/// A venue's account can lag its own fills.
const VERIFY_TRIES: u32 = 3;
const VERIFY_EVERY: Duration = Duration::from_millis(1_500);
/// Sizes of prediction shares, which have no lot.
const NO_LOT: Decimal = Decimal::from_parts(1, 0, 0, false, 6);
/// How often a question is put to the window again, in case it reloaded.
const ASK_EVERY: Duration = Duration::from_secs(1);
const WATCH_EVERY: Duration = Duration::from_secs(1);
/// What was under way, for the next launch.
const FILE: &str = "panic.json";
const MAIN_WINDOW: &str = "main";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PanicKind {
    /// Every order but TP/SL, and the TWAPs venues run.
    Cancel,
    /// Every perp position.
    Close,
    /// Both, plus predictions and pairs.
    Flatten,
}

impl PanicKind {
    fn name(self) -> &'static str {
        match self {
            Self::Cancel => "Cancel all orders",
            Self::Close => "Close all positions",
            Self::Flatten => "Flatten everything",
        }
    }
}

/// What was done, and what is still open or not known, in words for the user.
#[derive(Debug, Default, PartialEq, Serialize, TS)]
#[ts(rename = "PanicReport")]
pub struct Report {
    pub done: Vec<String>,
    pub left: Vec<String>,
    /// Desk is locked or may not sign: nothing was sent.
    pub refused: bool,
}

impl Report {
    fn add(&mut self, other: Report) {
        self.done.extend(other.done);
        self.left.extend(other.left);
    }

    pub(crate) fn text(&self, what: &str) -> String {
        let list = |title: &str, lines: &[String]| match lines.is_empty() {
            true => String::new(),
            false => format!("\n{title}\n- {}", lines.join("\n- ")),
        };
        format!(
            "{what}:{}{}{}",
            list("Done:", &self.done),
            list("NOT done, check in Desk:", &self.left),
            match self.done.is_empty() && self.left.is_empty() {
                true => " there was nothing to do",
                false => "",
            }
        )
    }
}

/// Something only the person at the Mac can give: the unlock, or (every-trade mode with a
/// password) an approval for these orders, or for one cancel when there are none.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct PanicAsk {
    pub id: String,
    pub reason: String,
    pub orders: Option<Vec<(VenueId, OrderRequest)>>,
}

/// Who wants out.
#[derive(Clone)]
pub(crate) struct By {
    pub from: OrderFrom,
    /// Label of the window that can be asked. None: nobody is at the Mac.
    pub window: Option<String>,
}

type AskHook = Box<dyn Fn(&str, &PanicAsk) + Send>;

#[derive(Default)]
pub(crate) struct Exits {
    /// One at a time: the second one reads what the first left, so nothing closes twice.
    running: tokio::sync::Mutex<()>,
    asking: tokio::sync::Mutex<()>,
    answer: Mutex<Option<(String, oneshot::Sender<bool>)>>,
    hook: Mutex<Option<AskHook>>,
    /// The window's setting. 0 until it said.
    slippage_bps: AtomicU32,
    /// Client ids of closes without a known result: looked up before that market is closed again.
    unconfirmed: Mutex<HashMap<(VenueId, String), String>>,
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Long => "long",
        Side::Short => "short",
        Side::Yes => "yes",
        Side::No => "no",
    }
}

/// "SOL long on Pacifica".
pub(crate) fn position_name(p: &Position) -> String {
    format!(
        "{} {} on {}",
        p.symbol,
        side_name(p.side),
        venue_name(p.venue)
    )
}

fn twap_name(t: &VenueTwap) -> String {
    let side = match t.side {
        OrderSide::Buy => "buy",
        OrderSide::Sell => "sell",
    };
    format!(
        "TWAP {side} {} {} on {}",
        t.size,
        t.symbol,
        venue_name(t.venue)
    )
}

/// A resolved win is claimed, not sold.
pub(crate) fn is_sellable(p: &Position) -> bool {
    match p.kind {
        MarketKind::Perp => true,
        MarketKind::Prediction => p.claimable != Some(true),
        MarketKind::Spot => false,
    }
}

/// TP/SL stay: they guard positions. Pending Jupiter orders can't be cancelled.
fn is_cancellable(o: &OpenOrder) -> bool {
    let is_exit = o.reduce_only && o.order_type.is_trigger();
    o.status != OrderStatus::Pending && !is_exit
}

/// Market order for `size` of the position, never more; None below one lot.
fn close_order(p: &Position, size: Decimal, lot: Decimal, slippage: u32) -> Option<OrderRequest> {
    let size = floor_to(size, lot);
    if size <= Decimal::ZERO {
        return None;
    }
    let is_perp = p.kind == MarketKind::Perp;
    Some(OrderRequest {
        client_id: new_id(),
        symbol: p.symbol.clone(),
        side: match is_perp && p.side == Side::Short {
            true => OrderSide::Buy,
            false => OrderSide::Sell,
        },
        outcome: (!is_perp).then_some(p.side),
        kind: OrderKind::Market {
            slippage_bps: Some(slippage),
        },
        size: Size::Base(size),
        reduce_only: is_perp,
        leverage: None,
        take_profit: None,
        stop_loss: None,
    })
}

/// Nothing landed, so another try is safe. `Unknown` is never here.
fn is_retryable(e: &Error) -> bool {
    use Error::*;
    matches!(
        e,
        Rejected { .. } | RateLimited { .. } | Network(_) | Timeout
    )
}

fn is_same(a: &Position, b: &Position) -> bool {
    (a.venue, &a.symbol, a.side) == (b.venue, &b.symbol, b.side)
}

/// A job that died is told, never swallowed.
fn finished<T>(r: std::result::Result<T, tokio::task::JoinError>) -> Check<T> {
    r.map_err(|e| {
        tracing::error!(error = %e, "an exit stopped half way");
        "a part of it stopped half way, check your positions and orders".into()
    })
}

impl App {
    /// The venue read now. None: no account there.
    async fn exit_read(&self, id: VenueId) -> Result<Option<VenueAccount>> {
        match self.account(id).await {
            Ok(a) => Ok(Some(a)),
            Err(Error::NotOnboarded) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `exit_read`, or what an unreadable venue last showed; the orders can only reduce.
    async fn exit_seen(&self, id: VenueId) -> Option<VenueAccount> {
        match self.exit_read(id).await {
            Ok(a) => a,
            Err(_) => (self.desk().venues.into_iter()).find(|v| v.venue == id),
        }
    }

    /// Every venue's open positions, and the names of the venues that can't be read.
    pub(crate) async fn exit_positions(&self) -> (Vec<Position>, Vec<String>) {
        let (mut all, mut unread) = (vec![], vec![]);
        for id in self.venue_ids() {
            match self.exit_read(id).await {
                Ok(a) => all.extend(a.map(|a| a.positions).unwrap_or_default()),
                Err(_) => unread.push(venue_name(id).to_owned()),
            }
        }
        (all, unread)
    }

    // ---------- the person at the Mac ----------

    /// `hook` puts a question to the window with that label.
    pub(crate) fn on_panic_ask(&self, hook: impl Fn(&str, &PanicAsk) + Send + 'static) {
        *lock(&self.exits.hook) = Some(Box::new(hook));
    }

    pub(crate) fn panic_answer(&self, id: &str, is_ok: bool) {
        let mut answer = lock(&self.exits.answer);
        if let Some((_, to)) = answer.take_if(|a| a.0 == id) {
            let _ = to.send(is_ok);
        }
    }

    fn is_locked(&self) -> bool {
        self.keys().mode() != TouchIdMode::EveryTrade && !self.session_status().unlocked
    }

    /// Every-trade mode with a password. With Touch ID the signer asks by itself.
    fn asks_password(&self) -> bool {
        let w = self.wallet_status();
        self.keys().mode() == TouchIdMode::EveryTrade
            && !(w.touch_id || w.storage == WalletStorage::Keychain)
    }

    /// Waits as long as it takes: a window that is gone is asked again when it is back.
    async fn ask(
        &self,
        by: &By,
        reason: &str,
        orders: Option<Vec<(VenueId, OrderRequest)>>,
    ) -> bool {
        let Some(window) = &by.window else {
            return false;
        };
        let _one = self.exits.asking.lock().await;
        let ask = PanicAsk {
            id: new_id(),
            reason: reason.to_owned(),
            orders,
        };
        let (to, mut answer) = oneshot::channel();
        *lock(&self.exits.answer) = Some((ask.id.clone(), to));
        let mut tick = tokio::time::interval(ASK_EVERY);
        loop {
            tokio::select! {
                said = &mut answer => return said.unwrap_or(false),
                _ = tick.tick() => {
                    // unlocked some other way
                    if self.session_status().unlocked {
                        return true;
                    }
                    if let Some(hook) = &*lock(&self.exits.hook) {
                        hook(window, &ask);
                    }
                }
            }
        }
    }

    async fn exit_approved(
        &self,
        by: &By,
        reason: &str,
        orders: Option<Vec<(VenueId, OrderRequest)>>,
    ) -> bool {
        by.window.is_none() || !self.asks_password() || self.ask(by, reason, orders).await
    }

    /// Why nothing can be signed now.
    fn exit_blocked(&self, by: &By) -> Option<String> {
        match by.window {
            None => blocked(self, false),
            Some(_) => self.is_locked().then(|| "Desk is locked".into()),
        }
    }

    // ---------- closing ----------

    fn exit_slippage(&self) -> u32 {
        (self.exits.slippage_bps.load(Ordering::Relaxed)).clamp(MIN_SLIPPAGE_BPS, MAX_SLIPPAGE_BPS)
    }

    async fn exit_lot(&self, p: &Position) -> Decimal {
        if p.kind != MarketKind::Perp {
            return NO_LOT;
        }
        let all = self.markets(p.venue).await.unwrap_or_default();
        let lot = (all.iter().find(|m| m.symbol == p.symbol)).and_then(|m| m.lot);
        lot.map_or(NO_LOT, dec)
    }

    /// Places it and waits for what became of it. `Ok(None)`: it can never land.
    async fn exit_send(
        &self,
        id: VenueId,
        req: &OrderRequest,
        by: &By,
    ) -> Result<Option<OrderResult>> {
        if let Some(why) = self.exit_blocked(by) {
            return Err(Error::Signer(why));
        }
        // a task doesn't inherit where it came from
        let sent = sent_from(Some(by.from), self.place_order(id, req)).await?;
        let mut result = Some(sent.result);
        let is_open = |r: &Option<OrderResult>| {
            r.as_ref()
                .is_some_and(|r| matches!(r.status, OrderStatus::Pending | OrderStatus::Open))
        };
        for _ in 0..STATUS_CHECKS {
            if !is_open(&result) {
                return Ok(result);
            }
            tokio::time::sleep(RETRY).await;
            // sent already: a failed lookup must not read as "nothing landed"
            result = (self.order_status(id, &req.client_id).await)
                .map_err(|e| Error::Unknown(reason(&e)))?;
        }
        match is_open(&result) {
            true => Err(Error::Unknown("still waiting at the venue".into())),
            false => Ok(result),
        }
    }

    /// What is open of it once an earlier close without a known result has one. None: nothing.
    async fn exit_settled(&self, p: &Position) -> Check<Option<Position>> {
        let key = (p.venue, p.symbol.clone());
        let Some(id) = lock(&self.exits.unconfirmed).get(&key).cloned() else {
            return Ok(Some(p.clone()));
        };
        let name = position_name(p);
        let is_known = match self.order_status(p.venue, &id).await {
            Ok(r) => {
                !r.is_some_and(|r| matches!(r.status, OrderStatus::Pending | OrderStatus::Open))
            }
            Err(_) => false,
        };
        if !is_known {
            return Err(format!(
                "{name}: a close sent before is still not confirmed, so it was not sent again. \
                 Check it at the venue"
            ));
        }
        // read after the answer: that order may have closed it
        let now = (self.exit_read(p.venue).await)
            .map_err(|_| format!("{name}: {} can't be read now", venue_name(p.venue)))?;
        lock(&self.exits.unconfirmed).remove(&key);
        Ok(now.and_then(|a| a.positions.into_iter().find(|q| is_same(p, q))))
    }

    /// Closes one position whole: a part fill or a refusal is tried again for what is left, by
    /// our own fills and by what the venue shows, whichever is less. Ok: what was closed. An
    /// order whose result is unknown ends it. `approved`: the order the user agreed to.
    async fn exit_close(
        &self,
        p: &Position,
        by: &By,
        approved: Option<OrderRequest>,
    ) -> Check<String> {
        let name = position_name(p);
        let lot = self.exit_lot(p).await;
        let mut left = match self.exit_settled(p).await? {
            Some(now) => dec(p.size.min(now.size)),
            None => return Ok(format!("{} {name}", p.size)),
        };
        let slippage = self.exit_slippage();
        let mut order = approved
            .or_else(|| close_order(p, left, lot, slippage))
            .ok_or_else(|| format!("{name}: smaller than the venue's lot"))?;
        let mut tried = 1;
        loop {
            let why = match self.exit_send(p.venue, &order, by).await {
                Ok(Some(r)) if r.status == OrderStatus::Filled => {
                    let at = r.avg_price.map_or(String::new(), |px| format!(" at {px}"));
                    return Ok(format!("{} {name}{at}", p.size));
                }
                Ok(r) => {
                    left -= dec(r.as_ref().map_or(0.0, |r| r.filled_size));
                    (r.and_then(|r| r.message)).unwrap_or_else(|| "it only filled in part".into())
                }
                Err(e) if is_retryable(&e) => reason(&e),
                Err(Error::Unknown(_)) => {
                    (lock(&self.exits.unconfirmed))
                        .insert((p.venue, p.symbol.clone()), order.client_id);
                    return Err(format!(
                        "{name}: sent but not confirmed. Check it before you close again"
                    ));
                }
                Err(e) => return Err(format!("{name}: {left} still open. {}", reason(&e))),
            };
            let Ok(now) = self.exit_read(p.venue).await else {
                return Err(format!(
                    "{name}: {} can't be read. Check it before you close again",
                    venue_name(p.venue)
                ));
            };
            let now = now.and_then(|a| a.positions.into_iter().find(|q| is_same(p, q)));
            left = left.min(now.map_or(Decimal::ZERO, |q| dec(q.size)));
            let Some(next) = close_order(p, left, lot, slippage) else {
                return Ok(format!("{} {name}", p.size));
            };
            if tried == CLOSE_TRIES {
                return Err(format!("{name}: {left} still open. {why}"));
            }
            tokio::time::sleep(RETRY * tried).await;
            // a password covers exactly the order it was typed for
            let orders = vec![(p.venue, next.clone())];
            if !(self.exit_approved(by, &format!("Close {name}"), Some(orders))).await {
                return Err(format!("{name}: {left} still open. {why}"));
            }
            tried += 1;
            order = next;
        }
    }

    /// One approval for all of them.
    pub(crate) async fn exit_close_each(
        self: &Arc<Self>,
        positions: Vec<Position>,
        by: &By,
    ) -> Report {
        let mut orders = vec![None; positions.len()];
        if by.window.is_some() && self.asks_password() && !positions.is_empty() {
            let slippage = self.exit_slippage();
            for (p, order) in positions.iter().zip(&mut orders) {
                *order = close_order(p, dec(p.size), self.exit_lot(p).await, slippage);
            }
            let listed = positions.iter().zip(&orders);
            let listed = listed.filter_map(|(p, o)| Some((p.venue, o.clone()?)));
            let what = match &positions[..] {
                [p] => format!("Close {}", position_name(p)),
                all => format!("Close {} positions", all.len()),
            };
            if !self.ask(by, &what, Some(listed.collect())).await {
                let left = positions
                    .iter()
                    .map(|p| format!("{}: not approved", amount(p)));
                return Report {
                    left: left.collect(),
                    ..Report::default()
                };
            }
        }
        let mut jobs = JoinSet::new();
        for (p, order) in positions.into_iter().zip(orders) {
            let (app, by) = (self.clone(), by.clone());
            jobs.spawn(async move { app.exit_close(&p, &by, order).await });
        }
        let mut report = Report::default();
        while let Some(r) = jobs.join_next().await {
            match finished(r).flatten() {
                Ok(done) => report.done.push(done),
                Err(left) => report.left.push(left),
            }
        }
        report
    }

    // ---------- one venue ----------

    async fn exit_cancel_on(&self, id: VenueId, by: &By) -> Report {
        let mut report = Report::default();
        let on = venue_name(id);
        // unreadable: try the cancel anyway
        let had = match self.exit_read(id).await {
            Ok(None) => return report,
            Ok(Some(a)) => {
                a.twaps.len() + a.open_orders.iter().filter(|o| is_cancellable(o)).count()
            }
            Err(_) => 1,
        };
        if had == 0 {
            return report;
        }
        if !(self.exit_approved(by, &format!("Cancel all orders on {on}"), None)).await {
            (report.left).push(format!("orders on {on}: cancel not approved"));
            return report;
        }
        if let Some(why) = self.exit_blocked(by) {
            (report.left).push(format!("orders on {on} not cancelled: {why}"));
            return report;
        }
        match sent_from(Some(by.from), self.cancel_all(id, None)).await {
            Ok(0) => {}
            Ok(n) => report.done.push(format!("{n} orders on {on} cancelled")),
            Err(Error::Rejected { code, .. }) if code == "unsupported" => {}
            Err(Error::Unknown(_)) => {
                (report.left).push(format!("cancel on {on} not confirmed, check your orders"));
            }
            Err(e) => (report.left).push(format!("orders on {on} not cancelled: {}", reason(&e))),
        }
        report
    }

    async fn exit_venue(self: &Arc<Self>, id: VenueId, by: &By) -> Report {
        // first: a resting order could fill after the close
        let mut report = self.exit_cancel_on(id, by).await;
        let positions = self.exit_seen(id).await.map(|a| a.positions);
        let open = (positions.unwrap_or_default().into_iter()).filter(is_sellable);
        report.add(self.exit_close_each(open.collect(), by).await);
        report
    }

    /// Ends the venue's own TWAPs, which would open positions again, and returns its perps.
    async fn exit_perps_on(&self, id: VenueId, by: &By) -> (Report, Vec<Position>) {
        let mut report = Report::default();
        let Some(a) = self.exit_seen(id).await else {
            return (report, vec![]);
        };
        for t in &a.twaps {
            let name = twap_name(t);
            let why = if !(self.exit_approved(by, &format!("Cancel {name}"), None)).await {
                Some("not approved".to_owned())
            } else if let Some(why) = self.exit_blocked(by) {
                Some(why)
            } else {
                let end = self.venue_twap_cancel(id, &t.symbol, &t.id);
                (sent_from(Some(by.from), end).await.err()).map(|e| reason(&e))
            };
            match why {
                None => report.done.push(format!("{name} cancelled")),
                Some(why) => {
                    (report.left).push(format!("{name} can trade again after the close: {why}"));
                }
            }
        }
        let perps = (a.positions.into_iter()).filter(|p| p.kind == MarketKind::Perp);
        (report, perps.collect())
    }

    // ---------- every venue ----------

    /// Every venue on its own, so one that fails or hangs holds up no other. One after the
    /// other when each asks for the password.
    async fn exit_each_venue(self: &Arc<Self>, kind: PanicKind, by: &By) -> Report {
        let asks = by.window.is_some() && self.asks_password();
        let (mut report, mut rest) = (Report::default(), vec![]);
        let mut jobs = JoinSet::new();
        let mut take = |r| match finished(r) {
            Ok((part, perps)) => {
                report.add(part);
                rest.extend::<Vec<Position>>(perps);
            }
            Err(left) => report.left.push(left),
        };
        for id in self.venue_ids() {
            let (app, by) = (self.clone(), by.clone());
            jobs.spawn(async move {
                match kind {
                    PanicKind::Cancel => (app.exit_cancel_on(id, &by).await, vec![]),
                    PanicKind::Flatten => (app.exit_venue(id, &by).await, vec![]),
                    PanicKind::Close => {
                        let (mut report, perps) = app.exit_perps_on(id, &by).await;
                        if asks {
                            return (report, perps); // one password for all venues' positions
                        }
                        report.add(app.exit_close_each(perps, &by).await);
                        (report, vec![])
                    }
                }
            });
            if asks && let Some(r) = jobs.join_next().await {
                take(r);
            }
        }
        while let Some(r) = jobs.join_next().await {
            take(r);
        }
        report.add(self.exit_close_each(rest, by).await);
        report
    }

    /// Cancels, closes and sells everywhere and closes pairs. `left` is what the venues, read
    /// again, still show. Spot tokens stay, except the ones a pair bought.
    async fn exit_everything(self: &Arc<Self>, by: &By) -> Report {
        let mut report = self.exit_each_venue(PanicKind::Flatten, by).await;
        // after the perps: what is left of a pair is its spot leg
        for p in self.pairs().iter().filter(|p| p.status.is_held()) {
            if self.exit_blocked(by).is_some() {
                break; // `exit_left` names them
            }
            match self.pair_close(&p.id).await {
                Ok(p) if p.status == PairStatus::Closed => {
                    report.done.push(format!("{} pair", p.short.symbol));
                }
                Ok(_) => {}
                Err(e) => (report.left).push(format!("{} pair: {}", p.short.symbol, reason(&e))),
            }
        }
        let mut still = self.exit_left().await;
        for _ in 1..VERIFY_TRIES {
            if still.is_empty() {
                break;
            }
            tokio::time::sleep(VERIFY_EVERY).await;
            still = self.exit_left().await;
        }
        // an error whose position is gone after all is not worth a word
        if !still.is_empty() {
            still.extend(std::mem::take(&mut report.left));
        }
        report.left = still;
        report
    }

    async fn exit_left(&self) -> Vec<String> {
        let mut left = vec![];
        for id in self.venue_ids() {
            let on = venue_name(id);
            match self.exit_read(id).await {
                Ok(a) => {
                    let Some(a) = a else { continue };
                    let open = a.positions.iter().filter(|p| is_sellable(p));
                    left.extend(open.map(|p| format!("{} {}", p.size, position_name(p))));
                    let resting = a.open_orders.iter().filter(|o| is_cancellable(o));
                    left.extend(resting.map(|o| crate::app::order_name(o, on)));
                    left.extend(a.twaps.iter().map(twap_name));
                }
                Err(_) => left.push(format!("{on} can't be read, check it")),
            }
        }
        let pairs = self.pairs();
        let open =
            (pairs.iter()).filter(|p| !matches!(p.status, PairStatus::Closed | PairStatus::Failed));
        left.extend(open.map(|p| match &p.message {
            Some(m) => format!("{} pair: {m}", p.short.symbol),
            None => format!("{} pair", p.short.symbol),
        }));
        left
    }

    /// The pair whose leg this position is.
    pub(crate) fn exit_pair_of(&self, p: &Position) -> bool {
        (self.pairs().iter())
            .filter(|s| s.status.is_held())
            .any(|s| {
                [&s.long, &s.short]
                    .iter()
                    .any(|l| (l.venue, &l.symbol) == (p.venue, &p.symbol))
            })
    }

    // ---------- the way out ----------

    /// Stops what trades by itself, waits for its orders on their way, then acts. Trailing stops
    /// and spot stop-losses go on, they only protect.
    pub(crate) async fn panic(
        self: &Arc<Self>,
        strategies: &Strategies,
        kind: PanicKind,
        by: &By,
    ) -> Report {
        let _one = self.exits.running.lock().await;
        let path = self.data_dir().join(FILE);
        // the loss limit keeps its own note and goes on after a restart
        let is_noted = by.from != OrderFrom::LossLimit;
        if is_noted && let Err(e) = files::save(&path, &kind) {
            tracing::warn!(error = %e, "panic not noted");
        }
        let report = self.exit_now(strategies, kind, by).await;
        if is_noted && let Err(e) = files::remove(&path) {
            tracing::warn!(error = %e, "panic note not removed");
        }
        report
    }

    async fn exit_now(
        self: &Arc<Self>,
        strategies: &Strategies,
        kind: PanicKind,
        by: &By,
    ) -> Report {
        // needs no key, so it comes before the unlock
        let mut report = Report {
            left: self.auto_stop_all(),
            ..Report::default()
        };
        match strategies.stop_live().await {
            0 => {}
            n => report.done.push(format!("{n} live strategies stopped")),
        }
        let can_sign = self.wallet_status().kind == WalletKind::Key;
        if can_sign && self.exit_blocked(by).is_some() && by.window.is_some() {
            if by.from == OrderFrom::LossLimit {
                self.tell_open("Desk is locked, so nothing is closed yet. Unlock it")
                    .await;
            }
            self.ask(by, kind.name(), None).await;
        } else if can_sign && by.from == OrderFrom::LossLimit && self.asks_password() {
            self.tell_open("Desk asks for your password on every trade. Type it in the window")
                .await;
        }
        // algos sign the cancels of their own orders
        report.left.extend(self.algo_stop_all().await);
        let refused = match can_sign {
            true => self
                .exit_blocked(by)
                .map(|w| format!("{w}, nothing was sent")),
            false => Some("this wallet can't trade from Desk, nothing was sent".into()),
        };
        if let Some(why) = refused {
            report.left.push(why);
            report.refused = true;
            return report;
        }
        report.add(match kind {
            PanicKind::Flatten => self.exit_everything(by).await,
            _ => self.exit_each_venue(kind, by).await,
        });
        report
    }

    // ---------- the daily loss limit ----------

    async fn tell_open(&self, what: &str) {
        let open = self.exit_left().await;
        if !open.is_empty() {
            self.notice(format!(
                "Daily loss limit: {what}. Open now:\n- {}",
                open.join("\n- ")
            ));
        }
    }

    /// Closes everything when the limit asks for it. True: it did, or tried.
    async fn exit_at_limit(self: &Arc<Self>, strategies: &Strategies, is_restart: bool) -> bool {
        if self.guard.drop_old_closing(unix_ms()) {
            self.notice(
                "Desk was closed before it had closed everything at an earlier day's loss limit. \
                 Check your positions"
                    .into(),
            );
        }
        // the wallet that is changing, or another one than the limit was hit with, waits
        let Ok(_held) = self.hold() else {
            return false;
        };
        if self
            .wallet_name()
            .is_none_or(|w| !self.guard.is_closing(&w))
        {
            return false;
        }
        if is_restart {
            self.recall_unconfirmed().await;
            self.tell_open("Desk was closed before everything was closed, and goes on now")
                .await;
        }
        let by = By {
            from: OrderFrom::LossLimit,
            window: Some(MAIN_WINDOW.into()),
        };
        let mut report = self.panic(strategies, PanicKind::Flatten, &by).await;
        // locked half way: it goes on after the unlock
        if !report.refused && !report.left.is_empty() && self.is_locked() {
            return true;
        }
        self.guard.closing_ended();
        if report.refused {
            report.left.extend(self.exit_left().await);
        }
        self.notice(match report.left.is_empty() {
            true => "Daily loss limit: everything is closed. Spot tokens were not sold".into(),
            false => report.text("Daily loss limit, not everything is closed"),
        });
        true
    }

    /// Closes an earlier run of the app sent today and never heard back about.
    async fn recall_unconfirmed(&self) {
        let Some(log) = self.order_log.read().await else {
            return;
        };
        let (wallet, day) = (self.wallet_name(), crate::guard::day_start(unix_ms()));
        let mut unconfirmed = lock(&self.exits.unconfirmed);
        for e in log.into_iter().filter(|e| {
            use {OrderFrom::*, OrderOutcomeKind::*};
            (e.at >= day && e.wallet == wallet && e.action == OrderAction::Place)
                && matches!(e.from, LossLimit | Panic | Telegram)
                && matches!(e.outcome, Sent | Unknown)
        }) {
            if let (Some(symbol), Some(id)) = (e.symbol, e.client_id) {
                unconfirmed.entry((e.venue, symbol)).or_insert(id);
            }
        }
    }

    /// Says when Desk was closed in the middle of a Panic. It is not run again by itself.
    async fn tell_cut_short(&self) {
        let path = self.data_dir().join(FILE);
        let Some(kind) = files::load::<PanicKind>(&path, "panic").value else {
            return;
        };
        let _ = files::remove(&path);
        let open = match self.exit_left().await {
            open if open.is_empty() => "Nothing is open now".into(),
            open => format!(
                "Run it again if you still want out. Open now:\n- {}",
                open.join("\n- ")
            ),
        };
        let what = kind.name();
        self.notice(format!(
            "Desk was closed in the middle of \"{what}\". {open}"
        ));
    }
}

/// Watches the loss limit for as long as Desk runs, window or not.
pub(crate) async fn run(app: Arc<App>, strategies: Arc<Strategies>) {
    let mut is_restart = app.guard.has_closing();
    let watch = async {
        let mut tick = tokio::time::interval(WATCH_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            is_restart &= !app.exit_at_limit(&strategies, is_restart).await;
        }
    };
    tokio::join!(app.tell_cut_short(), watch);
}

pub(crate) fn amount(p: &Position) -> String {
    format!("{} {}", float(dec(p.size)), position_name(p))
}

/// Runs to its end even when the window goes away. What is left is also sent as a notice.
#[tauri::command]
pub async fn panic_run(
    window: tauri::WebviewWindow,
    app: S<'_>,
    _shown: Shown<'_>,
    strategies: State<'_, Arc<Strategies>>,
    kind: PanicKind,
) -> R<Report> {
    let by = By {
        from: OrderFrom::Panic,
        window: Some(window.label().to_owned()),
    };
    let report = app.panic(&strategies, kind, &by).await;
    if !report.refused && !report.left.is_empty() {
        app.notice(report.text(kind.name()));
    }
    Ok(report)
}

/// The window's answer to a `PanicAsk`.
#[tauri::command]
pub fn panic_answer(app: S<'_>, id: String, ok: bool) {
    app.panic_answer(&id, ok);
}

/// The window keeps the setting and sends it at every start and change.
#[tauri::command]
pub fn panic_slippage_set(app: S<'_>, bps: u32) {
    app.exits.slippage_bps.store(bps, Ordering::Relaxed);
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use desk_model::{
        Book, Candle, Event, Market, Pubkey, SignPurpose, Signer, Subscription, Ticker, VenueStatus,
    };
    use serde_json::json;
    use tokio::sync::{mpsc, watch};

    use super::*;

    /// How the venue answers one order.
    pub enum Answer {
        /// This share of the order fills.
        Fill(f64),
        Fail(Error),
        /// Taken, not filled yet.
        Wait,
    }

    /// A perp venue that trades like one: closes take from the position.
    pub struct Fake {
        pub id: VenueId,
        pub positions: Mutex<Vec<Position>>,
        pub orders: Mutex<Vec<OpenOrder>>,
        pub placed: Mutex<Vec<OrderRequest>>,
        /// Used up first; then every order fills whole.
        pub answers: Mutex<VecDeque<Answer>>,
        pub is_down: Mutex<bool>,
        pub twaps: Mutex<Vec<VenueTwap>>,
        /// What it says about an order later. None: it can't tell yet.
        pub status: Mutex<Option<OrderStatus>>,
    }

    pub fn position(venue: VenueId, symbol: &str, side: Side, size: f64) -> Position {
        serde_json::from_value(json!({
            "venue": venue, "kind": "perp", "symbol": symbol, "side": side, "size": size,
            "entry": 100.0, "mark": 110.0, "uPnl": 5.0, "margin": 10.0, "equityUsd": 15.0,
        }))
        .unwrap()
    }

    pub fn order(venue: VenueId, reduce_only: bool, trigger: Option<f64>) -> OpenOrder {
        let kind = if trigger.is_some() {
            "stop_market"
        } else {
            "limit"
        };
        serde_json::from_value(json!({
            "venue": venue, "symbol": "SOL", "side": "sell", "price": 90.0, "size": 1.0,
            "status": "open", "orderType": kind, "triggerPrice": trigger,
            "reduceOnly": reduce_only, "venueOrderId": "1",
        }))
        .unwrap()
    }

    pub fn fake(id: VenueId, positions: Vec<Position>) -> Arc<Fake> {
        Arc::new(Fake {
            id,
            positions: Mutex::new(positions),
            orders: Mutex::default(),
            placed: Mutex::default(),
            answers: Mutex::default(),
            is_down: Mutex::default(),
            twaps: Mutex::default(),
            status: Mutex::default(),
        })
    }

    #[async_trait]
    impl desk_model::Venue for Fake {
        fn id(&self) -> VenueId {
            self.id
        }
        async fn markets(&self) -> Result<Vec<Market>> {
            let m = |s: &str| {
                serde_json::from_value(json!({
                    "id": format!("{}:{s}", self.id.as_str()), "venue": self.id, "kind": "perp",
                    "symbol": s, "name": format!("{s}-PERP"), "decimals": 2, "tick": 0.01,
                    "lot": 0.01, "minSize": 0.01, "maxLeverage": 10, "isolatedOnly": false,
                }))
                .unwrap()
            };
            Ok(vec![m("SOL"), m("BTC")])
        }
        async fn tickers(&self) -> Result<Vec<Ticker>> {
            Ok(vec![])
        }
        async fn book(&self, _: &str) -> Result<Book> {
            let level = |price| desk_model::Level {
                price,
                size: 50.0,
                venue: self.id,
            };
            Ok(Book {
                bids: vec![level(99.9)],
                asks: vec![level(100.1)],
                updated_at: crate::app::unix_ms(),
            })
        }
        async fn candles(&self, _: &str, _: &str, _: i64, _: i64) -> Result<Vec<Candle>> {
            Ok(vec![])
        }
        async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
            if *self.is_down.lock().unwrap() {
                return Err(Error::Network("down".into()));
            }
            Ok(VenueAccount {
                venue: self.id,
                status: VenueStatus::Ok,
                equity_usd: 1_000.0,
                u_pnl: 0.0,
                positions: self.positions.lock().unwrap().clone(),
                open_orders: self.orders.lock().unwrap().clone(),
                collateral_usd: None,
                available_usd: None,
                margin_used_usd: None,
                balances: vec![],
                pools: vec![],
                twaps: self.twaps.lock().unwrap().clone(),
            })
        }
        async fn run(
            &self,
            _: watch::Receiver<Vec<Subscription>>,
            _: mpsc::Sender<Event>,
        ) -> Result<()> {
            std::future::pending().await
        }
        async fn place_order(&self, req: &OrderRequest, s: &dyn Signer) -> Result<OrderResult> {
            s.sign(b"order", SignPurpose::Trade).await?;
            assert!(!req.reduce_only || self.twaps.lock().unwrap().is_empty());
            self.placed.lock().unwrap().push(req.clone());
            let answer = self.answers.lock().unwrap().pop_front();
            let share = match answer.unwrap_or(Answer::Fill(1.0)) {
                Answer::Fill(share) => share,
                Answer::Fail(e) => return Err(e),
                Answer::Wait => {
                    return Ok(OrderResult {
                        client_id: req.client_id.clone(),
                        venue_order_id: None,
                        status: OrderStatus::Pending,
                        filled_size: 0.0,
                        avg_price: None,
                        tx_signature: None,
                        message: None,
                    });
                }
            };
            let Size::Base(size) = req.size else {
                panic!("base sizes only")
            };
            let filled = float(size) * share;
            let mut all = self.positions.lock().unwrap();
            if req.reduce_only || req.outcome.is_some() {
                all.iter_mut()
                    .filter(|p| p.symbol == req.symbol)
                    .for_each(|p| p.size -= filled);
                all.retain(|p| p.size > 1e-9);
            }
            Ok(OrderResult {
                client_id: req.client_id.clone(),
                venue_order_id: None,
                status: match share < 1.0 {
                    true => OrderStatus::PartiallyFilled,
                    false => OrderStatus::Filled,
                },
                filled_size: filled,
                avg_price: Some(100.0),
                tx_signature: None,
                message: None,
            })
        }
        async fn cancel_order(&self, _: &str, _: &str, _: &dyn Signer) -> Result<()> {
            Ok(())
        }
        async fn cancel_twap(&self, _: &str, id: &str, s: &dyn Signer) -> Result<()> {
            s.sign(b"twap", SignPurpose::Trade).await?;
            self.twaps.lock().unwrap().retain(|t| t.id != id);
            Ok(())
        }
        async fn cancel_all(&self, _: Option<&str>, s: &dyn Signer) -> Result<u32> {
            s.sign(b"cancel", SignPurpose::Trade).await?;
            self.twaps.lock().unwrap().clear();
            let mut all = self.orders.lock().unwrap();
            let had = all.len();
            all.retain(|o| !is_cancellable(o));
            Ok((had - all.len()) as u32)
        }
        async fn order_status(&self, _: &Pubkey, id: &str) -> Result<Option<OrderResult>> {
            let status = *self.status.lock().unwrap();
            let status = status.ok_or_else(|| Error::Network("no answer yet".into()))?;
            Ok(Some(OrderResult {
                client_id: id.into(),
                venue_order_id: None,
                status,
                filled_size: 0.0,
                avg_price: None,
                tx_signature: None,
                message: None,
            }))
        }
    }

    use VenueId::{JupiterPredict, Pacifica, Phoenix};

    fn at_mac(from: OrderFrom) -> By {
        By {
            from,
            window: Some(MAIN_WINDOW.into()),
        }
    }

    fn strategies(dir: &std::path::Path) -> Arc<Strategies> {
        Strategies::new(dir, "python3".into(), |_| {})
    }

    /// The daily loss limit, with "close everything" on, is hit now.
    fn hit_limit(app: &App) {
        let owner = app.owner().unwrap();
        app.guard.set(Some(100.0), true, unix_ms()).unwrap();
        assert!((app.guard).record(&owner, vec![(Pacifica, Some(-150.0))], unix_ms()));
    }

    async fn until(what: &str, f: impl Fn() -> bool) {
        for _ in 0..200 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("never: {what}");
    }

    /// Answers every question with `answer` and keeps them.
    fn window(
        app: &Arc<App>,
        answer: impl Fn(&PanicAsk) -> bool + Send + 'static,
    ) -> Arc<Mutex<Vec<PanicAsk>>> {
        let asked: Arc<Mutex<Vec<PanicAsk>>> = Arc::default();
        let (seen, app_) = (asked.clone(), Arc::downgrade(app));
        app.on_panic_ask(move |window, ask| {
            assert_eq!(window, MAIN_WINDOW);
            if seen.lock().unwrap().contains(ask) {
                return;
            }
            seen.lock().unwrap().push(ask.clone());
            if let Some(app) = app_.upgrade()
                && answer(ask)
            {
                // the password dialog; over the wire and back, like the real one
                let orders = serde_json::to_string(&ask.orders).unwrap();
                let id = ask.id.clone();
                tokio::spawn(async move {
                    let pw = Some(crate::tests::pw());
                    match serde_json::from_str(&orders).unwrap() {
                        Some::<Vec<_>>(orders) => app.session_confirm_orders(pw, &orders).await,
                        None => app.session_confirm(pw).await,
                    }
                    .unwrap();
                    app.panic_answer(&id, true);
                });
            } else if let Some(app) = app_.upgrade() {
                app.panic_answer(&ask.id, false);
            }
        });
        asked
    }

    #[tokio::test]
    async fn everything_is_cancelled_then_closed_and_exits_stay() {
        let a = fake(
            Pacifica,
            vec![
                position(Pacifica, "SOL", Side::Long, 1.23),
                position(Pacifica, "BTC", Side::Short, 2.0),
            ],
        );
        *a.orders.lock().unwrap() = vec![
            order(Pacifica, false, None),
            order(Pacifica, true, Some(90.0)),
        ];
        let b = fake(Phoenix, vec![position(Phoenix, "SOL", Side::Short, 1.0)]);
        let (app, _dir) = crate::tests::trading_app(vec![a.clone(), b.clone()]).await;
        let r = app.exit_everything(&at_mac(OrderFrom::Panic)).await;
        assert_eq!((r.done.len(), r.left), (4, vec![]), "{:?}", r.done);
        assert_eq!(a.orders.lock().unwrap().len(), 1, "the stop stays");
        let placed = a.placed.lock().unwrap().clone();
        assert!(placed.iter().all(|o| o.reduce_only));
        let sol = placed.iter().find(|o| o.symbol == "SOL").unwrap();
        assert_eq!(sol.side, OrderSide::Sell);
        assert_eq!(b.placed.lock().unwrap()[0].side, OrderSide::Buy);
    }

    async fn close_all(app: &Arc<App>) -> Report {
        let open = app.exit_positions().await.0;
        app.exit_close_each(open, &at_mac(OrderFrom::Panic)).await
    }

    #[tokio::test]
    async fn part_fills_go_on_for_the_rest_only() {
        let v = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        (v.answers.lock().unwrap()).extend([Answer::Fill(0.6), Answer::Fail(Error::Timeout)]);
        let (app, _dir) = crate::tests::trading_app(vec![v.clone()]).await;
        let r = close_all(&app).await;
        assert_eq!((r.done.len(), r.left.len()), (1, 0));
        let sizes: Vec<_> = (v.placed.lock().unwrap().iter())
            .map(|o| o.size.clone())
            .collect();
        let base = |s: &str| Size::Base(s.parse().unwrap());
        assert_eq!(sizes[1..], [base("0.4"), base("0.4")]);
    }

    #[tokio::test]
    async fn an_unknown_close_is_not_sent_again_and_is_told() {
        // no answer to the order, or taken and then the lookup fails
        for answer in [Answer::Fail(Error::Unknown("lost".into())), Answer::Wait] {
            let v = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
            v.answers.lock().unwrap().push_back(answer);
            let (app, _dir) = crate::tests::trading_app(vec![v.clone()]).await;
            let r = close_all(&app).await;
            assert_eq!(v.placed.lock().unwrap().len(), 1);
            assert!(r.left[0].contains("not confirmed"), "{:?}", r.left);
        }
    }

    #[tokio::test]
    async fn a_venue_that_is_down_is_named_and_holds_up_no_other() {
        let a = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        let b = fake(Phoenix, vec![position(Phoenix, "SOL", Side::Long, 1.0)]);
        *a.is_down.lock().unwrap() = true;
        let (app, _dir) = crate::tests::trading_app(vec![a.clone(), b.clone()]).await;
        let r = app.exit_everything(&at_mac(OrderFrom::Panic)).await;
        assert!(b.positions.lock().unwrap().is_empty());
        assert!(r.left[0].contains("Pacifica can't be read"), "{:?}", r.left);
    }

    #[tokio::test]
    async fn a_locked_desk_sends_nothing() {
        let v = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        let (app, _dir) = crate::tests::trading_app(vec![v.clone()]).await;
        app.lock();
        let r = close_all(&app).await;
        assert!(v.placed.lock().unwrap().is_empty());
        assert!(r.left[0].contains("Desk is locked"), "{:?}", r.left);
    }

    fn twap(venue: VenueId) -> VenueTwap {
        serde_json::from_value(json!({
            "venue": venue, "id": "7", "symbol": "SOL", "side": "buy", "size": 2.0,
            "filled": 1.0, "minutes": 60, "reduceOnly": false, "startedAt": 0,
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn the_loss_limit_closes_everything_once_with_no_window() {
        let v = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        v.orders.lock().unwrap().push(order(Pacifica, false, None));
        let (app, dir) = crate::tests::trading_app(vec![v.clone()]).await;
        let watch = tokio::spawn(run(app.clone(), strategies(&dir)));
        tokio::time::sleep(WATCH_EVERY / 2).await; // Desk has been running for a while
        hit_limit(&app);
        until("closed", || !app.guard.has_closing()).await;
        assert!(v.positions.lock().unwrap().is_empty() && v.orders.lock().unwrap().is_empty());
        let said = app.take_notices();
        assert!(
            said.len() == 1 && said[0].contains("everything is closed"),
            "{said:?}"
        );
        let log = app.order_log().await.unwrap();
        assert!(log.len() == 2 && log.iter().all(|e| e.from == OrderFrom::LossLimit));
        // what is opened elsewhere afterwards is the trader's own business
        (v.positions.lock().unwrap()).push(position(Pacifica, "BTC", Side::Long, 1.0));
        tokio::time::sleep(WATCH_EVERY * 2).await;
        assert_eq!(v.placed.lock().unwrap().len(), 1, "once a day");
        watch.abort();
    }

    #[tokio::test]
    async fn the_loss_limit_says_what_a_dead_venue_and_a_lost_answer_leave() {
        let a = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        let b = fake(Phoenix, vec![position(Phoenix, "BTC", Side::Long, 1.0)]);
        *a.is_down.lock().unwrap() = true;
        (b.answers.lock().unwrap()).push_back(Answer::Fail(Error::Unknown("lost".into())));
        let (app, dir) = crate::tests::trading_app(vec![a.clone(), b.clone()]).await;
        hit_limit(&app);
        assert!(app.exit_at_limit(&strategies(&dir), false).await);
        assert!(!app.exit_at_limit(&strategies(&dir), false).await, "one go");
        assert_eq!(b.placed.lock().unwrap().len(), 1);
        let said = app.take_notices().join("\n");
        for part in [
            "Pacifica can't be read",
            "1 BTC long on Phoenix",
            "not confirmed",
        ] {
            assert!(said.contains(part), "{said}");
        }
    }

    #[tokio::test]
    async fn two_triggers_at_once_close_once_and_a_lost_answer_stays_lost() {
        let v = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        let (app, dir) = crate::tests::trading_app(vec![v.clone()]).await;
        let s = strategies(&dir);
        hit_limit(&app);
        let by = at_mac(OrderFrom::Panic);
        let (_, r) = tokio::join!(
            app.exit_at_limit(&s, false),
            app.panic(&s, PanicKind::Flatten, &by)
        );
        assert!(r.left.is_empty(), "{r:?}");
        assert_eq!(v.placed.lock().unwrap().len(), 1);

        (v.positions.lock().unwrap()).push(position(Pacifica, "SOL", Side::Long, 1.0));
        (v.answers.lock().unwrap()).push_back(Answer::Fail(Error::Unknown("lost".into())));
        let (_, r) = tokio::join!(
            app.panic(&s, PanicKind::Close, &by),
            app.panic(&s, PanicKind::Close, &by)
        );
        assert!(r.left[0].contains("still not confirmed"), "{r:?}");
        assert_eq!(v.placed.lock().unwrap().len(), 2, "not sent again");
        // the venue knows now: it never went through
        *v.status.lock().unwrap() = Some(OrderStatus::Rejected);
        assert!(app.panic(&s, PanicKind::Close, &by).await.left.is_empty());
        assert_eq!(v.placed.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn after_a_restart_the_loss_limit_waits_for_the_unlock_and_goes_on() {
        let v = fake(
            Pacifica,
            vec![
                position(Pacifica, "SOL", Side::Long, 1.0),
                position(Pacifica, "BTC", Side::Long, 1.0),
            ],
        );
        let (app, dir) = crate::tests::trading_app(vec![v.clone()]).await;
        hit_limit(&app);
        // Desk dies with this close on its way
        (v.answers.lock().unwrap()).push_back(Answer::Fail(Error::Unknown("lost".into())));
        let sol = vec![position(Pacifica, "SOL", Side::Long, 1.0)];
        app.exit_close_each(sol, &at_mac(OrderFrom::LossLimit))
            .await;
        app.order_log().await.unwrap(); // written
        drop(app);

        let app = crate::tests::app_at(vec![v.clone()], &dir);
        let watch = tokio::spawn(run(app.clone(), strategies(&dir)));
        let said: Mutex<Vec<String>> = Mutex::default();
        let hears = |what: &str| {
            let mut said = said.lock().unwrap();
            said.extend(app.take_notices());
            said.iter().any(|s| s.contains(what))
        };
        until("told", || hears("goes on now") && hears("Desk is locked")).await;
        assert!(hears("1 BTC long on Pacifica"));
        assert_eq!(v.placed.lock().unwrap().len(), 1);
        app.session_unlock(Some(crate::tests::pw())).await.unwrap();
        until("ended", || !app.guard.has_closing()).await;
        until("told", || hears("still not confirmed")).await;
        let sent: Vec<_> = (v.placed.lock().unwrap().iter())
            .map(|o| o.symbol.clone())
            .collect();
        assert_eq!(sent, ["SOL", "BTC"], "the lost one is not sent again");
        watch.abort();
    }

    #[tokio::test]
    async fn a_panic_cut_short_is_told_at_the_next_launch_and_not_repeated() {
        let v = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        let (app, dir) = crate::tests::trading_app(vec![v.clone()]).await;
        app.lock(); // waits for the unlock that never comes
        let (a, s) = (app.clone(), strategies(&dir));
        let job = tokio::spawn(async move {
            (a.panic(&s, PanicKind::Flatten, &at_mac(OrderFrom::Panic))).await
        });
        until("noted", || dir.join(FILE).exists()).await;
        job.abort();
        drop(app);
        let app = crate::tests::app_at(vec![v.clone()], &dir);
        app.tell_cut_short().await;
        app.tell_cut_short().await;
        let said = app.take_notices();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("Flatten everything") && said[0].contains("1 SOL long"));
        assert!(v.placed.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn locked_and_not_unlocked_sends_nothing_and_says_what_is_open() {
        let v = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        let (app, dir) = crate::tests::trading_app(vec![v.clone()]).await;
        app.lock();
        let asked = window(&app, |_| false);
        hit_limit(&app);
        app.exit_at_limit(&strategies(&dir), false).await;
        assert!(!app.guard.has_closing(), "asked once");
        assert_eq!(asked.lock().unwrap().len(), 1);
        assert!(v.placed.lock().unwrap().is_empty());
        let said = app.take_notices();
        assert!(said[0].contains("Unlock it"), "{said:?}");
        assert!(said[1].contains("nothing was sent") && said[1].contains("1 SOL long"));
    }

    #[tokio::test]
    async fn every_trade_mode_asks_once_for_all_closes_and_per_cancel() {
        let a = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        let b = fake(Phoenix, vec![position(Phoenix, "BTC", Side::Short, 1.0)]);
        for v in [&a, &b] {
            v.orders.lock().unwrap().push(order(v.id, false, None));
        }
        let dir = crate::tests::trading_app(vec![]).await.1.join("password");
        std::fs::create_dir_all(&dir).unwrap();
        let app = crate::tests::app_at(vec![a.clone(), b.clone()], &dir);
        let made = app.wallet_create(crate::tests::pw(), false, None).await;
        made.unwrap();
        app.security_set(crate::dto::SecurityMode::EveryTrade)
            .unwrap();
        let (s, by) = (strategies(&dir), at_mac(OrderFrom::Panic));
        let asked = window(&app, |_| true);
        let count = || std::mem::take(&mut *asked.lock().unwrap()).len();

        let r = app.panic(&s, PanicKind::Cancel, &by).await;
        assert_eq!((r.left, count()), (vec![], 2));
        assert!(a.orders.lock().unwrap().is_empty() && a.placed.lock().unwrap().is_empty());
        // the second try of a refused close needs its own password
        (a.answers.lock().unwrap()).push_back(Answer::Fail(Error::Timeout));
        let r = app.panic(&s, PanicKind::Close, &by).await;
        assert_eq!((r.left, count()), (vec![], 2));

        (a.positions.lock().unwrap()).push(position(Pacifica, "SOL", Side::Long, 1.0));
        let asked = window(&app, |_| false);
        let r = app.panic(&s, PanicKind::Close, &by).await;
        assert!(r.left[0].contains("not approved"), "{r:?}");
        assert_eq!(asked.lock().unwrap().len(), 1);
        assert_eq!(a.placed.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn each_panic_kind_touches_only_its_own() {
        let a = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        a.orders.lock().unwrap().push(order(Pacifica, false, None));
        a.twaps.lock().unwrap().push(twap(Pacifica));
        let share = |symbol: &str, claimable: bool| {
            let p = position(JupiterPredict, symbol, Side::No, 5.0);
            Position {
                kind: MarketKind::Prediction,
                claimable: Some(claimable),
                ..p
            }
        };
        let j = fake(JupiterPredict, vec![share("m1", false), share("won", true)]);
        let (app, dir) = crate::tests::trading_app(vec![a.clone(), j.clone()]).await;
        let (s, by) = (strategies(&dir), at_mac(OrderFrom::Panic));
        app.exits.slippage_bps.store(450, Ordering::Relaxed);

        // the fake refuses a close while its TWAP still runs
        let r = app.panic(&s, PanicKind::Close, &by).await;
        assert!(r.left.is_empty(), "{r:?}");
        assert_eq!(a.orders.lock().unwrap().len(), 1, "orders stay");
        assert!(j.placed.lock().unwrap().is_empty(), "predictions stay");
        assert!(matches!(
            a.placed.lock().unwrap()[0].kind,
            OrderKind::Market {
                slippage_bps: Some(450)
            }
        ));

        (a.positions.lock().unwrap()).push(position(Pacifica, "SOL", Side::Long, 1.0));
        a.twaps.lock().unwrap().push(twap(Pacifica));
        let r = app.panic(&s, PanicKind::Cancel, &by).await;
        assert!(r.left.is_empty() && a.orders.lock().unwrap().is_empty());
        assert!(a.twaps.lock().unwrap().is_empty());
        assert_eq!(a.placed.lock().unwrap().len(), 1, "positions stay");

        for (setting, used) in [(5, 300), (9_999, 500)] {
            app.exits.slippage_bps.store(setting, Ordering::Relaxed);
            assert_eq!(app.exit_slippage(), used);
        }
        let r = app.panic(&s, PanicKind::Flatten, &by).await;
        assert!(r.left.is_empty(), "{r:?}");
        let sold = j.placed.lock().unwrap().clone();
        assert_eq!(sold.len(), 1, "a win is claimed");
        assert_eq!(
            (sold[0].side, sold[0].outcome),
            (OrderSide::Sell, Some(Side::No))
        );
        assert!(!sold[0].reduce_only);
    }
}
