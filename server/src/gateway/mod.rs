//! Client-facing HTTP: REST reads under `/v1`, the stream at `/v1/stream`, `/health`.

mod blocks;
mod error;
mod ip;
mod protocol;
mod rest;
mod ws;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderValue, Method};
use axum::routing::get;
use desk_model::{Book, FundingRate, Market, Ticker, Venue, VenueId};
use tokio::sync::{Semaphore, watch};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::Config;
use crate::cache::TtlCache;
use crate::history::History;
use crate::hub::Hub;

/// Upstream REST results shared by all clients for this long.
const MARKETS_TTL: Duration = Duration::from_secs(60);
const TICKERS_TTL: Duration = Duration::from_secs(2);
const BOOK_TTL: Duration = Duration::from_secs(1);
/// Rates settle hourly. A Pacifica miss walks every page of the market's history (~9 credits
/// each), so keep it a while.
const FUNDING_TTL: Duration = Duration::from_secs(600);

pub struct State {
    pub hub: Arc<Hub>,
    pub venues: HashMap<VenueId, Arc<dyn Venue>>,
    pub history: Arc<History>,
    /// One permit per open stream (`MAX_SESSIONS`).
    pub sessions: Arc<Semaphore>,
    /// `MAX_SESSIONS_PER_IP`.
    ips: Arc<ip::IpSlots>,
    trust_proxy: bool,
    /// Flips to true on shutdown: streams close with "going away" so clients reconnect.
    pub shutdown: watch::Receiver<bool>,
    markets: TtlCache<VenueId, Vec<Market>>,
    tickers: TtlCache<VenueId, Vec<Ticker>>,
    books: TtlCache<(VenueId, String), Book>,
    /// Everything the venue returns; requests filter their range from it.
    funding: TtlCache<(VenueId, String), Vec<FundingRate>>,
    /// On-demand candle history (`/v1/history/candles`), in memory with a TTL.
    blocks: Arc<blocks::Blocks>,
}

impl State {
    pub fn new(
        hub: Arc<Hub>,
        venues: &[Arc<dyn Venue>],
        history: Arc<History>,
        cfg: &Config,
        shutdown: watch::Receiver<bool>,
    ) -> Self {
        let blocks = Arc::new(blocks::Blocks::new());
        tokio::spawn(blocks::sweep_loop(blocks.clone()));
        Self {
            blocks,
            hub,
            venues: venues.iter().map(|v| (v.id(), v.clone())).collect(),
            history,
            sessions: Arc::new(Semaphore::new(cfg.max_sessions)),
            ips: ip::IpSlots::new(cfg.max_sessions_per_ip),
            trust_proxy: cfg.trust_proxy,
            shutdown,
            markets: TtlCache::new(MARKETS_TTL),
            tickers: TtlCache::new(TICKERS_TTL),
            books: TtlCache::new(BOOK_TTL),
            funding: TtlCache::new(FUNDING_TTL),
        }
    }
}

pub fn router(state: Arc<State>, cors_origins: &[String]) -> Router {
    let origins: Vec<HeaderValue> = cors_origins.iter().filter_map(|o| o.parse().ok()).collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([Method::GET]);
    Router::new()
        .route("/health", get(rest::health))
        .route("/v1/markets", get(rest::markets))
        .route("/v1/tickers", get(rest::tickers))
        .route("/v1/book", get(rest::book))
        .route("/v1/candles", get(rest::candles))
        .route("/v1/funding", get(rest::funding))
        .route("/v1/history/candles", get(rest::history_candles))
        .route("/v1/history/funding", get(rest::history_funding))
        .route("/v1/stream", get(ws::upgrade))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
