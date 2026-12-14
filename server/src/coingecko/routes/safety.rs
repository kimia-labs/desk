//! Slice 19 (#68): token safety. 4 credits per check: info, pools, top holders, dev trades.

use std::collections::HashSet;

use axum::Router;
use axum::extract::{Path, State};
use axum::routing::get;
use desk_model::{Flag, PoolInfo, Result, TokenSafety, Top10Basis};
use serde::Deserialize;

use super::{Cg, Reply, cached, on, require};
use crate::coingecko::dto::{Doc, LaunchpadDetails, Num, Resource};
use crate::coingecko::limit::Class;
use crate::coingecko::{CoinGecko, pools, valid};

const NETWORK: &str = "solana";
/// CoinGecko's cap on Solana.
const TOP_HOLDERS: &str = "40";
/// Holder labels for pool, exchange and program accounts; wallets are null or "Wallet N".
const NOT_HOLDERS: [&str; 4] = ["lp", "pool", "cex", "program"];
const DEV_TRADES_PER_PAGE: &str = "300";
/// Wallet trades without `from`/`to` cover this window only.
const DEV_TRADES_WINDOW_SECS: i64 = 7 * 86_400;

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/tokens/{mint}/safety", get(safety))
}

#[derive(Deserialize)]
struct Info {
    mint_authority: Option<String>,
    freeze_authority: Option<String>,
    is_honeypot: Option<String>,
    is_nsfw: Option<bool>,
    developer_address: Option<String>,
    developer_holding_percentage: Option<Num>,
    gt_score: Option<f64>,
    holders: Option<HolderStats>,
    launchpad_details: Option<LaunchpadDetails>,
}

#[derive(Deserialize)]
struct HolderStats {
    count: Option<u64>,
    distribution_percentage: Option<Distribution>,
}

#[derive(Deserialize)]
struct Distribution {
    top_10: Num,
}

#[derive(Deserialize)]
struct TopHolders {
    holders: Vec<Holder>,
}

#[derive(Deserialize)]
struct Holder {
    address: String,
    label: Option<String>,
    percentage: Num,
}

#[derive(Deserialize)]
struct TradesPage {
    data: Vec<Resource<Trade>>,
    #[serde(default)]
    meta: PageMeta,
}

#[derive(Default, Deserialize)]
struct PageMeta {
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct Trade {
    from_token_address: String,
}

async fn safety(State(cg): State<Cg>, Path(mint): Path<String>) -> Reply {
    let cg = on(&cg)?;
    require(valid::address(&mint), "mint")?;
    let fetch = async {
        let (info, pools, holders) = tokio::join!(
            info(cg, &mint),
            pools::token_pools(&cg.client, &mint, Class::Interactive),
            top_holders(cg, &mint)
        );
        let (info, pools) = (info?, pools?);
        let now = chrono::Utc::now().timestamp();
        let age = token_age(&pools, now);
        let dev = info
            .developer_address
            .as_deref()
            .filter(|a| valid::address(a));
        let dev_sold = match dev {
            Some(dev) => sold(dev_trades(cg, dev, &mint).await.ok().as_ref(), &mint, age),
            None => Flag::Unknown,
        };
        Ok(derive(
            mint.clone(),
            info,
            &pools,
            holders.ok(),
            dev_sold,
            now,
        ))
    };
    cached(cg, format!("safety:{mint}"), fetch).await
}

async fn info(cg: &CoinGecko, mint: &str) -> Result<Info> {
    let path = ["onchain", "networks", NETWORK, "tokens", mint, "info"];
    let doc: Doc<Resource<Info>> = cg.client.get(&path, &[], Class::Interactive).await?;
    Ok(doc.data.attributes)
}

async fn top_holders(cg: &CoinGecko, mint: &str) -> Result<Vec<Holder>> {
    let path = [
        "onchain",
        "networks",
        NETWORK,
        "tokens",
        mint,
        "top_holders",
    ];
    let query = [("holders", TOP_HOLDERS.to_owned())];
    let doc: Doc<Resource<TopHolders>> = cg.client.get(&path, &query, Class::Interactive).await?;
    Ok(doc.data.attributes.holders)
}

async fn dev_trades(cg: &CoinGecko, dev: &str, mint: &str) -> Result<TradesPage> {
    let path = ["onchain", "networks", NETWORK, "wallets", dev, "trades"];
    let query = [
        ("token", mint.to_owned()),
        ("per_page", DEV_TRADES_PER_PAGE.to_owned()),
    ];
    cg.client.get(&path, &query, Class::Interactive).await
}

fn derive(
    mint: String,
    info: Info,
    pools: &[PoolInfo],
    holders: Option<Vec<Holder>>,
    dev_sold: Flag,
    now: i64,
) -> TokenSafety {
    let (top10_pct, top10_basis) = top10(holders.as_deref(), &info, pools);
    let stats = info.holders.as_ref();
    TokenSafety {
        mint,
        mint_authority: flag(info.mint_authority.as_deref()),
        freeze_authority: flag(info.freeze_authority.as_deref()),
        honeypot: flag(info.is_honeypot.as_deref()),
        is_nsfw: info.is_nsfw,
        dev_holding_pct: info.developer_holding_percentage.and_then(|n| n.0),
        dev_address: info.developer_address,
        dev_sold,
        holders: stats.and_then(|h| h.count),
        top10_pct,
        top10_basis,
        gt_score: info.gt_score,
        token_age_secs: token_age(pools, now),
        liquidity_usd: pools::primary(pools).and_then(|p| p.reserve_usd),
        checked_at: now,
    }
}

/// Top 10 without pool, curve, CEX and program accounts; CoinGecko's own top 10 (pools in) if the list is missing.
fn top10(holders: Option<&[Holder]>, info: &Info, pools: &[PoolInfo]) -> (Option<f64>, Top10Basis) {
    if let Some(holders) = holders.filter(|h| !h.is_empty()) {
        let mut skip: HashSet<&str> = pools.iter().map(|p| p.address.as_str()).collect();
        let migrated = info.launchpad_details.as_ref();
        skip.extend(migrated.and_then(|d| d.migrated_destination_pool_address.as_deref()));
        let pct = holders
            .iter()
            .filter(|h| !skip.contains(h.address.as_str()) && !not_holder(h.label.as_deref()))
            .take(10)
            .filter_map(|h| h.percentage.0)
            .sum();
        return (Some(pct), Top10Basis::ExPools);
    }
    let incl = info
        .holders
        .as_ref()
        .and_then(|h| h.distribution_percentage.as_ref())
        .and_then(|d| d.top_10.0);
    match incl {
        Some(pct) => (Some(pct), Top10Basis::InclPools),
        None => (None, Top10Basis::Unknown),
    }
}

fn not_holder(label: Option<&str>) -> bool {
    label.is_some_and(|l| NOT_HOLDERS.contains(&l.to_ascii_lowercase().as_str()))
}

/// From the earliest pool (a launchpad curve is one), not the primary.
fn token_age(pools: &[PoolInfo], now: i64) -> Option<i64> {
    pools
        .iter()
        .filter_map(|p| p.created_at)
        .min()
        .map(|t| now - t)
}

fn sold(page: Option<&TradesPage>, mint: &str, age: Option<i64>) -> Flag {
    let Some(page) = page else {
        return Flag::Unknown;
    };
    if page
        .data
        .iter()
        .any(|t| t.attributes.from_token_address == mint)
    {
        return Flag::Yes;
    }
    let whole_life =
        page.meta.next_cursor.is_none() && age.is_some_and(|a| a < DEV_TRADES_WINDOW_SECS);
    if whole_life { Flag::No } else { Flag::Unknown }
}

fn flag(value: Option<&str>) -> Flag {
    match value {
        Some("yes") => Flag::Yes,
        Some("no") => Flag::No,
        _ => Flag::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coingecko::dto::tests::fixture;
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::pools::{infos, unix_secs};
    use crate::coingecko::routes::tests::{get_json, serve};
    use crate::coingecko::tests::cg;

    const PUMP: &str = "AD8sFenqXx2uH7bDTs2QVVJLxo2h83Pm3YsdX11vpump";
    const GRADUATED: &str = "F7Gk2MmYS7StQn5EwQURcJCAA5t51TsEPKDPoRkkApAy";
    const NOW: i64 = 1_765_800_000;

    fn info(name: &str) -> Info {
        fixture::<Doc<Resource<Info>>>(name).data.attributes
    }

    fn holders(name: &str) -> Vec<Holder> {
        fixture::<Doc<Resource<TopHolders>>>(name)
            .data
            .attributes
            .holders
    }

    fn check(token: &str, pools: &str, top: Option<&str>) -> TokenSafety {
        let mint = token.to_owned();
        let pools = infos(fixture(pools));
        derive(
            mint,
            info(token),
            &pools,
            top.map(holders),
            Flag::Unknown,
            NOW,
        )
    }

    #[test]
    fn fartcoin_drops_lp_from_top10() {
        let s = check("token_fartcoin", "token_pools", Some("holders_fartcoin"));
        assert_eq!(s.top10_basis, Top10Basis::ExPools);
        assert!((s.top10_pct.unwrap() - 30.3468).abs() < 1e-6);
        assert_eq!((s.mint_authority, s.freeze_authority), (Flag::No, Flag::No));
        assert_eq!(s.honeypot, Flag::Unknown);
        assert_eq!(s.holders, Some(187_920));
        assert_eq!(s.dev_holding_pct, Some(0.0));
    }

    #[test]
    fn fresh_pump_excludes_curve_and_keeps_null_holders() {
        let s = check(
            "token_launchpad",
            "pools_launchpad",
            Some("holders_launchpad"),
        );
        assert_eq!(
            (s.top10_pct, s.top10_basis),
            (Some(0.0), Top10Basis::ExPools)
        );
        assert_eq!(s.holders, None);
        let curve_created = unix_secs("2026-12-09T13:32:48Z").unwrap();
        assert_eq!(s.token_age_secs, Some(NOW - curve_created));
    }

    #[test]
    fn curve_excluded_by_address_without_label() {
        let mut top = holders("holders_launchpad");
        top[0].label = None;
        let pools = infos(fixture("pools_launchpad"));
        let (pct, _) = top10(Some(&top), &info("token_launchpad"), &pools);
        assert_eq!(pct, Some(0.0));
    }

    #[test]
    fn graduated_age_from_earliest_pool() {
        let s = check(
            "token_graduated",
            "pools_graduated",
            Some("holders_graduated"),
        );
        let earliest = unix_secs("2026-12-13T11:52:18Z").unwrap();
        assert_eq!(s.token_age_secs, Some(NOW - earliest));
        assert_eq!(s.dev_holding_pct, Some(10.39));
        assert_eq!(s.top10_basis, Top10Basis::ExPools);
    }

    #[test]
    fn missing_holders_fall_back_to_incl_pools_or_unknown() {
        let s = check("token_fartcoin", "token_pools", None);
        assert_eq!(
            (s.top10_pct, s.top10_basis),
            (Some(31.0957), Top10Basis::InclPools)
        );
        let s = check("token_launchpad", "pools_launchpad", None);
        assert_eq!((s.top10_pct, s.top10_basis), (None, Top10Basis::Unknown));
    }

    #[test]
    fn dev_sold_needs_a_sell_or_the_whole_life_in_window() {
        let page = |from: &str, next: Option<&str>| -> TradesPage {
            serde_json::from_value(serde_json::json!({
                "data": [{ "id": "t", "attributes": { "from_token_address": from } }],
                "meta": { "next_cursor": next }
            }))
            .unwrap()
        };
        let day = Some(86_400);
        assert_eq!(sold(Some(&page(PUMP, None)), PUMP, None), Flag::Yes);
        let buy = page("So11111111111111111111111111111111111111112", None);
        assert_eq!(sold(Some(&buy), PUMP, day), Flag::No);
        assert_eq!(sold(Some(&buy), PUMP, Some(30 * 86_400)), Flag::Unknown);
        let more = page("So11111111111111111111111111111111111111112", Some("next"));
        assert_eq!(sold(Some(&more), PUMP, day), Flag::Unknown);
        assert_eq!(sold(None, PUMP, day), Flag::Unknown);
    }

    #[tokio::test]
    async fn route_falls_back_when_top_holders_fails() {
        let fake = Fake::start().await;
        let token = format!("/onchain/networks/solana/tokens/{GRADUATED}");
        fake.reply(
            &format!("{token}/info"),
            [Upstream::fixture("token_graduated")],
        );
        fake.reply(
            &format!("{token}/pools"),
            [Upstream::fixture("pools_graduated")],
        );
        fake.reply(
            &format!("{token}/top_holders"),
            [Upstream::status(404, serde_json::json!({}))],
        );
        let dev =
            "/onchain/networks/solana/wallets/JANK38hnGWAQgwoZra9sTVyz1GB4GWSiXcMpUSqQRC1o/trades";
        fake.reply(dev, [Upstream::fixture("wallet_trades")]);
        let url = serve(Some(cg(&fake.url))).await;

        let (status, body) = get_json(&format!("{url}/v1/cg/tokens/{GRADUATED}/safety")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["top10Basis"], "incl_pools");
        assert_eq!(body["top10Pct"], 46.4571);
        assert_ne!(body["devSold"], "yes", "dev only bought");
        assert!(
            fake.uris()
                .iter()
                .any(|u| u.contains(&format!("token={GRADUATED}")))
        );
    }

    #[tokio::test]
    async fn bad_mint_never_reaches_upstream() {
        let fake = Fake::start().await;
        let url = serve(Some(cg(&fake.url))).await;
        let (status, _) = get_json(&format!("{url}/v1/cg/tokens/notamint/safety")).await;
        assert_eq!(status, 400);
        assert!(fake.uris().is_empty());
    }
}
