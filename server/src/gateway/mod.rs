//! Client-facing HTTP: REST reads under `/v1`, the stream at `/v1/stream`, `/health`.

mod blocks;
mod error;
pub(crate) use error::ApiError;
mod guard;
mod ip;
mod protocol;
mod rest;
mod ws;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::MatchedPath;
use axum::http::Request;
use axum::http::{HeaderName, HeaderValue, Method, header};
use axum::middleware;
use axum::routing::get;
use desk_model::{Book, FundingRate, Market, Ticker, Venue, VenueId};
use tokio::sync::{Semaphore, watch};
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::Config;
use crate::cache::TtlCache;
use crate::coingecko::{self, CoinGecko};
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
    /// None = CoinGecko off (no `CG_API_KEY`).
    pub cg: Option<Arc<CoinGecko>>,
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
        cg: Option<Arc<CoinGecko>>,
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
            cg,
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

pub fn router(state: Arc<State>, cfg: &Config) -> Router {
    let origins: Vec<HeaderValue> = cfg
        .cors_origins
        .iter()
        .filter_map(|o| o.parse().ok())
        .collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([Method::GET])
        .allow_headers([
            HeaderName::from_static(guard::CLIENT_HEADER),
            HeaderName::from_static("x-desk-prio"),
        ])
        .expose_headers([
            HeaderName::from_static(coingecko::OLD_HEADER),
            header::RETRY_AFTER,
        ]);
    let guard = Arc::new(guard::Guard {
        origins: cfg.cors_origins.clone(),
        loopback: cfg.bind.ip().is_loopback(),
    });
    let cg = state.cg.clone();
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
        .merge(coingecko::router(cg, state.history.pool().cloned()))
        .layer(middleware::from_fn_with_state(guard, guard::check))
        // outside the guard: preflights carry no custom headers
        .layer(cors)
        .layer(TraceLayer::new_for_http().make_span_with(request_span))
        .with_state(state)
}

/// The route template, never the URI: paths carry wallet addresses.
fn request_span<B>(req: &Request<B>) -> tracing::Span {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or("unmatched", MatchedPath::as_str);
    tracing::debug_span!("request", method = %req.method(), route)
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::Mutex;

    use super::*;
    use crate::coingecko::fake::Fake;
    use crate::{History, Server};

    #[derive(Clone, Default)]
    struct Logs(Arc<Mutex<Vec<u8>>>);

    impl Write for Logs {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn wallet_address_never_logged() {
        const WALLET: &str = "BbiDBH2wtancNy9d26bP79g1HaoKCrgR3bMA5UKrNKxo";
        let logs = Logs::default();
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("desk_server=trace,tower_http=trace")
            .with_writer(move || writer.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        let fake = Fake::start().await;
        let cfg = Config::from_lookup(|name| match name {
            "CG_API_KEY" => Some("test".into()),
            "CG_BASE_URL" => Some(fake.url.clone()),
            _ => None,
        })
        .unwrap();
        let server = Server::start(vec![], History::disabled(), &cfg);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, server.app()).await });

        let client = reqwest::Client::new();
        for route in ["holdings", "pnl"] {
            let res = client
                .get(format!("{url}/v1/cg/wallets/{WALLET}/{route}"))
                .header(guard::CLIENT_HEADER, "desk")
                .send()
                .await;
            assert!(res.is_ok());
        }
        let printed = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        assert!(
            printed.contains("/v1/cg/wallets/{address}/pnl"),
            "{printed}"
        );
        assert!(!printed.contains(WALLET), "{printed}");
    }
}
