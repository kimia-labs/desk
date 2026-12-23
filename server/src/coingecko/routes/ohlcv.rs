//! Slice 7 / 7b (#74, #92): pool candles for backtests, recorded cohorts.

use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use desk_model::candles::interval_secs;
use desk_model::{CohortPool, CohortPools};
use serde::Deserialize;
use sqlx::PgPool;

use super::{Cg, Q, Reply, cached, error, on, require};
use crate::coingecko::limit::Class;
use crate::coingecko::{candles, valid};
use crate::history::now_secs;

/// shortcut: rows past this are dropped; page by `from` if cohorts outgrow it.
const MAX_ROWS: i64 = 5_000;
/// Five upstream pages; 90 d of 1h is 2160.
const MAX_BARS: i64 = 5_000;

pub fn routes(db: Option<PgPool>) -> Router<Cg> {
    Router::new()
        .route("/v1/cg/pools/{pool}/ohlcv", get(pool_ohlcv))
        .route("/v1/cg/cohort", get(move |q| cohort(db.clone(), q)))
}

#[derive(Deserialize)]
pub struct OhlcvQuery {
    interval: String,
    from: i64,
    to: i64,
}

/// One pool's bars in `[from, to]`, oldest first.
async fn pool_ohlcv(State(cg): State<Cg>, Path(pool): Path<String>, q: Q<OhlcvQuery>) -> Reply {
    let cg = on(&cg)?;
    let q = q?.0;
    require(valid::address(&pool), "pool")?;
    require(q.from <= q.to, "from")?;
    let step = interval_secs(&q.interval).unwrap_or(1);
    require(q.to.saturating_sub(q.from) / step <= MAX_BARS, "range")?;
    let key = format!("ohlcv:{pool}:{}:{}:{}", q.interval, q.from, q.to);
    let fetch = candles::pool_candles(
        &cg.client,
        &pool,
        &q.interval,
        q.from,
        q.to,
        Class::Interactive,
    );
    cached(cg, key, fetch).await
}

#[derive(Deserialize)]
pub struct CohortQuery {
    from: i64,
    to: i64,
    dexes: Option<String>,
}

/// Tokens first recorded in `[from, to]` (launch recorder only, so no survivor bias).
async fn cohort(db: Option<PgPool>, q: Q<CohortQuery>) -> Reply {
    let q = q?.0;
    require(q.from <= q.to, "from")?;
    let dexes = q.dexes.as_deref().map(|d| valid::batch(d, valid::id));
    require(!matches!(dexes, Some(None)), "dexes")?;
    let db = db.ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "history_off",
            "cohorts need recorded launches (DATABASE_URL)",
        )
    })?;
    let since: Option<i64> = sqlx::query_scalar("SELECT min(at) FROM launches")
        .fetch_one(&db)
        .await
        .map_err(db_error)?;
    // every pool of a token touching the window, so graduations after `to` still count
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT pool, mint, kind, dex, at FROM launches WHERE mint IN \
         (SELECT mint FROM launches WHERE at BETWEEN $1 AND $2 \
          AND ($4::text[] IS NULL OR dex = ANY($4))) ORDER BY at LIMIT $3",
    )
    .bind(q.from)
    .bind(q.to)
    .bind(MAX_ROWS)
    .bind(dexes.flatten())
    .fetch_all(&db)
    .await
    .map_err(db_error)?;
    let pools = tokens(&rows)
        .into_iter()
        .filter(|p| (q.from..=q.to).contains(&p.created_at))
        .collect();
    let reply = CohortPools {
        recorded_since: since.unwrap_or_else(now_secs),
        pools,
    };
    Ok(Json(serde_json::to_value(reply).unwrap_or_default()))
}

/// `(pool, mint, kind, dex, at)` from `launches`.
type Row = (String, String, String, String, i64);

/// One entry per mint from rows ordered by `at`: launched on the first, trading on the latest.
fn tokens(rows: &[Row]) -> Vec<CohortPool> {
    let mut out: Vec<CohortPool> = vec![];
    for (pool, mint, kind, dex, at) in rows {
        let Some(token) = out.iter_mut().find(|t| &t.mint == mint) else {
            out.push(CohortPool {
                mint: mint.clone(),
                curve_pool: (kind == "launchpad_new").then(|| pool.clone()),
                pool: pool.clone(),
                dex: dex.clone(),
                created_at: *at,
                graduated_at: None,
            });
            continue;
        };
        token.pool = pool.clone();
        token.dex = dex.clone();
        if token.curve_pool.is_some() {
            token.graduated_at.get_or_insert(*at);
        }
    }
    out
}

fn db_error(e: sqlx::Error) -> crate::gateway::ApiError {
    tracing::warn!(error = %e, "cohort query failed");
    error(
        StatusCode::SERVICE_UNAVAILABLE,
        "history_down",
        "launch history unavailable",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::routes::tests::{get_json, serve};
    use crate::coingecko::tests::cg;
    use serde_json::json;

    const POOL: &str = "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump";

    fn row(pool: &str, mint: &str, kind: &str, dex: &str, at: i64) -> Row {
        (pool.into(), mint.into(), kind.into(), dex.into(), at)
    }

    #[test]
    fn graduate_trades_on_its_migrated_pool() {
        let rows = [
            row("curveA", "mintA", "launchpad_new", "pump-fun", 100),
            row("curveB", "mintB", "launchpad_new", "pump-fun", 150),
            row("swapA", "mintA", "dex_new", "pumpswap", 200),
            row("dexC", "mintC", "dex_new", "raydium", 300),
            row("rayA", "mintA", "dex_new", "raydium", 400),
        ];
        let got = tokens(&rows);
        let summary: Vec<_> = got
            .iter()
            .map(|t| {
                (
                    t.mint.as_str(),
                    t.curve_pool.as_deref(),
                    t.pool.as_str(),
                    t.dex.as_str(),
                    t.created_at,
                    t.graduated_at,
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("mintA", Some("curveA"), "rayA", "raydium", 100, Some(200)),
                ("mintB", Some("curveB"), "curveB", "pump-fun", 150, None),
                ("mintC", None, "dexC", "raydium", 300, None),
            ]
        );
    }

    #[tokio::test]
    async fn pool_candles_in_range_and_bounded() {
        let fake = Fake::start().await;
        let path = format!("/onchain/networks/solana/pools/{POOL}/ohlcv/hour");
        let rows: Vec<_> = (0..3)
            .map(|i| json!([i * 3_600, 1.0, 2.0, 0.5, 1.5, 10.0]))
            .collect();
        fake.reply(
            &path,
            [Upstream::ok(
                json!({ "data": { "id": "x", "attributes": { "ohlcv_list": rows } } }),
            )],
        );
        let url = serve(Some(cg(&fake.url))).await;
        let (status, body) = get_json(&format!(
            "{url}/v1/cg/pools/{POOL}/ohlcv?interval=1h&from=3600&to=7200"
        ))
        .await;
        assert_eq!(status, 200, "{body}");
        let times: Vec<_> = body
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["time"].as_i64())
            .collect();
        assert_eq!(times, [Some(3_600), Some(7_200)]);
        for bad in [
            format!("{POOL}/ohlcv?interval=3m&from=0&to=60"),
            format!("{POOL}/ohlcv?interval=1s&from=0&to=86400"),
            format!("{POOL}/ohlcv?interval=1h&from=2&to=1"),
            "not-a-pool/ohlcv?interval=1h&from=0&to=60".into(),
        ] {
            let (status, _) = get_json(&format!("{url}/v1/cg/pools/{bad}")).await;
            assert_eq!(status, 400, "{bad}");
        }
        assert_eq!(fake.hits(&path), 1);
    }

    #[tokio::test]
    async fn cohort_needs_recorded_launches() {
        let url = serve(None).await;
        let (status, body) = get_json(&format!("{url}/v1/cg/cohort?from=1&to=2")).await;
        assert_eq!((status, body["code"].as_str()), (503, Some("history_off")));
        for bad in ["from=2&to=1", "from=1&to=2&dexes=Pump.fun", "to=2"] {
            let (status, _) = get_json(&format!("{url}/v1/cg/cohort?{bad}")).await;
            assert_eq!(status, 400, "{bad}");
        }
    }
}
