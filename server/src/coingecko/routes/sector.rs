//! Slice 14 (#89): sector moves.

use axum::Router;
use axum::routing::get;

use super::{Cg, not_built};

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/sectors", get(not_built))
}
