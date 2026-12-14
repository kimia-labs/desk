//! Slice 7 / 7b (#74, #92): pool candles for backtests, recorded cohorts.

use axum::Json;
use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use desk_model::{CohortPool, CohortPools};
use serde::Deserialize;
use sqlx::PgPool;

use super::{Cg, Q, Reply, error, not_built, require};
use crate::coingecko::valid;
use crate::history::now_secs;

/// shortcut: rows past this are dropped; page by `from` if cohorts outgrow it.
const MAX_ROWS: i64 = 5_000;

pub fn routes(db: Option<PgPool>) -> Router<Cg> {
    Router::new()
        .route("/v1/cg/pools/{pool}/ohlcv", get(not_built))
        .route("/v1/cg/cohort", get(move |q| cohort(db.clone(), q)))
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
    use crate::coingecko::routes::tests::{get_json, serve};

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
