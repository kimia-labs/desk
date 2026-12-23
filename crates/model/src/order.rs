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
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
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
    /// Rests off-book until `trigger_price` trades, then sends a limit at `limit_price`
    /// (stop limit) or a market order (stop market, `limit_price` None). Which side of the
    /// current price the trigger sits on is the venue's check.
    Stop {
        #[cfg_attr(feature = "ts", ts(type = "string"))]
        trigger_price: Decimal,
        #[cfg_attr(feature = "ts", ts(as = "Option<String>", optional = nullable))]
        limit_price: Option<Decimal>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_kind_fields_are_camel_case() {
        let v = serde_json::to_value(OrderKind::Market {
            slippage_bps: Some(50),
        })
        .unwrap();
        assert_eq!(v, serde_json::json!({"type": "market", "slippageBps": 50}));
        let k: OrderKind = serde_json::from_value(
            serde_json::json!({"type": "limit", "price": "1.5", "tif": "post_only"}),
        )
        .unwrap();
        assert_eq!(
            k,
            OrderKind::Limit {
                price: Decimal::new(15, 1),
                tif: TimeInForce::PostOnly
            }
        );
    }

    #[test]
    fn stop_kind_round_trips_with_optional_limit() {
        let stop_limit = OrderKind::Stop {
            trigger_price: Decimal::new(105, 0),
            limit_price: Some(Decimal::new(1055, 1)),
        };
        let v = serde_json::to_value(&stop_limit).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"type": "stop", "triggerPrice": "105", "limitPrice": "105.5"})
        );
        assert_eq!(serde_json::from_value::<OrderKind>(v).unwrap(), stop_limit);
        let stop_market: OrderKind =
            serde_json::from_value(serde_json::json!({"type": "stop", "triggerPrice": "99"}))
                .unwrap();
        assert_eq!(
            stop_market,
            OrderKind::Stop {
                trigger_price: Decimal::new(99, 0),
                limit_price: None
            }
        );
    }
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
    /// Perps only. Attached to the position this order opens. Fires on last trade price
    /// (Pacifica default) or mark price (Phoenix).
    #[serde(default)]
    pub take_profit: Option<TpSl>,
    #[serde(default)]
    pub stop_loss: Option<TpSl>,
}

/// A TWAP the venue runs itself (Hyperliquid), as opposed to Desk's own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields = nullable))]
pub struct TwapRequest {
    pub symbol: String,
    pub side: OrderSide,
    /// Base units.
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub size: Decimal,
    pub minutes: u32,
    pub reduce_only: bool,
    /// Uneven time between slices.
    pub randomize: bool,
    /// Perps only; unchanged when None.
    pub leverage: Option<u32>,
}

/// One take-profit or stop-loss leg. Always closes the whole position (reduce-only).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields = nullable))]
pub struct TpSl {
    #[cfg_attr(feature = "ts", ts(type = "string"))]
    pub trigger_price: Decimal,
    /// Limit price once triggered; None = market (venue slippage default).
    #[cfg_attr(feature = "ts", ts(as = "Option<String>"))]
    pub limit_price: Option<Decimal>,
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
