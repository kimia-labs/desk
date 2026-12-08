//! Strategy files and past runs, under the app's data dir:
//! - `strategies/<name>.py`
//! - `backtests/<run id>/` with `summary.json`, `result.json`, `spec.json`, `strategy.py`, and
//!   the CSV tables: `output/` (every trade, per-bar equity), `tables/` (the strategy's own) and
//!   `data/` (the market data it read; kept for the newest runs only). Only the newest runs are kept.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::run::read_json;
use crate::{
    BacktestResult, BtError, BtTable, BtTableGroup, BtTableText, Exit, RunSpec, RunStatus,
    RunSummary, data::DATA_DIR,
};

pub const KEEP_RUNS: usize = 50;
/// Runs whose market data stays for the Data tab (it can be tens of MB per run).
pub const KEEP_DATA_RUNS: usize = 5;
/// Most CSV text sent to the Data tab per table; the whole file opens in a spreadsheet.
pub const TABLE_PREVIEW_BYTES: usize = 2 * 1024 * 1024;
const TABLE_DIRS: [(&str, BtTableGroup); 3] = [
    ("output", BtTableGroup::Run),
    ("tables", BtTableGroup::Strategy),
    (DATA_DIR, BtTableGroup::Input),
];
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

    /// Records the outcome, drops old runs (and the market data of all but the newest few).
    pub fn finish(&self, id: &str, spec: &RunSpec, exit: Exit) -> RunSummary {
        let summary = summarize(id, spec, exit);
        let dir = self.run_dir(id);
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
        let no_data = ids.len().saturating_sub(KEEP_DATA_RUNS).max(extra);
        for dir in &ids[extra..no_data] {
            let _ = std::fs::remove_dir_all(dir.join(DATA_DIR));
        }
    }

    /// The run's CSV tables: engine output, then the strategy's, then the market data.
    pub fn tables(&self, id: &str) -> Result<Vec<BtTable>, String> {
        let dir = self.checked_run_dir(id)?;
        let mut out = Vec::new();
        for (sub, group) in TABLE_DIRS {
            let mut files: Vec<PathBuf> = list_dir(&dir.join(sub))
                .filter(|p| p.extension().is_some_and(|e| e == "csv"))
                .collect();
            files.sort();
            for path in files {
                let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                let rows = bytes
                    .iter()
                    .filter(|&&b| b == b'\n')
                    .count()
                    .saturating_sub(1);
                out.push(BtTable {
                    file: format!("{sub}/{file_name}"),
                    name: table_name(group, file_name),
                    group,
                    rows: rows as u64,
                    bytes: bytes.len() as u64,
                });
            }
        }
        Ok(out)
    }

    /// A table's CSV, up to [`TABLE_PREVIEW_BYTES`] (cut after the last whole line).
    pub fn table_text(&self, id: &str, file: &str) -> Result<BtTableText, String> {
        let path = self.table_path(id, file)?;
        let mut buf = Vec::new();
        std::fs::File::open(&path)
            .and_then(|f| f.take(TABLE_PREVIEW_BYTES as u64 + 1).read_to_end(&mut buf))
            .map_err(|e| format!("{file}: {e}"))?;
        let truncated = buf.len() > TABLE_PREVIEW_BYTES;
        if truncated {
            let end = buf[..TABLE_PREVIEW_BYTES]
                .iter()
                .rposition(|&b| b == b'\n')
                .map_or(0, |i| i + 1);
            buf.truncate(end);
        }
        Ok(BtTableText {
            csv: String::from_utf8_lossy(&buf).into_owned(),
            truncated,
        })
    }

    /// A table file of the run; `file` must be one [`Store::tables`] lists (no other paths).
    pub fn table_path(&self, id: &str, file: &str) -> Result<PathBuf, String> {
        let dir = self.checked_run_dir(id)?;
        let ok = file.split_once('/').is_some_and(|(sub, name)| {
            TABLE_DIRS.iter().any(|(d, _)| *d == sub)
                && name.ends_with(".csv")
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
                && !name.starts_with('.')
        });
        if !ok {
            return Err(format!("not a table of this run: {file}"));
        }
        let path = dir.join(file);
        if !path.is_file() {
            return Err(format!(
                "{file} is gone (older runs keep only their results)"
            ));
        }
        Ok(path)
    }

    /// The run's folder (for "Show in Finder").
    pub fn checked_run_dir(&self, id: &str) -> Result<PathBuf, String> {
        if !is_run_id(id) {
            return Err("bad run id".into());
        }
        let dir = self.run_dir(id);
        if !dir.is_dir() {
            return Err("this run is gone".into());
        }
        Ok(dir)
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

/// "Trades", "Equity", the strategy's own name, or "pacifica:BTC candles" / "… funding".
fn table_name(group: BtTableGroup, file_name: &str) -> String {
    let stem = file_name.trim_end_matches(".csv");
    match group {
        BtTableGroup::Run => {
            let mut c = stem.chars();
            c.next()
                .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        }
        BtTableGroup::Strategy => stem.to_owned(),
        BtTableGroup::Input => match stem.strip_suffix(".funding") {
            Some(m) => format!("{} funding", m.replacen('-', ":", 1)),
            None => format!("{} candles", stem.replacen('-', ":", 1)),
        },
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
