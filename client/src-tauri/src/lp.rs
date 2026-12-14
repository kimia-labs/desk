//! Slice 23 (#85): Orca LP positions of the connected wallet.

use desk_model::{LpPosition, Result};

use crate::app::App;

pub async fn positions(_app: &App) -> Result<Vec<LpPosition>> {
    Err(crate::not_built())
}
