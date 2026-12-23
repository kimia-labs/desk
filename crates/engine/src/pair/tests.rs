//! Scripted fake venues. No network.

use std::collections::VecDeque;
use std::sync::Mutex;

use async_trait::async_trait;
use desk_model::*;
use tokio::sync::{mpsc, watch};

use super::*;

fn d(s: &str) -> Decimal {
    s.parse().unwrap()
}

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

/// How the venue answers one `place_order`.
#[derive(Debug, Clone)]
enum Answer {
    /// Fills this fraction of the request.
    Fill(f64),
    Reject,
    /// The answer is lost; this fraction of it filled.
    Unknown,
    Lost(f64),
    /// Accepted, nothing filled yet.
    Pending,
}

struct Fake {
    id: VenueId,
    answers: Mutex<VecDeque<Answer>>,
    /// `order_status` answers after an Unknown; default: still unknown.
    statuses: Mutex<VecDeque<Result<Option<f64>>>>,
    sent: Mutex<Vec<OrderRequest>>,
    available: Option<f64>,
    payments: Option<Vec<FundingPayment>>,
    history: Option<Vec<FundingRate>>,
    funding: f64,
    /// Net position: longs positive.
    net: Mutex<f64>,
}

impl Fake {
    fn new(id: VenueId) -> Self {
        Self {
            id,
            answers: Mutex::default(),
            statuses: Mutex::default(),
            sent: Mutex::default(),
            available: Some(10_000.0),
            payments: None,
            history: None,
            funding: 0.0,
            net: Mutex::default(),
        }
    }
    fn answer(self, a: &[Answer]) -> Self {
        self.answers.lock().unwrap().extend(a.iter().cloned());
        self
    }
    fn sent(&self) -> Vec<OrderRequest> {
        self.sent.lock().unwrap().clone()
    }
}

fn result(req: &OrderRequest, filled: f64) -> OrderResult {
    OrderResult {
        client_id: req.client_id.clone(),
        venue_order_id: Some("v1".into()),
        status: if filled > 0.0 {
            OrderStatus::Filled
        } else {
            OrderStatus::Cancelled
        },
        filled_size: filled,
        avg_price: (filled > 0.0).then_some(100.0),
        tx_signature: None,
        message: None,
    }
}

fn position(venue: VenueId, net: f64) -> Vec<Position> {
    let is_spot = venue == VenueId::Solana;
    let p = Position {
        venue,
        kind: MarketKind::Perp,
        symbol: if is_spot { WSOL } else { "SOL" }.into(),
        side: if net > 0.0 { Side::Long } else { Side::Short },
        size: net.abs(),
        entry: 100.0,
        mark: 100.0,
        u_pnl: 0.0,
        margin: 0.0,
        liq_px: None,
        equity_usd: 0.0,
        claimable: None,
        position_pubkey: None,
        take_profit: None,
        stop_loss: None,
        margin_mode: None,
    };
    if net.abs() < 1e-9 { vec![] } else { vec![p] }
}

#[async_trait]
impl Venue for Fake {
    fn id(&self) -> VenueId {
        self.id
    }
    async fn markets(&self) -> Result<Vec<Market>> {
        Ok(vec![])
    }
    async fn tickers(&self) -> Result<Vec<Ticker>> {
        Ok(vec![Ticker {
            market_id: Market::make_id(self.id, "SOL"),
            last: 100.0,
            mark: Some(100.0),
            change24h: 0.0,
            high24h: None,
            low24h: None,
            volume24h: None,
            open_interest_usd: None,
            funding_long: Some(self.funding),
            funding_short: Some(-self.funding),
            index_price: None,
            next_funding_at: None,
            market_cap_usd: None,
            fdv_usd: None,
            liquidity_usd: None,
            updated_at: 0,
        }])
    }
    async fn book(&self, _: &str) -> Result<Book> {
        let l = |price| Level {
            price,
            size: 1000.0,
            venue: self.id,
        };
        Ok(Book {
            bids: vec![l(99.9)],
            asks: vec![l(100.1)],
            updated_at: 0,
        })
    }
    async fn candles(&self, _: &str, _: &str, _: i64, _: i64) -> Result<Vec<Candle>> {
        Ok(vec![])
    }
    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        let available_usd = self.available.ok_or(Error::NotOnboarded)?;
        Ok(VenueAccount {
            venue: self.id,
            status: VenueStatus::Ok,
            equity_usd: available_usd,
            u_pnl: 0.0,
            positions: position(self.id, *self.net.lock().unwrap()),
            open_orders: vec![],
            collateral_usd: None,
            available_usd: Some(available_usd),
            margin_used_usd: None,
            balances: vec![],
            pools: vec![],
            twaps: vec![],
        })
    }
    async fn funding_payments(&self, _: &Pubkey, since: i64) -> Result<Vec<FundingPayment>> {
        match &self.payments {
            Some(p) => Ok(p.iter().filter(|p| p.at >= since).cloned().collect()),
            None => Err(Error::Rejected {
                code: "unsupported".into(),
                message: "no".into(),
            }),
        }
    }
    async fn funding_history(&self, _: &str, from: i64, to: i64) -> Result<Vec<FundingRate>> {
        let h = self.history.as_ref().ok_or(Error::Timeout)?;
        Ok(h.iter()
            .filter(|r| (from..=to).contains(&r.time))
            .cloned()
            .collect())
    }
    async fn run(
        &self,
        _: watch::Receiver<Vec<Subscription>>,
        _: mpsc::Sender<Event>,
    ) -> Result<()> {
        Ok(())
    }
    async fn place_order(&self, req: &OrderRequest, _: &dyn Signer) -> Result<OrderResult> {
        self.sent.lock().unwrap().push(req.clone());
        let Size::Base(size) = req.size else { panic!() };
        let size = float(size);
        let fills = |f: f64| {
            let sign = if req.side == OrderSide::Buy {
                1.0
            } else {
                -1.0
            };
            *self.net.lock().unwrap() += sign * size * f;
        };
        match self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(Answer::Fill(1.0))
        {
            Answer::Fill(f) => {
                fills(f);
                Ok(result(req, size * f))
            }
            Answer::Lost(f) => {
                fills(f);
                Err(Error::Unknown("timeout".into()))
            }
            Answer::Pending => Ok(OrderResult {
                status: OrderStatus::Pending,
                ..result(req, 0.0)
            }),
            Answer::Reject => Err(Error::Rejected {
                code: "margin".into(),
                message: "insufficient margin".into(),
            }),
            Answer::Unknown => Err(Error::Unknown("timeout".into())),
        }
    }
    async fn cancel_order(&self, _: &str, _: &str, _: &dyn Signer) -> Result<()> {
        Ok(())
    }
    async fn order_status(&self, _: &Pubkey, client_id: &str) -> Result<Option<OrderResult>> {
        let next = self.statuses.lock().unwrap().pop_front();
        let req = self
            .sent()
            .into_iter()
            .find(|r| r.client_id == client_id)
            .unwrap();
        match next {
            Some(Ok(Some(filled))) => Ok(Some(result(&req, filled))),
            Some(Ok(None)) => Ok(None),
            Some(Err(e)) => Err(e),
            None => Err(Error::Unknown("still unknown".into())),
        }
    }
}

fn market(venue: VenueId, lot: f64) -> Market {
    Market {
        id: Market::make_id(venue, "SOL"),
        venue,
        kind: MarketKind::Perp,
        symbol: "SOL".into(),
        name: "SOL-PERP".into(),
        decimals: 2,
        tick: 0.01,
        lot: Some(lot),
        min_size: Some(lot),
        max_leverage: Some(20),
        event_id: None,
        isolated_only: false,
        min_notional_usd: (venue == VenueId::Pacifica).then_some(10.0),
        costs: Some(Costs {
            taker_fee: 0.0004,
            maker_fee: 0.00015,
            maint_margin: 0.025,
        }),
        address: None,
        pool: None,
        image: None,
        coin_id: None,
        dex: None,
    }
}

fn exec(long: Fake, short: Fake) -> (PairExec, Arc<Fake>, Arc<Fake>) {
    let (l, s) = (Arc::new(long), Arc::new(short));
    let leg = |v: &Arc<Fake>, lot| LegExec {
        venue: v.clone(),
        signer: Arc::new(FakeSigner),
        market: market(v.id, lot),
    };
    let x = PairExec {
        long: leg(&l, 0.01),
        short: leg(&s, 0.001),
        owner: Pubkey([1; 32]),
    };
    (x, l, s)
}

fn spec(size: &str) -> PairSpec {
    PairSpec {
        long: PairLegSpec {
            venue: VenueId::Pacifica,
            symbol: "SOL".into(),
        },
        short: PairLegSpec {
            venue: VenueId::Phoenix,
            symbol: "SOL".into(),
        },
        size: d(size),
        leverage: 5,
        max_slippage_bps: 30,
        auto_close: false,
        coin_id: None,
    }
}

fn venues(long: &[Answer], short: &[Answer]) -> (PairExec, Arc<Fake>, Arc<Fake>) {
    exec(
        Fake::new(VenueId::Pacifica).answer(long),
        Fake::new(VenueId::Phoenix).answer(short),
    )
}

async fn run_open(x: &PairExec) -> (PairState, Vec<PairState>) {
    let seen = Mutex::new(vec![]);
    let s = open("p1".into(), &spec("1"), d("1"), x, &|s| {
        seen.lock().unwrap().push(s.clone())
    })
    .await;
    (s, seen.into_inner().unwrap())
}

fn sizes(s: &PairState) -> (Decimal, Decimal) {
    (s.long.size, s.short.size)
}

#[tokio::test(start_paused = true)]
async fn prepare_rounds_to_the_coarser_lot() {
    let (x, l, s) = venues(&[], &[]);
    assert_eq!(prepare(&spec("1.2345"), &x).await.unwrap(), d("1.23"));
    assert!(l.sent().is_empty() && s.sent().is_empty());
}

#[tokio::test(start_paused = true)]
async fn prepare_refusals_send_nothing() {
    type Tweak = fn(&mut PairExec, &mut PairSpec);
    let cases: [(Tweak, &str); 8] = [
        (|x, _| x.short.market.isolated_only = true, "isolated"),
        (|_, s| s.leverage = 21, "allows 1–20x"),
        (|_, s| s.leverage = 0, "allows 1–20x"),
        (|_, s| s.size = d("0.05"), "minimum order"),
        (|_, s| s.size = d("0.001"), "below"),
        (|_, s| s.max_slippage_bps = 0, "slippage"),
        (|x, _| x.short.market.symbol = "BTC".into(), "same asset"),
        (|_, s| s.short.venue = VenueId::Pacifica, "different venues"),
    ];
    for (tweak, want) in cases {
        let (mut x, l, s) = venues(&[], &[]);
        let mut sp = spec("1");
        tweak(&mut x, &mut sp);
        let e = prepare(&sp, &x).await.unwrap_err().to_string();
        assert!(e.contains(want), "{e} / {want}");
        assert!(l.sent().is_empty() && s.sent().is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn prepare_checks_free_margin_and_accounts() {
    let mut poor = Fake::new(VenueId::Phoenix);
    poor.available = Some(10.0); // short sells at the 99.9 bid: 19.98 margin + 0.04 fee
    let (x, ..) = exec(Fake::new(VenueId::Pacifica), poor);
    let e = prepare(&spec("1"), &x).await.unwrap_err().to_string();
    assert!(
        e.contains("Phoenix: needs $20.02 free margin, has $10.00"),
        "{e}"
    );

    let mut none = Fake::new(VenueId::Pacifica);
    none.available = None;
    let (x, ..) = exec(none, Fake::new(VenueId::Phoenix));
    let e = prepare(&spec("1"), &x).await.unwrap_err().to_string();
    assert!(e.contains("Pacifica: no account yet"), "{e}");
}

#[test]
fn aliases_match_both_ways_only() {
    assert!(same_coin("XAU", "GOLD") && same_coin("GOLD", "XAU") && same_coin("SOL", "SOL"));
    assert!(!same_coin("SKHYNIX", "SKHY") && !same_coin("XAU", "SILVER"));
}

#[tokio::test(start_paused = true)]
async fn both_legs_fill_and_open() {
    let (x, l, s) = venues(&[], &[]);
    let (p, seen) = run_open(&x).await;
    assert_eq!(p.status, PairStatus::Open);
    assert_eq!(sizes(&p), (d("1"), d("1")));
    assert_eq!(p.long.entry, Some(100.0));
    assert_eq!(seen.first().unwrap().status, PairStatus::Opening);
    let (lo, so) = (&l.sent()[0], &s.sent()[0]);
    assert_eq!((lo.side, so.side), (OrderSide::Buy, OrderSide::Sell));
    assert_eq!(
        lo.kind,
        OrderKind::Market {
            slippage_bps: Some(30)
        }
    );
    assert_eq!((lo.leverage, lo.reduce_only), (Some(5), false));
    assert_ne!(lo.client_id, so.client_id);
}

#[tokio::test(start_paused = true)]
async fn rejected_leg_is_retried_once() {
    let (x, l, s) = venues(&[], &[Answer::Reject]);
    let (p, _) = run_open(&x).await;
    assert_eq!(p.status, PairStatus::Open);
    assert_eq!(sizes(&p), (d("1"), d("1")));
    assert_eq!((l.sent().len(), s.sent().len()), (1, 2));
    assert_ne!(s.sent()[0].client_id, s.sent()[1].client_id);
}

#[tokio::test(start_paused = true)]
async fn leg_failing_twice_closes_the_filled_leg() {
    let (x, l, s) = venues(&[], &[Answer::Reject, Answer::Reject]);
    let (p, _) = run_open(&x).await;
    assert_eq!(p.status, PairStatus::Failed);
    assert_eq!(sizes(&p), (d("0"), d("0")));
    let unwind = &l.sent()[1];
    assert_eq!((unwind.side, unwind.reduce_only), (OrderSide::Sell, true));
    assert_eq!(unwind.size, Size::Base(d("1")));
    assert_eq!(s.sent().len(), 2);
    assert!(p.message.unwrap().contains("insufficient margin"));
}

#[tokio::test(start_paused = true)]
async fn partial_fill_trims_the_other_leg() {
    let (x, l, s) = venues(&[], &[Answer::Fill(0.6)]);
    let (p, _) = run_open(&x).await;
    assert_eq!(p.status, PairStatus::Open);
    assert_eq!(sizes(&p), (d("0.6"), d("0.6")));
    let trim = &l.sent()[1];
    assert_eq!((trim.side, trim.reduce_only), (OrderSide::Sell, true));
    assert_eq!(trim.size, Size::Base(d("0.4")));
    assert_eq!(s.sent().len(), 1, "partial is not retried");
}

#[tokio::test(start_paused = true)]
async fn trim_is_whole_lots_and_a_sub_lot_residual_stays_open() {
    // Short (lot 0.001) fills 0.605; long (lot 0.01) can only trim 0.39.
    let (x, l, _) = venues(&[], &[Answer::Fill(0.605)]);
    let (p, _) = run_open(&x).await;
    assert_eq!(l.sent()[1].size, Size::Base(d("0.39")));
    assert_eq!(sizes(&p), (d("0.61"), d("0.605")));
    assert_eq!(p.status, PairStatus::Open);
    assert!(p.message.unwrap().contains("residual delta 0.005"));
}

#[tokio::test(start_paused = true)]
async fn failed_unwind_leaves_the_pair_unhedged() {
    let (x, l, _) = venues(
        &[Answer::Fill(1.0), Answer::Reject],
        &[Answer::Reject, Answer::Reject],
    );
    let (p, _) = run_open(&x).await;
    assert_eq!(p.status, PairStatus::Unhedged);
    assert_eq!(sizes(&p), (d("1"), d("0")));
    assert_eq!(l.sent().len(), 2, "unwind tried once, never again");
}

#[tokio::test(start_paused = true)]
async fn unknown_result_is_reconciled_before_acting() {
    // Long timed out but did fill: no retry, no unwind.
    let long = Fake::new(VenueId::Pacifica).answer(&[Answer::Unknown]);
    long.statuses.lock().unwrap().push_back(Ok(Some(1.0)));
    let (x, l, s) = exec(long, Fake::new(VenueId::Phoenix));
    let (p, _) = run_open(&x).await;
    assert_eq!(p.status, PairStatus::Open);
    assert_eq!((l.sent().len(), s.sent().len()), (1, 1));

    // Proven never executed: retried like a rejection.
    let long = Fake::new(VenueId::Pacifica).answer(&[Answer::Unknown]);
    long.statuses.lock().unwrap().push_back(Ok(None));
    let (x, l, _) = exec(long, Fake::new(VenueId::Phoenix));
    let (p, _) = run_open(&x).await;
    assert_eq!(p.status, PairStatus::Open);
    assert_eq!(l.sent().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn unresolved_unknown_never_resends_or_unwinds() {
    let (x, l, s) = venues(&[Answer::Unknown], &[]);
    let (p, _) = run_open(&x).await;
    assert_eq!(p.status, PairStatus::Unhedged);
    assert_eq!((l.sent().len(), s.sent().len()), (1, 1));
    assert_eq!(sizes(&p), (d("0"), d("1")), "short kept; long unknown");
    assert!(p.message.unwrap().contains("result unknown"));
}

async fn opened(x: &PairExec) -> PairState {
    run_open(x).await.0
}

#[tokio::test(start_paused = true)]
async fn close_sends_both_reduce_only() {
    let (x, l, s) = venues(&[], &[]);
    let p = opened(&x).await;
    let p = close(p, &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Closed);
    let (lc, sc) = (&l.sent()[1], &s.sent()[1]);
    assert_eq!(
        (lc.side, lc.reduce_only, lc.leverage),
        (OrderSide::Sell, true, None)
    );
    assert_eq!((sc.side, sc.reduce_only), (OrderSide::Buy, true));
}

#[tokio::test(start_paused = true)]
async fn close_retries_a_failed_leg_once_then_goes_unhedged() {
    let (x, _, s) = venues(&[], &[Answer::Fill(1.0), Answer::Reject]);
    let p = close(opened(&x).await, &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Closed, "retry closed it");
    assert_eq!(s.sent().len(), 3);

    let (x, l, s) = venues(&[], &[Answer::Fill(1.0), Answer::Reject, Answer::Reject]);
    let p = close(opened(&x).await, &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Unhedged);
    assert_eq!(sizes(&p), (d("0"), d("1")));
    assert_eq!(
        (l.sent().len(), s.sent().len()),
        (2, 3),
        "closed leg not re-sent"
    );

    // From Unhedged, close sends only what is left.
    let p = close(p, &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Closed);
    assert_eq!((l.sent().len(), s.sent().len()), (2, 4));
}

#[tokio::test(start_paused = true)]
async fn close_with_unknown_result_stops() {
    let (x, l, _) = venues(&[Answer::Fill(1.0), Answer::Unknown], &[]);
    let p = close(opened(&x).await, &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Unhedged);
    assert_eq!(l.sent().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn funding_uses_payments_or_hourly_estimate_once_per_hour() {
    let mut pac = Fake::new(VenueId::Pacifica);
    let mut phx = Fake::new(VenueId::Phoenix);
    phx.funding = 0.0001; // longs pay; our Phoenix leg is short: receives
    let (x0, ..) = venues(&[], &[]);
    let mut p = opened(&x0).await;
    p.opened_at = 1_000;
    p.funding_hour = 0;
    pac.payments = Some(vec![
        FundingPayment {
            symbol: "SOL".into(),
            payout_usd: -0.5,
            position_size: 2.0, // pair holds 1 of it
            at: 5_000,
        },
        FundingPayment {
            symbol: "BTC".into(),
            payout_usd: 9.0,
            position_size: 1.0,
            at: 5_000,
        },
        FundingPayment {
            symbol: "SOL".into(),
            payout_usd: 9.0,
            position_size: 1.0,
            at: 500, // before open
        },
    ]);
    let hour = 3_600_000;
    assert!(accrue_funding(&mut p, &pac, &phx, &Pubkey([1; 32]), hour + 5).await);
    assert_eq!(p.long.funding_usd, -0.25);
    assert!(!p.long.funding_estimated);
    assert!(
        (p.short.funding_usd - 0.01).abs() < 1e-12,
        "{}",
        p.short.funding_usd
    );
    assert!(p.short.funding_estimated);
    // Same hour again: nothing.
    assert!(!accrue_funding(&mut p, &pac, &phx, &Pubkey([1; 32]), hour + 60_000).await);
    assert!(accrue_funding(&mut p, &pac, &phx, &Pubkey([1; 32]), 2 * hour).await);
    assert!((p.short.funding_usd - 0.02).abs() < 1e-12);
    assert_eq!(p.long.funding_usd, -0.25, "payments re-summed, not added");
}

#[tokio::test(start_paused = true)]
async fn estimate_covers_hours_missed_while_closed() {
    let pac = Fake::new(VenueId::Pacifica);
    let mut phx = Fake::new(VenueId::Phoenix);
    phx.funding = 0.0001;
    let hour = 3_600_000;
    // Settled rates for hours 1 and 2 (and one before the window); hour 3 not cranked yet.
    phx.history = Some(
        [(0, 9.0), (hour, 0.0002), (2 * hour, 0.0003)]
            .map(|(time, rate)| FundingRate { time, rate })
            .to_vec(),
    );
    let (x0, ..) = venues(&[], &[]);
    let mut p = opened(&x0).await;
    p.funding_hour = 0;
    assert!(accrue_funding(&mut p, &pac, &phx, &Pubkey([1; 32]), 3 * hour + 5).await);
    // short 1 SOL at mark 100: (0.0002 + 0.0003 + 0.0001) * 100
    assert!(
        (p.short.funding_usd - 0.06).abs() < 1e-12,
        "{}",
        p.short.funding_usd
    );
    assert_eq!(p.funding_hour, 3 * hour);
}

#[tokio::test(start_paused = true)]
async fn spread_flips_when_long_rate_tops_short() {
    let (x0, ..) = venues(&[], &[]);
    let p = opened(&x0).await;
    let (mut pac, mut phx) = (Fake::new(VenueId::Pacifica), Fake::new(VenueId::Phoenix));
    (pac.funding, phx.funding) = (0.0001, 0.0002);
    assert!(
        !spread_flipped(&p, &pac, &phx).await,
        "short earns more: fine"
    );
    pac.funding = 0.0003;
    assert!(spread_flipped(&p, &pac, &phx).await);
}

#[test]
fn pair_state_round_trips_json() {
    let p = PairState::new("p".into(), &spec("1"));
    let v = serde_json::to_value(&p).unwrap();
    assert_eq!(v["status"], "opening");
    assert_eq!(v["long"]["size"], "0");
    assert_eq!(v["long"]["fundingEstimated"], false);
    assert_eq!(serde_json::from_value::<PairState>(v.clone()).unwrap(), p);
    // pairs.json saved before auto_close existed still loads.
    let mut old = v;
    old.as_object_mut().unwrap().remove("autoClose");
    assert!(!serde_json::from_value::<PairState>(old).unwrap().auto_close);
}

const WSOL: &str = "So11111111111111111111111111111111111111112";

/// Spot SOL long (Jupiter, lot 1e-5) against a Phoenix perp short. The spot fake has no
/// free margin, so any margin check on it would fail.
fn spot_venues(long: &[Answer], short: &[Answer]) -> (PairExec, PairSpec, Arc<Fake>, Arc<Fake>) {
    let mut spot = Fake::new(VenueId::Solana).answer(long);
    spot.available = Some(0.0);
    let (mut x, l, s) = exec(spot, Fake::new(VenueId::Phoenix).answer(short));
    x.long.market = Market {
        id: Market::make_id(VenueId::Solana, WSOL),
        kind: MarketKind::Spot,
        symbol: WSOL.into(),
        name: "SOL-SPOT".into(),
        lot: Some(0.00001),
        min_size: None,
        max_leverage: None,
        min_notional_usd: None,
        costs: None,
        coin_id: Some("solana".into()),
        ..x.long.market
    };
    let mut sp = spec("1");
    sp.long = PairLegSpec {
        venue: VenueId::Solana,
        symbol: WSOL.into(),
    };
    sp.coin_id = Some("solana".into());
    (x, sp, l, s)
}

#[tokio::test(start_paused = true)]
async fn spot_long_opens_with_plain_swaps() {
    let (x, sp, l, s) = spot_venues(&[], &[]);
    assert_eq!(prepare(&sp, &x).await.unwrap(), d("1"));
    let p = open("p1".into(), &sp, d("1"), &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Open);
    let buy = &l.sent()[0];
    assert_eq!(
        (buy.side, buy.reduce_only, buy.leverage),
        (OrderSide::Buy, false, None)
    );
    assert_eq!(s.sent()[0].leverage, Some(5));

    let c = close(p, &x, &|_| {}).await;
    assert_eq!(c.status, PairStatus::Closed);
    let sell = &l.sent()[1];
    assert_eq!((sell.side, sell.reduce_only), (OrderSide::Sell, false));
    assert!(s.sent()[1].reduce_only);
}

#[tokio::test(start_paused = true)]
async fn spot_refusals_send_nothing() {
    type Tweak = fn(&mut PairExec, &mut PairSpec);
    let cases: [(Tweak, &str); 6] = [
        (
            // a venue's own spot book is no swap: its balance would never be read as the leg
            |x, _| {
                let m = &mut x.long.market;
                (m.venue, m.symbol) = (VenueId::Hyperliquid, "SOL".into());
            },
            "is not a perp",
        ),
        (
            |x, _| std::mem::swap(&mut x.long, &mut x.short),
            "spot only as the long leg",
        ),
        (|_, s| s.coin_id = Some("bonk".into()), "same asset"),
        (|x, _| x.short.market.symbol = "ETH".into(), "same asset"),
        (
            |x, s| (s.coin_id, x.long.market.name) = (None, "BONK-SPOT".into()),
            "same asset",
        ),
        (|x, _| x.long.market.lot = None, "no lot size"),
    ];
    for (tweak, want) in cases {
        let (mut x, mut sp, l, s) = spot_venues(&[], &[]);
        tweak(&mut x, &mut sp);
        let e = prepare(&sp, &x).await.unwrap_err().to_string();
        assert!(e.contains(want), "{e} / {want}");
        assert!(l.sent().is_empty() && s.sent().is_empty());
    }
    // No coin id: the "SOL" of "SOL-SPOT" is matched by symbol.
    let (x, mut sp, ..) = spot_venues(&[], &[]);
    sp.coin_id = None;
    assert!(prepare(&sp, &x).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn partial_perp_fill_trims_by_selling_spot() {
    let (x, sp, l, _) = spot_venues(&[], &[Answer::Fill(0.6)]);
    let p = open("p1".into(), &sp, d("1"), &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Open);
    assert_eq!(sizes(&p), (d("0.6"), d("0.6")));
    let trim = &l.sent()[1];
    assert_eq!((trim.side, trim.reduce_only), (OrderSide::Sell, false));
    assert_eq!(trim.size, Size::Base(d("0.4")));
}

#[tokio::test(start_paused = true)]
async fn unknown_swap_leaves_the_pair_unhedged() {
    let (x, sp, l, _) = spot_venues(&[Answer::Unknown], &[]);
    let p = open("p1".into(), &sp, d("1"), &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Unhedged);
    assert_eq!(l.sent().len(), 1, "never re-sent");
}

#[tokio::test(start_paused = true)]
async fn spot_leg_earns_no_funding() {
    let (x, sp, ..) = spot_venues(&[], &[]);
    let p = open("p1".into(), &sp, d("1"), &x, &|_| {}).await;
    let (mut spot, mut phx) = (Fake::new(VenueId::Solana), Fake::new(VenueId::Phoenix));
    (spot.funding, phx.funding) = (0.5, 0.0001);
    assert!(!spread_flipped(&p, &spot, &phx).await, "short receives");
    phx.funding = -0.0001;
    assert!(spread_flipped(&p, &spot, &phx).await);

    let (mut q, next) = (p.clone(), p.funding_hour + 3_600_000);
    assert!(accrue_funding(&mut q, &spot, &phx, &x.owner, next).await);
    assert_eq!(q.long.funding_usd, 0.0);
    assert!(q.short.funding_usd != 0.0);
}

// ---------- unknown results ----------

#[tokio::test(start_paused = true)]
async fn an_accepted_but_unfilled_answer_is_looked_up_not_sent_again() {
    let long = Fake::new(VenueId::Pacifica).answer(&[Answer::Pending]);
    long.statuses.lock().unwrap().push_back(Ok(Some(1.0)));
    let (x, l, s) = exec(long, Fake::new(VenueId::Phoenix));
    let (p, _) = run_open(&x).await;
    assert_eq!((p.status, sizes(&p)), (PairStatus::Open, (d("1"), d("1"))));
    assert_eq!((l.sent().len(), s.sent().len()), (1, 1));

    // it never settles: unknown, not a reason to double it
    let (x, l, _) = venues(&[Answer::Pending], &[]);
    let (p, _) = run_open(&x).await;
    assert_eq!(p.status, PairStatus::Unhedged);
    assert_eq!(l.sent().len(), 1);
}

/// As restored after a crash or a lost answer, `minutes` later.
fn later(mut p: PairState, minutes: i64) -> PairState {
    for l in [&mut p.long, &mut p.short] {
        if let Some(o) = &mut l.pending {
            o.at -= minutes * 60_000;
        }
    }
    p
}

#[tokio::test(start_paused = true)]
async fn close_finds_and_closes_a_leg_whose_open_was_unknown() {
    // the lost order did fill; the wallet also holds 2 of its own
    let (x, l, _) = venues(&[Answer::Lost(1.0)], &[]);
    *l.net.lock().unwrap() = 2.0;
    let p = opened(&x).await;
    assert_eq!(p.status, PairStatus::Unhedged);
    assert!(p.long.pending.is_some());
    let p = close(p, &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Closed, "{p:?}");
    assert_eq!(l.sent()[1].size, Size::Base(d("1")));
    assert!((*l.net.lock().unwrap() - 2.0).abs() < 1e-9, "own size kept");

    // it never landed: too early to say, later it is certain
    let (x, l, s) = venues(&[Answer::Lost(0.0)], &[]);
    let p = close(opened(&x).await, &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Unhedged, "not closed on a guess");
    assert_eq!(s.sent().len(), 2, "the known leg still closes");
    let p = close(later(p, 6), &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Closed, "{p:?}");
    assert_eq!(l.sent().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn orders_are_on_record_before_they_are_sent() {
    // a crash right after sending: only what was published is left
    let (x, l, s) = venues(&[], &[]);
    let (_, seen) = run_open(&x).await;
    let mut saved = (seen.into_iter())
        .find(|p| p.long.pending.is_some() && p.short.pending.is_some())
        .unwrap();
    saved.status = PairStatus::Unhedged;
    let p = close(saved, &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Closed, "{p:?}");
    assert_eq!((l.sent().len(), s.sent().len()), (2, 2));
    assert!(l.net.lock().unwrap().abs() < 1e-9 && s.net.lock().unwrap().abs() < 1e-9);
}

#[tokio::test(start_paused = true)]
async fn an_empty_record_is_checked_against_the_venue() {
    // saved by an older Desk: opening, no sizes, no order on record
    let old = || {
        let mut p = PairState::new("p".into(), &spec("1"));
        p.status = PairStatus::Unhedged;
        p
    };
    let (x, l, _) = venues(&[], &[]);
    *l.net.lock().unwrap() = 1.0;
    let p = close(old(), &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Unhedged);
    assert!(p.message.unwrap().contains("Pacifica holds 1 SOL"));
    assert!(l.sent().is_empty(), "not sold: it may be the user's own");
    *l.net.lock().unwrap() = 0.0;
    let p = close(old(), &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Closed);
}

#[tokio::test(start_paused = true)]
async fn a_leg_already_gone_on_the_venue_does_not_block_the_close() {
    let (x, _, s) = venues(&[], &[Answer::Fill(1.0), Answer::Reject, Answer::Reject]);
    let p = opened(&x).await;
    *s.net.lock().unwrap() = 0.0; // liquidated
    assert_eq!(close(p, &x, &|_| {}).await.status, PairStatus::Closed);
}

#[tokio::test(start_paused = true)]
async fn an_unconfirmed_spot_sell_is_not_sold_twice() {
    let (x, sp, l, _) = spot_venues(&[Answer::Fill(1.0), Answer::Lost(0.999)], &[]);
    let p = open("p1".into(), &sp, d("1"), &x, &|_| {}).await;
    // other SOL of the user, and balances that can be read
    *l.net.lock().unwrap() += 5.0;
    let p = close(p, &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Unhedged);
    let p = close(later(p, 6), &x, &|_| {}).await;
    assert_eq!(p.status, PairStatus::Closed, "{p:?}");
    assert_eq!(l.sent().len(), 2, "one buy, one sell");
}
