//! Fake venue + paused tokio clock. No network.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use desk_model::*;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::plan::*;
use super::*;

fn d(s: &str) -> Decimal {
    s.parse().unwrap()
}

// ---------- plan ----------

#[test]
fn split_is_lot_rounded_and_exact() {
    let lots = split(d("1.0"), &even_weights(3), d("0.01"));
    assert_eq!(lots, vec![d("0.33"), d("0.33"), d("0.34")]);
    let mut rng = Rng::new(7);
    let w = irregular_weights(10, &mut rng);
    assert!(w.iter().all(|x| (0.5..1.5).contains(x)));
    let lots = split(d("5"), &w, d("0.001"));
    assert_eq!(lots.iter().sum::<Decimal>(), d("5"));
    assert!(lots.iter().all(|q| (*q / d("0.001")).fract().is_zero()));
}

#[test]
fn twap_slice_shares_and_last_takes_all() {
    let (lot, min) = (d("0.1"), d("0.1"));
    assert_eq!(twap_slice(d("10"), 4, lot, min, 1.0), d("2.5"));
    assert_eq!(twap_slice(d("10"), 4, lot, min, 0.5), d("1.2"));
    assert_eq!(
        twap_slice(d("0.15"), 4, lot, min, 1.0),
        d("0.1"),
        "never below min"
    );
    assert_eq!(
        twap_slice(d("0.05"), 4, lot, min, 1.0),
        d("0.05"),
        "never above rest"
    );
    assert_eq!(twap_slice(d("3.33"), 1, lot, min, 0.5), d("3.33"));
}

#[test]
fn jitter_stays_in_band() {
    let mut rng = Rng::new(1);
    let base = Duration::from_secs(60);
    assert_eq!(jittered(base, 0, &mut rng), base);
    for _ in 0..100 {
        let j = jittered(base, 20, &mut rng);
        assert!(
            j >= Duration::from_secs(48) && j <= Duration::from_secs(72),
            "{j:?}"
        );
    }
}

#[test]
fn chase_rules() {
    let q = Quote {
        bid: d("100"),
        ask: d("100.5"),
    };
    assert_eq!(own_side(OrderSide::Buy, &q), d("100"));
    assert_eq!(own_side(OrderSide::Sell, &q), d("100.5"));
    assert_eq!(far_side(OrderSide::Buy, &q), d("100.5"));
    let tick = d("0.1");
    assert!(!needs_reprice(d("100"), d("100.05"), tick));
    assert!(needs_reprice(d("100"), d("100.1"), tick));
    assert!(needs_reprice(d("100"), d("99.9"), tick));
    let up = chase_limit(OrderSide::Buy, d("100"), 50);
    assert_eq!(up, d("100.5"));
    assert!(beyond_limit(OrderSide::Buy, d("100.6"), up));
    assert!(!beyond_limit(OrderSide::Buy, d("100.5"), up));
    let down = chase_limit(OrderSide::Sell, d("100"), 50);
    assert_eq!(down, d("99.5"));
    assert!(beyond_limit(OrderSide::Sell, d("99.4"), down));
}

#[test]
fn ladder_prices_sit_on_the_right_side() {
    let tick = d("0.01");
    let buy = ladder_prices(OrderSide::Buy, d("100"), 5, 25, 75, Curve::LINEAR, tick);
    assert_eq!(
        buy,
        vec![d("99.75"), d("99.56"), d("99.37"), d("99.18"), d("99.00")]
    );
    let sell = ladder_prices(OrderSide::Sell, d("100"), 3, 0, 100, Curve::LINEAR, tick);
    assert_eq!(sell, vec![d("100"), d("100.50"), d("101.00")]);
    let near = Curve {
        shape: Shape::Cubic,
        skew: 0.0,
    };
    let bunched = ladder_prices(OrderSide::Buy, d("100"), 5, 0, 100, near, tick);
    assert!(
        bunched[1] > buy[1] + d("0.2"),
        "skew 0 bunches orders near the quote: {bunched:?}"
    );
    assert_eq!(bunched[4], d("99.00"), "ends stay fixed");
}

#[test]
fn ladder_weights_follow_skew() {
    assert_eq!(ladder_weights(4, Curve::LINEAR), vec![1.0; 4]);
    let near = ladder_weights(
        4,
        Curve {
            shape: Shape::Exponential,
            skew: 0.0,
        },
    );
    assert!(near.windows(2).all(|w| w[0] > w[1]), "{near:?}");
    let even = ladder_weights(
        4,
        Curve {
            shape: Shape::Cubic,
            skew: 0.5,
        },
    );
    assert!(even.windows(2).all(|w| (w[0] - w[1]).abs() < 1e-12));
}

#[test]
fn child_ids_are_stable_lowercase_uuids() {
    let a = child_id("algo-1", 0);
    assert_eq!(a, child_id("algo-1", 0));
    assert_ne!(a, child_id("algo-1", 1));
    assert_ne!(a, child_id("algo-2", 0));
    assert_eq!(a.len(), 36);
    assert!(a.char_indices().all(|(i, c)| match i {
        8 | 13 | 18 | 23 => c == '-',
        _ => c.is_ascii_digit() || ('a'..='f').contains(&c),
    }));
}

#[test]
fn rules_from_market_are_exact() {
    let m = Market {
        id: "pacifica:SOL".into(),
        venue: VenueId::Pacifica,
        kind: MarketKind::Perp,
        symbol: "SOL".into(),
        name: "SOL-PERP".into(),
        decimals: 2,
        tick: 0.01,
        lot: Some(0.001),
        min_size: Some(0.1),
        max_leverage: None,
        event_id: None,
        isolated_only: false,
        min_notional_usd: None,
        costs: None,
        address: None,
        pool: None,
        image: None,
        coin_id: None,
        dex: None,
    };
    let r = MarketRules::from_market(&m).unwrap();
    assert_eq!(
        (r.tick, r.lot, r.min_size),
        (d("0.01"), d("0.001"), d("0.1"))
    );
    assert_eq!(r.min_order(), d("0.1"));
}

// ---------- fakes ----------

struct FakeSigner;

#[async_trait]
impl Signer for FakeSigner {
    fn pubkey(&self) -> Pubkey {
        Pubkey([1; 32])
    }
    async fn sign(&self, _: &[u8], _: SignPurpose) -> Result<Signature> {
        Ok(Signature([0; 64]))
    }
}

#[derive(Debug, Clone)]
struct Sent {
    req: OrderRequest,
    at: Instant,
}

#[derive(Default)]
struct FakeVenue {
    sent: Mutex<Vec<Sent>>,
    cancels: Mutex<Vec<String>>,
    /// Scripted answers for limit orders; default: rests open.
    limit_answers: Mutex<VecDeque<Result<OrderStatus>>>,
    /// Scripted unsettled answers for market orders (nothing filled, no price); default: filled.
    market_answers: Mutex<VecDeque<OrderStatus>>,
    /// Scripted `order_status` answers; default: `Ok(None)`.
    statuses: Mutex<VecDeque<OrderResult>>,
    /// Scripted cancel refusals; default: cancelled.
    cancel_refusals: Mutex<VecDeque<Error>>,
    /// Open orders `account()` reports; None: the read fails.
    book_orders: Mutex<Option<Vec<(String, f64)>>>,
    batches: Mutex<usize>,
}

fn open_order(id: &str, size: f64) -> OpenOrder {
    OpenOrder {
        venue: VenueId::Pacifica,
        symbol: "SOL".into(),
        side: OrderSide::Buy,
        outcome: None,
        price: None,
        size,
        status: OrderStatus::Open,
        order_type: OpenOrderType::Limit,
        trigger_price: None,
        venue_order_id: id.into(),
        client_id: None,
        created_at: None,
    }
}

fn account_with(orders: &[(String, f64)]) -> VenueAccount {
    VenueAccount {
        venue: VenueId::Pacifica,
        status: VenueStatus::Ok,
        equity_usd: 0.0,
        u_pnl: 0.0,
        positions: vec![],
        open_orders: orders.iter().map(|(id, s)| open_order(id, *s)).collect(),
        collateral_usd: None,
        available_usd: None,
        margin_used_usd: None,
    }
}

fn result(client_id: &str, status: OrderStatus, filled: f64) -> OrderResult {
    OrderResult {
        client_id: client_id.into(),
        venue_order_id: None,
        status,
        filled_size: filled,
        avg_price: Some(100.0),
        tx_signature: None,
        message: None,
    }
}

impl FakeVenue {
    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }
    fn limits(&self) -> Vec<(Decimal, TimeInForce)> {
        self.sent()
            .into_iter()
            .filter_map(|s| match s.req.kind {
                OrderKind::Limit { price, tif } => Some((price, tif)),
                _ => None,
            })
            .collect()
    }
}

fn base(size: &Size) -> Decimal {
    match size {
        Size::Base(q) | Size::Usd(q) => *q,
    }
}

#[async_trait]
impl Venue for FakeVenue {
    fn id(&self) -> VenueId {
        VenueId::Pacifica
    }
    async fn markets(&self) -> Result<Vec<Market>> {
        Ok(vec![])
    }
    async fn tickers(&self) -> Result<Vec<Ticker>> {
        Ok(vec![])
    }
    async fn book(&self, _: &str) -> Result<Book> {
        Err(Error::Other("no".into()))
    }
    async fn candles(&self, _: &str, _: &str, _: i64, _: i64) -> Result<Vec<Candle>> {
        Ok(vec![])
    }
    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        match &*self.book_orders.lock().unwrap() {
            Some(orders) => Ok(account_with(orders)),
            None => Err(Error::Other("no".into())),
        }
    }
    async fn run(
        &self,
        _: watch::Receiver<Vec<Subscription>>,
        _: mpsc::Sender<Event>,
    ) -> Result<()> {
        Ok(())
    }
    async fn place_order(&self, req: &OrderRequest, signer: &dyn Signer) -> Result<OrderResult> {
        signer.sign(b"o", SignPurpose::Trade).await?;
        let n = {
            let mut s = self.sent.lock().unwrap();
            s.push(Sent {
                req: req.clone(),
                at: Instant::now(),
            });
            s.len()
        };
        let qty = base(&req.size);
        if matches!(req.kind, OrderKind::Market { .. })
            && let Some(st) = self.market_answers.lock().unwrap().pop_front()
        {
            return Ok(OrderResult {
                avg_price: None,
                ..result(&req.client_id, st, 0.0)
            });
        }
        let (status, filled) = match &req.kind {
            OrderKind::Limit {
                tif: TimeInForce::PostOnly | TimeInForce::Gtc,
                ..
            } => match self.limit_answers.lock().unwrap().pop_front() {
                Some(Err(e)) => return Err(e),
                Some(Ok(st)) => (
                    st,
                    if st == OrderStatus::Filled {
                        qty
                    } else {
                        Decimal::ZERO
                    },
                ),
                None => (OrderStatus::Open, Decimal::ZERO),
            },
            _ => (OrderStatus::Filled, qty),
        };
        Ok(OrderResult {
            client_id: req.client_id.clone(),
            venue_order_id: Some(format!("v{n}")),
            status,
            filled_size: plan::float(filled),
            avg_price: Some(100.0),
            tx_signature: None,
            message: None,
        })
    }
    async fn place_orders(
        &self,
        reqs: &[OrderRequest],
        signer: &dyn Signer,
    ) -> Vec<Result<OrderResult>> {
        *self.batches.lock().unwrap() += 1;
        let mut out = vec![];
        for r in reqs {
            out.push(self.place_order(r, signer).await);
        }
        out
    }
    async fn cancel_order(&self, _: &str, id: &str, _: &dyn Signer) -> Result<()> {
        self.cancels.lock().unwrap().push(id.into());
        match self.cancel_refusals.lock().unwrap().pop_front() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
    async fn order_status(&self, _: &Pubkey, _: &str) -> Result<Option<OrderResult>> {
        Ok(self.statuses.lock().unwrap().pop_front())
    }
}

struct Rig {
    runner: Runner,
    changes: mpsc::UnboundedReceiver<AlgoState>,
    venue: Arc<FakeVenue>,
}

fn rules() -> MarketRules {
    MarketRules {
        tick: d("0.1"),
        lot: d("0.01"),
        min_size: d("0.01"),
    }
}

fn rig() -> Rig {
    let (runner, changes) = Runner::new();
    Rig {
        runner,
        changes,
        venue: Arc::default(),
    }
}

impl Rig {
    fn exec(&self) -> Exec {
        Exec {
            venue: self.venue.clone(),
            signer: Arc::new(FakeSigner),
            owner: Pubkey([1; 32]),
            rules: rules(),
        }
    }

    fn start(&self, side: OrderSide, size: &str, kind: AlgoKind) -> AlgoState {
        let spec = AlgoSpec {
            venue: VenueId::Pacifica,
            symbol: "SOL".into(),
            side,
            size: d(size),
            reduce_only: false,
            kind,
        };
        self.runner.start(spec, self.exec()).unwrap()
    }

    fn quote(&self, bid: f64, ask: f64) {
        let lv = |price| Level {
            price,
            size: 1.0,
            venue: VenueId::Pacifica,
        };
        let book = Book {
            bids: vec![lv(bid)],
            asks: vec![lv(ask)],
            updated_at: 0,
        };
        self.runner.feeds().book(VenueId::Pacifica, "SOL", &book);
    }

    fn open_orders(&self, orders: &[(&str, f64)]) {
        let orders: Vec<(String, f64)> = orders.iter().map(|(i, s)| ((*i).into(), *s)).collect();
        self.runner.feeds().account(&account_with(&orders));
    }

    /// Next change matching `f`.
    async fn until(&mut self, f: impl Fn(&AlgoState) -> bool) -> AlgoState {
        loop {
            let s = tokio::time::timeout(Duration::from_secs(3600), self.changes.recv())
                .await
                .expect("no change within an hour")
                .expect("runner alive");
            if f(&s) {
                return s;
            }
        }
    }

    async fn ended(&mut self) -> AlgoState {
        self.until(|s| !s.status.is_live() || s.status == AlgoStatus::Paused)
            .await
    }
}

async fn settle() {
    tokio::time::sleep(Duration::from_millis(1)).await;
}

fn chase() -> AlgoKind {
    AlgoKind::Chase {
        max_distance_bps: None,
        timeout_secs: None,
    }
}

fn schedule(slices: u32) -> Schedule {
    Schedule {
        duration_secs: 600,
        slices,
        jitter_pct: 0,
        irregular: false,
    }
}

// ---------- algos ----------

#[tokio::test(start_paused = true)]
async fn twap_fires_even_market_slices_on_schedule() {
    let mut r = rig();
    let t0 = Instant::now();
    r.start(
        OrderSide::Sell,
        "1",
        AlgoKind::Twap {
            schedule: schedule(4),
            slice: TwapSlice::Market,
        },
    );
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Done, "{end:?}");
    assert_eq!(end.filled, d("1"));
    assert_eq!(end.slices_done, 4);
    assert_eq!(end.avg_price, Some(100.0));
    let sent = r.venue.sent();
    let sizes: Vec<Decimal> = sent.iter().map(|s| base(&s.req.size)).collect();
    assert_eq!(sizes, vec![d("0.25"); 4]);
    let offsets: Vec<u64> = sent.iter().map(|s| (s.at - t0).as_secs()).collect();
    assert_eq!(offsets, vec![0, 150, 300, 450]);
    assert!(
        sent.iter().all(
            |s| s.req.side == OrderSide::Sell && matches!(s.req.kind, OrderKind::Market { .. })
        )
    );
    let ids: std::collections::HashSet<_> = sent.iter().map(|s| &s.req.client_id).collect();
    assert_eq!(ids.len(), 4, "fresh client id per child");
}

#[tokio::test(start_paused = true)]
async fn twap_touch_slices_are_ioc_at_far_side_with_jitter() {
    let mut r = rig();
    r.quote(99.9, 100.1);
    let t0 = Instant::now();
    r.start(
        OrderSide::Buy,
        "0.3",
        AlgoKind::Twap {
            schedule: Schedule {
                jitter_pct: 20,
                ..schedule(3)
            },
            slice: TwapSlice::Touch,
        },
    );
    assert_eq!(r.ended().await.status, AlgoStatus::Done);
    assert!(
        r.venue
            .limits()
            .iter()
            .all(|l| *l == (d("100.1"), TimeInForce::Ioc))
    );
    let sent = r.venue.sent();
    let gap = (sent[1].at - sent[0].at).as_secs_f64();
    assert!((160.0..=240.0).contains(&gap), "200s ±20%: {gap}");
    assert!((sent[2].at - t0).as_secs() <= 480);
}

#[tokio::test(start_paused = true)]
async fn chase_requotes_on_a_tick_move_and_ends_on_fill() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    r.start(OrderSide::Buy, "1", chase());
    let s = r.until(|s| s.resting.is_some()).await;
    assert_eq!(s.anchor, Some(d("100")));
    assert_eq!(r.venue.limits(), vec![(d("100"), TimeInForce::PostOnly)]);

    // Less than a tick: no re-quote.
    r.quote(100.04, 100.5);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(r.venue.limits().len(), 1);

    // A tick: cancel and re-post at the new bid, after the throttle.
    r.quote(100.2, 100.5);
    let s = r
        .until(|s| s.resting.as_ref().is_some_and(|o| o.price == d("100.2")))
        .await;
    assert_eq!(*r.venue.cancels.lock().unwrap(), vec!["v1".to_string()]);
    let vid = s.resting.unwrap().venue_order_id;

    // Partial fill seen in the account stream, then the order leaves the book: filled.
    r.open_orders(&[(&vid, 0.4)]);
    let s = r.until(|s| s.filled == d("0.6")).await;
    assert_eq!(s.avg_price, Some(100.2));
    r.open_orders(&[]);
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Done, "{end:?}");
    assert_eq!(end.filled, d("1"));
    assert_eq!(end.resting, None);
    assert_eq!(r.venue.cancels.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn chase_retries_refused_post_only_then_stops_at_limit() {
    let mut r = rig();
    r.venue
        .limit_answers
        .lock()
        .unwrap()
        .push_back(Ok(OrderStatus::Rejected));
    r.quote(100.0, 100.5);
    r.start(
        OrderSide::Buy,
        "1",
        AlgoKind::Chase {
            max_distance_bps: Some(50),
            timeout_secs: None,
        },
    );
    r.until(|s| s.resting.is_some()).await;
    assert_eq!(r.venue.limits().len(), 2, "re-posted after the refusal");
    r.quote(100.6, 101.0);
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Done);
    assert_eq!(end.message.as_deref(), Some("price passed the chase limit"));
    assert_eq!(r.venue.cancels.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn chase_times_out() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    r.start(
        OrderSide::Sell,
        "1",
        AlgoKind::Chase {
            max_distance_bps: None,
            timeout_secs: Some(30),
        },
    );
    let end = r.ended().await;
    assert_eq!(end.message.as_deref(), Some("timed out"));
    assert_eq!(r.venue.limits(), vec![(d("100.5"), TimeInForce::PostOnly)]);
    assert_eq!(r.venue.cancels.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn chase_fails_without_a_book() {
    let mut r = rig();
    r.start(OrderSide::Buy, "1", chase());
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Failed);
    assert!(end.message.unwrap().contains("no live order book"));
    assert!(r.venue.sent().is_empty());
}

#[tokio::test(start_paused = true)]
async fn cancel_pulls_the_resting_order() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    let id = r.start(OrderSide::Buy, "1", chase()).id;
    r.until(|s| s.resting.is_some()).await;
    r.runner.cancel(&id).unwrap();
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Cancelled);
    assert_eq!(end.resting, None);
    assert_eq!(*r.venue.cancels.lock().unwrap(), vec!["v1".to_string()]);
    assert!(r.runner.active_markets().is_empty());
    assert!(r.runner.pause(&id).is_err());
}

#[tokio::test(start_paused = true)]
async fn pause_cancels_and_resume_continues() {
    let mut r = rig();
    let id = r
        .start(
            OrderSide::Buy,
            "1",
            AlgoKind::Twap {
                schedule: schedule(4),
                slice: TwapSlice::Market,
            },
        )
        .id;
    r.until(|s| s.slices_done == 1).await;
    assert_eq!(
        r.runner.active_markets(),
        vec![(VenueId::Pacifica, "SOL".to_string())]
    );
    r.runner.pause(&id).unwrap();
    let paused = r.ended().await;
    assert_eq!(paused.status, AlgoStatus::Paused);
    assert!(
        r.runner.active_markets().is_empty(),
        "no book needed while paused"
    );
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert_eq!(r.venue.sent().len(), 1, "nothing trades while paused");

    r.runner.resume(&id, r.exec()).unwrap();
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Done);
    assert_eq!(end.filled, d("1"));
    assert_eq!(r.venue.sent().len(), 4);
    assert!(r.runner.resume(&id, r.exec()).is_err(), "done is final");
}

#[tokio::test(start_paused = true)]
async fn restored_algos_come_back_paused_and_resume_by_hand() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    r.start(OrderSide::Buy, "1", chase());
    let saved = r.until(|s| s.resting.is_some()).await;
    let json = serde_json::to_string(&vec![saved.clone()]).unwrap();

    let mut fresh = rig();
    fresh.venue = r.venue.clone();
    let restored: Vec<AlgoState> = serde_json::from_str(&json).unwrap();
    fresh.runner.restore(restored);
    let s = fresh.runner.get(&saved.id).unwrap();
    assert_eq!(s.status, AlgoStatus::Paused);
    assert!(s.message.unwrap().contains("restored"));
    assert!(fresh.runner.active_markets().is_empty());
    let placed = fresh.venue.sent().len();
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(fresh.venue.sent().len(), placed, "never auto-resumes");

    // Resume adopts the order that was resting; it is reported gone from the book: filled.
    fresh.quote(100.0, 100.5);
    fresh.open_orders(&[("v1", 1.0)]);
    fresh.runner.resume(&saved.id, fresh.exec()).unwrap();
    settle().await;
    fresh.open_orders(&[]);
    let end = fresh.ended().await;
    assert_eq!(end.status, AlgoStatus::Done);
    assert_eq!(end.filled, d("1"));
    assert_eq!(fresh.venue.sent().len(), placed, "adopted, not re-placed");
}

#[tokio::test(start_paused = true)]
async fn cancelling_a_restored_algo_flags_its_resting_order() {
    let r = rig();
    let mut s = AlgoState::new(
        "a1".into(),
        AlgoSpec {
            venue: VenueId::Pacifica,
            symbol: "SOL".into(),
            side: OrderSide::Buy,
            size: d("1"),
            reduce_only: false,
            kind: chase(),
        },
    );
    s.resting = Some(Resting {
        venue_order_id: "v9".into(),
        client_id: "c".into(),
        price: d("100"),
        size: d("1"),
        filled: Decimal::ZERO,
        seen: true,
    });
    r.runner.restore(vec![s]);
    r.runner.cancel("a1").unwrap();
    let s = r.runner.get("a1").unwrap();
    assert_eq!(s.status, AlgoStatus::Cancelled);
    assert!(s.message.unwrap().contains("v9"));
}

#[tokio::test(start_paused = true)]
async fn swarm_sends_all_lots_in_one_batch() {
    let mut r = rig();
    r.start(
        OrderSide::Buy,
        "1",
        AlgoKind::Swarm {
            lots: 7,
            irregular: true,
        },
    );
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Done, "{end:?}");
    assert_eq!(end.filled, d("1"));
    assert_eq!(*r.venue.batches.lock().unwrap(), 1);
    let sizes: Vec<Decimal> = r.venue.sent().iter().map(|s| base(&s.req.size)).collect();
    assert_eq!(sizes.len(), 7);
    assert_eq!(sizes.iter().sum::<Decimal>(), d("1"));
    assert!(sizes.iter().all(|q| *q >= d("0.01")));
}

#[tokio::test(start_paused = true)]
async fn scale_side_places_a_fixed_post_only_ladder_below_the_bid() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    r.start(OrderSide::Buy, "1", scale_side());
    let s = r.until(|s| s.ladder.len() == 4).await;
    assert_eq!(
        s.status,
        AlgoStatus::Running,
        "tracks the ladder until it fills"
    );
    let all: Vec<(&str, f64)> = ["v1", "v2", "v3", "v4"].map(|v| (v, 0.25)).to_vec();
    r.open_orders(&all);
    settle().await;
    r.open_orders(&[]);
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Done);
    assert_eq!(end.filled, d("1"));
    assert_eq!(end.message.as_deref(), Some("4 orders placed"));
    assert_eq!(
        r.venue.limits(),
        vec![
            (d("99.9"), TimeInForce::PostOnly),
            (d("99.6"), TimeInForce::PostOnly),
            (d("99.3"), TimeInForce::PostOnly),
            (d("99.0"), TimeInForce::PostOnly),
        ]
    );
    let sizes: Vec<Decimal> = r.venue.sent().iter().map(|s| base(&s.req.size)).collect();
    assert_eq!(sizes, vec![d("0.25"); 4]);
    assert_eq!(*r.venue.batches.lock().unwrap(), 1);
}

#[tokio::test(start_paused = true)]
async fn chase_twap_falls_back_to_market_when_a_slice_times_out() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    let t0 = Instant::now();
    r.start(
        OrderSide::Buy,
        "1",
        AlgoKind::ChaseTwap {
            schedule: schedule(2),
            chase_pct: 50,
            fallback: Fallback::Market,
            max_distance_bps: None,
        },
    );
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Done, "{end:?}");
    assert_eq!(end.filled, d("1"));
    let sent = r.venue.sent();
    let kinds: Vec<(&str, u64, Decimal)> = sent
        .iter()
        .map(|s| {
            let k = match s.req.kind {
                OrderKind::Market { .. } => "market",
                _ => "limit",
            };
            (k, (s.at - t0).as_secs(), base(&s.req.size))
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("limit", 0, d("0.5")),
            ("market", 150, d("0.5")),
            ("limit", 300, d("0.5")),
            ("market", 450, d("0.5")),
        ]
    );
    assert_eq!(r.venue.cancels.lock().unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn chase_twap_add_to_next_rolls_the_rest_forward() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    r.start(
        OrderSide::Sell,
        "1",
        AlgoKind::ChaseTwap {
            schedule: schedule(2),
            chase_pct: 50,
            fallback: Fallback::AddToNext,
            max_distance_bps: None,
        },
    );
    let end = r.ended().await;
    assert_eq!(end.filled, d("1"));
    let sizes: Vec<(bool, Decimal)> = r
        .venue
        .sent()
        .iter()
        .map(|s| {
            (
                matches!(s.req.kind, OrderKind::Market { .. }),
                base(&s.req.size),
            )
        })
        .collect();
    assert_eq!(
        sizes,
        vec![(false, d("0.5")), (false, d("1")), (true, d("1"))],
        "slice 1 unfilled rolls into slice 2; last slice ends at market"
    );
}

fn scale_side() -> AlgoKind {
    AlgoKind::ScaleSide {
        orders: 4,
        offset_bps: 10,
        range_bps: 90,
        price_curve: Curve::LINEAR,
        size_curve: Curve::LINEAR,
        post_only: true,
    }
}

fn market_twap(slices: u32) -> AlgoKind {
    AlgoKind::Twap {
        schedule: schedule(slices),
        slice: TwapSlice::Market,
    }
}

#[tokio::test(start_paused = true)]
async fn twap_sizes_the_next_slice_only_from_a_settled_fill() {
    let mut r = rig();
    r.quote(99.9, 100.1);
    r.venue
        .market_answers
        .lock()
        .unwrap()
        .push_back(OrderStatus::Pending);
    let mut late = result("c", OrderStatus::Filled, 0.5);
    late.avg_price = None;
    r.venue.statuses.lock().unwrap().push_back(late);
    r.start(OrderSide::Buy, "1", market_twap(2));
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Done, "{end:?}");
    let sizes: Vec<Decimal> = r.venue.sent().iter().map(|s| base(&s.req.size)).collect();
    assert_eq!(sizes, vec![d("0.5"), d("0.5")], "no catch-up overfill");
    assert_eq!(end.filled, d("1"));
    let avg = end.avg_price.unwrap();
    assert!(
        (avg - 100.05).abs() < 1e-9,
        "unpriced fill at the far touch: {avg}"
    );
}

#[tokio::test(start_paused = true)]
async fn twap_fails_when_a_slice_never_settles() {
    let mut r = rig();
    r.venue
        .market_answers
        .lock()
        .unwrap()
        .push_back(OrderStatus::Pending);
    r.start(OrderSide::Buy, "1", market_twap(2));
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Failed);
    assert!(end.message.unwrap().contains("Pending"));
    assert_eq!(r.venue.sent().len(), 1, "no slice after an unsettled one");
}

#[tokio::test(start_paused = true)]
async fn algo_waits_for_a_fresh_quote_over_a_stale_cached_one() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    tokio::time::sleep(Duration::from_secs(3600)).await;
    r.start(OrderSide::Buy, "1", chase());
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(r.venue.sent().is_empty(), "hour-old book never quotes");
    r.quote(95.0, 95.5);
    r.until(|s| s.resting.is_some()).await;
    assert_eq!(r.venue.limits(), vec![(d("95"), TimeInForce::PostOnly)]);
}

#[tokio::test(start_paused = true)]
async fn disconnect_clears_cached_quotes() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    r.runner.feeds().clear_venue(VenueId::Pacifica);
    r.start(OrderSide::Buy, "1", chase());
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Failed);
    assert!(r.venue.sent().is_empty());
}

#[tokio::test(start_paused = true)]
async fn refused_cancel_of_a_live_order_fails_instead_of_counting_a_fill() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    let id = r.start(OrderSide::Buy, "1", chase()).id;
    r.until(|s| s.resting.is_some()).await;
    r.open_orders(&[("v1", 1.0)]);
    settle().await;
    let refused = || Error::Rejected {
        code: "InsufficientFundsForFee".into(),
        message: "fee".into(),
    };
    r.venue
        .cancel_refusals
        .lock()
        .unwrap()
        .extend([refused(), refused()]);
    *r.venue.book_orders.lock().unwrap() = Some(vec![("v1".into(), 1.0)]);
    r.runner.cancel(&id).unwrap();
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Failed, "{end:?}");
    assert!(end.message.unwrap().contains("still on the book"));
    assert_eq!(end.filled, Decimal::ZERO);
    assert!(end.resting.is_some(), "order stays recorded");
}

#[tokio::test(start_paused = true)]
async fn refused_cancel_of_a_gone_order_counts_it_filled() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    let id = r.start(OrderSide::Buy, "1", chase()).id;
    r.until(|s| s.resting.is_some()).await;
    r.venue
        .cancel_refusals
        .lock()
        .unwrap()
        .push_back(Error::Rejected {
            code: "not_found".into(),
            message: "gone".into(),
        });
    *r.venue.book_orders.lock().unwrap() = Some(vec![]);
    r.runner.cancel(&id).unwrap();
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Cancelled);
    assert_eq!(end.filled, d("1"));
    assert_eq!(end.resting, None);
}

#[tokio::test(start_paused = true)]
async fn cancelling_scale_side_pulls_the_whole_ladder() {
    let mut r = rig();
    r.quote(100.0, 100.5);
    let id = r.start(OrderSide::Buy, "1", scale_side()).id;
    r.until(|s| s.ladder.len() == 4).await;
    r.open_orders(&[("v1", 0.1)]);
    r.until(|s| s.filled == d("0.15")).await;
    r.runner.cancel(&id).unwrap();
    let end = r.ended().await;
    assert_eq!(end.status, AlgoStatus::Cancelled);
    assert!(end.ladder.is_empty());
    assert_eq!(
        *r.venue.cancels.lock().unwrap(),
        vec!["v1", "v2", "v3", "v4"]
    );
}

#[tokio::test]
async fn concurrent_resumes_start_one_task() {
    let r = rig();
    let h = tokio::runtime::Handle::current();
    for i in 0..50 {
        let id = format!("a{i}");
        let spec = AlgoSpec {
            venue: VenueId::Pacifica,
            symbol: "SOL".into(),
            side: OrderSide::Buy,
            size: d("1"),
            reduce_only: false,
            kind: chase(),
        };
        r.runner.restore(vec![AlgoState::new(id.clone(), spec)]);
        let gate = std::sync::Barrier::new(2);
        let ok = std::thread::scope(|s| {
            let go = || {
                let _rt = h.enter();
                gate.wait();
                r.runner.resume(&id, r.exec()).is_ok()
            };
            let (a, b) = (s.spawn(go), s.spawn(go));
            [a.join().unwrap(), b.join().unwrap()]
        });
        assert_eq!(ok.iter().filter(|x| **x).count(), 1, "run {i}: {ok:?}");
        r.runner.cancel(&id).unwrap();
    }
}

#[test]
fn validation_refuses_unsafe_specs() {
    let spec = |venue, size: &str, kind| AlgoSpec {
        venue,
        symbol: "SOL".into(),
        side: OrderSide::Buy,
        size: d(size),
        reduce_only: false,
        kind,
    };
    let bad = [
        spec(VenueId::JupiterPredict, "1", chase()),
        spec(VenueId::Pacifica, "0.001", chase()),
        spec(
            VenueId::Pacifica,
            "1",
            AlgoKind::Twap {
                schedule: Schedule {
                    duration_secs: 60,
                    ..schedule(2)
                },
                slice: TwapSlice::Market,
            },
        ),
        spec(
            VenueId::Pacifica,
            "0.05",
            AlgoKind::Swarm {
                lots: 10,
                irregular: false,
            },
        ),
        spec(
            VenueId::Pacifica,
            "1",
            AlgoKind::ScaleSide {
                orders: 1,
                offset_bps: 0,
                range_bps: 100,
                price_curve: Curve::LINEAR,
                size_curve: Curve::LINEAR,
                post_only: true,
            },
        ),
        spec(
            VenueId::Pacifica,
            "1",
            AlgoKind::Chase {
                max_distance_bps: Some(0),
                timeout_secs: None,
            },
        ),
    ];
    for s in bad {
        assert!(
            matches!(s.validate(&rules()), Err(Error::Rejected { ref code, .. }) if code == "algo"),
            "{s:?}"
        );
    }
    assert_eq!(
        spec(VenueId::Pacifica, "1.2345", chase())
            .validate(&rules())
            .unwrap(),
        d("1.23"),
        "rounded down to the lot"
    );
}

#[test]
fn spec_json_shape() {
    let s: AlgoSpec = serde_json::from_value(serde_json::json!({
        "venue": "phoenix", "symbol": "SOL", "side": "buy", "size": "2",
        "kind": {"type": "chase_twap", "schedule": {"durationSecs": 600, "slices": 5,
                 "jitterPct": 10, "irregular": true},
                 "chasePct": 50, "fallback": "add_to_next"}
    }))
    .unwrap();
    assert!(!s.reduce_only);
    assert!(matches!(
        s.kind,
        AlgoKind::ChaseTwap {
            chase_pct: 50,
            fallback: Fallback::AddToNext,
            max_distance_bps: None,
            ..
        }
    ));
}
