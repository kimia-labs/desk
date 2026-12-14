//! Slice 18 (#91): trending pools.

use axum::Router;
use axum::routing::get;

use super::{Cg, not_built};

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/pools/trending", get(not_built))
}
