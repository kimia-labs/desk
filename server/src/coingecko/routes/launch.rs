//! Slice 15 (#79): recorded launches.

use axum::Router;
use axum::routing::get;

use super::{Cg, not_built};

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/launches", get(not_built))
}
