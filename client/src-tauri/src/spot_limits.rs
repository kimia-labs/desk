//! Resting spot orders: buy below, sell above, stop-loss. Desk watches the price and swaps itself.
//!
//! Why not Jupiter Trigger: its current version needs an API key and moves the funds into a vault
//! Jupiter's partner holds, for $10 at least; the old keyless one is being shut down
//! (developers.jup.ag/docs/trigger). Here the tokens stay in the wallet until the swap. The price
//! of that: nothing happens while Desk is closed or locked, and the window says so.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use desk_model::{Decimal, Error, OrderSide, Result, Size, SpotMoney, SpotQuote, SpotQuoteRequest};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::app::{App, unix_ms};
use crate::auto::{Check, World, check_quote, effective, reason};
use crate::dto::{PriorityFee, SwapOutcome};
use crate::files;

pub(crate) const FILE: &str = "spot-orders.json";
/// Jupiter allows 30 keyless requests a minute, and the window needs some.
const EVERY: Duration = Duration::from_secs(10);
/// Readings in a row, this far apart, before an order acts.
const READINGS: u32 = 2;
const READING_GAP_MS: i64 = 8_000;
/// After a swap that surely moved nothing.
const RETRY_MS: i64 = 30_000;
const MAX_FAILS: u32 = 5;
/// The price request takes 50 tokens; SOL is one.
const MAX_WAITING: usize = 49;
const KEEP_DONE: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SpotOrderKind {
    BuyBelow,
    /// Limit sell, or take-profit of a held token.
    SellAbove,
    StopLoss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SpotOrderStatus {
    Waiting,
    /// On its way; can't be cancelled.
    Sending,
    /// Sent, outcome not known yet. Never sent again before that is known.
    Unknown,
    Filled,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SpotOrderRequest {
    pub mint: String,
    pub ticker: String,
    pub kind: SpotOrderKind,
    /// USD per token.
    pub price: f64,
    /// USDC or SOL to spend; tokens to sell.
    #[ts(type = "string")]
    pub amount: Decimal,
    pub money: SpotMoney,
    pub slippage_bps: u32,
    pub fee: PriorityFee,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SpotOrder {
    pub id: String,
    #[serde(flatten)]
    pub req: SpotOrderRequest,
    pub status: SpotOrderStatus,
    /// Why it hasn't acted, or how it ended.
    pub note: Option<String>,
    /// The swap it was sent as; saved before the send.
    pub quote_id: Option<String>,
    pub filled_size: Option<f64>,
    pub avg_price: Option<f64>,
    /// Unix ms.
    pub created_at: i64,
    pub updated_at: i64,
    /// Swaps that failed without moving anything.
    #[serde(default)]
    pub fails: u32,
}

impl SpotOrderRequest {
    fn is_buy(&self) -> bool {
        self.kind == SpotOrderKind::BuyBelow
    }

    fn is_past(&self, px: f64) -> bool {
        match self.kind {
            SpotOrderKind::BuyBelow | SpotOrderKind::StopLoss => px <= self.price,
            SpotOrderKind::SellAbove => px >= self.price,
        }
    }

    /// "Stop-loss for BONK at $0.00002".
    fn name(&self) -> String {
        let what = match self.kind {
            SpotOrderKind::BuyBelow => "Buy",
            SpotOrderKind::SellAbove => "Sell",
            SpotOrderKind::StopLoss => "Stop-loss",
        };
        format!("{what} order for {} at ${}", self.ticker, self.price)
    }

    fn quote(&self, amount: Decimal) -> SpotQuoteRequest {
        SpotQuoteRequest {
            mint: self.mint.clone(),
            side: if self.is_buy() {
                OrderSide::Buy
            } else {
                OrderSide::Sell
            },
            size: Size::Base(amount),
            slippage_bps: self.slippage_bps,
            money: self.money,
            spend: self.is_buy().then_some(amount),
        }
    }

    /// The live quote must be past the trigger too, all costs included, and agree with the feed.
    fn accepts(&self, q: &SpotQuote, px: f64) -> Check<()> {
        check_quote(q, self.is_buy(), px, self.slippage_bps)?;
        if self.is_past(effective(q, self.is_buy())) {
            return Ok(());
        }
        Err("the price is there, but not after the swap's own costs".into())
    }
}

fn reject(message: impl Into<String>) -> Error {
    Error::Rejected {
        code: "spot_order".into(),
        message: message.into(),
    }
}

#[derive(Default)]
struct State {
    /// The wallet folder `orders` belongs to.
    dir: PathBuf,
    orders: Vec<SpotOrder>,
    /// Readings past the trigger in a row, and when the last one was. Not kept over a restart.
    hits: HashMap<String, (u32, i64)>,
    /// Holdups the user was told about: order id and reason.
    told: HashSet<String>,
    /// No swap of an order before this (unix ms).
    not_before: HashMap<String, i64>,
}

#[derive(Default)]
pub(crate) struct SpotOrders {
    state: Mutex<State>,
    awake: crate::awake::Awake,
}

impl State {
    fn save(&self) -> Result<()> {
        files::save(&self.dir.join(FILE), &self.orders)
            .map_err(|e| Error::Other(format!("spot orders not saved: {e}")))
    }

    fn get(&mut self, id: &str) -> Option<&mut SpotOrder> {
        self.orders.iter_mut().find(|o| o.id == id)
    }

    fn end(&mut self, id: &str, status: SpotOrderStatus, note: Option<String>) {
        if let Some(o) = self.get(id) {
            o.status = status;
            o.note = note;
            o.updated_at = unix_ms();
        }
        self.hits.remove(id);
        let mut done = 0;
        // newest first
        self.orders.retain(|o| {
            done += usize::from(!o.is_open());
            o.is_open() || done <= KEEP_DONE
        });
        if let Err(e) = self.save() {
            tracing::warn!(error = %e, "spot order change not saved");
        }
    }
}

impl SpotOrder {
    fn is_open(&self) -> bool {
        matches!(
            self.status,
            SpotOrderStatus::Waiting | SpotOrderStatus::Sending | SpotOrderStatus::Unknown
        )
    }
}

impl SpotOrders {
    /// The state of the wallet whose folder is `dir`, read from disk when that changed.
    fn of(&self, dir: &Path) -> (MutexGuard<'_, State>, Option<String>) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.dir == dir {
            return (s, None);
        }
        let saved = files::load::<Vec<SpotOrder>>(&dir.join(FILE), "spot orders");
        *s = State {
            dir: dir.to_owned(),
            orders: saved.value.unwrap_or_default(),
            ..State::default()
        };
        // Desk ended in the middle of a send
        for o in s.orders.iter_mut() {
            if o.status == SpotOrderStatus::Sending {
                o.status = SpotOrderStatus::Unknown;
                o.note = Some("Desk was closed while it was sent".into());
            }
        }
        (s, saved.problem)
    }

    /// Orders that may still act.
    pub fn waiting(&self, dir: &Path) -> usize {
        let (s, _) = self.of(dir);
        (s.orders.iter())
            .filter(|o| {
                matches!(
                    o.status,
                    SpotOrderStatus::Waiting | SpotOrderStatus::Sending
                )
            })
            .count()
    }

    pub fn list(&self, dir: &Path) -> Vec<SpotOrder> {
        self.of(dir).0.orders.clone()
    }

    fn note(&self, dir: &Path, id: &str, note: Option<String>) {
        let (mut s, _) = self.of(dir);
        if let Some(o) = s.get(id).filter(|o| o.status == SpotOrderStatus::Waiting) {
            o.note = note;
        }
    }

    pub async fn place(
        &self,
        dir: &Path,
        world: &dyn World,
        req: SpotOrderRequest,
    ) -> Result<SpotOrder> {
        if !(req.price > 0.0 && req.price.is_finite()) || req.amount <= Decimal::ZERO {
            return Err(reject("give a price and an amount above 0"));
        }
        crate::spot::validate(&req.quote(req.amount))?;
        crate::spot::check_fee(req.fee)?;
        if let Some(why) = world.blocked(req.is_buy()) {
            return Err(reject(why));
        }
        let px = (world.prices(std::slice::from_ref(&req.mint)).await?)
            .trusted(&req.mint)
            .map_err(|why| reject(format!("Desk can't watch {}: {why}", req.ticker)))?;
        if req.is_past(px.usd) {
            return Err(reject(format!(
                "{} is at ${} now, already past your price. Trade it at market instead",
                req.ticker, px.usd
            )));
        }
        let now = unix_ms();
        let (mut s, _) = self.of(dir);
        if s.orders.iter().filter(|o| o.is_open()).count() >= MAX_WAITING {
            return Err(reject(format!("{MAX_WAITING} orders wait already")));
        }
        let order = SpotOrder {
            id: format!("spot-{now}-{}", s.orders.len()),
            req,
            status: SpotOrderStatus::Waiting,
            note: None,
            quote_id: None,
            filled_size: None,
            avg_price: None,
            created_at: now,
            updated_at: now,
            fails: 0,
        };
        s.orders.insert(0, order.clone());
        if let Err(e) = s.save() {
            s.orders.remove(0);
            return Err(e);
        }
        drop(s);
        self.awake.set(true);
        Ok(order)
    }

    pub fn cancel(&self, dir: &Path, id: &str) -> Result<()> {
        let (mut s, _) = self.of(dir);
        match s.get(id).map(|o| o.status) {
            Some(SpotOrderStatus::Waiting) => {
                s.end(id, SpotOrderStatus::Cancelled, None);
                Ok(())
            }
            Some(SpotOrderStatus::Sending | SpotOrderStatus::Unknown) => Err(reject(
                "it is already sent and can't be cancelled. Desk tells you how it ends",
            )),
            _ => Err(reject("that order is not waiting any more")),
        }
    }

    /// Panic and "cancel all": everything but stop-losses, which only protect. Returns what is
    /// already on its way.
    pub fn cancel_all(&self, dir: &Path) -> Vec<String> {
        let (mut s, _) = self.of(dir);
        let mut sent = vec![];
        for o in s.orders.clone() {
            match o.status {
                SpotOrderStatus::Waiting if o.req.kind != SpotOrderKind::StopLoss => {
                    s.end(&o.id, SpotOrderStatus::Cancelled, None);
                }
                SpotOrderStatus::Sending | SpotOrderStatus::Unknown => {
                    sent.push(format!("{} is already sent", o.req.name()));
                }
                _ => {}
            }
        }
        sent
    }

    /// The outcome of a swap that was unknown, from its lookup on the chain. Returns what to tell.
    pub fn resolved(
        &self,
        dir: &Path,
        quote_id: &str,
        outcome: SwapOutcome,
        fill: Option<(f64, f64)>,
    ) -> Option<String> {
        let (mut s, _) = self.of(dir);
        let is_it = |o: &&SpotOrder| {
            o.status == SpotOrderStatus::Unknown && o.quote_id.as_deref() == Some(quote_id)
        };
        let (id, name) = (s.orders.iter().find(is_it)).map(|o| (o.id.clone(), o.req.name()))?;
        match outcome {
            SwapOutcome::Pending => None,
            SwapOutcome::Filled => {
                if let (Some(o), Some((size, px))) = (s.get(&id), fill) {
                    (o.filled_size, o.avg_price) = (Some(size), Some(px));
                }
                s.end(&id, SpotOrderStatus::Filled, None);
                Some(format!("{name} went through after all"))
            }
            // it never happened: a stop-loss has to go on protecting
            SwapOutcome::Dropped => {
                let note = Some("The first try did not go through".into());
                s.end(&id, SpotOrderStatus::Waiting, note);
                Some(format!("{name} did not go through. It waits again"))
            }
        }
    }

    /// One look at the prices, and the swaps they call for. `is_sent`: the quote is on record as
    /// signed.
    pub async fn tick(
        &self,
        dir: &Path,
        world: &dyn World,
        now: i64,
        is_sent: impl Fn(&str) -> bool,
    ) {
        let waiting: Vec<SpotOrder> = {
            let (mut s, problem) = self.of(dir);
            if let Some(p) = problem {
                world.tell(p);
            }
            // closed before the swap was signed: nothing was sent
            let unsent = |o: &&mut SpotOrder| {
                o.status == SpotOrderStatus::Unknown && !o.quote_id.as_deref().is_some_and(&is_sent)
            };
            for o in s.orders.iter_mut().filter(unsent) {
                (o.status, o.note) = (SpotOrderStatus::Waiting, None);
            }
            (s.orders.iter())
                .filter(|o| o.status == SpotOrderStatus::Waiting)
                .cloned()
                .collect()
        };
        self.awake.set(!waiting.is_empty());
        if waiting.is_empty() {
            return;
        }
        let mut mints: Vec<String> = waiting.iter().map(|o| o.req.mint.clone()).collect();
        mints.sort();
        mints.dedup();
        let prices = match world.prices(&mints).await {
            Ok(p) => p,
            Err(e) => {
                tracing::debug!(error = %e, "spot order prices not read");
                for o in &waiting {
                    self.note(dir, &o.id, Some("prices can't be read right now".into()));
                    self.of(dir).0.hits.remove(&o.id);
                }
                return;
            }
        };
        for o in waiting {
            let px = match prices.trusted(&o.req.mint) {
                Ok(px) => px.usd,
                Err(why) => {
                    self.of(dir).0.hits.remove(&o.id);
                    self.hold_up(dir, world, &o, why, o.req.kind == SpotOrderKind::StopLoss);
                    continue;
                }
            };
            if !o.req.is_past(px) {
                self.of(dir).0.hits.remove(&o.id);
                self.note(dir, &o.id, None);
                continue;
            }
            if self.counts(dir, &o.id, now) {
                self.fire(dir, world, &o, px, now).await;
            }
        }
    }

    /// Notes one more reading past the trigger. True once there are enough.
    fn counts(&self, dir: &Path, id: &str, now: i64) -> bool {
        let (mut s, _) = self.of(dir);
        if s.not_before.get(id).is_some_and(|t| now < *t) {
            return false;
        }
        let hit = s.hits.entry(id.to_owned()).or_insert((0, 0));
        if now - hit.1 >= READING_GAP_MS {
            *hit = (hit.0 + 1, now);
        }
        hit.0 >= READINGS
    }

    /// Shown at the order; `is_urgent`: also told, once.
    fn hold_up(&self, dir: &Path, world: &dyn World, o: &SpotOrder, why: String, is_urgent: bool) {
        self.note(dir, &o.id, Some(why.clone()));
        // by its first words: the rest may hold a number that changes every time
        let about: String = why.chars().take(12).collect();
        if is_urgent && self.of(dir).0.told.insert(format!("{} {about}", o.id)) {
            world.tell(format!("{} can't act: {why}", o.req.name()));
        }
    }

    async fn fire(&self, dir: &Path, world: &dyn World, o: &SpotOrder, px: f64, now: i64) {
        if let Some(why) = world.blocked(o.req.is_buy()) {
            let why = format!("the price is there, but {why}");
            return self.hold_up(dir, world, o, why, true);
        }
        let amount = if o.req.is_buy() {
            o.req.amount
        } else {
            match world.held(&o.req.mint).await {
                Ok(held) if held <= Decimal::ZERO => {
                    let why = "nothing of it is left in the wallet to sell".to_owned();
                    let (mut s, _) = self.of(dir);
                    if s.get(&o.id)
                        .is_some_and(|o| o.status == SpotOrderStatus::Waiting)
                    {
                        s.end(&o.id, SpotOrderStatus::Cancelled, Some(why));
                    }
                    return;
                }
                Ok(held) => held.min(o.req.amount),
                Err(e) => return self.hold_up(dir, world, o, reason(&e), false),
            }
        };
        let quote = match world.quote(o.req.quote(amount)).await {
            Ok(q) => q,
            Err(e) => return self.hold_up(dir, world, o, reason(&e), false),
        };
        if let Err(why) = o.req.accepts(&quote, px) {
            let is_stop = o.req.kind == SpotOrderKind::StopLoss;
            return self.hold_up(dir, world, o, why, is_stop);
        }
        {
            // claimed and on disk before anything is signed
            let (mut s, _) = self.of(dir);
            let Some(cur) = s
                .get(&o.id)
                .filter(|o| o.status == SpotOrderStatus::Waiting)
            else {
                return;
            };
            cur.status = SpotOrderStatus::Sending;
            cur.quote_id = Some(quote.quote_id.clone());
            cur.note = None;
            cur.updated_at = now;
            if let Err(e) = s.save() {
                if let Some(cur) = s.get(&o.id) {
                    (cur.status, cur.quote_id) = (SpotOrderStatus::Waiting, None);
                }
                drop(s);
                return self.hold_up(dir, world, o, reason(&e), true);
            }
        }
        let sent = world.swap(&quote.quote_id, o.req.fee).await;
        let (mut s, _) = self.of(dir);
        s.hits.remove(&o.id);
        let told = match sent {
            Ok(r) => {
                if let Some(o) = s.get(&o.id) {
                    o.filled_size = Some(r.result.filled_size);
                    o.avg_price = r.result.avg_price;
                }
                s.end(&o.id, SpotOrderStatus::Filled, None);
                let did = if o.req.is_buy() { "bought" } else { "sold" };
                format!(
                    "{}: {did} {} {} at ${}",
                    o.req.name(),
                    r.result.filled_size,
                    o.req.ticker,
                    r.result.avg_price.unwrap_or(px)
                )
            }
            Err(Error::Unknown(_)) => {
                let note = "Sent, not confirmed yet. Desk keeps checking and doesn't send it again";
                s.end(&o.id, SpotOrderStatus::Unknown, Some(note.into()));
                format!(
                    "{} was sent but isn't confirmed. Desk keeps checking",
                    o.req.name()
                )
            }
            // every other error: nothing moved
            Err(e) => {
                let why = reason(&e);
                let fails = s.get(&o.id).map_or(0, |o| {
                    o.fails += 1;
                    o.fails
                });
                if fails < MAX_FAILS {
                    s.not_before.insert(o.id.clone(), now + RETRY_MS);
                    s.end(&o.id, SpotOrderStatus::Waiting, Some(why.clone()));
                    drop(s);
                    let is_stop = o.req.kind == SpotOrderKind::StopLoss;
                    return self.hold_up(dir, world, o, why, is_stop);
                }
                s.end(&o.id, SpotOrderStatus::Failed, Some(why.clone()));
                format!("{} failed {fails} times and is over: {why}", o.req.name())
            }
        };
        drop(s);
        world.tell(told);
    }
}

pub(crate) async fn run(app: Arc<App>) {
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        // while this lives the wallet can't change under the orders
        let Ok(_held) = app.hold() else { continue };
        if app.owner().is_err() {
            continue;
        }
        let dir = app.wallet_dir();
        let is_sent = |id: &str| crate::spot::is_on_record(&app, id);
        let tick = app.spot_orders.tick(&dir, &app, unix_ms(), is_sent);
        crate::order_log::sent_from(Some(crate::order_log::OrderFrom::SpotOrder), tick).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auto::tests::{Fake, fee};

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("desk-spot-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const T: &str = "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263";

    fn req(kind: SpotOrderKind, price: f64) -> SpotOrderRequest {
        SpotOrderRequest {
            mint: T.into(),
            ticker: "BONK".into(),
            kind,
            price,
            amount: 100.into(),
            money: SpotMoney::Usdc,
            slippage_bps: 50,
            fee: fee(),
        }
    }

    struct Rig {
        orders: SpotOrders,
        world: Fake,
        dir: PathBuf,
        now: i64,
    }

    impl Rig {
        async fn new(name: &str, kind: SpotOrderKind, price: f64) -> Self {
            let world = Fake::at(T, 10.0);
            *world.held.lock().unwrap() = 1_000.into();
            let (orders, dir) = (SpotOrders::default(), dir(name));
            orders.place(&dir, &world, req(kind, price)).await.unwrap();
            Self {
                orders,
                world,
                dir,
                now: 1_000_000,
            }
        }
        async fn ticks(&mut self, n: usize) {
            for _ in 0..n {
                self.now += 10_000;
                (self.orders.tick(&self.dir, &self.world, self.now, |_| true)).await;
            }
        }
        fn order(&self) -> SpotOrder {
            self.orders.list(&self.dir)[0].clone()
        }
    }

    #[tokio::test]
    async fn each_kind_acts_only_past_its_own_price() {
        use SpotOrderKind::*;
        for (name, kind, price, quiet, past) in [
            ("buy", BuyBelow, 9.0, 9.01, 8.99),
            ("sell", SellAbove, 11.0, 10.99, 11.01),
            ("stop", StopLoss, 9.0, 9.01, 8.99),
        ] {
            let mut r = Rig::new(name, kind, price).await;
            r.world.set(T, quiet);
            r.ticks(3).await;
            assert_eq!(r.world.swaps(), 0, "{name}");
            r.world.set(T, past);
            r.ticks(1).await;
            assert_eq!(r.world.swaps(), 0, "{name}: one reading is not enough");
            r.ticks(3).await;
            assert_eq!(r.world.swaps(), 1, "{name}: once");
            assert_eq!(r.order().status, SpotOrderStatus::Filled);
            assert_eq!(r.world.told.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn a_bad_tick_a_thin_pool_or_a_bad_quote_moves_nothing() {
        let mut r = Rig::new("trust", SpotOrderKind::StopLoss, 9.0).await;
        for px in [1.0, 10.0, 1.0, 10.0] {
            r.world.set(T, px);
            r.ticks(1).await;
        }
        assert_eq!(r.world.swaps(), 0, "single bad ticks");
        // the feed stays wrong, but the live quote doesn't agree
        r.world.set(T, 8.0);
        *r.world.quote_gap.lock().unwrap() = 0.25;
        r.ticks(3).await;
        assert_eq!(r.world.swaps(), 0);
        assert!(r.order().note.unwrap().contains("off the price"));
        *r.world.quote_gap.lock().unwrap() = 0.0;
        r.world.px.lock().unwrap().get_mut(T).unwrap().liquidity = 500.0;
        r.ticks(3).await;
        assert_eq!(r.world.swaps(), 0);
        assert_eq!(r.world.told.lock().unwrap().len(), 2, "each reason once");
        r.world.set(T, 8.0);
        r.ticks(2).await;
        assert_eq!(r.world.swaps(), 1);
    }

    #[tokio::test]
    async fn a_buy_above_its_price_after_costs_waits() {
        let mut r = Rig::new("costs", SpotOrderKind::BuyBelow, 9.0).await;
        r.world.set(T, 8.95);
        *r.world.quote_gap.lock().unwrap() = 0.01;
        r.ticks(3).await;
        assert_eq!(r.world.swaps(), 0);
        assert!(r.order().note.unwrap().contains("costs"));
    }

    #[tokio::test]
    async fn blocked_orders_wait_and_say_so_once() {
        let mut r = Rig::new("locked", SpotOrderKind::StopLoss, 9.0).await;
        *r.world.blocked.lock().unwrap() = Some("Desk is locked".into());
        r.world.set(T, 8.0);
        r.ticks(5).await;
        assert_eq!(r.world.swaps(), 0);
        assert_eq!(r.world.told.lock().unwrap().len(), 1);
        *r.world.blocked.lock().unwrap() = None;
        r.ticks(1).await;
        assert_eq!(r.world.swaps(), 1, "acts right after the unlock");
    }

    #[tokio::test]
    async fn the_order_is_saved_as_sent_before_the_swap() {
        let mut r = Rig::new("before", SpotOrderKind::BuyBelow, 9.0).await;
        let file = r.dir.join(FILE);
        let seen = Arc::new(Mutex::new(vec![]));
        let s = seen.clone();
        *r.world.on_swap.lock().unwrap() = Some(Box::new(move || {
            s.lock()
                .unwrap()
                .push(std::fs::read_to_string(&file).unwrap());
        }));
        r.world.set(T, 8.0);
        r.ticks(2).await;
        let on_disk = &seen.lock().unwrap()[0];
        assert!(on_disk.contains("\"sending\"") && on_disk.contains("\"q0\""));
    }

    #[tokio::test]
    async fn an_unknown_outcome_is_never_sent_again_also_after_a_restart() {
        let mut r = Rig::new("unknown", SpotOrderKind::StopLoss, 9.0).await;
        (r.world.answers.lock().unwrap()).push(Error::Unknown("no answer".into()));
        r.world.set(T, 8.0);
        r.ticks(5).await;
        assert_eq!(r.world.swaps(), 1);
        assert_eq!(r.order().status, SpotOrderStatus::Unknown);
        assert!(r.orders.cancel(&r.dir, &r.order().id).is_err());
        r.orders = SpotOrders::default();
        r.ticks(3).await;
        assert_eq!(
            (r.world.swaps(), r.order().status),
            (1, SpotOrderStatus::Unknown)
        );
        // the chain says it never happened: it protects again
        (r.orders).resolved(&r.dir, "q0", SwapOutcome::Dropped, None);
        r.ticks(2).await;
        assert_eq!(
            (r.world.swaps(), r.order().status),
            (2, SpotOrderStatus::Filled)
        );
    }

    #[tokio::test]
    async fn closed_before_signing_waits_again_after_the_restart() {
        let mut r = Rig::new("unsigned", SpotOrderKind::StopLoss, 9.0).await;
        {
            let (mut s, _) = r.orders.of(&r.dir);
            s.orders[0].status = SpotOrderStatus::Sending;
            s.orders[0].quote_id = Some("lost".into());
            s.save().unwrap();
        }
        r.orders = SpotOrders::default();
        r.now += 10_000;
        (r.orders.tick(&r.dir, &r.world, r.now, |_| false)).await;
        assert_eq!(r.order().status, SpotOrderStatus::Waiting);
    }

    #[tokio::test]
    async fn failed_swaps_are_tried_again_a_few_times_then_told() {
        let mut r = Rig::new("fails", SpotOrderKind::BuyBelow, 9.0).await;
        for _ in 0..9 {
            (r.world.answers.lock().unwrap()).push(reject("simulation failed"));
        }
        r.world.set(T, 8.0);
        r.ticks(60).await;
        assert_eq!(r.world.swaps(), MAX_FAILS as usize);
        assert_eq!(r.order().status, SpotOrderStatus::Failed);
        assert!(r.world.told.lock().unwrap()[0].contains("simulation failed"));
    }

    #[tokio::test]
    async fn a_sell_never_exceeds_the_wallet_and_ends_when_it_is_empty() {
        let mut r = Rig::new("held", SpotOrderKind::SellAbove, 11.0).await;
        *r.world.held.lock().unwrap() = 40.into();
        r.world.set(T, 12.0);
        r.ticks(2).await;
        assert_eq!(r.world.swapped.lock().unwrap()[0].in_amount, 40.0);
        let mut r = Rig::new("empty", SpotOrderKind::SellAbove, 11.0).await;
        *r.world.held.lock().unwrap() = Decimal::ZERO;
        r.world.set(T, 12.0);
        r.ticks(2).await;
        assert_eq!(
            (r.world.swaps(), r.order().status),
            (0, SpotOrderStatus::Cancelled)
        );
    }

    #[tokio::test]
    async fn panic_cancels_all_but_stops_and_wallets_keep_their_own() {
        let mut r = Rig::new("panic", SpotOrderKind::StopLoss, 9.0).await;
        for kind in [SpotOrderKind::BuyBelow, SpotOrderKind::SellAbove] {
            let price = if kind == SpotOrderKind::BuyBelow {
                9.0
            } else {
                11.0
            };
            (r.orders.place(&r.dir, &r.world, req(kind, price)).await).unwrap();
        }
        let other = dir("other-wallet");
        assert!(r.orders.list(&other).is_empty());
        assert_eq!(r.orders.waiting(&r.dir), 3, "read back from disk");
        assert!(r.orders.cancel_all(&r.dir).is_empty());
        assert_eq!(r.orders.waiting(&r.dir), 1);
        r.world.set(T, 8.0);
        r.ticks(3).await;
        assert_eq!(r.world.swaps(), 1, "the stop alone");
    }

    #[tokio::test]
    async fn orders_that_would_act_at_once_or_cant_be_watched_are_refused() {
        let world = Fake::at(T, 10.0);
        let (orders, dir) = (SpotOrders::default(), dir("refuse"));
        let place = async |kind, price| orders.place(&dir, &world, req(kind, price)).await;
        assert!(place(SpotOrderKind::BuyBelow, 10.5).await.is_err());
        assert!(place(SpotOrderKind::SellAbove, 9.5).await.is_err());
        assert!(place(SpotOrderKind::StopLoss, 10.5).await.is_err());
        assert!(place(SpotOrderKind::StopLoss, f64::NAN).await.is_err());
        world.px.lock().unwrap().get_mut(T).unwrap().liquidity = 10.0;
        assert!(place(SpotOrderKind::BuyBelow, 9.0).await.is_err());
        assert!(orders.list(&dir).is_empty());
    }
}
