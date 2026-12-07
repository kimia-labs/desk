//! REST client (rate-limited) and parsers: Phoenix JSON -> desk model.
//!
//! Anonymous budget is ~2–4 req/s per IP with a small burst; 429 carries `retry-after` (s).
//! REST is for bootstrap and slow reconcile only; live data comes over WS.

use std::collections::HashMap;
use std::time::Duration;

use desk_model::{
    Book, Candle, Error, Level, Market, MarketKind, OpenOrder, OrderSide, OrderStatus, Position,
    Result, Side, VenueAccount, VenueId, VenueStatus,
};
use rust_decimal::prelude::ToPrimitive;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::units::Units;

const MAX_429_RETRIES: u32 = 2;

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

    /// Reserve the next send slot and wait for it.
    async fn throttle(&self) {
        let slot = {
            let mut next = self.next.lock().await;
            let slot = (*next).max(Instant::now());
            *next = slot + self.interval;
            slot
        };
        tokio::time::sleep_until(slot).await;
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
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeverageTier {
    pub max_leverage: f64,
}

impl ApiMarket {
    pub fn units(&self) -> Units {
        Units {
            tick_size: self.tick_size,
            base_lots_decimals: self.base_lots_decimals,
        }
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

/// Snap float-noisy prices to the tick grid; sizes are base units.
pub fn book_to_model(bids: &[(f64, f64)], asks: &[(f64, f64)], u: &Units, now_ms: i64) -> Book {
    let tick = u.tick_usd().to_f64().unwrap_or(0.0);
    let lv = |side: &[(f64, f64)]| {
        side.iter()
            .filter(|(_, s)| *s > 0.0)
            .map(|&(p, s)| Level {
                price: u.f64_to_ticks(p).map_or(p, |t| t as f64 * tick),
                size: s,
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

/// (max high, min low); None if no candles.
pub fn high_low(c: &[Candle]) -> Option<(f64, f64)> {
    c.iter().fold(None, |acc, c| {
        let (h, l) = acc.unwrap_or((c.high, c.low));
        Some((h.max(c.high), l.min(c.low)))
    })
}

pub const TIMEFRAMES: [&str; 7] = ["1m", "5m", "15m", "30m", "1h", "4h", "1d"];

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
        if sub.subaccount_index == 0 {
            open_orders.extend(sub_open_orders(sub, units));
        }
        collateral += int(&sub.collateral)? as f64 / 1e6;
        if let Some(m) = &sub.margin {
            equity += m.portfolio_value.f();
            upnl += m.unrealized_pnl.f();
            used += m.initial_margin.f();
            avail += (m.effective_collateral.f() - m.initial_margin.f()).max(0.0);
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
            positions.push(Position {
                venue: VenueId::Phoenix,
                kind: MarketKind::Perp,
                symbol: p.symbol.clone(),
                side: if lots > 0 { Side::Long } else { Side::Short },
                size,
                entry: p.entry_price_usd.parse().unwrap_or(0.0),
                mark,
                u_pnl,
                margin,
                liq_px,
                equity_usd: margin + u_pnl,
                claimable: None,
                position_pubkey: None,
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
    })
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
                venue_order_id: format!("{ticks}:{seq}"),
                client_id: None,
                created_at: None,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(m.bids[1].price, 6105.0 * 0.01);
        assert_eq!(m.asks[0].size, 144.13);
    }

    #[test]
    fn candle_rest_ms_to_s() {
        let c: Vec<ApiCandle> = serde_json::from_str(r#"[{"time":1796644800000,"low":61.4,"high":62.29,"open":62.22,"close":61.48,"markOpen":62.23,"volume":3943.06,"tradeCount":181}]"#).unwrap();
        let m = c[0].to_model(1000);
        assert_eq!(m.time, 1796644800);
        assert_eq!(m.volume, 3943.06);
        assert!(check_interval("4h").is_ok() && check_interval("2h").is_err());
        let mut two = [m.clone(), m];
        (two[1].high, two[1].low) = (63.0, 61.5);
        assert_eq!(high_low(&two), Some((63.0, 61.4)));
        assert_eq!(high_low(&[]), None);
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
        assert_eq!(a.open_orders.len(), 1);
        assert_eq!(
            (o.side, o.price, o.size),
            (OrderSide::Buy, Some(60.0), 0.05)
        );
        assert_eq!(
            (o.status, o.venue_order_id.as_str()),
            (OrderStatus::Open, "6000:42")
        );
    }
}
