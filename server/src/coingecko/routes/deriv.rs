//! Slice 8 (#77): derivatives snapshot and funding history.

use axum::Router;
use axum::routing::get;

use super::{Cg, not_built};

pub fn routes() -> Router<Cg> {
    Router::new()
        .route("/v1/cg/derivatives", get(not_built))
        .route("/v1/cg/derivatives/history", get(not_built))
}
