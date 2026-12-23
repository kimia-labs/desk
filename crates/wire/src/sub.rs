use desk_model::VenueId;
use serde::{Deserialize, Serialize};

/// `"merged"` in a book subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Merged {
    Merged,
}

/// A venue, or `"merged"` (all perp venues).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum BookVenue {
    Venue(VenueId),
    Merged(Merged),
}

/// One stream subscription. Clients always send their full desired list.
/// Accounts need no subscription in the app: they stream for the current wallet on every venue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Sub {
    Ticker {
        venue: VenueId,
        symbol: String,
    },
    /// `venue: "merged"` emits book events with `marketId = "merged:{symbol}"`.
    /// `depth` (default 50) and `venues` (default all perp venues) apply to merged only;
    /// producers may send more and the client trims.
    Book {
        venue: BookVenue,
        symbol: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        depth: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        venues: Option<Vec<VenueId>>,
    },
    /// `interval`: "1m" "5m" "15m" "1h" "4h" "1d".
    Candles {
        venue: VenueId,
        symbol: String,
        interval: String,
    },
    /// Public prints. Perp venues and solana spot.
    Trades {
        venue: VenueId,
        symbol: String,
    },
    /// Buy/sell activity of one onchain pool (base58 address). Server only.
    PoolStats {
        pool: String,
    },
    /// New tokens and graduations on Solana. Server only.
    Launches,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subs_parse() {
        let subs: Vec<Sub> =
            serde_json::from_str(r#"[{"type":"pool_stats","pool":"P1"},{"type":"launches"}]"#)
                .unwrap();
        assert_eq!(subs, [Sub::PoolStats { pool: "P1".into() }, Sub::Launches]);
    }
}
