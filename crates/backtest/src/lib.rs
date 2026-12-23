//! Backtests run on the user's machine. One run:
//!
//! Entry point: [`Backtester::execute`].
//!
//! 1. `data::prepare` fetches candles + funding for every market from the venues (on demand,
//!    nothing cached) and writes a run folder: `spec.json`, `strategy.py`, `data/*.csv`.
//! 2. `run::run` spawns `python -I -m kimia_bt <run dir>` (the bundled runtime), streams its
//!    progress, enforces the timeout and Cancel, and reads `result.json` / `error.json`.
//! 3. `Store::finish` keeps the summary + result and deletes the market data.
//!
//! Contract with `kimia_bt` (Python, phase 3):
//! - stdout lines `{"progress": 0.0..1.0}` are progress; any other line is strategy output.
//! - success: `result.json` = [`BacktestResult`], exit 0.
//! - strategy error: `error.json` = [`BtError`], exit non-zero.

pub mod cohort;
pub mod data;
pub mod lsp;
pub mod run;
pub mod signal;
pub mod store;
#[cfg(test)]
mod tests;

use desk_model::Side;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

pub use data::Feed;
pub use run::{Exit, Runtime};
pub use store::Store;

/// What to run. Market ids are `"{venue}:{symbol}"`; the first one is the default traded market.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RunSpec {
    /// Strategy file name in the strategies folder, without `.py`.
    pub strategy: String,
    pub markets: Vec<String>,
    /// "1m" | "5m" | "15m" | "1h" | "4h" | "1d".
    pub interval: String,
    /// Unix seconds, inclusive.
    pub from: i64,
    pub to: i64,
    /// Starting equity, USD.
    pub capital: f64,
    /// Added to every fill's price, against the trader.
    pub slippage_bps: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum BacktestEvent {
    /// Market data: `done` of `total` series fetched.
    #[serde(rename_all = "camelCase")]
    Fetching {
        market: String,
        done: u32,
        total: u32,
    },
    /// A venue rate-limited the fetch; retrying after this long.
    #[serde(rename_all = "camelCase")]
    Waiting {
        retry_ms: u64,
    },
    Running {
        progress: f64,
    },
    /// A line the strategy printed.
    Log {
        line: String,
    },
    Done {
        summary: Box<RunSummary>,
    },
    /// Cohort runs: `done` of `total` child runs finished.
    Cohort {
        done: u32,
        total: u32,
    },
    #[serde(rename_all = "camelCase")]
    CohortDone {
        summary: Box<CohortSummary>,
    },
}

/// One strategy over many recorded launch pools (`/v1/cg/cohort`). Times are unix seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CohortSpec {
    pub strategy: String,
    pub dexes: Vec<String>,
    pub created_from: i64,
    pub created_to: i64,
    /// Each pool runs from its creation for this long.
    pub horizon_secs: i64,
    pub interval: String,
    pub capital: f64,
    pub slippage_bps: f64,
    pub max_pools: u32,
}

/// Rates and returns are fractions, like `BtStats`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct CohortSummary {
    pub id: String,
    pub done: u32,
    pub total: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hit_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub median_return: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_return: Option<f64>,
    /// Died: on the token's latest pool, no bar with volume in the window's last day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub died_pct: Option<f64>,
    /// Σ ceil(bars / 1000) over uncached ranges.
    pub est_credits: u32,
    pub child_run_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum RunStatus {
    Done,
    Failed,
    Cancelled,
    TimedOut,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct RunSummary {
    pub id: String,
    pub spec: RunSpec,
    /// Unix ms.
    pub created_at: i64,
    pub status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<BtStats>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<BtError>,
}

/// USD unless noted. Ratios are `None` when undefined (no losing trade, flat equity).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct BtStats {
    pub net_pnl: f64,
    /// Fraction: 0.12 = +12%.
    pub return_pct: f64,
    #[serde(default)]
    pub cagr: Option<f64>,
    /// Fraction of peak equity, positive.
    pub max_drawdown: f64,
    #[serde(default)]
    pub sharpe: Option<f64>,
    #[serde(default)]
    pub sortino: Option<f64>,
    #[serde(default)]
    pub win_rate: Option<f64>,
    #[serde(default)]
    pub profit_factor: Option<f64>,
    pub trades: u32,
    pub fees: f64,
    /// Positive = earned.
    pub funding: f64,
    /// Fraction of bars with a position open.
    pub exposure: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct BtTrade {
    pub market: String,
    pub side: Side,
    pub size: f64,
    /// Unix s.
    pub entry_time: i64,
    pub entry_price: f64,
    /// Absent while still open at the end of the run.
    #[serde(default)]
    pub exit_time: Option<i64>,
    #[serde(default)]
    pub exit_price: Option<f64>,
    /// Net of fees and funding.
    pub pnl: f64,
    pub fees: f64,
    pub funding: f64,
    #[serde(default)]
    pub liquidated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BtPoint {
    /// Unix s.
    pub time: i64,
    pub equity: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BacktestResult {
    pub stats: BtStats,
    pub trades: Vec<BtTrade>,
    pub equity: Vec<BtPoint>,
}

/// Where a run's table comes from: the engine's own output, the strategy (`kimia.table`), or
/// the market data the run read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum BtTableGroup {
    Run,
    Strategy,
    Input,
}

/// One CSV of a run. `file` (e.g. `output/trades.csv`) is what the table commands take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BtTable {
    pub file: String,
    pub name: String,
    pub group: BtTableGroup,
    /// Data rows (lines after the header).
    pub rows: u64,
    pub bytes: u64,
}

/// A table's CSV text, cut at a line end when the file is bigger than the preview cap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BtTableText {
    pub csv: String,
    pub truncated: bool,
}

/// Why a run produced no result. `line` points into the strategy file when known.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct BtError {
    pub message: String,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub trace: String,
}

impl BtError {
    pub fn msg(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            line: None,
            trace: String::new(),
        }
    }
}

/// Progress sink for one run.
pub type OnEvent<'a> = &'a (dyn Fn(BacktestEvent) + Sync);

/// One run's inputs. `feeds` hold the venue + market for each of `spec.markets`, in order.
pub struct Job<'a> {
    pub id: &'a str,
    pub spec: &'a RunSpec,
    pub feeds: &'a [Feed<'a>],
    /// Flips to true on Cancel.
    pub cancel: watch::Receiver<bool>,
    pub on: OnEvent<'a>,
}

pub struct Backtester {
    pub store: Store,
    pub runtime: Runtime,
}

impl Backtester {
    /// One whole run: prepare → spawn → keep the outcome. Always ends with a `Done` event.
    pub async fn execute(&self, job: Job<'_>) -> RunSummary {
        let dir = self.store.run_dir(job.id);
        let exit = match self.prepare(&job, &dir).await {
            Ok(()) => run::run(&self.runtime, &dir, &job).await,
            Err(e) => Exit::Failed(e),
        };
        let summary = self.store.finish(job.id, job.spec, exit);
        (job.on)(BacktestEvent::Done {
            summary: Box::new(summary.clone()),
        });
        summary
    }

    async fn prepare(&self, job: &Job<'_>, dir: &std::path::Path) -> Result<(), BtError> {
        let code = self
            .store
            .read_strategy(&job.spec.strategy)
            .map_err(BtError::msg)?;
        data::prepare(dir, job, &code).await
    }
}
