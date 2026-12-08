//! Shapes that cross the IPC boundary and are not in desk-model.

use desk_model::OrderResult;
use desk_signer::TouchIdMode;
// Stream and error shapes live in desk-wire (shared with desk-server).
pub use desk_wire::{BookUpdate, BookVenue, ErrorDto, StreamEvent, Sub};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// One `place_orders` result, in request order: exactly one of `result` / `error`.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields)]
pub struct OrderOutcome {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<OrderResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorDto>,
}

impl From<desk_model::Result<OrderResult>> for OrderOutcome {
    fn from(r: desk_model::Result<OrderResult>) -> Self {
        match r {
            Ok(result) => Self {
                result: Some(result),
                error: None,
            },
            Err(e) => Self {
                result: None,
                error: Some(e.into()),
            },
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
    /// Kind `none` only: a wallet still stored in the Keychain after Disconnect.
    /// `wallet_create` ("Connect") reconnects it instead of making a new one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved: Option<String>,
    /// With `saved`: `key` (Export works while disconnected) or `watch_only` (nothing to export).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_kind: Option<WalletKind>,
    /// `keychain`: made before the encrypted file; the UI offers to move it (`wallet_migrate`).
    pub storage: WalletStorage,
    /// The encrypted file has a password (unlock, export and confirm accept it).
    pub password_set: bool,
    /// Touch ID also opens the encrypted file.
    pub touch_id: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum WalletStorage {
    /// Encrypted `wallet.vault`, opened by password or Touch ID.
    File,
    /// Older wallet in the macOS Keychain (Touch ID only).
    Keychain,
}

/// The wallet's own balances (not deposited at any venue).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, TS)]
pub struct WalletBalances {
    pub sol: f64,
    pub usdc: f64,
}

/// `wallet_create`. `phrase`: the new wallet's 12 words, shown once; absent when an existing
/// wallet was reconnected.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields)]
pub struct WalletCreated {
    pub status: WalletStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phrase: Option<String>,
}

/// One Portfolio chart point: every venue's latest known equity summed.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct EquityPoint {
    /// Unix ms.
    pub time: i64,
    pub total_equity_usd: f64,
    pub u_pnl: f64,
    pub venues: Vec<VenueEquity>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct VenueEquity {
    pub venue: desk_model::VenueId,
    pub equity_usd: f64,
}

/// Touch ID policy. JSON: `{"mode":"every_trade"}` | `{"mode":"session","minutes":30}`
/// (`null` = until quit). The saved file is read as `TouchIdMode`, which also accepts the old
/// `window` pref.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum SecurityMode {
    EveryTrade,
    /// Idle auto-lock in minutes, 1..=60 (UI offers 15 / 30 / 60), or null = until quit.
    Session {
        minutes: Option<u32>,
    },
}

impl From<TouchIdMode> for SecurityMode {
    fn from(m: TouchIdMode) -> Self {
        match m {
            TouchIdMode::EveryTrade => Self::EveryTrade,
            TouchIdMode::Session { minutes } => Self::Session { minutes },
        }
    }
}

impl From<SecurityMode> for TouchIdMode {
    fn from(m: SecurityMode) -> Self {
        match m {
            SecurityMode::EveryTrade => Self::EveryTrade,
            SecurityMode::Session { minutes } => Self::Session { minutes },
        }
    }
}

/// `session_status`. `lockAt` (unix ms) = last activity + auto-lock; absent when locked or
/// until quit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields)]
pub struct SessionStatus {
    pub unlocked: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lock_at: Option<i64>,
}

impl From<desk_signer::SessionStatus> for SessionStatus {
    fn from(s: desk_signer::SessionStatus) -> Self {
        let ms = |t: std::time::SystemTime| {
            t.duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64)
        };
        Self {
            unlocked: s.unlocked,
            lock_at: s.lock_at.map(ms),
        }
    }
}
