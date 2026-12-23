//! Pacifica JSON → desk-model shapes. All Pacifica money fields are decimal strings.

use std::collections::HashMap;

use desk_model::{
    Book, Candle, Costs, Decimal, Error, Fill, FundingPayment, FundingRate, Level, MarginMode,
    Market, MarketKind, OnBook, OpenOrder, OpenOrderType, OrderResult, OrderSide, OrderStatus,
    Position, Result, Side, Ticker, Trade, Transfer, TransferKind, VenueAccount, VenueId,
    VenueStatus,
};
use rust_decimal::prelude::ToPrimitive;
use serde_json::Value;

const V: VenueId = VenueId::Pacifica;
const HOUR_MS: i64 = 3_600_000;

pub(crate) fn num(v: &Value, k: &str) -> Option<f64> {
    match v.get(k)? {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

pub(crate) fn dec(v: &Value, k: &str) -> Option<Decimal> {
    match v.get(k)? {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.to_string().parse().ok(),
        _ => None,
    }
}

fn str_of<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k)?.as_str()
}

fn arr(v: &Value) -> Result<&Vec<Value>> {
    v.as_array()
        .ok_or_else(|| Error::Decode(format!("want array, got {}", short(v))))
}

fn short(v: &Value) -> String {
    v.to_string().chars().take(200).collect()
}

/// Exact market metadata kept for order rounding.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MarketMeta {
    pub symbol: String,
    pub tick: Decimal,
    pub min_tick: Decimal,
    pub max_tick: Decimal,
    pub lot: Decimal,
    pub max_leverage: u32,
    pub min_order_usd: Decimal,
    pub max_order_usd: Decimal,
    pub isolated_only: bool,
}

/// `/info` → perps only (`instrument_type == "perpetual"`; spot rows like `SOL-USDC` dropped).
/// A row with an unreadable field is skipped, not fatal for the whole list.
pub(crate) fn markets(data: &Value) -> Result<Vec<MarketMeta>> {
    Ok(arr(data)?
        .iter()
        .filter(|r| str_of(r, "instrument_type").is_none_or(|t| t == "perpetual"))
        .filter_map(|r| {
            let m = market_row(r);
            if m.is_none() {
                tracing::warn!(row = %short(r), "pacifica: skipping unreadable market");
            }
            m
        })
        .collect())
}

fn market_row(r: &Value) -> Option<MarketMeta> {
    let tick = dec(r, "tick_size").filter(|d| *d > Decimal::ZERO)?;
    let lot = dec(r, "lot_size").filter(|d| *d > Decimal::ZERO)?;
    Some(MarketMeta {
        symbol: str_of(r, "symbol")?.to_string(),
        tick,
        min_tick: dec(r, "min_tick").unwrap_or(Decimal::ZERO),
        max_tick: dec(r, "max_tick").unwrap_or(Decimal::MAX),
        lot,
        max_leverage: r.get("max_leverage")?.as_u64()? as u32,
        min_order_usd: dec(r, "min_order_size").unwrap_or(Decimal::TEN),
        max_order_usd: dec(r, "max_order_size").unwrap_or(Decimal::MAX),
        isolated_only: r.get("isolated_only").and_then(Value::as_bool) == Some(true),
    })
}

/// `/info/fees`: the base tier (level 0) as (taker, maker). Fee tiers are per account; a
/// backtest assumes the base tier.
pub fn base_fees(v: &Value) -> Option<(f64, f64)> {
    let tier = v.as_array()?.iter().find(|t| t["level"] == 0)?;
    let rate = |k: &str| tier[k].as_str()?.parse().ok();
    Some((rate("taker_fee_rate")?, rate("maker_fee_rate")?))
}

impl MarketMeta {
    /// ponytail: maintenance assumed half the initial margin (Phoenix's published ratio);
    /// read it from the API if Pacifica ever exposes it.
    pub fn costs(&self, (taker_fee, maker_fee): (f64, f64)) -> Costs {
        Costs {
            taker_fee,
            maker_fee,
            maint_margin: 0.5 / f64::from(self.max_leverage.max(1)),
        }
    }

    pub fn to_model(&self) -> Market {
        Market {
            id: Market::make_id(V, &self.symbol),
            venue: V,
            kind: MarketKind::Perp,
            symbol: self.symbol.clone(),
            name: format!("{}-PERP", self.symbol),
            decimals: self.tick.normalize().scale(),
            tick: self.tick.to_f64().unwrap_or(0.0),
            lot: self.lot.to_f64(),
            // Pacifica's minimum is USD notional (min_order_size, enforced at order time);
            // the smallest base size is one lot.
            min_size: self.lot.to_f64(),
            max_leverage: Some(self.max_leverage),
            event_id: None,
            isolated_only: self.isolated_only,
            min_notional_usd: self.min_order_usd.to_f64(),
            costs: None,
            address: None,
            pool: None,
            image: None,
            coin_id: None,
            dex: None,
        }
    }
}

/// `/info/prices` or WS `prices` row → Ticker. Funding is per-hour; positive = longs pay.
/// Pacifica has no 24h high/low; they are None.
pub(crate) fn ticker(r: &Value) -> Option<Ticker> {
    let symbol = str_of(r, "symbol")?;
    let mark = num(r, "mark")?;
    let yesterday = num(r, "yesterday_price").unwrap_or(-1.0);
    // `funding` is the rate settled last hour; `next_funding` is the one accruing now (what
    // Phoenix's current rate means too).
    let funding = num(r, "next_funding").or_else(|| num(r, "funding"));
    let ts = r.get("timestamp").and_then(Value::as_i64).unwrap_or(0);
    Some(Ticker {
        market_id: Market::make_id(V, symbol),
        last: mark,
        mark: Some(mark),
        change24h: if yesterday > 0.0 {
            mark / yesterday - 1.0
        } else {
            0.0
        },
        high24h: None,
        low24h: None,
        volume24h: num(r, "volume_24h"),
        open_interest_usd: open_interest_usd(r),
        funding_long: funding,
        funding_short: funding.map(|f| -f),
        index_price: num(r, "oracle"),
        // Pacifica settles funding every hour, on the hour.
        next_funding_at: (ts > 0).then(|| (ts / HOUR_MS + 1) * HOUR_MS),
        market_cap_usd: None,
        fdv_usd: None,
        liquidity_usd: None,
        updated_at: ts,
    })
}

/// `open_interest` is base units despite the docs saying USD (live + Kimia) → × mark.
pub(crate) fn open_interest_usd(r: &Value) -> Option<f64> {
    Some(num(r, "open_interest")? * num(r, "mark")?)
}

pub(crate) fn marks(prices: &Value) -> HashMap<String, f64> {
    prices
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| Some((str_of(r, "symbol")?.to_string(), num(r, "mark")?)))
        .collect()
}

/// REST `/book` data or WS `book` data: `{s, l:[[bids],[asks]], t, li?}`.
pub(crate) fn book(d: &Value) -> Result<Book> {
    let sides = d
        .get("l")
        .and_then(Value::as_array)
        .filter(|l| l.len() == 2)
        .ok_or_else(|| Error::Decode(format!("book: {}", short(d))))?;
    let levels = |side: &Value| -> Result<Vec<Level>> {
        arr(side)?
            .iter()
            .map(|l| {
                Ok(Level {
                    price: num(l, "p").ok_or_else(|| Error::Decode("book level p".into()))?,
                    size: num(l, "a").ok_or_else(|| Error::Decode("book level a".into()))?,
                    venue: V,
                })
            })
            .collect()
    };
    Ok(Book {
        bids: levels(&sides[0])?,
        asks: levels(&sides[1])?,
        updated_at: d.get("t").and_then(Value::as_i64).unwrap_or(0),
    })
}

/// `/kline` row or WS `candle` data: `{t (ms), o, h, l, c, v}`.
pub(crate) fn candle(r: &Value) -> Result<Candle> {
    let g = |k| num(r, k).ok_or_else(|| Error::Decode(format!("candle {k}: {}", short(r))));
    Ok(Candle {
        time: r
            .get("t")
            .and_then(Value::as_i64)
            .ok_or_else(|| Error::Decode("candle t".into()))?
            / 1000,
        open: g("o")?,
        high: g("h")?,
        low: g("l")?,
        close: g("c")?,
        volume: g("v")?,
    })
}

/// WS `trades` row. `d`: open_long | close_short = taker buy. `tc` != normal = liquidation.
pub(crate) fn trade(r: &Value) -> Option<Trade> {
    let d = str_of(r, "d")?;
    Some(Trade {
        price: num(r, "p")?,
        size: num(r, "a")?,
        side: if d == "open_long" || d == "close_short" {
            OrderSide::Buy
        } else {
            OrderSide::Sell
        },
        time: r.get("t")?.as_i64()?,
        liquidation: str_of(r, "tc").is_some_and(|c| c != "normal"),
        usd: None,
        trader: None,
        tx: None,
    })
}

pub(crate) fn candles(data: &Value) -> Result<Vec<Candle>> {
    arr(data)?.iter().map(candle).collect()
}

/// Account summary in one shape for REST `/account` and WS `account_info`.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Info {
    pub equity: f64,
    pub balance: f64,
    pub available: f64,
    pub margin_used: f64,
}

pub(crate) fn info_rest(d: &Value) -> Info {
    Info {
        equity: num(d, "account_equity").unwrap_or(0.0),
        balance: num(d, "balance").unwrap_or(0.0),
        available: num(d, "available_to_spend").unwrap_or(0.0),
        margin_used: num(d, "total_margin_used").unwrap_or(0.0),
    }
}

pub(crate) fn info_ws(d: &Value) -> Info {
    Info {
        equity: num(d, "ae").unwrap_or(0.0),
        balance: num(d, "b").unwrap_or(0.0),
        available: num(d, "as").unwrap_or(0.0),
        margin_used: num(d, "mu").unwrap_or(0.0),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Pos {
    pub symbol: String,
    pub long: bool,
    pub amount: f64,
    pub entry: f64,
    pub margin: f64,
    pub isolated: bool,
    pub liq: Option<f64>,
}

fn side_long(s: Option<&str>, row: &Value) -> Result<bool> {
    match s {
        Some("bid") => Ok(true),
        Some("ask") => Ok(false),
        _ => Err(Error::Decode(format!("position side: {}", short(row)))),
    }
}

/// REST `/positions` rows.
pub(crate) fn positions_rest(data: &Value) -> Result<Vec<Pos>> {
    arr(data)?
        .iter()
        .map(|r| {
            Ok(Pos {
                symbol: str_of(r, "symbol")
                    .ok_or_else(|| Error::Decode("position symbol".into()))?
                    .to_string(),
                long: side_long(str_of(r, "side"), r)?,
                amount: num(r, "amount").unwrap_or(0.0),
                entry: num(r, "entry_price").unwrap_or(0.0),
                margin: num(r, "margin").unwrap_or(0.0),
                isolated: r.get("isolated").and_then(Value::as_bool).unwrap_or(false),
                liq: num(r, "liquidation_price"),
            })
        })
        .collect()
}

/// WS `account_positions` rows: `{s,d,a,p,m,i,l}`.
pub(crate) fn positions_ws(data: &Value) -> Result<Vec<Pos>> {
    arr(data)?
        .iter()
        .map(|r| {
            Ok(Pos {
                symbol: str_of(r, "s")
                    .ok_or_else(|| Error::Decode("position s".into()))?
                    .to_string(),
                long: side_long(str_of(r, "d"), r)?,
                amount: num(r, "a").unwrap_or(0.0),
                entry: num(r, "p").unwrap_or(0.0),
                margin: num(r, "m").unwrap_or(0.0),
                isolated: r.get("i").and_then(Value::as_bool).unwrap_or(false),
                liq: num(r, "l"),
            })
        })
        .collect()
}

/// Field names of one open-order row; REST and WS name the same fields differently.
struct OrderKeys {
    id: &'static str,
    client_id: &'static str,
    symbol: &'static str,
    side: &'static str,
    price: &'static str,
    amount: &'static str,
    filled: &'static str,
    cancelled: &'static str,
    order_type: &'static str,
    stop_price: &'static str,
    reduce_only: &'static str,
    created: &'static str,
}

const REST_ORDER_KEYS: OrderKeys = OrderKeys {
    id: "order_id",
    client_id: "client_order_id",
    symbol: "symbol",
    side: "side",
    price: "price",
    amount: "initial_amount",
    filled: "filled_amount",
    cancelled: "cancelled_amount",
    order_type: "order_type",
    stop_price: "stop_price",
    reduce_only: "reduce_only",
    created: "created_at",
};

/// WS has no cancelled amount ("" never matches): a cancel arrives as its own status.
const WS_ORDER_KEYS: OrderKeys = OrderKeys {
    id: "i",
    client_id: "I",
    symbol: "s",
    side: "d",
    price: "ip",
    amount: "a",
    filled: "f",
    cancelled: "",
    order_type: "ot",
    stop_price: "sp",
    reduce_only: "r",
    created: "ct",
};

fn open_order_type(s: Option<&str>) -> OpenOrderType {
    match s {
        Some("market") => OpenOrderType::Market,
        Some("stop_market" | "stop_loss_market") => OpenOrderType::StopMarket,
        Some("stop_limit" | "stop_loss_limit") => OpenOrderType::StopLimit,
        Some("take_profit_market") => OpenOrderType::TakeProfitMarket,
        Some("take_profit_limit") => OpenOrderType::TakeProfitLimit,
        _ => OpenOrderType::Limit,
    }
}

fn open_order_row(r: &Value, k: &OrderKeys) -> Result<OpenOrder> {
    let bad = || Error::Decode(format!("open order: {}", short(r)));
    let filled = num(r, k.filled).unwrap_or(0.0);
    let cancelled = num(r, k.cancelled).unwrap_or(0.0);
    Ok(OpenOrder {
        venue: V,
        symbol: str_of(r, k.symbol).ok_or_else(bad)?.to_string(),
        side: match str_of(r, k.side) {
            Some("bid") => OrderSide::Buy,
            Some("ask") => OrderSide::Sell,
            _ => return Err(bad()),
        },
        outcome: None,
        // Stop/market rows carry no (or zero) limit price.
        price: num(r, k.price).filter(|p| *p > 0.0),
        size: (num(r, k.amount).ok_or_else(bad)? - filled - cancelled).max(0.0),
        status: if filled > 0.0 {
            OrderStatus::PartiallyFilled
        } else {
            OrderStatus::Open
        },
        order_type: open_order_type(str_of(r, k.order_type)),
        trigger_price: num(r, k.stop_price).filter(|p| *p > 0.0),
        // a TP/SL type only ever closes; a plain stop says which it is
        reduce_only: r.get(k.reduce_only).and_then(Value::as_bool) == Some(true)
            || str_of(r, k.order_type)
                .is_some_and(|t| t.starts_with("take_profit") || t.starts_with("stop_loss")),
        terms: None,
        venue_order_id: r
            .get(k.id)
            .filter(|v| !v.is_null())
            .map(id_string)
            .ok_or_else(bad)?,
        client_id: str_of(r, k.client_id).map(str::to_string),
        created_at: r.get(k.created).and_then(Value::as_i64),
    })
}

/// REST `/orders` rows.
pub(crate) fn orders_rest(data: &Value) -> Result<Vec<OpenOrder>> {
    arr(data)?
        .iter()
        .map(|r| open_order_row(r, &REST_ORDER_KEYS))
        .collect()
}

/// WS `account_order_updates` rows applied to the open set by order id:
/// open/partially_filled upserts, any other status removes.
pub(crate) fn apply_order_updates(orders: &mut Vec<OpenOrder>, data: &Value) -> Result<()> {
    for r in arr(data)? {
        let o = open_order_row(r, &WS_ORDER_KEYS)?;
        orders.retain(|x| x.venue_order_id != o.venue_order_id);
        if matches!(str_of(r, "os"), Some("open" | "partially_filled")) {
            orders.push(o);
        }
    }
    Ok(())
}

/// `/account/settings` → per-symbol leverage. Markets left at default (max) are omitted
/// by the venue. `data` is an object; leverage may be a number or a string.
pub(crate) fn leverages(settings: &Value) -> HashMap<String, f64> {
    settings
        .get("margin_settings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| Some((str_of(r, "symbol")?.to_string(), num(r, "leverage")?)))
        .collect()
}

/// Everything needed to build a full account snapshot.
#[derive(Debug, Clone, Default)]
pub(crate) struct AccountState {
    pub info: Info,
    pub positions: Vec<Pos>,
    pub marks: HashMap<String, f64>,
    /// Effective leverage per symbol (settings, else market max).
    pub leverage: HashMap<String, f64>,
    pub orders: Vec<OpenOrder>,
}

#[derive(Clone, Copy)]
enum TriggerLeg {
    TakeProfit,
    StopLoss,
}

impl AccountState {
    /// Trigger price of the resting TP or SL order that closes this position. For the SL only
    /// orders covering all of it count (size 0 = follows the position), nearest first: a trail
    /// relies on it.
    fn trigger_price(&self, p: &Pos, leg: TriggerLeg) -> Option<f64> {
        let closing_side = if p.long {
            OrderSide::Sell
        } else {
            OrderSide::Buy
        };
        let mut prices = self
            .orders
            .iter()
            .filter(|o| o.is_protective() && o.symbol == p.symbol && o.side == closing_side)
            .filter(|o| match leg {
                TriggerLeg::TakeProfit => matches!(
                    o.order_type,
                    OpenOrderType::TakeProfitMarket | OpenOrderType::TakeProfitLimit
                ),
                TriggerLeg::StopLoss => {
                    matches!(
                        o.order_type,
                        OpenOrderType::StopMarket | OpenOrderType::StopLimit
                    ) && (o.size == 0.0 || o.size >= p.amount * 0.999)
                }
            })
            .filter_map(|o| o.trigger_price);
        match (leg, p.long) {
            (TriggerLeg::TakeProfit, _) => prices.next(),
            (TriggerLeg::StopLoss, true) => prices.reduce(f64::max),
            (TriggerLeg::StopLoss, false) => prices.reduce(f64::min),
        }
    }

    pub fn snapshot(&self) -> VenueAccount {
        let positions: Vec<Position> = self
            .positions
            .iter()
            .filter(|p| p.amount > 0.0)
            .map(|p| {
                let mark = self.marks.get(&p.symbol).copied().unwrap_or(p.entry);
                let sign = if p.long { 1.0 } else { -1.0 };
                let u_pnl = (mark - p.entry) * p.amount * sign;
                let margin = if p.isolated {
                    p.margin
                } else {
                    // Cross: initial margin at the symbol's leverage.
                    self.leverage
                        .get(&p.symbol)
                        .filter(|l| **l > 0.0)
                        .map_or(0.0, |l| p.amount * mark / l)
                };
                Position {
                    venue: V,
                    kind: MarketKind::Perp,
                    symbol: p.symbol.clone(),
                    side: if p.long { Side::Long } else { Side::Short },
                    size: p.amount,
                    entry: p.entry,
                    mark,
                    u_pnl,
                    margin,
                    // Venue reports nonsense (negative) when liquidation is unreachable.
                    liq_px: p.liq.filter(|l| *l > 0.0),
                    equity_usd: margin + u_pnl,
                    claimable: None,
                    position_pubkey: None,
                    take_profit: self.trigger_price(p, TriggerLeg::TakeProfit),
                    stop_loss: self.trigger_price(p, TriggerLeg::StopLoss),
                    margin_mode: Some(match p.isolated {
                        true => MarginMode::Isolated,
                        false => MarginMode::Cross,
                    }),
                }
            })
            .collect();
        VenueAccount {
            venue: V,
            status: VenueStatus::Ok,
            equity_usd: self.info.equity,
            u_pnl: positions.iter().map(|p| p.u_pnl).sum(),
            positions,
            open_orders: self.orders.clone(),
            collateral_usd: Some(self.info.balance),
            available_usd: Some(self.info.available),
            margin_used_usd: Some(self.info.margin_used),
            balances: vec![],
            pools: vec![],
            twaps: vec![],
        }
    }
}

/// Finds `client_id` in `/orders` (open) rows.
pub(crate) fn open_order(data: &Value, client_id: &str) -> Option<OrderResult> {
    let r = data
        .as_array()?
        .iter()
        .find(|r| str_of(r, "client_order_id") == Some(client_id))?;
    let filled = num(r, "filled_amount").unwrap_or(0.0);
    Some(OrderResult {
        client_id: client_id.to_string(),
        venue_order_id: r.get("order_id").map(id_string),
        status: if filled > 0.0 {
            OrderStatus::PartiallyFilled
        } else {
            OrderStatus::Open
        },
        filled_size: filled,
        avg_price: None,
        tx_signature: None,
        message: None,
    })
}

/// One order by its id, from `/orders` or `/orders/history` rows.
pub(crate) fn on_book(data: &Value, order_id: &str) -> Result<Option<OnBook>> {
    let mut rows = arr(data)?.iter();
    let Some(r) = rows.find(|r| r.get("order_id").map(id_string).as_deref() == Some(order_id))
    else {
        return Ok(None);
    };
    let of = |key: &str| dec(r, key);
    let size = of("initial_amount").or_else(|| of("amount"));
    let (Some(size), Some(filled)) = (size, of("filled_amount")) else {
        return Err(Error::Decode(format!("order size: {}", short(r))));
    };
    Ok(Some(OnBook {
        // rows of open orders carry no status
        is_open: matches!(
            str_of(r, "order_status"),
            None | Some("open" | "partially_filled")
        ),
        left: size - filled,
    }))
}

/// Finds `client_id` in `/orders/history` rows.
pub(crate) fn history_order(data: &Value, client_id: &str) -> Option<OrderResult> {
    let r = data
        .as_array()?
        .iter()
        .find(|r| str_of(r, "client_order_id") == Some(client_id))?;
    let filled = num(r, "filled_amount").unwrap_or(0.0);
    // Any fill wins over the terminal state: a partial fill then cancel is still a fill.
    let status = match str_of(r, "order_status") {
        Some("filled") => OrderStatus::Filled,
        _ if filled > 0.0 => OrderStatus::PartiallyFilled,
        Some("cancelled") => OrderStatus::Cancelled,
        Some("rejected") => OrderStatus::Rejected,
        Some("open") => OrderStatus::Open,
        _ => OrderStatus::Pending,
    };
    Some(OrderResult {
        client_id: client_id.to_string(),
        venue_order_id: r.get("order_id").map(id_string),
        status,
        filled_size: filled,
        avg_price: num(r, "average_filled_price").filter(|p| *p > 0.0),
        tx_signature: None,
        message: str_of(r, "reason").map(str::to_string),
    })
}

/// REST `/trades/history` rows. `entry_price` is the fill price; `price` is the current mark.
/// REST `/funding_rate/history` rows (newest first) → rates in `[from, to]`, oldest first.
/// The rate settled at `created_at` is the row's `next_funding_rate`; its `funding_rate` is
/// the previous hour's (live payouts 2026-12-08 match `next_funding_rate`).
pub(crate) fn funding_history(data: &Value, from: i64, to: i64) -> Result<Vec<FundingRate>> {
    let mut out = vec![];
    for r in arr(data)? {
        let time = r.get("created_at").and_then(Value::as_i64);
        let (Some(time), Some(rate)) = (time, num(r, "next_funding_rate")) else {
            return Err(Error::Decode(format!("funding rate: {}", short(r))));
        };
        if (from..=to).contains(&time) {
            out.push(FundingRate { time, rate });
        }
    }
    out.sort_by_key(|f| f.time);
    Ok(out)
}

/// `/funding/history?account=` rows at or after `since` (unix ms). `payout` is signed USD
/// (positive = received), `amount` the position size it was paid on.
pub(crate) fn funding_payments(data: &Value, since: i64) -> Result<Vec<FundingPayment>> {
    let mut out = vec![];
    for r in arr(data)? {
        let at = r.get("created_at").and_then(Value::as_i64);
        let (Some(at), Some(symbol), Some(payout_usd), Some(size)) =
            (at, str_of(r, "symbol"), num(r, "payout"), num(r, "amount"))
        else {
            return Err(Error::Decode(format!("funding payment: {}", short(r))));
        };
        if at >= since {
            out.push(FundingPayment {
                symbol: symbol.to_string(),
                payout_usd,
                position_size: size.abs(),
                at,
            });
        }
    }
    Ok(out)
}

/// `/account/balance/history` rows at or after `since` (unix ms) that moved money in or out;
/// `amount` is signed. Trading, funding and payouts are results, not transfers.
pub(crate) fn transfers(data: &Value, since: i64) -> Result<Vec<Transfer>> {
    let mut out = vec![];
    for r in arr(data)? {
        let at = r.get("created_at").and_then(Value::as_i64);
        let (Some(at), Some(event), Some(usd)) = (at, str_of(r, "event_type"), num(r, "amount"))
        else {
            return Err(Error::Decode(format!("balance history: {}", short(r))));
        };
        let kind = match event {
            e if e.starts_with("deposit") => TransferKind::Deposit,
            e if e.starts_with("withdraw") => TransferKind::Withdrawal,
            "subaccount_transfer" => TransferKind::Internal,
            _ => continue,
        };
        if at >= since {
            out.push(Transfer {
                kind,
                usd,
                asset: "USDC".into(),
                amount: usd,
                at,
                // not in this list
                tx: None,
            });
        }
    }
    Ok(out)
}

pub(crate) fn fills(data: &Value) -> Result<Vec<Fill>> {
    arr(data)?
        .iter()
        .map(|r| {
            let bad = || Error::Decode(format!("fill: {}", short(r)));
            Ok(Fill {
                id: r.get("history_id").map(id_string).ok_or_else(bad)?,
                venue: V,
                symbol: str_of(r, "symbol").ok_or_else(bad)?.to_string(),
                side: match str_of(r, "side") {
                    Some("open_long" | "close_short") => OrderSide::Buy,
                    Some("open_short" | "close_long") => OrderSide::Sell,
                    _ => return Err(bad()),
                },
                price: num(r, "entry_price").ok_or_else(bad)?,
                size: num(r, "amount").ok_or_else(bad)?,
                fee_usd: num(r, "fee").unwrap_or(0.0),
                pnl_usd: num(r, "pnl"),
                at: r
                    .get("created_at")
                    .and_then(Value::as_i64)
                    .ok_or_else(bad)?,
                order_id: r.get("order_id").map(id_string),
                tx_sig: None,
            })
        })
        .collect()
}

pub(crate) fn id_string(v: &Value) -> String {
    v.as_str()
        .map(str::to_string)
        .unwrap_or_else(|| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn base_fee_tier_and_costs() {
        let d = json!([
            {"level":1,"maker_fee_rate":"0.00012","taker_fee_rate":"0.00038"},
            {"level":0,"maker_fee_rate":"0.00015","taker_fee_rate":"0.0004"}
        ]);
        let fees = base_fees(&d).unwrap();
        assert_eq!(fees, (0.0004, 0.00015));
        assert_eq!(base_fees(&json!([])), None);
        let eth = market_row(&json!({"symbol":"ETH","tick_size":"0.1","lot_size":"0.0001","max_leverage":50,"min_order_size":"10","max_order_size":"5000000"})).unwrap();
        assert_eq!(
            eth.costs(fees),
            Costs {
                taker_fee: 0.0004,
                maker_fee: 0.00015,
                maint_margin: 0.01
            }
        );
    }

    #[test]
    fn fills_rows() {
        let d = json!([
            {"history_id":19329801,"order_id":315293920,"symbol":"BTC","amount":"0.1","price":"90000","entry_price":"89500","fee":"4.47","pnl":"-12.5","event_type":"fulfill_taker","side":"close_long","created_at":1765000000000_i64,"cause":"normal"},
            {"history_id":2,"symbol":"SOL","amount":"3","price":"140","entry_price":"139.5","fee":"0.2","pnl":"0","side":"open_short","created_at":1,"cause":"normal"}
        ]);
        let f = fills(&d).unwrap();
        assert_eq!(f[0].id, "19329801");
        assert_eq!(f[0].order_id.as_deref(), Some("315293920"));
        assert_eq!(f[1].order_id, None);
        assert_eq!(f[0].side, OrderSide::Sell);
        assert_eq!(f[0].price, 89500.0);
        assert_eq!(f[0].pnl_usd, Some(-12.5));
        assert_eq!(f[1].side, OrderSide::Sell);
        assert!(fills(&json!([{"history_id":3,"symbol":"X","side":"weird"}])).is_err());
    }

    #[test]
    fn parses_markets_perps_only() {
        let d = json!([
            {"symbol":"SOL","tick_size":"0.01","min_tick":"0","max_tick":"1000000","lot_size":"0.01","max_leverage":20,"isolated_only":false,"min_order_size":"10","max_order_size":"1000000","instrument_type":"perpetual"},
            {"symbol":"kBONK","tick_size":"0.000001","lot_size":"1","max_leverage":10,"min_order_size":"10","max_order_size":"1000000","instrument_type":"perpetual"},
            {"symbol":"SOL-USDC","tick_size":"0.01","lot_size":"0.01","max_leverage":1,"instrument_type":"spot"},
            {"symbol":"BAD","tick_size":"","lot_size":"1","max_leverage":5}
        ]);
        let m = markets(&d).unwrap();
        assert_eq!(m.len(), 2);
        let sol = m[0].to_model();
        assert_eq!(sol.id, "pacifica:SOL");
        assert_eq!(sol.name, "SOL-PERP");
        assert_eq!(sol.decimals, 2);
        assert_eq!(sol.tick, 0.01);
        assert_eq!(sol.max_leverage, Some(20));
        assert_eq!(m[1].to_model().decimals, 6);
        assert_eq!(m[1].symbol, "kBONK");
    }

    #[test]
    fn parses_funding_history_in_range_oldest_first() {
        // HYPE rows captured live (newest first). The account payout at 1796734808494 used
        // -0.00001124: the newest row's next_funding_rate.
        let d = json!([
            {"oracle_price":"59.493848","funding_rate":"-0.00001351","next_funding_rate":"-0.00001124","created_at":1796734803594i64},
            {"oracle_price":"60.036122","funding_rate":"0.0000011","next_funding_rate":"-0.00001351","created_at":1796731203594i64},
            {"oracle_price":"59.778476","funding_rate":"0.00000714","next_funding_rate":"0.0000011","created_at":1796727603593i64}
        ]);
        let f = funding_history(&d, 1796731203594, 1796734803594).unwrap();
        assert_eq!(
            f,
            [
                FundingRate {
                    time: 1796731203594,
                    rate: -0.00001351
                },
                FundingRate {
                    time: 1796734803594,
                    rate: -0.00001124
                }
            ]
        );
        assert!(funding_history(&json!([{"created_at": 1}]), 0, 9).is_err());
    }

    #[test]
    fn parses_funding_payments_since() {
        // Live rows: short (ask) received at a positive rate, paid at a negative one.
        let d = json!([
            {"history_id":66118081,"symbol":"ZEC","side":"ask","amount":"34.3","payout":"0.323955","rate":"0.0000125","created_at":1796734819294i64},
            {"history_id":66115926,"symbol":"HYPE","side":"ask","amount":"1178.55","payout":"-0.787719","rate":"-0.00001124","created_at":1796734808494i64}
        ]);
        let p = funding_payments(&d, 1796734808494).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].symbol, "HYPE");
        assert_eq!(p[1].payout_usd, -0.787719);
        assert_eq!(p[1].position_size, 1178.55);
        assert_eq!(funding_payments(&d, 1796734819294).unwrap().len(), 1);
        assert!(funding_payments(&json!([{"symbol":"X"}]), 0).is_err());
    }

    #[test]
    fn transfers_are_signed_and_leave_results_out() {
        // Live rows, plus a payout and funding.
        let row = |event: &str, amount: &str, at: i64| json!({"amount":amount,"balance":"1","pending_balance":"0","event_type":event,"created_at":at});
        let d = json!([
            row("deposit", "57350.506894", 5),
            row("payout", "9", 5),
            row("funding", "-1", 5),
            row("withdraw", "-2000", 4),
            row("subaccount_transfer", "-3000", 3),
            row("deposit_release", "65386.344756", 1)
        ]);
        let usd: Vec<f64> = transfers(&d, 3).unwrap().iter().map(|t| t.usd).collect();
        assert_eq!(usd, [57350.506894, -2000.0, -3000.0]);
        let kinds: Vec<_> = transfers(&d, 3).unwrap().iter().map(|t| t.kind).collect();
        use TransferKind::*;
        assert_eq!(kinds, [Deposit, Withdrawal, Internal]);
        assert!(transfers(&json!([{"event_type":"deposit"}]), 0).is_err());
    }

    #[test]
    fn parses_ticker_and_oi() {
        let r = json!({"funding":"0.0000125","mark":"110","mid":"110","next_funding":"0.000008","open_interest":"2","oracle":"110","symbol":"SOL","timestamp":1796652765234i64,"volume_24h":"5705.5","yesterday_price":"100"});
        let t = ticker(&r).unwrap();
        assert_eq!(t.market_id, "pacifica:SOL");
        assert!((t.change24h - 0.1).abs() < 1e-12);
        assert_eq!(
            t.funding_long,
            Some(0.000008),
            "next_funding, not last settled"
        );
        assert_eq!(t.funding_short, Some(-0.000008));
        assert_eq!(t.updated_at, 1796652765234);
        assert_eq!(t.index_price, Some(110.0));
        assert_eq!(
            t.next_funding_at,
            Some(1796655600000),
            "next top of the hour"
        );
        assert_eq!(open_interest_usd(&r), Some(220.0));
        // Testnet sends yesterday_price "-1".
        let r = json!({"symbol":"X","mark":"1","yesterday_price":"-1"});
        assert_eq!(ticker(&r).unwrap().change24h, 0.0);
    }

    #[test]
    fn parses_book_and_candles() {
        let d = json!({"s":"SOL","l":[[{"p":"61.03","a":"791.05","n":16},{"p":"61.02","a":"1","n":1}],[{"p":"61.04","a":"70.66","n":2}]],"t":1796652792419i64,"li":18051941224i64});
        let b = book(&d).unwrap();
        assert_eq!(b.bids[0].price, 61.03);
        assert_eq!(b.bids[1].size, 1.0);
        assert_eq!(b.asks[0].price, 61.04);
        assert_eq!(b.updated_at, 1796652792419);
        assert!(book(&json!({"l":[[]]})).is_err());
        let c = candles(&json!([{"t":1796601600000i64,"T":1796605200000i64,"s":"SOL","i":"1h","o":"61.13","c":"60.75","h":"61.36","l":"60.75","v":"836.36","n":345}])).unwrap();
        assert_eq!(c[0].time, 1796601600);
        assert_eq!(c[0].close, 60.75);
    }

    #[test]
    fn builds_account_snapshot() {
        let info = info_rest(
            &json!({"balance":"1000","account_equity":"1050","available_to_spend":"900","total_margin_used":"150"}),
        );
        let rest = positions_rest(&json!([
            {"symbol":"BTC","side":"bid","amount":"0.5","entry_price":"100","margin":"0","isolated":false,"liquidation_price":"-1696364.1"},
            {"symbol":"SOL","side":"ask","amount":"10","entry_price":"60","margin":"40","isolated":true,"liquidation_price":"70"}
        ])).unwrap();
        let ws = positions_ws(&json!([
            {"s":"BTC","d":"bid","a":"0.5","p":"100","m":"0","f":"-1","i":false,"l":"-1696364.1","t":1,"li":2},
            {"s":"SOL","d":"ask","a":"10","p":"60","m":"40","i":true,"l":"70"}
        ])).unwrap();
        assert_eq!(rest, ws);
        assert_eq!(
            info_ws(&json!({"b":"1000","ae":"1050","as":"900","mu":"150"})),
            info
        );
        let st = AccountState {
            info,
            positions: rest,
            marks: HashMap::from([("BTC".into(), 110.0), ("SOL".into(), 58.0)]),
            leverage: HashMap::from([("BTC".into(), 5.0)]),
            orders: vec![],
        };
        let a = st.snapshot();
        assert_eq!(a.equity_usd, 1050.0);
        assert_eq!(a.available_usd, Some(900.0));
        let btc = &a.positions[0];
        assert_eq!(btc.side, Side::Long);
        assert_eq!(btc.u_pnl, 5.0);
        assert_eq!(btc.margin, 11.0); // 0.5 * 110 / 5
        assert_eq!(btc.liq_px, None);
        let sol = &a.positions[1];
        assert_eq!(sol.side, Side::Short);
        assert_eq!(sol.u_pnl, 20.0);
        assert_eq!(sol.margin, 40.0);
        assert_eq!(sol.liq_px, Some(70.0));
        assert_eq!(a.u_pnl, 25.0);
        assert!(positions_rest(&json!([{"symbol":"X","side":"long"}])).is_err());
    }

    #[test]
    fn parses_open_orders() {
        let rest = orders_rest(&json!([
            {"order_id":315979358,"client_order_id":"c1","symbol":"SOL","side":"bid","price":"100.5","initial_amount":"2","filled_amount":"0.5","cancelled_amount":"0.25","stop_price":null,"order_type":"limit","reduce_only":false,"created_at":1748000000000i64,"updated_at":1748000000001i64},
            {"order_id":7,"client_order_id":null,"symbol":"BTC","side":"ask","price":"0","initial_amount":"1","filled_amount":"0","cancelled_amount":"0","order_type":"stop_market","created_at":5}
        ])).unwrap();
        let mut ws = rest.clone();
        apply_order_updates(&mut ws, &json!([
            {"i":7,"I":null,"s":"BTC","d":"ask","p":"0","ip":"0","a":"1","f":"0","oe":"cancel","os":"cancelled","ct":5},
            {"i":9,"I":"c2","s":"ETH","d":"ask","p":"0","ip":"3000","a":"2","f":"0.5","oe":"fulfill_limit","os":"partially_filled","ct":6}
        ])).unwrap();
        assert_eq!(ws.len(), 2);
        assert_eq!(ws[0], rest[0]);
        assert_eq!(
            (ws[1].price, ws[1].size, ws[1].status),
            (Some(3000.0), 1.5, OrderStatus::PartiallyFilled)
        );
        let o = &rest[0];
        assert_eq!(
            (o.side, o.price, o.size),
            (OrderSide::Buy, Some(100.5), 1.25)
        );
        assert_eq!(o.status, OrderStatus::PartiallyFilled);
        assert_eq!(o.venue_order_id, "315979358");
        assert_eq!(o.client_id.as_deref(), Some("c1"));
        assert_eq!(o.created_at, Some(1748000000000));
        let o = &rest[1];
        assert_eq!(
            (o.side, o.price, o.status),
            (OrderSide::Sell, None, OrderStatus::Open)
        );
        assert_eq!(o.client_id, None);
        assert_eq!(rest[0].order_type, OpenOrderType::Limit);
        assert_eq!(o.order_type, OpenOrderType::StopMarket);
        assert!(o.order_type.is_trigger());
        assert!(
            orders_rest(&json!([{"order_id":1,"symbol":"X","side":"long","initial_amount":"1"}]))
                .is_err()
        );
        let st = AccountState {
            orders: rest,
            ..Default::default()
        };
        assert_eq!(st.snapshot().open_orders.len(), 2);
    }

    #[test]
    fn position_shows_its_tpsl_orders() {
        let row = |id: u64, side: &str, ot: &str, sp: &str| {
            json!({"order_id":id,"symbol":"SOL","side":side,"price":"0","initial_amount":"0",
                   "order_type":ot,"stop_price":sp,"created_at":1})
        };
        let mut partial = row(4, "ask", "stop_market", "95");
        partial["initial_amount"] = json!("0.4");
        let orders = orders_rest(&json!([
            row(1, "ask", "take_profit_market", "130"),
            // Covers 0.4 of 1: the position isn't protected at 95.
            partial,
            row(5, "ask", "stop_loss_market", "80"),
            row(2, "ask", "stop_loss_limit", "90"),
            // Same symbol, opening side: not this position's TP/SL.
            row(3, "bid", "take_profit_market", "50"),
        ]))
        .unwrap();
        assert_eq!(orders[0].trigger_price, Some(130.0));
        assert_eq!(orders[3].order_type, OpenOrderType::StopLimit);
        let st = AccountState {
            positions: vec![Pos {
                symbol: "SOL".into(),
                long: true,
                amount: 1.0,
                entry: 100.0,
                margin: 0.0,
                isolated: false,
                liq: None,
            }],
            orders,
            ..Default::default()
        };
        let p = &st.snapshot().positions[0];
        assert_eq!((p.take_profit, p.stop_loss), (Some(130.0), Some(90.0)));
    }

    #[test]
    fn ws_order_update_reads_type_and_stop_price() {
        let mut orders = vec![];
        apply_order_updates(&mut orders, &json!([
            {"i":5,"I":null,"s":"SOL","d":"ask","ip":"0","a":"1","f":"0","os":"open","ot":"take_profit_limit","sp":"140","ct":1}
        ])).unwrap();
        assert_eq!(orders[0].order_type, OpenOrderType::TakeProfitLimit);
        assert_eq!(orders[0].trigger_price, Some(140.0));
    }

    #[test]
    fn reads_leverage_settings_object() {
        let l = leverages(
            &json!({"can_rfq":false,"margin_settings":[{"symbol":"BTC","isolated":false,"leverage":10},{"symbol":"ETH","leverage":"3"}],"spot_settings":[]}),
        );
        assert_eq!(l["BTC"], 10.0);
        assert_eq!(l["ETH"], 3.0);
    }

    #[test]
    fn finds_orders_by_client_id() {
        let open = json!([{"order_id":15448263965i64,"client_order_id":"a","symbol":"BTC","initial_amount":"1","filled_amount":"0.2"}]);
        let o = open_order(&open, "a").unwrap();
        assert_eq!(o.status, OrderStatus::PartiallyFilled);
        assert_eq!(o.venue_order_id.as_deref(), Some("15448263965"));
        assert!(open_order(&open, "b").is_none());
        let hist = json!([
            {"order_id":8,"client_order_id":"b","order_status":"rejected","filled_amount":"0","average_filled_price":"0","reason":"self_trade_prevented"},
            {"order_id":7,"client_order_id":"a","order_status":"filled","filled_amount":"0.5","average_filled_price":"101.5"}
        ]);
        let a = history_order(&hist, "a").unwrap();
        assert_eq!(
            (a.status, a.filled_size, a.avg_price),
            (OrderStatus::Filled, 0.5, Some(101.5))
        );
        let b = history_order(&hist, "b").unwrap();
        assert_eq!(b.status, OrderStatus::Rejected);
        assert_eq!(b.avg_price, None);
        assert_eq!(b.message.as_deref(), Some("self_trade_prevented"));
        let st = |s: &str, f: &str| {
            history_order(
                &json!([{"order_id":1,"client_order_id":"c","order_status":s,"filled_amount":f}]),
                "c",
            )
            .unwrap()
            .status
        };
        assert_eq!(st("cancelled", "0.3"), OrderStatus::PartiallyFilled);
        assert_eq!(st("open", "0.3"), OrderStatus::PartiallyFilled);
        assert_eq!(st("cancelled", "0"), OrderStatus::Cancelled);
        assert_eq!(st("open", "0"), OrderStatus::Open);
        assert_eq!(st("weird_new_state", "0"), OrderStatus::Pending);
    }
}
