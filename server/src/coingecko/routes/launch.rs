//! Slice 15 (#79): launch feed backfill; live rows come from the launch recorder's stream.

use std::sync::Mutex;
use std::time::Duration;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use desk_model::{Error, LaunchEvent, LaunchKind, PoolInfo, Result};
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};

use super::{Cg, Q, Reply, cached, on, require};
use crate::cache::TtlCache;
use crate::coingecko::dto::{Doc, Resource};
use crate::coingecko::limit::Class;
use crate::coingecko::{CoinGecko, pools, valid};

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

/// Matches the widget's newest-visible-rows window.
const MAX_SCORED: usize = 10;
/// gt_score and is_nsfw barely move; misses (404) are cached as unknown for as long.
const SCORE_TTL: Duration = Duration::from_secs(3_600);
/// `/info` calls per minute across every caller: the "Launch enrichment" budget line.
const INFO_PER_MIN: u32 = 6;

pub fn routes() -> Router<Cg> {
    Router::new()
        .route("/v1/cg/launches", get(launches))
        .route("/v1/cg/launches/scores", get(scores))
}

/// Token-info scores, shared by every caller so the quota holds server-wide.
pub struct Scores {
    cache: TtlCache<String, Score>,
    quota: Mutex<Quota>,
}

impl Scores {
    pub fn new() -> Self {
        Self {
            cache: TtlCache::new(SCORE_TTL),
            quota: Mutex::default(),
        }
    }

    pub fn sweep(&self) {
        self.cache.sweep();
    }
}

#[derive(Default)]
struct Quota {
    minute: i64,
    used: u32,
}

impl Quota {
    fn take(&mut self, now: i64) -> bool {
        if now / 60 != self.minute {
            *self = Self {
                minute: now / 60,
                used: 0,
            };
        }
        let ok = self.used < INFO_PER_MIN;
        if ok {
            self.used += 1;
        }
        ok
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    mint: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    gt_score: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    is_nsfw: Option<bool>,
}

#[derive(Deserialize)]
struct Info {
    gt_score: Option<f64>,
    is_nsfw: Option<bool>,
}

#[derive(Deserialize)]
struct ScoresQuery {
    mints: String,
}

/// Mints not scored yet (quota spent, upstream error) are left out: unknown, so never hidden.
async fn scores(
    State(cg): State<Cg>,
    q: Q<ScoresQuery>,
) -> std::result::Result<Json<Vec<Score>>, crate::gateway::ApiError> {
    let cg = on(&cg)?;
    let q = q?.0;
    let mints = valid::batch(&q.mints, valid::address).filter(|m| m.len() <= MAX_SCORED);
    require(mints.is_some(), "mints")?;
    let all = join_all(mints.unwrap_or_default().into_iter().map(|m| score(cg, m))).await;
    Ok(Json(all.into_iter().flatten().collect()))
}

async fn score(cg: &CoinGecko, mint: &str) -> Result<Score> {
    let scores = &cg.launch_scores;
    let fetch = || async {
        let now = chrono::Utc::now().timestamp();
        if !scores
            .quota
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take(now)
        {
            return Err(Error::RateLimited {
                retry_after_ms: 5_000,
            });
        }
        let path = ["onchain", "networks", "solana", "tokens", mint, "info"];
        let info = match cg
            .client
            .get::<Doc<Resource<Info>>>(&path, &[], Class::Poll)
            .await
        {
            Ok(doc) => doc.data.attributes,
            Err(Error::Rejected { code, .. }) if code == "not_found" => Info {
                gt_score: None,
                is_nsfw: None,
            },
            Err(e) => return Err(e),
        };
        Ok(Score {
            mint: mint.to_owned(),
            gt_score: info.gt_score,
            is_nsfw: info.is_nsfw,
        })
    };
    scores.cache.get_or_fetch(mint.to_owned(), fetch).await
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
    use super::*;
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::limit::BUDGET;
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

    #[test]
    fn info_quota_stays_in_the_budget_line() {
        let line = BUDGET.iter().find(|(f, _)| *f == "Launch enrichment");
        assert!(f64::from(INFO_PER_MIN) <= line.unwrap().1);
        let mut quota = Quota::default();
        let minute = 1_800_000_000 / 60 * 60;
        let taken = (0..100).filter(|i| quota.take(minute + i % 60)).count();
        assert_eq!(taken, INFO_PER_MIN as usize, "one minute, every caller");
        assert!(quota.take(minute + 60), "next minute refills");
    }

    #[tokio::test]
    async fn scores_cache_hits_and_misses_for_an_hour() {
        let fake = Fake::start().await;
        let est = "AD8sFenqXx2uH7bDTs2QVVJLxo2h83Pm3YsdX11vpump";
        let gone = "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump";
        let info = |m: &str| format!("/onchain/networks/solana/tokens/{m}/info");
        fake.reply(&info(est), [Upstream::fixture("token_launchpad")]);
        let url = serve(Some(cg(&fake.url))).await;

        for _ in 0..2 {
            let (status, body) =
                get_json(&format!("{url}/v1/cg/launches/scores?mints={est},{gone}")).await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(body[0]["mint"], est);
            assert!(body[0]["gtScore"].as_f64().unwrap() < 20.0);
            assert_eq!(body[0]["isNsfw"], false);
            assert_eq!(
                body[1],
                serde_json::json!({ "mint": gone }),
                "404 is unknown"
            );
        }
        assert_eq!((fake.hits(&info(est)), fake.hits(&info(gone))), (1, 1));

        let eleven = [est; 11].join(",");
        let (status, _) = get_json(&format!("{url}/v1/cg/launches/scores?mints={eleven}")).await;
        assert_eq!(status, 400);
    }
}
