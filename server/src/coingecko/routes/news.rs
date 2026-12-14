//! Slice 14 (#89): CoinGecko news and insights. 1 credit each per `REPLY_TTL`.

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use desk_model::{Insight, NewsItem};
use serde::Deserialize;

use super::{Cg, Reply, cached, on};
use crate::coingecko::limit::Class;
use crate::coingecko::pools::unix_secs;

const PER_PAGE: &str = "20";

pub fn routes() -> Router<Cg> {
    Router::new()
        .route("/v1/cg/news", get(news))
        .route("/v1/cg/insights", get(insights))
}

#[derive(Deserialize)]
struct Article {
    title: String,
    url: String,
    source_name: String,
    posted_at: String,
}

async fn news(State(cg): State<Cg>) -> Reply {
    let cg = on(&cg)?;
    let fetch = async {
        let rows: Vec<Article> = cg
            .client
            .get(&["news"], &[("per_page", PER_PAGE.into())], Class::Poll)
            .await?;
        Ok(rows.into_iter().filter_map(item).collect::<Vec<_>>())
    };
    cached(cg, "news".into(), fetch).await
}

#[derive(Deserialize)]
struct Brief {
    title: String,
    description: String,
    posted_at: String,
}

async fn insights(State(cg): State<Cg>) -> Reply {
    let cg = on(&cg)?;
    let fetch = async {
        let rows: Vec<Brief> = cg.client.get(&["insights"], &[], Class::Poll).await?;
        Ok(rows.into_iter().filter_map(insight).collect::<Vec<_>>())
    };
    cached(cg, "insights".into(), fetch).await
}

fn insight(b: Brief) -> Option<Insight> {
    Some(Insight {
        at: unix_secs(&b.posted_at)?,
        title: b.title,
        body: b.description,
        url: None,
    })
}

fn item(a: Article) -> Option<NewsItem> {
    Some(NewsItem {
        published_at: unix_secs(&a.posted_at)? * 1000,
        id: a.url.clone(),
        source: a.source_name,
        // Same symbols as the RSS feeds so the coin filter matches both.
        coins: desk_news::tag_coins(&a.title),
        title: a.title,
        url: a.url,
    })
}

#[cfg(test)]
mod tests {
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::routes::tests::{get_json, serve};
    use crate::coingecko::tests::cg;

    #[tokio::test]
    async fn news_asks_20_and_tags_coins() {
        let fake = Fake::start().await;
        fake.reply("/news", [Upstream::fixture("news")]);
        let url = serve(Some(cg(&fake.url))).await;

        let (status, body) = get_json(&format!("{url}/v1/cg/news")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(fake.uris(), ["/news?per_page=20"]);
        let rows = body.as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["source"], "Crypto Briefing");
        assert_eq!(rows[0]["coins"][0], "SOL");
        assert_eq!(rows[0]["publishedAt"], 1_797_251_873_000_i64);
    }

    #[tokio::test]
    async fn insights_map_description_and_time() {
        let fake = Fake::start().await;
        fake.reply("/insights", [Upstream::fixture("insights")]);
        let url = serve(Some(cg(&fake.url))).await;

        let (status, body) = get_json(&format!("{url}/v1/cg/insights")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(fake.uris(), ["/insights"]);
        let rows = body.as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0]["title"],
            "Pump.fun Briefly Exceeds FOMO Daily Volume on Solana"
        );
        assert!(
            rows[0]["body"]
                .as_str()
                .unwrap()
                .starts_with("Pump.fun's mobile app")
        );
        assert_eq!(rows[0]["at"], 1_797_256_586_i64);
        assert!(rows[0].get("url").is_none());
    }
}
