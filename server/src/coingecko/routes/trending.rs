//! Slice 18 (#91): trending pools.

use axum::Router;
use axum::extract::State;
use axum::routing::get;

use super::{Cg, Reply, cached, on};
use crate::coingecko::dto::PoolsDoc;
use crate::coingecko::limit::Class;
use crate::coingecko::pools;

const PATH: [&str; 4] = ["onchain", "networks", "solana", "trending_pools"];

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/pools/trending", get(trending))
}

async fn trending(State(cg): State<Cg>) -> Reply {
    let cg = on(&cg)?;
    let query = [("include", "base_token,quote_token,dex".to_owned())];
    let fetch = async {
        let doc: PoolsDoc = cg.client.get(&PATH, &query, Class::Poll).await?;
        Ok(pools::infos(doc))
    };
    cached(cg, "trending".into(), fetch).await
}

#[cfg(test)]
mod tests {
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::routes::tests::{get_json, serve};
    use crate::coingecko::tests::cg;

    #[tokio::test]
    async fn trending_pools_cached_not_shadowed_by_pool_route() {
        let fake = Fake::start().await;
        let path = "/onchain/networks/solana/trending_pools";
        fake.reply(path, [Upstream::fixture("megafilter")]);
        let url = serve(Some(cg(&fake.url))).await;

        for _ in 0..2 {
            let (status, body) = get_json(&format!("{url}/v1/cg/pools/trending")).await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(body.as_array().unwrap().len(), 3);
            assert!(body[0]["baseSymbol"].is_string(), "{body}");
        }
        assert_eq!(fake.hits(path), 1, "cached");
    }
}
