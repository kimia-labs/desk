//! REST client (rate-limited) and parsers: Phoenix JSON -> desk model.
//!
//! Anonymous budget is ~2–4 req/s per IP with a small burst; 429 carries `retry-after` (s).
//! REST is for bootstrap and slow reconcile only; live data comes over WS.

use std::collections::HashMap;
use std::time::Duration;

use desk_model::{
    Book, Candle, Costs, Decimal, Error, Fill, FundingPayment, Level, MarginMode, Market,
    MarketKind, OpenOrder, OpenOrderType, OrderSide, OrderStatus, Position, Result, Side, Transfer,
    TransferKind, VenueAccount, VenueId, VenueStatus,
};
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::tx::{Leg, conditional_order_id, leg_direction};
use crate::units::Units;

const MAX_429_RETRIES: u32 = 2;

tokio::task_local! {
    static BACKGROUND: ();
}

/// Run `f` as background work: its requests only take idle send slots, so user requests
/// (chart candles, book, orders) never queue behind hi/lo, account or meta refreshes.
pub(crate) async fn background<F: std::future::Future>(f: F) -> F::Output {
    BACKGROUND.scope((), f).await
}

pub struct Http {
    client: reqwest::Client,
    base: String,
    /// Earliest instant the next request may start (spacing = 1 / rps).
    next: Mutex<Instant>,
    interval: Duration,
}

impl Http {
    pub fn new(base: &str, rps: f64) -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .build()
                .expect("reqwest client"),
            base: base.trim_end_matches('/').to_string(),
            next: Mutex::new(Instant::now()),
            interval: Duration::from_secs_f64(1.0 / rps.max(0.1)),
        }
    }

    /// Wait for a send slot. User requests reserve the next one; background ones never
    /// reserve ahead, they take a slot only when it is free now.
    async fn throttle(&self) {
        if BACKGROUND.try_with(|_| ()).is_ok() {
            return self.throttle_idle().await;
        }
        let slot = {
            let mut next = self.next.lock().await;
            let slot = (*next).max(Instant::now());
            *next = slot + self.interval;
            slot
        };
        tokio::time::sleep_until(slot).await;
    }

    async fn throttle_idle(&self) {
        loop {
            let free_at = {
                let mut next = self.next.lock().await;
                let now = Instant::now();
                if *next <= now {
                    *next = now + self.interval;
                    return;
                }
                *next
            };
            tokio::time::sleep_until(free_at).await;
        }
    }

    /// Push every later request back after a 429.
    async fn back_off(&self, d: Duration) {
        let mut next = self.next.lock().await;
        *next = (*next).max(Instant::now() + d);
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.send(|c| c.get(format!("{}{path}", self.base))).await
    }

    pub async fn post<T: DeserializeOwned, B: Serialize + ?Sized>(
        &self,
        path: &str,
        body: &B,
        bearer: Option<&str>,
    ) -> Result<T> {
        self.send(|c| {
            let rb = c.post(format!("{}{path}", self.base)).json(body);
            match bearer {
                Some(t) => rb.bearer_auth(t),
                None => rb,
            }
        })
        .await
    }

    async fn send<T: DeserializeOwned>(
        &self,
        build: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> Result<T> {
        let mut attempt = 0;
        loop {
            self.throttle().await;
            let resp = build(&self.client).send().await.map_err(net_err)?;
            let status = resp.status().as_u16();
            if status == 429 {
                let wait = retry_after(
                    resp.headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok()),
                );
                self.back_off(wait).await;
                attempt += 1;
                if attempt > MAX_429_RETRIES {
                    return Err(Error::RateLimited {
                        retry_after_ms: wait.as_millis() as u64,
                    });
                }
                tracing::debug!(?wait, "phoenix 429, backing off");
                continue;
            }
            let body = resp.text().await.map_err(net_err)?;
            if !(200..300).contains(&status) {
                return Err(http_err(status, body));
            }
            return serde_json::from_str(&body)
                .map_err(|e| Error::Decode(format!("{e}: {}", truncate(&body))));
        }
    }
}

/// Strips the URL: RPC URLs carry API keys (Helius `?api-key=`) and must never reach errors/logs.
pub fn net_err(e: reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::Timeout
    } else {
        Error::Network(e.without_url().to_string())
    }
}

fn http_err(status: u16, body: String) -> Error {
    if status == 451 || (status == 403 && body.to_lowercase().contains("region")) {
        return Error::GeoBlocked;
    }
    Error::Http {
        status,
        body: truncate(&body),
    }
}

fn truncate(s: &str) -> String {
    s.chars().take(300).collect()
}

/// `retry-after` in seconds (Phoenix sends `2`); default 2 s.
pub fn retry_after(h: Option<&str>) -> Duration {
    let secs = h
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|s| *s >= 0.0)
        .unwrap_or(2.0);
    Duration::from_secs_f64(secs.min(60.0))
}

// ---------- markets ----------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiMarket {
    pub symbol: String,
    pub market_status: String,
    pub market_pubkey: String,
    pub spline_pubkey: String,
    pub tick_size: u64,
    pub base_lots_decimals: i32,
    #[serde(default)]
    pub leverage_tiers: Vec<LeverageTier>,
    #[serde(default)]
    pub isolated_only: bool,
    /// Needed by conditional (TP/SL) orders; None only if the API stops sending it.
    #[serde(default)]
    pub asset_id: Option<u32>,
    #[serde(default)]
    pub taker_fee: Option<f64>,
    #[serde(default)]
    pub maker_fee: Option<f64>,
    #[serde(default)]
    pub risk_factors: Option<RiskFactors>,
    /// 3600 live.
    #[serde(default)]
    pub funding_interval_seconds: Option<i64>,
    #[serde(default)]
    pub stats_snapshot: Option<StatsSnapshot>,
    #[serde(default)]
    pub metadata: Option<MarketMetadata>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketMetadata {
    #[serde(default)]
    pub logo_uri: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsSnapshot {
    /// Unix seconds, as a string ("1796734800"), on the hour.
    #[serde(default)]
    pub funding_start_interval_timestamp: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverageTier {
    pub max_leverage: f64,
}

/// Maintenance requirement as bps of the initial margin (5000 = half of `1 / max_leverage`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RiskFactors {
    pub maintenance_bps: f64,
}

impl ApiMarket {
    pub fn units(&self) -> Units {
        Units {
            tick_size: self.tick_size,
            base_lots_decimals: self.base_lots_decimals,
        }
    }

    fn costs(&self) -> Option<Costs> {
        let lev = self.leverage_tiers.first()?.max_leverage;
        Some(Costs {
            taker_fee: self.taker_fee?,
            maker_fee: self.maker_fee?,
            maint_margin: self.risk_factors.as_ref()?.maintenance_bps / 10_000.0 / lev,
        })
    }

    /// Unix ms of the first settlement after `now_ms`: interval start + k × interval
    /// (k ≥ 1, so a stale cached start still lands on the next boundary).
    pub fn next_funding_at(&self, now_ms: i64) -> Option<i64> {
        let start = self
            .stats_snapshot
            .as_ref()?
            .funding_start_interval_timestamp
            .as_deref()?
            .parse::<i64>()
            .ok()?
            * 1000;
        let step = self.funding_interval_seconds.filter(|s| *s > 0)? * 1000;
        Some(start + ((now_ms - start).max(0) / step + 1) * step)
    }

    pub fn to_model(&self) -> Market {
        let u = self.units();
        Market {
            id: Market::make_id(VenueId::Phoenix, &self.symbol),
            venue: VenueId::Phoenix,
            kind: MarketKind::Perp,
            symbol: self.symbol.clone(),
            name: format!("{}-PERP", self.symbol),
            decimals: u.price_decimals(),
            tick: u.tick_usd().to_f64().unwrap_or(0.0),
            lot: u.lot().to_f64(),
            min_size: u.lot().to_f64(),
            max_leverage: self.leverage_tiers.first().map(|t| t.max_leverage as u32),
            event_id: None,
            isolated_only: self.isolated_only,
            min_notional_usd: None,
            costs: self.costs(),
            address: None,
            pool: None,
            image: self.metadata.as_ref().and_then(|m| m.logo_uri.clone()),
            coin_id: None,
            dex: None,
        }
    }
}

/// `GET /v1/view/exchange/keys` (subset).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExchangeKeys {
    pub canonical_mint: String,
    pub global_vault: String,
    pub perp_asset_map: String,
    pub global_trader_index: Vec<String>,
    pub active_trader_buffer: Vec<String>,
    pub withdraw_queue: String,
}

// ---------- book / candles ----------

#[derive(Debug, Deserialize)]
pub struct ApiBook {
    pub bids: Vec<(f64, f64)>,
    pub asks: Vec<(f64, f64)>,
}

/// Nearest grid point as the f64 closest to its exact decimal (`steps as f64 * step` would
/// bring the noise back: 5955.0 * 0.01 = 59.550000000000004). Off-grid input passes through.
pub(crate) fn snap(x: f64, step: Decimal) -> f64 {
    let steps = step
        .to_f64()
        .filter(|s| *s > 0.0)
        .map(|s| (x / s).round())
        .and_then(Decimal::from_f64);
    steps
        .and_then(|n| n.checked_mul(step))
        .and_then(|d| d.to_f64())
        .unwrap_or(x)
}

pub(crate) fn snap_price(p: f64, u: &Units) -> f64 {
    snap(p, u.tick_usd())
}

pub(crate) fn snap_size(s: f64, u: &Units) -> f64 {
    snap(s, u.lot())
}

pub(crate) fn snap_candle(c: Candle, u: &Units) -> Candle {
    Candle {
        open: snap_price(c.open, u),
        high: snap_price(c.high, u),
        low: snap_price(c.low, u),
        close: snap_price(c.close, u),
        volume: snap_size(c.volume, u),
        ..c
    }
}

/// Prices snapped to the tick grid, sizes (base units) to the lot grid.
pub fn book_to_model(bids: &[(f64, f64)], asks: &[(f64, f64)], u: &Units, now_ms: i64) -> Book {
    let lv = |side: &[(f64, f64)]| {
        side.iter()
            .filter(|(_, s)| *s > 0.0)
            .map(|&(p, s)| Level {
                price: snap_price(p, u),
                size: snap_size(s, u),
                venue: VenueId::Phoenix,
            })
            .collect()
    };
    Book {
        bids: lv(bids),
        asks: lv(asks),
        updated_at: now_ms,
    }
}

#[derive(Debug, Deserialize)]
pub struct ApiCandle {
    pub time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    #[serde(default)]
    pub volume: Option<f64>,
}

impl ApiCandle {
    /// REST time is ms, WS time is s: pass the divisor.
    pub fn to_model(&self, time_div: i64) -> Candle {
        Candle {
            time: self.time / time_div,
            open: self.open,
            high: self.high,
            low: self.low,
            close: self.close,
            volume: self.volume.unwrap_or(0.0),
        }
    }
}

pub const TIMEFRAMES: [&str; 7] = ["1m", "5m", "15m", "30m", "1h", "4h", "1d"];
/// `/v1/candles` refuses ranges over 2500 bars.
pub const CANDLES_MAX: i64 = 2_500;
/// `/v1/funding/{sym}/rates`: max points per call; a window must be under 1 year.
pub const FUNDING_LIMIT: usize = 10_000;
pub const FUNDING_WINDOW_MS: i64 = 360 * 86_400_000;

/// `/v1/funding/{sym}/rates` (verified 2026-12-08): `timestamp` unix s (a few seconds after the
/// hour when the crank ran), rate in percent per hour, oldest first.
#[derive(Debug, Deserialize)]
pub struct FundingRates {
    pub rates: Vec<FundingPoint>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FundingPoint {
    pub timestamp: i64,
    pub funding_rate_percentage: String,
}

impl FundingRates {
    /// Times rounded to the hour (ms), rates as hourly fractions; unparseable rows dropped.
    pub fn to_model(&self) -> Vec<desk_model::FundingRate> {
        let mut v: Vec<_> = self
            .rates
            .iter()
            .filter_map(|p| {
                let pct: f64 = p.funding_rate_percentage.parse().ok()?;
                let hour = (p.timestamp + 1_800).div_euclid(3_600) * 3_600;
                Some(desk_model::FundingRate {
                    time: hour * 1000,
                    rate: pct / 100.0,
                })
            })
            .collect();
        v.sort_by_key(|r| r.time);
        v
    }
}

pub fn check_interval(interval: &str) -> Result<()> {
    if TIMEFRAMES.contains(&interval) {
        Ok(())
    } else {
        Err(crate::units::reject(
            "bad_interval",
            format!("unsupported interval {interval}"),
        ))
    }
}

// ---------- trader state ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraderStateResponse {
    pub snapshot: TraderSnapshot,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraderSnapshot {
    pub capabilities: Capabilities,
    #[serde(default)]
    pub subaccounts: Vec<Subaccount>,
}

#[derive(Debug, Deserialize)]
pub struct Capabilities {
    pub state: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subaccount {
    pub subaccount_index: u8,
    /// Live value is integer quote lots (micro-USDC) as a string, despite OpenAPI saying "human".
    pub collateral: String,
    #[serde(default)]
    pub positions: Vec<ApiPosition>,
    #[serde(default)]
    pub orders: Vec<OrderGroup>,
    #[serde(default)]
    pub margin: Option<Margin>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiPosition {
    pub symbol: String,
    pub base_position_lots: String,
    pub entry_price_usd: String,
    pub virtual_quote_position_lots: String,
    #[serde(default)]
    pub conditional_take_profit_triggers: Vec<ApiTriggerRow>,
    #[serde(default)]
    pub conditional_stop_loss_triggers: Vec<ApiTriggerRow>,
    /// Legacy stop-loss account flow: shown on the position, not cancellable from Desk.
    #[serde(default)]
    pub take_profit_triggers: Vec<ApiTriggerRow>,
    #[serde(default)]
    pub stop_loss_triggers: Vec<ApiTriggerRow>,
}

/// Legacy and conditional rows both nest the prices under `trigger`.
#[derive(Debug, Deserialize)]
pub struct ApiTriggerRow {
    pub trigger: ApiTrigger,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiTrigger {
    pub trigger_price_ticks: String,
    #[serde(default)]
    pub execution_price_ticks: Option<String>,
    /// "ioc" | "limit" (SDK `StopLossOrderKind` display form).
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub use_percent: bool,
    #[serde(default)]
    pub percent: Option<f64>,
    /// What this leg can still close; one attached to an unfilled order can't close anything.
    #[serde(default)]
    pub fillable_size_lots: Option<String>,
}

impl ApiTrigger {
    /// How much of a position of `size` it closes. Legacy rows don't say: all of it.
    fn covers(&self, size: f64, u: &Units) -> f64 {
        let lots = self
            .fillable_size_lots
            .as_ref()
            .and_then(|l| l.parse().ok());
        match (self.use_percent, self.percent, lots) {
            (true, Some(p), _) => size * p / 100.0,
            (false, _, Some(lots)) => u.lots_to_size(lots).to_f64().unwrap_or(0.0),
            _ => size,
        }
    }

    fn is_limit(&self) -> bool {
        self.kind.eq_ignore_ascii_case("limit")
    }
}

#[derive(Debug, Deserialize)]
pub struct OrderGroup {
    pub symbol: String,
    pub orders: Vec<ApiOrder>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiOrder {
    pub order_sequence_number: String,
    /// "bid" | "ask"; default so a shape change skips orders, not the whole account.
    #[serde(default)]
    pub side: String,
    pub price_ticks: String,
    pub size_remaining_lots: String,
    #[serde(default)]
    pub initial_size_lots: Option<String>,
    #[serde(default)]
    pub reduce_only: bool,
}

/// `{value, decimals, ui}`.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Fixed {
    pub value: i128,
    pub decimals: u32,
}

impl Fixed {
    pub fn f(&self) -> f64 {
        self.value as f64 / 10f64.powi(self.decimals as i32)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Margin {
    pub effective_collateral: Fixed,
    pub unrealized_pnl: Fixed,
    pub portfolio_value: Fixed,
    pub initial_margin: Fixed,
    #[serde(default)]
    pub positions: HashMap<String, PositionMargin>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionMargin {
    pub position_value: Fixed,
    pub position_initial_margin: Fixed,
    pub liquidation_price: Fixed,
}

fn int(s: &str) -> Result<i128> {
    s.parse()
        .map_err(|_| Error::Decode(format!("not an integer: {s}")))
}

/// Trader state -> account. `units` maps symbol -> lot sizes.
pub fn account_to_model(
    st: &TraderStateResponse,
    units: &HashMap<String, Units>,
) -> Result<VenueAccount> {
    let snap = &st.snapshot;
    if snap.capabilities.state == "uninitialized" || snap.subaccounts.is_empty() {
        return Err(Error::NotOnboarded);
    }
    let (mut equity, mut upnl, mut collateral, mut avail, mut used) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let mut positions = Vec::new();
    let mut open_orders = Vec::new();
    for sub in &snap.subaccounts {
        let is_cross = sub.subaccount_index == 0;
        open_orders.extend(sub_open_orders(sub, units));
        collateral += int(&sub.collateral)? as f64 / 1e6;
        if let Some(m) = &sub.margin {
            equity += m.portfolio_value.f();
            upnl += m.unrealized_pnl.f();
            used += m.initial_margin.f();
            // what an isolated position doesn't use is its own, not free for other orders
            if is_cross {
                avail = (m.effective_collateral.f() - m.initial_margin.f()).max(0.0);
            }
        }
        for p in &sub.positions {
            let lots = int(&p.base_position_lots)?;
            if lots == 0 {
                continue;
            }
            let Some(u) = units.get(&p.symbol) else {
                tracing::warn!(symbol = %p.symbol, "position in unknown market");
                continue;
            };
            let size = u.lots_to_size(lots.abs()).to_f64().unwrap_or(0.0);
            let long = lots > 0;
            open_orders.extend(trigger_rows(p, long, size, u));
            let pm = sub.margin.as_ref().and_then(|m| m.positions.get(&p.symbol));
            let vq = int(&p.virtual_quote_position_lots)? as f64 / 1e6;
            let (mark, u_pnl, margin, liq_px) = match pm {
                Some(pm) => {
                    let value = pm.position_value.f();
                    let liq = pm.liquidation_price;
                    (
                        if size > 0.0 { value.abs() / size } else { 0.0 },
                        value + vq,
                        pm.position_initial_margin.f(),
                        (liq.value > 0).then(|| liq.f()),
                    )
                }
                None => (0.0, 0.0, 0.0, None),
            };
            let margin = match is_cross {
                true => margin,
                false => int(&sub.collateral)? as f64 / 1e6,
            };
            positions.push(Position {
                venue: VenueId::Phoenix,
                kind: MarketKind::Perp,
                symbol: p.symbol.clone(),
                side: if long { Side::Long } else { Side::Short },
                size,
                entry: p.entry_price_usd.parse().unwrap_or(0.0),
                mark,
                u_pnl,
                margin,
                liq_px,
                equity_usd: margin + u_pnl,
                claimable: None,
                position_pubkey: None,
                take_profit: exit_level(
                    &p.conditional_take_profit_triggers,
                    &p.take_profit_triggers,
                    size,
                    !long,
                    u,
                ),
                stop_loss: exit_level(
                    &p.conditional_stop_loss_triggers,
                    &p.stop_loss_triggers,
                    size,
                    long,
                    u,
                ),
                margin_mode: Some(match is_cross {
                    true => MarginMode::Cross,
                    false => MarginMode::Isolated,
                }),
            });
        }
    }
    Ok(VenueAccount {
        venue: VenueId::Phoenix,
        status: VenueStatus::Ok,
        equity_usd: equity,
        u_pnl: upnl,
        positions,
        open_orders,
        collateral_usd: Some(collateral),
        available_usd: Some(avail),
        margin_used_usd: Some(used),
        balances: vec![],
        pools: vec![],
        twaps: vec![],
    })
}

fn ticks_price(ticks: &str, u: &Units) -> Option<f64> {
    u.ticks_to_price(ticks.parse().ok()?).to_f64()
}

fn exit_level(
    conditional: &[ApiTriggerRow],
    legacy: &[ApiTriggerRow],
    size: f64,
    from_above: bool,
    u: &Units,
) -> Option<f64> {
    let rows = conditional.iter().chain(legacy).map(|r| &r.trigger);
    let rows =
        rows.filter_map(|t| Some((ticks_price(&t.trigger_price_ticks, u)?, t.covers(size, u))));
    desk_model::covering_level(rows.collect(), size, from_above)
}

/// Conditional TP/SL legs as open-order rows. Legacy stop-loss rows are left out: Desk can't
/// cancel them (they need the legacy funder flow).
fn trigger_rows(p: &ApiPosition, long: bool, size: f64, u: &Units) -> Vec<OpenOrder> {
    let legs = [
        (Leg::TakeProfit, &p.conditional_take_profit_triggers),
        (Leg::StopLoss, &p.conditional_stop_loss_triggers),
    ];
    legs.into_iter()
        .flat_map(|(leg, rows)| rows.iter().map(move |r| (leg, &r.trigger)))
        .filter_map(|(leg, t)| trigger_row(&p.symbol, leg, long, size, t, u))
        .collect()
}

fn trigger_row(
    symbol: &str,
    leg: Leg,
    long: bool,
    size: f64,
    t: &ApiTrigger,
    u: &Units,
) -> Option<OpenOrder> {
    let order_type = match (leg, t.is_limit()) {
        (Leg::TakeProfit, true) => OpenOrderType::TakeProfitLimit,
        (Leg::TakeProfit, false) => OpenOrderType::TakeProfitMarket,
        (Leg::StopLoss, true) => OpenOrderType::StopLimit,
        (Leg::StopLoss, false) => OpenOrderType::StopMarket,
    };
    let limit_price = match t.is_limit() {
        true => t
            .execution_price_ticks
            .as_deref()
            .and_then(|x| ticks_price(x, u)),
        false => None,
    };
    Some(OpenOrder {
        venue: VenueId::Phoenix,
        symbol: symbol.to_string(),
        side: if long {
            OrderSide::Sell
        } else {
            OrderSide::Buy
        },
        outcome: None,
        price: limit_price,
        size,
        status: OrderStatus::Open,
        order_type,
        trigger_price: Some(ticks_price(&t.trigger_price_ticks, u)?),
        reduce_only: true,
        terms: None,
        venue_order_id: conditional_order_id(leg_direction(leg, long)),
        client_id: None,
        created_at: None,
    })
}

/// `(lots an order of account `index` has filled, signed lots held on its market)`; None when it
/// isn't listed.
pub fn fill_of(
    st: &TraderStateResponse,
    index: u8,
    symbol: &str,
    venue_order_id: &str,
) -> Option<(u64, i64)> {
    let sub = st
        .snapshot
        .subaccounts
        .iter()
        .find(|s| s.subaccount_index == index)?;
    let mut orders = (sub.orders.iter())
        .filter(|g| g.symbol == symbol)
        .flat_map(|g| &g.orders);
    let o = orders
        .find(|o| format!("{}:{}", o.price_ticks, o.order_sequence_number) == venue_order_id)?;
    let size: u64 = o.initial_size_lots.as_ref()?.parse().ok()?;
    let left: u64 = o.size_remaining_lots.parse().ok()?;
    let held = (sub.positions.iter().find(|p| p.symbol == symbol))
        .map_or(Some(0), |p| p.base_position_lots.parse().ok())?;
    Some((size.saturating_sub(left), held))
}

/// Resting orders; `venue_order_id` = "{priceTicks}:{seq}" (what `cancel_ix` parses).
fn sub_open_orders(sub: &Subaccount, units: &HashMap<String, Units>) -> Vec<OpenOrder> {
    let mut out = Vec::new();
    for g in &sub.orders {
        let Some(u) = units.get(&g.symbol) else {
            tracing::warn!(symbol = %g.symbol, "order in unknown market");
            continue;
        };
        for o in &g.orders {
            let side = match o.side.as_str() {
                "bid" => OrderSide::Buy,
                "ask" => OrderSide::Sell,
                _ => continue,
            };
            let (Ok(ticks), Ok(seq), Ok(lots)) = (
                o.price_ticks.parse(),
                o.order_sequence_number.parse::<u64>(),
                o.size_remaining_lots.parse(),
            ) else {
                continue;
            };
            out.push(OpenOrder {
                venue: VenueId::Phoenix,
                symbol: g.symbol.clone(),
                side,
                outcome: None,
                price: u.ticks_to_price(ticks).to_f64(),
                size: u.lots_to_size(lots).to_f64().unwrap_or(0.0),
                status: OrderStatus::Open,
                order_type: OpenOrderType::Limit,
                trigger_price: None,
                reduce_only: o.reduce_only,
                terms: None,
                venue_order_id: format!("{ticks}:{seq}"),
                client_id: None,
                created_at: None,
            });
        }
    }
    out
}

// ---------- own fills (`/v1/users/{authority}/trades_v2`) ----------

#[derive(Debug, Deserialize)]
pub struct TradeHistoryPage {
    pub data: Vec<ApiTrade>,
}

/// Amount fields are human-readable decimal strings (base units / USD).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiTrade {
    #[serde(default)]
    pub fill_id: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
    pub market_symbol: String,
    pub timestamp: String,
    pub slot: i64,
    pub event_index: i32,
    pub base_lots_delta: String,
    pub price: String,
    pub fees: String,
    pub realized_pnl: String,
}

/// Newest first, as the venue returns them. Unparseable rows are skipped.
pub fn trades_to_fills(page: &TradeHistoryPage) -> Vec<Fill> {
    page.data.iter().filter_map(trade_to_fill).collect()
}

pub(crate) fn trade_to_fill(t: &ApiTrade) -> Option<Fill> {
    let delta: f64 = t.base_lots_delta.parse().ok()?;
    let id = match &t.fill_id {
        Some(id) => id.clone(),
        None => format!("{}:{}:{}", t.signature.as_deref()?, t.slot, t.event_index),
    };
    Some(Fill {
        id,
        venue: VenueId::Phoenix,
        symbol: t.market_symbol.clone(),
        side: if delta > 0.0 {
            OrderSide::Buy
        } else {
            OrderSide::Sell
        },
        price: t.price.parse().ok()?,
        size: delta.abs(),
        fee_usd: t.fees.parse().ok()?,
        pnl_usd: t.realized_pnl.parse().ok(),
        at: rfc3339_to_ms(&t.timestamp)?,
        order_id: None,
        tx_sig: t.signature.clone(),
    })
}

// ---------- own funding and collateral moves, newest first ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPage<T> {
    #[serde(alias = "events")]
    pub data: Vec<T>,
    pub next_cursor: Option<String>,
    #[serde(default)]
    pub has_more: bool,
}

/// `/trader/{authority}/funding-history` row.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiFunding {
    pub timestamp: String,
    pub symbol: String,
    /// USD, positive = received.
    pub funding_payment: String,
    pub position_size: String,
}

/// `/v1/users/{authority}/collateral-history-v2` row.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiCollateral {
    pub timestamp: String,
    pub category: String,
    pub symbol: String,
    /// Native units, signed.
    pub amount: i64,
    pub value_usd: Option<f64>,
    #[serde(default)]
    pub signature: Option<String>,
}

pub fn funding_payment(r: &ApiFunding) -> Result<FundingPayment> {
    let bad = || Error::Decode("funding history row".into());
    Ok(FundingPayment {
        symbol: r.symbol.clone(),
        payout_usd: r.funding_payment.parse().map_err(|_| bad())?,
        position_size: r.position_size.parse::<f64>().map_err(|_| bad())?.abs(),
        at: rfc3339_to_ms(&r.timestamp).ok_or_else(bad)?,
    })
}

/// None for moves inside the account (between subaccounts, swaps, liquidations).
pub fn transfer(r: &ApiCollateral) -> Result<Option<Transfer>> {
    let kind = match r.category.as_str() {
        "deposit" => TransferKind::Deposit,
        "withdrawal" => TransferKind::Withdrawal,
        _ => return Ok(None),
    };
    let usd = match r.value_usd {
        Some(usd) => usd,
        None if r.symbol == "USDC" => r.amount as f64 / 1e6,
        None => {
            return Err(Error::Decode(format!(
                "no USD value for a {} move",
                r.symbol
            )));
        }
    };
    let at = rfc3339_to_ms(&r.timestamp);
    let unit = if r.symbol == "SOL" { 1e9 } else { 1e6 };
    Ok(Some(Transfer {
        kind,
        usd,
        asset: r.symbol.clone(),
        amount: r.amount as f64 / unit,
        tx: r.signature.clone(),
        at: at.ok_or_else(|| Error::Decode("collateral history row".into()))?,
    }))
}

/// "2025-06-01T12:00:00.250Z" / "...+02:00" -> unix ms. No date crate for one field.
fn rfc3339_to_ms(s: &str) -> Option<i64> {
    let (date, rest) = s.split_once('T')?;
    let mut d = date.splitn(3, '-').map(|x| x.parse::<i64>().ok());
    let (year, month, day) = (d.next()??, d.next()??, d.next()??);
    let (time, offset_min) = split_utc_offset(rest)?;
    let mut t = time.splitn(3, ':');
    let hour: i64 = t.next()?.parse().ok()?;
    let minute: i64 = t.next()?.parse().ok()?;
    let second: f64 = t.next()?.parse().ok()?;
    let whole =
        days_from_civil(year, month, day) * 86_400 + hour * 3_600 + minute * 60 - offset_min * 60;
    Some(whole * 1000 + (second * 1000.0).round() as i64)
}

fn split_utc_offset(s: &str) -> Option<(&str, i64)> {
    if let Some(time) = s.strip_suffix('Z') {
        return Some((time, 0));
    }
    let i = s.rfind(['+', '-'])?;
    let (time, offset) = s.split_at(i);
    let (h, m) = offset[1..].split_once(':')?;
    let minutes = h.parse::<i64>().ok()? * 60 + m.parse::<i64>().ok()?;
    Some((
        time,
        if offset.starts_with('-') {
            -minutes
        } else {
            minutes
        },
    ))
}

/// Days since 1970-01-01 (H. Hinnant's civil-from-days inverse).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn user_requests_overtake_background() {
        let http = std::sync::Arc::new(Http::new("http://unused", 10.0));
        http.throttle().await; // slot taken: the next one is 100 ms out
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (h, t) = (http.clone(), tx.clone());
        let bg = tokio::spawn(background(async move {
            h.throttle().await;
            t.send("background").unwrap();
        }));
        tokio::time::sleep(Duration::from_millis(10)).await;
        http.throttle().await;
        tx.send("user").unwrap();
        bg.await.unwrap();
        assert_eq!(rx.recv().await, Some("user"));
        assert_eq!(rx.recv().await, Some("background"));
    }

    #[test]
    fn market_carries_the_venue_logo() {
        let base = r#""symbol":"TSLA","marketStatus":"active","marketPubkey":"m","splinePubkey":"s","tickSize":10,"baseLotsDecimals":3"#;
        let image = |rest: &str| {
            serde_json::from_str::<ApiMarket>(&format!("{{{base}{rest}}}"))
                .unwrap()
                .to_model()
                .image
        };
        let logo = r#","metadata":{"name":"Tesla","logoUri":"https://phoenixcdn.trade/t.svg"}"#;
        assert_eq!(
            image(logo).as_deref(),
            Some("https://phoenixcdn.trade/t.svg")
        );
        assert_eq!(image(r#","metadata":{"logoUri":null}"#), None);
        assert_eq!(image(""), None);
    }

    fn units() -> HashMap<String, Units> {
        HashMap::from([
            (
                "AAPL".to_string(),
                Units {
                    tick_size: 10,
                    base_lots_decimals: 3,
                },
            ),
            (
                "SOL".to_string(),
                Units {
                    tick_size: 100,
                    base_lots_decimals: 2,
                },
            ),
        ])
    }

    #[test]
    fn retry_after_parses_seconds() {
        assert_eq!(retry_after(Some("2")), Duration::from_secs(2));
        assert_eq!(retry_after(Some(" 0.5 ")), Duration::from_millis(500));
        assert_eq!(retry_after(None), Duration::from_secs(2));
        assert_eq!(retry_after(Some("junk")), Duration::from_secs(2));
    }

    #[tokio::test]
    async fn throttle_spaces_requests() {
        let h = Http::new("http://x", 10.0);
        let t0 = Instant::now();
        for _ in 0..4 {
            h.throttle().await;
        }
        assert!(
            t0.elapsed() >= Duration::from_millis(290),
            "{:?}",
            t0.elapsed()
        );
        h.back_off(Duration::from_millis(200)).await;
        let t1 = Instant::now();
        h.throttle().await;
        assert!(t1.elapsed() >= Duration::from_millis(150));
    }

    #[test]
    fn next_funding_is_start_plus_interval_stepped_past_now() {
        // Live BTC row (2026-12-08), trimmed.
        let j = r#"{"symbol":"BTC","assetId":1,"marketStatus":"active","marketPubkey":"AXFz1MuzMUBHi5UKJuK3FDCQ73o3rSzubGU2mPr4LLU7","splinePubkey":"Dh9NrYjzzdvcYgFSbrkATQ1rPkPjDovXWnFVhfWmD2ZF","tickSize":100,"baseLotsDecimals":4,"takerFee":0.00035,"fundingIntervalSeconds":3600,"fundingPeriodSeconds":28800,"isolatedOnly":false,"statsSnapshot":{"slot":479012344,"slotIndex":244,"openInterestBaseLots":"1841603","fundingStartIntervalTimestamp":"1796734800","cumulativeFundingRate":"81153"}}"#;
        let mut m: ApiMarket = serde_json::from_str(j).unwrap();
        let start = 1_796_734_800_000;
        assert_eq!(m.next_funding_at(start + 1), Some(start + 3_600_000));
        // Stale cached meta: still the next boundary after now.
        assert_eq!(
            m.next_funding_at(start + 3 * 3_600_000 + 5),
            Some(start + 4 * 3_600_000)
        );
        assert_eq!(m.taker_fee, Some(0.00035));
        m.stats_snapshot = None;
        assert_eq!(m.next_funding_at(start), None);
    }

    #[test]
    fn market_parses_live_shape() {
        let j = r#"{"symbol":"SOL","assetId":0,"marketStatus":"active","marketPubkey":"71Si24E4uc3oCaPbPZTozC1ptSNNqygjjebxSmErSsC2","splinePubkey":"EVhkquLbfm5rDRXtZu9FoyDSXX5mYq2EYU6yD8zfKEqM","tickSize":100,"baseLotsDecimals":2,"takerFee":0.00035,"makerFee":0.00005,"leverageTiers":[{"maxLeverage":25.0,"maxSizeBaseLots":32164684,"limitOrderRiskFactor":100.0,"limitOrderRiskFactorBps":10000}],"isolatedOnly":false,"statsSnapshot":{"slot":1}}"#;
        let m: ApiMarket = serde_json::from_str(j).unwrap();
        let mm = m.to_model();
        assert_eq!(mm.id, "phoenix:SOL");
        assert_eq!(mm.name, "SOL-PERP");
        assert_eq!(mm.tick, 0.01);
        assert_eq!(mm.lot, Some(0.01));
        assert_eq!(mm.decimals, 2);
        assert_eq!(mm.max_leverage, Some(25));
        let iso: ApiMarket =
            serde_json::from_str(&j.replace(r#""isolatedOnly":false"#, r#""isolatedOnly":true"#))
                .unwrap();
        assert!(!mm.isolated_only && iso.to_model().isolated_only);
        assert_eq!(mm.costs, None, "no riskFactors: no partial costs");
        let risk: ApiMarket = serde_json::from_str(&j.replace(
            r#""isolatedOnly":false"#,
            r#""isolatedOnly":false,"riskFactors":{"maintenance":50.0,"maintenanceBps":5000}"#,
        ))
        .unwrap();
        assert_eq!(
            risk.to_model().costs,
            Some(Costs {
                taker_fee: 0.00035,
                maker_fee: 0.00005,
                maint_margin: 0.02, // half of 1/25
            })
        );
    }

    #[test]
    fn book_snaps_float_noise() {
        let u = Units {
            tick_size: 100,
            base_lots_decimals: 2,
        };
        let b: ApiBook = serde_json::from_str(
            r#"{"slot":1,"symbol":"SOL","bids":[[61.06,19.0],[61.04999999999,2.0],[60.0,0.0]],"asks":[[61.07,144.13]],"mid":61.065}"#,
        )
        .unwrap();
        let m = book_to_model(&b.bids, &b.asks, &u, 5);
        assert_eq!(m.bids.len(), 2);
        assert_eq!(m.bids[1].price, 61.05);
        assert_eq!(m.asks[0].size, 144.13);
    }

    #[test]
    fn snaps_float_noise_to_grid() {
        let u = Units {
            tick_size: 100,
            base_lots_decimals: 2,
        };
        assert_eq!(snap_price(5955.0 * 0.01, &u), 59.55);
        assert_eq!(snap_size(0.1 + 0.2, &u), 0.3);
        assert_eq!(snap(1.5, Decimal::ZERO), 1.5);
        let c = snap_candle(
            Candle {
                time: 7,
                open: 61.53999999999999,
                high: 62.0,
                low: 61.0,
                close: 6155.0 * 0.01,
                volume: 0.1 + 0.2,
            },
            &u,
        );
        assert_eq!((c.time, c.open, c.close, c.volume), (7, 61.54, 61.55, 0.3));
    }

    #[test]
    fn candle_rest_ms_to_s() {
        let c: Vec<ApiCandle> = serde_json::from_str(r#"[{"time":1796644800000,"low":61.4,"high":62.29,"open":62.22,"close":61.48,"markOpen":62.23,"volume":3943.06,"tradeCount":181}]"#).unwrap();
        let m = c[0].to_model(1000);
        assert_eq!(m.time, 1796644800);
        assert_eq!(m.volume, 3943.06);
        assert!(check_interval("4h").is_ok() && check_interval("2h").is_err());
    }

    #[test]
    fn uninitialized_trader_is_not_onboarded() {
        let j = r#"{"authority":"x","traderPdaIndex":0,"slot":1,"slotIndex":1,"snapshot":{"version":1,"capabilities":{"flags":0,"state":"uninitialized","capabilities":{}},"makerFeeOverrideMultiplier":1.0,"takerFeeOverrideMultiplier":1.0,"subaccounts":[]}}"#;
        let st: TraderStateResponse = serde_json::from_str(j).unwrap();
        assert!(matches!(
            account_to_model(&st, &units()),
            Err(Error::NotOnboarded)
        ));
    }

    /// Trimmed from a live trader (collateral in micro-USDC, short AAPL position).
    #[test]
    fn trader_state_to_account() {
        let j = r#"{"authority":"x","traderPdaIndex":0,"slot":1,"slotIndex":1,"snapshot":{"version":1,
          "capabilities":{"flags":62,"state":"cold","capabilities":{}},"makerFeeOverrideMultiplier":1.0,"takerFeeOverrideMultiplier":1.0,
          "subaccounts":[{"subaccountIndex":0,"sequence":0,"collateral":"77262394",
            "positions":[{"symbol":"AAPL","positionSequenceNumber":"228","basePositionLots":"-2","entryPriceTicks":"34767","entryPriceUsd":"347.67","virtualQuotePositionLots":"695340","unsettledFundingQuoteLots":"0","accumulatedFundingQuoteLots":"0","takeProfitTriggers":[],"stopLossTriggers":[]}],
            "orders":[{"symbol":"SOL","orders":[{"orderSequenceNumber":"42","side":"bid","orderType":"limit","priceTicks":"6000","priceUsd":"60","sizeRemainingLots":"5","initialSizeLots":"5","reduceOnly":false,"status":"open"}]}],
            "margin":{"effectiveCollateral":{"value":77139272,"decimals":6,"ui":"77.139272"},"unrealizedPnl":{"value":-123122,"decimals":6,"ui":"-0.123122"},"portfolioValue":{"value":77139272,"decimals":6,"ui":"77.139272"},"initialMargin":{"value":22011263,"decimals":6,"ui":"22.011263"},"riskState":"healthy","riskTier":"safe",
              "positions":{"AAPL":{"positionValue":{"value":-695640,"decimals":6,"ui":"-0.695640"},"positionInitialMargin":{"value":34782,"decimals":6,"ui":"0.034782"},"initialMargin":{"value":34782,"decimals":6,"ui":"0.034782"},"maintenanceMargin":{"value":17391,"decimals":6,"ui":"0.017391"},"backstopMargin":{"value":6956,"decimals":6,"ui":"0.006956"},"limitOrderMargin":{"value":0,"decimals":6,"ui":"0"},"liquidationPrice":{"value":32608140,"decimals":3,"ui":"32608.140"}}}}},
           {"subaccountIndex":1,"sequence":0,"collateral":"1598304",
            "orders":[{"symbol":"SOL","orders":[{"orderSequenceNumber":"7","side":"ask","priceTicks":"7000","sizeRemainingLots":"1"}]}]}]}}"#;
        let st: TraderStateResponse = serde_json::from_str(j).unwrap();
        let a = account_to_model(&st, &units()).unwrap();
        assert!((a.collateral_usd.unwrap() - (77.262394 + 1.598304)).abs() < 1e-9);
        assert!((a.equity_usd - 77.139272).abs() < 1e-9);
        assert!((a.u_pnl + 0.123122).abs() < 1e-9);
        assert!((a.available_usd.unwrap() - (77.139272 - 22.011263)).abs() < 1e-9);
        let p = &a.positions[0];
        assert_eq!(p.side, Side::Short);
        assert!((p.size - 0.002).abs() < 1e-12);
        assert!((p.mark - 347.82).abs() < 1e-9);
        assert!((p.u_pnl + 0.0003).abs() < 1e-9);
        assert!((p.liq_px.unwrap() - 32608.14).abs() < 1e-9);
        let o = &a.open_orders[0];
        // the isolated account's too
        assert_eq!(a.open_orders.len(), 2);
        assert_eq!(
            (o.side, o.price, o.size),
            (OrderSide::Buy, Some(60.0), 0.05)
        );
        assert_eq!(
            (o.status, o.venue_order_id.as_str()),
            (OrderStatus::Open, "6000:42")
        );
        assert_eq!((p.take_profit, p.stop_loss), (None, None));
    }

    /// Row shapes from phoenix-rise-types 0.17 `TraderState*Trigger` (camelCase, trigger nested).
    #[test]
    fn position_triggers_become_tpsl_and_rows() {
        let j = r#"{"snapshot":{"capabilities":{"state":"cold"},"subaccounts":[{"subaccountIndex":0,"collateral":"0",
            "positions":[{"symbol":"SOL","basePositionLots":"100","entryPriceUsd":"60","virtualQuotePositionLots":"0",
              "conditionalTakeProfitTriggers":[{"conditionalTakeProfitId":"9","status":"active","trigger":{"triggerPriceTicks":"7000","executionPriceTicks":"6990","side":"ask","kind":"limit","maxSizeLots":"100","fillableSizeLots":"100","filledSizeLots":"0","usePercent":true,"percent":100}}],
              "stopLossTriggers":[{"stopLossId":"3","status":"active","trigger":{"triggerPriceTicks":"5000","executionPriceTicks":"4500","side":"ask","kind":"ioc"}}]}]}]}}"#;
        let st: TraderStateResponse = serde_json::from_str(j).unwrap();
        let a = account_to_model(&st, &units()).unwrap();
        let p = &a.positions[0];
        assert_eq!((p.take_profit, p.stop_loss), (Some(70.0), Some(50.0)));
        // Only the conditional leg is a cancellable row; the legacy SL is shown on the position.
        assert_eq!(a.open_orders.len(), 1);
        let o = &a.open_orders[0];
        assert_eq!(o.order_type, OpenOrderType::TakeProfitLimit);
        assert_eq!((o.trigger_price, o.price), (Some(70.0), Some(69.9)));
        assert_eq!((o.side, o.size), (OrderSide::Sell, 1.0));
        assert_eq!(o.venue_order_id, "cond:gt");
        assert!(o.is_protective());
    }

    /// The nearest stop that has the whole position covered, not whichever comes first.
    #[test]
    fn the_shown_stop_covers_the_whole_position() {
        let row = |ticks: u32, lots: u32, percent: bool| {
            serde_json::json!({"trigger":{"triggerPriceTicks":ticks.to_string(),"kind":"ioc",
                "fillableSizeLots":lots.to_string(),"usePercent":percent,"percent":100}})
        };
        let stop = |rows: serde_json::Value| {
            let rows: Vec<ApiTriggerRow> = serde_json::from_value(rows).unwrap();
            exit_level(&rows, &[], 1.0, true, &units()["SOL"])
        };
        // 100 lots = 1 SOL
        assert_eq!(
            stop(serde_json::json!([row(5000, 0, true), row(5500, 0, true)])),
            Some(55.0)
        );
        assert_eq!(
            stop(serde_json::json!([
                row(5500, 40, false),
                row(5000, 0, true)
            ])),
            Some(50.0)
        );
        assert_eq!(
            stop(serde_json::json!([row(5500, 0, false)])),
            None,
            "its order never filled"
        );
    }

    #[test]
    fn trades_become_fills() {
        let page: TradeHistoryPage = serde_json::from_str(r#"{"data":[
            {"fillId":"f1","signature":"s","marketSymbol":"SOL","timestamp":"2025-06-01T12:00:00.250Z","slot":1,"slotIndex":0,"eventIndex":2,
             "baseLotsDelta":"-0.5","price":"150.25","fees":"0.04","realizedPnl":"1.5"},
            {"signature":"s2","marketSymbol":"SOL","timestamp":"2025-06-01T14:00:00+02:00","slot":7,"eventIndex":3,
             "baseLotsDelta":"2","price":"150","fees":"0.1","realizedPnl":"0"},
            {"marketSymbol":"SOL","timestamp":"bad","slot":1,"eventIndex":0,"baseLotsDelta":"1","price":"1","fees":"0","realizedPnl":"0"}
        ],"hasMore":false}"#).unwrap();
        let f = trades_to_fills(&page);
        assert_eq!(f.len(), 2);
        assert_eq!(
            (f[0].side, f[0].size, f[0].price),
            (OrderSide::Sell, 0.5, 150.25)
        );
        assert_eq!((f[0].fee_usd, f[0].pnl_usd), (0.04, Some(1.5)));
        assert_eq!(f[0].tx_sig.as_deref(), Some("s"));
        assert_eq!(f[0].at, 1_748_779_200_250);
        assert_eq!((f[1].id.as_str(), f[1].side), ("s2:7:3", OrderSide::Buy));
        assert_eq!(f[1].at, 1_748_779_200_000);
    }

    /// Live rows (public account), plus a priced SOL withdrawal.
    #[test]
    fn collateral_history_counts_only_money_in_and_out() {
        let page: HistoryPage<ApiCollateral> = serde_json::from_str(
            r#"{"data":[
            {"category":"transfer","symbol":"USDC","amount":-30933,"valueUsd":null,"timestamp":"2026-12-23T13:09:40Z"},
            {"category":"deposit","symbol":"USDC","amount":150000000000,"valueUsd":150000.0,"timestamp":"2026-12-03T03:54:59Z"},
            {"category":"withdrawal","symbol":"SOL","amount":-250000000,"valueUsd":-30.5,"signature":"5ig","timestamp":"2026-12-02T00:00:00Z"},
            {"category":"deposit","symbol":"USDC","amount":1000000,"valueUsd":null,"timestamp":"2026-12-01T00:00:00Z"}
            ],"nextCursor":"b2w=","hasMore":true}"#,
        )
        .unwrap();
        let got: Vec<_> = page.data.iter().map(|r| transfer(r).unwrap()).collect();
        assert_eq!(got[0], None);
        let usd: Vec<f64> = got[1..].iter().flatten().map(|t| t.usd).collect();
        assert_eq!(usd, [150_000.0, -30.5, 1.0]);
        let sol = got[2].as_ref().unwrap();
        assert_eq!((sol.asset.as_str(), sol.amount), ("SOL", -0.25));
        assert_eq!(sol.tx.as_deref(), Some("5ig"));
        let unpriced = ApiCollateral {
            category: "deposit".into(),
            symbol: "SOL".into(),
            amount: 1,
            value_usd: None,
            timestamp: "2026-12-01T00:00:00Z".into(),
            signature: None,
        };
        assert!(transfer(&unpriced).is_err());
    }

    #[test]
    fn funding_history_rows() {
        let page: HistoryPage<ApiFunding> = serde_json::from_str(
            r#"{"events":[{"timestamp":"2026-12-23T13:00:00Z","symbol":"ETH","subaccountIndex":0,"fundingPayment":"-0.232965","fundingRatePercentage":"0.000592","positionSize":"-25.885","positionSide":"Short"}],"hasMore":false}"#,
        )
        .unwrap();
        let f = funding_payment(&page.data[0]).unwrap();
        assert_eq!((f.payout_usd, f.position_size), (-0.232965, 25.885));
    }

    #[test]
    fn rfc3339_parses_epoch_and_leap_years() {
        assert_eq!(rfc3339_to_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            rfc3339_to_ms("2024-02-29T00:00:00Z"),
            Some(1_709_164_800_000)
        );
        assert_eq!(
            rfc3339_to_ms("2024-02-29T00:00:00-05:30"),
            Some(1_709_184_600_000)
        );
        assert_eq!(rfc3339_to_ms("2024-02-29"), None);
    }
}
