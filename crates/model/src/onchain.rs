//! Onchain (CoinGecko / GeckoTerminal) and spot app contracts. Pure data.
//! Times are unix seconds, except `PoolTrade.at`, which is unix ms.

use serde::{Deserialize, Serialize};

use crate::{Decimal, Market, MarketRef, OrderSide, Size, VenueId};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct SpotHit {
    pub mint: String,
    pub symbol: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    pub pool: String,
    pub dex: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquidity_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume24h_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool_created_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct TokenOverview {
    pub market: Market,
    pub price_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change24h: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fdv_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_cap_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquidity_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume24h_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_created_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launchpad: Option<LaunchpadState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coin_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct LaunchpadState {
    pub graduation_pct: f64,
    pub completed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub migrated_pool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_pool: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Flag {
    Yes,
    No,
    Unknown,
}

/// Whether `TokenSafety.top10_pct` counts liquidity-pool holders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Top10Basis {
    ExPools,
    InclPools,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct TokenSafety {
    pub mint: String,
    pub mint_authority: Flag,
    pub freeze_authority: Flag,
    pub honeypot: Flag,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_nsfw: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dev_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dev_holding_pct: Option<f64>,
    pub dev_sold: Flag,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holders: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top10_pct: Option<f64>,
    pub top10_basis: Top10Basis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gt_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_age_secs: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquidity_usd: Option<f64>,
    pub checked_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum PoolType {
    Cpmm,
    Clmm,
    Dlmm,
    Curve,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct PoolInfo {
    pub address: String,
    pub dex: String,
    pub name: String,
    pub base_mint: String,
    pub base_symbol: String,
    pub quote_mint: String,
    pub quote_symbol: String,
    pub price_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserve_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fdv_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume24h_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change24h: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub txns24h: Option<Txns>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee_frac: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launchpad: Option<LaunchpadState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gt_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool_type: Option<PoolType>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Txns {
    pub buys: u32,
    pub sells: u32,
    pub buyers: u32,
    pub sellers: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PoolStats {
    pub pool: String,
    pub windows: Vec<PoolWindow>,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PoolWindow {
    pub window: String,
    pub buys: u32,
    pub sells: u32,
    pub buyers: u32,
    pub sellers: u32,
    pub buy_usd: f64,
    pub sell_usd: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum LaunchKind {
    LaunchpadNew,
    LaunchpadGraduated,
    DexNew,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct LaunchEvent {
    pub kind: LaunchKind,
    pub mint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_pool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dex: Option<String>,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct GraduationRow {
    pub pool: PoolInfo,
    pub graduation_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PoolTrade {
    pub tx: String,
    pub pool: String,
    pub side: OrderSide,
    pub price_usd: f64,
    pub amount_base: f64,
    pub usd: f64,
    pub trader: String,
    /// Unix ms.
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct Holder {
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub pct: f64,
    pub amount: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_pool: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct TokenHolders {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    pub top: Vec<Holder>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub distribution: Option<HolderDistribution>,
    pub history: Vec<CountPoint>,
}

/// Percent of supply held by each holder-rank bucket.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HolderDistribution {
    pub top10: f64,
    pub top11to20: f64,
    pub top21to40: f64,
    pub rest: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CountPoint {
    pub at: i64,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct TopTrader {
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub realized_pnl_usd: f64,
    pub unrealized_pnl_usd: f64,
    pub balance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_buy_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_sell_usd: Option<f64>,
    pub buys: u32,
    pub sells: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct WalletHolding {
    pub mint: String,
    pub symbol: String,
    pub name: String,
    pub amount: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct WalletHoldings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_value_usd: Option<f64>,
    pub rows: Vec<WalletHolding>,
}

/// All-time, as CoinGecko reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct WalletPnl {
    pub address: String,
    pub realized_usd: f64,
    pub unrealized_usd: f64,
    pub tokens: Vec<WalletTokenPnl>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct WalletTokenPnl {
    pub mint: String,
    pub symbol: String,
    pub realized_usd: f64,
    pub unrealized_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_buy_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_sell_usd: Option<f64>,
    pub bought_usd: f64,
    pub sold_usd: f64,
    pub buys: u32,
    pub sells: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct WalletTrade {
    pub tx: String,
    pub pool: String,
    pub dex: String,
    pub kind: OrderSide,
    pub from_mint: String,
    pub to_mint: String,
    pub from_amount: f64,
    pub to_amount: f64,
    pub usd: f64,
    pub at: i64,
    pub anomalous: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct WalletTradesPage {
    pub rows: Vec<WalletTrade>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

/// Where `DerivTicker.interval_hours` came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum IntervalSource {
    Venue,
    Table,
    Assumed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct DerivTicker {
    pub exchange: String,
    pub symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coin_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rwa_id: Option<String>,
    pub price: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis_cg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub funding_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub funding_apr: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_hours: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval_source: Option<IntervalSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_interest_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume24h_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_traded_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct DerivSnapshot {
    pub at: i64,
    pub exchange: String,
    pub symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub funding_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub funding_apr: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_interest_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis_cg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum RefSource {
    Phoenix,
    Pacifica,
    CgIndex,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct RwaQuote {
    pub rwa_id: String,
    pub name: String,
    pub asset_type: String,
    pub mint: String,
    pub token_symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_price_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_price_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_source: Option<RefSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub premium: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_open: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquidity_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume24h_usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct SectorMove {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_cap_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change24h: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume24h_usd: Option<f64>,
    pub top3: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct Insight {
    pub title: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct CohortPool {
    pub mint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_pool: Option<String>,
    pub pool: String,
    pub dex: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graduated_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CohortPools {
    pub recorded_since: i64,
    pub pools: Vec<CohortPool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct CoinRef {
    pub id: String,
    pub symbol: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub solana_mint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SpotQuoteRequest {
    pub mint: String,
    pub side: OrderSide,
    pub size: Size,
    pub slippage_bps: u32,
    /// What a buy pays with and a sell pays out. Absent: USDC.
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<SpotMoney>"))]
    pub money: SpotMoney,
    /// A buy that spends exactly this much of `money`; `size` is not used then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "string"))]
    pub spend: Option<Decimal>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum SpotMoney {
    #[default]
    Usdc,
    Sol,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SpotQuote {
    pub in_mint: String,
    pub out_mint: String,
    pub in_amount: f64,
    pub out_amount: f64,
    pub in_usd: f64,
    pub out_usd: f64,
    pub ref_px: f64,
    /// All-in cost of the swap, USD.
    pub cost_usd: f64,
    /// Jupiter's value, verbatim: display only, never used in math.
    pub price_impact_pct: String,
    pub route_label: String,
    pub quote_id: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum LpProtocol {
    Orca,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct LpPosition {
    pub protocol: LpProtocol,
    pub pool: String,
    pub position_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower_px: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper_px: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_range: Option<bool>,
    pub amount_base: f64,
    pub amount_quote: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fees_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_px: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deposited_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct JournalEntry {
    pub id: String,
    /// Public key of the wallet that sent it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallet: Option<String>,
    pub at: i64,
    pub venue: VenueId,
    pub market: MarketRef,
    pub side: OrderSide,
    pub size: f64,
    pub fill_px: f64,
    /// 0 = not known.
    pub fee: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_mid: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_mark: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_sig: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_time: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<SpotQuote>,
    /// Submit to the venue's answer (see `SentOrder`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

#[cfg(test)]
mod tests {
    use serde::de::DeserializeOwned;
    use serde_json::{Value, json};

    use super::*;

    fn round_trip<T: Serialize + DeserializeOwned>(sample: Value) -> Value {
        let parsed: T = serde_json::from_value(sample).expect("sample parses");
        serde_json::to_value(parsed).expect("serializes")
    }

    const MINT: &str = "So11111111111111111111111111111111111111112";
    const POOL: &str = "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE";

    fn launchpad() -> Value {
        json!({"graduationPct": 87.5, "completed": true, "completedAt": 1_765_000_000,
               "migratedPool": POOL, "curvePool": "curve1"})
    }

    fn pool_info() -> Value {
        json!({"address": POOL, "dex": "raydium", "name": "SOL / USDC", "baseMint": MINT,
               "baseSymbol": "SOL", "quoteMint": "usdc", "quoteSymbol": "USDC", "priceUsd": 142.5,
               "reserveUsd": 1.5e7, "fdvUsd": 8.1e10, "volume24hUsd": 3.2e6, "change24h": -0.012,
               "txns24h": {"buys": 10, "sells": 7, "buyers": 5, "sellers": 4},
               "createdAt": 1_700_000_000, "feeFrac": 0.0025, "launchpad": launchpad(),
               "gtScore": 91.7, "poolType": "clmm"})
    }

    fn market() -> Value {
        json!({"id": "solana:mint", "venue": "solana", "kind": "spot", "symbol": "mint",
               "name": "BONK-SPOT", "decimals": 8, "tick": 0.5, "isolatedOnly": false})
    }

    fn spot_quote() -> Value {
        json!({"inMint": "usdc", "outMint": MINT, "inAmount": 100.5, "outAmount": 0.7,
               "inUsd": 100.5, "outUsd": 99.8, "refPx": 142.5, "costUsd": 0.7,
               "priceImpactPct": "0.0012", "routeLabel": "Raydium CLMM", "quoteId": "q1",
               "expiresAt": 1_765_000_030})
    }

    /// DTO name, its `round_trip`, a camelCase sample with every field set.
    type Sample = (&'static str, fn(Value) -> Value, Value);

    fn samples() -> Vec<Sample> {
        vec![
            (
                "SpotHit",
                round_trip::<SpotHit>,
                json!({"mint": MINT, "symbol": "SOL",
                "name": "Wrapped SOL", "image": "https://assets.geckoterminal.com/x", "pool": POOL,
                "dex": "raydium", "priceUsd": 142.5, "liquidityUsd": 1.5e7, "volume24hUsd": 3.2e6,
                "poolCreatedAt": 1_700_000_000}),
            ),
            (
                "TokenOverview",
                round_trip::<TokenOverview>,
                json!({"market": market(),
                "priceUsd": 142.5, "change24h": 0.03, "fdvUsd": 8.1e10, "marketCapUsd": 7.2e10,
                "liquidityUsd": 1.5e7, "volume24hUsd": 3.2e6, "tokenCreatedAt": 1_700_000_000,
                "launchpad": launchpad(), "coinId": "solana"}),
            ),
            ("LaunchpadState", round_trip::<LaunchpadState>, launchpad()),
            (
                "TokenSafety",
                round_trip::<TokenSafety>,
                json!({"mint": MINT,
                "mintAuthority": "no", "freezeAuthority": "no", "honeypot": "unknown",
                "isNsfw": false, "devAddress": "dev1", "devHoldingPct": 2.5, "devSold": "yes",
                "holders": 1234, "top10Pct": 31.5, "top10Basis": "ex_pools", "gtScore": 19.7,
                "tokenAgeSecs": 86_400, "liquidityUsd": 5_000.5, "checkedAt": 1_765_000_000}),
            ),
            ("PoolInfo", round_trip::<PoolInfo>, pool_info()),
            (
                "Txns",
                round_trip::<Txns>,
                json!({"buys": 1, "sells": 2, "buyers": 1, "sellers": 2}),
            ),
            (
                "PoolStats",
                round_trip::<PoolStats>,
                json!({"pool": POOL, "at": 1_765_000_000,
                "windows": [{"window": "m5", "buys": 3, "sells": 1, "buyers": 2, "sellers": 1,
                             "buyUsd": 120.5, "sellUsd": 40.25}]}),
            ),
            (
                "LaunchEvent",
                round_trip::<LaunchEvent>,
                json!({"kind": "launchpad_graduated",
                "mint": MINT, "name": "Estate", "symbol": "EST", "pool": POOL, "fromPool": "curve1",
                "dex": "pumpswap", "at": 1_765_000_000}),
            ),
            (
                "GraduationRow",
                round_trip::<GraduationRow>,
                json!({"pool": pool_info(),
                "graduationPct": 64.5, "completedAt": 1_765_000_000}),
            ),
            (
                "PoolTrade",
                round_trip::<PoolTrade>,
                json!({"tx": "sig1", "pool": POOL,
                "side": "buy", "priceUsd": 142.5, "amountBase": 0.5, "usd": 71.25,
                "trader": "wallet1", "at": 1_765_000_000_123_i64}),
            ),
            (
                "TokenHolders",
                round_trip::<TokenHolders>,
                json!({"count": 1234,
                "top": [{"address": "h1", "label": "Raydium", "pct": 12.5, "amount": 1.5e6,
                         "usd": 2_000.5, "isPool": true}],
                "distribution": {"top10": 31.5, "top11to20": 8.5, "top21to40": 6.5, "rest": 53.5},
                "history": [{"at": 1_765_000_000, "count": 1200}]}),
            ),
            (
                "TopTrader",
                round_trip::<TopTrader>,
                json!({"address": "t1", "label": "whale",
                "realizedPnlUsd": 1.5, "unrealizedPnlUsd": 0.25, "balance": 76.5,
                "avgBuyUsd": 0.5, "avgSellUsd": 35.5, "buys": 1, "sells": 1}),
            ),
            (
                "WalletHoldings",
                round_trip::<WalletHoldings>,
                json!({"totalValueUsd": 1_500.5,
                "rows": [{"mint": MINT, "symbol": "SOL", "name": "Wrapped SOL", "amount": 10.5,
                          "priceUsd": 142.5, "valueUsd": 1_496.25}]}),
            ),
            (
                "WalletPnl",
                round_trip::<WalletPnl>,
                json!({"address": "w1", "realizedUsd": 10.5,
                "unrealizedUsd": -2.5, "tokens": [{"mint": MINT, "symbol": "SOL",
                "realizedUsd": 10.5, "unrealizedUsd": -2.5, "avgBuyUsd": 130.5, "avgSellUsd": 150.5,
                "boughtUsd": 500.5, "soldUsd": 300.5, "buys": 3, "sells": 2}]}),
            ),
            (
                "WalletTradesPage",
                round_trip::<WalletTradesPage>,
                json!({"next": "cursor2",
                "rows": [{"tx": "sig1", "pool": POOL, "dex": "orca", "kind": "sell",
                          "fromMint": MINT, "toMint": "usdc", "fromAmount": 1.5, "toAmount": 213.75,
                          "usd": 213.75, "at": 1_765_000_000, "anomalous": false}]}),
            ),
            (
                "DerivTicker",
                round_trip::<DerivTicker>,
                json!({"exchange": "binance_futures",
                "symbol": "SOLUSDT", "coinId": "solana", "rwaId": "xau", "price": 142.5,
                "indexPrice": 142.25, "basisCg": 0.05, "fundingRate": 0.0001, "fundingApr": 0.1095,
                "intervalHours": 8.0, "intervalSource": "table", "openInterestUsd": 1.5e9,
                "volume24hUsd": 2.5e9, "lastTradedAt": 1_765_000_000}),
            ),
            (
                "DerivSnapshot",
                round_trip::<DerivSnapshot>,
                json!({"at": 1_765_000_000,
                "exchange": "bybit", "symbol": "SOLUSDT", "fundingRate": 0.0001,
                "fundingApr": 0.1095, "openInterestUsd": 1.5e9, "basisCg": 0.05,
                "indexPrice": 142.25, "price": 142.5}),
            ),
            (
                "RwaQuote",
                round_trip::<RwaQuote>,
                json!({"rwaId": "tsla", "name": "Tesla",
                "assetType": "stock", "mint": MINT, "tokenSymbol": "TSLAx", "issuer": "xStocks",
                "tokenPriceUsd": 420.5, "refPriceUsd": 419.5, "refSource": "cg_index",
                "premium": 0.0024, "marketOpen": true, "liquidityUsd": 2.5e5,
                "volume24hUsd": 1.5e5}),
            ),
            (
                "SectorMove",
                round_trip::<SectorMove>,
                json!({"id": "solana-meme-coins",
                "name": "Solana Meme", "marketCapUsd": 1.5e10, "change24h": 0.042,
                "volume24hUsd": 2.5e9, "top3": ["bonk", "wif", "popcat"]}),
            ),
            (
                "Insight",
                round_trip::<Insight>,
                json!({"title": "t", "body": "b",
                "url": "https://example.com", "at": 1_765_000_000}),
            ),
            (
                "CohortPools",
                round_trip::<CohortPools>,
                json!({"recordedSince": 1_764_000_000,
                "pools": [{"mint": MINT, "curvePool": "curve1", "pool": POOL, "dex": "pumpswap",
                           "createdAt": 1_764_000_100, "graduatedAt": 1_764_000_900}]}),
            ),
            (
                "CoinRef",
                round_trip::<CoinRef>,
                json!({"id": "bonk", "symbol": "bonk",
                "name": "Bonk", "image": "https://coin-images.coingecko.com/x",
                "solanaMint": MINT}),
            ),
            (
                "SpotQuoteRequest",
                round_trip::<SpotQuoteRequest>,
                json!({"mint": MINT,
                "side": "buy", "size": {"unit": "usd", "value": "100"}, "slippageBps": 50,
                "money": "sol", "spend": "0.5"}),
            ),
            ("SpotQuote", round_trip::<SpotQuote>, spot_quote()),
            (
                "LpPosition",
                round_trip::<LpPosition>,
                json!({"protocol": "orca", "pool": POOL,
                "positionId": "pos1", "lowerPx": 120.5, "upperPx": 160.5, "inRange": true,
                "amountBase": 1.5, "amountQuote": 200.5, "valueUsd": 414.25, "feesUsd": 1.25,
                "entryPx": 140.5, "depositedUsd": 410.5, "openedAt": 1_764_000_000}),
            ),
            (
                "JournalEntry",
                round_trip::<JournalEntry>,
                json!({"id": "j1", "wallet": "pk1", "at": 1_765_000_000,
                "venue": "solana", "market": {"venue": "solana", "symbol": MINT}, "side": "buy",
                "size": 0.7, "fillPx": 142.75, "fee": 0.05, "preMid": 142.5, "preMark": 142.6,
                "txSig": "sig1", "blockTime": 1_765_000_001, "quote": spot_quote(),
                "notes": "entry", "tags": ["breakout"]}),
            ),
        ]
    }

    #[test]
    fn flag_and_enums_serialize_snake_case() {
        assert_eq!(json!(Flag::Unknown), json!("unknown"));
        assert_eq!(
            json!(LaunchKind::LaunchpadGraduated),
            json!("launchpad_graduated")
        );
        assert_eq!(json!(Top10Basis::ExPools), json!("ex_pools"));
        assert_eq!(json!(PoolType::Clmm), json!("clmm"));
    }

    #[test]
    fn optional_fields_are_omitted() {
        let required = json!({"address": POOL, "dex": "raydium", "name": "SOL / USDC",
            "baseMint": MINT, "baseSymbol": "SOL", "quoteMint": "usdc", "quoteSymbol": "USDC",
            "priceUsd": 142.5});
        let out = round_trip::<PoolInfo>(required.clone());
        assert!(out.get("fdvUsd").is_none(), "{out}");
        assert_eq!(out, required);
    }

    #[test]
    fn a_quote_request_without_money_is_in_usdc() {
        let old = json!({"mint": MINT, "side": "buy",
            "size": {"unit": "usd", "value": "100"}, "slippageBps": 50});
        let req: SpotQuoteRequest = serde_json::from_value(old).unwrap();
        assert_eq!((req.money, req.spend), (SpotMoney::Usdc, None));
    }

    #[test]
    fn round_trip_each_dto() {
        for (name, round_trip, sample) in samples() {
            assert_eq!(round_trip(sample.clone()), sample, "{name}");
        }
    }
}
