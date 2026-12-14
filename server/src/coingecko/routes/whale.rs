//! Slice 4 (#78): pool trades for whale alerts.

use axum::Router;
use axum::routing::get;

use super::{Cg, not_built};

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/pools/{pool}/trades", get(not_built))
}
