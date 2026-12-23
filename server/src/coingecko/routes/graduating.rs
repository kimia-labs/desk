//! Slice 16 (#80): graduation radar. One megafilter over the curves still trading, one over the
//! newest pools curves graduate into, then one `tokens/multi` for bonding-curve state.

use std::collections::HashSet;

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use desk_model::{Error, GraduationRow, PoolInfo, Result};
use serde::Deserialize;

use super::{Cg, Q, Reply, cached, on, require};
use crate::coingecko::dto::{Doc, Resource, TokenAttrs};
use crate::coingecko::limit::Class;
use crate::coingecko::{CoinGecko, pools, valid};
use crate::history::now_secs;

const FDV_MIN: f64 = 30_000.0;
/// `tokens/multi` cap.
const MULTI_MAX: usize = 30;
/// Room kept for each list when both are long.
const CURVES_MAX: usize = 18;
/// Dexes whose pools are bonding curves. PumpSwap is not one: it is where pump.fun graduates go.
const CURVES: [&str; 10] = [
    "pump-fun",
    "raydium-launchlab",
    "letsbonk-fun",
    "meteora-dbc",
    "boop-fun",
    "moonshot",
    "moonit",
    "bags-fm",
    "heaven",
    "virtuals-solana",
];
/// Where the big launchpads' tokens move when they graduate.
const DESTINATIONS: [&str; 3] = ["pumpswap", "meteora-damm-v2", "raydium"];
pub(crate) const FRESH_SECS: i64 = 3_600;

#[derive(Deserialize)]
struct GradQuery {
    fdv_min: Option<f64>,
}

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/graduating", get(graduating))
}

async fn graduating(State(cg): State<Cg>, q: Q<GradQuery>) -> Reply {
    let cg = on(&cg)?;
    let fdv_min = q?.0.fdv_min.unwrap_or(FDV_MIN);
    require(fdv_min.is_finite() && fdv_min >= 0.0, "fdv_min")?;
    cached(cg, key(fdv_min), fetch(cg, fdv_min, Class::Interactive)).await
}

fn key(fdv_min: f64) -> String {
    format!("graduating:{fdv_min}")
}

/// Tokens that graduated in the last hour, from the radar's own cached answer. An old answer
/// (credits out) has nothing new in it.
pub(crate) async fn graduates(cg: &CoinGecko) -> Result<Vec<GraduationRow>> {
    let load = || async {
        let rows = fetch(cg, FDV_MIN, Class::System).await?;
        serde_json::to_value(rows).map_err(|e| Error::Decode(e.to_string()))
    };
    let (rows, old) = cg.replies.get_or_old(key(FDV_MIN), load).await?;
    if old.is_some() {
        return Ok(vec![]);
    }
    let rows: Vec<GraduationRow> =
        serde_json::from_value(rows).map_err(|e| Error::Decode(e.to_string()))?;
    Ok(rows
        .into_iter()
        .filter(|r| r.completed_at.is_some())
        .collect())
}

/// Curves still filling, busiest first, then the last hour's graduates. 3 credits per
/// `REPLY_TTL` per `fdv_min`.
async fn fetch(cg: &CoinGecko, fdv_min: f64, class: Class) -> Result<Vec<GraduationRow>> {
    let filter = |dexes: &[&str], extra: &[(&'static str, &str)]| {
        let mut query = vec![
            ("dexes", dexes.join(",")),
            ("fdv_usd_min", fdv_min.to_string()),
            ("sort", "h24_volume_usd_desc".to_owned()),
        ];
        query.extend(extra.iter().map(|(k, v)| (*k, (*v).to_owned())));
        query
    };
    // a graduated token's curve stops trading but keeps its 24h volume: ask for recent trades
    let curves = filter(
        &CURVES,
        &[("tx_count_min", "1"), ("tx_count_duration", "5m")],
    );
    let moved = filter(&DESTINATIONS, &[("pool_created_hour_max", "1")]);
    let (curves, moved) = tokio::try_join!(
        pools::megafilter(&cg.client, &curves, class),
        pools::megafilter(&cg.client, &moved, class)
    )?;
    let mut seen = HashSet::new();
    let pools: Vec<PoolInfo> = (curves.into_iter().take(CURVES_MAX))
        .chain(moved)
        .filter(|p| valid::address(&p.base_mint) && seen.insert(p.base_mint.clone()))
        .take(MULTI_MAX)
        .collect();
    if pools.is_empty() {
        return Ok(vec![]);
    }
    let mints: Vec<&str> = pools.iter().map(|p| p.base_mint.as_str()).collect();
    let mints = mints.join(",");
    let path = ["onchain", "networks", "solana", "tokens", "multi", &mints];
    let doc: Doc<Vec<Resource<TokenAttrs>>> = cg.client.get(&path, &[], class).await?;
    let since = now_secs() - FRESH_SECS;
    Ok(rows(pools, &doc.data)
        .into_iter()
        .filter(|r| match r.completed_at {
            Some(at) => at >= since,
            None => !r.pool.launchpad.as_ref().is_some_and(|l| l.completed),
        })
        .collect())
}

fn rows(pools: Vec<PoolInfo>, tokens: &[Resource<TokenAttrs>]) -> Vec<GraduationRow> {
    pools
        .into_iter()
        .filter_map(|pool| {
            let token = tokens
                .iter()
                .find(|t| t.attributes.address == pool.base_mint)?;
            let details = token.attributes.launchpad_details.as_ref()?;
            let state = pools::launchpad(details, std::slice::from_ref(&pool));
            let row = GraduationRow {
                graduation_pct: state.graduation_pct,
                completed_at: state.completed_at,
                pool: PoolInfo {
                    launchpad: Some(state),
                    ..pool
                },
            };
            Some(row)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::routes::tests::{get_json, serve};
    use crate::coingecko::tests::cg;

    const EST: &str = "AD8sFenqXx2uH7bDTs2QVVJLxo2h83Pm3YsdX11vpump";
    const OPERATOR: &str = "QWn3bdtKLUooxEDHKTXL6dYm5WAsohn1E4JskQqpump";
    const KICKS: &str = "BDzSsRBpyXqUyheNHoBnoAxxHHxdzu48ikU4hJzjpump";

    fn token(mint: &str, pad: Value) -> Value {
        json!({"id": format!("solana_{mint}"), "type": "token",
               "attributes": {"address": mint, "name": "x", "symbol": "X", "launchpad_details": pad}})
    }

    #[tokio::test]
    async fn near_and_fresh_rows_only_from_three_calls() {
        let fake = Fake::start().await;
        let filter = "/onchain/pools/megafilter";
        let multi = format!("/onchain/networks/solana/tokens/multi/{EST}%2C{OPERATOR}%2C{KICKS}");
        fake.reply(filter, [Upstream::fixture("megafilter")]);
        let done = |at: i64| {
            let at = chrono::DateTime::from_timestamp(at, 0)
                .unwrap()
                .to_rfc3339();
            json!({"graduation_percentage": 100.0, "completed": true, "completed_at": at,
                   "migrated_destination_pool_address": "Mig"})
        };
        let recent = now_secs() - 600;
        let tokens = json!({"data": [
            token(EST, json!({"graduation_percentage": 91.5, "completed": false})),
            token(OPERATOR, done(recent)),
            token(KICKS, done(recent - 2 * FRESH_SECS)),
        ]});
        fake.reply(&multi, [Upstream::ok(tokens)]);
        let cg = cg(&fake.url);
        let url = serve(Some(cg.clone())).await;

        for _ in 0..2 {
            let (status, body) = get_json(&format!("{url}/v1/cg/graduating")).await;
            assert_eq!(status, 200, "{body}");
            let rows = body.as_array().unwrap();
            assert_eq!(rows.len(), 2, "KICKS graduated hours ago");
            assert_eq!(
                (
                    rows[0]["graduationPct"].as_f64(),
                    rows[0].get("completedAt")
                ),
                (Some(91.5), None)
            );
            assert_eq!(rows[1]["completedAt"], recent);
            assert_eq!(rows[1]["pool"]["launchpad"]["migratedPool"], "Mig");
        }
        let fresh = graduates(&cg).await.unwrap();
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].pool.base_mint, OPERATOR);
        assert_eq!((fake.hits(filter), fake.hits(&multi)), (2, 1), "cached");
        let uris = fake.uris().join(" ").replace("%2C", ",");
        assert!(uris.contains("dexes=pump-fun,raydium-launchlab,"), "{uris}");
        assert!(uris.contains("tx_count_duration=5m"), "{uris}");
        assert!(uris.contains("dexes=pumpswap,meteora-damm-v2,"), "{uris}");
        assert!(uris.contains("fdv_usd_min=30000"), "{uris}");
    }

    #[tokio::test]
    async fn bad_fdv_min_never_reaches_upstream() {
        let fake = Fake::start().await;
        let url = serve(Some(cg(&fake.url))).await;
        for q in ["-1", "NaN", "x"] {
            let (status, _) = get_json(&format!("{url}/v1/cg/graduating?fdv_min={q}")).await;
            assert_eq!(status, 400, "{q}");
        }
        assert!(fake.uris().is_empty());
    }
}
