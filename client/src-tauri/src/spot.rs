//! Slice 12 (#71): Jupiter spot quotes and swaps.

use desk_model::{OrderResult, Result, SpotQuote, SpotQuoteRequest};

use crate::app::App;

pub async fn quote(_app: &App, _req: SpotQuoteRequest) -> Result<SpotQuote> {
    Err(crate::not_built())
}

pub async fn swap(_app: &App, _quote_id: &str) -> Result<OrderResult> {
    Err(crate::not_built())
}
