//! Order payloads: tick/lot rounding on `Decimal`, validation, signed `data` maps.

use desk_model::{
    Decimal, Error, OrderKind, OrderRequest, OrderSide, Result, Side, Size, TimeInForce, TpSl,
};
use serde_json::{Map, Value};

use crate::canonical::Built;
use crate::parse::MarketMeta;

pub(crate) const DEFAULT_SLIPPAGE_BPS: u32 = 50;
const MAX_SLIPPAGE_BPS: u32 = 5_000;

fn reject(code: &str, message: String) -> Error {
    Error::Rejected {
        code: code.into(),
        message,
    }
}

pub(crate) fn floor_to(x: Decimal, step: Decimal) -> Decimal {
    ((x / step).floor() * step).normalize()
}

pub(crate) fn ceil_to(x: Decimal, step: Decimal) -> Decimal {
    ((x / step).ceil() * step).normalize()
}

/// Lowercase hyphenated UUID, the only cloid shape Pacifica accepts.
pub(crate) fn valid_cloid(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_digit() || ('a'..='f').contains(&c),
        })
}

/// Percent string with at most 2 dp: 1 bp = 0.01%. Pacifica rejects more decimals.
pub(crate) fn slippage_percent(bps: u32) -> Result<String> {
    if bps == 0 || bps > MAX_SLIPPAGE_BPS {
        return Err(reject(
            "local_slippage",
            format!("slippage {bps} bps outside 1..={MAX_SLIPPAGE_BPS}"),
        ));
    }
    Ok(Decimal::new(bps as i64, 2).normalize().to_string())
}

/// The account's leverage on `m` from `/account/settings` (omitted = venue default = max).
pub(crate) fn current_leverage(settings: &serde_json::Value, m: &MarketMeta) -> u32 {
    crate::parse::leverages(settings)
        .get(&m.symbol)
        .map_or(m.max_leverage, |l| *l as u32)
}

/// `OrderKind` with prices rounded to tick.
enum Priced {
    Market {
        slippage_bps: Option<u32>,
    },
    Limit {
        price: Decimal,
        tif: TimeInForce,
    },
    Stop {
        trigger: Decimal,
        limit: Option<Decimal>,
    },
}

impl Priced {
    fn new(kind: &OrderKind, m: &MarketMeta, buy: bool) -> Result<Self> {
        Ok(match kind {
            OrderKind::Market { slippage_bps } => Self::Market {
                slippage_bps: *slippage_bps,
            },
            OrderKind::Limit { price, tif } => Self::Limit {
                price: round_passive(*price, m, buy, "local_price")?,
                tif: *tif,
            },
            OrderKind::Stop {
                trigger_price,
                limit_price,
            } => Self::Stop {
                trigger: round_passive(*trigger_price, m, buy, "local_price")?,
                limit: limit_price
                    .map(|p| round_passive(p, m, buy, "local_price"))
                    .transpose()?,
            },
        })
    }

    /// Price for USD sizing and the notional checks. A stop market sizes at its trigger.
    fn sizing_price(&self, ref_price: Decimal) -> Decimal {
        match self {
            Self::Market { .. } => ref_price,
            Self::Limit { price, .. } => *price,
            Self::Stop { trigger, limit } => limit.unwrap_or(*trigger),
        }
    }
}

/// Pacifica op that rests a stop: `client_order_id` and `amount` live inside `stop_order`.
fn stop_order(trigger: Decimal, limit: Option<Decimal>, amount: Decimal, cloid: &str) -> Value {
    let mut o = Map::new();
    o.insert("stop_price".into(), trigger.to_string().into());
    if let Some(l) = limit {
        o.insert("limit_price".into(), l.to_string().into());
    }
    o.insert("amount".into(), amount.to_string().into());
    o.insert("client_order_id".into(), cloid.into());
    Value::Object(o)
}

/// Client order id of a create op, wherever its shape keeps it.
pub(crate) fn client_order_id(b: &Built) -> Option<&str> {
    b.data
        .get("client_order_id")
        .or_else(|| b.data.get("stop_order")?.get("client_order_id"))
        .and_then(Value::as_str)
}

/// `update_leverage` op when `want` differs from the account's current leverage on `m`
/// (`settings` = `/account/settings`). Returns the op and the current leverage.
pub(crate) fn build_leverage(
    m: &MarketMeta,
    want: u32,
    settings: &Value,
) -> Result<Option<(Built, u32)>> {
    if want == 0 || want > m.max_leverage {
        return Err(reject(
            "local_leverage",
            format!("leverage {want} outside 1..={}", m.max_leverage),
        ));
    }
    let cur = current_leverage(settings, m);
    if cur == want {
        return Ok(None);
    }
    let mut d = Map::new();
    d.insert("symbol".into(), m.symbol.clone().into());
    d.insert("leverage".into(), want.into());
    let op = Built {
        path: "/account/leverage",
        op: "update_leverage",
        data: d,
    };
    Ok(Some((op, cur)))
}

/// `ref_price`: current mark for market orders (sizing USD + notional check); ignored otherwise.
pub(crate) fn build(
    req: &OrderRequest,
    m: &MarketMeta,
    ref_price: Decimal,
    builder_code: Option<&str>,
) -> Result<Built> {
    if !valid_cloid(&req.client_id) {
        return Err(reject(
            "local_client_id",
            format!("client id {:?} is not a lowercase UUID", req.client_id),
        ));
    }
    let buy = req.side == OrderSide::Buy;

    let priced = Priced::new(&req.kind, m, buy)?;
    let px = priced.sizing_price(ref_price);
    if px <= Decimal::ZERO {
        return Err(reject(
            "local_price",
            format!("no reference price for {}", m.symbol),
        ));
    }

    let amount = match req.size {
        // Never more than the user typed.
        Size::Base(b) => floor_to(b, m.lot),
        // From dollars: ceil so an open clears the USD minimum (≤ one lot over);
        // reduce-only floors so it can't exceed the position.
        Size::Usd(u) if req.reduce_only => floor_to(u / px, m.lot),
        Size::Usd(u) => ceil_to(u / px, m.lot),
    };
    if amount <= Decimal::ZERO {
        return Err(reject(
            "local_size",
            format!("size rounds to 0 at lot {}", m.lot),
        ));
    }
    let notional = amount * px;
    // ponytail: reduce-only skips the USD minimum so dust positions can close; unverified venue-side.
    if !req.reduce_only && notional < m.min_order_usd {
        return Err(reject(
            "local_min_notional",
            format!(
                "order ${} below ${} minimum",
                notional.round_dp(2),
                m.min_order_usd
            ),
        ));
    }
    if notional > m.max_order_usd {
        return Err(reject(
            "local_max_notional",
            format!(
                "order ${} above ${} maximum",
                notional.round_dp(2),
                m.max_order_usd
            ),
        ));
    }

    let has_tpsl = req.take_profit.is_some() || req.stop_loss.is_some();
    if req.reduce_only && has_tpsl {
        return Err(reject(
            "local_tpsl",
            "TP/SL can't be attached to a reduce-only order".into(),
        ));
    }
    let mut d = Map::new();
    d.insert("symbol".into(), m.symbol.clone().into());
    d.insert("side".into(), if buy { "bid" } else { "ask" }.into());
    d.insert("reduce_only".into(), req.reduce_only.into());
    if let Some(code) = builder_code {
        d.insert("builder_code".into(), code.into());
    }
    let (op, path) = match priced {
        Priced::Stop { trigger, limit } => {
            if has_tpsl {
                return Err(reject(
                    "local_tpsl",
                    "TP/SL can't be attached to a stop order".into(),
                ));
            }
            d.insert(
                "stop_order".into(),
                stop_order(trigger, limit, amount, &req.client_id),
            );
            ("create_stop_order", "/orders/stop/create")
        }
        Priced::Limit { price, tif } => {
            insert_order_fields(&mut d, req, m, amount)?;
            d.insert("price".into(), price.to_string().into());
            d.insert(
                "tif".into(),
                match tif {
                    TimeInForce::Gtc => "GTC",
                    TimeInForce::Ioc => "IOC",
                    TimeInForce::PostOnly => "ALO",
                }
                .into(),
            );
            ("create_order", "/orders/create")
        }
        Priced::Market { slippage_bps } => {
            insert_order_fields(&mut d, req, m, amount)?;
            d.insert(
                "slippage_percent".into(),
                slippage_percent(slippage_bps.unwrap_or(DEFAULT_SLIPPAGE_BPS))?.into(),
            );
            ("create_market_order", "/orders/create_market")
        }
    };
    Ok(Built { op, path, data: d })
}

/// Top-level `amount`, `client_order_id` and attached TP/SL of limit and market creates.
fn insert_order_fields(
    d: &mut Map<String, Value>,
    req: &OrderRequest,
    m: &MarketMeta,
    amount: Decimal,
) -> Result<()> {
    let closing_buy = req.side == OrderSide::Sell;
    insert_tpsl(
        d,
        m,
        closing_buy,
        req.take_profit.as_ref(),
        req.stop_loss.as_ref(),
    )?;
    d.insert("amount".into(), amount.to_string().into());
    d.insert("client_order_id".into(), req.client_id.clone().into());
    Ok(())
}

/// Rounds to tick toward passive: never pay more (buy) / receive less (sell) than asked.
fn round_passive(price: Decimal, m: &MarketMeta, buy: bool, code: &str) -> Result<Decimal> {
    let p = if buy {
        floor_to(price, m.tick)
    } else {
        ceil_to(price, m.tick)
    };
    if p <= Decimal::ZERO || p < m.min_tick || p > m.max_tick {
        return Err(reject(
            code,
            format!(
                "price {price} outside {}..{} at tick {}",
                m.min_tick, m.max_tick, m.tick
            ),
        ));
    }
    Ok(p)
}

/// One `take_profit` / `stop_loss` object. No `amount`: the venue then uses the full position.
fn tpsl_leg(leg: &TpSl, m: &MarketMeta, closing_buy: bool) -> Result<Value> {
    let mut o = Map::new();
    let trigger = round_passive(leg.trigger_price, m, closing_buy, "local_tpsl_price")?;
    o.insert("stop_price".into(), trigger.to_string().into());
    if let Some(limit) = leg.limit_price {
        let limit = round_passive(limit, m, closing_buy, "local_tpsl_price")?;
        o.insert("limit_price".into(), limit.to_string().into());
    }
    Ok(Value::Object(o))
}

fn insert_tpsl(
    d: &mut Map<String, Value>,
    m: &MarketMeta,
    closing_buy: bool,
    take_profit: Option<&TpSl>,
    stop_loss: Option<&TpSl>,
) -> Result<()> {
    if let Some(tp) = take_profit {
        d.insert("take_profit".into(), tpsl_leg(tp, m, closing_buy)?);
    }
    if let Some(sl) = stop_loss {
        d.insert("stop_loss".into(), tpsl_leg(sl, m, closing_buy)?);
    }
    Ok(())
}

/// `set_position_tpsl`: `side` is the closing side (a long closes with "ask").
pub(crate) fn build_position_tpsl(
    m: &MarketMeta,
    position_side: Side,
    take_profit: Option<&TpSl>,
    stop_loss: Option<&TpSl>,
    builder_code: Option<&str>,
) -> Result<Built> {
    let closing_buy = match position_side {
        Side::Long => false,
        Side::Short => true,
        other => {
            return Err(reject(
                "local_side",
                format!("{other:?} is not a perp position side"),
            ));
        }
    };
    let mut d = Map::new();
    insert_tpsl(&mut d, m, closing_buy, take_profit, stop_loss)?;
    if d.is_empty() {
        return Err(reject("local_tpsl", "no TP or SL given".into()));
    }
    d.insert("symbol".into(), m.symbol.clone().into());
    d.insert(
        "side".into(),
        if closing_buy { "bid" } else { "ask" }.into(),
    );
    if let Some(code) = builder_code {
        d.insert("builder_code".into(), code.into());
    }
    Ok(Built {
        op: "set_position_tpsl",
        path: "/positions/tpsl",
        data: d,
    })
}

/// `cancel_all_orders`, reduce-only orders included.
pub(crate) fn build_cancel_all(symbol: Option<&str>) -> Built {
    let mut d = Map::new();
    d.insert("all_symbols".into(), symbol.is_none().into());
    d.insert("exclude_reduce_only".into(), false.into());
    if let Some(s) = symbol {
        d.insert("symbol".into(), s.into());
    }
    Built {
        op: "cancel_all_orders",
        path: "/orders/cancel_all",
        data: d,
    }
}

/// `cancel_order`, or `cancel_stop_order` for trigger rows (TP/SL/stops).
pub(crate) fn build_cancel(symbol: &str, venue_order_id: &str, is_trigger: bool) -> Result<Built> {
    let (key, id) = match venue_order_id.parse::<u64>() {
        Ok(n) => ("order_id", n.into()),
        Err(_) if valid_cloid(venue_order_id) => ("client_order_id", venue_order_id.into()),
        Err(_) => {
            return Err(reject(
                "local_order_id",
                format!("bad order id {venue_order_id}"),
            ));
        }
    };
    let mut d = Map::new();
    d.insert("symbol".into(), symbol.into());
    d.insert(key.into(), id);
    Ok(if is_trigger {
        Built {
            op: "cancel_stop_order",
            path: "/orders/stop/cancel",
            data: d,
        }
    } else {
        Built {
            op: "cancel_order",
            path: "/orders/cancel",
            data: d,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::str::FromStr;

    fn d(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    fn sol() -> MarketMeta {
        MarketMeta {
            symbol: "SOL".into(),
            tick: d("0.01"),
            min_tick: d("0"),
            max_tick: d("1000000"),
            lot: d("0.01"),
            max_leverage: 20,
            min_order_usd: d("10"),
            max_order_usd: d("1000000"),
            isolated_only: false,
        }
    }

    const CLOID: &str = "12345678-1234-1234-1234-123456789abc";

    fn req(kind: OrderKind, size: Size, side: OrderSide, reduce_only: bool) -> OrderRequest {
        OrderRequest {
            client_id: CLOID.into(),
            symbol: "SOL".into(),
            side,
            outcome: None,
            kind,
            size,
            reduce_only,
            leverage: None,
            take_profit: None,
            stop_loss: None,
        }
    }

    fn leg(trigger: &str, limit: Option<&str>) -> TpSl {
        TpSl {
            trigger_price: d(trigger),
            limit_price: limit.map(d),
        }
    }

    #[test]
    fn attaches_tpsl_rounded_for_closing_side() {
        let mut r = req(
            OrderKind::Limit {
                price: d("100"),
                tif: TimeInForce::Gtc,
            },
            Size::Base(d("1")),
            OrderSide::Buy,
            false,
        );
        r.take_profit = Some(leg("120.004", Some("119.996")));
        r.stop_loss = Some(leg("90.001", None));
        let b = build(&r, &sol(), Decimal::ZERO, Some("DESK")).unwrap();
        // A long closes by selling: ceil, never receive less than asked.
        assert_eq!(
            b.data["take_profit"],
            json!({"stop_price":"120.01","limit_price":"120"})
        );
        assert_eq!(b.data["stop_loss"], json!({"stop_price":"90.01"}));
        assert_eq!(b.data["builder_code"], "DESK");
        assert!(b.data["take_profit"].get("builder_code").is_none());

        r.reduce_only = true;
        let e = build(&r, &sol(), Decimal::ZERO, None);
        assert!(matches!(e, Err(Error::Rejected { code, .. }) if code == "local_tpsl"));
    }

    fn stop(trigger: &str, limit: Option<&str>) -> OrderKind {
        OrderKind::Stop {
            trigger_price: d(trigger),
            limit_price: limit.map(d),
        }
    }

    #[test]
    fn stop_limit_builds_create_stop_order() {
        let b = build(
            &req(
                stop("105.004", Some("105.509")),
                Size::Base(d("1.239")),
                OrderSide::Buy,
                false,
            ),
            &sol(),
            Decimal::ZERO,
            Some("DESK"),
        )
        .unwrap();
        assert_eq!((b.op, b.path), ("create_stop_order", "/orders/stop/create"));
        assert_eq!(client_order_id(&b), Some(CLOID));
        assert_eq!(
            Value::Object(b.data),
            json!({"symbol":"SOL","side":"bid","reduce_only":false,"builder_code":"DESK",
                "stop_order":{"stop_price":"105","limit_price":"105.5","amount":"1.23","client_order_id":CLOID}})
        );
    }

    #[test]
    fn stop_market_sizes_usd_at_trigger_and_omits_limit() {
        let b = build(
            &req(stop("50", None), Size::Usd(d("10")), OrderSide::Sell, true),
            &sol(),
            Decimal::ZERO,
            None,
        )
        .unwrap();
        assert_eq!(
            Value::Object(b.data),
            json!({"symbol":"SOL","side":"ask","reduce_only":true,
                "stop_order":{"stop_price":"50","amount":"0.2","client_order_id":CLOID}})
        );
    }

    #[test]
    fn stop_rejects_nonsense() {
        let reject_code = |r: OrderRequest| match build(&r, &sol(), Decimal::ZERO, None) {
            Err(Error::Rejected { code, .. }) => code,
            Err(e) => panic!("{e}"),
            Ok(_) => panic!("expected a rejection"),
        };
        let base = |k| req(k, Size::Base(d("1")), OrderSide::Buy, false);
        assert_eq!(reject_code(base(stop("0", None))), "local_price");
        assert_eq!(reject_code(base(stop("100", Some("-1")))), "local_price");
        let mut with_tp = base(stop("100", None));
        with_tp.take_profit = Some(leg("120", None));
        assert_eq!(reject_code(with_tp), "local_tpsl");
        // $5 notional at the trigger is under the $10 minimum.
        assert_eq!(
            reject_code(req(
                stop("5", None),
                Size::Base(d("1")),
                OrderSide::Buy,
                false
            )),
            "local_min_notional"
        );
    }

    #[test]
    fn leverage_op_only_when_changed() {
        let s = json!({"margin_settings":[{"symbol":"SOL","leverage":"5"}]});
        assert!(build_leverage(&sol(), 5, &s).unwrap().is_none());
        let (op, cur) = build_leverage(&sol(), 10, &s).unwrap().unwrap();
        assert_eq!(cur, 5);
        assert_eq!((op.op, op.path), ("update_leverage", "/account/leverage"));
        assert_eq!(
            Value::Object(op.data),
            json!({"symbol":"SOL","leverage":10})
        );
        assert!(build_leverage(&sol(), 0, &s).is_err());
        assert!(build_leverage(&sol(), 21, &s).is_err());
    }

    #[test]
    fn position_tpsl_uses_closing_side() {
        let tp = leg("130", None);
        let long = build_position_tpsl(&sol(), Side::Long, Some(&tp), None, None).unwrap();
        assert_eq!(
            (long.op, long.path),
            ("set_position_tpsl", "/positions/tpsl")
        );
        assert_eq!(long.data["side"], "ask");
        assert_eq!(long.data["take_profit"], json!({"stop_price":"130"}));
        assert!(long.data.get("stop_loss").is_none());
        let short = build_position_tpsl(&sol(), Side::Short, None, Some(&tp), None).unwrap();
        assert_eq!(short.data["side"], "bid");
        assert!(build_position_tpsl(&sol(), Side::Long, None, None, None).is_err());
        assert!(build_position_tpsl(&sol(), Side::Yes, Some(&tp), None, None).is_err());
    }

    #[test]
    fn cancel_routes_triggers_to_stop_cancel() {
        let plain = build_cancel("SOL", "42", false).unwrap();
        assert_eq!((plain.op, plain.path), ("cancel_order", "/orders/cancel"));
        assert_eq!(plain.data["order_id"], 42);
        let stop = build_cancel("SOL", CLOID, true).unwrap();
        assert_eq!(
            (stop.op, stop.path),
            ("cancel_stop_order", "/orders/stop/cancel")
        );
        assert_eq!(stop.data["client_order_id"], CLOID);
        assert!(build_cancel("SOL", "nope", false).is_err());
    }

    #[test]
    fn cancel_all_scopes() {
        let all = build_cancel_all(None);
        assert_eq!(
            Value::Object(all.data),
            json!({"all_symbols":true,"exclude_reduce_only":false})
        );
        let one = build_cancel_all(Some("SOL"));
        assert_eq!(
            Value::Object(one.data),
            json!({"all_symbols":false,"exclude_reduce_only":false,"symbol":"SOL"})
        );
    }

    #[test]
    fn rounds_any_step() {
        for (x, step, f, c) in [
            ("0.8", "0.25", "0.75", "1"),
            ("0.75", "0.25", "0.75", "0.75"),
            ("0.0074", "0.0025", "0.005", "0.0075"),
            ("7.9", "1", "7", "8"),
            ("1.9999", "0.001", "1.999", "2"),
            ("75", "10", "70", "80"),
            ("100000.4", "1", "100000", "100001"),
            ("0.0000123456", "0.000001", "0.000012", "0.000013"),
        ] {
            assert_eq!(floor_to(d(x), d(step)).to_string(), f, "{x}/{step}");
            assert_eq!(ceil_to(d(x), d(step)).to_string(), c, "{x}/{step}");
        }
    }

    #[test]
    fn current_leverage_defaults_to_max() {
        let s = json!({"margin_settings":[{"symbol":"SOL","isolated":false,"leverage":"5"},{"symbol":"BTC","leverage":10}]});
        assert_eq!(current_leverage(&s, &sol()), 5);
        assert_eq!(current_leverage(&json!({"margin_settings":[]}), &sol()), 20);
    }

    #[test]
    fn slippage_two_decimals() {
        assert_eq!(slippage_percent(50).unwrap(), "0.5");
        assert_eq!(slippage_percent(1).unwrap(), "0.01");
        assert_eq!(slippage_percent(125).unwrap(), "1.25");
        assert!(slippage_percent(0).is_err());
        assert!(slippage_percent(5001).is_err());
    }

    #[test]
    fn cloid_shape() {
        assert!(valid_cloid(CLOID));
        assert!(!valid_cloid("12345678-1234-1234-1234-123456789ABC"));
        assert!(!valid_cloid("123456781234-1234-1234-123456789abcd"));
        assert!(!valid_cloid("x"));
    }

    #[test]
    fn limit_rounds_toward_passive() {
        let b = build(
            &req(
                OrderKind::Limit {
                    price: d("61.037"),
                    tif: TimeInForce::PostOnly,
                },
                Size::Base(d("1.239")),
                OrderSide::Buy,
                false,
            ),
            &sol(),
            Decimal::ZERO,
            Some("DESK"),
        )
        .unwrap();
        assert_eq!(b.op, "create_order");
        assert_eq!(b.path, "/orders/create");
        assert_eq!(
            Value::Object(b.data),
            json!({"symbol":"SOL","amount":"1.23","side":"bid","reduce_only":false,"client_order_id":CLOID,"builder_code":"DESK","price":"61.03","tif":"ALO"})
        );
        let s = build(
            &req(
                OrderKind::Limit {
                    price: d("61.031"),
                    tif: TimeInForce::Ioc,
                },
                Size::Base(d("1")),
                OrderSide::Sell,
                false,
            ),
            &sol(),
            Decimal::ZERO,
            None,
        )
        .unwrap();
        assert_eq!(s.data["price"], "61.04");
        assert_eq!(s.data["side"], "ask");
        assert_eq!(s.data["tif"], "IOC");
        assert!(s.data.get("builder_code").is_none());
    }

    #[test]
    fn market_sizes_from_usd_and_checks_minimum() {
        let b = build(
            &req(
                OrderKind::Market { slippage_bps: None },
                Size::Usd(d("10")),
                OrderSide::Buy,
                false,
            ),
            &sol(),
            d("61.07"),
            None,
        )
        .unwrap();
        assert_eq!(b.op, "create_market_order");
        assert_eq!(b.data["amount"], "0.17"); // ceil(0.16374) → $10.38 ≥ $10
        assert_eq!(b.data["slippage_percent"], "0.5");
        assert!(b.data.get("price").is_none() && b.data.get("tif").is_none());
        // Reduce-only floors from USD and skips the minimum.
        let r = build(
            &req(
                OrderKind::Market {
                    slippage_bps: Some(10),
                },
                Size::Usd(d("10")),
                OrderSide::Sell,
                true,
            ),
            &sol(),
            d("61.07"),
            None,
        )
        .unwrap();
        assert_eq!(r.data["amount"], "0.16");
        assert_eq!(r.data["reduce_only"], true);
        assert_eq!(r.data["slippage_percent"], "0.1");
        let low = build(
            &req(
                OrderKind::Market { slippage_bps: None },
                Size::Base(d("0.1")),
                OrderSide::Buy,
                false,
            ),
            &sol(),
            d("61"),
            None,
        );
        assert!(matches!(low, Err(Error::Rejected { code, .. }) if code == "local_min_notional"));
    }

    #[test]
    fn rejects_unroundable() {
        let m = sol();
        let dust = build(
            &req(
                OrderKind::Market { slippage_bps: None },
                Size::Base(d("0.009")),
                OrderSide::Buy,
                true,
            ),
            &m,
            d("61"),
            None,
        );
        assert!(matches!(dust, Err(Error::Rejected { code, .. }) if code == "local_size"));
        let nopx = build(
            &req(
                OrderKind::Market { slippage_bps: None },
                Size::Base(d("1")),
                OrderSide::Buy,
                false,
            ),
            &m,
            Decimal::ZERO,
            None,
        );
        assert!(nopx.is_err());
        let zero = build(
            &req(
                OrderKind::Limit {
                    price: d("0.004"),
                    tif: TimeInForce::Gtc,
                },
                Size::Base(d("1")),
                OrderSide::Buy,
                false,
            ),
            &m,
            Decimal::ZERO,
            None,
        );
        assert!(matches!(zero, Err(Error::Rejected { code, .. }) if code == "local_price"));
        let mut r = req(
            OrderKind::Market { slippage_bps: None },
            Size::Base(d("1")),
            OrderSide::Buy,
            false,
        );
        r.client_id = "not-a-uuid".into();
        assert!(build(&r, &m, d("61"), None).is_err());
    }
}
