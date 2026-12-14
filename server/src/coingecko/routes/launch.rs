//! Slice 15 (#79): launch feed backfill; live rows come from the launch recorder's stream.

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use desk_model::{LaunchEvent, LaunchKind, PoolInfo};

use super::{Cg, Reply, cached, on};
use crate::coingecko::limit::Class;
use crate::coingecko::pools;

pub const LAUNCHPADS: [&str; 11] = [
    "pump-fun",
    "pumpswap",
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

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/launches", get(launches))
}

/// Newest launchpad pools, newest first. 1 credit per `REPLY_TTL`, shared by every widget.
async fn launches(State(cg): State<Cg>) -> Reply {
    let cg = on(&cg)?;
    let query = [
        ("dexes", LAUNCHPADS.join(",")),
        ("sort", "pool_created_at_desc".to_owned()),
    ];
    let fetch = async {
        let pools = pools::megafilter(&cg.client, &query, Class::Interactive).await?;
        Ok(pools.iter().map(launch).collect::<Vec<_>>())
    };
    cached(cg, "launches".into(), fetch).await
}

fn launch(p: &PoolInfo) -> LaunchEvent {
    LaunchEvent {
        kind: LaunchKind::LaunchpadNew,
        mint: p.base_mint.clone(),
        name: None,
        symbol: Some(p.base_symbol.clone()),
        pool: Some(p.address.clone()),
        from_pool: None,
        dex: Some(p.dex.clone()),
        at: p.created_at.unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::routes::tests::{get_json, serve};
    use crate::coingecko::tests::cg;

    #[tokio::test]
    async fn backfill_asks_every_launchpad_newest_first() {
        let fake = Fake::start().await;
        let path = "/onchain/pools/megafilter";
        fake.reply(path, [Upstream::fixture("megafilter")]);
        let url = serve(Some(cg(&fake.url))).await;

        for _ in 0..2 {
            let (status, body) = get_json(&format!("{url}/v1/cg/launches")).await;
            assert_eq!(status, 200, "{body}");
            let rows = body.as_array().unwrap();
            assert_eq!(rows.len(), 3);
            assert_eq!(
                (rows[0]["kind"].as_str(), rows[0]["dex"].as_str()),
                (Some("launchpad_new"), Some("pump-fun"))
            );
            assert!(rows[0]["at"].as_i64().unwrap() > 1_700_000_000);
        }
        assert_eq!(fake.hits(path), 1, "cached");
        let uri = fake.uris()[0].replace("%2C", ",");
        assert!(uri.contains("dexes=pump-fun,pumpswap,"), "{uri}");
        assert!(uri.contains("virtuals-solana"), "{uri}");
        assert!(uri.contains("sort=pool_created_at_desc"), "{uri}");
    }
}
