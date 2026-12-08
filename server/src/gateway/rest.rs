//! REST reads. Upstream calls go through short shared caches (see `State`).

use std::collections::HashMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State as Ext};
use desk_model::{
    Book, Candle, FundingRate, Market, PredictionEvent, Ticker, Venue, VenueId, VenueStatus,
};
use serde::{Deserialize, Serialize};

use super::State;
use super::error::ApiError;
use crate::history::interval_secs;
use crate::hub::market_id;

type S = Ext<Arc<State>>;
/// Query params; a rejection becomes an `ErrorDto` 400 instead of axum's plain text.
type Q<T> = Result<Query<T>, QueryRejection>;
type Reply<T> = Result<Json<T>, ApiError>;

/// Longest candle request, in bars.
const MAX_BARS: i64 = 5_000;
pub const MAX_SYMBOL_LEN: usize = 64;

#[derive(Deserialize)]
pub struct VenueQuery {
    venue: VenueId,
}

#[derive(Deserialize)]
pub struct MarketQuery {
    venue: VenueId,
    symbol: String,
}

#[derive(Deserialize)]
pub struct CandleQuery {
    venue: VenueId,
    symbol: String,
    interval: String,
    /// Unix seconds, inclusive.
    from: i64,
    to: i64,
}

#[derive(Deserialize)]
pub struct FundingQuery {
    venue: VenueId,
    symbol: String,
    /// Unix ms, inclusive.
    from: i64,
    to: i64,
}

#[derive(Serialize)]
pub struct Health {
    status: &'static str,
    /// "ok" | "down" | "off" (no DATABASE_URL).
    db: &'static str,
    /// Every served venue; null = idle (no client has asked for its data yet).
    venues: HashMap<VenueId, Option<VenueStatus>>,
}

fn venue(st: &State, id: VenueId) -> Result<&Arc<dyn Venue>, ApiError> {
    st.venues
        .get(&id)
        .ok_or_else(|| ApiError::bad_request(format!("venue {} not served", id.as_str())))
}

fn check_symbol(symbol: &str) -> Result<(), ApiError> {
    if symbol.is_empty() || symbol.len() > MAX_SYMBOL_LEN {
        return Err(ApiError::bad_request("bad symbol"));
    }
    Ok(())
}

pub async fn health(Ext(st): S) -> Json<Health> {
    let db = match (st.history.enabled(), st.history.healthy().await) {
        (false, _) => "off",
        (true, true) => "ok",
        (true, false) => "down",
    };
    let known = st.hub.statuses();
    let venues = st
        .venues
        .keys()
        .map(|v| (*v, known.get(v).copied()))
        .collect();
    Json(Health {
        status: "ok",
        db,
        venues,
    })
}

pub async fn markets(Ext(st): S, q: Q<VenueQuery>) -> Reply<Vec<Market>> {
    let Query(q) = q?;
    let v = venue(&st, q.venue)?;
    Ok(Json(
        st.markets.get_or_fetch(q.venue, || v.markets()).await?,
    ))
}

pub async fn tickers(Ext(st): S, q: Q<VenueQuery>) -> Reply<Vec<Ticker>> {
    let Query(q) = q?;
    let v = venue(&st, q.venue)?;
    Ok(Json(
        st.tickers.get_or_fetch(q.venue, || v.tickers()).await?,
    ))
}

pub async fn events(Ext(st): S) -> Reply<Vec<PredictionEvent>> {
    let id = VenueId::JupiterPredict;
    let v = venue(&st, id)?;
    Ok(Json(st.events.get_or_fetch(id, || v.events()).await?))
}

pub async fn book(Ext(st): S, q: Q<MarketQuery>) -> Reply<Book> {
    let Query(q) = q?;
    check_symbol(&q.symbol)?;
    if let Some(b) = st.hub.latest_book(q.venue, &q.symbol) {
        return Ok(Json(b));
    }
    let v = venue(&st, q.venue)?;
    let key = (q.venue, q.symbol.clone());
    Ok(Json(
        st.books.get_or_fetch(key, || v.book(&q.symbol)).await?,
    ))
}

pub async fn candles(Ext(st): S, q: Q<CandleQuery>) -> Reply<Vec<Candle>> {
    let Query(q) = q?;
    check_symbol(&q.symbol)?;
    let step = interval_secs(&q.interval).ok_or_else(|| ApiError::bad_request("bad interval"))?;
    if q.to < q.from || (q.to - q.from) / step > MAX_BARS {
        return Err(ApiError::bad_request(format!(
            "range must be ordered and at most {MAX_BARS} bars"
        )));
    }
    let v = venue(&st, q.venue)?;
    let id = market_id(q.venue, &q.symbol);
    let bars = st
        .history
        .candles(v.as_ref(), &id, &q.symbol, &q.interval, q.from, q.to)
        .await?;
    Ok(Json(bars))
}

/// Settled funding rates in `[from, to]` (unix ms), oldest first.
pub async fn funding(Ext(st): S, q: Q<FundingQuery>) -> Reply<Vec<FundingRate>> {
    let Query(q) = q?;
    check_symbol(&q.symbol)?;
    if q.to < q.from {
        return Err(ApiError::bad_request("range must be ordered"));
    }
    let v = venue(&st, q.venue)?;
    let key = (q.venue, q.symbol.clone());
    let all = st
        .funding
        .get_or_fetch(key, || v.funding_history(&q.symbol, 0, i64::MAX))
        .await?;
    let range = q.from..=q.to;
    Ok(Json(
        all.into_iter()
            .filter(|r| range.contains(&r.time))
            .collect(),
    ))
}
