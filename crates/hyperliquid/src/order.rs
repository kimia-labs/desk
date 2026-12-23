//! Desk order -> Hyperliquid order. Prices: at most 5 significant figures and
//! `6 - size decimals` decimals (spot: 8), whole numbers always allowed. Sizes: `size decimals`.

use desk_model::{
    Decimal, Error, OrderKind, OrderRequest, OrderSide, Result, Size, TimeInForce, TpSl,
};
use rust_decimal::RoundingStrategy;

use crate::action::Val;
use crate::parse::MarketMeta;

const DEFAULT_SLIPPAGE_BPS: u32 = 50;
const MAX_SLIPPAGE_BPS: u32 = 5_000;
/// Worst fill for market stops and take-profits, the venue's own tolerance: 10%.
const TRIGGER_SLIPPAGE_BPS: u32 = 1_000;

pub(crate) fn reject(code: &str, message: impl Into<String>) -> Error {
    Error::Rejected {
        code: code.into(),
        message: message.into(),
    }
}

/// Client ids are UUIDs: the same 128 bits as a cloid.
pub(crate) fn cloid(client_id: &str) -> Result<String> {
    let hex = client_id.replace('-', "").to_lowercase();
    if hex.len() == 32 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(format!("0x{hex}"))
    } else {
        Err(reject("local_client_id", "client id must be a UUID"))
    }
}

/// Buys round down and sells round up: never a worse price than asked for.
fn price(px: Decimal, m: &MarketMeta, buy: bool) -> Result<Decimal> {
    let side = if buy {
        RoundingStrategy::ToZero
    } else {
        RoundingStrategy::AwayFromZero
    };
    let px = if px >= Decimal::from(10_000) {
        px.round_dp_with_strategy(0, side)
    } else {
        px.round_sf_with_strategy(5, side)
            .unwrap_or_default()
            .round_dp_with_strategy(m.max_decimals(), side)
    };
    if px > Decimal::ZERO {
        Ok(px)
    } else {
        Err(reject("local_price", "price is below the smallest step"))
    }
}

fn with_slippage(px: Decimal, bps: u32, buy: bool) -> Decimal {
    let part = px * Decimal::new(i64::from(bps), 4);
    if buy { px + part } else { px - part }
}

fn wire(d: Decimal) -> Val {
    d.normalize().to_string().into()
}

struct Leg {
    buy: bool,
    price: Decimal,
    size: Decimal,
    reduce_only: bool,
    kind: Val,
    cloid: Option<String>,
}

impl Leg {
    fn wire(self, m: &MarketMeta) -> Val {
        let mut o = vec![
            ("a", m.asset.into()),
            ("b", self.buy.into()),
            ("p", wire(self.price)),
            ("s", wire(self.size)),
            ("r", self.reduce_only.into()),
            ("t", self.kind),
        ];
        o.extend(self.cloid.map(|c| ("c", c.into())));
        Val::Map(o)
    }
}

fn trigger(at: Decimal, is_market: bool, tpsl: &str) -> Val {
    Val::Map(vec![(
        "trigger",
        Val::Map(vec![
            ("isMarket", is_market.into()),
            ("triggerPx", wire(at)),
            ("tpsl", tpsl.into()),
        ]),
    )])
}

/// Price and type of a trigger order.
fn trigger_leg(
    m: &MarketMeta,
    buy: bool,
    at: Decimal,
    limit: Option<Decimal>,
    tpsl: &str,
) -> Result<(Decimal, Val)> {
    // A stop fires earlier rather than later, whichever way it closes.
    let at = price(at, m, buy)?;
    let px = limit.unwrap_or_else(|| with_slippage(at, TRIGGER_SLIPPAGE_BPS, buy));
    Ok((price(px, m, buy)?, trigger(at, limit.is_none(), tpsl)))
}

/// One reduce-only take-profit ("tp") or stop-loss ("sl") closing `size`.
pub(crate) fn exit(
    m: &MarketMeta,
    buy: bool,
    size: Decimal,
    leg: &TpSl,
    tpsl: &str,
    cloid: Option<String>,
) -> Result<Val> {
    let (price, kind) = trigger_leg(m, buy, leg.trigger_price, leg.limit_price, tpsl)?;
    Ok(Leg {
        buy,
        price,
        size,
        reduce_only: true,
        kind,
        cloid,
    }
    .wire(m))
}

pub(crate) struct Built {
    pub size: Decimal,
    /// The order, then its take-profit / stop-loss.
    pub orders: Vec<Val>,
}

/// Coins owned outright: nothing to lever, reduce or liquidate.
fn check_spot(req: &OrderRequest) -> Result<()> {
    let what = if req.leverage.is_some() {
        "leverage"
    } else if req.reduce_only {
        "reduce-only orders"
    } else if req.take_profit.is_some() || req.stop_loss.is_some() {
        "a take-profit or stop-loss"
    } else if matches!(req.kind, OrderKind::Stop { .. }) {
        "stop orders"
    } else {
        return Ok(());
    };
    Err(reject("spot", format!("spot markets have no {what}")))
}

pub(crate) fn build(req: &OrderRequest, m: &MarketMeta, mark: Decimal) -> Result<Built> {
    if m.spot {
        check_spot(req)?;
    }
    let Size::Base(size) = req.size else {
        return Err(reject("local_size", "size must be in coins"));
    };
    let size = size.trunc_with_scale(m.size_decimals);
    if size <= Decimal::ZERO {
        return Err(reject("local_size", "size is below one lot"));
    }
    let buy = req.side == OrderSide::Buy;
    let limit = |tif: &str| Val::Map(vec![("limit", Val::Map(vec![("tif", tif.into())]))]);
    let (px, kind) = match &req.kind {
        OrderKind::Market { slippage_bps } => {
            let bps = slippage_bps.unwrap_or(DEFAULT_SLIPPAGE_BPS);
            if !(1..=MAX_SLIPPAGE_BPS).contains(&bps) {
                return Err(reject("local_slippage", format!("slippage {bps} bps")));
            }
            (price(with_slippage(mark, bps, buy), m, buy)?, limit("Ioc"))
        }
        OrderKind::Limit { price: px, tif } => {
            let tif = match tif {
                TimeInForce::Gtc => "Gtc",
                TimeInForce::Ioc => "Ioc",
                TimeInForce::PostOnly => "Alo",
            };
            (price(*px, m, buy)?, limit(tif))
        }
        OrderKind::Stop {
            trigger_price,
            limit_price,
        } => trigger_leg(m, buy, *trigger_price, *limit_price, "sl")?,
    };
    let mut orders = vec![
        Leg {
            buy,
            price: px,
            size,
            reduce_only: req.reduce_only,
            kind,
            cloid: Some(cloid(&req.client_id)?),
        }
        .wire(m),
    ];
    for (leg, tpsl) in [(&req.take_profit, "tp"), (&req.stop_loss, "sl")] {
        if let Some(leg) = leg {
            orders.push(exit(m, !buy, size, leg, tpsl, None)?);
        }
    }
    Ok(Built { size, orders })
}

pub(crate) fn order_action(orders: Vec<Val>, grouping: &str) -> Val {
    Val::Map(vec![
        ("type", "order".into()),
        ("orders", Val::List(orders)),
        ("grouping", grouping.into()),
    ])
}

/// Cancels `oid` and places `order`, or does neither. Without `always_place` the venue only takes
/// a post-only order here (it turns a GTC one into that), and it wants the flag left out.
pub(crate) fn modify_action(oid: u64, order: Val) -> Val {
    let modify = Val::Map(vec![("oid", oid.into()), ("order", order)]);
    Val::Map(vec![
        ("type", "batchModify".into()),
        ("modifies", Val::List(vec![modify])),
    ])
}

/// `(asset, order id)` pairs.
pub(crate) fn cancel_action(ids: &[(u64, u64)]) -> Val {
    let cancels = ids
        .iter()
        .map(|&(a, o)| Val::Map(vec![("a", a.into()), ("o", o.into())]))
        .collect();
    Val::Map(vec![
        ("type", "cancel".into()),
        ("cancels", Val::List(cancels)),
    ])
}

pub(crate) fn leverage_action(asset: u64, leverage: u32, is_cross: bool) -> Val {
    Val::Map(vec![
        ("type", "updateLeverage".into()),
        ("asset", asset.into()),
        ("isCross", is_cross.into()),
        ("leverage", u64::from(leverage).into()),
    ])
}

/// `usd`: whole millionths of a dollar; negative takes margin out.
pub(crate) fn margin_action(asset: u64, usd: i64) -> Val {
    Val::Map(vec![
        ("type", "updateIsolatedMargin".into()),
        ("asset", asset.into()),
        // the SDK sends true for longs and shorts alike
        ("isBuy", true.into()),
        ("ntli", usd.into()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn d(s: &str) -> Decimal {
        s.parse().unwrap()
    }
    fn market(size_decimals: u32) -> MarketMeta {
        MarketMeta {
            asset: 5,
            symbol: "SOL".into(),
            size_decimals,
            max_leverage: 20,
            ..MarketMeta::default()
        }
    }
    fn request(kind: OrderKind, side: OrderSide) -> OrderRequest {
        OrderRequest {
            client_id: "01020304-0506-4708-890a-0b0c0d0e0f10".into(),
            symbol: "SOL".into(),
            side,
            outcome: None,
            kind,
            size: Size::Base(d("1.239")),
            reduce_only: false,
            leverage: None,
            take_profit: None,
            stop_loss: None,
        }
    }

    #[test]
    fn prices_follow_the_venue_rules() {
        let p = |px: &str, sz, buy| price(d(px), &market(sz), buy).unwrap().normalize();
        assert_eq!(p("1234.56", 1, true), d("1234.5"));
        assert_eq!(p("1234.56", 1, false), d("1234.6"));
        assert_eq!(p("0.012345", 1, true), d("0.01234"));
        assert_eq!(p("123456.7", 5, true), d("123456"));
        assert_eq!(p("0.001234", 0, true), d("0.001234"));
        assert!(price(d("0.0000001"), &market(0), true).is_err());
    }

    #[test]
    fn market_order_with_exits() {
        let mut r = request(
            OrderKind::Market {
                slippage_bps: Some(100),
            },
            OrderSide::Buy,
        );
        r.stop_loss = Some(TpSl {
            trigger_price: d("90"),
            limit_price: None,
        });
        let b = build(&r, &market(2), d("100")).unwrap();
        assert_eq!(b.size, d("1.23"));
        assert_eq!(
            b.orders[0].json(),
            json!({"a":5,"b":true,"p":"101","s":"1.23","r":false,"t":{"limit":{"tif":"Ioc"}},
                   "c":"0x0102030405064708890a0b0c0d0e0f10"})
        );
        assert_eq!(
            b.orders[1].json(),
            json!({"a":5,"b":false,"p":"81","s":"1.23","r":true,
                   "t":{"trigger":{"isMarket":true,"triggerPx":"90","tpsl":"sl"}}})
        );
    }

    /// A stop-loss a percentage away has more digits than the venue takes: it fires a step early.
    #[test]
    fn stops_are_rounded_to_the_venues_steps() {
        let at = |side, px: &str| {
            let mut r = request(OrderKind::Market { slippage_bps: None }, side);
            r.stop_loss = Some(TpSl {
                trigger_price: d(px),
                limit_price: None,
            });
            let b = build(&r, &market(2), d("100")).unwrap();
            b.orders[1].json()["t"]["trigger"]["triggerPx"].clone()
        };
        assert_eq!(at(OrderSide::Buy, "95.0951234"), "95.096");
        assert_eq!(at(OrderSide::Sell, "104.8959876"), "104.89");
    }

    #[test]
    fn unsafe_orders_are_refused() {
        let limit = OrderKind::Limit {
            price: d("100"),
            tif: TimeInForce::PostOnly,
        };
        let mut r = request(limit, OrderSide::Sell);
        assert!(build(&r, &market(2), d("100")).is_ok());
        r.size = Size::Base(d("0.004"));
        assert!(build(&r, &market(2), d("100")).is_err());
        r.size = Size::Usd(d("50"));
        assert!(build(&r, &market(2), d("100")).is_err());
        assert!(cloid("not-a-uuid").is_err());
    }

    #[test]
    fn spot_orders_have_more_price_decimals_and_no_perp_terms() {
        let spot = MarketMeta {
            asset: 10_107,
            spot: true,
            ..market(2)
        };
        let cheap = price(d("0.0123456"), &spot, true).unwrap();
        assert_eq!(cheap.normalize(), d("0.012345"), "8 - 2 decimals");
        let limit = OrderKind::Limit {
            price: d("0.0123456"),
            tif: TimeInForce::Gtc,
        };
        let r = request(limit, OrderSide::Buy);
        let b = build(&r, &spot, Decimal::ZERO).unwrap();
        assert_eq!(b.orders[0].json()["a"], 10_107);
        let level = Some(TpSl {
            trigger_price: d("90"),
            limit_price: None,
        });
        let refused = |r: OrderRequest| {
            let e = build(&r, &spot, Decimal::ONE).err().unwrap();
            matches!(e, Error::Rejected { code, .. } if code == "spot")
        };
        assert!(refused(OrderRequest {
            leverage: Some(1),
            ..r.clone()
        }));
        assert!(refused(OrderRequest {
            reduce_only: true,
            ..r.clone()
        }));
        assert!(refused(OrderRequest {
            stop_loss: level,
            ..r.clone()
        }));
        assert!(refused(OrderRequest {
            kind: OrderKind::Stop {
                trigger_price: d("1"),
                limit_price: None
            },
            ..r
        }));
    }
}
