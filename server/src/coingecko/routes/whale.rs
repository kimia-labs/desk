//! Slice 4 (#78): pool trades for whale alerts.

use axum::Router;
use axum::extract::{Path, State};
use axum::routing::get;
use desk_model::{PoolTrade, Trade};
use serde::Deserialize;

use super::{Cg, Q, Reply, cached, on, require};
use crate::coingecko::dto::TradesDoc;
use crate::coingecko::limit::Class;
use crate::coingecko::stream::poll;
use crate::coingecko::valid;

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/pools/{pool}/trades", get(trades))
}

#[derive(Deserialize)]
struct TradesQuery {
    min_usd: Option<f64>,
}

async fn trades(State(cg): State<Cg>, Path(pool): Path<String>, q: Q<TradesQuery>) -> Reply {
    let cg = on(&cg)?;
    require(valid::address(&pool), "pool")?;
    let min_usd = q?.0.min_usd.unwrap_or(0.0);
    require(min_usd.is_finite() && min_usd >= 0.0, "min_usd")?;
    let fetch = async {
        let path = ["onchain", "networks", "solana", "pools", &pool, "trades"];
        let query = [("trade_volume_in_usd_greater_than", min_usd.to_string())];
        let doc: TradesDoc = cg.client.get(&path, &query, Class::Interactive).await?;
        Ok(to_pool_trades(&pool, &doc, min_usd))
    };
    cached(cg, format!("trades:{pool}:{min_usd}"), fetch).await
}

/// Newest first; upstream's filter is strict `>`, ours is `>=`.
fn to_pool_trades(pool: &str, doc: &TradesDoc, min_usd: f64) -> Vec<PoolTrade> {
    let mut out: Vec<PoolTrade> = doc
        .data
        .iter()
        .filter_map(|r| poll::trade(&r.attributes))
        .filter_map(|t| pool_trade(pool, t))
        .filter(|t| t.usd >= min_usd)
        .collect();
    out.sort_by_key(|t| std::cmp::Reverse(t.at));
    out
}

fn pool_trade(pool: &str, t: Trade) -> Option<PoolTrade> {
    Some(PoolTrade {
        tx: t.tx?,
        pool: pool.to_owned(),
        side: t.side,
        price_usd: t.price,
        amount_base: t.size,
        usd: t.usd.unwrap_or(t.price * t.size),
        trader: t.trader?,
        at: t.time,
    })
}

#[cfg(test)]
mod tests {
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::routes::tests::{get_json, serve};
    use crate::coingecko::tests::cg;

    const POOL: &str = "Czfq3xZZDmsdGdUyrNLtRhGc47cXcZtLG4crryfu44zE";

    #[tokio::test]
    async fn trades_newest_first_above_min_usd() {
        let fake = Fake::start().await;
        let upstream = format!("/onchain/networks/solana/pools/{POOL}/trades");
        fake.reply(&upstream, [Upstream::fixture("pool_trades")]);
        let url = serve(Some(cg(&fake.url))).await;

        let (status, all) = get_json(&format!("{url}/v1/cg/pools/{POOL}/trades")).await;
        assert_eq!(status, 200, "{all}");
        let all = all.as_array().unwrap();
        assert!(!all.is_empty());
        assert!(
            all.windows(2)
                .all(|w| w[0]["at"].as_i64() >= w[1]["at"].as_i64())
        );
        assert!(all.iter().all(|t| t["pool"] == POOL && t["tx"].is_string()));

        let min = all
            .iter()
            .map(|t| t["usd"].as_f64().unwrap())
            .fold(0.0, f64::max);
        let (_, big) = get_json(&format!("{url}/v1/cg/pools/{POOL}/trades?min_usd={min}")).await;
        assert!(!big.as_array().unwrap().is_empty(), ">= keeps the largest");
        assert!(
            fake.uris()
                .iter()
                .any(|u| u.contains(&format!("trade_volume_in_usd_greater_than={min}")))
        );
    }

    #[tokio::test]
    async fn bad_params_never_reach_upstream() {
        let fake = Fake::start().await;
        let url = serve(Some(cg(&fake.url))).await;
        for path in [
            "/v1/cg/pools/notapool/trades".to_owned(),
            format!("/v1/cg/pools/{POOL}/trades?min_usd=-1"),
            format!("/v1/cg/pools/{POOL}/trades?min_usd=abc"),
        ] {
            let (status, _) = get_json(&format!("{url}{path}")).await;
            assert_eq!(status, 400, "{path}");
        }
        assert!(fake.uris().is_empty());
    }
}
