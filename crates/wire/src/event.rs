use desk_engine::algo::AlgoState;
use desk_engine::pair::PairState;
use desk_model::{
    Book, Candle, Desk, Event, LaunchEvent, PoolStats, Ticker, Trade, VenueAccount, VenueId,
    VenueStatus,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum StreamEvent {
    Ticker(Ticker),
    /// Full snapshot. `marketId` = "{venue}:{symbol}" or "merged:{symbol}".
    Book(BookUpdate),
    Candle(CandleUpdate),
    /// New prints, oldest first.
    Trades(TradesUpdate),
    Account(VenueAccount),
    Status(StatusUpdate),
    /// Desktop app only: sent on open and whenever any venue's account or status changes.
    Desk(Desk),
    /// Desktop app only: an algo order's progress; sent on every change.
    Algo(AlgoState),
    /// Desktop app only: a funding-arb pair; sent on every change.
    Pair(PairState),
    PoolStats(PoolStats),
    Launch(LaunchEvent),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BookUpdate {
    pub market_id: String,
    pub book: Book,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CandleUpdate {
    pub market_id: String,
    pub interval: String,
    pub candle: Candle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TradesUpdate {
    pub market_id: String,
    pub trades: Vec<Trade>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StatusUpdate {
    pub venue: VenueId,
    pub status: VenueStatus,
}

impl From<Event> for StreamEvent {
    fn from(e: Event) -> Self {
        match e {
            Event::Ticker(t) => Self::Ticker(t),
            Event::Book { market_id, book } => Self::Book(BookUpdate { market_id, book }),
            Event::Candle {
                market_id,
                interval,
                candle,
            } => Self::Candle(CandleUpdate {
                market_id,
                interval,
                candle,
            }),
            Event::Trades { market_id, trades } => Self::Trades(TradesUpdate { market_id, trades }),
            Event::Account(a) => Self::Account(a),
            Event::Status { venue, status } => Self::Status(StatusUpdate { venue, status }),
        }
    }
}

impl StreamEvent {
    /// Latest-wins key for snapshot events (a newer one replaces an unsent older one).
    /// `None` for ordered events (trades, status) that must all be delivered.
    pub fn snapshot_key(&self) -> Option<String> {
        match self {
            Self::Ticker(t) => Some(format!("ticker|{}", t.market_id)),
            Self::Book(b) => Some(format!("book|{}", b.market_id)),
            Self::Candle(c) => Some(format!(
                "candle|{}|{}|{}",
                c.market_id, c.interval, c.candle.time
            )),
            Self::Account(a) => Some(format!("account|{}", a.venue.as_str())),
            Self::Desk(_) => Some("desk".into()),
            Self::Algo(a) => Some(format!("algo|{}", a.id)),
            Self::Pair(p) => Some(format!("pair|{}", p.id)),
            Self::PoolStats(p) => Some(format!("pool_stats|{}", p.pool)),
            Self::Trades(_) | Self::Status(_) | Self::Launch(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use desk_model::LaunchKind;

    use super::*;

    #[test]
    fn pool_stats_snapshot_key() {
        let ev = StreamEvent::PoolStats(PoolStats {
            pool: "P1".into(),
            windows: vec![],
            at: 1,
        });
        assert_eq!(ev.snapshot_key().as_deref(), Some("pool_stats|P1"));
    }

    #[test]
    fn launch_has_no_key() {
        let ev = StreamEvent::Launch(LaunchEvent {
            kind: LaunchKind::DexNew,
            mint: "M1".into(),
            name: None,
            symbol: None,
            pool: None,
            from_pool: None,
            dex: None,
            at: 1,
        });
        assert_eq!(ev.snapshot_key(), None);
    }
}
