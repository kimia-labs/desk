//! Backtests in the app: resolves markets on the venues, runs `desk-backtest` in the
//! background, and lets the UI cancel. Strategy files and past runs live in the data dir.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use desk_backtest::lsp::{Lsp, LspPaths};
use desk_backtest::{BacktestEvent, Backtester, Feed, Job, RunSpec, Runtime, Store, data};
use desk_model::{Costs, Error, Market, MarketKind, Result, Venue, VenueId};
use tokio::sync::watch;

use crate::app::App;
use crate::server_venue::ServerSpot;

/// Wall-clock cap for one run (data already fetched before the clock matters most).
const RUN_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const MAX_RUNNING: usize = 2;
/// Spot fee when the pool publishes none.
const SPOT_FEE: f64 = 0.0025;
/// Dev override for the bundled interpreter.
const PYTHON_ENV: &str = "DESK_PYTHON";

/// Language server caches (jedi/parso), under the data dir.
const LSP_CACHE: &str = "lsp";

/// How often a watched strategy file is checked for edits made in an external editor.
const WATCH_EVERY: Duration = Duration::from_millis(500);

pub struct Backtests {
    bt: Arc<Backtester>,
    /// The editor's Python language server.
    lsp: Lsp,
    /// Cancel switch per running run.
    running: Mutex<HashMap<String, watch::Sender<bool>>>,
    /// Bumped by every watch/unwatch: older watch loops see it and stop.
    watch_generation: AtomicU64,
}

/// `DESK_PYTHON`, else the runtime bundled in the app's resources.
pub fn python_path(resource_dir: &Path) -> PathBuf {
    std::env::var_os(PYTHON_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| resource_dir.join("python/bin/python3"))
}

/// Starter strategies written on first use (`python/templates`).
const TEMPLATES: &[(&str, &str)] = &[
    (
        "sma_cross",
        include_str!("../python/templates/sma_cross.py"),
    ),
    (
        "rsi_reversion",
        include_str!("../python/templates/rsi_reversion.py"),
    ),
    (
        "bollinger_breakout",
        include_str!("../python/templates/bollinger_breakout.py"),
    ),
    (
        "funding_carry",
        include_str!("../python/templates/funding_carry.py"),
    ),
];

impl Backtests {
    pub fn new(data_dir: &Path, python: PathBuf) -> Arc<Self> {
        let store = Store::new(data_dir);
        if let Err(e) = store.seed(TEMPLATES) {
            tracing::warn!(%e, "starter strategies not written");
        }
        let lsp = Lsp::new(LspPaths {
            python: python.clone(),
            strategies: store.strategies_dir().to_path_buf(),
            cache: data_dir.join(LSP_CACHE),
            // wallet files live in the data dir; keys may sit anywhere under home
            private: [
                Some(data_dir.to_path_buf()),
                std::env::var_os("HOME").map(PathBuf::from),
            ]
            .into_iter()
            .flatten()
            .collect(),
        });
        Arc::new(Self {
            lsp,
            bt: Arc::new(Backtester {
                store,
                runtime: Runtime {
                    python,
                    sandbox: true,
                    timeout: RUN_TIMEOUT,
                },
            }),
            running: Mutex::default(),
            watch_generation: AtomicU64::new(0),
        })
    }

    /// Calls `on_change` with the file's modified time (unix ms, 0 if deleted) each time it
    /// changes, e.g. saved in VS Code. Replaces any earlier watch; ends on `unwatch` or when
    /// `on_change` returns false (nobody listening).
    pub fn watch(
        self: &Arc<Self>,
        name: &str,
        on_change: impl Fn(i64) -> bool + Send + 'static,
    ) -> Result<()> {
        let path = self.bt.store.strategy_path(name).map_err(rejected)?;
        let generation = self.watch_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut last = modified_ms(&path);
            loop {
                tokio::time::sleep(WATCH_EVERY).await;
                if this.watch_generation.load(Ordering::SeqCst) != generation {
                    return;
                }
                let now = modified_ms(&path);
                if now != last {
                    last = now;
                    if !on_change(now) {
                        return;
                    }
                }
            }
        });
        Ok(())
    }

    pub fn unwatch(&self) {
        self.watch_generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn store(&self) -> &Store {
        &self.bt.store
    }

    pub fn lsp(&self) -> &Lsp {
        &self.lsp
    }

    /// Checks the spec and markets, then runs in the background. Returns the run id;
    /// progress and the final `Done` go to `on`.
    pub async fn start(
        self: &Arc<Self>,
        app: &App,
        spec: RunSpec,
        on: impl Fn(BacktestEvent) + Send + Sync + 'static,
    ) -> Result<String> {
        data::validate(&spec).map_err(rejected)?;
        self.bt
            .store
            .read_strategy(&spec.strategy)
            .map_err(rejected)?;
        if !self.bt.runtime.python.exists() {
            return Err(rejected(format!(
                "backtest runtime missing at {} (dev: set {PYTHON_ENV})",
                self.bt.runtime.python.display()
            )));
        }
        let feeds = resolve(app, &spec.markets).await?;
        let (id, cancel) = self.register()?;
        let this = self.clone();
        let run_id = id.clone();
        tauri::async_runtime::spawn(async move {
            let feeds: Vec<Feed> = feeds
                .iter()
                .map(|(venue, market)| Feed {
                    venue: venue.as_ref(),
                    market: market.clone(),
                })
                .collect();
            let job = Job {
                id: &run_id,
                spec: &spec,
                feeds: &feeds,
                cancel,
                on: &on,
            };
            this.bt.execute(job).await;
            this.lock().remove(&run_id);
        });
        Ok(id)
    }

    pub fn cancel(&self, id: &str) -> Result<()> {
        let running = self.lock();
        let tx = running
            .get(id)
            .ok_or_else(|| rejected("run is not running"))?;
        let _ = tx.send(true);
        Ok(())
    }

    fn register(&self) -> Result<(String, watch::Receiver<bool>)> {
        let mut running = self.lock();
        if running.len() >= MAX_RUNNING {
            return Err(rejected(format!("at most {MAX_RUNNING} backtests at once")));
        }
        let id = desk_backtest::store::new_run_id(crate::app::unix_ms());
        let (tx, rx) = watch::channel(false);
        running.insert(id.clone(), tx);
        Ok((id, rx))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, watch::Sender<bool>>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn modified_ms(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as i64)
}

/// Each market id → its venue and perp or spot market, in order.
async fn resolve(app: &App, ids: &[String]) -> Result<Vec<(Arc<dyn Venue>, Market)>> {
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let (venue, symbol) = parse_market_id(id)?;
        if venue == VenueId::Solana {
            out.push(spot(symbol).await?);
            continue;
        }
        let venue = app.venue(venue)?.clone();
        let market = venue
            .markets()
            .await?
            .into_iter()
            .find(|m| m.symbol == symbol && m.kind == MarketKind::Perp)
            .ok_or_else(|| rejected(format!("{id}: no such perp market")))?;
        out.push((venue, market));
    }
    Ok(out)
}

/// Token by mint, priced at its primary pool's fee (else `SPOT_FEE`); spot never liquidates.
async fn spot(mint: &str) -> Result<(Arc<dyn Venue>, Market)> {
    let venue = ServerSpot::current()?;
    let mut market = venue.token(mint).await?;
    let fee = venue.pool_fee(&market).await?.unwrap_or(SPOT_FEE);
    market.costs = Some(Costs {
        taker_fee: fee,
        maker_fee: fee,
        maint_margin: 0.0,
    });
    Ok((Arc::new(venue), market))
}

fn parse_market_id(id: &str) -> Result<(VenueId, &str)> {
    let (venue, symbol) = id
        .split_once(':')
        .ok_or_else(|| rejected(format!("bad market id {id}")))?;
    [
        VenueId::Pacifica,
        VenueId::Phoenix,
        VenueId::JupiterPredict,
        VenueId::Solana,
    ]
    .into_iter()
    .find(|v| v.as_str() == venue)
    .map(|v| (v, symbol))
    .ok_or_else(|| rejected(format!("unknown venue in {id}")))
}

pub(crate) fn rejected(message: impl Into<String>) -> Error {
    Error::Rejected {
        code: "backtest".into(),
        message: message.into(),
    }
}
