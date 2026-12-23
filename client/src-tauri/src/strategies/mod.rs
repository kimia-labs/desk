//! Strategies on live candles: paper first, then live.
//!
//! Once per closed bar the stored bars are replayed through the strategy in the sandbox
//! (`desk_backtest::signal`), which only says what position it wants. Rust checks that answer
//! and moves the position there with market orders: simulated in paper, real in live.
//!
//! Safety rules (live):
//! - A bar is marked as decided and saved before anything is sent, so a crash, restart or
//!   repeated candle can't act on it twice. It can only skip it.
//! - Before orders the venue's position must be the one this strategy left. Anything else (a stop
//!   that fired, a manual trade) pauses it.
//! - An order's id is saved before it is sent. An order without a confirmed end pauses the
//!   strategy, and Resume settles that order first.
//! - Every problem pauses, and only the user resumes. A limit stops it for good.

pub mod live;
pub mod paper;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use desk_backtest::signal::{self, Decide, History};
use desk_backtest::store::new_run_id;
use desk_backtest::{RunSpec, RunStatus};
use desk_engine::algo::plan::child_id;
use desk_model::candles::interval_secs;
use desk_model::{
    Candle, Costs, Error, FundingRate, Market, MarketKind, OrderResult, OrderSide, OrderStatus,
    Result, Signer, VenueId,
};
use desk_signer::TouchIdMode;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::app::{App, unix_ms};
use crate::backtests::{Backtests, resolve};
use crate::guard::day_start;
use crate::order_log::OrderFrom;
use live::{Exposure, HOUR_MS, Leg, Live, Sent, StrategyLimits, daily_loss, legs, over_limit};
use paper::{Ledger, MarketData, mid, take};

const DIR: &str = "strategy-runs";
const TICK: Duration = Duration::from_secs(1);
/// History before the start, so averages are warm on the first bar.
const WARMUP_BARS: i64 = 2_000;
/// shortcut: every bar replays the whole history, so a run ends at this many bars (a month of
/// 1m bars); keep the process alive between bars if users run 1m strategies for longer.
const MAX_BARS: usize = 45_000;
/// shortcut: venues finish a candle a moment after its close, and Pacifica's client fills a bar
/// it hasn't got yet with a flat one; read the bar from the trade stream if 5 s proves short.
const SETTLE_SECS: i64 = 5;
/// A bar must be decided this soon after its close; later its price is gone.
const LATE_SECS: i64 = 120;
const DECIDE_TIMEOUT: Duration = Duration::from_secs(45);
const MARK_EVERY_MS: i64 = 15_000;
/// Live: a book older than this isn't a price.
const BOOK_MAX_AGE_MS: i64 = 60_000;
const MAX_ACTIVE: usize = 5;
const KEEP_STOPPED: usize = 20;
const KEEP_FILLS: usize = 50;
/// Paper before live: enough closes to see candles, sandbox and signals work, and one whole
/// trade, so both an entry and an exit were seen.
const MIN_PAPER_BARS: u32 = 20;
const MIN_PAPER_TRADES: u32 = 1;
/// The engine's fallback when a venue publishes no costs (`rundir.FALLBACK_COSTS`).
const FALLBACK_COSTS: Costs = Costs {
    taker_fee: 0.0004,
    maker_fee: 0.00015,
    maint_margin: 0.01,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum StrategyMode {
    Paper,
    Live,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum StrategyStatus {
    Running,
    /// Waiting for the user; `message` says why.
    Paused,
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StrategyFill {
    /// Unix ms.
    pub at: i64,
    pub side: OrderSide,
    pub size: f64,
    pub price: f64,
    pub fee: f64,
    /// Closed by this fill, before fees. USD.
    pub pnl: f64,
}

/// A paper or live run, as the UI shows it. USD and base units.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields)]
pub struct StrategyRun {
    pub id: String,
    pub mode: StrategyMode,
    pub status: StrategyStatus,
    /// Why it paused or stopped, or what it is waiting for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub backtest_id: String,
    pub spec: RunSpec,
    /// Unix ms.
    pub started_at: i64,
    /// Bars decided so far.
    pub bars: u32,
    /// Open time (unix s) of the last decided bar.
    pub last_bar: i64,
    /// Signed position the strategy last asked for.
    pub target: f64,
    /// Signed.
    pub position: f64,
    pub avg_price: f64,
    /// Last seen middle price.
    pub price: f64,
    pub equity: f64,
    pub pnl: f64,
    /// Since 00:00 UTC.
    pub day_pnl: f64,
    pub fees: f64,
    pub funding: f64,
    pub closed_trades: u32,
    /// Newest first.
    pub fills: Vec<StrategyFill>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limits: Option<StrategyLimits>,
    /// Paper: what is missing before it can go live; absent = ready.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_needs: Option<String>,
}

/// An order whose end isn't known yet. On disk before the order is sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Pending {
    client_id: String,
    leg: Leg,
}

/// `state.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Saved {
    id: String,
    mode: StrategyMode,
    status: StrategyStatus,
    message: Option<String>,
    backtest_id: String,
    spec: RunSpec,
    /// In spec order, as they were at the start; the first is traded.
    markets: Vec<Market>,
    started_at: i64,
    /// Bars before this one (unix s) only warm the strategy up.
    live_from: i64,
    last_bar: i64,
    bars: u32,
    target: f64,
    ledger: Ledger,
    price: f64,
    /// `day_start` the day PnL counts from, and the equity then.
    day: i64,
    day_equity: f64,
    /// Funding settled up to here (unix ms) is booked.
    funded_to: i64,
    fills: Vec<StrategyFill>,
    limits: Option<StrategyLimits>,
    /// Live: the wallet it trades with.
    owner: Option<String>,
    pending: Option<Pending>,
    orders: u32,
    /// Unix ms of the last hour's orders.
    order_times: Vec<i64>,
    /// Desk set a stop on the venue for the open position.
    #[serde(default)]
    has_stop: bool,
}

impl Saved {
    fn market(&self) -> &Market {
        &self.markets[0]
    }

    fn costs(&self) -> Costs {
        self.market().costs.unwrap_or(FALLBACK_COSTS)
    }

    fn equity(&self) -> f64 {
        self.ledger.equity(self.spec.capital, self.price)
    }

    fn day_pnl(&self) -> f64 {
        self.equity() - self.day_equity
    }

    /// New price; a new UTC day starts counting from the equity before it.
    fn mark(&mut self, price: f64, now_ms: i64) {
        let day = day_start(now_ms);
        if day != self.day {
            (self.day, self.day_equity) = (day, self.equity());
        }
        self.price = price;
    }

    fn book(&mut self, side: OrderSide, size: f64, price: f64, now_ms: i64) {
        let fee = size * price * self.costs().taker_fee;
        let lot = self.market().lot.unwrap_or(self.market().tick);
        let pnl = self.ledger.fill(side, size, price, fee, lot);
        self.fills.insert(
            0,
            StrategyFill {
                at: now_ms,
                side,
                size,
                price,
                fee,
                pnl,
            },
        );
        self.fills.truncate(KEEP_FILLS);
    }

    /// What a run that ends or pauses leaves behind.
    fn left_open(&self) -> &'static str {
        match (self.mode, self.ledger.position != 0.0, self.has_stop) {
            (StrategyMode::Paper, ..) | (_, false, _) => "",
            (_, _, true) => " Its position is still open.",
            _ => " Its position is still open and Desk set no stop for it on the venue.",
        }
    }

    fn live_needs(&self) -> Option<String> {
        if self.mode == StrategyMode::Live {
            return None;
        }
        if self.status == StrategyStatus::Paused {
            return Some("this paper run hit a problem".into());
        }
        let bars = MIN_PAPER_BARS.saturating_sub(self.bars);
        let trades = MIN_PAPER_TRADES.saturating_sub(self.ledger.closed_trades);
        match (bars, trades) {
            (0, 0) => None,
            (0, _) => Some("needs 1 finished paper trade".into()),
            (b, 0) => Some(format!("needs {b} more paper bars")),
            (b, _) => Some(format!("needs {b} more paper bars and 1 finished trade")),
        }
    }

    fn view(&self) -> StrategyRun {
        StrategyRun {
            id: self.id.clone(),
            mode: self.mode,
            status: self.status,
            message: self.message.clone(),
            backtest_id: self.backtest_id.clone(),
            spec: self.spec.clone(),
            started_at: self.started_at,
            bars: self.bars,
            last_bar: self.last_bar,
            target: self.target,
            position: self.ledger.position,
            avg_price: self.ledger.avg_price,
            price: self.price,
            equity: self.equity(),
            pnl: self.equity() - self.spec.capital,
            day_pnl: self.day_pnl(),
            fees: self.ledger.fees,
            funding: self.ledger.funding,
            closed_trades: self.ledger.closed_trades,
            fills: self.fills.clone(),
            limits: self.limits.clone(),
            live_needs: self.live_needs(),
        }
    }
}

/// One market's stored history: closed bars and settled funding, only ever appended to.
#[derive(Default)]
struct Series {
    bars: Vec<Candle>,
    funding: Vec<FundingRate>,
}

struct Run {
    dir: PathBuf,
    code: String,
    data: Vec<MarketData>,
    saved: Mutex<Saved>,
    series: tokio::sync::Mutex<Vec<Series>>,
    /// Only while a live run runs. A paper run never has one.
    live: Mutex<Option<Arc<Live>>>,
    /// Unix ms of the last good price.
    marked: Mutex<i64>,
    /// One step at a time; `stop` waits on it for an order in flight.
    step: tokio::sync::Mutex<()>,
}

impl Run {
    fn saved(&self) -> MutexGuard<'_, Saved> {
        lock(&self.saved)
    }

    fn view(&self) -> StrategyRun {
        self.saved().view()
    }

    fn is(&self, mode: StrategyMode, status: StrategyStatus) -> bool {
        let s = self.saved();
        s.mode == mode && s.status == status
    }

    /// Changes the state and puts it on disk. Live callers must not send if this fails.
    fn change<T>(&self, f: impl FnOnce(&mut Saved) -> T) -> std::result::Result<T, String> {
        let mut s = self.saved();
        let out = f(&mut s);
        save(&self.dir, &s).map_err(|e| format!("its state can't be saved: {e}"))?;
        Ok(out)
    }

    /// Running → paused or stopped. False if it wasn't running.
    fn end(&self, to: StrategyStatus, why: &str) -> bool {
        let ended = self.change(|s| {
            let was_running = s.status == StrategyStatus::Running;
            if was_running {
                s.status = to;
                s.message = Some(why.to_owned());
            }
            was_running
        });
        let ended = ended.unwrap_or_else(|e| {
            tracing::warn!(%e, "strategy state");
            true // changed in memory; a restart pauses live runs anyway
        });
        if ended {
            *lock(&self.live) = None;
        }
        ended
    }
}

pub struct Strategies {
    dir: PathBuf,
    python: PathBuf,
    /// Folders the strategy process can't read: wallet files live there.
    private: Vec<PathBuf>,
    runs: Mutex<HashMap<String, Arc<Run>>>,
    /// Tells the user (macOS notification, Telegram).
    alert: Box<dyn Fn(String) + Send + Sync>,
    /// One Python at a time: they'd all start on the same minute.
    python_slot: tokio::sync::Mutex<()>,
    /// One start or resume at a time, so two can't claim one market.
    starting: tokio::sync::Mutex<()>,
    /// Held while a live run runs: a sleeping Mac misses its bars.
    awake: crate::awake::Awake,
}

impl Strategies {
    pub fn new(
        data_dir: &Path,
        python: PathBuf,
        alert: impl Fn(String) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            dir: data_dir.join(DIR),
            python,
            private: [
                Some(data_dir.to_path_buf()),
                std::env::var_os("HOME").map(PathBuf::from),
            ]
            .into_iter()
            .flatten()
            .collect(),
            runs: Mutex::default(),
            alert: Box::new(alert),
            python_slot: tokio::sync::Mutex::default(),
            starting: tokio::sync::Mutex::default(),
            awake: Default::default(),
        })
    }

    /// Loads saved runs and starts the clock. Paper goes on by itself; live comes back paused.
    pub fn start(self: &Arc<Self>, app: &App) {
        self.restore(app);
        let this = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tick.tick().await;
                this.awake.set(this.running_live() > 0);
                for run in this.all() {
                    if run.saved().status == StrategyStatus::Running {
                        let this = this.clone();
                        tokio::spawn(async move { this.step(&run, unix_ms()).await });
                    }
                }
            }
        });
    }

    fn restore(&self, app: &App) {
        for entry in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            match load(&entry.path(), app) {
                Ok(run) => {
                    run.end_if_live("Desk was closed. Its position, if any, stayed open.");
                    let id = run.saved().id.clone();
                    lock(&self.runs).insert(id, Arc::new(run));
                }
                Err(e) => tracing::warn!(%e, path = ?entry.path(), "strategy run not loaded"),
            }
        }
    }

    fn all(&self) -> Vec<Arc<Run>> {
        lock(&self.runs).values().cloned().collect()
    }

    fn get(&self, id: &str) -> Result<Arc<Run>> {
        lock(&self.runs)
            .get(id)
            .cloned()
            .ok_or_else(|| refuse("no such strategy run"))
    }

    /// Newest first.
    pub fn list(&self) -> Vec<StrategyRun> {
        let mut out: Vec<_> = self.all().iter().map(|r| r.view()).collect();
        out.sort_by(|a, b| b.id.cmp(&a.id));
        out
    }

    pub fn running_live(&self) -> usize {
        (self.all().iter())
            .filter(|r| r.is(StrategyMode::Live, StrategyStatus::Running))
            .count()
    }

    // ---------- start, resume, stop ----------

    /// Runs a finished backtest's own copy of the strategy on live candles, with a simulated
    /// account.
    pub async fn paper(
        &self,
        app: &App,
        bts: &Backtests,
        backtest_id: &str,
    ) -> Result<StrategyRun> {
        let _one = self.starting.lock().await;
        let dir = (bts.store().checked_run_dir(backtest_id)).map_err(refuse)?;
        let summary = (bts.store().runs().into_iter())
            .find(|r| r.id == backtest_id && r.status == RunStatus::Done)
            .ok_or_else(|| refuse("only a finished backtest can be paper traded"))?;
        let code = std::fs::read_to_string(dir.join("strategy.py"))
            .map_err(|e| refuse(format!("the backtest's strategy file is gone: {e}")))?;
        let markets: Vec<Market> = (resolve(app, &summary.spec.markets).await?.into_iter())
            .map(|(_, m)| m)
            .collect();
        let run = self.create(app, backtest_id, summary.spec, code, markets, None)?;
        self.warm_up(run).await
    }

    /// Starts a live run of the same file, market, interval and capital as a paper run.
    pub async fn go_live(
        &self,
        app: &Arc<App>,
        paper_id: &str,
        limits: StrategyLimits,
    ) -> Result<StrategyRun> {
        let _one = self.starting.lock().await;
        let paper = self.get(paper_id)?;
        let s = paper.saved().clone();
        if s.mode != StrategyMode::Paper {
            return Err(refuse("start from a paper run"));
        }
        if let Some(needs) = s.live_needs() {
            return Err(refuse(format!("not ready for live: {needs}")));
        }
        let markets: Vec<Market> = (resolve(app, &s.spec.markets).await?.into_iter())
            .map(|(_, m)| m)
            .collect();
        let market = &markets[0];
        limits.check(market).map_err(refuse)?;
        if market.isolated_only {
            return Err(refuse(
                "this market is isolated margin only: Desk can't trade it",
            ));
        }
        let taken = self.all().iter().any(|r| {
            let s = r.saved();
            s.mode == StrategyMode::Live
                && s.status != StrategyStatus::Stopped
                && s.market().id == market.id
        });
        if taken {
            return Err(refuse("another live strategy already trades this market"));
        }
        app.check_open()?;
        let live = connect(app, market.venue).await?;
        let (account, position) = live.account(&market.symbol).await?;
        if position != 0.0 {
            return Err(refuse(format!(
                "close your {} position first: the strategy must own the whole position",
                market.name
            )));
        }
        if limits.max_position_usd > account.equity_usd * f64::from(limits.leverage) {
            return Err(refuse(format!(
                "max position needs more than {}x leverage on ${:.0} equity",
                limits.leverage, account.equity_usd
            )));
        }
        let owner = live.owner.to_string();
        let run = self.create(
            app,
            &s.backtest_id,
            s.spec,
            paper.code.clone(),
            markets,
            Some((limits, owner)),
        )?;
        *lock(&run.live) = Some(Arc::new(live));
        self.warm_up(run).await
    }

    /// A paused run goes on with the next bar. Live needs an unlocked session, and first settles
    /// an unconfirmed order and checks the venue's position.
    pub async fn resume(&self, app: &Arc<App>, id: &str) -> Result<StrategyRun> {
        let _one = self.starting.lock().await;
        let run = self.get(id)?;
        let _step = run.step.lock().await;
        let s = run.saved().clone();
        if s.status != StrategyStatus::Paused {
            return Err(refuse("only a paused strategy can resume"));
        }
        if s.mode == StrategyMode::Live {
            app.check_open()?;
            let live = connect(app, s.market().venue).await?;
            if s.owner.as_deref() != Some(&live.owner.to_string()) {
                return Err(refuse("it was started with another wallet"));
            }
            if let Some(p) = &s.pending {
                match live.settle(&p.client_id, None).await {
                    Sent::Done(r) => run.settled(&r, p.leg, unix_ms()),
                    Sent::Refused(_) => run.change(|s| s.pending = None),
                    Sent::Unconfirmed => {
                        return Err(refuse(
                            "its last order still isn't confirmed. Check the venue, then try again",
                        ));
                    }
                }
                .map_err(refuse)?;
            }
            let (_, position) = live.account(&s.market().symbol).await?;
            let own = run.saved().ledger.position;
            if !same(position, own, s.market()) {
                return Err(refuse(format!(
                    "{}. Stop it and start again from the paper run",
                    drifted(position, own)
                )));
            }
            *lock(&run.live) = Some(Arc::new(live));
        }
        *lock(&run.marked) = unix_ms();
        run.change(|s| {
            // bars missed while paused are history, not decisions to catch up on
            s.last_bar = s.last_bar.max(last_closed(unix_ms(), step_secs(&s.spec)));
            s.status = StrategyStatus::Running;
            s.message = None;
        })
        .map_err(refuse)?;
        Ok(run.view())
    }

    /// Ends the run. Its position stays open; an order already on its way still finishes.
    pub async fn stop(&self, id: &str) -> Result<StrategyRun> {
        let run = self.get(id)?;
        if run.saved().status == StrategyStatus::Stopped {
            return Ok(run.view());
        }
        stop_now(&run);
        self.finish(&run).await
    }

    /// Waits for an order in flight, then says how the stopped run was left.
    async fn finish(&self, run: &Run) -> Result<StrategyRun> {
        // `send` marks an order pending under the lock `stop_now` took: none now, none later.
        // A strategy that is only deciding must not hold up a panic.
        if run.saved().pending.is_some() {
            let _ = tokio::time::timeout(Duration::from_secs(5), run.step.lock()).await;
        }
        let s = run.saved().clone();
        let mut said = "Stopped.".to_owned();
        if s.pending.is_some() {
            said += " Its last order isn't confirmed: check your positions.";
        }
        said += s.left_open();
        run.change(|s| s.message = Some(said)).map_err(refuse)?;
        Ok(run.view())
    }

    /// Panic: every live run, running or paused. Returns how many.
    pub async fn stop_live(&self) -> usize {
        let live: Vec<_> = (self.all().into_iter())
            .filter(|r| {
                let s = r.saved();
                s.mode == StrategyMode::Live && s.status != StrategyStatus::Stopped
            })
            .collect();
        // all of them first: waiting for one must not leave another trading
        live.iter().for_each(|r| stop_now(r));
        for r in &live {
            let _ = self.finish(r).await;
        }
        live.len()
    }

    /// A live run trades with the wallet in use, so that can't change (nor Desk update) under it.
    pub fn check_none_live(&self) -> Result<()> {
        match self.running_live() {
            0 => Ok(()),
            n => Err(Error::Rejected {
                code: "algos_running".into(),
                message: format!("{n} live strategies trade with this wallet. Stop them first"),
            }),
        }
    }

    /// Keys left memory (lock, sleep, idle) or Desk is quitting.
    pub fn pause_live(&self, why: &str) {
        for run in self.all() {
            if run.end_if_live(why) {
                self.tell(&run, why);
            }
        }
    }

    fn create(
        &self,
        app: &App,
        backtest_id: &str,
        spec: RunSpec,
        code: String,
        markets: Vec<Market>,
        live: Option<(StrategyLimits, String)>,
    ) -> Result<Arc<Run>> {
        if let Some(m) = (markets.iter())
            .find(|m| !can_run(m.venue) || m.kind != MarketKind::Perp || m.lot.is_none())
        {
            return Err(refuse(format!(
                "{}: paper and live run on Pacifica and Phoenix perps only",
                m.name
            )));
        }
        let active = (self.all().iter())
            .filter(|r| r.saved().status != StrategyStatus::Stopped)
            .count();
        if active >= MAX_ACTIVE {
            return Err(refuse(format!(
                "at most {MAX_ACTIVE} strategies at once: stop one first"
            )));
        }
        self.prune();
        let now = unix_ms();
        let step = step_secs(&spec);
        let closed = last_closed(now, step);
        let (limits, owner) = live.unzip();
        let id = new_run_id(now);
        let run = Run {
            dir: self.dir.join(&id),
            data: feeds(app, &markets)?,
            saved: Mutex::new(Saved {
                id: id.clone(),
                mode: match limits {
                    Some(_) => StrategyMode::Live,
                    None => StrategyMode::Paper,
                },
                // not running until `warm_up` has its history
                status: StrategyStatus::Paused,
                message: None,
                backtest_id: backtest_id.to_owned(),
                markets,
                started_at: now,
                live_from: closed + step,
                last_bar: closed,
                bars: 0,
                target: 0.0,
                ledger: Ledger::default(),
                price: 0.0,
                day: day_start(now),
                day_equity: spec.capital,
                spec,
                funded_to: now,
                fills: vec![],
                limits,
                owner,
                pending: None,
                orders: 0,
                order_times: vec![],
                has_stop: false,
            }),
            code,
            series: tokio::sync::Mutex::default(),
            live: Mutex::default(),
            marked: Mutex::new(now),
            step: tokio::sync::Mutex::default(),
        };
        std::fs::create_dir_all(&run.dir)
            .and_then(|()| std::fs::write(run.dir.join("strategy.py"), &run.code))
            .map_err(|e| Error::Other(format!("strategy run not saved: {e}")))?;
        Ok(Arc::new(run))
    }

    /// Fetches the history, then lets the run go. Nothing is kept if that fails.
    async fn warm_up(&self, run: Arc<Run>) -> Result<StrategyRun> {
        let fetched = async {
            let (from, closed, step) = {
                let s = run.saved();
                let step = step_secs(&s.spec);
                (s.last_bar - WARMUP_BARS * step, s.last_bar, step)
            };
            run.fetch(from, closed, closed + step).await?;
            let last = run.series.lock().await[0].bars.last().cloned();
            let price = last.ok_or("no candles for this market")?.close;
            run.change(|s| {
                s.price = price;
                s.status = StrategyStatus::Running;
            })
        }
        .await;
        if let Err(e) = fetched {
            let _ = std::fs::remove_dir_all(&run.dir);
            return Err(refuse(format!("not started: {e}")));
        }
        let view = run.view();
        lock(&self.runs).insert(view.id.clone(), run);
        Ok(view)
    }

    /// Drops the oldest stopped runs.
    fn prune(&self) {
        let stopped = (self.list().into_iter()).filter(|r| r.status == StrategyStatus::Stopped);
        for r in stopped.skip(KEEP_STOPPED) {
            if let Some(run) = lock(&self.runs).remove(&r.id) {
                let _ = std::fs::remove_dir_all(&run.dir);
            }
        }
    }

    // ---------- the clock ----------

    /// Called every second; does something when a bar closed or the price is due.
    async fn step(&self, run: &Arc<Run>, now_ms: i64) {
        let Ok(_one) = run.step.try_lock() else {
            return;
        };
        if let Err((to, why)) = self.advance(run, now_ms).await
            && run.end(to, &why)
        {
            self.tell(run, &why);
        }
    }

    async fn advance(&self, run: &Run, now_ms: i64) -> std::result::Result<(), Halt> {
        let live = lock(&run.live).clone();
        let s = run.saved().clone();
        if s.status != StrategyStatus::Running {
            return Ok(());
        }
        if s.mode == StrategyMode::Live && live.as_ref().is_none_or(|l| l.signer.is_locked()) {
            return Err(pause("Desk is locked"));
        }
        let step = step_secs(&s.spec);
        let closed = last_closed(now_ms, step);
        let since_close = now_ms / 1000 - (closed + step);
        if closed <= s.last_bar || since_close < SETTLE_SECS {
            return self.mark(run, now_ms).await;
        }
        if live.is_some() && closed - s.last_bar > step {
            return Err(pause("it missed a bar (Mac asleep or Desk busy)"));
        }

        let began = Instant::now();
        let from = s.last_bar + step;
        let ready = run
            .fetch(from, closed, now_ms / 1000)
            .await
            .and_then(|has_bar| {
                has_bar
                    .then_some(())
                    .ok_or("the venue sent no new candle".into())
            });
        if let Err(e) = ready {
            if since_close < LATE_SECS {
                return Ok(());
            }
            if live.is_some() {
                return Err(pause(format!("market data is stale: {e}")));
            }
            // a paper run waits for the feed: nothing is at risk
            let waiting = Some(format!("Waiting for market data: {e}"));
            if s.message != waiting {
                run.change(|s| s.message = waiting).map_err(pause)?;
            }
            return Ok(());
        }

        let target = self.decide(run, &s).await.map_err(pause)?;
        let late = since_close + began.elapsed().as_secs() as i64 > LATE_SECS;
        if live.is_some() && late {
            return Err(pause("the strategy took too long to decide"));
        }
        // from here this bar is done, whatever happens next
        run.change(|s| {
            s.last_bar = closed;
            s.bars += 1;
            s.target = target;
            s.message = None;
        })
        .map_err(pause)?;
        run.charge_funding(closed + step).await;
        self.trade(run, live.as_deref(), target, now_ms).await
    }

    async fn decide(&self, run: &Run, s: &Saved) -> std::result::Result<f64, String> {
        let series = run.series.lock().await;
        if series[0].bars.len() > MAX_BARS {
            return Err(format!("it reached {MAX_BARS} bars: start a new run"));
        }
        let histories: Vec<History> = (s.markets.iter().zip(series.iter()))
            .map(|(market, x)| History {
                market,
                bars: &x.bars,
                funding: &x.funding,
            })
            .collect();
        let _slot = self.python_slot.lock().await;
        let signal = signal::decide(&Decide {
            python: &self.python,
            work: &run.dir.join("work"),
            private: &self.private,
            timeout: DECIDE_TIMEOUT,
            spec: &s.spec,
            code: &run.code,
            histories: &histories,
            live_from: s.live_from,
        })
        .await?;
        Ok(signal.target)
    }

    /// Moves the position to `target`.
    async fn trade(
        &self,
        run: &Run,
        live: Option<&Live>,
        target: f64,
        now_ms: i64,
    ) -> std::result::Result<(), Halt> {
        let book = run.data[0].book().await;
        let priced = book.ok().and_then(|b| Some((mid(&b)?, b)));
        let Some((price, book)) = priced else {
            if live.is_some() {
                return Err(pause("no order book to trade on"));
            }
            // paper: skip this bar, the next one catches up
            let why = Some("No order book for the last bar: it was skipped".to_owned());
            return run.change(|s| s.message = why).map_err(pause);
        };
        run.marked(price, now_ms);
        let s = run.saved().clone();
        let plan = legs(s.ledger.position, target, price, s.market());
        let Some(live) = live else {
            for leg in plan {
                if let Some((size, px)) = take(&book, leg.side, leg.size, s.spec.slippage_bps) {
                    run.change(|s| s.book(leg.side, size, px, now_ms))
                        .map_err(pause)?;
                }
            }
            return Ok(());
        };

        if (now_ms - book.updated_at).abs() > BOOK_MAX_AGE_MS {
            return Err(pause("the order book is stale"));
        }
        let m = s.market();
        let (account, position) = (live.account(&m.symbol).await)
            .map_err(|e| pause(format!("your {} position can't be read: {e}", m.name)))?;
        if !same(position, s.ledger.position, m) {
            return Err(pause(drifted(position, s.ledger.position)));
        }
        let limits = s.limits.clone().ok_or_else(|| pause("it has no limits"))?;
        for leg in plan {
            if !leg.reduce_only {
                self.may_open(run, live, &limits, leg, price, account.equity_usd, now_ms)?;
            }
            self.send(run, live, leg, &limits, now_ms).await?;
        }
        Ok(())
    }

    /// Every limit, from the state as it is now. Only opening orders are refused: a limit must
    /// never keep a position open.
    #[allow(clippy::too_many_arguments)]
    fn may_open(
        &self,
        run: &Run,
        live: &Live,
        limits: &StrategyLimits,
        leg: Leg,
        price: f64,
        venue_equity: f64,
        now_ms: i64,
    ) -> std::result::Result<(), Halt> {
        (live.check_open)().map_err(|e| stop(e.to_string()))?;
        let s = run.saved();
        let why = over_limit(
            limits,
            &Exposure {
                after: s.ledger.position + paper::signed(leg.side, leg.size),
                price,
                venue_equity,
                day_pnl: s.day_pnl(),
                order_times: &s.order_times,
                now_ms,
            },
        );
        why.map_or(Ok(()), |w| Err(stop(w)))
    }

    async fn send(
        &self,
        run: &Run,
        live: &Live,
        leg: Leg,
        limits: &StrategyLimits,
        now_ms: i64,
    ) -> std::result::Result<(), Halt> {
        if live.signer.is_locked() {
            return Err(pause("Desk is locked"));
        }
        // The last look at the status and the order's id reach the disk together, before the order.
        let sending = run
            .change(|s| {
                if s.status != StrategyStatus::Running || s.pending.is_some() {
                    return None;
                }
                let client_id = child_id(&s.id, s.orders);
                s.orders += 1;
                s.has_stop &= s.ledger.position != 0.0;
                s.order_times.retain(|t| *t > now_ms - HOUR_MS);
                s.order_times.push(now_ms);
                s.pending = Some(Pending {
                    client_id: client_id.clone(),
                    leg,
                });
                Some((client_id, s.market().clone()))
            })
            .map_err(pause)?;
        let Some((client_id, market)) = sending else {
            return Ok(()); // paused or stopped meanwhile
        };
        let sent = (live.send(&market.symbol, &client_id, leg, limits.leverage)).await;
        let result = match sent {
            Sent::Done(r) => r,
            Sent::Refused(why) => {
                run.change(|s| s.pending = None).map_err(pause)?;
                return Err(pause(format!("{} refused an order: {why}", market.name)));
            }
            Sent::Unconfirmed => {
                return Err(pause(
                    "an order isn't confirmed. Check your positions before you resume",
                ));
            }
        };
        run.settled(&result, leg, now_ms).map_err(pause)?;
        if result.status == OrderStatus::Rejected {
            let why = result.message.unwrap_or_default();
            return Err(pause(format!("{} refused an order: {why}", market.name)));
        }
        let (position, entry) = {
            let s = run.saved();
            (s.ledger.position, s.ledger.avg_price)
        };
        if leg.reduce_only && position != 0.0 && result.filled_size < leg.size * 0.999 {
            return Err(pause("a closing order only filled in part"));
        }
        if let Some(pct) = limits
            .stop_loss_pct
            .filter(|_| !leg.reduce_only && position != 0.0)
        {
            if live.signer.is_locked() {
                return Err(pause("Desk locked before the venue stop was set"));
            }
            let set = live.protect(&market, position, entry, pct).await;
            run.change(|s| s.has_stop = set.is_ok()).map_err(pause)?;
            set.map_err(|e| {
                pause(format!(
                    "the position is open but its venue stop failed: {e}"
                ))
            })?;
        }
        Ok(())
    }

    /// Between bars: price, day PnL, and the limits that don't need an order to be hit.
    async fn mark(&self, run: &Run, now_ms: i64) -> std::result::Result<(), Halt> {
        let last = *lock(&run.marked);
        if now_ms - last < MARK_EVERY_MS {
            return Ok(());
        }
        let book = run.data[0].book().await;
        let Some(price) = book.ok().as_ref().and_then(mid) else {
            let stale = now_ms - last > LATE_SECS * 1000;
            return match run.is(StrategyMode::Live, StrategyStatus::Running) && stale {
                true => Err(pause("market data is stale: no price for 2 minutes")),
                false => Ok(()),
            };
        };
        run.marked(price, now_ms);
        let s = run.saved().clone();
        if let Some(l) = &s.limits
            && s.day_pnl() <= -l.max_daily_loss_usd
        {
            return Err(stop(daily_loss(l, s.day_pnl())));
        }
        let owed = s.ledger.position.abs() * price * s.costs().maint_margin;
        if s.mode == StrategyMode::Paper && s.ledger.position != 0.0 && s.equity() <= owed {
            let side = if s.ledger.position > 0.0 {
                OrderSide::Sell
            } else {
                OrderSide::Buy
            };
            run.change(|s| s.book(side, s.ledger.position.abs(), price, now_ms))
                .map_err(pause)?;
            return Err(stop("the paper account was liquidated"));
        }
        Ok(())
    }

    fn tell(&self, run: &Run, why: &str) {
        let s = run.saved();
        let what = match s.mode {
            StrategyMode::Live => "Live strategy",
            StrategyMode::Paper => "Paper strategy",
        };
        let ended = match s.status {
            StrategyStatus::Stopped => "stopped",
            _ => "paused",
        };
        let open = s.left_open();
        (self.alert)(format!(
            "{what} {} on {} {ended}: {}.{open}",
            s.spec.strategy,
            s.market().name,
            why.trim_end_matches('.')
        ));
    }
}

impl Run {
    fn end_if_live(&self, why: &str) -> bool {
        self.saved().mode == StrategyMode::Live && self.end(StrategyStatus::Paused, why)
    }

    fn marked(&self, price: f64, now_ms: i64) {
        if self.saved().day == day_start(now_ms) {
            self.saved().mark(price, now_ms);
        } else if let Err(e) = self.change(|s| s.mark(price, now_ms)) {
            tracing::warn!(%e, "strategy day not saved");
        }
        *lock(&self.marked) = now_ms;
    }

    /// Books an order's fill and forgets it as pending, in one save.
    fn settled(&self, r: &OrderResult, leg: Leg, now_ms: i64) -> std::result::Result<(), String> {
        self.change(|s| {
            s.pending = None;
            // a venue that reports more than was asked is wrong; the next position check decides
            let filled = r.filled_size.clamp(0.0, leg.size);
            if filled > 0.0 {
                let price = (r.avg_price.filter(|p| p.is_finite() && *p > 0.0)).unwrap_or(s.price);
                s.book(leg.side, filled, price, now_ms);
            }
        })
    }

    /// Appends each market's closed bars in `[from, closed]` and new funding. True when every
    /// market has the bar `closed`. Bars already stored never change.
    async fn fetch(&self, from: i64, closed: i64, now: i64) -> std::result::Result<bool, String> {
        let interval = self.saved().spec.interval.clone();
        let mut series = self.series.lock().await;
        series.resize_with(self.data.len(), Series::default);
        for (i, (data, x)) in self.data.iter().zip(series.iter_mut()).enumerate() {
            let have = x.bars.last().map_or(i64::MIN, |b| b.time);
            if have < closed {
                let start = if x.bars.is_empty() { from } else { have + 1 };
                let got = (data.candles(&interval, start, now).await).map_err(|e| e.to_string())?;
                let new: Vec<Candle> = desk_model::candles::dedup(got)
                    .into_iter()
                    .filter(|c| c.time > have && c.time <= closed && is_sane(c))
                    .collect();
                append(&self.dir.join(format!("bars-{i}.jsonl")), &new)?;
                x.bars.extend(new);
            }
            let paid = (x.funding.last()).map_or(from * 1000 - 1, |f| f.time);
            let mut rates =
                (data.funding(paid + 1, now * 1000).await).map_err(|e| e.to_string())?;
            rates.retain(|f| f.time > paid && f.time <= now * 1000 && f.rate.is_finite());
            rates.sort_by_key(|f| f.time);
            append(&self.dir.join(format!("funding-{i}.jsonl")), &rates)?;
            x.funding.extend(rates);
        }
        let is_ready = |x: &Series| x.bars.last().is_some_and(|b| b.time == closed);
        Ok(series.iter().all(is_ready))
    }

    /// Funding settled since the last bar, on the position held through it.
    async fn charge_funding(&self, until: i64) {
        let series = self.series.lock().await;
        let mut s = self.saved();
        let (from, price) = (s.funded_to, s.price);
        for f in &series[0].funding {
            if f.time > from && f.time <= until * 1000 {
                s.ledger.fund(f.rate, price);
                s.funded_to = f.time;
            }
        }
    }
}

/// Why a run can't go on: the state it ends in, and what the user reads.
type Halt = (StrategyStatus, String);

fn pause(why: impl Into<String>) -> Halt {
    (StrategyStatus::Paused, why.into())
}

fn stop(why: impl Into<String>) -> Halt {
    (StrategyStatus::Stopped, why.into())
}

fn stop_now(run: &Run) {
    let stopped = run.change(|s| s.status = StrategyStatus::Stopped);
    if let Err(e) = stopped {
        tracing::warn!(%e, "strategy state");
    }
    *lock(&run.live) = None;
}

/// The venue side of a live run. Refused unless the wallet can sign without a prompt: nobody may
/// be there to touch the sensor when a bar closes.
async fn connect(app: &Arc<App>, venue: VenueId) -> Result<Live> {
    let signer = app.signer(app.trade_key(venue)?).await?;
    if app.keys().mode() == TouchIdMode::EveryTrade {
        return Err(refuse(
            "live strategies need session unlock: change Touch ID from every trade in Settings",
        ));
    }
    if signer.is_locked() {
        return Err(refuse("unlock Desk first"));
    }
    Ok(Live {
        venue: app.logged(app.venue(venue)?.clone(), OrderFrom::Strategy),
        owner: app.owner()?,
        signer: Arc::new(signer),
        check_open: {
            let app = app.clone();
            Box::new(move || app.check_open())
        },
    })
}

fn can_run(venue: VenueId) -> bool {
    matches!(venue, VenueId::Pacifica | VenueId::Phoenix)
}

fn feeds(app: &App, markets: &[Market]) -> Result<Vec<MarketData>> {
    (markets.iter())
        .map(|m| Ok(MarketData::new(app.venue(m.venue)?.clone(), &m.symbol)))
        .collect()
}

fn step_secs(spec: &RunSpec) -> i64 {
    interval_secs(&spec.interval).unwrap_or(60)
}

/// Open time of the newest closed bar.
fn last_closed(now_ms: i64, step: i64) -> i64 {
    (now_ms / 1000).div_euclid(step) * step - step
}

fn same(a: f64, b: f64, m: &Market) -> bool {
    (a - b).abs() < m.lot.unwrap_or(m.tick) / 2.0
}

fn drifted(venue: f64, own: f64) -> String {
    format!("the venue has a position of {venue}, the strategy left {own}")
}

fn is_sane(c: &Candle) -> bool {
    let prices = [c.open, c.high, c.low, c.close];
    prices.iter().all(|p| p.is_finite() && *p > 0.0)
        && c.volume.is_finite()
        && c.low <= c.open.min(c.close)
        && c.high >= c.open.max(c.close)
}

fn refuse(message: impl Into<String>) -> Error {
    Error::Rejected {
        code: "strategy".into(),
        message: message.into(),
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whole file or none: a crash mid-write keeps the previous state.
fn save(dir: &Path, s: &Saved) -> std::io::Result<()> {
    let tmp = dir.join("state.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec(s)?)?;
    f.sync_all()?;
    std::fs::rename(tmp, dir.join("state.json"))
}

fn append<T: Serialize>(path: &Path, items: &[T]) -> std::result::Result<(), String> {
    if items.is_empty() {
        return Ok(());
    }
    let mut out = Vec::new();
    for x in items {
        serde_json::to_writer(&mut out, x).map_err(|e| e.to_string())?;
        out.push(b'\n');
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut f| f.write_all(&out))
        .map_err(|e| format!("history not saved: {e}"))
}

/// The lines up to the first broken one (a crash mid-append); that tail is dropped from the
/// file too, so the next append starts clean.
fn read_lines<T: DeserializeOwned + Serialize>(path: &Path) -> std::result::Result<Vec<T>, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(vec![]);
    };
    let good: Vec<T> = (text.lines())
        .map_while(|l| serde_json::from_str(l).ok())
        .collect();
    if good.len() < text.lines().count() || !text.ends_with('\n') {
        std::fs::remove_file(path).map_err(|e| e.to_string())?;
        append(path, &good)?;
    }
    Ok(good)
}

fn load(dir: &Path, app: &App) -> std::result::Result<Run, String> {
    let raw = std::fs::read(dir.join("state.json")).map_err(|e| e.to_string())?;
    let saved: Saved = serde_json::from_slice(&raw).map_err(|e| e.to_string())?;
    if saved.markets.is_empty() {
        return Err("no market".into());
    }
    let series = (0..saved.markets.len())
        .map(|i| {
            Ok(Series {
                bars: read_lines(&dir.join(format!("bars-{i}.jsonl")))?,
                funding: read_lines(&dir.join(format!("funding-{i}.jsonl")))?,
            })
        })
        .collect::<std::result::Result<Vec<_>, String>>()?;
    Ok(Run {
        dir: dir.to_path_buf(),
        code: std::fs::read_to_string(dir.join("strategy.py")).map_err(|e| e.to_string())?,
        data: feeds(app, &saved.markets).map_err(|e| e.to_string())?,
        saved: Mutex::new(saved),
        series: tokio::sync::Mutex::new(series),
        live: Mutex::default(),
        marked: Mutex::new(unix_ms()),
        step: tokio::sync::Mutex::default(),
    })
}
