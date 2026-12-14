//! Slice 16 (#80): graduation radar.

use axum::Router;
use axum::routing::get;

use super::{Cg, not_built};

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/graduating", get(not_built))
}
