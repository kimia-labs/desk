//! Shapes that cross the IPC boundary and are not in desk-model.

use desk_model::{
    Book, Candle, Desk, Error, Event, Ticker, Trade, VenueAccount, VenueId, VenueStatus,
};
use desk_signer::TouchIdMode;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Network,
    Timeout,
    Http,
    RateLimited,
    Rejected,
    GeoBlocked,
    NotOnboarded,
    Auth,
    Signer,
    Decode,
    /// Order may or may not have reached the venue: call `order_status` before retrying.
    Unknown,
    Other,
}

/// Every command's error.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields)]
pub struct ErrorDto {
    pub kind: ErrorKind,
    pub message: String,
    /// Venue code (`Rejected`) or HTTP status (`Http`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
}

impl From<Error> for ErrorDto {
    fn from(e: Error) -> Self {
        let message = e.to_string();
        let (kind, code, retry_after_ms) = match e {
            Error::Network(_) => (ErrorKind::Network, None, None),
            Error::Timeout => (ErrorKind::Timeout, None, None),
            Error::Http { status, .. } => (ErrorKind::Http, Some(status.to_string()), None),
            Error::RateLimited { retry_after_ms } => {
                (ErrorKind::RateLimited, None, Some(retry_after_ms))
            }
            Error::Rejected { code, .. } => (ErrorKind::Rejected, Some(code), None),
            Error::GeoBlocked => (ErrorKind::GeoBlocked, None, None),
            Error::NotOnboarded => (ErrorKind::NotOnboarded, None, None),
            Error::Auth(_) => (ErrorKind::Auth, None, None),
            Error::Signer(_) => (ErrorKind::Signer, None, None),
            Error::Decode(_) => (ErrorKind::Decode, None, None),
            Error::Unknown(_) => (ErrorKind::Unknown, None, None),
            Error::Other(_) => (ErrorKind::Other, None, None),
        };
        Self {
            kind,
            message,
            code,
            retry_after_ms,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WalletKind {
    None,
    /// Can sign.
    Key,
    /// Pubkey only: balances and positions, no trading.
    WatchOnly,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields)]
pub struct WalletStatus {
    pub kind: WalletKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pubkey: Option<String>,
    /// Pacifica agent key bound to the main wallet (trades sign with it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pacifica_agent: Option<String>,
}

/// Touch ID frequency. JSON: `{"mode":"every_trade"}` | `{"mode":"window","minutes":15}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SecurityMode {
    EveryTrade,
    /// 1..=60; the UI offers 5 / 15 / 60.
    Window {
        minutes: u32,
    },
}

impl From<TouchIdMode> for SecurityMode {
    fn from(m: TouchIdMode) -> Self {
        match m {
            TouchIdMode::EveryTrade => Self::EveryTrade,
            TouchIdMode::Window { minutes } => Self::Window { minutes },
        }
    }
}

impl From<SecurityMode> for TouchIdMode {
    fn from(m: SecurityMode) -> Self {
        match m {
            SecurityMode::EveryTrade => Self::EveryTrade,
            SecurityMode::Window { minutes } => Self::Window { minutes },
        }
    }
}

/// `"merged"` in a book subscription.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Merged {
    Merged,
}

/// A venue, or `"merged"` (all perp venues).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(untagged)]
pub enum BookVenue {
    Venue(VenueId),
    Merged(Merged),
}

/// One UI stream subscription. `stream_set` takes the full desired list.
/// Accounts need no subscription: they stream for the current wallet on every venue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Sub {
    Ticker {
        venue: VenueId,
        symbol: String,
    },
    /// `venue: "merged"` emits book events with `marketId = "merged:{symbol}"`.
    /// `depth` (default 50) and `venues` (default all perp venues) apply to merged only.
    Book {
        venue: BookVenue,
        symbol: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        depth: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        venues: Option<Vec<VenueId>>,
    },
    /// `interval`: "1m" "5m" "15m" "1h" "4h" "1d".
    Candles {
        venue: VenueId,
        symbol: String,
        interval: String,
    },
    /// Public prints. Perp venues only.
    Trades {
        venue: VenueId,
        symbol: String,
    },
}

/// Stream message. JSON: `{"type": "...", "data": ...}`.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum StreamEvent {
    Ticker(Ticker),
    /// Full snapshot. `marketId` = "{venue}:{symbol}" or "merged:{symbol}".
    Book(BookUpdate),
    Candle(CandleUpdate),
    /// New prints, oldest first.
    Trades(TradesUpdate),
    Account(VenueAccount),
    Status(StatusUpdate),
    /// Sent on `stream_open` and whenever any venue's account or status changes.
    Desk(Desk),
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BookUpdate {
    pub market_id: String,
    pub book: Book,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CandleUpdate {
    pub market_id: String,
    pub interval: String,
    pub candle: Candle,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TradesUpdate {
    pub market_id: String,
    pub trades: Vec<Trade>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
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
