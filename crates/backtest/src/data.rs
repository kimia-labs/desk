//! Market data for one run: fetched from the venues on demand and written as CSV for kimia_bt.
//! Nothing is cached; the files are deleted when the run finishes.

use std::fmt::Write as _;
use std::future::Future;
use std::path::Path;
use std::time::Duration;

use desk_model::candles::interval_secs;
use desk_model::{Candle, Error, FundingRate, Market, Venue};
use serde::Serialize;

use crate::{BacktestEvent, BtError, Job, OnEvent, RunSpec};

pub const MAX_MARKETS: usize = 8;
/// Per market. A year of 1m bars is ~525k.
pub const MAX_BARS: i64 = 600_000;
pub const MAX_SLIPPAGE_BPS: f64 = 500.0;
pub const DATA_DIR: &str = "data";
const RATE_LIMIT_TRIES: u32 = 5;
const MIN_WAIT_MS: u64 = 1_000;
const MAX_WAIT_MS: u64 = 60_000;

/// A market of the run and the venue serving it.
pub struct Feed<'a> {
    pub venue: &'a dyn Venue,
    pub market: Market,
}

/// `spec.json`: the spec plus each market's rules and costs.
#[derive(Serialize)]
struct RunFile<'a> {
    spec: &'a RunSpec,
    markets: Vec<&'a Market>,
}

pub fn validate(spec: &RunSpec) -> Result<(), String> {
    let step = interval_secs(&spec.interval).ok_or("unknown interval")?;
    if spec.markets.is_empty() || spec.markets.len() > MAX_MARKETS {
        return Err(format!("pick 1 to {MAX_MARKETS} markets"));
    }
    if spec.from >= spec.to || (spec.to - spec.from) / step > MAX_BARS {
        return Err(format!("range must be ordered and at most {MAX_BARS} bars"));
    }
    if !(spec.capital.is_finite() && spec.capital > 0.0) {
        return Err("capital must be positive".into());
    }
    if !(0.0..=MAX_SLIPPAGE_BPS).contains(&spec.slippage_bps) {
        return Err(format!("slippage must be 0 to {MAX_SLIPPAGE_BPS} bps"));
    }
    Ok(())
}

/// Writes `spec.json`, `strategy.py` and `data/{venue}-{symbol}[.funding].csv` into `dir`.
pub async fn prepare(dir: &Path, job: &Job<'_>, code: &str) -> Result<(), BtError> {
    validate(job.spec).map_err(BtError::msg)?;
    std::fs::create_dir_all(dir.join(DATA_DIR)).map_err(io_error)?;
    write_run_file(dir, job, code)?;
    for (i, feed) in job.feeds.iter().enumerate() {
        fetch_market(dir, job, feed).await?;
        (job.on)(BacktestEvent::Fetching {
            market: feed.market.id.clone(),
            done: i as u32 + 1,
            total: job.feeds.len() as u32,
        });
    }
    Ok(())
}

/// File stem for a market's data: "pacifica:BTC" → "pacifica-BTC".
pub fn file_stem(market_id: &str) -> String {
    market_id.replace(':', "-")
}

fn write_run_file(dir: &Path, job: &Job<'_>, code: &str) -> Result<(), BtError> {
    let file = RunFile {
        spec: job.spec,
        markets: job.feeds.iter().map(|f| &f.market).collect(),
    };
    let json = serde_json::to_vec_pretty(&file).map_err(|e| BtError::msg(e.to_string()))?;
    std::fs::write(dir.join("spec.json"), json).map_err(io_error)?;
    std::fs::write(dir.join("strategy.py"), code).map_err(io_error)
}

async fn fetch_market(dir: &Path, job: &Job<'_>, feed: &Feed<'_>) -> Result<(), BtError> {
    let (spec, m) = (job.spec, &feed.market);
    let candles = patiently(job.on, || {
        feed.venue
            .candles(&m.symbol, &spec.interval, spec.from, spec.to)
    })
    .await
    .map_err(|e| venue_error(m, "candles", e))?;
    if candles.is_empty() {
        return Err(BtError::msg(format!("{}: no candles in this range", m.id)));
    }
    let funding = fetch_funding(job, feed).await?;
    let stem = dir.join(DATA_DIR).join(file_stem(&m.id));
    std::fs::write(stem.with_extension("csv"), candles_csv(&candles)).map_err(io_error)?;
    std::fs::write(stem.with_extension("funding.csv"), funding_csv(&funding)).map_err(io_error)
}

/// Settled rates over the run (unix ms). Venues without funding history give none.
async fn fetch_funding(job: &Job<'_>, feed: &Feed<'_>) -> Result<Vec<FundingRate>, BtError> {
    let (spec, m) = (job.spec, &feed.market);
    let rates = patiently(job.on, || {
        feed.venue
            .funding_history(&m.symbol, spec.from * 1000, spec.to * 1000)
    })
    .await;
    match rates {
        Err(Error::Rejected { code, .. }) if code == "unsupported" => Ok(vec![]),
        r => r.map_err(|e| venue_error(m, "funding", e)),
    }
}

/// Retries rate-limited calls after the venue's wait (clamped), telling the UI it waits.
async fn patiently<T, F, Fut>(on: OnEvent<'_>, call: F) -> desk_model::Result<T>
where
    F: Fn() -> Fut,
    Fut: Future<Output = desk_model::Result<T>>,
{
    let mut tries = 1;
    loop {
        match call().await {
            Err(Error::RateLimited { retry_after_ms }) if tries < RATE_LIMIT_TRIES => {
                let wait = retry_after_ms.clamp(MIN_WAIT_MS, MAX_WAIT_MS);
                on(BacktestEvent::Waiting { retry_ms: wait });
                tokio::time::sleep(Duration::from_millis(wait)).await;
                tries += 1;
            }
            result => return result,
        }
    }
}

pub(crate) fn candles_csv(candles: &[Candle]) -> String {
    let mut out = String::from("time,open,high,low,close,volume\n");
    for c in candles {
        let _ = writeln!(
            out,
            "{},{},{},{},{},{}",
            c.time, c.open, c.high, c.low, c.close, c.volume
        );
    }
    out
}

/// A finished run's candles for `market_id`; `None` once its data is pruned.
pub fn read_candles(dir: &Path, market_id: &str) -> Option<Vec<Candle>> {
    let path = dir.join(DATA_DIR).join(file_stem(market_id));
    let text = std::fs::read_to_string(path.with_extension("csv")).ok()?;
    text.lines()
        .skip(1)
        .map(|line| {
            let mut f = line.split(',');
            let mut next = || f.next()?.parse::<f64>().ok();
            Some(Candle {
                time: next()? as i64,
                open: next()?,
                high: next()?,
                low: next()?,
                close: next()?,
                volume: next()?,
            })
        })
        .collect()
}

pub(crate) fn funding_csv(rates: &[FundingRate]) -> String {
    let mut out = String::from("time,rate\n");
    for r in rates {
        let _ = writeln!(out, "{},{}", r.time, r.rate);
    }
    out
}

fn venue_error(m: &Market, what: &str, e: Error) -> BtError {
    BtError::msg(format!("{}: {what} fetch failed: {e}", m.id))
}

fn io_error(e: std::io::Error) -> BtError {
    BtError::msg(format!("run folder: {e}"))
}
