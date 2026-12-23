//! Slice 14 (#89): sector moves. 1 credit per `REPLY_TTL`, shared by every widget.

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use desk_model::SectorMove;
use serde::Deserialize;

use super::{Cg, Reply, cached, on};
use crate::coingecko::limit::Class;

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/sectors", get(sectors))
}

#[derive(Deserialize)]
struct Category {
    id: String,
    name: String,
    market_cap: Option<f64>,
    market_cap_change_24h: Option<f64>,
    volume_24h: Option<f64>,
    #[serde(default)]
    top_3_coins_id: Vec<String>,
}

async fn sectors(State(cg): State<Cg>) -> Reply {
    let cg = on(&cg)?;
    let fetch = async {
        let rows: Vec<Category> = cg
            .client
            .get(&["coins", "categories"], &[], Class::Poll)
            .await?;
        Ok(rows.into_iter().map(sector).collect::<Vec<_>>())
    };
    cached(cg, "sectors".into(), fetch).await
}

fn sector(c: Category) -> SectorMove {
    SectorMove {
        id: c.id,
        name: c.name,
        market_cap_usd: c.market_cap,
        change24h: c.market_cap_change_24h.map(|pct| pct / 100.0),
        volume24h_usd: c.volume_24h,
        top3: c.top_3_coins_id,
    }
}

#[cfg(test)]
mod tests {
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::routes::tests::{get_json, serve};
    use crate::coingecko::tests::cg;

    #[tokio::test]
    async fn categories_become_sector_moves() {
        let fake = Fake::start().await;
        fake.reply("/coins/categories", [Upstream::fixture("categories")]);
        let url = serve(Some(cg(&fake.url))).await;

        let (status, body) = get_json(&format!("{url}/v1/cg/sectors")).await;
        assert_eq!(status, 200, "{body}");
        let rows = body.as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1]["id"], "solana-meme-coins");
        assert!((rows[1]["change24h"].as_f64().unwrap() - 0.014_283_516_682_506_496).abs() < 1e-12);
        assert_eq!(rows[1]["top3"][2], "bonk");
        assert!(rows[2].get("change24h").is_none());
    }
}
