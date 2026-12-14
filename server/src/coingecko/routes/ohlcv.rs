//! Slice 7 / 7b (#74, #92): pool candles for backtests, recorded cohorts.

use axum::Router;
use axum::routing::get;

use super::{Cg, not_built};

pub fn routes() -> Router<Cg> {
    Router::new()
        .route("/v1/cg/pools/{pool}/ohlcv", get(not_built))
        .route("/v1/cg/cohort", get(not_built))
}
