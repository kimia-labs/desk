//! Slice 8 (#77): perp funding per exchange, normalized to APR, and its recorded history.

use std::sync::Arc;
use std::time::Duration;

use desk_model::{DerivSnapshot, DerivTicker, Error, IntervalSource, Result};
use futures_util::future::join_all;
use serde::Deserialize;
use sqlx::PgPool;
use tokio::time::MissedTickBehavior;

use super::CoinGecko;
use super::dto::de_f64_str;
use super::limit::Class;
use crate::cache::Old;
use crate::history::{History, now_secs};

/// One call per exchange (7 by default) per `TTL`: ~3.1 credits/min, the "Derivatives" line.
pub(super) const TTL: Duration = Duration::from_secs(135);
/// Longer than `TTL` so each recorder tick reads a fresh snapshot.
const RECORD_EVERY: Duration = Duration::from_secs(150);
const HOURS_PER_YEAR: f64 = 8760.0;
/// shortcut: history rows past this are dropped; page by `from` if a window outgrows it.
const MAX_ROWS: i64 = 5_000;

/// CoinGecko rate × unit = fraction per interval. CoinGecko sends percent (calibrated below).
const UNITS: &[(&str, f64)] = &[
    ("pacifica", 0.01),
    ("phoenix", 0.01),
    ("hyperliquid", 0.01),
    ("binance_futures", 0.01),
    ("bybit", 0.01),
    ("okex_swap", 0.01),
];
const HOURLY: &[&str] = &["pacifica", "phoenix", "hyperliquid"];
/// Mixed per-symbol intervals; 8 h unless verified.
const MIXED: &[&str] = &["binance_futures", "bybit", "okex_swap"];
/// shortcut: hand-kept (venue funding-info, 2026-12-14); fetch per-symbol intervals if alerts need these venues.
const VERIFIED_8H: &[(&str, &str)] = &[
    ("binance_futures", "BTCUSDT"),
    ("binance_futures", "ETHUSDT"),
    ("binance_futures", "SOLUSDT"),
    ("bybit", "BTCUSDT"),
    ("bybit", "ETHUSDT"),
    ("bybit", "SOLUSDT"),
    ("okex_swap", "BTC-USDT-SWAP"),
    ("okex_swap", "ETH-USDT-SWAP"),
    ("okex_swap", "SOL-USDT-SWAP"),
];

/// `/derivatives/exchanges/{id}?include_tickers=unexpired`: every ticker in one reply, no paging.
#[derive(Debug, Deserialize)]
struct Exchange {
    #[serde(default)]
    tickers: Vec<RawTicker>,
}

#[derive(Debug, Deserialize)]
struct RawTicker {
    symbol: String,
    contract_type: String,
    coin_id: Option<String>,
    rwa_id: Option<String>,
    #[serde(default, deserialize_with = "de_f64_str")]
    last: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    index: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    index_basis_percentage: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    funding_rate: Option<f64>,
    #[serde(default, deserialize_with = "de_f64_str")]
    open_interest_usd: Option<f64>,
    #[serde(default)]
    converted_volume: Volume,
    last_traded: Option<i64>,
}

#[derive(Debug, Default, Deserialize)]
struct Volume {
    #[serde(default, deserialize_with = "de_f64_str")]
    usd: Option<f64>,
}

fn interval(exchange: &str, symbol: &str) -> Option<(f64, IntervalSource)> {
    if HOURLY.contains(&exchange) || VERIFIED_8H.contains(&(exchange, symbol)) {
        let hours = if HOURLY.contains(&exchange) { 1.0 } else { 8.0 };
        return Some((hours, IntervalSource::Table));
    }
    MIXED
        .contains(&exchange)
        .then_some((8.0, IntervalSource::Assumed))
}

/// Perpetuals only. Positive = longs pay. Unknown exchanges keep price but no funding.
fn normalize(exchange: &str, t: RawTicker) -> Option<DerivTicker> {
    if t.contract_type != "perpetual" {
        return None;
    }
    let unit = UNITS.iter().find(|(x, _)| *x == exchange).map(|u| u.1);
    let interval = unit.and(interval(exchange, &t.symbol));
    let funding_rate = unit.zip(t.funding_rate).map(|(u, r)| r * u);
    Some(DerivTicker {
        exchange: exchange.to_owned(),
        coin_id: t.coin_id,
        rwa_id: t.rwa_id,
        price: t.last?,
        index_price: t.index,
        basis_cg: t.index_basis_percentage,
        funding_apr: funding_rate
            .zip(interval)
            .map(|(r, (hours, _))| r * HOURS_PER_YEAR / hours),
        interval_hours: interval.map(|i| i.0),
        interval_source: interval.map(|i| i.1),
        funding_rate,
        open_interest_usd: t.open_interest_usd,
        volume24h_usd: t.converted_volume.usd,
        last_traded_at: t.last_traded,
        symbol: t.symbol,
    })
}

/// Every configured exchange's perps, shared for `TTL`. One exchange failing drops only its rows.
pub async fn tickers(cg: &CoinGecko) -> Result<(Vec<DerivTicker>, Option<Old>)> {
    cg.deriv.get_or_old((), || fetch(cg)).await
}

async fn fetch(cg: &CoinGecko) -> Result<Vec<DerivTicker>> {
    let query = &[("include_tickers", "unexpired".to_owned())];
    let pages = join_all(cg.funding_exchanges.iter().map(|x| async move {
        let path = ["derivatives", "exchanges", x.as_str()];
        (
            x,
            cg.client.get::<Exchange>(&path, query, Class::System).await,
        )
    }))
    .await;
    let mut out = vec![];
    let mut failed = None;
    for (exchange, page) in pages {
        match page {
            Ok(page) => out.extend(
                page.tickers
                    .into_iter()
                    .filter_map(|t| normalize(exchange, t)),
            ),
            Err(e) => {
                tracing::warn!(%exchange, error = %e, "derivatives exchange failed");
                failed = Some(e);
            }
        }
    }
    match failed {
        Some(e) if out.is_empty() => Err(e),
        _ => Ok(out),
    }
}

/// Snapshots every `RECORD_EVERY` while history is on.
pub async fn record(cg: Arc<CoinGecko>, history: Arc<History>) {
    let Some(db) = history.pool() else { return };
    let mut tick = tokio::time::interval(RECORD_EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let stored = match tickers(&cg).await {
            // an old answer is not a new snapshot
            Ok((_, Some(_))) => continue,
            Ok((rows, None)) => deriv_tick(db, now_secs(), &rows).await.map_err(db_error),
            Err(e) => Err(e),
        };
        if let Err(e) = stored {
            tracing::warn!(error = %e, "derivatives snapshot not recorded");
        }
    }
}

async fn deriv_tick(db: &PgPool, at: i64, rows: &[DerivTicker]) -> sqlx::Result<()> {
    let col = |f: fn(&DerivTicker) -> Option<f64>| rows.iter().map(f).collect::<Vec<_>>();
    sqlx::query(
        "INSERT INTO cg_deriv_snap \
         (at, exchange, symbol, funding_rate, funding_apr, open_interest_usd, basis_cg, index_price, price) \
         SELECT $1, * FROM UNNEST($2::text[], $3::text[], $4::float8[], $5::float8[], $6::float8[], \
                                  $7::float8[], $8::float8[], $9::float8[]) \
         ON CONFLICT DO NOTHING",
    )
    .bind(at)
    .bind(rows.iter().map(|r| r.exchange.clone()).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.symbol.clone()).collect::<Vec<_>>())
    .bind(col(|r| r.funding_rate))
    .bind(col(|r| r.funding_apr))
    .bind(col(|r| r.open_interest_usd))
    .bind(col(|r| r.basis_cg))
    .bind(col(|r| r.index_price))
    .bind(col(|r| Some(r.price)))
    .execute(db)
    .await?;
    Ok(())
}

type SnapRow = (
    i64,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
    Option<f64>,
);

/// Recorded snapshots of one contract in `[from, to]`, oldest first.
pub async fn history(
    db: &PgPool,
    exchange: &str,
    symbol: &str,
    from: i64,
    to: i64,
) -> sqlx::Result<Vec<DerivSnapshot>> {
    let rows: Vec<SnapRow> = sqlx::query_as(
        "SELECT at, funding_rate, funding_apr, open_interest_usd, basis_cg, index_price, price \
         FROM cg_deriv_snap WHERE exchange = $1 AND symbol = $2 AND at BETWEEN $3 AND $4 \
         ORDER BY at LIMIT $5",
    )
    .bind(exchange)
    .bind(symbol)
    .bind(from)
    .bind(to)
    .bind(MAX_ROWS)
    .fetch_all(db)
    .await?;
    let snap =
        |(at, funding_rate, funding_apr, open_interest_usd, basis_cg, index_price, price)| {
            DerivSnapshot {
                at,
                exchange: exchange.to_owned(),
                symbol: symbol.to_owned(),
                funding_rate,
                funding_apr,
                open_interest_usd,
                basis_cg,
                index_price,
                price,
            }
        };
    Ok(rows.into_iter().map(snap).collect())
}

fn db_error(e: sqlx::Error) -> Error {
    Error::Other(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coingecko::dto::tests::fixture;
    use crate::coingecko::fake::{Fake, Reply};
    use crate::coingecko::tests::cg;

    fn raw(symbol: &str, rate: f64) -> RawTicker {
        serde_json::from_value(serde_json::json!({
            "symbol": symbol, "contract_type": "perpetual", "last": "180.5",
            "funding_rate": rate, "converted_volume": { "usd": "1000.5" }
        }))
        .unwrap()
    }

    #[test]
    fn hourly_venue_apr_from_percent() {
        let t = normalize("pacifica", raw("SOL-PERP_USDC", 0.00125)).unwrap();
        assert_eq!(t.price, 180.5, "string price parsed");
        assert_eq!(t.volume24h_usd, Some(1000.5));
        assert!((t.funding_rate.unwrap() - 0.0000125).abs() < 1e-12);
        assert!((t.funding_apr.unwrap() - 0.1095).abs() < 1e-9);
        assert_eq!(t.interval_source, Some(IntervalSource::Table));
    }

    #[test]
    fn mixed_venue_assumes_8h_unless_verified() {
        let verified = normalize("binance_futures", raw("SOLUSDT", 0.01)).unwrap();
        let assumed = normalize("binance_futures", raw("WIFUSDT", 0.01)).unwrap();
        assert_eq!(verified.interval_source, Some(IntervalSource::Table));
        assert_eq!(assumed.interval_source, Some(IntervalSource::Assumed));
        assert_eq!(assumed.interval_hours, Some(8.0));
        assert!((assumed.funding_apr.unwrap() - 0.1095).abs() < 1e-9);
    }

    #[test]
    fn unknown_exchange_has_no_funding() {
        let t = normalize("gmx-perpetuals-v2-solana", raw("SOL/USD", 0.01)).unwrap();
        assert_eq!(
            (t.funding_rate, t.funding_apr, t.interval_source),
            (None, None, None)
        );
    }

    #[test]
    fn negative_rate_means_shorts_pay() {
        let t = normalize("hyperliquid", raw("SOL-USD", -0.002)).unwrap();
        assert!(t.funding_apr.unwrap() < 0.0);
    }

    #[test]
    fn fixture_keeps_only_perps() {
        let page: Exchange = fixture("deriv_exchange");
        let rows: Vec<_> = page
            .tickers
            .into_iter()
            .filter_map(|t| normalize("pacifica", t))
            .collect();
        assert_eq!(rows.len(), 3);
        let sol = rows.iter().find(|r| r.symbol == "SOL-PERP_USDC").unwrap();
        assert_eq!(sol.coin_id.as_deref(), Some("solana"));
        assert!(sol.index_price.is_some() && sol.open_interest_usd.is_some());
    }

    #[tokio::test]
    async fn one_failing_exchange_drops_only_its_rows() {
        let fake = Fake::start().await;
        fake.reply(
            "/derivatives/exchanges/pacifica",
            [Reply::fixture("deriv_exchange")],
        );
        fake.reply("/derivatives/exchanges/bybit", [Reply::error_code(500, 0)]);
        let mut cg = cg(&fake.url);
        Arc::get_mut(&mut cg).unwrap().funding_exchanges = vec!["pacifica".into(), "bybit".into()];
        assert_eq!(tickers(&cg).await.unwrap().0.len(), 3);
        assert_eq!(tickers(&cg).await.unwrap().0.len(), 3);
        assert_eq!(fake.hits("/derivatives/exchanges/pacifica"), 1, "shared");
    }

    /// Venue funding as hourly or 8 h fractions, by CoinGecko symbol base.
    async fn venue_rates(exchange: &str, http: &reqwest::Client) -> Option<Vec<(String, f64)>> {
        use serde_json::Value;
        let get = |url: String| async move {
            http.get(url).send().await.ok()?.json::<Value>().await.ok()
        };
        let num = |v: &Value| v.as_str().and_then(|s| s.parse().ok()).or(v.as_f64());
        let rows = match exchange {
            "hyperliquid" => {
                let body = http
                    .post("https://api.hyperliquid.xyz/info")
                    .json(&serde_json::json!({ "type": "metaAndAssetCtxs" }))
                    .send()
                    .await
                    .ok()?
                    .json::<Value>()
                    .await
                    .ok()?;
                let names = body[0]["universe"].as_array()?;
                let ctxs = body[1].as_array()?;
                names
                    .iter()
                    .zip(ctxs)
                    .filter_map(|(u, c)| {
                        Some((u["name"].as_str()?.to_owned(), num(&c["funding"])?))
                    })
                    .collect()
            }
            "pacifica" => get("https://api.pacifica.fi/api/v1/info/prices".into()).await?["data"]
                .as_array()?
                .iter()
                .filter_map(|r| Some((r["symbol"].as_str()?.to_owned(), num(&r["funding"])?)))
                .collect(),
            "binance_futures" => get("https://fapi.binance.com/fapi/v1/premiumIndex".into())
                .await?
                .as_array()?
                .iter()
                .filter_map(|r| {
                    let base = r["symbol"].as_str()?.strip_suffix("USDT")?;
                    Some((base.to_owned(), num(&r["lastFundingRate"])?))
                })
                .collect(),
            "bybit" => get("https://api.bybit.com/v5/market/tickers?category=linear".into())
                .await?["result"]["list"]
                .as_array()?
                .iter()
                .filter_map(|r| {
                    let base = r["symbol"].as_str()?.strip_suffix("USDT")?;
                    Some((base.to_owned(), num(&r["fundingRate"])?))
                })
                .collect(),
            "okex_swap" => {
                let mut out = vec![];
                for coin in [
                    "BTC", "ETH", "SOL", "XRP", "DOGE", "ADA", "LINK", "AVAX", "SUI", "LTC", "DOT",
                    "BCH",
                ] {
                    let url = format!(
                        "https://www.okx.com/api/v5/public/funding-rate?instId={coin}-USDT-SWAP"
                    );
                    if let Some(rate) = get(url)
                        .await
                        .and_then(|b| num(&b["data"][0]["fundingRate"]))
                    {
                        out.push((coin.to_owned(), rate));
                    }
                }
                out
            }
            "phoenix" => {
                let mut out = vec![];
                let to = now_secs() * 1000;
                for coin in [
                    "BTC", "ETH", "SOL", "HYPE", "XRP", "DOGE", "SUI", "BNB", "LINK", "AVAX",
                    "ZEC", "FARTCOIN",
                ] {
                    let url = format!(
                        "https://perp-api.phoenix.trade/v1/funding/{coin}/rates?startTime={}&endTime={to}&limit=10000",
                        to - 3 * 3_600_000
                    );
                    let last = get(url).await.and_then(|b| {
                        let rates = b["rates"].as_array()?.clone();
                        num(&rates.last()?["fundingRatePercentage"])
                    });
                    // phoenix reports percent; back to a fraction like the others
                    if let Some(pct) = last {
                        out.push((coin.to_owned(), pct / 100.0));
                    }
                }
                out
            }
            _ => return None,
        };
        Some(rows)
    }

    /// CoinGecko rate / (venue rate ÷ unit): median within 10% of 1 over ≥ 10 coins; unreachable venues skip.
    #[tokio::test]
    #[ignore = "live: needs CG_API_KEY and venue APIs"]
    async fn calibrate_units() {
        let cfg = crate::config::Config::from_env().unwrap();
        let cg = CoinGecko::from_config(&cfg).expect("CG_API_KEY");
        let http = reqwest::Client::new();
        for &(exchange, unit) in UNITS {
            let Some(venue) = venue_rates(exchange, &http).await else {
                eprintln!("{exchange}: venue unreachable, unit unverified");
                continue;
            };
            let query = [("include_tickers", "unexpired".to_owned())];
            let page: Exchange = cg
                .client
                .get(
                    &["derivatives", "exchanges", exchange],
                    &query,
                    Class::Interactive,
                )
                .await
                .unwrap();
            let base = |s: &str| {
                s.split(['-', '/', '_'])
                    .next()
                    .unwrap()
                    .trim_end_matches("USDT")
                    .to_uppercase()
            };
            let mut ratios: Vec<f64> = page
                .tickers
                .iter()
                .filter(|t| t.contract_type == "perpetual")
                .filter_map(|t| {
                    let cg_rate = t.funding_rate?;
                    let (_, v) = venue
                        .iter()
                        .find(|(b, _)| b.eq_ignore_ascii_case(&base(&t.symbol)))?;
                    // CoinGecko rounds to 3 decimals, so compare with the venue rate rounded alike
                    let expected = (v / unit * 1000.0).round() / 1000.0;
                    (v.abs() >= 1e-6 && expected != 0.0).then(|| cg_rate / expected)
                })
                .collect();
            assert!(
                ratios.len() >= 10,
                "{exchange}: only {} coins",
                ratios.len()
            );
            ratios.sort_by(f64::total_cmp);
            let median = ratios[ratios.len() / 2];
            eprintln!("{exchange}: median {median:.1} over {}", ratios.len());
            assert!((median - 1.0).abs() <= 0.1, "{exchange}: median {median}");
        }
    }

    #[tokio::test]
    #[ignore = "needs DATABASE_URL"]
    async fn history_reads_recorded_snapshots() {
        let url = std::env::var("DATABASE_URL").unwrap();
        let history = History::connect(Some(&url)).await.unwrap();
        let db = history.pool().unwrap();
        let symbol = format!("TEST-{}", now_secs());
        let row = normalize("pacifica", raw(&symbol, 0.00125)).unwrap();
        for at in [100, 200, 300] {
            deriv_tick(db, at, std::slice::from_ref(&row))
                .await
                .unwrap();
        }
        deriv_tick(db, 200, std::slice::from_ref(&row))
            .await
            .unwrap();
        let got = super::history(db, "pacifica", &symbol, 150, 300)
            .await
            .unwrap();
        assert_eq!(got.iter().map(|s| s.at).collect::<Vec<_>>(), [200, 300]);
        assert_eq!(got[0].funding_apr, row.funding_apr);
        assert_eq!(got[0].price, Some(180.5));
    }
}
