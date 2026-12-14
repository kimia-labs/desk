//! Slice 16 (#80): graduation radar. Megafilter over every launchpad, then one `tokens/multi`
//! for bonding-curve state.

use std::collections::HashSet;

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use desk_model::{GraduationRow, PoolInfo};
use serde::Deserialize;

use super::launch::LAUNCHPADS;
use super::{Cg, Q, Reply, cached, on, require};
use crate::coingecko::dto::{Doc, Resource, TokenAttrs};
use crate::coingecko::limit::Class;
use crate::coingecko::{pools, valid};

const FDV_MIN: f64 = 30_000.0;
/// `tokens/multi` cap.
const MULTI_MAX: usize = 30;

#[derive(Deserialize)]
struct GradQuery {
    fdv_min: Option<f64>,
}

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/graduating", get(graduating))
}

/// Launchpad tokens with curve state, busiest first. 2 credits per `REPLY_TTL` per `fdv_min`.
async fn graduating(State(cg): State<Cg>, q: Q<GradQuery>) -> Reply {
    let cg = on(&cg)?;
    let fdv_min = q?.0.fdv_min.unwrap_or(FDV_MIN);
    require(fdv_min.is_finite() && fdv_min >= 0.0, "fdv_min")?;
    let fetch = async {
        let query = [
            ("dexes", LAUNCHPADS.join(",")),
            ("fdv_usd_min", fdv_min.to_string()),
            ("sort", "h24_volume_usd_desc".to_owned()),
        ];
        let found = pools::megafilter(&cg.client, &query, Class::Interactive).await?;
        let mut seen = HashSet::new();
        let pools: Vec<PoolInfo> = found
            .into_iter()
            .filter(|p| valid::address(&p.base_mint) && seen.insert(p.base_mint.clone()))
            .take(MULTI_MAX)
            .collect();
        if pools.is_empty() {
            return Ok(vec![]);
        }
        let mints: Vec<&str> = pools.iter().map(|p| p.base_mint.as_str()).collect();
        let path = [
            "onchain",
            "networks",
            "solana",
            "tokens",
            "multi",
            &mints.join(","),
        ];
        let doc: Doc<Vec<Resource<TokenAttrs>>> =
            cg.client.get(&path, &[], Class::Interactive).await?;
        Ok(rows(pools, &doc.data))
    };
    cached(cg, format!("graduating:{fdv_min}"), fetch).await
}

fn rows(pools: Vec<PoolInfo>, tokens: &[Resource<TokenAttrs>]) -> Vec<GraduationRow> {
    pools
        .into_iter()
        .filter_map(|mut pool| {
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
    async fn rows_carry_curve_state_from_one_multi_call() {
        let fake = Fake::start().await;
        let filter = "/onchain/pools/megafilter";
        let multi = format!("/onchain/networks/solana/tokens/multi/{EST}%2C{OPERATOR}%2C{KICKS}");
        fake.reply(filter, [Upstream::fixture("megafilter")]);
        let tokens = json!({"data": [
            token(EST, json!({"graduation_percentage": 91.5, "completed": false})),
            token(OPERATOR, json!({"graduation_percentage": 100.0, "completed": true,
                                   "completed_at": "2025-12-06T05:46:40Z",
                                   "migrated_destination_pool_address": "Mig"})),
            token(KICKS, Value::Null),
        ]});
        fake.reply(&multi, [Upstream::ok(tokens)]);
        let url = serve(Some(cg(&fake.url))).await;

        for _ in 0..2 {
            let (status, body) = get_json(&format!("{url}/v1/cg/graduating")).await;
            assert_eq!(status, 200, "{body}");
            let rows = body.as_array().unwrap();
            assert_eq!(rows.len(), 2, "KICKS has no curve");
            assert_eq!(
                (
                    rows[0]["graduationPct"].as_f64(),
                    rows[0].get("completedAt")
                ),
                (Some(91.5), None)
            );
            assert_eq!(rows[1]["completedAt"], 1_765_000_000);
            assert_eq!(rows[1]["pool"]["launchpad"]["migratedPool"], "Mig");
        }
        assert_eq!((fake.hits(filter), fake.hits(&multi)), (1, 1), "cached");
        let uri = fake.uris()[0].replace("%2C", ",");
        assert!(uri.contains("dexes=pump-fun,pumpswap,"), "{uri}");
        assert!(uri.contains("fdv_usd_min=30000"), "{uri}");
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
