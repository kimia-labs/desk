//! Hyperliquid JSON -> Desk types. Numbers arrive as strings.

use std::collections::HashMap;

use desk_model::{
    Book, Candle, Costs, Decimal, Error, Fill, FundingPayment, FundingRate, Level, MarginMode,
    MarginPool, Market, MarketKind, OpenOrder, OpenOrderType, OrderResult, OrderSide, OrderStatus,
    OrderTerms, Position, Result, Side, SpotBalance, Ticker, TpSl, Trade, Transfer, TransferKind,
    VenueAccount, VenueId, VenueStatus, VenueTwap, covering_level,
};
use serde_json::Value;

const VENUE: VenueId = VenueId::Hyperliquid;
/// Base-tier perp fees; users with volume pay less.
const TAKER_FEE: f64 = 0.000_45;
const MAKER_FEE: f64 = 0.000_15;
const SPOT_TAKER_FEE: f64 = 0.000_7;
const SPOT_MAKER_FEE: f64 = 0.000_4;
/// Growth-mode builder markets charge a tenth.
const GROWTH_SCALE: f64 = 0.1;
/// Tokens spot pairs are priced in and builder perps are margined in; each counts as a dollar.
const DOLLARS: [&str; 4] = ["USDC", "USDH", "USDE", "USDT0"];
const MIN_NOTIONAL_USD: f64 = 10.0;
const HOUR_MS: i64 = 3_600_000;
const SPOT_ASSETS: u64 = 10_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct MarketMeta {
    /// What orders name the market by. Main perps: the index in the venue's list. Builder perps:
    /// 100000 + 10000 × the index of their exchange + index. Spot: 10000 + the pair's own index.
    pub asset: u64,
    /// The venue's name for it: "BTC", "xyz:TSLA", "@107".
    pub symbol: String,
    /// Spot only: "HYPE/USDC".
    pub pair: Option<String>,
    pub spot: bool,
    pub size_decimals: u32,
    pub max_leverage: u32,
    pub isolated_only: bool,
    /// The venue never gives a position's margin back while it is open.
    pub keeps_margin: bool,
    /// Perps: builder ones charge a multiple of the venue's fees.
    pub fee_scale: f64,
    pub delisted: bool,
}

impl MarketMeta {
    pub fn max_decimals(&self) -> u32 {
        (if self.spot { 8u32 } else { 6 }).saturating_sub(self.size_decimals)
    }
}

/// The builder-deployed exchange a coin trades on; "" for the venue's own perps.
pub(crate) fn dex_of(coin: &str) -> &str {
    coin.split_once(':').map_or("", |(dex, _)| dex)
}

pub(crate) fn num(v: &Value, key: &str) -> Option<f64> {
    v[key].as_str()?.parse().ok()
}

pub(crate) fn dec(v: &Value, key: &str) -> Option<Decimal> {
    v[key].as_str()?.parse().ok()
}

fn need(v: &Value, key: &str) -> Result<f64> {
    num(v, key).ok_or_else(|| Error::Decode(format!("missing {key}")))
}

fn text(v: &Value, key: &str) -> Option<String> {
    v[key].as_str().map(str::to_owned)
}

fn rows(v: &Value) -> Result<&Vec<Value>> {
    v.as_array()
        .ok_or_else(|| Error::Decode("expected a list".into()))
}

/// Yes / no outcome tokens ("#12", "+12") share the feeds; Desk doesn't trade them here.
pub(crate) fn is_outcome(coin: &str) -> bool {
    coin.starts_with(['#', '+'])
}

pub(crate) fn is_spot(coin: &str) -> bool {
    coin.contains(['@', '/'])
}

fn is_perp(coin: &str) -> bool {
    !is_outcome(coin) && !is_spot(coin)
}

fn side(v: &Value) -> Option<OrderSide> {
    match v["side"].as_str()? {
        "B" => Some(OrderSide::Buy),
        "A" => Some(OrderSide::Sell),
        _ => None,
    }
}

/// `first`: the asset id of the list's first market.
pub(crate) fn metas(meta: &Value, first: u64) -> Result<Vec<MarketMeta>> {
    let flag = |r: &Value, key: &str| r[key].as_bool().unwrap_or(false);
    rows(&meta["universe"])?
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let int = |key: &str| {
                r[key]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| Error::Decode(format!("market {i}: missing {key}")))
            };
            let mode = r["marginMode"].as_str().unwrap_or_default();
            let share = num(r, "deployerFeeScale").unwrap_or_default();
            Ok(MarketMeta {
                asset: first + i as u64,
                symbol: text(r, "name")
                    .ok_or_else(|| Error::Decode(format!("market {i}: no name")))?,
                pair: None,
                spot: false,
                size_decimals: int("szDecimals")?,
                max_leverage: int("maxLeverage")?,
                isolated_only: flag(r, "onlyIsolated")
                    || matches!(mode, "noCross" | "strictIsolated"),
                keeps_margin: mode == "strictIsolated",
                // the venue's own fee formula
                fee_scale: if share < 1.0 {
                    1.0 + share
                } else {
                    2.0 * share
                } * if r["growthMode"] == "enabled" {
                    GROWTH_SCALE
                } else {
                    1.0
                },
                delisted: flag(r, "isDelisted"),
            })
        })
        .collect()
}

/// Spot pairs with their live numbers, from `spotMetaAndAssetCtxs`. Numbers go by name: that
/// list has other rows and another order.
pub(crate) fn spot_pairs(v: &Value) -> Result<Vec<(MarketMeta, Value)>> {
    let tokens: HashMap<u64, &Value> = rows(&v[0]["tokens"])?
        .iter()
        .filter_map(|t| Some((t["index"].as_u64()?, t)))
        .collect();
    let numbers: HashMap<&str, &Value> = rows(&v[1])?
        .iter()
        .filter_map(|c| Some((c["coin"].as_str()?, c)))
        .collect();
    Ok(rows(&v[0]["universe"])?
        .iter()
        .filter_map(|p| {
            let symbol = text(p, "name").filter(|n| is_spot(n))?;
            let token = |i: usize| tokens.get(&p["tokens"][i].as_u64()?).copied();
            let (base, quote) = (token(0)?, token(1)?["name"].as_str()?);
            // another quote would show its price as dollars
            if !DOLLARS.contains(&quote) {
                return None;
            }
            let numbers = numbers.get(symbol.as_str()).copied().cloned();
            let meta = MarketMeta {
                asset: SPOT_ASSETS + p["index"].as_u64()?,
                pair: Some(format!("{}/{quote}", base["name"].as_str()?)),
                symbol,
                spot: true,
                size_decimals: u32::try_from(base["szDecimals"].as_u64()?).ok()?,
                ..MarketMeta::default()
            };
            Some((meta, numbers.unwrap_or_default()))
        })
        .collect())
}

/// Decimals of the price step at `mark`: 5 significant figures, `most` at most.
fn price_decimals(mark: f64, most: u32) -> u32 {
    if mark.is_nan() || mark <= 0.0 {
        return most;
    }
    (4 - mark.log10().floor() as i32).clamp(0, most as i32) as u32
}

fn costs(m: &MarketMeta) -> Costs {
    if m.spot {
        return Costs {
            taker_fee: SPOT_TAKER_FEE,
            maker_fee: SPOT_MAKER_FEE,
            maint_margin: 0.0,
        };
    }
    Costs {
        taker_fee: TAKER_FEE * m.fee_scale,
        maker_fee: MAKER_FEE * m.fee_scale,
        maint_margin: 0.5 / f64::from(m.max_leverage.max(1)),
    }
}

pub(crate) fn market(m: &MarketMeta, mark: f64) -> Market {
    let decimals = price_decimals(mark, m.max_decimals());
    let lot = 10f64.powi(-(m.size_decimals as i32));
    Market {
        id: Market::make_id(VENUE, &m.symbol),
        venue: VENUE,
        kind: if m.spot {
            MarketKind::Spot
        } else {
            MarketKind::Perp
        },
        symbol: m.symbol.clone(),
        name: (m.pair.clone()).unwrap_or_else(|| format!("{}-PERP", m.symbol)),
        decimals,
        tick: 10f64.powi(-(decimals as i32)),
        lot: Some(lot),
        min_size: Some(lot),
        max_leverage: (!m.spot).then_some(m.max_leverage),
        event_id: None,
        isolated_only: m.isolated_only,
        min_notional_usd: Some(MIN_NOTIONAL_USD),
        costs: Some(costs(m)),
        address: None,
        pool: None,
        image: None,
        coin_id: None,
        dex: None,
    }
}

pub(crate) fn ticker(symbol: &str, ctx: &Value, now_ms: i64) -> Option<Ticker> {
    let mark = num(ctx, "markPx")?;
    let funding = num(ctx, "funding");
    Some(Ticker {
        market_id: Market::make_id(VENUE, symbol),
        last: num(ctx, "midPx").unwrap_or(mark),
        mark: Some(mark),
        change24h: num(ctx, "prevDayPx")
            .filter(|p| *p > 0.0)
            .map_or(0.0, |p| mark / p - 1.0),
        high24h: None,
        low24h: None,
        volume24h: num(ctx, "dayNtlVlm"),
        open_interest_usd: num(ctx, "openInterest").map(|oi| oi * mark),
        funding_long: funding,
        funding_short: funding.map(|f| -f),
        index_price: num(ctx, "oraclePx"),
        next_funding_at: funding.map(|_| (now_ms.div_euclid(HOUR_MS) + 1) * HOUR_MS),
        market_cap_usd: None,
        fdv_usd: None,
        liquidity_usd: None,
        updated_at: now_ms,
    })
}

pub(crate) fn book(v: &Value) -> Result<Book> {
    let levels = |i: usize| -> Result<Vec<Level>> {
        rows(&v["levels"][i])?
            .iter()
            .map(|l| {
                Ok(Level {
                    price: need(l, "px")?,
                    size: need(l, "sz")?,
                    venue: VENUE,
                })
            })
            .collect()
    };
    Ok(Book {
        bids: levels(0)?,
        asks: levels(1)?,
        updated_at: v["time"].as_i64().unwrap_or_default(),
    })
}

pub(crate) fn candle(v: &Value) -> Option<Candle> {
    Some(Candle {
        time: v["t"].as_i64()? / 1000,
        open: num(v, "o")?,
        high: num(v, "h")?,
        low: num(v, "l")?,
        close: num(v, "c")?,
        volume: num(v, "v")?,
    })
}

pub(crate) fn trade(v: &Value) -> Option<Trade> {
    Some(Trade {
        price: num(v, "px")?,
        size: num(v, "sz")?,
        side: side(v)?,
        time: v["time"].as_i64()?,
        liquidation: false,
        usd: None,
        trader: None,
        tx: None,
    })
}

pub(crate) fn funding_rates(v: &Value) -> Result<Vec<FundingRate>> {
    rows(v)?
        .iter()
        .map(|r| {
            Ok(FundingRate {
                time: r["time"].as_i64().unwrap_or_default(),
                rate: need(r, "fundingRate")?,
            })
        })
        .collect()
}

pub(crate) fn funding_payments(v: &Value) -> Result<Vec<FundingPayment>> {
    Ok(rows(v)?
        .iter()
        .filter_map(|r| {
            let d = &r["delta"];
            Some(FundingPayment {
                symbol: text(d, "coin").filter(|c| is_perp(c))?,
                payout_usd: num(d, "usdc")?,
                position_size: num(d, "szi")?.abs(),
                at: r["time"].as_i64()?,
            })
        })
        .collect())
}

/// Dollars a ledger row moved; None when it names a coin without its value.
fn token_usd(d: &Value) -> Option<f64> {
    let is_dollar = d["token"].as_str().is_some_and(|t| DOLLARS.contains(&t));
    num(d, if is_dollar { "amount" } else { "usdcValue" })
}

/// Money into or out of `user`'s account, from `userNonFundingLedgerUpdates`. Only what the
/// account's equity covers counts: the spot balances of a `unified` account, else its perp side,
/// builder exchanges included.
/// shortcut: a unified account's staked coins leave its balances without a dollar value in the
/// ledger, so staking looks like a loss; value them once the ledger does.
pub(crate) fn transfers(v: &Value, user: &str, unified: bool) -> Result<Vec<Transfer>> {
    let is_me = |d: &Value, key: &str| {
        d[key]
            .as_str()
            .is_some_and(|u| u.eq_ignore_ascii_case(user))
    };
    let mut out = vec![];
    for r in rows(v)? {
        let d = &r["delta"];
        let get = |key| need(d, key);
        // positive when it came in; the fee leaves with what goes out
        let between = |usd: f64| -> Result<f64> {
            Ok(match (is_me(d, "user"), is_me(d, "destination")) {
                (true, true) => 0.0,
                (true, false) => -usd - get("fee").unwrap_or_default(),
                _ => usd,
            })
        };
        let usd = match d["type"].as_str().unwrap_or_default() {
            "deposit" => get("usdc")?,
            "withdraw" => -get("usdc")? - get("fee")?,
            "internalTransfer" | "subAccountTransfer" => between(get("usdc")?)?,
            "accountClassTransfer" if !unified => {
                get("usdc")? * if d["toPerp"] == true { 1.0 } else { -1.0 }
            }
            "vaultDeposit" => -get("usdc")?,
            "vaultWithdraw" => get("netWithdrawnUsd")?,
            "spotTransfer" if unified => match token_usd(d) {
                Some(usd) => between(usd)?,
                None => continue,
            },
            "send" => {
                let Some(amount) = token_usd(d) else {
                    continue;
                };
                if unified {
                    between(amount)?
                } else {
                    // the main perp dex has an empty name; moving between dexes changes nothing
                    let left = is_me(d, "user") && d["sourceDex"] != "spot";
                    let came = is_me(d, "destination") && d["destinationDex"] != "spot";
                    f64::from(u8::from(came)) * amount
                        - f64::from(u8::from(left)) * (amount + get("fee").unwrap_or_default())
                }
            }
            _ => continue,
        };
        if usd != 0.0 {
            let at = r["time"].as_i64();
            out.push(Transfer {
                kind: match d["type"].as_str() {
                    Some("deposit") => TransferKind::Deposit,
                    Some("withdraw") => TransferKind::Withdrawal,
                    _ => TransferKind::Internal,
                },
                usd,
                // only USDC moves are read
                asset: "USDC".into(),
                amount: usd,
                tx: r["hash"].as_str().map(str::to_owned),
                at: at.ok_or_else(|| Error::Decode("ledger row without time".into()))?,
            });
        }
    }
    Ok(out)
}

pub(crate) fn is_unified(mode: &str) -> bool {
    matches!(mode, "unifiedAccount" | "portfolioMargin")
}

pub(crate) fn fills(v: &Value) -> Result<Vec<Fill>> {
    Ok(rows(v)?
        .iter()
        .filter_map(|r| {
            let price = num(r, "px")?;
            let fee = num(r, "fee").unwrap_or_default();
            // spot buys pay in the coin bought
            let in_coin = (r["feeToken"].as_str()).is_some_and(|t| !DOLLARS.contains(&t));
            Some(Fill {
                // 0: the venue's own dust conversions
                id: r["tid"].as_u64().filter(|id| *id != 0)?.to_string(),
                venue: VENUE,
                symbol: text(r, "coin").filter(|c| !is_outcome(c))?,
                side: side(r)?,
                price,
                size: num(r, "sz")?,
                fee_usd: if in_coin { fee * price } else { fee },
                pnl_usd: num(r, "closedPnl"),
                at: r["time"].as_i64()?,
                order_id: r["oid"].as_u64().map(|o| o.to_string()),
                tx_sig: None,
            })
        })
        .collect())
}

/// `(tid, time)`.
pub(crate) type FillId = (u64, i64);

/// `fills`, and every row's `(tid, time)` whatever market it was on. A perp or spot fill that
/// can't be read is an error.
pub(crate) fn every_fill(v: &Value) -> Result<(Vec<Fill>, Vec<FillId>)> {
    let bad = |r: &Value| Error::Decode(format!("fill: {r}"));
    let all = rows(v)?;
    let ids = (all.iter())
        .map(|r| {
            r["tid"]
                .as_u64()
                .zip(r["time"].as_i64())
                .ok_or_else(|| bad(r))
        })
        .collect::<Result<Vec<_>>>()?;
    let fills = fills(v)?;
    let is_ours = |r: &&Value| r["tid"] != 0 && text(r, "coin").is_none_or(|c| !is_outcome(&c));
    if all.iter().filter(is_ours).count() != fills.len() {
        return Err(Error::Decode("a fill in the history can't be read".into()));
    }
    Ok((fills, ids))
}

fn order_type(v: &Value) -> OpenOrderType {
    match v["orderType"].as_str() {
        Some("Stop Market") => OpenOrderType::StopMarket,
        Some("Stop Limit") => OpenOrderType::StopLimit,
        Some("Take Profit Market") => OpenOrderType::TakeProfitMarket,
        Some("Take Profit Limit") => OpenOrderType::TakeProfitLimit,
        Some("Market") => OpenOrderType::Market,
        _ => OpenOrderType::Limit,
    }
}

fn is_take_profit(t: OpenOrderType) -> bool {
    matches!(
        t,
        OpenOrderType::TakeProfitMarket | OpenOrderType::TakeProfitLimit
    )
}

/// A take-profit / stop-loss that follows the whole position.
pub(crate) fn is_position_exit(v: &Value) -> bool {
    v["isPositionTpsl"].as_bool().unwrap_or(false)
}

fn is_reduce_only(v: &Value) -> bool {
    is_position_exit(v) || v["reduceOnly"].as_bool().unwrap_or(false)
}

/// Any take-profit / stop-loss guarding a position: its own, or one that came with an entry.
pub(crate) fn is_exit(v: &Value) -> bool {
    order_type(v).is_trigger() && is_reduce_only(v)
}

pub(crate) fn is_take_profit_row(v: &Value) -> bool {
    is_take_profit(order_type(v))
}

/// A row's trigger, to place it again.
pub(crate) fn exit_level(v: &Value) -> Option<TpSl> {
    let is_limit = matches!(
        order_type(v),
        OpenOrderType::StopLimit | OpenOrderType::TakeProfitLimit
    );
    Some(TpSl {
        trigger_price: dec(v, "triggerPx")?,
        limit_price: dec(v, "limitPx").filter(|_| is_limit),
    })
}

fn terms(r: &Value) -> Option<OrderTerms> {
    let exit = |take_profit| {
        let rows = r["children"].as_array().into_iter().flatten();
        rows.filter(|c| is_take_profit_row(c) == take_profit)
            .find_map(exit_level)
    };
    Some(OrderTerms {
        post_only: match r["tif"].as_str() {
            Some("Alo") => true,
            Some("Gtc") => false,
            // a trigger order has no such setting
            None if order_type(r).is_trigger() => false,
            _ => return None,
        },
        take_profit: exit(true),
        stop_loss: exit(false),
    })
}

fn open_order(r: &Value, position_size: Option<f64>) -> Option<OpenOrder> {
    let order_type = order_type(r);
    let is_market = matches!(
        order_type,
        OpenOrderType::StopMarket | OpenOrderType::TakeProfitMarket
    );
    Some(OpenOrder {
        venue: VENUE,
        symbol: text(r, "coin").filter(|c| !is_outcome(c))?,
        side: side(r)?,
        outcome: None,
        price: num(r, "limitPx").filter(|_| !is_market),
        // Position exits report size 0: they close whatever is open.
        size: match position_size {
            Some(size) if is_position_exit(r) => size,
            _ => num(r, "sz")?,
        },
        status: OrderStatus::Open,
        order_type,
        trigger_price: num(r, "triggerPx").filter(|_| order_type.is_trigger()),
        reduce_only: is_reduce_only(r),
        terms: terms(r),
        venue_order_id: r["oid"].as_u64()?.to_string(),
        client_id: text(r, "cloid"),
        created_at: r["timestamp"].as_i64(),
    })
}

fn position(p: &Value) -> Option<Position> {
    let signed = num(p, "szi").filter(|s| *s != 0.0)?;
    let size = signed.abs();
    let used = num(p, "marginUsed").unwrap_or_default();
    let u_pnl = num(p, "unrealizedPnl").unwrap_or_default();
    // of an isolated position the venue's number already counts the profit or loss
    let margin = match p["leverage"]["type"].as_str() {
        Some("isolated") => used - u_pnl,
        _ => used,
    };
    Some(Position {
        venue: VENUE,
        kind: MarketKind::Perp,
        symbol: text(p, "coin").filter(|c| is_perp(c))?,
        side: if signed > 0.0 {
            Side::Long
        } else {
            Side::Short
        },
        size,
        entry: num(p, "entryPx")?,
        mark: num(p, "positionValue")? / size,
        u_pnl,
        margin,
        liq_px: num(p, "liquidationPx"),
        equity_usd: margin + u_pnl,
        claimable: None,
        position_pubkey: None,
        take_profit: None,
        stop_loss: None,
        margin_mode: match p["leverage"]["type"].as_str() {
            Some("cross") => Some(MarginMode::Cross),
            Some("isolated") => Some(MarginMode::Isolated),
            _ => None,
        },
    })
}

/// No API wallet linked yet.
pub(crate) fn no_account() -> VenueAccount {
    VenueAccount {
        venue: VENUE,
        status: VenueStatus::NeedsKey,
        equity_usd: 0.0,
        u_pnl: 0.0,
        positions: vec![],
        open_orders: vec![],
        collateral_usd: None,
        available_usd: None,
        margin_used_usd: None,
        balances: vec![],
        pools: vec![],
        twaps: vec![],
    }
}

/// Everything positions show, whichever exchange they are on.
pub(crate) fn merged_positions(perps: &[(String, Value)]) -> Value {
    let rows = |(_, v): &(String, Value)| v["assetPositions"].as_array().cloned();
    let all: Vec<Value> = perps.iter().filter_map(rows).flatten().collect();
    serde_json::json!({ "assetPositions": all })
}

/// Anything but dollars in the spot account.
pub(crate) fn holds_coins(spot: &Value) -> bool {
    let rows = spot["balances"].as_array().into_iter().flatten();
    rows.filter(|b| num(b, "total").is_some_and(|t| t > 0.0))
        .filter_map(|b| b["coin"].as_str())
        .any(|c| !is_outcome(c) && !DOLLARS.contains(&c))
}

/// Coins held, valued by the venue's own spot pairs.
fn balances(spot: &Value, pairs: &[(MarketMeta, f64)]) -> Result<Vec<SpotBalance>> {
    Ok(rows(&spot["balances"])?
        .iter()
        .filter_map(|b| {
            let token = text(b, "coin").filter(|c| !is_outcome(c))?;
            let total = num(b, "total").filter(|t| *t > 0.0)?;
            let is_dollar = DOLLARS.contains(&token.as_str());
            let pair = DOLLARS.iter().find_map(|quote| {
                let name = format!("{token}/{quote}");
                pairs.iter().find(|(m, _)| m.pair.as_ref() == Some(&name))
            });
            Some(SpotBalance {
                total,
                held: num(b, "hold").unwrap_or_default(),
                usd: match (is_dollar, pair) {
                    (true, _) => Some(total),
                    (_, Some((_, mark))) if *mark > 0.0 => Some(total * mark),
                    _ => None,
                },
                symbol: pair.filter(|_| !is_dollar).map(|(m, _)| m.symbol.clone()),
                token,
            })
        })
        .collect())
}

/// A TWAP the venue is working. `state` is its `TwapState`.
pub(crate) fn twap(id: u64, state: &Value) -> Option<VenueTwap> {
    let filled = num(state, "executedSz")?;
    Some(VenueTwap {
        venue: VENUE,
        id: id.to_string(),
        symbol: text(state, "coin").filter(|c| !is_outcome(c))?,
        side: side(state)?,
        size: num(state, "sz")?,
        filled,
        avg_price: num(state, "executedNtl")
            .filter(|n| *n > 0.0 && filled > 0.0)
            .map(|n| n / filled),
        minutes: u32::try_from(state["minutes"].as_u64()?).ok()?,
        reduce_only: state["reduceOnly"].as_bool().unwrap_or_default(),
        started_at: state["timestamp"].as_i64()?,
    })
}

/// What an account read brings together.
pub(crate) struct Read<'a> {
    /// `clearinghouseState` by exchange, the venue's own ("") first.
    pub perps: &'a [(String, Value)],
    pub spot: &'a Value,
    pub mode: &'a str,
    pub orders: &'a Value,
    /// Spot pairs with their price.
    pub pairs: &'a [(MarketMeta, f64)],
    pub twaps: Vec<VenueTwap>,
}

/// `mode` is the account's margin mode: unified ones keep their money in the spot balances, where
/// `hold` is what positions and orders use, and those count in full: buying a coin is no loss.
/// Other accounts count their perp side only, and list what they hold in spot next to it.
/// shortcut: the docs don't say if that balance includes open PnL, so a unified account's
/// equity can be off by its open PnL; check against a funded unified account.
pub(crate) fn account(read: Read<'_>) -> Result<VenueAccount> {
    let Read {
        perps,
        spot,
        mode,
        orders,
        ..
    } = read;
    let mut positions = vec![];
    for (_, perp) in perps {
        let rows = rows(&perp["assetPositions"])?.iter();
        positions.extend(rows.filter_map(|r| position(&r["position"])));
    }
    let sizes: HashMap<String, f64> = positions
        .iter()
        .map(|p| (p.symbol.clone(), p.size))
        .collect();
    let mut open_orders = vec![];
    for r in rows(orders)? {
        let size = r["coin"].as_str().and_then(|c| sizes.get(c)).copied();
        let Some(o) = open_order(r, size) else {
            continue;
        };
        open_orders.push(o);
    }
    for p in &mut positions {
        let is_long = p.side == Side::Long;
        let level = |take_profit: bool| {
            let rows = open_orders
                .iter()
                .filter(|o| o.is_protective() && o.symbol == p.symbol)
                .filter(|o| (o.side == OrderSide::Sell) == is_long)
                .filter(|o| is_take_profit(o.order_type) == take_profit)
                .filter_map(|o| Some((o.trigger_price?, o.size)))
                .collect();
            // a long meets its stops from above and its take-profits from below
            covering_level(rows, p.size, is_long != take_profit)
        };
        (p.take_profit, p.stop_loss) = (level(true), level(false));
    }
    let balances = balances(spot, read.pairs)?;
    let summary = |v: &Value, key: &str| need(&v["marginSummary"], key);
    let (own, builders) =
        (perps.split_first()).ok_or_else(|| Error::Decode("no perp account".into()))?;
    let mut pools = vec![];
    let (equity, available) = if is_unified(mode) {
        let usdc = balances.iter().find(|b| b.token == "USDC");
        (
            balances.iter().filter_map(|b| b.usd).sum(),
            usdc.map_or(0.0, |b| b.total - b.held),
        )
    } else {
        let mut equity = summary(&own.1, "accountValue")?;
        for (group, v) in builders {
            let equity_usd = summary(v, "accountValue")?;
            equity += equity_usd;
            if equity_usd != 0.0 {
                pools.push(MarginPool {
                    group: group.clone(),
                    equity_usd,
                    available_usd: need(v, "withdrawable")?.max(0.0),
                });
            }
        }
        (equity, need(&own.1, "withdrawable")?)
    };
    let margin_used =
        (perps.iter()).filter_map(|(_, v)| num(&v["marginSummary"], "totalMarginUsed"));
    let u_pnl: f64 = positions.iter().map(|p| p.u_pnl).sum();
    Ok(VenueAccount {
        venue: VENUE,
        status: VenueStatus::Ok,
        equity_usd: equity,
        u_pnl,
        positions,
        open_orders,
        collateral_usd: Some(equity - u_pnl),
        available_usd: Some(available.max(0.0)),
        margin_used_usd: Some(margin_used.sum()),
        balances,
        pools,
        twaps: read.twaps,
    })
}

/// `orderStatus` answer; None when the venue has no such order.
pub(crate) fn order_status(v: &Value, client_id: &str) -> Result<Option<OrderResult>> {
    match v["status"].as_str() {
        Some("unknownOid") => return Ok(None),
        Some("order") => {}
        _ => return Err(Error::Decode("unexpected orderStatus".into())),
    }
    let (order, status) = (&v["order"]["order"], v["order"]["status"].as_str());
    let filled = (need(order, "origSz")? - need(order, "sz")?).max(0.0);
    let status = match status.unwrap_or_default() {
        "open" | "triggered" if filled > 0.0 => OrderStatus::PartiallyFilled,
        "open" | "triggered" => OrderStatus::Open,
        "filled" => OrderStatus::Filled,
        s if s.ends_with("Rejected") || s == "rejected" => OrderStatus::Rejected,
        s if s.ends_with("anceled") || s == "scheduledCancel" => OrderStatus::Cancelled,
        s => return Err(Error::Decode(format!("unknown order status {s}"))),
    };
    let ended = matches!(status, OrderStatus::Rejected | OrderStatus::Cancelled);
    Ok(Some(OrderResult {
        client_id: client_id.into(),
        venue_order_id: order["oid"].as_u64().map(|o| o.to_string()),
        status,
        filled_size: filled,
        avg_price: None,
        tx_signature: None,
        message: text(&v["order"], "status").filter(|_| ended),
    }))
}

/// One entry of an order response's `statuses`.
pub(crate) fn placed(v: &Value, client_id: &str, size: Decimal) -> Result<OrderResult> {
    if let Some(e) = v["error"].as_str() {
        return Err(crate::order::reject("venue", e));
    }
    let mut out = OrderResult {
        client_id: client_id.into(),
        venue_order_id: None,
        status: OrderStatus::Open,
        filled_size: 0.0,
        avg_price: None,
        tx_signature: None,
        message: None,
    };
    let oid = |v: &Value| v["oid"].as_u64().map(|o| o.to_string());
    if let Some(f) = v.get("filled") {
        let filled =
            dec(f, "totalSz").ok_or_else(|| Error::Unknown("fill size unreadable".into()))?;
        out.status = if filled < size {
            OrderStatus::PartiallyFilled
        } else {
            OrderStatus::Filled
        };
        out.filled_size = need(f, "totalSz")?;
        out.avg_price = num(f, "avgPx");
        out.venue_order_id = oid(f);
    } else if let Some(r) = v.get("resting") {
        out.venue_order_id = oid(r);
    } else if !v.is_string() {
        // "waitingForTrigger" / "waitingForFill" are plain strings
        return Err(Error::Unknown(format!("unexpected order answer {v}")));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Row shapes from public accounts.
    #[test]
    fn ledger_counts_what_the_equity_covers() {
        let row = |delta: Value| json!({"time": 1, "hash": "0x", "delta": delta});
        let v = json!([
            row(json!({"type":"deposit","usdc":"57.66"})),
            row(json!({"type":"withdraw","usdc":"99.0","nonce":1,"fee":"1.0"})),
            row(
                json!({"type":"internalTransfer","usdc":"10.0","user":"0xME","destination":"0xother","fee":"1.0"})
            ),
            row(
                json!({"type":"subAccountTransfer","usdc":"5.0","user":"0xother","destination":"0xme"})
            ),
            row(json!({"type":"accountClassTransfer","usdc":"76.8","toPerp":false})),
            row(
                json!({"type":"send","user":"0xme","destination":"0xme","sourceDex":"spot","destinationDex":"","token":"USDC","amount":"40.0","fee":"0.0"})
            ),
            row(
                json!({"type":"spotTransfer","token":"USDC","amount":"15.0","user":"0xme","destination":"0xother","fee":"1.0"})
            ),
            row(
                json!({"type":"spotTransfer","token":"HYPE","amount":"3.0","usdcValue":"75.0","user":"0xme","destination":"0xother","fee":"0"})
            ),
            // between own exchanges: nothing came or went
            row(
                json!({"type":"send","user":"0xme","destination":"0xme","sourceDex":"","destinationDex":"xyz","token":"USDC","amount":"9.0","fee":"0.0"})
            ),
            row(
                json!({"type":"send","user":"0xme","destination":"0xother","sourceDex":"flx","destinationDex":"flx","token":"USDH","amount":"6.0","fee":"0.0"})
            ),
            row(
                json!({"type":"cStakingTransfer","token":"HYPE","amount":"200.0","isDeposit":false})
            ),
        ]);
        let usd = |unified| -> Vec<f64> {
            let t = transfers(&v, "0xme", unified).unwrap();
            t.iter().map(|t| t.usd).collect()
        };
        assert_eq!(usd(false), [57.66, -100.0, -11.0, 5.0, -76.8, 40.0, -6.0]);
        assert_eq!(usd(true), [57.66, -100.0, -11.0, 5.0, -16.0, -75.0, -6.0]);
    }

    #[test]
    fn price_steps() {
        assert_eq!(price_decimals(47216.0, 1), 0);
        assert_eq!(price_decimals(59.105, 4), 3);
        assert_eq!(price_decimals(0.003869, 6), 6);
        assert_eq!(price_decimals(0.0, 4), 4);
    }

    fn perp() -> Value {
        json!({
            "marginSummary": {"accountValue": "1000", "totalMarginUsed": "50"},
            "withdrawable": "940",
            "assetPositions": [{"type": "oneWay", "position": {
                "coin": "SOL", "szi": "-2", "entryPx": "60", "positionValue": "118",
                "unrealizedPnl": "2", "marginUsed": "11.8", "liquidationPx": null}}]
        })
    }

    fn read(perp: &Value, spot: Value, mode: &str, orders: &Value) -> VenueAccount {
        let own = (String::new(), perp.clone());
        account(Read {
            perps: &[own],
            spot: &spot,
            mode,
            orders,
            pairs: &[],
            twaps: vec![],
        })
        .unwrap()
    }

    #[test]
    fn position_exits_show_on_the_position() {
        let orders = json!([
            {"coin":"SOL","side":"B","sz":"0.0","limitPx":"66","triggerPx":"60","oid":7,"timestamp":1,
             "orderType":"Stop Market","isPositionTpsl":true,"reduceOnly":true},
            // being replaced by the one above
            {"coin":"SOL","side":"B","sz":"0.0","limitPx":"69","triggerPx":"63","oid":6,"timestamp":1,
             "orderType":"Stop Market","isPositionTpsl":true,"reduceOnly":true},
            {"coin":"@107","side":"B","sz":"1","limitPx":"1","triggerPx":"0.0","oid":8,"timestamp":1,
             "orderType":"Limit","isPositionTpsl":false,"reduceOnly":false}
        ]);
        let a = read(&perp(), json!({"balances": []}), "default", &orders);
        let p = &a.positions[0];
        assert_eq!((p.side, p.size, p.mark), (Side::Short, 2.0, 59.0));
        assert_eq!((p.stop_loss, p.take_profit), (Some(60.0), None));
        assert_eq!(a.open_orders.len(), 3);
        assert!(!a.open_orders[2].reduce_only && a.open_orders[2].symbol == "@107");
        assert_eq!((a.open_orders[0].size, a.open_orders[0].price), (2.0, None));
        assert_eq!((a.equity_usd, a.available_usd), (1000.0, Some(940.0)));
    }

    /// Entries bring exits for their own size: together they can cover the position.
    #[test]
    fn exits_that_came_with_an_entry_show_on_the_position() {
        let row = |oid: u64, side: &str, kind: &str, at: &str, reduce: bool| {
            json!({"coin":"SOL","side":side,"sz":"1","limitPx":"66","triggerPx":at,"oid":oid,
                   "timestamp":1,"orderType":kind,"isPositionTpsl":false,"reduceOnly":reduce})
        };
        let stops = |rows: Value| {
            let a = read(&perp(), json!({"balances": []}), "default", &rows);
            (a.positions[0].stop_loss, a.positions[0].take_profit)
        };
        let first = row(1, "B", "Stop Market", "63", true);
        let second = row(2, "B", "Stop Market", "61", true);
        assert_eq!(
            stops(json!([first])),
            (None, None),
            "half of it is unguarded"
        );
        assert_eq!(stops(json!([first, second])), (Some(63.0), None));
        // a buy stop that opens, and a sell trigger that can't close a short
        let opens = row(3, "B", "Stop Market", "61", false);
        let wrong_side = row(4, "A", "Stop Market", "61", true);
        assert_eq!(stops(json!([first, opens, wrong_side])), (None, None));
    }

    #[test]
    fn unified_accounts_read_the_spot_balance() {
        let spot = json!({"balances": [{"coin": "USDC", "total": "300", "hold": "120"}]});
        let a = read(&perp(), spot, "unifiedAccount", &json!([]));
        assert_eq!((a.equity_usd, a.available_usd), (300.0, Some(180.0)));
    }

    /// Live shapes: `@107`'s numbers sit elsewhere than its pair, whose place isn't its index.
    fn spot_answer() -> Value {
        json!([
            {"tokens": [
                {"name":"USDC","szDecimals":8,"index":0},
                {"name":"HYPE","szDecimals":2,"index":150},
                {"name":"ODD","szDecimals":0,"index":7}],
             "universe": [
                {"name":"@107","tokens":[150,0],"index":107},
                {"name":"@9","tokens":[0,7],"index":9},
                {"name":"#12","tokens":[7,0],"index":12}]},
            [{"coin":"+12","markPx":"0.4"}, {"coin":"@107","markPx":"65.725","prevDayPx":"65","dayNtlVlm":"5"}]
        ])
    }

    #[test]
    fn spot_pairs_are_named_and_priced_by_their_own_row() {
        let pairs = spot_pairs(&spot_answer()).unwrap();
        let [(m, numbers)] = &pairs[..] else {
            panic!("{pairs:?}")
        };
        assert_eq!((m.asset, m.symbol.as_str()), (10_107, "@107"));
        let hype = market(m, 65.725);
        assert_eq!(
            (hype.id.as_str(), hype.name.as_str()),
            ("hyperliquid:@107", "HYPE/USDC")
        );
        assert_eq!(hype.kind, MarketKind::Spot);
        assert_eq!((hype.max_leverage, hype.isolated_only), (None, false));
        assert_eq!((hype.decimals, hype.lot), (3, Some(0.01)));
        let t = ticker(&m.symbol, numbers, 0).unwrap();
        assert_eq!(
            (t.last, t.funding_long, t.next_funding_at),
            (65.725, None, None)
        );
    }

    #[test]
    fn builder_perps_carry_their_own_ids_margin_and_fees() {
        let meta = json!({"universe": [
            {"name":"xyz:TSLA","szDecimals":3,"maxLeverage":20,"growthMode":"enabled","deployerFeeScale":"1.0"},
            {"name":"xyz:GOLD","szDecimals":3,"maxLeverage":10,"marginMode":"strictIsolated","deployerFeeScale":"0.5"},
            {"name":"xyz:OIL","szDecimals":3,"maxLeverage":10,"marginMode":"noCross"}]});
        let m = metas(&meta, 110_000).unwrap();
        assert_eq!(m[1].asset, 110_001);
        let flags = |m: &MarketMeta| (m.isolated_only, m.keeps_margin);
        assert_eq!(flags(&m[0]), (false, false));
        assert_eq!(flags(&m[1]), (true, true));
        assert_eq!(flags(&m[2]), (true, false));
        let taker = |m: &MarketMeta| market(m, 1.0).costs.unwrap().taker_fee;
        assert!(
            (taker(&m[0]) - 0.000_09).abs() < 1e-12,
            "5x lower than 0.045%"
        );
        assert!((taker(&m[1]) - 0.000_675).abs() < 1e-12);
        assert_eq!(market(&m[0], 390.0).id, "hyperliquid:xyz:TSLA");
        assert_eq!(dex_of("xyz:TSLA"), "xyz");
        assert_eq!(dex_of("BTC"), "");
    }

    /// The venue's own example: 0.0335 at 2985.9 less 95.06 borrowed leaves 4.97.
    #[test]
    fn an_isolated_position_counts_its_profit_once() {
        let p = position(&json!({"coin": "ETH", "entryPx": "2986.3", "szi": "0.0335",
            "leverage": {"rawUsd": "-95.059824", "type": "isolated", "value": 20},
            "liquidationPx": "2866.26936529", "marginUsed": "4.967826",
            "positionValue": "100.02765", "unrealizedPnl": "-0.0134"}))
        .unwrap();
        assert!((p.equity_usd - 4.967_826).abs() < 1e-9 && (p.margin - 4.981_226).abs() < 1e-9);
        assert_eq!(p.margin_mode, Some(MarginMode::Isolated));
    }

    /// Each exchange has its own money; coins are listed, never counted as positions.
    #[test]
    fn builder_exchanges_and_coins_add_up() {
        let builder = json!({
            "marginSummary": {"accountValue": "200", "totalMarginUsed": "40"}, "withdrawable": "160",
            "assetPositions": [{"position": {
                "coin": "xyz:TSLA", "szi": "1", "entryPx": "390", "positionValue": "390",
                "unrealizedPnl": "0", "marginUsed": "40", "liquidationPx": "355",
                "leverage": {"type": "isolated", "value": 10}}}]
        });
        let empty = json!({"marginSummary": {"accountValue": "0"}, "withdrawable": "0", "assetPositions": []});
        let perps = [
            (String::new(), perp()),
            ("xyz".to_owned(), builder),
            ("flx".to_owned(), empty),
        ];
        let spot = json!({"balances": [
            {"coin":"USDC","total":"100","hold":"25"}, {"coin":"HYPE","total":"2","hold":"0"},
            {"coin":"ODD","total":"3","hold":"0"}, {"coin":"+12","total":"3","hold":"0"},
            {"coin":"PURR","total":"0","hold":"0"}]});
        let pairs: Vec<_> = (spot_pairs(&spot_answer()).unwrap().into_iter())
            .map(|(m, v)| (m, num(&v, "markPx").unwrap()))
            .collect();
        let of = |mode| {
            account(Read {
                perps: &perps,
                spot: &spot,
                mode,
                orders: &json!([]),
                pairs: &pairs,
                twaps: vec![],
            })
            .unwrap()
        };
        let a = of("default");
        assert_eq!((a.equity_usd, a.available_usd), (1200.0, Some(940.0)));
        assert_eq!(a.margin_used_usd, Some(90.0));
        assert_eq!(a.positions.len(), 2);
        assert_eq!(a.positions[1].margin_mode, Some(MarginMode::Isolated));
        let [pool] = &a.pools[..] else { panic!() };
        assert_eq!((pool.group.as_str(), pool.available_usd), ("xyz", 160.0));
        let held: Vec<_> = (a.balances.iter())
            .map(|b| (b.token.as_str(), b.usd, b.symbol.as_deref()))
            .collect();
        assert_eq!(
            held,
            [
                ("USDC", Some(100.0), None),
                ("HYPE", Some(131.45), Some("@107")),
                ("ODD", None, None)
            ]
        );
        let a = of("unifiedAccount");
        assert_eq!((a.equity_usd, a.available_usd), (231.45, Some(75.0)));
        assert!(a.pools.is_empty());
    }

    #[test]
    fn spot_fees_paid_in_the_coin_become_dollars() {
        let row = |coin: &str, token: &str, tid: u64| {
            json!({"tid":tid,"coin":coin,"side":"B","px":"65","sz":"2","fee":"0.01",
                   "feeToken":token,"closedPnl":"0","time":1})
        };
        let v = json!([
            row("@107", "HYPE", 1),
            row("SOL", "USDC", 2),
            row("@142", "USDC", 0),
            row("#5", "USDC", 3)
        ]);
        let f = fills(&v).unwrap();
        let fees: Vec<_> = f.iter().map(|f| (f.symbol.as_str(), f.fee_usd)).collect();
        assert_eq!(fees, [("@107", 0.65), ("SOL", 0.01)]);
    }

    #[test]
    fn order_answers() {
        let two: Decimal = "2".parse().unwrap();
        let filled = json!({"filled": {"totalSz": "0.5", "avgPx": "60.1", "oid": 9}});
        let r = placed(&filled, "c", two).unwrap();
        assert_eq!(
            (r.status, r.filled_size),
            (OrderStatus::PartiallyFilled, 0.5)
        );
        assert!(matches!(
            placed(&json!({"error": "Insufficient margin"}), "c", two),
            Err(Error::Rejected { .. })
        ));
        assert!(placed(&json!("waitingForTrigger"), "c", two).is_ok());
        assert!(matches!(
            placed(&json!({"new": 1}), "c", two),
            Err(Error::Unknown(_))
        ));

        let status = |s: &str| json!({"status":"order","order":{"status":s,"order":{"oid":9,"sz":"1","origSz":"2"}}});
        let of = |s: &str| order_status(&status(s), "c").map(|r| r.unwrap().status);
        assert_eq!(of("open").unwrap(), OrderStatus::PartiallyFilled);
        assert_eq!(of("marginCanceled").unwrap(), OrderStatus::Cancelled);
        assert_eq!(of("iocCancelRejected").unwrap(), OrderStatus::Rejected);
        assert!(of("somethingNew").is_err());
        assert!(
            order_status(&json!({"status":"unknownOid"}), "c")
                .unwrap()
                .is_none()
        );
    }
}
