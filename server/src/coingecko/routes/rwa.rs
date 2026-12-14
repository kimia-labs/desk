//! Slice 13 (#87): tokenized stocks / RWA premium.

use axum::Router;
use axum::routing::get;

use super::{Cg, not_built};

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/rwa", get(not_built))
}
