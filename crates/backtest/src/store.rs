//! Strategy files and past runs, under the app's data dir:
//! - `strategies/<name>.py`
//! - `backtests/<run id>/` with `summary.json`, `result.json`, `spec.json`, `strategy.py`.
//!   Market data (`data/`) is deleted when the run ends; only the newest runs are kept.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::run::read_json;
use crate::{BacktestResult, BtError, Exit, RunSpec, RunStatus, RunSummary, data::DATA_DIR};

pub const KEEP_RUNS: usize = 50;
const MAX_NAME_LEN: usize = 64;
const MAX_STRATEGY_BYTES: usize = 1024 * 1024;
const SUMMARY: &str = "summary.json";

pub struct Store {
    strategies: PathBuf,
    runs: PathBuf,
}

impl Store {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            strategies: data_dir.join("strategies"),
            runs: data_dir.join("backtests"),
        }
    }

    /// First use only (no strategies folder yet): writes the starter strategies. A user who
    /// deletes them doesn't get them back.
    pub fn seed(&self, templates: &[(&str, &str)]) -> Result<(), String> {
        if self.strategies.exists() {
            return Ok(());
        }
        templates
            .iter()
            .try_for_each(|(name, code)| self.write_strategy(name, code))
    }

    /// Strategy names, sorted.
    pub fn strategies(&self) -> Vec<String> {
        let mut names: Vec<String> = list_dir(&self.strategies)
            .filter_map(|p| Some(p.file_name()?.to_str()?.strip_suffix(".py")?.to_owned()))
            .collect();
        names.sort();
        names
    }

    pub fn read_strategy(&self, name: &str) -> Result<String, String> {
        std::fs::read_to_string(self.strategy_path(name)?)
            .map_err(|e| format!("strategy {name}: {e}"))
    }

    pub fn write_strategy(&self, name: &str, code: &str) -> Result<(), String> {
        if code.len() > MAX_STRATEGY_BYTES {
            return Err("strategy file is over 1 MB".into());
        }
        let path = self.strategy_path(name)?;
        std::fs::create_dir_all(&self.strategies).map_err(|e| e.to_string())?;
        std::fs::write(path, code).map_err(|e| e.to_string())
    }

    pub fn delete_strategy(&self, name: &str) -> Result<(), String> {
        std::fs::remove_file(self.strategy_path(name)?).map_err(|e| e.to_string())
    }

    pub fn run_dir(&self, id: &str) -> PathBuf {
        self.runs.join(id)
    }

    /// Records the outcome, drops the market data and old runs.
    pub fn finish(&self, id: &str, spec: &RunSpec, exit: Exit) -> RunSummary {
        let summary = summarize(id, spec, exit);
        let dir = self.run_dir(id);
        let _ = std::fs::remove_dir_all(dir.join(DATA_DIR));
        let saved = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join(SUMMARY), serde_json::to_vec(&summary)?));
        if let Err(e) = saved {
            tracing::warn!(%e, id, "backtest summary not saved");
        }
        self.prune();
        summary
    }

    /// Past runs, newest first.
    pub fn runs(&self) -> Vec<RunSummary> {
        let mut runs: Vec<RunSummary> = list_dir(&self.runs)
            .filter_map(|dir| read_json(&dir.join(SUMMARY)).ok())
            .collect();
        runs.sort_by(|a, b| b.id.cmp(&a.id));
        runs
    }

    pub fn result(&self, id: &str) -> Result<BacktestResult, String> {
        if !is_run_id(id) {
            return Err("bad run id".into());
        }
        read_json(&self.run_dir(id).join("result.json"))
    }

    fn prune(&self) {
        let mut ids: Vec<PathBuf> = list_dir(&self.runs).collect();
        ids.sort();
        let extra = ids.len().saturating_sub(KEEP_RUNS);
        for dir in &ids[..extra] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// The strategy's file (it may not exist yet). Rejects names that would escape the folder.
    pub fn strategies_dir(&self) -> &Path {
        &self.strategies
    }

    pub fn strategy_path(&self, name: &str) -> Result<PathBuf, String> {
        if !is_strategy_name(name) {
            return Err("strategy names use letters, digits, - and _ (max 64)".into());
        }
        Ok(self.strategies.join(format!("{name}.py")))
    }
}

/// Sortable and unique within the process: zero-padded unix ms, then a counter.
pub fn new_run_id(now_ms: i64) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!(
        "{now_ms:013}-{:04}",
        NEXT.fetch_add(1, Ordering::Relaxed) % 10_000
    )
}

fn summarize(id: &str, spec: &RunSpec, exit: Exit) -> RunSummary {
    let (status, stats, error) = match exit {
        Exit::Done(r) => (RunStatus::Done, Some(r.stats), None),
        Exit::Failed(e) => (RunStatus::Failed, None, Some(e)),
        Exit::Cancelled => (RunStatus::Cancelled, None, None),
        Exit::TimedOut => (
            RunStatus::TimedOut,
            None,
            Some(BtError::msg("stopped: the run took too long")),
        ),
    };
    RunSummary {
        id: id.to_owned(),
        spec: spec.clone(),
        created_at: id
            .split('-')
            .next()
            .and_then(|ms| ms.parse().ok())
            .unwrap_or(0),
        status,
        stats,
        error,
    }
}

fn list_dir(dir: &Path) -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
}

fn is_strategy_name(name: &str) -> bool {
    (1..=MAX_NAME_LEN).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn is_run_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_digit() || c == '-')
}
