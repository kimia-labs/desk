use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// Perps: Buy = long / close short, Sell = short / close long.
/// Predictions: Buy / Sell shares of `OrderRequest::outcome`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum OrderSide {
    Buy,
    Sell,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum TimeInForce {
    Gtc,
    Ioc,
    PostOnly,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum OrderKind {
    /// `slippage_bps` ignored where the venue sets price itself (Jupiter Predict).
    Market {
        #[cfg_attr(feature = "ts", ts(optional = nullable))]
        slippage_bps: Option<u32>,
    },
    Limit {
        #[cfg_attr(feature = "ts", ts(type = "string"))]
        price: Decimal,
        tif: TimeInForce,
    },
}

/// Venues round to their tick/lot; a request that can't be rounded safely is rejected locally.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "unit", content = "value", rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum Size {
    /// Perps: base units (SOL). Predictions: shares.
    Base(#[cfg_attr(feature = "ts", ts(type = "string"))] Decimal),
    /// Notional in USD (prediction buys).
    Usd(#[cfg_attr(feature = "ts", ts(type = "string"))] Decimal),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields = nullable))]
pub struct OrderRequest {
    /// Set by the app, unique per order. Used to reconcile after `Error::Unknown`.
    pub client_id: String,
    /// Canonical symbol (perps) or market id (predictions).
    pub symbol: String,
    pub side: OrderSide,
    /// Predictions only: Side::Yes / Side::No.
    pub outcome: Option<crate::Side>,
    pub kind: OrderKind,
    pub size: Size,
    pub reduce_only: bool,
    /// Perps only; venue default when None.
    pub leverage: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum OrderStatus {
    Filled,
    PartiallyFilled,
    /// Resting on the book.
    Open,
    /// Accepted, waiting on venue/keeper (Jupiter Predict). Not cancellable there.
    Pending,
    Cancelled,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct OrderResult {
    pub client_id: String,
    pub venue_order_id: Option<String>,
    pub status: OrderStatus,
    pub filled_size: f64,
    pub avg_price: Option<f64>,
    /// On-chain venues.
    pub tx_signature: Option<String>,
    /// Rejection / info text for the toast.
    pub message: Option<String>,
}
