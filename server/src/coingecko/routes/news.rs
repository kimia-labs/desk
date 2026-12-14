//! Slice 14 (#89): CoinGecko news and insights.

use axum::Router;
use axum::routing::get;

use super::{Cg, not_built};

pub fn routes() -> Router<Cg> {
    Router::new()
        .route("/v1/cg/news", get(not_built))
        .route("/v1/cg/insights", get(not_built))
}
