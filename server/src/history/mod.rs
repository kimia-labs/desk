//! Candle history. Streamed bars are buffered and written to Postgres in batches; REST reads
//! come from the database and fall back to the venue (then stored) when the range has holes.
//! Without a database every read goes to the venue.

mod store;

use std::collections::HashMap;
use std::sync::Mutex;

use desk_model::{Candle, Error, Result, Venue, VenueId};
use sqlx::PgPool;

pub use desk_model::candles::interval_secs;

/// Bar length for `interval` on `venue`; `1s` bars exist only for spot tokens.
pub fn step_for(venue: VenueId, interval: &str) -> Option<i64> {
    interval_secs(interval).filter(|_| interval != "1s" || venue == VenueId::Solana)
}

pub struct History {
    pool: Option<PgPool>,
    pending: Mutex<HashMap<store::Key, Candle>>,
}

impl History {
    /// Connects and migrates. `None` = history off.
    pub async fn connect(url: Option<&str>) -> std::result::Result<Self, sqlx::Error> {
        let pool = match url {
            Some(url) => Some(store::connect(url).await?),
            None => None,
        };
        Ok(Self {
            pool,
            pending: Mutex::default(),
        })
    }

    pub fn disabled() -> Self {
        Self {
            pool: None,
            pending: Mutex::default(),
        }
    }

    pub fn enabled(&self) -> bool {
        self.pool.is_some()
    }

    /// For modules that own their tables (launches). `None` = history off.
    pub fn pool(&self) -> Option<&PgPool> {
        self.pool.as_ref()
    }

    pub async fn healthy(&self) -> bool {
        match &self.pool {
            Some(pool) => sqlx::query("SELECT 1").execute(pool).await.is_ok(),
            None => true,
        }
    }

    /// Queue a streamed bar; the latest update of a bar wins. Written by `flush`.
    pub fn record(&self, market_id: &str, interval: &str, candle: &Candle) {
        if self.pool.is_none() {
            return;
        }
        let key = (market_id.to_owned(), interval.to_owned(), candle.time);
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, candle.clone());
    }

    /// Write queued bars. On failure they go back in the queue (unless newer ones arrived).
    pub async fn flush(&self) -> std::result::Result<usize, sqlx::Error> {
        let Some(pool) = &self.pool else { return Ok(0) };
        let bars: Vec<_> =
            std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()))
                .into_iter()
                .collect();
        if let Err(e) = store::upsert(pool, &bars).await {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            for (k, c) in bars {
                pending.entry(k).or_insert(c);
            }
            return Err(e);
        }
        Ok(bars.len())
    }

    /// Bars for `[from, to]` (unix seconds), from the database when it covers the range.
    pub async fn candles(
        &self,
        venue: &dyn Venue,
        market_id: &str,
        symbol: &str,
        interval: &str,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>> {
        let step = interval_secs(interval).ok_or_else(|| Error::Rejected {
            code: "bad_interval".into(),
            message: format!("interval {interval} unsupported"),
        })?;
        let Some(pool) = &self.pool else {
            return venue.candles(symbol, interval, from, to).await;
        };
        match store::range(pool, market_id, interval, from, to).await {
            Ok(rows) if covers(rows.len(), from, to, now_secs(), step) => return Ok(rows),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "candle read failed; asking the venue"),
        }
        let bars = venue.candles(symbol, interval, from, to).await?;
        let keyed: Vec<_> = bars
            .iter()
            .map(|c| {
                (
                    (market_id.to_owned(), interval.to_owned(), c.time),
                    c.clone(),
                )
            })
            .collect();
        if let Err(e) = store::upsert(pool, &keyed).await {
            tracing::warn!(error = %e, "candle backfill not stored");
        }
        Ok(bars)
    }
}

pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Enough stored bars to answer `[from, to]` without asking the venue. The forming bar may
/// be missing.
///
/// ponytail: tolerates 5% missing bars, so a quiet market's real gaps don't send every read
/// upstream; a hole smaller than that is served as is. Track fetched ranges if that shows.
fn covers(stored: usize, from: i64, to: i64, now: i64, step: i64) -> bool {
    let first = (from + step - 1).div_euclid(step) * step;
    let last = to.min(now).div_euclid(step) * step;
    if last < first {
        return true;
    }
    let closed = (last - first) / step; // bars before the forming one
    stored > 0 && stored as i64 * 100 >= closed * 95
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_counts_expected_bars() {
        // 10:00..10:09 one-minute bars, now = 10:09:30 → 9 closed + 1 forming
        let (from, to, now) = (36_000, 36_600, 36_570);
        assert!(covers(10, from, to, now, 60));
        assert!(covers(9, from, to, now, 60), "forming bar not stored yet");
        assert!(!covers(5, from, to, now, 60), "hole");
        assert!(!covers(0, from, to, now, 60), "nothing stored");
        assert!(
            covers(0, now + 120, now + 600, now, 60),
            "range in the future"
        );
    }

    #[test]
    fn coverage_tolerates_small_gaps() {
        let (from, to) = (0, 60 * 100);
        assert!(covers(96, from, to, to, 60));
        assert!(!covers(90, from, to, to, 60));
    }

    #[test]
    fn intervals_cover_every_venue() {
        for iv in [
            "1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "8h", "12h", "1d",
        ] {
            assert!(interval_secs(iv).is_some(), "{iv}");
        }
        assert_eq!(interval_secs("1w"), None);
    }

    #[test]
    fn step_for_gates_1s_to_solana() {
        assert_eq!(step_for(VenueId::Solana, "1s"), Some(1));
        assert_eq!(step_for(VenueId::Pacifica, "1s"), None);
        assert_eq!(step_for(VenueId::Pacifica, "1m"), Some(60));
    }
}
