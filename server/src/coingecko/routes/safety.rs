//! Slice 19 (#68): token safety.

use axum::Router;
use axum::routing::get;

use super::{Cg, not_built};

pub fn routes() -> Router<Cg> {
    Router::new().route("/v1/cg/tokens/{mint}/safety", get(not_built))
}
