//! Paper and live runs against a fake venue. The strategy is a script run through the real
//! sandbox call; it answers with whatever the test puts in its `says` file.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering::SeqCst};

use async_trait::async_trait;
use desk_backtest::{BacktestResult, BtStats, Exit};
use desk_model::{
    Book, Event, Level, OrderKind, OrderRequest, Position, Pubkey, Side, Size, Subscription,
    Ticker, TpSl, Venue, VenueAccount, VenueStatus,
};
use tokio::sync::{mpsc, watch};

use super::*;

const H: i64 = 3600;
const BACKTEST: &str = "1700000000000-0000";

/// `N`: want N. `crash`: die. Anything else: written as the signal, `BAR` = the last bar.
const SCRIPT: &str = r#"#!/bin/sh
for dir; do :; done
says=$(cat "$(dirname "$0")/says")
bar=$(tail -1 "$dir/data/pacifica-SOL.csv" | cut -d, -f1)
case "$says" in
crash) echo boom >&2; exit 3 ;;
{*) echo "$says" | sed "s/BAR/$bar/" > "$dir/signal.json" ;;
*) echo "{\"bar\":$bar,\"target\":$says}" > "$dir/signal.json" ;;
esac
"#;

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Fill,
    Reject,
    /// `Error::Unknown`, though it filled.
    LostButFilled,
    /// `Error::Unknown`, and it never landed.
    LostAndDead,
    /// `Error::Unknown`, and nobody can tell.
    Lost,
}

struct Fake {
    price: Mutex<f64>,
    position: Mutex<f64>,
    answer: Mutex<Answer>,
    orders: Mutex<Vec<OrderRequest>>,
    stops: Mutex<Vec<TpSl>>,
    account_reads: AtomicUsize,
    /// Newest bar (unix s) the venue has published.
    newest: AtomicI64,
    /// Book time, unix ms.
    now: AtomicI64,
    book_down: AtomicBool,
}

impl Fake {
    fn order_count(&self) -> usize {
        self.orders.lock().unwrap().len()
    }

    fn fill(&self, req: &OrderRequest) -> OrderResult {
        let Size::Base(size) = req.size else {
            panic!("base sizes only")
        };
        let size = desk_engine::algo::plan::float(size);
        *self.position.lock().unwrap() += paper::signed(req.side, size);
        OrderResult {
            client_id: req.client_id.clone(),
            venue_order_id: None,
            status: OrderStatus::Filled,
            filled_size: size,
            avg_price: Some(*self.price.lock().unwrap()),
            tx_signature: None,
            message: None,
        }
    }
}

#[async_trait]
impl Venue for Fake {
    fn id(&self) -> VenueId {
        VenueId::Pacifica
    }
    async fn markets(&self) -> Result<Vec<Market>> {
        Ok(vec![Market {
            id: "pacifica:SOL".into(),
            venue: VenueId::Pacifica,
            kind: MarketKind::Perp,
            symbol: "SOL".into(),
            name: "SOL-PERP".into(),
            decimals: 2,
            tick: 0.01,
            lot: Some(0.01),
            min_size: Some(0.01),
            max_leverage: Some(10),
            event_id: None,
            isolated_only: false,
            min_notional_usd: Some(10.0),
            costs: Some(Costs {
                taker_fee: 0.001,
                maker_fee: 0.0,
                maint_margin: 0.01,
            }),
            address: None,
            pool: None,
            image: None,
            coin_id: None,
            dex: None,
        }])
    }
    async fn tickers(&self) -> Result<Vec<Ticker>> {
        Ok(vec![])
    }
    async fn book(&self, _: &str) -> Result<Book> {
        if self.book_down.load(SeqCst) {
            return Err(Error::Network("down".into()));
        }
        let mid = *self.price.lock().unwrap();
        let level = |price| Level {
            price,
            size: 1000.0,
            venue: VenueId::Pacifica,
        };
        Ok(Book {
            bids: vec![level(mid - 0.5)],
            asks: vec![level(mid + 0.5)],
            updated_at: self.now.load(SeqCst),
        })
    }
    /// Every bar from `from` to the newest published one, plus the one still forming.
    async fn candles(&self, _: &str, _: &str, from: i64, _: i64) -> Result<Vec<Candle>> {
        let first = (from + H - 1).div_euclid(H) * H;
        let last = self.newest.load(SeqCst) + H;
        Ok((first..=last)
            .step_by(H as usize)
            .map(|time| Candle {
                time,
                open: 100.0,
                high: 100.0,
                low: 100.0,
                close: 100.0,
                volume: 1.0,
            })
            .collect())
    }
    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        self.account_reads.fetch_add(1, SeqCst);
        let size = *self.position.lock().unwrap();
        let held = Position {
            venue: VenueId::Pacifica,
            kind: MarketKind::Perp,
            symbol: "SOL".into(),
            side: if size > 0.0 { Side::Long } else { Side::Short },
            size: size.abs(),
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
        Ok(VenueAccount {
            venue: VenueId::Pacifica,
            status: VenueStatus::Ok,
            equity_usd: 1000.0,
            u_pnl: 0.0,
            positions: if size == 0.0 { vec![] } else { vec![held] },
            open_orders: vec![],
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
        Ok(())
    }
    async fn place_order(&self, req: &OrderRequest, _: &dyn Signer) -> Result<OrderResult> {
        self.orders.lock().unwrap().push(req.clone());
        match *self.answer.lock().unwrap() {
            Answer::Fill => Ok(self.fill(req)),
            Answer::Reject => Err(refuse("insufficient margin")),
            Answer::LostButFilled => {
                self.fill(req);
                Err(Error::Unknown("timeout".into()))
            }
            Answer::Lost | Answer::LostAndDead => Err(Error::Unknown("timeout".into())),
        }
    }
    async fn cancel_order(&self, _: &str, _: &str, _: &dyn Signer) -> Result<()> {
        unreachable!()
    }
    async fn set_position_tpsl(
        &self,
        _: &str,
        _: Side,
        _: Option<&TpSl>,
        stop: Option<&TpSl>,
        _: &dyn Signer,
    ) -> Result<()> {
        self.stops.lock().unwrap().push(stop.unwrap().clone());
        Ok(())
    }
    async fn order_status(&self, _: &Pubkey, id: &str) -> Result<Option<OrderResult>> {
        let last = self.orders.lock().unwrap().last().unwrap().clone();
        assert_eq!(last.client_id, id, "asks about the order it sent");
        match *self.answer.lock().unwrap() {
            Answer::LostAndDead => Ok(None),
            Answer::Lost => Err(Error::Unknown("still".into())),
            _ => {
                let mut r = self.fill(&last);
                let Size::Base(size) = last.size else {
                    unreachable!()
                };
                // only reporting: the fill already happened
                *self.position.lock().unwrap() -=
                    paper::signed(last.side, desk_engine::algo::plan::float(size));
                r.avg_price = Some(100.0);
                Ok(Some(r))
            }
        }
    }
}

struct Rig {
    app: Arc<App>,
    bts: Arc<Backtests>,
    runs: Arc<Strategies>,
    venue: Arc<Fake>,
    dir: PathBuf,
    /// Holds the script and `says`; outside the data dir, which strategies can't read.
    bin: PathBuf,
    alerts: Arc<Mutex<Vec<String>>>,
    /// Open time of the last bar closed when the rig was made.
    closed: i64,
}

impl Rig {
    async fn new() -> Self {
        let closed = last_closed(unix_ms(), H);
        let venue = Arc::new(Fake {
            price: Mutex::new(100.0),
            position: Mutex::default(),
            answer: Mutex::new(Answer::Fill),
            orders: Mutex::default(),
            stops: Mutex::default(),
            account_reads: AtomicUsize::new(0),
            newest: AtomicI64::new(closed),
            now: AtomicI64::new(unix_ms()),
            book_down: AtomicBool::new(false),
        });
        let (app, dir) = crate::tests::trading_app(vec![venue.clone()]).await;
        let bin = dir.with_extension("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let python = bin.join("python3");
        std::fs::write(&python, SCRIPT).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&python, mode).unwrap();
        let bts = Backtests::new(&dir, python.clone());
        let spec = RunSpec {
            strategy: "sma".into(),
            markets: vec!["pacifica:SOL".into()],
            interval: "1h".into(),
            from: 0,
            to: H,
            capital: 1000.0,
            slippage_bps: 0.0,
        };
        let done = Exit::Done(BacktestResult {
            stats: BtStats {
                net_pnl: 0.0,
                return_pct: 0.0,
                cagr: None,
                max_drawdown: 0.0,
                sharpe: None,
                sortino: None,
                win_rate: None,
                profit_factor: None,
                trades: 0,
                fees: 0.0,
                funding: 0.0,
                exposure: 0.0,
            },
            trades: vec![],
            equity: vec![],
        });
        bts.store().finish(BACKTEST, &spec, done);
        std::fs::write(bts.store().run_dir(BACKTEST).join("strategy.py"), "# s").unwrap();
        let alerts = Arc::new(Mutex::new(vec![]));
        let rig = Self {
            runs: strategies(&dir, &python, &alerts),
            app,
            bts,
            venue,
            dir,
            bin,
            alerts,
            closed,
        };
        rig.says("0");
        rig
    }

    fn says(&self, what: &str) {
        std::fs::write(self.bin.join("says"), what).unwrap();
    }

    /// Ten seconds after the `n`th bar since the start closed.
    fn at(&self, n: i64) -> i64 {
        (self.closed + (n + 1) * H + 10) * 1000
    }

    /// The `n`th bar closes and the strategy asks for `target`.
    async fn bar(&self, id: &str, n: i64, target: &str) -> StrategyRun {
        self.says(target);
        self.venue.newest.store(self.closed + n * H, SeqCst);
        self.tick(id, self.at(n)).await
    }

    async fn tick(&self, id: &str, now: i64) -> StrategyRun {
        self.venue.now.store(now, SeqCst);
        let run = self.runs.get(id).unwrap();
        self.runs.step(&run, now).await;
        run.view()
    }

    async fn paper(&self) -> String {
        let r = self.runs.paper(&self.app, &self.bts, BACKTEST).await;
        r.unwrap().id
    }

    /// A live run, past the paper gate.
    async fn live(&self, change: impl FnOnce(&mut StrategyLimits)) -> String {
        let paper = self.paper().await;
        let run = self.runs.get(&paper).unwrap();
        run.saved().bars = MIN_PAPER_BARS;
        run.saved().ledger.closed_trades = 1;
        let mut l = limits();
        change(&mut l);
        let live = self.runs.go_live(&self.app, &paper, l).await.unwrap();
        self.runs.stop(&paper).await.unwrap();
        self.venue.account_reads.store(0, SeqCst);
        live.id
    }

    /// Desk quits and starts again.
    fn restart(&mut self) {
        self.runs = strategies(&self.dir, &self.bin.join("python3"), &self.alerts);
        self.runs.restore(&self.app);
    }
}

fn strategies(dir: &Path, python: &Path, alerts: &Arc<Mutex<Vec<String>>>) -> Arc<Strategies> {
    let said = alerts.clone();
    Strategies::new(dir, python.to_path_buf(), move |a| {
        said.lock().unwrap().push(a)
    })
}

fn limits() -> StrategyLimits {
    StrategyLimits {
        max_position_usd: 500.0,
        max_daily_loss_usd: 50.0,
        max_orders_per_hour: 10,
        leverage: 2,
        stop_loss_pct: None,
    }
}

fn said(r: &StrategyRun) -> &str {
    r.message.as_deref().unwrap_or("")
}

use StrategyStatus::{Paused, Running, Stopped};

#[tokio::test]
async fn paper_trades_the_live_book_and_never_reaches_the_venue_account() {
    let rig = Rig::new().await;
    let id = rig.paper().await;
    let r = rig.bar(&id, 1, "2").await;
    assert_eq!((r.status, r.position, r.avg_price), (Running, 2.0, 100.5));
    assert!((r.fees - 0.201).abs() < 1e-9, "taker fee on the ask");
    *rig.venue.price.lock().unwrap() = 110.0;
    let r = rig.bar(&id, 2, "-1").await;
    assert_eq!((r.position, r.avg_price), (-1.0, 109.5));
    assert_eq!((r.closed_trades, r.fills.len()), (1, 3));
    let closed = 2.0 * (109.5 - 100.5) - r.fees;
    assert!((r.pnl - (closed - 0.5)).abs() < 1e-9, "{r:?}");

    assert_eq!(rig.venue.order_count(), 0);
    assert_eq!(rig.venue.account_reads.load(SeqCst), 0);
    assert!(rig.runs.get(&id).unwrap().live.lock().unwrap().is_none());
}

#[tokio::test]
async fn a_bar_is_decided_once_even_after_a_restart() {
    let mut rig = Rig::new().await;
    let id = rig.paper().await;
    let r = rig.tick(&id, rig.at(0)).await;
    assert_eq!(r.bars, 0, "the bar closed before the start isn't decided");
    rig.bar(&id, 1, "1").await;
    // the same closed bar again, now asking for something else
    let r = rig.bar(&id, 1, "5").await;
    assert_eq!((r.bars, r.position), (1, 1.0));

    rig.restart();
    let r = rig.bar(&id, 1, "5").await;
    assert_eq!((r.status, r.bars, r.position), (Running, 1, 1.0));
    let r = rig.bar(&id, 2, "3").await;
    assert_eq!((r.bars, r.position), (2, 3.0));
    let stored = rig.runs.get(&id).unwrap();
    let series = stored.series.lock().await;
    let times: Vec<i64> = series[0].bars.iter().map(|b| b.time).collect();
    assert!(
        times.windows(2).all(|w| w[1] - w[0] == H),
        "no repeats, no holes"
    );
    assert_eq!(times.last(), Some(&(rig.closed + 2 * H)), "no forming bar");
}

#[tokio::test]
async fn bad_output_pauses_before_any_order() {
    let bad = [
        "crash",
        "{}",
        r#"{"bar":BAR}"#,
        r#"{"bar":0,"target":1}"#,
        r#"{"bar":BAR,"target":"1"}"#,
        r#"{"bar":BAR,"target":1e999}"#,
        r#"{"bar":BAR,"target":1,"venue":"x"}"#,
    ];
    let rig = Rig::new().await;
    let id = rig.live(|_| {}).await;
    for (i, says) in bad.into_iter().enumerate() {
        let r = rig.bar(&id, i as i64 + 1, says).await;
        assert_eq!(r.status, Paused, "{says}");
        assert_eq!(rig.venue.order_count(), 0, "{says}");
        rig.runs.resume(&rig.app, &id).await.unwrap();
        // the paused bar isn't caught up on
        rig.runs.get(&id).unwrap().saved().last_bar = rig.closed + (i as i64 + 1) * H;
    }
    assert_eq!(rig.alerts.lock().unwrap().len(), bad.len());
}

#[tokio::test]
async fn going_live_needs_a_paper_run_an_unlocked_session_and_a_flat_market() {
    let rig = Rig::new().await;
    let paper = rig.paper().await;
    let go = async |l: StrategyLimits| {
        let r = rig.runs.go_live(&rig.app, &paper, l).await;
        r.map(|r| r.id).map_err(|e| e.to_string())
    };
    let refused = async |l: StrategyLimits, why: &str| {
        let e = go(l).await.unwrap_err();
        assert!(e.contains(why), "{e}");
    };
    refused(limits(), "20 more paper bars and 1 finished trade").await;
    rig.runs.get(&paper).unwrap().saved().bars = 20;
    refused(limits(), "1 finished paper trade").await;
    rig.runs.get(&paper).unwrap().saved().ledger.closed_trades = 1;

    let with = |f: fn(&mut StrategyLimits)| {
        let mut l = limits();
        f(&mut l);
        l
    };
    refused(with(|l| l.leverage = 11), "1 to 10").await;
    refused(with(|l| l.max_position_usd = f64::NAN), "above 0").await;
    refused(with(|l| l.max_orders_per_hour = 0), "1 to 60").await;
    refused(with(|l| l.stop_loss_pct = Some(0.0)), "venue stop").await;
    refused(with(|l| l.max_position_usd = 2001.0), "leverage").await;

    *rig.venue.position.lock().unwrap() = 1.0;
    refused(limits(), "close your SOL-PERP position first").await;
    *rig.venue.position.lock().unwrap() = 0.0;
    rig.app.lock();
    refused(limits(), "unlock Desk first").await;
    rig.app.session_unlock(None).await.unwrap();

    let live = go(limits()).await.unwrap();
    refused(limits(), "another live strategy").await;
    assert_eq!(rig.runs.running_live(), 1);
    let e = rig.runs.go_live(&rig.app, &live, limits()).await;
    assert!(e.is_err(), "live runs aren't a template");
    assert_eq!(rig.venue.order_count(), 0);
}

#[tokio::test]
async fn live_moves_the_position_once_per_bar_and_flips_in_two_orders() {
    let rig = Rig::new().await;
    let id = rig.live(|l| l.stop_loss_pct = Some(5.0)).await;
    let r = rig.bar(&id, 1, "2").await;
    assert_eq!((r.status, r.position), (Running, 2.0));
    rig.bar(&id, 1, "4").await;
    rig.bar(&id, 2, "2").await;
    assert_eq!(rig.venue.order_count(), 1, "same bar, then same target");
    let r = rig.bar(&id, 3, "-1").await;
    assert_eq!(r.position, -1.0);

    let orders = rig.venue.orders.lock().unwrap().clone();
    let seen: Vec<_> = (orders.iter())
        .map(|o| (o.side, o.size.clone(), o.reduce_only, o.leverage))
        .collect();
    let base = |n: i64| Size::Base(n.into());
    assert_eq!(
        seen,
        [
            (OrderSide::Buy, base(2), false, Some(2)),
            (OrderSide::Sell, base(2), true, None),
            (OrderSide::Sell, base(1), false, Some(2)),
        ]
    );
    assert!(
        orders
            .iter()
            .all(|o| matches!(o.kind, OrderKind::Market { .. }))
    );
    let ids: std::collections::HashSet<_> = orders.iter().map(|o| &o.client_id).collect();
    assert_eq!(ids.len(), 3);
    let stops: Vec<String> = (rig.venue.stops.lock().unwrap().iter())
        .map(|s| s.trigger_price.to_string())
        .collect();
    assert_eq!(stops, ["95", "105"], "5% from entry, long then short");
}

#[tokio::test]
async fn each_limit_stops_the_run_before_the_order() {
    let rig = Rig::new().await;
    let stopped = |r: &StrategyRun, why: &str| {
        assert_eq!(r.status, Stopped, "{r:?}");
        assert!(said(r).contains(why), "{r:?}");
        assert!(rig.runs.running_live() == 0);
    };

    let id = rig.live(|_| {}).await;
    let r = rig.bar(&id, 1, "6").await;
    stopped(&r, "$600 position, over the $500 max");
    assert_eq!(rig.venue.order_count(), 0);

    // equity fell since the start: 2x of $1000 no longer covers it
    let id = rig.live(|l| l.max_position_usd = 1900.0).await;
    {
        let run = rig.runs.get(&id).unwrap();
        run.saved().limits.as_mut().unwrap().leverage = 1;
    }
    let r = rig.bar(&id, 1, "15").await;
    stopped(&r, "more than 1x leverage");
    assert_eq!(rig.venue.order_count(), 0);

    let id = rig.live(|l| l.max_orders_per_hour = 1).await;
    rig.bar(&id, 1, "1").await;
    {
        // the same hour: bars are an hour apart here
        let run = rig.runs.get(&id).unwrap();
        run.saved().order_times = vec![rig.at(2) - 1000];
    }
    let r = rig.bar(&id, 2, "-1").await;
    stopped(&r, "max 1 orders per hour");
    assert_eq!(r.position, 0.0, "the closing order still went out");
    assert_eq!(rig.venue.order_count(), 2);

    let id = rig.live(|_| {}).await;
    rig.bar(&id, 1, "4").await;
    *rig.venue.price.lock().unwrap() = 87.0;
    let r = rig.tick(&id, rig.at(1) + 60_000).await;
    stopped(&r, "max daily loss of $50");
    assert_eq!(r.position, 4.0, "its position stays open");
    let alerts = rig.alerts.lock().unwrap();
    assert!(alerts.last().unwrap().contains("position is still open"));
}

#[tokio::test]
async fn a_run_left_open_says_when_it_has_no_stop() {
    let no_stop = "Desk set no stop for it on the venue";
    for (pct, want) in [(None, true), (Some(5.0), false)] {
        let rig = Rig::new().await;
        let id = rig.live(|l| l.stop_loss_pct = pct).await;
        rig.bar(&id, 1, "1").await;
        rig.runs.pause_live("Desk locked");
        let alert = rig.alerts.lock().unwrap().last().unwrap().clone();
        assert_eq!(alert.contains(no_stop), want, "{alert}");
        let r = rig.runs.stop(&id).await.unwrap();
        assert_eq!(said(&r).contains(no_stop), want, "{r:?}");
    }
}

#[tokio::test]
async fn the_account_loss_limit_also_stops_it() {
    let rig = Rig::new().await;
    let id = rig.live(|_| {}).await;
    let run = rig.runs.get(&id).unwrap();
    let live = Live {
        venue: rig.venue.clone(),
        signer: lock(&run.live).as_ref().unwrap().signer.clone(),
        owner: rig.app.owner().unwrap(),
        check_open: Box::new(|| Err(refuse("daily loss limit reached"))),
    };
    *lock(&run.live) = Some(Arc::new(live));
    let r = rig.bar(&id, 1, "1").await;
    assert_eq!(r.status, Stopped);
    assert!(said(&r).contains("daily loss limit reached"));
    assert_eq!(rig.venue.order_count(), 0);
}

#[tokio::test]
async fn an_unknown_order_is_checked_and_never_sent_again() {
    let rig = Rig::new().await;
    let id = rig.live(|_| {}).await;
    *rig.venue.answer.lock().unwrap() = Answer::LostButFilled;
    let r = rig.bar(&id, 1, "1").await;
    assert_eq!((r.status, r.position), (Running, 1.0), "{r:?}");
    assert_eq!(rig.venue.order_count(), 1);

    *rig.venue.answer.lock().unwrap() = Answer::Lost;
    let r = rig.bar(&id, 2, "2").await;
    assert_eq!(r.status, Paused);
    assert!(said(&r).contains("isn't confirmed"), "{r:?}");
    assert_eq!(rig.venue.order_count(), 2);
    let e = rig.runs.resume(&rig.app, &id).await.unwrap_err();
    assert!(e.to_string().contains("still isn't confirmed"), "{e}");
    *rig.venue.answer.lock().unwrap() = Answer::LostAndDead;
    let r = rig.runs.resume(&rig.app, &id).await.unwrap();
    assert_eq!((r.status, r.position), (Running, 1.0));
    assert_eq!(rig.venue.order_count(), 2, "resume sends nothing");
}

#[tokio::test]
async fn an_order_cut_off_by_a_crash_is_settled_on_resume() {
    let mut rig = Rig::new().await;
    let id = rig.live(|_| {}).await;
    *rig.venue.answer.lock().unwrap() = Answer::LostButFilled;
    {
        // Desk dies right after the order left
        let run = rig.runs.get(&id).unwrap();
        let live = lock(&run.live).clone().unwrap();
        let leg = Leg {
            side: OrderSide::Buy,
            size: 1.0,
            reduce_only: false,
        };
        let client_id = child_id(&id, 0);
        run.change(|s| {
            s.last_bar += H;
            s.orders = 1;
            s.pending = Some(Pending {
                client_id: client_id.clone(),
                leg,
            });
        })
        .unwrap();
        let sent = tokio::time::timeout(
            Duration::from_millis(500),
            live.send("SOL", &client_id, leg, 2),
        );
        assert!(sent.await.is_err(), "still waiting for an answer");
    }
    rig.restart();
    let r = rig.bar(&id, 2, "1").await;
    assert_eq!(
        (r.status, r.position),
        (Paused, 0.0),
        "never resumes by itself"
    );
    assert_eq!(rig.runs.running_live(), 0);
    let r = rig.runs.resume(&rig.app, &id).await.unwrap();
    assert_eq!((r.status, r.position), (Running, 1.0));
    assert_eq!(rig.venue.order_count(), 1);
}

#[tokio::test]
async fn a_refused_order_or_a_foreign_position_pauses() {
    let rig = Rig::new().await;
    let id = rig.live(|_| {}).await;
    *rig.venue.answer.lock().unwrap() = Answer::Reject;
    let r = rig.bar(&id, 1, "1").await;
    assert_eq!((r.status, r.position), (Paused, 0.0));
    assert!(said(&r).contains("insufficient margin"));

    *rig.venue.answer.lock().unwrap() = Answer::Fill;
    rig.runs.resume(&rig.app, &id).await.unwrap();
    rig.bar(&id, 2, "1").await;
    // a venue stop closed it
    *rig.venue.position.lock().unwrap() = 0.0;
    let r = rig.bar(&id, 3, "2").await;
    assert_eq!(r.status, Paused);
    assert!(said(&r).contains("the venue has a position of 0"), "{r:?}");
    assert_eq!(rig.venue.order_count(), 2);
    assert!(rig.runs.resume(&rig.app, &id).await.is_err());
}

#[tokio::test]
async fn stale_data_pauses_live_and_paper_waits() {
    let rig = Rig::new().await;
    let live = rig.live(|_| {}).await;
    let paper = rig.paper().await;
    rig.says("1");
    // bar 1 closed but the venue's newest is still bar 0 (the fake adds one forming bar)
    rig.venue.newest.store(rig.closed - H, SeqCst);
    let close = (rig.closed + 2 * H) * 1000;
    let r = rig.tick(&live, close + 60_000).await;
    assert_eq!(r.status, Running, "{r:?}");
    let r = rig.tick(&live, close + 121_000).await;
    assert_eq!(r.status, Paused);
    assert!(said(&r).contains("stale"), "{r:?}");
    let r = rig.tick(&paper, close + 121_000).await;
    assert_eq!((r.status, r.bars), (Running, 0));
    assert!(said(&r).contains("Waiting"), "{r:?}");
    let r = rig.bar(&paper, 3, "1").await;
    assert_eq!((r.bars, r.position, r.message), (1, 1.0, None));

    // Mac slept through a bar
    rig.runs.resume(&rig.app, &live).await.unwrap();
    let r = rig.bar(&live, 3, "1").await;
    assert_eq!(r.status, Paused);
    assert!(said(&r).contains("missed a bar"), "{r:?}");

    // an old or missing book is no price
    rig.runs.resume(&rig.app, &live).await.unwrap();
    rig.runs.get(&live).unwrap().saved().last_bar = rig.closed + 3 * H;
    rig.venue.book_down.store(true, SeqCst);
    let r = rig.bar(&live, 4, "1").await;
    assert_eq!(r.status, Paused);
    assert!(said(&r).contains("no order book"), "{r:?}");
    assert_eq!(rig.venue.order_count(), 0);
}

#[tokio::test]
async fn lock_restart_and_panic_end_live_runs_until_the_user_acts() {
    let mut rig = Rig::new().await;
    let id = rig.live(|_| {}).await;
    rig.bar(&id, 1, "1").await;
    rig.app.lock();
    let r = rig.bar(&id, 2, "2").await;
    assert_eq!(r.status, Paused);
    assert!(
        rig.runs.resume(&rig.app, &id).await.is_err(),
        "still locked"
    );
    rig.app.session_unlock(None).await.unwrap();
    rig.runs.resume(&rig.app, &id).await.unwrap();
    assert!(rig.runs.check_none_live().is_err(), "keeps its wallet");
    rig.runs.pause_live("Desk locked");
    assert!(rig.runs.check_none_live().is_ok());
    rig.app
        .exclusive()
        .await
        .expect("a paused run holds no signer");
    assert_eq!(rig.runs.running_live(), 0);

    rig.runs.resume(&rig.app, &id).await.unwrap();
    rig.restart();
    let r = rig.bar(&id, 3, "2").await;
    assert_eq!(r.status, Paused);
    assert!(said(&r).contains("Desk was closed"));

    assert_eq!(rig.runs.stop_live().await, 1, "paused ones too");
    let r = rig.runs.get(&id).unwrap().view();
    assert_eq!(r.status, Stopped);
    assert!(said(&r).contains("still open"));
    assert!(rig.runs.resume(&rig.app, &id).await.is_err());
    assert_eq!(rig.runs.stop_live().await, 0);
    assert_eq!(rig.venue.order_count(), 1);
}

/// Panic closes positions right after this: a strategy that is only thinking can't delay it.
#[tokio::test]
async fn panic_waits_only_for_an_order_in_flight() {
    let rig = Rig::new().await;
    let id = rig.live(|_| {}).await;
    let run = rig.runs.get(&id).unwrap();
    let _deciding = run.step.lock().await;
    let began = Instant::now();
    assert_eq!(rig.runs.stop_live().await, 1);
    assert!(began.elapsed() < Duration::from_secs(1));
    assert_eq!(run.view().status, Stopped);
}

#[test]
fn legs_never_pass_the_target_and_skip_dust() {
    let m = Market {
        lot: Some(0.1),
        min_size: Some(0.2),
        min_notional_usd: Some(50.0),
        ..desk_model::Market {
            id: "pacifica:SOL".into(),
            venue: VenueId::Pacifica,
            kind: MarketKind::Perp,
            symbol: "SOL".into(),
            name: "SOL-PERP".into(),
            decimals: 2,
            tick: 0.01,
            lot: None,
            min_size: None,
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
        }
    };
    let plan = |now, target| {
        let l = legs(now, target, 100.0, &m);
        let f = |l: &Leg| {
            (
                ((paper::signed(l.side, l.size)) * 10.0).round() / 10.0,
                l.reduce_only,
            )
        };
        l.iter().map(f).collect::<Vec<_>>()
    };
    assert_eq!(plan(0.0, 1.09), [(1.0, false)]);
    assert_eq!(plan(0.0, -1.09), [(-1.0, false)]);
    assert_eq!(plan(0.0, 0.4), [], "under the $50 minimum");
    assert_eq!(plan(1.0, 1.0), []);
    assert_eq!(plan(1.0, 0.0), [(-1.0, true)]);
    assert_eq!(plan(-1.0, 0.0), [(1.0, true)]);
    assert_eq!(
        plan(0.1, 0.0),
        [(-0.1, true)],
        "a full close always goes out"
    );
    assert_eq!(plan(1.0, 0.3), [(-0.7, true)]);
    assert_eq!(plan(1.0, 0.9), [], "under the minimum size");
    assert_eq!(plan(2.0, -1.0), [(-2.0, true), (-1.0, false)]);
    assert_eq!(plan(1000.0, 1000.6), [], "noise on a big position");
}
