use serde::{Deserialize, Serialize};

/// Which venue. Serialized as "pacifica" | "phoenix" | "jupiter_predict" | "hyperliquid" | "solana".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum VenueId {
    Pacifica,
    Phoenix,
    JupiterPredict,
    Hyperliquid,
    /// Spot tokens: a data venue served by desk-server; it never takes orders there.
    Solana,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum VenueStatus {
    Ok,
    Stale,
    Disconnected,
    NeedsKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum MarketKind {
    Perp,
    Prediction,
    Spot,
}

/// Perps: long | short. Predictions: the outcome held, yes | no.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Side {
    Long,
    Short,
    Yes,
    No,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct Position {
    pub venue: VenueId,
    pub kind: MarketKind,
    /// Canonical coin for perps ("SOL"), market id for predictions.
    pub symbol: String,
    pub side: Side,
    /// Perps: base units. Predictions: shares.
    pub size: f64,
    /// Perps: USD price. Predictions: price per share 0–1.
    pub entry: f64,
    pub mark: f64,
    pub u_pnl: f64,
    pub margin: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub liq_px: Option<f64>,
    pub equity_usd: f64,
    /// Predictions: resolved in the holder's favour and not yet claimed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claimable: Option<bool>,
    /// Predictions: on-chain position account (Jupiter Predict position PDA), used for claim / sell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_pubkey: Option<String>,
    /// Perps: active take-profit / stop-loss trigger prices on this position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub take_profit: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_loss: Option<f64>,
    /// Perps: None = the venue doesn't say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_mode: Option<MarginMode>,
}

/// Cross: the whole account backs the position. Isolated: only the margin set aside for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum MarginMode {
    Cross,
    Isolated,
}

/// A token held in a venue's spot account. Never a position: no side, margin or liquidation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct SpotBalance {
    /// "HYPE", "USDC".
    pub token: String,
    pub total: f64,
    /// Part of `total` held by open orders (or, on a unified account, by positions).
    pub held: f64,
    /// None when Desk has no price for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    /// The venue's own market that sells it for dollars.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
}

/// Money that only backs one group of a venue's markets: Hyperliquid keeps a separate balance per
/// builder-deployed exchange, whose markets are named "group:COIN".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MarginPool {
    pub group: String,
    pub equity_usd: f64,
    pub available_usd: f64,
}

/// A TWAP the venue itself runs: it goes on while Desk is closed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct VenueTwap {
    pub venue: VenueId,
    pub id: String,
    pub symbol: String,
    pub side: crate::OrderSide,
    pub size: f64,
    pub filled: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_price: Option<f64>,
    pub minutes: u32,
    pub reduce_only: bool,
    /// Unix ms.
    pub started_at: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum OpenOrderType {
    #[default]
    Limit,
    Market,
    StopMarket,
    StopLimit,
    TakeProfitMarket,
    TakeProfitLimit,
}

impl OpenOrderType {
    /// Trigger (stop / take-profit) orders; venues cancel these through a separate path.
    pub fn is_trigger(self) -> bool {
        !matches!(self, Self::Limit | Self::Market)
    }
}

/// A resting (perps) or pending (Jupiter Predict) order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct OpenOrder {
    pub venue: VenueId,
    pub symbol: String,
    pub side: crate::OrderSide,
    /// Predictions only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Side>,
    /// None for market/pending orders.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
    /// Remaining size (base units / shares).
    pub size: f64,
    pub status: crate::OrderStatus,
    #[serde(default)]
    pub order_type: OpenOrderType,
    /// Trigger orders: the price that fires them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger_price: Option<f64>,
    /// Can only close a position. A trigger order without it OPENS one.
    #[serde(default)]
    pub reduce_only: bool,
    /// What a replacement must carry over. None = not known, so it can't be re-placed safely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms: Option<OrderTerms>,
    pub venue_order_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Unix ms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<i64>,
}

/// The parts of a resting limit that its price and size don't show.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields = nullable))]
pub struct OrderTerms {
    pub post_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub take_profit: Option<crate::TpSl>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_loss: Option<crate::TpSl>,
}

impl OpenOrder {
    /// A take-profit / stop-loss guarding a position, as opposed to a stop that opens one.
    pub fn is_protective(&self) -> bool {
        self.reduce_only && self.order_type.is_trigger()
    }
}

/// One own trade execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct Fill {
    pub id: String,
    pub venue: VenueId,
    pub symbol: String,
    pub side: crate::OrderSide,
    pub price: f64,
    pub size: f64,
    pub fee_usd: f64,
    /// Realized PnL when the venue reports it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pnl_usd: Option<f64>,
    /// Unix ms.
    pub at: i64,
    /// The venue's id of the order it filled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_id: Option<String>,
    /// On-chain venues.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_sig: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct VenueAccount {
    pub venue: VenueId,
    pub status: VenueStatus,
    pub equity_usd: f64,
    pub u_pnl: f64,
    pub positions: Vec<Position>,
    #[serde(default)]
    pub open_orders: Vec<OpenOrder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collateral_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margin_used_usd: Option<f64>,
    /// Venues with a spot side (Hyperliquid).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(as = "Option<Vec<SpotBalance>>", optional))]
    pub balances: Vec<SpotBalance>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(as = "Option<Vec<MarginPool>>", optional))]
    pub pools: Vec<MarginPool>,
    /// Running TWAPs the venue works itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "ts", ts(as = "Option<Vec<VenueTwap>>", optional))]
    pub twaps: Vec<VenueTwap>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Desk {
    pub total_equity_usd: f64,
    pub u_pnl: f64,
    pub venues: Vec<VenueAccount>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct Market {
    /// Unique: "{venue}:{symbol}".
    pub id: String,
    pub venue: VenueId,
    pub kind: MarketKind,
    /// Canonical coin for perps ("SOL"), market id for predictions.
    pub symbol: String,
    /// Venue display name: "SOL-PERP", or the question for predictions.
    pub name: String,
    /// Decimals shown for prices.
    pub decimals: u32,
    pub tick: f64,
    /// Size step (base units). Absent for predictions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lot: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_size: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_leverage: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    /// Isolated-margin only: some Phoenix and Hyperliquid builder perps.
    #[serde(default)]
    pub isolated_only: bool,
    /// Smallest opening order in USD notional, where the venue has one (Pacifica).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_notional_usd: Option<f64>,
    /// Venue fees and maintenance margin (perps), for backtests and estimates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub costs: Option<Costs>,
    /// Spot: token mint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// Spot: primary pool, the one price source for ticker, chart and stream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Spot: CoinGecko coin id, when the token is listed there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coin_id: Option<String>,
    /// Spot: DEX of the primary pool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dex: Option<String>,
}

/// Fractions of notional: 0.0004 = 4 bps.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Costs {
    pub taker_fee: f64,
    pub maker_fee: f64,
    /// Equity below `maint_margin × notional` gets liquidated.
    pub maint_margin: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MarketRef {
    pub venue: VenueId,
    /// Canonical coin for perps, market id for predictions, mint for spot.
    pub symbol: String,
}

impl Market {
    pub fn make_id(venue: VenueId, symbol: &str) -> String {
        format!("{}:{symbol}", venue.as_str())
    }
}

impl VenueId {
    pub fn as_str(self) -> &'static str {
        match self {
            VenueId::Pacifica => "pacifica",
            VenueId::Phoenix => "phoenix",
            VenueId::JupiterPredict => "jupiter_predict",
            VenueId::Hyperliquid => "hyperliquid",
            VenueId::Solana => "solana",
        }
    }

    pub fn is_perp(self) -> bool {
        matches!(
            self,
            VenueId::Pacifica | VenueId::Phoenix | VenueId::Hyperliquid
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct Ticker {
    pub market_id: String,
    /// Perps: USD top-of-book mid once streamed (else mark). Predictions: Yes price 0–1.
    /// Spot: `base_token_price_usd` of the primary pool (`Market.pool`).
    pub last: f64,
    /// Perps mark price (funding, uPnL, liquidation). None for predictions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<f64>,
    /// Fraction: 0.0076 = +0.76%.
    pub change24h: f64,
    /// None until known. Pacifica/Phoenix: from cached 1h candles; Jupiter: never.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub high24h: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub low24h: Option<f64>,
    /// None when the venue doesn't provide it (Jupiter Predict).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume24h: Option<f64>,
    /// Perps only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_interest_usd: Option<f64>,
    /// Hourly funding as a fraction, perps only. Positive = longs pay shorts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub funding_long: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub funding_short: Option<f64>,
    /// Oracle / index price, perps only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_price: Option<f64>,
    /// Unix ms of the next funding settlement. None when the venue has no published schedule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_funding_at: Option<i64>,
    /// Spot: real market cap only, never FDV (that is `fdv_usd`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market_cap_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fdv_usd: Option<f64>,
    /// Spot: primary pool reserve, USD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub liquidity_usd: Option<f64>,
    /// Unix ms.
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Level {
    pub price: f64,
    pub size: f64,
    pub venue: VenueId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Book {
    /// Best first.
    pub bids: Vec<Level>,
    /// Best first.
    pub asks: Vec<Level>,
    /// Unix ms.
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Candle {
    /// Unix seconds, bar open.
    pub time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

/// One settled funding rate (Funding chart tab).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FundingRate {
    /// Unix ms of settlement.
    pub time: i64,
    /// Hourly, as a fraction. Positive = longs pay shorts.
    pub rate: f64,
}

/// Own fills from a point in time on, read page by page.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FillHistory {
    /// Any order.
    pub fills: Vec<Fill>,
    /// Unix ms: no fill since then is missing. Later than asked when the venue keeps no more.
    pub complete_from: i64,
}

/// Money that came into (positive) or left (negative) an own venue account: deposits,
/// withdrawals and transfers to or from other accounts, not trading results.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Transfer {
    pub kind: TransferKind,
    /// USD when it moved.
    pub usd: f64,
    pub asset: String,
    /// Of `asset`, signed like `usd`.
    pub amount: f64,
    /// Unix ms.
    pub at: i64,
    /// The venue's transaction id (a Solana signature or a Hyperliquid hash), when it gives one.
    pub tx: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum TransferKind {
    Deposit,
    Withdrawal,
    /// Between accounts on the venue.
    Internal,
}

/// One funding settlement on an own position.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FundingPayment {
    pub symbol: String,
    /// USD; positive = received.
    pub payout_usd: f64,
    /// Position size it was paid on, base units (unsigned).
    pub position_size: f64,
    /// Unix ms.
    pub at: i64,
}

/// One public print (tape row).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct Trade {
    pub price: f64,
    /// Base units.
    pub size: f64,
    /// Taker side.
    pub side: crate::OrderSide,
    /// Unix ms.
    pub time: i64,
    /// Venue flagged it a liquidation (Pacifica only; others always false).
    pub liquidation: bool,
    /// Spot: notional in USD.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
    /// Spot: the transaction's fee payer (`tx_from_address`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trader: Option<String>,
    /// Spot: transaction signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PredictionOutcome {
    pub market_id: String,
    pub label: String,
}

/// Prediction order preview: the live book walked for the size, plus the venue's fees.
/// Buys are sized by deposit (fees come out of it); sells by contracts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PredictionQuote {
    /// Contracts bought or sold.
    pub contracts: f64,
    /// Average fill price of the chosen outcome, 0–1.
    pub avg_price: f64,
    /// contracts × avg_price.
    pub notional_usd: f64,
    /// Jupiter's fee (2% of notional).
    pub protocol_fee_usd: f64,
    /// Polymarket's taker fee (rate × contracts × p × (1 − p)).
    pub venue_fee_usd: f64,
    pub fee_usd: f64,
    /// Buy: USD spent (notional + fees; the rest of the deposit is refunded).
    /// Sell: USD received (notional − fees).
    pub total_usd: f64,
    /// Average vs best price, basis points, ≥ 0.
    pub slippage_bps: f64,
    /// $1 per contract if the outcome wins.
    pub max_payout_usd: f64,
    /// Book too thin for the full size: the quote covers what is there.
    pub partial: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PredictionEvent {
    pub id: String,
    pub title: String,
    pub category: String,
    /// Unix ms.
    pub ends_at: i64,
    pub volume_usd: f64,
    pub source: String,
    pub outcomes: Vec<PredictionOutcome>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// JSON must match client/src/model.ts exactly.
    #[test]
    fn json_matches_ts_model() {
        let acct = VenueAccount {
            venue: VenueId::JupiterPredict,
            status: VenueStatus::NeedsKey,
            equity_usd: 1.5,
            u_pnl: -0.25,
            positions: vec![Position {
                venue: VenueId::JupiterPredict,
                kind: MarketKind::Prediction,
                symbol: "m1".into(),
                side: Side::Yes,
                size: 10.0,
                entry: 0.4,
                mark: 0.5,
                u_pnl: 1.0,
                margin: 0.0,
                liq_px: None,
                equity_usd: 5.0,
                claimable: Some(true),
                position_pubkey: Some("Pos1".into()),
                take_profit: None,
                stop_loss: None,
                margin_mode: None,
            }],
            open_orders: vec![],
            collateral_usd: None,
            available_usd: Some(2.0),
            margin_used_usd: None,
            balances: vec![],
            pools: vec![],
            twaps: vec![],
        };
        let v = serde_json::to_value(&acct).unwrap();
        assert_eq!(v["venue"], "jupiter_predict");
        assert_eq!(v["status"], "needs_key");
        assert_eq!(v["equityUsd"], 1.5);
        assert_eq!(v["uPnl"], -0.25);
        assert_eq!(v["availableUsd"], 2.0);
        assert!(v.get("collateralUsd").is_none());
        let p = &v["positions"][0];
        assert_eq!(p["kind"], "prediction");
        assert_eq!(p["side"], "yes");
        assert!(p.get("liqPx").is_none());
        assert_eq!(p["claimable"], true);
        assert_eq!(p["positionPubkey"], "Pos1");
        assert_eq!(v["openOrders"], serde_json::json!([]));
        assert_eq!(Market::make_id(VenueId::Phoenix, "SOL"), "phoenix:SOL");
    }

    #[test]
    fn solana_is_a_data_venue() {
        assert_eq!(VenueId::Solana.as_str(), "solana");
        let json = serde_json::to_string(&VenueId::Solana).unwrap();
        assert_eq!(json, r#""solana""#);
        assert_eq!(
            serde_json::from_str::<VenueId>(&json).unwrap(),
            VenueId::Solana
        );
        assert!(!VenueId::Solana.is_perp());
        assert!(VenueId::Pacifica.is_perp() && VenueId::Phoenix.is_perp());
        assert!(!VenueId::JupiterPredict.is_perp());
    }

    fn spot_market() -> Market {
        Market {
            id: Market::make_id(VenueId::Solana, "Mint1"),
            venue: VenueId::Solana,
            kind: MarketKind::Spot,
            symbol: "Mint1".into(),
            name: "BONK-SPOT".into(),
            decimals: 8,
            tick: 1e-8,
            lot: None,
            min_size: None,
            max_leverage: None,
            event_id: None,
            isolated_only: false,
            min_notional_usd: None,
            costs: None,
            address: None,
            pool: None,
            image: None,
            coin_id: None,
            dex: None,
        }
    }

    #[test]
    fn spot_fields_skip_when_none() {
        let spot_keys = ["address", "pool", "image", "coinId", "dex"];
        let bare = serde_json::to_value(spot_market()).unwrap();
        for key in spot_keys {
            assert!(bare.get(key).is_none(), "{key} serialized while None");
        }
        let full = serde_json::to_value(Market {
            address: Some("Mint1".into()),
            pool: Some("Pool1".into()),
            image: Some("https://assets.geckoterminal.com/x.png".into()),
            coin_id: Some("bonk".into()),
            dex: Some("raydium".into()),
            ..spot_market()
        })
        .unwrap();
        for key in spot_keys {
            assert!(full.get(key).is_some(), "{key} missing when set");
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct NewsItem {
    pub id: String,
    pub source: String,
    pub title: String,
    pub url: String,
    pub coins: Vec<String>,
    /// Unix ms.
    pub published_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum CalendarKind {
    Earnings,
    /// Holiday close / early close.
    MarketHours,
    /// Prediction event end.
    Resolution,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CalendarEvent {
    pub id: String,
    pub kind: CalendarKind,
    pub title: String,
    pub symbols: Vec<String>,
    /// Unix ms. Date-only events (earnings, hours) = 00:00 UTC of that day.
    pub at: i64,
    pub source: String,
}

/// Rounding slack when exits are compared with the position they close.
const WHOLE_POSITION: f64 = 0.999;

/// The level by which the whole position is closed, from `(trigger, size)` rows. Entries bring
/// exits for their own size only, so it can take several; None when part stays unguarded.
pub fn covering_level(mut rows: Vec<(f64, f64)>, size: f64, from_above: bool) -> Option<f64> {
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    if from_above {
        rows.reverse();
    }
    let mut covered = 0.0;
    rows.into_iter().find_map(|(level, s)| {
        covered += s;
        (covered >= size * WHOLE_POSITION).then_some(level)
    })
}
