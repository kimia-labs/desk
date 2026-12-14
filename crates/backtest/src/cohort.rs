//! Cohort runs (#92): one strategy over recorded launch pools. Cost guard, time budget, death.

use std::time::Duration;

use desk_model::{Candle, CohortPool};

use crate::{CohortSpec, CohortSummary, RunSpec, RunStatus, RunSummary};

pub const COHORT_MAX_CREDITS: u32 = 1_000;
const MAX_BUDGET: Duration = Duration::from_secs(60 * 60);
/// CoinGecko bars per OHLCV call.
const PAGE: u64 = 1_000;
const DAY: i64 = 86_400;

/// Σ ceil(bars / 1000), one entry per uncached range.
pub fn est_credits(uncached_bars: &[u64]) -> u32 {
    uncached_bars.iter().map(|b| b.div_ceil(PAGE) as u32).sum()
}

pub fn check_credits(est: u32) -> Result<(), String> {
    if est > COHORT_MAX_CREDITS {
        return Err(format!(
            "cohort needs {est} credits, max {COHORT_MAX_CREDITS}: narrow the window or pools"
        ));
    }
    Ok(())
}

/// Whole-cohort wall clock: `max_pools` child runs, capped at an hour.
pub fn budget(max_pools: u32, run_timeout: Duration) -> Duration {
    (run_timeout * max_pools).min(MAX_BUDGET)
}

/// `bars` are the token's stitched candles, so after graduation they come from the migrated pool.
pub fn died(bars: &[Candle], window_end: i64) -> bool {
    bars.iter()
        .rfind(|b| b.volume > 0.0)
        .is_none_or(|b| b.time < window_end - DAY)
}

/// One child run: the token's stitched candles from its launch for `horizon_secs`, never past `now`.
pub fn child_spec(spec: &CohortSpec, pool: &CohortPool, now: i64) -> RunSpec {
    RunSpec {
        strategy: spec.strategy.clone(),
        markets: vec![format!("solana:{}", pool.mint)],
        interval: spec.interval.clone(),
        from: pool.created_at,
        to: (pool.created_at + spec.horizon_secs).min(now),
        capital: spec.capital,
        slippage_bps: spec.slippage_bps,
    }
}

/// `children`: each finished child and whether its token died (`None`: no candles to judge).
pub fn summarize(
    id: &str,
    est_credits: u32,
    total: u32,
    children: &[(RunSummary, Option<bool>)],
) -> CohortSummary {
    let mut returns: Vec<f64> = children
        .iter()
        .filter(|(s, _)| s.status == RunStatus::Done)
        .filter_map(|(s, _)| s.stats.as_ref().map(|st| st.return_pct))
        .collect();
    returns.sort_by(f64::total_cmp);
    let n = returns.len() as f64;
    let judged: Vec<bool> = children.iter().filter_map(|(_, d)| *d).collect();
    let share = |hits: usize, of: usize| (of > 0).then(|| hits as f64 / of as f64);
    CohortSummary {
        id: id.to_owned(),
        done: children.len() as u32,
        total,
        hit_rate: share(returns.iter().filter(|r| **r > 0.0).count(), returns.len()),
        median_return: (!returns.is_empty()).then(|| {
            let m = returns.len() / 2;
            if returns.len() % 2 == 1 {
                returns[m]
            } else {
                (returns[m - 1] + returns[m]) / 2.0
            }
        }),
        mean_return: (!returns.is_empty()).then(|| returns.iter().sum::<f64>() / n),
        died_pct: share(judged.iter().filter(|d| **d).count(), judged.len()),
        est_credits,
        child_run_ids: children.iter().map(|(s, _)| s.id.clone()).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const END: i64 = 1_700_000_000;
    const H: i64 = 3600;

    fn bar(time: i64, volume: f64) -> Candle {
        Candle {
            time,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume,
        }
    }

    /// Hourly bars over `[from, to)`.
    fn bars(from: i64, to: i64, volume: f64) -> Vec<Candle> {
        (from..to)
            .step_by(H as usize)
            .map(|t| bar(t, volume))
            .collect()
    }

    #[test]
    fn graduated_token_is_not_died() {
        let graduated = END - 5 * DAY;
        // curve trades stop at graduation; the migrated pool keeps trading
        let mut stitched = bars(END - 7 * DAY, graduated, 10.0);
        stitched.extend(bars(graduated, END, 10.0));
        assert!(!died(&stitched, END));
    }

    #[test]
    fn dead_token_is_died() {
        let mut stitched = bars(END - 7 * DAY, END - 3 * DAY, 10.0);
        // zero-volume filler bars are not trading
        stitched.extend(bars(END - 3 * DAY, END, 0.0));
        assert!(died(&stitched, END));
        assert!(died(&[], END));
    }

    #[test]
    fn credits_are_pages_per_uncached_range() {
        assert_eq!(est_credits(&[]), 0);
        assert_eq!(est_credits(&[1, 1_000, 1_001, 0]), 1 + 1 + 2);
    }

    #[test]
    fn over_budget_cohort_is_refused() {
        assert!(check_credits(COHORT_MAX_CREDITS).is_ok());
        let err = check_credits(COHORT_MAX_CREDITS + 1).unwrap_err();
        assert!(err.contains("1001"), "{err}");
    }

    #[test]
    fn budget_is_pools_times_timeout_capped_at_an_hour() {
        let run = Duration::from_secs(10 * 60);
        assert_eq!(budget(3, run), Duration::from_secs(30 * 60));
        assert_eq!(budget(50, run), MAX_BUDGET);
    }

    fn spec() -> CohortSpec {
        CohortSpec {
            strategy: "sma_cross".into(),
            dexes: vec![],
            created_from: 0,
            created_to: END,
            horizon_secs: 3 * DAY,
            interval: "1h".into(),
            capital: 100.0,
            slippage_bps: 5.0,
            max_pools: 10,
        }
    }

    #[test]
    fn child_runs_the_mint_from_launch_and_stops_at_now() {
        let pool = CohortPool {
            mint: "M1".into(),
            curve_pool: None,
            pool: "P1".into(),
            dex: "pump-fun".into(),
            created_at: END - DAY,
            graduated_at: None,
        };
        let child = child_spec(&spec(), &pool, END);
        assert_eq!(child.markets, ["solana:M1"]);
        assert_eq!((child.from, child.to), (END - DAY, END));
        assert_eq!(child_spec(&spec(), &pool, END + 9 * DAY).to, END + 2 * DAY);
    }

    fn child(id: &str, status: RunStatus, ret: Option<f64>) -> RunSummary {
        let stats = ret.map(|r| {
            serde_json::from_value(serde_json::json!({"netPnl": 0.0, "returnPct": r,
                "maxDrawdown": 0.0, "trades": 0, "fees": 0.0, "funding": 0.0, "exposure": 0.0}))
            .unwrap()
        });
        RunSummary {
            id: id.into(),
            spec: child_spec(
                &spec(),
                &CohortPool {
                    mint: "M".into(),
                    curve_pool: None,
                    pool: "P".into(),
                    dex: "d".into(),
                    created_at: 0,
                    graduated_at: None,
                },
                END,
            ),
            created_at: 0,
            status,
            stats,
            error: None,
        }
    }

    #[test]
    fn summary_aggregates_done_children_only() {
        let kids = [
            (child("a", RunStatus::Done, Some(0.5)), Some(false)),
            (child("b", RunStatus::Done, Some(-0.2)), Some(true)),
            (child("c", RunStatus::Done, Some(0.1)), Some(true)),
            (child("d", RunStatus::Failed, None), None),
        ];
        let s = summarize("x", 7, 5, &kids);
        assert_eq!((s.done, s.total, s.est_credits), (4, 5, 7));
        assert_eq!(s.hit_rate, Some(2.0 / 3.0));
        assert_eq!(s.median_return, Some(0.1));
        assert!((s.mean_return.unwrap() - 0.4 / 3.0).abs() < 1e-12);
        assert_eq!(s.died_pct, Some(2.0 / 3.0));
        assert_eq!(s.child_run_ids, ["a", "b", "c", "d"]);
        let empty = summarize("y", 0, 2, &kids[3..]);
        assert_eq!(
            (empty.hit_rate, empty.median_return, empty.died_pct),
            (None, None, None)
        );
    }
}
