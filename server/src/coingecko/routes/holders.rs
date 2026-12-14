//! Slice 20 (#81): holders, top traders, wallet trades.

use axum::Router;
use axum::routing::get;

use super::{Cg, not_built};

pub fn routes() -> Router<Cg> {
    Router::new()
        .route("/v1/cg/tokens/{mint}/holders", get(not_built))
        .route("/v1/cg/tokens/{mint}/traders", get(not_built))
        .route("/v1/cg/wallets/{address}/trades", get(not_built))
}
