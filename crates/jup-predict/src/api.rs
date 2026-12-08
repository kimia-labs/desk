//! Lenient parsers: Jupiter JSON → desk-model types. Beta API with live schema drift, so every
//! field is optional, numbers may arrive as strings, unknown fields are ignored, and an item
//! missing a key field is skipped with `tracing::warn` instead of failing the whole list.

use std::collections::BTreeMap;

use desk_model::{
    Book, Candle, Decimal, Error, Level, Market, MarketKind, OrderResult, OrderStatus, Position,
    PredictionEvent, PredictionOutcome, Result, Side, Ticker, VenueId,
};
use serde_json::Value;

const V: VenueId = VenueId::JupiterPredict;

/// Number or numeric string.
pub(crate) fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

/// Jupiter money is micro-USD (1_000_000 = $1).
fn micro(v: &Value) -> Option<f64> {
    num(v).map(|x| x / 1e6)
}

pub(crate) fn s(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

fn drift(what: &str, v: &Value) {
    let snippet: String = v.to_string().chars().take(200).collect();
    tracing::warn!(target: "jup_predict::schema", "schema drift: {what}: {snippet}");
}

pub(crate) struct ParsedEvent {
    pub event: PredictionEvent,
    pub markets: Vec<Market>,
    pub tickers: Vec<Ticker>,
}

/// `GET /events?includeMarkets=true` → `{data: Event[], pagination}`.
pub(crate) fn parse_events(v: &Value, now_ms: i64) -> Vec<ParsedEvent> {
    let Some(data) = v["data"].as_array() else {
        drift("events: no data[]", v);
        return vec![];
    };
    data.iter()
        .filter_map(|e| {
            let r = parse_event(e, now_ms);
            if r.is_none() {
                drift("event without eventId", e);
            }
            r
        })
        .collect()
}

fn parse_event(e: &Value, now_ms: i64) -> Option<ParsedEvent> {
    let id = s(&e["eventId"])?;
    let title = s(&e["metadata"]["title"]).unwrap_or_else(|| id.clone());
    let raw = e["markets"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let multi = raw.len() > 1;
    let (mut markets, mut tickers, mut outcomes) = (vec![], vec![], vec![]);
    let mut ends_at = 0i64;
    for m in raw {
        let Some(market_id) = s(&m["marketId"]) else {
            drift("market without marketId", m);
            continue;
        };
        let mtitle = s(&m["title"]).unwrap_or_else(|| "Yes".into());
        let label = s(&m["team"]["name"]).unwrap_or_else(|| mtitle.clone());
        ends_at = ends_at.max(num(&m["closeTime"]).map_or(0, |t| (t * 1000.0) as i64));
        markets.push(Market {
            id: Market::make_id(V, &market_id),
            venue: V,
            kind: MarketKind::Prediction,
            symbol: market_id.clone(),
            name: if multi {
                format!("{title} — {mtitle}")
            } else {
                title.clone()
            },
            decimals: 3,
            tick: 0.001,
            lot: None,
            min_size: None,
            max_leverage: None,
            event_id: Some(id.clone()),
            isolated_only: false,
        });
        tickers.extend(parse_ticker(m, now_ms));
        outcomes.push(PredictionOutcome { market_id, label });
    }
    let source = raw
        .first()
        .and_then(|m| s(&m["provider"]))
        .unwrap_or_else(|| "polymarket".into());
    Some(ParsedEvent {
        event: PredictionEvent {
            id,
            title,
            category: s(&e["category"]).unwrap_or_default(),
            ends_at,
            volume_usd: micro(&e["volumeUsd"]).unwrap_or(0.0),
            source,
            outcomes,
        },
        markets,
        tickers,
    })
}

/// Market (from `/markets/{id}` or nested in an event) → Ticker. `last` = Yes mid (0–1).
/// 24h change not provided per market: 0; high/low/volume: None.
/// (`pricing.volume` is lifetime volume, probed in USD not µUSD, so not used as 24h.)
pub(crate) fn parse_ticker(m: &Value, now_ms: i64) -> Option<Ticker> {
    let id = s(&m["marketId"])?;
    let p = &m["pricing"];
    let last = match (micro(&p["buyYesPriceUsd"]), micro(&p["sellYesPriceUsd"])) {
        (Some(b), Some(s)) => (b + s) / 2.0,
        (Some(x), None) | (None, Some(x)) => x,
        _ => return None,
    };
    Some(Ticker {
        market_id: Market::make_id(V, &id),
        last,
        mark: None,
        change24h: 0.0,
        high24h: None,
        low24h: None,
        volume24h: None,
        open_interest_usd: None,
        funding_long: None,
        funding_short: None,
        index_price: None,
        next_funding_at: None,
        updated_at: now_ms,
    })
}

/// `GET /orderbook/{id}`: bids only, per side, ascending, not aggregated.
/// YES book: bids = YES bids; asks = 1 − NO bids. Prefer `*_dollars` (cents round sub-cent to 0).
pub(crate) fn parse_book(v: &Value, now_ms: i64) -> Book {
    let yes = side_levels(&v["yes_dollars"], &v["yes"]);
    let no = side_levels(&v["no_dollars"], &v["no"]);
    let lvl = |p: Decimal, size: f64| Level {
        price: f64::try_from(p).unwrap_or(0.0),
        size,
        venue: V,
    };
    Book {
        bids: yes.into_iter().rev().map(|(p, s)| lvl(p, s)).collect(),
        asks: no
            .into_iter()
            .rev()
            .map(|(p, s)| lvl(Decimal::ONE - p, s))
            .collect(),
        updated_at: now_ms,
    }
}

fn side_levels(dollars: &Value, cents: &Value) -> BTreeMap<Decimal, f64> {
    let mut out = BTreeMap::new();
    let (rows, scale) = match dollars.as_array() {
        Some(a) => (a.as_slice(), Decimal::ONE),
        None => (
            cents.as_array().map(Vec::as_slice).unwrap_or_default(),
            Decimal::ONE_HUNDRED,
        ),
    };
    for r in rows {
        let price = match &r[0] {
            Value::String(s) => s.parse::<Decimal>().ok(),
            Value::Number(n) => n.as_f64().and_then(|f| Decimal::try_from(f).ok()),
            _ => None,
        };
        let (Some(price), Some(size)) = (price, num(&r[1])) else {
            drift("orderbook level", r);
            continue;
        };
        let price = (price / scale).normalize();
        if size > 0.0 && price > Decimal::ZERO && price < Decimal::ONE {
            *out.entry(price).or_insert(0.0) += size;
        }
    }
    out
}

/// Desk interval → seconds.
pub(crate) fn interval_secs(iv: &str) -> Option<i64> {
    Some(match iv {
        "1m" => 60,
        "5m" => 300,
        "15m" => 900,
        "1h" => 3600,
        "4h" => 14_400,
        "1d" => 86_400,
        _ => return None,
    })
}

/// `GET /forecast?marketId=` → 5-min implied YES % points (~7 days). No OHLC endpoint exists
/// (`/markets/{id}/candles` 404), so candles are built by bucketing these points; volume = 0.
pub(crate) fn forecast_candles(v: &Value, step: i64, from: i64, to: i64) -> Vec<Candle> {
    let mut pts: Vec<(i64, f64)> = v["forecast_history"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|p| {
            Some((
                num(&p["end_period_ts"])? as i64,
                num(&p["numerical_forecast"])? / 100.0,
            ))
        })
        .filter(|(t, _)| (from..=to).contains(t))
        .collect();
    pts.sort_by_key(|p| p.0);
    let mut out: Vec<Candle> = vec![];
    for (t, p) in pts {
        let bucket = t - t.rem_euclid(step);
        match out.last_mut() {
            Some(c) if c.time == bucket => {
                c.high = c.high.max(p);
                c.low = c.low.min(p);
                c.close = p;
            }
            _ => out.push(Candle {
                time: bucket,
                open: p,
                high: p,
                low: p,
                close: p,
                volume: 0.0,
            }),
        }
    }
    out
}

/// One `/positions` row with the venue-specific bits the desk `Position` can't carry.
#[derive(Debug, Clone, PartialEq)]
pub struct PredictPosition {
    pub position: Position,
    /// Position PDA, used for sell / claim.
    pub pubkey: String,
    pub contracts_micro: u64,
    pub claimable: bool,
    pub claimed: bool,
    pub open_orders: u32,
    /// `open | closed | cancelled`.
    pub market_status: Option<String>,
    /// `yes | no` once resolved.
    pub result: Option<String>,
}

pub(crate) fn parse_positions(v: &Value) -> Vec<PredictPosition> {
    v["data"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|p| {
            let r = parse_position(p);
            if r.is_none() {
                drift("position missing pubkey/marketId/isYes", p);
            }
            r
        })
        .collect()
}

fn parse_position(p: &Value) -> Option<PredictPosition> {
    let pubkey = s(&p["pubkey"])?;
    // Older rows carry a 32-hex marketIdHash in `marketId`; metadata has the real id.
    let market_id = s(&p["marketMetadata"]["marketId"]).or_else(|| s(&p["marketId"]))?;
    let is_yes = p["isYes"].as_bool()?;
    let contracts_micro = num(&p["contractsMicro"])
        .or_else(|| num(&p["contractsDecimal"]).map(|d| d * 1e6))
        .unwrap_or(0.0)
        .max(0.0) as u64;
    let size = contracts_micro as f64 / 1e6;
    let entry = micro(&p["avgPriceUsd"]).unwrap_or(0.0);
    let claimable = p["claimable"].as_bool().unwrap_or(false);
    let result = s(&p["marketMetadata"]["result"]);
    let won = result.as_deref().map(|r| (r == "yes") == is_yes);
    let mark = micro(&p["markPriceUsd"])
        .or_else(|| micro(&p["sellPriceUsd"]))
        .unwrap_or(match won {
            Some(true) => 1.0,
            Some(false) => 0.0,
            None if claimable => 1.0,
            None => entry,
        });
    let value = micro(&p["valueUsd"]).unwrap_or(size * mark);
    let cost = micro(&p["totalCostUsd"]).unwrap_or(size * entry);
    let u_pnl = micro(&p["pnlUsdAfterFees"])
        .or_else(|| micro(&p["pnlUsd"]))
        .unwrap_or(value - cost);
    Some(PredictPosition {
        position: Position {
            venue: V,
            kind: MarketKind::Prediction,
            symbol: market_id,
            side: if is_yes { Side::Yes } else { Side::No },
            size,
            entry,
            mark,
            u_pnl,
            margin: 0.0,
            liq_px: None,
            equity_usd: value,
            claimable: Some(claimable),
            position_pubkey: Some(pubkey.clone()),
            take_profit: None,
            stop_loss: None,
        },
        pubkey,
        contracts_micro,
        claimable,
        claimed: p["claimed"].as_bool().unwrap_or(false),
        open_orders: num(&p["openOrders"]).unwrap_or(0.0) as u32,
        market_status: s(&p["marketMetadata"]["status"]),
        result,
    })
}

/// `GET /orders?ownerPubkey=` row. Only pending orders are listed (closed accounts vanish).
#[derive(Debug, Clone, PartialEq)]
pub struct PendingOrder {
    pub order_pubkey: String,
    pub market_id: String,
    pub side: Side,
    pub is_buy: bool,
    pub contracts: f64,
    /// Unix seconds, if present.
    pub created_at: Option<i64>,
}

pub(crate) fn parse_orders(v: &Value) -> Vec<PendingOrder> {
    v["data"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|o| {
            let r = (|| {
                Some(PendingOrder {
                    order_pubkey: s(&o["pubkey"]).or_else(|| s(&o["orderPubkey"]))?,
                    market_id: s(&o["marketMetadata"]["marketId"]).or_else(|| s(&o["marketId"]))?,
                    side: if o["isYes"].as_bool()? {
                        Side::Yes
                    } else {
                        Side::No
                    },
                    is_buy: o["isBuy"].as_bool()?,
                    contracts: num(&o["contractsMicro"]).unwrap_or(0.0) / 1e6,
                    created_at: num(&o["createdAt"]).map(|t| t as i64),
                })
            })();
            if r.is_none() {
                drift("order row", o);
            }
            r
        })
        .collect()
}

/// `GET /orders/status/{orderPubkey}`.
pub(crate) fn parse_order_status(v: &Value, client_id: &str) -> OrderResult {
    let raw = s(&v["status"]).unwrap_or_default();
    let status = match raw.replace('_', "").as_str() {
        "filled" => OrderStatus::Filled,
        "partiallyfilled" => OrderStatus::PartiallyFilled,
        "failed" | "rejected" => OrderStatus::Rejected,
        "cancelled" | "canceled" => OrderStatus::Cancelled,
        "created" | "pending" | "open" => OrderStatus::Pending,
        _ => {
            drift("order status", &v["status"]);
            OrderStatus::Pending
        }
    };
    let fill = v["history"]
        .as_array()
        .and_then(|h| h.iter().rev().find(|e| e["fillInfo"].is_object()))
        .map(|e| &e["fillInfo"]);
    let filled_size = fill
        .and_then(|f| num(&f["filledContractsMicro"]))
        .unwrap_or(0.0)
        / 1e6;
    let avg_price = fill
        .and_then(|f| micro(&f["avgFillPriceUsd"]))
        .filter(|p| *p > 0.0);
    let closed = v["latestEventType"].as_str() == Some("order_closed");
    OrderResult {
        client_id: client_id.into(),
        venue_order_id: s(&v["orderPubkey"]),
        status,
        filled_size,
        avg_price,
        tx_signature: s(&v["latestSignature"]),
        message: Some(if closed {
            format!("{raw} (closed)")
        } else {
            raw
        }),
    }
}

/// `POST /orders` / `DELETE /positions/{pk}` / `POST /positions/{pk}/claim` response.
#[derive(Debug, Clone)]
pub(crate) struct Built {
    pub tx_b64: String,
    pub last_valid_block_height: u64,
    pub order_pubkey: Option<String>,
    /// `execution.context`, echoed unchanged to `/execute`. Claims have none.
    pub context: Option<Value>,
}

pub(crate) fn parse_built(v: &Value) -> Result<Built> {
    let tx_b64 =
        s(&v["transaction"]).ok_or_else(|| Error::Decode("build: no transaction".into()))?;
    let last_valid_block_height = num(&v["txMeta"]["lastValidBlockHeight"])
        .ok_or_else(|| Error::Decode("build: no txMeta.lastValidBlockHeight".into()))?
        as u64;
    Ok(Built {
        tx_b64,
        last_valid_block_height,
        order_pubkey: s(&v["order"]["orderPubkey"]),
        context: Some(v["execution"]["context"].clone()).filter(|c| !c.is_null()),
    })
}

/// Polymarket Gamma id for a Jupiter id (PROBED 1:1: `POLY-<n>` = Gamma `/events/<n>` or
/// `/markets/<n>`). Team markets carry a `-<idx>` suffix that Gamma doesn't know.
pub fn gamma_id(jup_id: &str) -> Option<&str> {
    let rest = jup_id.strip_prefix("POLY-")?;
    let n = rest.split('-').next()?;
    n.bytes()
        .all(|b| b.is_ascii_digit())
        .then_some(n)
        .filter(|n| !n.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx(name: &str) -> Value {
        let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn events_parse() {
        let ev = parse_events(&fx("events.json"), 7);
        assert_eq!(ev.len(), 2, "event without eventId skipped");
        let e = &ev[0];
        assert_eq!(e.event.id, "POLY-770450");
        assert_eq!(e.event.title, "Fed Decision in December?");
        assert_eq!(e.event.category, "economics");
        assert_eq!(e.event.ends_at, 1_796_860_740_000);
        assert!((e.event.volume_usd - 115_596_263.0).abs() < 1e-6);
        assert_eq!(e.event.source, "polymarket");
        assert_eq!(e.event.outcomes.len(), 2, "market without marketId skipped");
        assert_eq!(e.event.outcomes[0].market_id, "POLY-3215008");
        assert_eq!(e.event.outcomes[0].label, "25 bps increase");
        let m = &e.markets[0];
        assert_eq!(m.id, "jupiter_predict:POLY-3215008");
        assert_eq!(m.symbol, "POLY-3215008");
        assert_eq!(m.kind, MarketKind::Prediction);
        assert_eq!(m.name, "Fed Decision in December? — 25 bps increase");
        assert_eq!(m.event_id.as_deref(), Some("POLY-770450"));
        assert_eq!(e.tickers.len(), 1, "null pricing → no ticker");
        assert!((e.tickers[0].last - 0.97).abs() < 1e-9);
        assert_eq!(e.tickers[0].updated_at, 7);
        // single-market team event: name = event title, label = team name
        let t = &ev[1];
        assert_eq!(t.markets[0].name, "Bitcoin Up or Down");
        assert_eq!(t.event.outcomes[0].label, "Down Team");
    }

    #[test]
    fn market_ticker_parse() {
        let t = parse_ticker(&fx("market.json"), 1).unwrap();
        assert_eq!(t.market_id, "jupiter_predict:POLY-3215008");
        assert!((t.last - 0.97).abs() < 1e-9);
        assert!(parse_ticker(&serde_json::json!({"marketId":"x","pricing":null}), 1).is_none());
        // numeric strings accepted
        let t = parse_ticker(
            &serde_json::json!({"marketId":"x","pricing":{"buyYesPriceUsd":"500000"}}),
            1,
        )
        .unwrap();
        assert_eq!(t.last, 0.5);
    }

    #[test]
    fn book_parse() {
        let b = parse_book(&fx("orderbook.json"), 3);
        // yes bids: 0.967 / 0.968 / 0.969 (+dup aggregated); best first
        assert_eq!(
            b.bids.iter().map(|l| l.price).collect::<Vec<_>>(),
            vec![0.969, 0.968, 0.967]
        );
        assert!((b.bids[0].size - (35_831.3 + 100.0)).abs() < 1e-6);
        // asks = 1 - no bids (0.029, 0.028, 0.027) → 0.971, 0.972, 0.973
        assert_eq!(
            b.asks.iter().map(|l| l.price).collect::<Vec<_>>(),
            vec![0.971, 0.972, 0.973]
        );
        assert_eq!(b.asks[0].size, 14_454.99);
        assert_eq!(b.updated_at, 3);
        // null / 502-ish body → empty
        let e = parse_book(&Value::Null, 0);
        assert!(e.bids.is_empty() && e.asks.is_empty());
        // cents fallback
        let c = parse_book(&serde_json::json!({"yes":[[40, 10]], "no":[[55, 5]]}), 0);
        assert_eq!(c.bids[0].price, 0.4);
        assert_eq!(c.asks[0].price, 0.45);
    }

    #[test]
    fn forecast_to_candles() {
        let v = fx("forecast.json");
        let c = forecast_candles(&v, 900, 0, i64::MAX);
        // points at 1796048100(+13s), +312s, +600s → bucket 1796048100; +900s → next bucket
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].time, 1_796_048_100);
        assert_eq!(
            (c[0].open, c[0].high, c[0].low, c[0].close),
            (0.9615, 0.97, 0.95, 0.96)
        );
        assert_eq!(c[1].open, 0.9);
        assert_eq!(c[0].volume, 0.0);
        assert_eq!(forecast_candles(&v, 900, 1_796_049_000, i64::MAX).len(), 1);
        assert!(forecast_candles(&Value::Null, 60, 0, 1).is_empty());
        assert_eq!(interval_secs("4h"), Some(14_400));
        assert_eq!(interval_secs("2m"), None);
    }

    #[test]
    fn positions_parse() {
        let ps = parse_positions(&fx("positions.json"));
        assert_eq!(ps.len(), 3, "row without pubkey skipped");
        let open = &ps[0];
        assert_eq!(open.pubkey, "8KEqvJD5N5aGAcJw6DBHyeohaVytTKRfhmmmxXgx6F61");
        assert_eq!(open.position.symbol, "POLY-7634440-1");
        assert_eq!(open.position.side, Side::Yes);
        assert_eq!(open.contracts_micro, 58_120_000);
        assert_eq!(open.position.size, 58.12);
        assert_eq!(open.position.entry, 0.08);
        // mark null on open market → entry; pnl null → value - cost
        assert_eq!(open.position.mark, 0.08);
        assert!((open.position.u_pnl - (58.12 * 0.08 - 4.6496)).abs() < 1e-9);
        assert!(!open.claimable);
        let priced = &ps[1];
        assert_eq!(priced.position.side, Side::No);
        assert_eq!(
            priced.position.symbol, "POLY-555",
            "metadata marketId beats hash"
        );
        assert_eq!(priced.position.mark, 0.46);
        assert_eq!(priced.position.equity_usd, 117.254);
        assert_eq!(priced.position.u_pnl, -1.5, "pnlUsdAfterFees preferred");
        assert_eq!(priced.open_orders, 1);
        let won = &ps[2];
        assert!(won.claimable && !won.claimed);
        assert_eq!(won.result.as_deref(), Some("yes"));
        assert_eq!(won.position.mark, 1.0);
        assert_eq!(won.position.equity_usd, 10.0);
    }

    #[test]
    fn order_status_parse() {
        let r = parse_order_status(&fx("order_status.json"), "c1");
        assert_eq!(r.client_id, "c1");
        assert_eq!(r.status, OrderStatus::PartiallyFilled);
        assert_eq!(r.filled_size, 58.12);
        assert_eq!(r.avg_price, Some(0.08));
        assert_eq!(
            r.venue_order_id.as_deref(),
            Some("ELqr4QiefocbfzsA7SsAtLJQsLLarxQT8pUTawQBVm1x")
        );
        assert_eq!(r.message.as_deref(), Some("partially_filled (closed)"));
        let p = parse_order_status(&serde_json::json!({"status":"created","history":[]}), "c");
        assert_eq!(p.status, OrderStatus::Pending);
        assert_eq!(p.filled_size, 0.0);
        let f = parse_order_status(&serde_json::json!({"status":"failed"}), "c");
        assert_eq!(f.status, OrderStatus::Rejected);
    }

    #[test]
    fn orders_parse() {
        let v = serde_json::json!({"data":[
            {"pubkey":"O1","marketId":"0be2b32c4de6264b2cc65f9331da680a","marketMetadata":{"marketId":"POLY-9"},
             "isYes":false,"isBuy":false,"contractsMicro":"10000000","createdAt":1796652764,"status":"pending"},
            {"orderPubkey":"O2","marketId":"POLY-8","isYes":true,"isBuy":true},
            {"marketId":"POLY-7","isYes":true,"isBuy":true}
        ]});
        let o = parse_orders(&v);
        assert_eq!(o.len(), 2);
        assert_eq!(o[0].market_id, "POLY-9");
        assert_eq!(o[0].side, Side::No);
        assert!(!o[0].is_buy);
        assert_eq!(o[0].contracts, 10.0);
        assert_eq!(o[0].created_at, Some(1_796_652_764));
        assert_eq!(o[1].order_pubkey, "O2");
    }

    #[test]
    fn built_parse() {
        let b = parse_built(&fx("order_build.json")).unwrap();
        assert_eq!(b.last_valid_block_height, 400_000_150);
        assert_eq!(
            b.order_pubkey.as_deref(),
            Some("ELqr4QiefocbfzsA7SsAtLJQsLLarxQT8pUTawQBVm1x")
        );
        assert_eq!(b.context, Some(serde_json::json!({"type":"create_order"})));
        assert!(parse_built(&serde_json::json!({"transaction":"AA=="})).is_err());
    }

    #[test]
    fn gamma_mapping() {
        assert_eq!(gamma_id("POLY-3215008"), Some("3215008"));
        assert_eq!(gamma_id("POLY-7579108-0"), Some("7579108"));
        assert_eq!(gamma_id("0be2b32c4de6264b2cc65f9331da680a"), None);
        assert_eq!(gamma_id("POLY-"), None);
    }
}
