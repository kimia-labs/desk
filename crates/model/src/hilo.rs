//! 24h high/low cache for venues whose ticker feed lacks it, filled from 1h candles.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::{Candle, Ticker};

/// How often a watched symbol's 24h high/low is re-read.
pub const HILO_EVERY: Duration = Duration::from_secs(300);

/// symbol -> (24h (high, low), fetched at). Failures cached too so a bad symbol isn't hammered.
type Entry = (Option<(f64, f64)>, Instant);

#[derive(Default)]
pub struct HiLoCache(Mutex<HashMap<String, Entry>>);

impl HiLoCache {
    /// First wanted symbol missing or older than `HILO_EVERY`.
    pub fn stale<'a>(&self, symbols: impl IntoIterator<Item = &'a String>) -> Option<String> {
        let c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        symbols
            .into_iter()
            .find(|s| c.get(*s).is_none_or(|(_, t)| t.elapsed() >= HILO_EVERY))
            .cloned()
    }

    /// Store a fetch result (`None` = fetch failed).
    pub fn put(&self, symbol: String, candles: Option<&[Candle]>) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(symbol, (candles.and_then(high_low), Instant::now()));
    }

    /// Cached 24h high/low onto a ticker, widened by the live price.
    pub fn fill(&self, symbol: &str, t: &mut Ticker) {
        let c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((Some((h, l)), _)) = c.get(symbol) {
            t.high24h = Some(h.max(t.last));
            t.low24h = Some(l.min(t.last));
        }
    }
}

/// (max high, min low); None if no candles.
pub fn high_low(c: &[Candle]) -> Option<(f64, f64)> {
    c.iter().fold(None, |acc, c| {
        let (h, l) = acc.unwrap_or((c.high, c.low));
        Some((h.max(c.high), l.min(c.low)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(high: f64, low: f64) -> Candle {
        Candle {
            time: 0,
            open: low,
            high,
            low,
            close: low,
            volume: 0.0,
        }
    }

    #[test]
    fn caches_fills_and_widens() {
        assert_eq!(
            high_low(&[bar(62.0, 61.4), bar(63.0, 61.5)]),
            Some((63.0, 61.4))
        );
        assert_eq!(high_low(&[]), None);

        let c = HiLoCache::default();
        let want = ["SOL".to_string()];
        assert_eq!(c.stale(&want).as_deref(), Some("SOL"));
        c.put("SOL".into(), None);
        assert_eq!(c.stale(&want), None); // failure cached
        let mut t = Ticker {
            market_id: "x:SOL".into(),
            last: 75.0,
            mark: None,
            change24h: 0.0,
            high24h: None,
            low24h: None,
            volume24h: None,
            open_interest_usd: None,
            funding_long: None,
            funding_short: None,
            index_price: None,
            next_funding_at: None,
            market_cap_usd: None,
            fdv_usd: None,
            liquidity_usd: None,
            updated_at: 0,
        };
        c.fill("SOL", &mut t);
        assert_eq!((t.high24h, t.low24h), (None, None));
        c.put("SOL".into(), Some(&[bar(70.0, 60.0)]));
        c.fill("SOL", &mut t);
        assert_eq!((t.high24h, t.low24h), (Some(75.0), Some(60.0)));
    }
}
