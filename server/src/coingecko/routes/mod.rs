//! `/v1/cg/*`. Foundation serves tokens, pools and wallets; each slice file answers 501 until
//! its slice lands. Path params are validated before any upstream call.

mod deriv;
mod graduating;
mod holders;
mod launch;
mod news;
mod ohlcv;
mod pools;
mod rwa;
mod safety;
mod sector;
mod tokens;
mod trending;
mod wallets;
mod whale;

use std::sync::Arc;

use axum::Json;
use axum::Router;
use axum::extract::Query;
use axum::extract::rejection::QueryRejection;
use axum::http::StatusCode;
use axum::routing::get;
use desk_model::{Error, Result};
use desk_wire::{ErrorDto, ErrorKind};
use serde::Serialize;
use serde_json::Value;

use super::CoinGecko;
use crate::gateway::ApiError;

type Cg = Option<Arc<CoinGecko>>;
type Q<T> = std::result::Result<Query<T>, QueryRejection>;
type Reply = std::result::Result<Json<Value>, ApiError>;

pub fn router<S: Clone + Send + Sync + 'static>(cg: Cg) -> Router<S> {
    Router::new()
        .route("/v1/cg/search", get(tokens::search))
        .route("/v1/cg/coins/{id}", get(tokens::coin))
        .route("/v1/cg/tokens/{mint}", get(tokens::token))
        .route("/v1/cg/tokens/{mint}/pools", get(tokens::pools))
        .route("/v1/cg/pools", get(pools::multi))
        .route("/v1/cg/pools/filter", get(pools::filter))
        .route("/v1/cg/pools/{pool}", get(pools::pool))
        .route("/v1/cg/wallets/{address}/holdings", get(wallets::holdings))
        .route("/v1/cg/wallets/{address}/pnl", get(wallets::pnl))
        .merge(safety::routes())
        .merge(ohlcv::routes())
        .merge(deriv::routes())
        .merge(whale::routes())
        .merge(launch::routes())
        .merge(graduating::routes())
        .merge(holders::routes())
        .merge(rwa::routes())
        .merge(sector::routes())
        .merge(news::routes())
        .merge(trending::routes())
        .with_state(cg)
}

async fn not_built() -> ApiError {
    error(
        StatusCode::NOT_IMPLEMENTED,
        "not_built",
        "lands with its slice",
    )
}

fn error(status: StatusCode, code: &str, message: &str) -> ApiError {
    ApiError(
        status,
        ErrorDto {
            kind: ErrorKind::Rejected,
            message: message.into(),
            code: Some(code.into()),
            retry_after_ms: None,
        },
    )
}

fn on(cg: &Cg) -> std::result::Result<&CoinGecko, ApiError> {
    cg.as_deref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "coingecko_off",
            "CoinGecko is off on this server",
        )
    })
}

fn require(ok: bool, what: &str) -> std::result::Result<(), ApiError> {
    ok.then_some(())
        .ok_or_else(|| ApiError::bad_request(format!("bad {what}")))
}

/// One shared upstream call per `key` for `REPLY_TTL`.
async fn cached<T: Serialize>(
    cg: &CoinGecko,
    key: String,
    fetch: impl Future<Output = Result<T>>,
) -> Reply {
    let value = cg
        .replies
        .get_or_fetch(key, || async {
            serde_json::to_value(fetch.await?).map_err(|e| Error::Decode(e.to_string()))
        })
        .await?;
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coingecko::fake::{Fake, Reply as Upstream};
    use crate::coingecko::tests::cg;

    const MINT: &str = "9BB6NFEcjBCtnNLFko2FqVQBq8HHM13kCyYcdQbgpump";

    pub async fn serve(cg: Cg) -> String {
        let app: Router = router(cg);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        url
    }

    pub async fn get_json(url: &str) -> (u16, Value) {
        let res = reqwest::get(url).await.unwrap();
        (res.status().as_u16(), res.json().await.unwrap())
    }

    pub fn fixture(name: &str) -> Upstream {
        let path = format!(
            "{}/tests/fixtures/cg/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        Upstream::ok(serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap())
    }

    #[tokio::test]
    async fn every_slice_route_answers_501() {
        let url = serve(None).await;
        let wallet = "BbiDBH2wtancNy9d26bP79g1HaoKCrgR3bMA5UKrNKxo";
        let paths = [
            format!("/v1/cg/tokens/{MINT}/safety"),
            format!("/v1/cg/pools/{MINT}/ohlcv"),
            "/v1/cg/cohort".into(),
            "/v1/cg/derivatives".into(),
            "/v1/cg/derivatives/history".into(),
            format!("/v1/cg/pools/{MINT}/trades"),
            "/v1/cg/launches".into(),
            "/v1/cg/graduating".into(),
            format!("/v1/cg/tokens/{MINT}/holders"),
            format!("/v1/cg/tokens/{MINT}/traders"),
            format!("/v1/cg/wallets/{wallet}/trades"),
            "/v1/cg/rwa".into(),
            "/v1/cg/sectors".into(),
            "/v1/cg/news".into(),
            "/v1/cg/insights".into(),
            "/v1/cg/pools/trending".into(),
        ];
        for path in paths {
            let (status, body) = get_json(&format!("{url}{path}")).await;
            assert_eq!(
                (status, body["code"].as_str()),
                (501, Some("not_built")),
                "{path}"
            );
        }
    }

    #[tokio::test]
    async fn off_without_key() {
        let url = serve(None).await;
        let (status, body) = get_json(&format!("{url}/v1/cg/tokens/{MINT}")).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (503, Some("coingecko_off"))
        );
    }

    #[tokio::test]
    async fn bad_params_never_reach_upstream() {
        let fake = Fake::start().await;
        let url = serve(Some(cg(&fake.url))).await;
        for path in [
            "/v1/cg/tokens/notamint".to_owned(),
            "/v1/cg/pools/%2E%2E%2Fkey".into(),
            "/v1/cg/coins/Bitcoin".into(),
            "/v1/cg/search".into(),
            format!("/v1/cg/search?q={}", "a".repeat(65)),
            format!("/v1/cg/pools?addresses={MINT},../key"),
            "/v1/cg/pools/filter?dexes=Pump.fun".into(),
            "/v1/cg/wallets/notawallet/pnl".into(),
        ] {
            let (status, _) = get_json(&format!("{url}{path}")).await;
            assert_eq!(status, 400, "{path}");
        }
        assert!(fake.uris().is_empty(), "{:?}", fake.uris());
    }

    #[tokio::test]
    async fn token_overview_and_cached_pools() {
        let fake = Fake::start().await;
        let token = format!("/onchain/networks/solana/tokens/{MINT}");
        fake.reply(&format!("{token}/info"), [fixture("token_fartcoin")]);
        fake.reply(&format!("{token}/pools"), [fixture("token_pools")]);
        let url = serve(Some(cg(&fake.url))).await;

        let (status, body) = get_json(&format!("{url}/v1/cg/tokens/{MINT}")).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["market"]["name"], "FARTCOIN-SPOT");

        for _ in 0..2 {
            let (status, body) = get_json(&format!("{url}/v1/cg/tokens/{MINT}/pools")).await;
            assert_eq!((status, body.as_array().unwrap().len()), (200, 3));
        }
        assert_eq!(
            fake.hits(&format!("{token}/pools")),
            2,
            "overview + one cached route call"
        );
    }
}
