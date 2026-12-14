//! Cohort runs (#92): one strategy over recorded launch pools. Cost guard, time budget, death.

use std::time::Duration;

use desk_model::Candle;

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
}
