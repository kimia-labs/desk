//! On-demand candle history (backtests, long chart ranges). Nothing is stored: a range is split
//! into fixed, aligned blocks of one venue request each, fetched when asked for and kept in
//! memory for a while so overlapping requests share them. Blocks entirely in the past live an
//! hour; the block that holds "now" only seconds. Expired blocks are swept every minute.
//!
//! ponytail: in-process memory, one server. Move to Redis (same keys + TTLs) if we run several
//! servers or want the cache to survive restarts.

use std::sync::Arc;
use std::time::Duration;

use desk_model::{Candle, Result, Venue, VenueId};

use crate::cache::TtlCache;

const CLOSED_TTL: Duration = Duration::from_secs(3600);
const OPEN_TTL: Duration = Duration::from_secs(30);
pub const SWEEP_EVERY: Duration = Duration::from_secs(60);

/// Bars per block = the most one venue request returns.
pub fn block_bars(venue: VenueId) -> i64 {
    match venue {
        VenueId::Pacifica => 4_000,
        VenueId::Phoenix => 2_500,
        VenueId::Hyperliquid => 5_000,
        VenueId::JupiterPredict | VenueId::Solana => 1_000,
    }
}

type Key = (VenueId, String, String, i64);

pub struct Blocks {
    closed: TtlCache<Key, Vec<Candle>>,
    open: TtlCache<Key, Vec<Candle>>,
}

impl Blocks {
    pub fn new() -> Self {
        Self {
            closed: TtlCache::new(CLOSED_TTL),
            open: TtlCache::new(OPEN_TTL),
        }
    }

    pub fn sweep(&self) {
        self.closed.sweep();
        self.open.sweep();
    }

    /// Bars in `[from, to]` (unix s), oldest first.
    pub async fn candles(
        &self,
        venue: &dyn Venue,
        symbol: &str,
        interval: &str,
        step: i64,
        from: i64,
        to: i64,
    ) -> Result<Vec<Candle>> {
        let span = block_bars(venue.id()) * step;
        let now = now_secs();
        let mut out = vec![];
        let mut a = from.div_euclid(span) * span;
        while a <= to {
            let b = a + span - step;
            // every bar of the block has closed: it can't change any more
            let cache = if b + step <= now {
                &self.closed
            } else {
                &self.open
            };
            let key = (venue.id(), symbol.to_owned(), interval.to_owned(), a);
            let bars = cache
                .get_or_fetch(key, || venue.candles(symbol, interval, a, b))
                .await?;
            out.extend(bars.into_iter().filter(|c| (from..=to).contains(&c.time)));
            a += span;
        }
        Ok(out)
    }
}

pub async fn sweep_loop(blocks: Arc<Blocks>) {
    let mut tick = tokio::time::interval(SWEEP_EVERY);
    loop {
        tick.tick().await;
        blocks.sweep();
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}
