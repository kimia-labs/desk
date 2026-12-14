//! Slice 20 (#81): holders, top traders, wallet trades.

use axum::Router;
use axum::extract::{Path, State};
use axum::routing::get;
use desk_model::{
    CountPoint, Holder, HolderDistribution, OrderSide, Result, TokenHolders, TopTrader,
    WalletTrade, WalletTradesPage,
};
use serde::Deserialize;

use super::{Cg, Q, Reply, cached, on, require};
use crate::coingecko::dto::{Doc, Num, Resource};
use crate::coingecko::limit::Class;
use crate::coingecko::pools::unix_secs;
use crate::coingecko::{CoinGecko, valid};

const NETWORK: &str = "solana";
/// CoinGecko's cap on Solana.
const TOP_HOLDERS: &str = "40";
const TOP_TRADERS: &str = "10";
const POOL_LABELS: [&str; 2] = ["lp", "pool"];

pub fn routes() -> Router<Cg> {
    Router::new()
        .route("/v1/cg/tokens/{mint}/holders", get(holders))
        .route("/v1/cg/tokens/{mint}/traders", get(traders))
        .route("/v1/cg/wallets/{address}/trades", get(wallet_trades))
}

#[derive(Deserialize)]
struct Info {
    holders: Option<HolderStats>,
}

#[derive(Deserialize)]
struct HolderStats {
    count: Option<u64>,
    distribution_percentage: Option<Distribution>,
}

#[derive(Deserialize)]
struct Distribution {
    top_10: Num,
    #[serde(rename = "11_20")]
    top_11_20: Num,
    #[serde(rename = "21_40")]
    top_21_40: Num,
    rest: Num,
}

#[derive(Deserialize)]
struct TopHolders {
    holders: Vec<RawHolder>,
}

#[derive(Deserialize)]
struct RawHolder {
    address: String,
    label: Option<String>,
    amount: Num,
    percentage: Num,
    value: Num,
}

#[derive(Deserialize)]
struct Chart {
    token_holders_list: Vec<(String, u64)>,
}

#[derive(Deserialize)]
struct Traders {
    traders: Vec<RawTrader>,
}

#[derive(Deserialize)]
struct RawTrader {
    address: String,
    realized_pnl_usd: Num,
    unrealized_pnl_usd: Num,
    token_balance: Num,
    average_buy_price_usd: Num,
    average_sell_price_usd: Num,
    total_buy_count: u64,
    total_sell_count: u64,
}

#[derive(Deserialize)]
struct TradesPage {
    data: Vec<Resource<RawTrade>>,
    #[serde(default)]
    meta: PageMeta,
}

#[derive(Default, Deserialize)]
struct PageMeta {
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct RawTrade {
    tx_hash: String,
    pool_address: String,
    pool_dex: String,
    kind: String,
    block_timestamp: String,
    from_token_address: String,
    to_token_address: String,
    from_token_amount: Num,
    to_token_amount: Num,
    volume_in_usd: Num,
    #[serde(default)]
    is_anomalous: bool,
}

#[derive(Deserialize)]
struct TradesQuery {
    cursor: Option<String>,
}

/// 3 credits: info (count, buckets), top holders, 7-day count chart. Only top holders is required.
async fn holders(State(cg): State<Cg>, Path(mint): Path<String>) -> Reply {
    let cg = on(&cg)?;
    require(valid::address(&mint), "mint")?;
    let fetch = async {
        let (info, top, chart) = tokio::join!(
            token::<Info>(cg, &mint, "info", &[]),
            token::<TopHolders>(cg, &mint, "top_holders", &[("holders", TOP_HOLDERS)]),
            token::<Chart>(cg, &mint, "holders_chart", &[("days", "7")]),
        );
        Ok(to_holders(info.ok(), top?, chart.ok()))
    };
    cached(cg, format!("holders:{mint}"), fetch).await
}

async fn traders(State(cg): State<Cg>, Path(mint): Path<String>) -> Reply {
    let cg = on(&cg)?;
    require(valid::address(&mint), "mint")?;
    let fetch = async {
        let query = [("traders", TOP_TRADERS), ("sort", "realized_pnl_usd_desc")];
        let t: Traders = token(cg, &mint, "top_traders", &query).await?;
        Ok(t.traders.into_iter().map(to_trader).collect::<Vec<_>>())
    };
    cached(cg, format!("traders:{mint}"), fetch).await
}

async fn wallet_trades(
    State(cg): State<Cg>,
    Path(address): Path<String>,
    q: Q<TradesQuery>,
) -> Reply {
    let cg = on(&cg)?;
    require(valid::address(&address), "wallet")?;
    let cursor = q?.0.cursor.unwrap_or_default();
    require(cursor.is_empty() || valid::cursor(&cursor), "cursor")?;
    let key = format!("wallet_trades:{address}:{cursor}");
    let fetch = async {
        let path = [
            "onchain", "networks", NETWORK, "wallets", &address, "trades",
        ];
        let query: Vec<_> = (!cursor.is_empty())
            .then(|| ("cursor", cursor.clone()))
            .into_iter()
            .collect();
        let page: TradesPage = cg.client.get(&path, &query, Class::Interactive).await?;
        Ok(to_page(page))
    };
    cached(cg, key, fetch).await
}

async fn token<T: serde::de::DeserializeOwned>(
    cg: &CoinGecko,
    mint: &str,
    what: &str,
    query: &[(&str, &str)],
) -> Result<T> {
    let path = ["onchain", "networks", NETWORK, "tokens", mint, what];
    let query: Vec<_> = query.iter().map(|&(k, v)| (k, v.to_owned())).collect();
    let doc: Doc<Resource<T>> = cg.client.get(&path, &query, Class::Interactive).await?;
    Ok(doc.data.attributes)
}

fn to_holders(info: Option<Info>, top: TopHolders, chart: Option<Chart>) -> TokenHolders {
    let stats = info.and_then(|i| i.holders);
    let distribution = stats
        .as_ref()
        .and_then(|s| s.distribution_percentage.as_ref())
        .and_then(|d| {
            Some(HolderDistribution {
                top10: d.top_10.0?,
                top11to20: d.top_11_20.0?,
                top21to40: d.top_21_40.0?,
                rest: d.rest.0?,
            })
        });
    let top = top
        .holders
        .into_iter()
        .map(|h| Holder {
            is_pool: is_pool(h.label.as_deref()).then_some(true),
            address: h.address,
            label: h.label,
            pct: h.percentage.0.unwrap_or(0.0),
            amount: h.amount.0.unwrap_or(0.0),
            usd: h.value.0,
        })
        .collect();
    let history = chart
        .map(|c| c.token_holders_list)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(at, count)| {
            Some(CountPoint {
                at: unix_secs(&at)?,
                count,
            })
        })
        .collect();
    TokenHolders {
        count: stats.and_then(|s| s.count),
        top,
        distribution,
        history,
    }
}

fn is_pool(label: Option<&str>) -> bool {
    label.is_some_and(|l| POOL_LABELS.contains(&l.to_ascii_lowercase().as_str()))
}

fn to_trader(t: RawTrader) -> TopTrader {
    TopTrader {
        address: t.address,
        label: None,
        realized_pnl_usd: t.realized_pnl_usd.0.unwrap_or(0.0),
        unrealized_pnl_usd: t.unrealized_pnl_usd.0.unwrap_or(0.0),
        balance: t.token_balance.0.unwrap_or(0.0),
        avg_buy_usd: t.average_buy_price_usd.0,
        avg_sell_usd: t.average_sell_price_usd.0,
        buys: u32::try_from(t.total_buy_count).unwrap_or(u32::MAX),
        sells: u32::try_from(t.total_sell_count).unwrap_or(u32::MAX),
    }
}

fn to_page(page: TradesPage) -> WalletTradesPage {
    let rows = page
        .data
        .into_iter()
        .filter_map(|r| {
            let t = r.attributes;
            let kind = match t.kind.as_str() {
                "buy" => OrderSide::Buy,
                "sell" => OrderSide::Sell,
                _ => return None,
            };
            Some(WalletTrade {
                at: unix_secs(&t.block_timestamp)?,
                tx: t.tx_hash,
                pool: t.pool_address,
                dex: t.pool_dex,
                kind,
                from_mint: t.from_token_address,
                to_mint: t.to_token_address,
                from_amount: t.from_token_amount.0.unwrap_or(0.0),
                to_amount: t.to_token_amount.0.unwrap_or(0.0),
                usd: t.volume_in_usd.0.unwrap_or(0.0),
                anomalous: t.is_anomalous,
            })
        })
        .collect();
    WalletTradesPage {
        rows,
        next: page.meta.next_cursor,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coingecko::dto::tests::fixture;
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::routes::tests::{get_json, serve};
    use crate::coingecko::tests::cg;

    const FARTCOIN: &str = "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump";
    const DEV: &str = "JANK38hnGWAQgwoZra9sTVyz1GB4GWSiXcMpUSqQRC1o";

    fn attrs<T: serde::de::DeserializeOwned>(name: &str) -> T {
        fixture::<Doc<Resource<T>>>(name).data.attributes
    }

    #[test]
    fn holders_mark_pools_and_map_buckets() {
        let h = to_holders(
            Some(attrs("token_fartcoin")),
            attrs("holders_fartcoin"),
            Some(attrs("holders_chart")),
        );
        assert_eq!(h.count, Some(187_920));
        assert_eq!(h.distribution.unwrap().top10, 31.0957);
        let lp = h.top.iter().find(|h| h.label.as_deref() == Some("LP"));
        assert_eq!(lp.unwrap().is_pool, Some(true));
        assert_eq!(h.top[0].is_pool, None);
        assert_eq!(h.history.len(), 4);
        assert!(h.history[0].at < h.history[3].at);
    }

    #[test]
    fn null_holder_count_stays_unknown() {
        let h = to_holders(
            Some(attrs("token_launchpad")),
            attrs("holders_launchpad"),
            None,
        );
        assert_eq!(h.count, None);
        assert!(h.history.is_empty());
    }

    #[test]
    fn traders_read_null_balance_as_zero() {
        let t: Vec<_> = attrs::<Traders>("top_traders")
            .traders
            .into_iter()
            .map(to_trader)
            .collect();
        assert_eq!(t.len(), 3);
        assert_eq!((t[0].balance, t[0].unrealized_pnl_usd), (0.0, 0.0));
        assert!(t[0].realized_pnl_usd > t[1].realized_pnl_usd);
        assert!(t[2].balance > 0.0);
    }

    #[test]
    fn wallet_trades_map_side_and_time() {
        let page = to_page(fixture("wallet_trades"));
        let t = &page.rows[0];
        assert_eq!((t.kind, t.dex.as_str()), (OrderSide::Buy, "meteora-dbc"));
        assert_eq!(t.at, unix_secs("2026-12-13T11:52:18Z").unwrap());
        assert_eq!(page.next, None);
    }

    #[tokio::test]
    async fn holders_route_survives_missing_chart() {
        let fake = Fake::start().await;
        let token = format!("/onchain/networks/solana/tokens/{FARTCOIN}");
        fake.reply(
            &format!("{token}/info"),
            [Upstream::fixture("token_fartcoin")],
        );
        fake.reply(
            &format!("{token}/top_holders"),
            [Upstream::fixture("holders_fartcoin")],
        );
        fake.reply(
            &format!("{token}/holders_chart"),
            [Upstream::status(404, serde_json::json!({}))],
        );
        let url = serve(Some(cg(&fake.url))).await;
        let (status, body) = get_json(&format!("{url}/v1/cg/tokens/{FARTCOIN}/holders")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["count"], 187_920);
        assert_eq!(body["history"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn wallet_trades_pass_cursor_and_reject_bad_ones() {
        let fake = Fake::start().await;
        let path = format!("/onchain/networks/solana/wallets/{DEV}/trades");
        fake.reply(&path, [Upstream::fixture("wallet_trades")]);
        let url = serve(Some(cg(&fake.url))).await;
        let (status, body) =
            get_json(&format!("{url}/v1/cg/wallets/{DEV}/trades?cursor=abc_1")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["rows"][0]["kind"], "buy");
        assert!(fake.uris().iter().any(|u| u.contains("cursor=abc_1")));
        let (status, _) =
            get_json(&format!("{url}/v1/cg/wallets/{DEV}/trades?cursor=..%2Fkey")).await;
        assert_eq!(status, 400);
        assert_eq!(fake.hits(&path), 1);
    }
}
