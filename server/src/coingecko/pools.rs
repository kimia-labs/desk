//! Pools and tokens: raw JSON:API → `PoolInfo` / `TokenOverview`, primary-pool pick, curve split.

use std::collections::HashMap;

use desk_model::{
    LaunchpadState, Market, MarketKind, PoolInfo, Result, SpotHit, TokenOverview, Txns, VenueId,
};

use super::client::CgClient;
use super::dto::{Included, LaunchpadDetails, Link, Num, Pool, PoolsDoc, TokenAttrs, TokenDoc};
use super::limit::Class;

const NETWORK: &str = "solana";
const INCLUDE: (&str, &str) = ("include", "base_token,quote_token,dex");
/// Spot ids are `{network}_{address}`.
const ID_PREFIX: &str = "solana_";
const PRICE_SIG_DIGITS: i32 = 4;
const MAX_PRICE_DECIMALS: i32 = 12;

pub async fn token_info(cg: &CgClient, mint: &str, class: Class) -> Result<TokenAttrs> {
    let path = ["onchain", "networks", NETWORK, "tokens", mint, "info"];
    let doc: TokenDoc = cg.get(&path, &[], class).await?;
    Ok(doc.data.attributes)
}

pub async fn token_pools(cg: &CgClient, mint: &str, class: Class) -> Result<Vec<PoolInfo>> {
    let path = ["onchain", "networks", NETWORK, "tokens", mint, "pools"];
    fetch(cg, &path, &[include()], class).await
}

pub async fn pool(cg: &CgClient, address: &str, class: Class) -> Result<Option<PoolInfo>> {
    let path = ["onchain", "networks", NETWORK, "pools", address];
    let doc: super::dto::Doc<Pool> = cg.get(&path, &[include()], class).await?;
    Ok(infos(PoolsDoc {
        data: vec![doc.data],
        included: doc.included,
    })
    .pop())
}

/// Up to 50 pools in one call; validated by the caller.
pub async fn pools(cg: &CgClient, addresses: &[&str], class: Class) -> Result<Vec<PoolInfo>> {
    let joined = addresses.join(",");
    let path = ["onchain", "networks", NETWORK, "pools", "multi", &joined];
    fetch(cg, &path, &[include()], class).await
}

/// The network's 20 newest pools, newest first.
pub async fn new_pools(cg: &CgClient, class: Class) -> Result<Vec<PoolInfo>> {
    let path = ["onchain", "networks", NETWORK, "new_pools"];
    fetch(cg, &path, &[include()], class).await
}

/// The network's trending pools (CoinGecko default window, 24h).
pub async fn trending(cg: &CgClient, class: Class) -> Result<Vec<PoolInfo>> {
    let path = ["onchain", "networks", NETWORK, "trending_pools"];
    fetch(cg, &path, &[include()], class).await
}

pub async fn megafilter(
    cg: &CgClient,
    query: &[(&str, String)],
    class: Class,
) -> Result<Vec<PoolInfo>> {
    let mut query = query.to_vec();
    query.extend([("networks", NETWORK.to_owned()), include()]);
    fetch(cg, &["onchain", "pools", "megafilter"], &query, class).await
}

pub async fn search(cg: &CgClient, text: &str, class: Class) -> Result<Vec<SpotHit>> {
    let query = [
        ("query", text.to_owned()),
        ("network", NETWORK.to_owned()),
        include(),
    ];
    let pools = fetch(cg, &["onchain", "search", "pools"], &query, class).await?;
    Ok(pools.into_iter().map(hit).collect())
}

async fn fetch(
    cg: &CgClient,
    path: &[&str],
    query: &[(&str, String)],
    class: Class,
) -> Result<Vec<PoolInfo>> {
    Ok(infos(cg.get(path, query, class).await?))
}

fn include() -> (&'static str, String) {
    (INCLUDE.0, INCLUDE.1.to_owned())
}

pub fn infos(doc: PoolsDoc) -> Vec<PoolInfo> {
    let symbols: HashMap<&str, &str> = doc
        .included
        .iter()
        .filter_map(|i| match i {
            Included::Token(t) => Some((t.id.as_str(), t.attributes.symbol.as_str())),
            _ => None,
        })
        .collect();
    doc.data.iter().filter_map(|p| info(p, &symbols)).collect()
}

/// `None` when CoinGecko has no price for the pool yet.
fn info(pool: &Pool, symbols: &HashMap<&str, &str>) -> Option<PoolInfo> {
    let a = &pool.attributes;
    let r = &pool.relationships;
    let (base_name, quote_name) = a.name.split_once(" / ").unwrap_or((&a.name, ""));
    // names can end in a fee tier ("SOL / USDC 0.01%")
    let quote_name = quote_name.split_whitespace().next().unwrap_or("");
    let symbol = |link: &Link, fallback: &str| {
        symbols
            .get(link.data.id.as_str())
            .copied()
            .unwrap_or(fallback)
            .to_owned()
    };
    Some(PoolInfo {
        address: a.address.clone(),
        dex: r.dex.data.id.clone(),
        name: a.name.clone(),
        base_mint: mint(&r.base_token.data.id),
        base_symbol: symbol(&r.base_token, base_name),
        quote_mint: mint(&r.quote_token.data.id),
        quote_symbol: symbol(&r.quote_token, quote_name),
        price_usd: a.base_token_price_usd?,
        reserve_usd: a.reserve_in_usd,
        fdv_usd: a.fdv_usd,
        volume24h_usd: h24(&a.volume_usd),
        change24h: h24(&a.price_change_percentage).map(|pct| pct / 100.0),
        txns24h: a.transactions.get("h24").map(|t| Txns {
            buys: clamp(t.buys),
            sells: clamp(t.sells),
            buyers: clamp(t.buyers),
            sellers: clamp(t.sellers),
        }),
        created_at: a.pool_created_at.as_deref().and_then(unix_secs),
        fee_frac: a.pool_fee_percentage.map(|pct| pct / 100.0),
        launchpad: None,
        gt_score: None,
        pool_type: None,
    })
}

fn hit(p: PoolInfo) -> SpotHit {
    SpotHit {
        mint: p.base_mint,
        symbol: p.base_symbol.clone(),
        name: p.base_symbol,
        image: None,
        pool: p.address,
        dex: p.dex,
        price_usd: Some(p.price_usd),
        liquidity_usd: p.reserve_usd,
        volume24h_usd: p.volume24h_usd,
        pool_created_at: p.created_at,
    }
}

/// Deepest pool: the one price source for ticker, chart and stream.
pub fn primary(pools: &[PoolInfo]) -> Option<&PoolInfo> {
    pools.iter().max_by(|a, b| {
        a.reserve_usd
            .unwrap_or(0.0)
            .total_cmp(&b.reserve_usd.unwrap_or(0.0))
    })
}

/// The curve is the token's oldest pool that is not the migration target.
pub fn launchpad(details: &LaunchpadDetails, pools: &[PoolInfo]) -> LaunchpadState {
    let migrated = details.migrated_destination_pool_address.clone();
    let curve = pools
        .iter()
        .filter(|p| Some(&p.address) != migrated.as_ref())
        .min_by_key(|p| p.created_at.unwrap_or(i64::MAX))
        .map(|p| p.address.clone());
    LaunchpadState {
        graduation_pct: details.graduation_percentage.unwrap_or(0.0),
        completed: details.completed,
        completed_at: details.completed_at.as_deref().and_then(unix_secs),
        migrated_pool: migrated,
        curve_pool: curve,
    }
}

/// `None` when the token has no priced pool.
pub fn overview(info: TokenAttrs, pools: &[PoolInfo]) -> Option<TokenOverview> {
    let main = primary(pools)?;
    let decimals = price_decimals(main.price_usd);
    let market = Market {
        id: Market::make_id(VenueId::Solana, &info.address),
        venue: VenueId::Solana,
        kind: MarketKind::Spot,
        symbol: info.address.clone(),
        name: format!("{}-SPOT", info.symbol.to_uppercase()),
        decimals,
        tick: 10f64.powi(-(decimals as i32)),
        lot: info.decimals.map(|d| 10f64.powi(-i32::from(d))),
        min_size: None,
        max_leverage: None,
        event_id: None,
        isolated_only: false,
        min_notional_usd: None,
        costs: None,
        address: Some(info.address.clone()),
        pool: Some(main.address.clone()),
        image: info.image_url.clone(),
        coin_id: info.coingecko_coin_id.clone(),
        dex: Some(main.dex.clone()),
    };
    Some(TokenOverview {
        market,
        price_usd: main.price_usd,
        change24h: main.change24h,
        fdv_usd: main.fdv_usd,
        market_cap_usd: info.market_cap_usd,
        liquidity_usd: main.reserve_usd,
        volume24h_usd: main.volume24h_usd,
        token_created_at: pools.iter().filter_map(|p| p.created_at).min(),
        launchpad: info.launchpad_details.as_ref().map(|d| launchpad(d, pools)),
        coin_id: info.coingecko_coin_id,
    })
}

/// Enough decimals for `PRICE_SIG_DIGITS` significant digits, at least 2.
fn price_decimals(price: f64) -> u32 {
    if price <= 0.0 {
        return 2;
    }
    let magnitude = price.log10().floor() as i32;
    (PRICE_SIG_DIGITS - magnitude - 1).clamp(2, MAX_PRICE_DECIMALS) as u32
}

fn h24(windows: &HashMap<String, Num>) -> Option<f64> {
    windows.get("h24").and_then(|n| n.0)
}

fn mint(id: &str) -> String {
    id.strip_prefix(ID_PREFIX).unwrap_or(id).to_owned()
}

fn clamp(n: u64) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

pub fn unix_secs(rfc3339: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(rfc3339)
        .ok()
        .map(|t| t.timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coingecko::dto::tests::fixture;

    const FARTCOIN: &str = "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump";
    const SOL: &str = "So11111111111111111111111111111111111111112";

    #[test]
    fn maps_token_pools() {
        let pools = infos(fixture("token_pools"));
        assert_eq!(pools.len(), 3);
        let p = &pools[0];
        assert_eq!(
            (p.base_mint.as_str(), p.quote_mint.as_str()),
            (FARTCOIN, SOL)
        );
        assert_eq!(
            (p.base_symbol.as_str(), p.quote_symbol.as_str()),
            ("Fartcoin", "SOL")
        );
        assert_eq!(p.dex, "raydium");
        assert!((p.change24h.unwrap() + 0.0413).abs() < 1e-9);
        assert_eq!(p.txns24h.unwrap().buys, 583);
        assert_eq!(p.created_at, Some(1_729_231_787));
    }

    #[test]
    fn symbols_from_included_tokens() {
        let pools = infos(fixture("pools_multi"));
        assert_eq!(pools.len(), 2);
        assert!(pools.iter().all(|p| p.quote_symbol == "SOL"));
    }

    #[test]
    fn primary_is_deepest() {
        let pools = infos(fixture("token_pools"));
        assert_eq!(primary(&pools).unwrap().address, pools[0].address);
        assert!(primary(&[]).is_none());
    }

    #[test]
    fn overview_from_info_and_pools() {
        let pools = infos(fixture("token_pools"));
        let info = fixture::<TokenDoc>("token_fartcoin").data.attributes;
        let o = overview(info, &pools).unwrap();
        assert_eq!(o.market.id, format!("solana:{FARTCOIN}"));
        assert_eq!(o.market.name, "FARTCOIN-SPOT");
        assert_eq!(o.market.pool.as_deref(), Some(pools[0].address.as_str()));
        assert_eq!(o.market.decimals, 5);
        assert_eq!(o.token_created_at, Some(1_729_231_787));
        assert_eq!(o.coin_id.as_deref(), Some("fartcoin"));
        assert!(o.launchpad.is_none());
    }

    #[test]
    fn curve_is_oldest_non_migrated_pool() {
        let pools = infos(fixture("token_pools"));
        let migrated = pools[0].address.clone();
        let details = LaunchpadDetails {
            graduation_percentage: Some(100.0),
            completed: true,
            completed_at: Some("2025-06-04T00:00:00Z".into()),
            migrated_destination_pool_address: Some(migrated.clone()),
        };
        let state = launchpad(&details, &pools);
        assert_eq!(state.migrated_pool, Some(migrated));
        assert_eq!(state.curve_pool.as_deref(), Some(pools[1].address.as_str()));
        assert_eq!(state.completed_at, Some(1_748_995_200));
    }

    #[test]
    fn decimals_keep_four_significant_digits() {
        assert_eq!(price_decimals(150.0), 2);
        assert_eq!(price_decimals(0.0565), 5);
        assert_eq!(price_decimals(0.000_012_3), 8);
        assert_eq!(price_decimals(0.0), 2);
    }
}
