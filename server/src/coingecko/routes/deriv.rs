//! Slice 8 (#77): derivatives snapshot and funding history.

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use serde::Deserialize;
use sqlx::PgPool;

use super::{Cg, Q, Reply, error, on, require};
use crate::coingecko::{funding, valid};

const MAX_SYMBOL: usize = 64;

pub fn routes(db: Option<PgPool>) -> Router<Cg> {
    Router::new()
        .route("/v1/cg/derivatives", get(snapshot))
        .route(
            "/v1/cg/derivatives/history",
            get(move |q| history(db.clone(), q)),
        )
}

async fn snapshot(State(cg): State<Cg>) -> Reply {
    let rows = funding::tickers(on(&cg)?).await?;
    Ok(Json(serde_json::to_value(rows).unwrap_or_default()))
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    exchange: String,
    symbol: String,
    from: i64,
    to: i64,
}

async fn history(db: Option<PgPool>, q: Q<HistoryQuery>) -> Reply {
    let q = q?.0;
    require(valid::id(&q.exchange), "exchange")?;
    require((1..=MAX_SYMBOL).contains(&q.symbol.len()), "symbol")?;
    require(q.from <= q.to, "from")?;
    let db = db.ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "history_off",
            "funding history needs DATABASE_URL",
        )
    })?;
    let rows = funding::history(&db, &q.exchange, &q.symbol, q.from, q.to)
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "funding history query failed");
            error(
                StatusCode::SERVICE_UNAVAILABLE,
                "history_down",
                "funding history unavailable",
            )
        })?;
    Ok(Json(serde_json::to_value(rows).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use crate::coingecko::fake::Fake;
    use crate::coingecko::routes::tests::{get_json, serve};
    use crate::coingecko::tests::cg;

    #[tokio::test]
    async fn snapshot_off_without_key() {
        let url = serve(None).await;
        let (status, body) = get_json(&format!("{url}/v1/cg/derivatives")).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (503, Some("coingecko_off"))
        );
    }

    #[tokio::test]
    async fn history_checks_params_then_needs_db() {
        let fake = Fake::start().await;
        let url = serve(Some(cg(&fake.url))).await;
        let base = format!("{url}/v1/cg/derivatives/history");
        for q in [
            "exchange=Bad!&symbol=SOL&from=1&to=2",
            "exchange=pacifica&symbol=&from=1&to=2",
            "exchange=pacifica&symbol=SOL&from=3&to=2",
            "exchange=pacifica&symbol=SOL",
        ] {
            assert_eq!(get_json(&format!("{base}?{q}")).await.0, 400, "{q}");
        }
        let (status, body) =
            get_json(&format!("{base}?exchange=pacifica&symbol=SOL&from=1&to=2")).await;
        assert_eq!((status, body["code"].as_str()), (503, Some("history_off")));
        assert!(fake.uris().is_empty());
    }
}
