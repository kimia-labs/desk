//! Shapes that cross the IPC boundary and are not in desk-model.

use desk_model::{OrderResult, SpotQuote};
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

/// `move_order` once the old order is gone: exactly one of the new order / why there is none.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields)]
pub struct MoveOutcome {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<SentOrder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorDto>,
}

impl From<desk_model::Result<SentOrder>> for MoveOutcome {
    fn from(r: desk_model::Result<SentOrder>) -> Self {
        match r {
            Ok(r) => Self {
                result: Some(r),
                error: None,
            },
            Err(e) => Self {
                result: None,
                error: Some(e.into()),
            },
        }
    }
}

/// The venue's answer and how long it took. On-chain sends include building and confirmation.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SentOrder {
    #[serde(flatten)]
    pub result: OrderResult,
    /// Without the time spent signing, which is where Touch ID waits for the user.
    /// None when it was only confirmed later.
    pub latency_ms: Option<u32>,
    /// Spot swaps: network + priority fee. None = not known; venue fills carry their own fees.
    pub fee_usd: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SwapOutcome {
    Filled,
    /// May still land.
    Pending,
    /// Failed or expired: it never happened and never will.
    Dropped,
}

/// A swap that was sent and not confirmed at the time, looked up again.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SwapCheck {
    pub quote: SpotQuote,
    /// Unix ms.
    pub sent_at: i64,
    pub tx_signature: String,
    pub outcome: SwapOutcome,
    /// With `Filled`.
    pub result: Option<SentOrder>,
    /// Sent by a spot order or copy trading, not from the window.
    pub auto: bool,
}

/// A token in the wallet. `usd` None = no price to trust.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct WalletToken {
    pub mint: String,
    pub amount: f64,
    pub usd: Option<f64>,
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
    /// Linked Hyperliquid account (0x address); its API wallet key signs the trades.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hyperliquid: Option<String>,
    /// Address of an API wallet made here that waits for approval on Hyperliquid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hyperliquid_pending: Option<String>,
    /// Kind `none` only: a wallet still stored in the Keychain after Disconnect.
    /// `wallet_create` ("Connect") reconnects it instead of making a new one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved: Option<String>,
    /// With `saved`: `key` (Export works while disconnected) or `watch_only` (nothing to export).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_kind: Option<WalletKind>,
    /// Every wallet on this Mac, oldest first; the one in use is `active`.
    pub wallets: Vec<WalletInfo>,
    /// `keychain`: made before the encrypted file; the UI offers to move it (`wallet_migrate`).
    pub storage: WalletStorage,
    /// The encrypted file has a password (unlock, export and confirm accept it).
    pub password_set: bool,
    /// Touch ID also opens the encrypted file.
    pub touch_id: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WalletInfo {
    pub id: String,
    pub name: String,
    pub pubkey: String,
    pub kind: WalletKind,
    pub active: bool,
    /// Made here, and its recovery phrase was never confirmed nor its key exported.
    pub needs_backup: bool,
}

/// `hyperliquid_check`: what the venue says about the waiting API wallet, else the linked one.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(
    tag = "state",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
#[ts(optional_fields = nullable)]
pub enum HyperliquidCheck {
    /// Not approved yet (or a wrong address was approved: the venue can't tell).
    Waiting,
    /// `expires_at`: unix ms, None when the venue lists no end.
    Linked {
        wallet: Box<WalletStatus>,
        expires_at: Option<i64>,
    },
    /// Approved by another account than the one linked before: the user decides.
    OtherAccount { account: String },
    /// The approval ended or was removed. A new API wallet is needed.
    Expired,
    /// The address is an account of its own, so it can't be an API wallet.
    Unusable,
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

/// The trader's own Solana RPC, masked: the address may hold a key. None: Desk's own is used.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct OwnRpc {
    pub address: Option<String>,
}

/// Spendable balance of one token. `amount`: exact decimal string.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
pub struct TokenBalance {
    pub amount: String,
    pub decimals: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PriorityLevel {
    Off,
    Auto,
    Fast,
}

/// What a Phoenix transaction pays Solana to land sooner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PhoenixFee {
    Low,
    Normal,
    High,
}

/// What a spot swap may pay validators on top of the base fee. The signed tx never exceeds
/// `max_lamports` (0 when off).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PriorityFee {
    pub level: PriorityLevel,
    pub max_lamports: u32,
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

/// One listed option's implied volatility (Market widget, Volatility view).
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OptionIv {
    /// Venue code, "26MAR27"; expires 08:00 UTC that day.
    pub expiry: String,
    pub strike: f64,
    pub is_call: bool,
    /// Yearly, as a fraction.
    pub iv: f64,
    /// USD price of the coin for this expiry.
    pub forward: f64,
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
    pub u_pnl: f64,
    /// When this venue's values were read (unix ms); older than the point's `time` while another
    /// venue moved.
    pub at: i64,
}

/// A venue's own record of money that wasn't made or lost trading. `None` = the venue doesn't
/// report it or didn't answer: unknown, not zero.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct VenueFlows {
    pub venue: desk_model::VenueId,
    /// Deposits, withdrawals and transfers.
    pub transfers: Option<Vec<desk_model::Transfer>>,
    pub funding: Option<Vec<desk_model::FundingPayment>>,
}

/// Every deposit, withdrawal and move between accounts a venue lists.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct VenueTransfers {
    pub venue: desk_model::VenueId,
    pub transfers: Vec<desk_model::Transfer>,
    /// Unix ms since when none is missing; 0 = since the first one.
    pub from: i64,
    /// Why the list couldn't be read.
    pub problem: Option<String>,
}

/// Own trades and funding on one venue, kept on disk, newest first.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct VenueHistory {
    pub venue: desk_model::VenueId,
    pub fills: Vec<desk_model::Fill>,
    /// Unix ms since when no fill is missing; 0 = since the first one. None: never read.
    pub from: Option<i64>,
    pub funding: Vec<desk_model::FundingPayment>,
    /// The same for `funding`.
    pub funding_from: Option<i64>,
    /// Why the newest rows may be missing: the venue couldn't be read just now.
    pub problem: Option<String>,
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

/// `loss_limit_get`: today's PnL (UTC day) against the daily loss limit.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields = nullable)]
pub struct LossLimit {
    /// None = no limit.
    pub limit_usd: Option<f64>,
    pub pnl_usd: f64,
    /// Reached today: only closing trades go through.
    pub locked: bool,
    /// Unix ms.
    pub resets_at: i64,
    /// Unix ms; set when Desk wasn't open around 00:00 UTC, so open positions count from here.
    pub counted_since: Option<i64>,
    /// Venues the last check couldn't read.
    pub unread: Vec<desk_model::VenueId>,
    /// Close everything when the limit is hit.
    pub flatten: bool,
    /// The saved limit was lost: opening trades wait until the user sets it again.
    pub unreadable: bool,
}

/// `dead_man_get`: Hyperliquid cancels every order when Desk stops renewing this.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields = nullable)]
pub struct DeadManStatus {
    /// None = off.
    pub minutes: Option<u32>,
    /// Quitting leaves it running too.
    pub on_quit: bool,
    /// Unix ms: when the orders go unless Desk renews it. None = not set on the venue now.
    pub cancels_at: Option<i64>,
    /// Why it doesn't work right now.
    pub problem: Option<String>,
}

/// `telegram_get`. The bot token never leaves Rust.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields = nullable)]
pub struct TelegramStatus {
    /// Who alerts go to; None = not connected.
    pub chat: Option<String>,
    /// That chat may send commands.
    pub commands: bool,
    /// Why commands don't arrive right now.
    pub problem: Option<String>,
}

/// `update_check`.
#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields = nullable)]
pub struct UpdateStatus {
    /// False = this build has no update key and address: it never checks.
    pub configured: bool,
    /// Version running now.
    pub current: String,
    pub available: Option<UpdateInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(optional_fields = nullable)]
pub struct UpdateInfo {
    pub version: String,
    /// Plain text.
    pub notes: Option<String>,
}
