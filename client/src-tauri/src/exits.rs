//! Cancel, close and flatten without the window (`lib/flatten.ts` is the window's own way, which
//! asks for the password per order when Desk is set to). Only exits: nothing here can open or
//! grow a position.

use std::sync::Arc;
use std::time::Duration;

use desk_engine::algo::plan::{dec, float, floor_to};
use desk_engine::algo::venue_name;
use desk_engine::pair::{PairStatus, new_id};
use desk_model::{
    Decimal, Error, MarketKind, OpenOrder, OrderKind, OrderRequest, OrderResult, OrderSide,
    OrderStatus, Position, Result, Side, Size, VenueAccount, VenueId,
};
use tokio::task::JoinSet;

use crate::app::App;
use crate::auto::{Check, blocked, reason};
use crate::order_log::{OrderFrom, sent_from};

/// As the window's Panic (`PANIC_SLIPPAGE_BPS` in lib/trading.ts): an exit has to fill in a fast market.
const SLIPPAGE_BPS: u32 = 300;
const CLOSE_TRIES: u32 = 3;
const STATUS_CHECKS: u32 = 5;
const RETRY: Duration = Duration::from_millis(500);
/// A venue's account can lag its own fills.
const VERIFY_TRIES: u32 = 3;
const VERIFY_EVERY: Duration = Duration::from_millis(1_500);
/// Sizes of prediction shares, which have no lot.
const NO_LOT: Decimal = Decimal::from_parts(1, 0, 0, false, 6);

/// What was done, and what is still open or not known, in words for the user.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Report {
    pub done: Vec<String>,
    pub left: Vec<String>,
}

impl Report {
    fn add(&mut self, other: Report) {
        self.done.extend(other.done);
        self.left.extend(other.left);
    }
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

/// A resolved win is claimed, not sold.
pub(crate) fn is_sellable(p: &Position) -> bool {
    p.kind == MarketKind::Perp || p.claimable != Some(true)
}

/// TP/SL stay: they guard positions. Pending Jupiter orders can't be cancelled.
fn is_cancellable(o: &OpenOrder) -> bool {
    let is_exit = o.reduce_only && o.order_type.is_trigger();
    o.status != OrderStatus::Pending && !is_exit
}

/// Market order for `size` of the position, never more; None below one lot.
fn close_order(p: &Position, size: Decimal, lot: Decimal) -> Option<OrderRequest> {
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
            slippage_bps: Some(SLIPPAGE_BPS),
        },
        size: Size::Base(size),
        reduce_only: is_perp,
        leverage: None,
        take_profit: None,
        stop_loss: None,
    })
}

/// Inside the spawned jobs: a task doesn't inherit where it came from.
async fn from_telegram<T>(f: impl Future<Output = T>) -> T {
    sent_from(Some(OrderFrom::Telegram), f).await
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

impl App {
    /// The venue read now. None: no account there.
    async fn exit_read(&self, id: VenueId) -> Result<Option<VenueAccount>> {
        match self.account(id).await {
            Ok(a) => Ok(Some(a)),
            Err(Error::NotOnboarded) => Ok(None),
            Err(e) => Err(e),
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

    /// Places it and waits for what became of it. `Ok(None)`: it can never land.
    async fn exit_send(&self, id: VenueId, req: &OrderRequest) -> Result<Option<OrderResult>> {
        if let Some(why) = blocked(self, false) {
            return Err(Error::Signer(why));
        }
        let mut result = Some(from_telegram(self.place_order(id, req)).await?.result);
        let is_open = |r: &Option<OrderResult>| {
            r.as_ref()
                .is_some_and(|r| matches!(r.status, OrderStatus::Pending | OrderStatus::Open))
        };
        for _ in 0..STATUS_CHECKS {
            if !is_open(&result) {
                return Ok(result);
            }
            tokio::time::sleep(RETRY).await;
            result = self.order_status(id, &req.client_id).await?;
        }
        match is_open(&result) {
            true => Err(Error::Unknown("still waiting at the venue".into())),
            false => Ok(result),
        }
    }

    /// Closes one position whole: a part fill or a refusal is tried again for what is left, by
    /// our own fills and by what the venue shows, whichever is less. Ok: what was closed. An
    /// order whose result is unknown ends it.
    async fn exit_close(&self, p: &Position) -> Check<String> {
        let name = position_name(p);
        let lot = match p.kind {
            MarketKind::Perp => {
                let all = self.markets(p.venue).await.unwrap_or_default();
                let lot = all
                    .iter()
                    .find(|m| m.symbol == p.symbol)
                    .and_then(|m| m.lot);
                lot.map_or(NO_LOT, dec)
            }
            _ => NO_LOT,
        };
        let mut left = dec(p.size);
        let mut order = close_order(p, left, lot)
            .ok_or_else(|| format!("{name}: smaller than the venue's lot"))?;
        let mut tried = 1;
        loop {
            let why = match self.exit_send(p.venue, &order).await {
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
            let Some(next) = close_order(p, left, lot) else {
                return Ok(format!("{} {name}", p.size));
            };
            if tried == CLOSE_TRIES {
                return Err(format!("{name}: {left} still open. {why}"));
            }
            tokio::time::sleep(RETRY * tried).await;
            tried += 1;
            order = next;
        }
    }

    pub(crate) async fn exit_close_each(self: &Arc<Self>, positions: Vec<Position>) -> Report {
        let mut jobs = JoinSet::new();
        for p in positions {
            let app = self.clone();
            jobs.spawn(async move { app.exit_close(&p).await });
        }
        let mut report = Report::default();
        for r in jobs.join_all().await {
            match r {
                Ok(done) => report.done.push(done),
                Err(left) => report.left.push(left),
            }
        }
        report
    }

    async fn exit_cancel_on(&self, id: VenueId) -> Report {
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
        match from_telegram(self.cancel_all(id, None)).await {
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

    /// Cancels every venue's resting orders but TP/SL.
    pub(crate) async fn exit_cancel_all(self: &Arc<Self>) -> Report {
        let mut jobs = JoinSet::new();
        for id in self.venue_ids() {
            let app = self.clone();
            jobs.spawn(async move { app.exit_cancel_on(id).await });
        }
        let mut report = Report::default();
        jobs.join_all()
            .await
            .into_iter()
            .for_each(|r| report.add(r));
        report
    }

    async fn exit_venue(self: &Arc<Self>, id: VenueId) -> Report {
        // first: a resting order could fill after the close
        let mut report = self.exit_cancel_on(id).await;
        let positions = match self.exit_read(id).await {
            Ok(a) => a.map(|a| a.positions).unwrap_or_default(),
            // unreadable: go by what it last showed; the orders can only reduce
            Err(_) => (self.desk().venues.into_iter())
                .find(|v| v.venue == id)
                .map(|v| v.positions)
                .unwrap_or_default(),
        };
        let open = positions.into_iter().filter(is_sellable).collect();
        report.add(self.exit_close_each(open).await);
        report
    }

    /// Cancels, closes and sells everywhere and closes pairs. `left` is what the venues, read
    /// again, still show. Spot tokens stay, except the ones a pair bought. Algos and strategies
    /// must be stopped before.
    pub(crate) async fn exit_everything(self: &Arc<Self>) -> Report {
        let mut jobs = JoinSet::new();
        for id in self.venue_ids() {
            let app = self.clone();
            jobs.spawn(async move { app.exit_venue(id).await });
        }
        let mut report = Report::default();
        jobs.join_all()
            .await
            .into_iter()
            .for_each(|r| report.add(r));
        // after the perps: what is left of a pair is its spot leg
        for p in self.pairs().iter().filter(|p| p.status.is_held()) {
            if let Ok(p) = self.pair_close(&p.id).await
                && p.status == PairStatus::Closed
            {
                report.done.push(format!("{} pair", p.short.symbol));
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
            match self.exit_read(id).await {
                Ok(a) => {
                    let Some(a) = a else { continue };
                    let open = a.positions.iter().filter(|p| is_sellable(p));
                    left.extend(open.map(|p| format!("{} {}", p.size, position_name(p))));
                    let resting = a.open_orders.iter().filter(|o| is_cancellable(o));
                    left.extend(resting.map(|o| crate::app::order_name(o, venue_name(id))));
                    let on = venue_name(id);
                    left.extend(
                        a.twaps
                            .iter()
                            .map(|t| format!("a {} TWAP on {on}", t.symbol)),
                    );
                }
                Err(_) => left.push(format!("{} can't be read, check it", venue_name(id))),
            }
        }
        let pairs = self.pairs();
        let open =
            (pairs.iter()).filter(|p| !matches!(p.status, PairStatus::Closed | PairStatus::Failed));
        left.extend(open.map(|p| format!("{} pair", p.short.symbol)));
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
}

pub(crate) fn amount(p: &Position) -> String {
    format!("{} {}", float(dec(p.size)), position_name(p))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use desk_model::{
        Book, Candle, Event, Market, Pubkey, Signer, Subscription, Ticker, VenueStatus,
    };
    use serde_json::json;
    use tokio::sync::{mpsc, watch};

    use super::*;

    /// How the venue answers one order.
    pub enum Answer {
        /// This share of the order fills.
        Fill(f64),
        Fail(Error),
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
                twaps: vec![],
            })
        }
        async fn run(
            &self,
            _: watch::Receiver<Vec<Subscription>>,
            _: mpsc::Sender<Event>,
        ) -> Result<()> {
            std::future::pending().await
        }
        async fn place_order(&self, req: &OrderRequest, _: &dyn Signer) -> Result<OrderResult> {
            self.placed.lock().unwrap().push(req.clone());
            let answer = self.answers.lock().unwrap().pop_front();
            let share = match answer.unwrap_or(Answer::Fill(1.0)) {
                Answer::Fill(share) => share,
                Answer::Fail(e) => return Err(e),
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
        async fn cancel_all(&self, _: Option<&str>, _: &dyn Signer) -> Result<u32> {
            let mut all = self.orders.lock().unwrap();
            let had = all.len();
            all.retain(|o| !is_cancellable(o));
            Ok((had - all.len()) as u32)
        }
        async fn order_status(&self, _: &Pubkey, _: &str) -> Result<Option<OrderResult>> {
            Ok(None)
        }
    }

    use VenueId::{Pacifica, Phoenix};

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
        let r = app.exit_everything().await;
        assert_eq!((r.done.len(), r.left), (4, vec![]), "{:?}", r.done);
        assert_eq!(a.orders.lock().unwrap().len(), 1, "the stop stays");
        let placed = a.placed.lock().unwrap().clone();
        assert!(placed.iter().all(|o| o.reduce_only));
        let sol = placed.iter().find(|o| o.symbol == "SOL").unwrap();
        assert_eq!(sol.side, OrderSide::Sell);
        assert_eq!(b.placed.lock().unwrap()[0].side, OrderSide::Buy);
    }

    #[tokio::test]
    async fn part_fills_go_on_for_the_rest_only() {
        let v = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        (v.answers.lock().unwrap()).extend([Answer::Fill(0.6), Answer::Fail(Error::Timeout)]);
        let (app, _dir) = crate::tests::trading_app(vec![v.clone()]).await;
        let r = app.exit_close_each(app.exit_positions().await.0).await;
        assert_eq!((r.done.len(), r.left.len()), (1, 0));
        let sizes: Vec<_> = (v.placed.lock().unwrap().iter())
            .map(|o| o.size.clone())
            .collect();
        let base = |s: &str| Size::Base(s.parse().unwrap());
        assert_eq!(sizes[1..], [base("0.4"), base("0.4")]);
    }

    #[tokio::test]
    async fn an_unknown_close_is_not_sent_again_and_is_told() {
        let v = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        (v.answers.lock().unwrap()).push_back(Answer::Fail(Error::Unknown("lost".into())));
        let (app, _dir) = crate::tests::trading_app(vec![v.clone()]).await;
        let r = app.exit_close_each(app.exit_positions().await.0).await;
        assert_eq!(v.placed.lock().unwrap().len(), 1);
        assert!(r.left[0].contains("not confirmed"));
    }

    #[tokio::test]
    async fn a_venue_that_is_down_is_named_and_holds_up_no_other() {
        let a = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        let b = fake(Phoenix, vec![position(Phoenix, "SOL", Side::Long, 1.0)]);
        *a.is_down.lock().unwrap() = true;
        let (app, _dir) = crate::tests::trading_app(vec![a.clone(), b.clone()]).await;
        let r = app.exit_everything().await;
        assert!(b.positions.lock().unwrap().is_empty());
        assert!(r.left[0].contains("Pacifica can't be read"), "{:?}", r.left);
    }

    #[tokio::test]
    async fn a_locked_desk_sends_nothing() {
        let v = fake(Pacifica, vec![position(Pacifica, "SOL", Side::Long, 1.0)]);
        let (app, _dir) = crate::tests::trading_app(vec![v.clone()]).await;
        app.lock();
        let r = app.exit_close_each(app.exit_positions().await.0).await;
        assert!(v.placed.lock().unwrap().is_empty());
        assert!(r.left[0].contains("Desk is locked"), "{:?}", r.left);
    }
}
