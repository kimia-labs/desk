//! REST reads. Upstream calls go through short shared caches (see `State`).

use std::collections::HashMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State as Ext};
use desk_model::{Book, Candle, FundingRate, Market, Ticker, Venue, VenueId, VenueStatus};
use serde::{Deserialize, Serialize};

use super::State;
use super::error::ApiError;
use crate::coingecko::CgHealth;
use crate::history::step_for;
use crate::hub::market_id;

type S = Ext<Arc<State>>;
/// Query params; a rejection becomes an `ErrorDto` 400 instead of axum's plain text.
type Q<T> = Result<Query<T>, QueryRejection>;
type Reply<T> = Result<Json<T>, ApiError>;

/// Longest candle request, in bars: a year of 1h bars (the chart's "1y"). Venues are asked in
/// chunks under their own caps; longer ranges use `/v1/history/candles` pages.
const MAX_BARS: i64 = 10_000;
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
    /// Absent when CoinGecko is off.
    #[serde(skip_serializing_if = "Option::is_none")]
    coingecko: Option<CgHealth>,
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
        coingecko: st.cg.as_ref().map(|cg| cg.health()),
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
    let step = interval_step(q.venue, &q.interval)?;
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
    Ok(Json(
        funding_in(&st, q.venue, &q.symbol, q.from, q.to).await?,
    ))
}

/// A market's whole funding history (cached, see `FUNDING_TTL`), filtered to `[from, to]` ms.
async fn funding_in(
    st: &State,
    venue_id: VenueId,
    symbol: &str,
    from: i64,
    to: i64,
) -> Result<Vec<FundingRate>, ApiError> {
    let v = venue(st, venue_id)?;
    let all = st
        .funding
        .get_or_fetch((venue_id, symbol.to_owned()), || {
            v.funding_history(symbol, 0, i64::MAX)
        })
        .await?;
    Ok(all
        .into_iter()
        .filter(|r| (from..=to).contains(&r.time))
        .collect())
}

/// Most rows one history page returns (and the default).
pub const HISTORY_PAGE: i64 = 10_000;

#[derive(Deserialize)]
pub struct HistoryCandleQuery {
    venue: VenueId,
    symbol: String,
    interval: String,
    /// Unix seconds, inclusive.
    from: i64,
    to: i64,
    limit: Option<i64>,
}

#[derive(Deserialize)]
pub struct HistoryFundingQuery {
    venue: VenueId,
    symbol: String,
    /// Unix ms, inclusive.
    from: i64,
    to: i64,
    /// Rows per page.
    limit: Option<i64>,
}

/// One page of history. `next`: pass as `from` for the following page; absent = done.
#[derive(Serialize)]
pub struct Page<T> {
    pub rows: Vec<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<i64>,
}

fn interval_step(venue: VenueId, interval: &str) -> Result<i64, ApiError> {
    step_for(venue, interval).ok_or_else(|| ApiError::bad_request("bad interval"))
}

fn page_limit(limit: Option<i64>) -> Result<i64, ApiError> {
    match limit.unwrap_or(HISTORY_PAGE) {
        n @ 1..=HISTORY_PAGE => Ok(n),
        _ => Err(ApiError::bad_request(format!(
            "limit must be 1..={HISTORY_PAGE}"
        ))),
    }
}

/// Bars for backtests, fetched on demand (not stored): any range, `limit` bars per page.
pub async fn history_candles(Ext(st): S, q: Q<HistoryCandleQuery>) -> Reply<Page<Candle>> {
    let Query(q) = q?;
    check_symbol(&q.symbol)?;
    let step = interval_step(q.venue, &q.interval)?;
    let limit = page_limit(q.limit)?;
    if q.to < q.from {
        return Err(ApiError::bad_request("range must be ordered"));
    }
    let end = q.to.min(q.from.saturating_add((limit - 1) * step));
    let v = venue(&st, q.venue)?;
    let rows = st
        .blocks
        .candles(v.as_ref(), &q.symbol, &q.interval, step, q.from, end)
        .await?;
    Ok(Json(Page {
        rows,
        next: (end < q.to).then_some(end + step),
    }))
}

/// Funding for backtests: any range, `limit` rows per page (no empty pages before listing).
pub async fn history_funding(Ext(st): S, q: Q<HistoryFundingQuery>) -> Reply<Page<FundingRate>> {
    let Query(q) = q?;
    check_symbol(&q.symbol)?;
    let limit = page_limit(q.limit)? as usize;
    if q.to < q.from {
        return Err(ApiError::bad_request("range must be ordered"));
    }
    let mut rows = funding_in(&st, q.venue, &q.symbol, q.from, q.to).await?;
    let next = rows.get(limit).map(|r| r.time);
    rows.truncate(limit);
    Ok(Json(Page { rows, next }))
}
