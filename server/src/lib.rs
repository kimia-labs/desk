//! desk-server: the central Desk backend (P0: market data).
//!
//! venues ──Venue::run──▶ ingest ──▶ hub (topics, snapshots) ──broadcast──▶ ws sessions
//!                           └──▶ history (Postgres candles) ◀── REST /v1/candles
//!
//! Orders never pass through here: clients sign and send them to venues directly.

pub mod config;

mod cache;
mod coingecko;
mod gateway;
mod history;
mod hub;
mod ingest;
mod venues;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::connect_info::IntoMakeServiceWithConnectInfo;
use desk_model::Venue;
use tokio::sync::watch;

pub use config::Config;
pub use history::History;
pub use venues::from_config as venues;

/// Streamed candles are written to Postgres this often.
const HISTORY_FLUSH_EVERY: Duration = Duration::from_secs(5);

pub struct Server {
    pub router: Router,
    pub history: Arc<History>,
    shutdown: Arc<watch::Sender<bool>>,
}

impl Server {
    /// Starts the venue streams and the history writer. Call inside a Tokio runtime.
    pub fn start(mut venues: Vec<Arc<dyn Venue>>, history: History, cfg: &Config) -> Self {
        let cg = coingecko::CoinGecko::from_config(cfg);
        if let Some(cg) = &cg {
            cg.spawn_upkeep();
            venues.push(Arc::new(coingecko::SpotVenue::new(cg.clone())));
        }
        let ids: Vec<_> = venues.iter().map(|v| v.id()).collect();
        let hub = hub::Hub::new(&ids);
        let history = Arc::new(history);
        ingest::start(&venues, hub.clone(), history.clone());
        if let Some(cg) = &cg {
            tokio::spawn(coingecko::launches::run(
                cg.clone(),
                hub.clone(),
                history.clone(),
            ));
            tokio::spawn(coingecko::launches::run_graduates(cg.clone(), hub.clone()));
            tokio::spawn(coingecko::stream::pool_stats(cg.clone(), hub.clone()));
            tokio::spawn(coingecko::funding::record(cg.clone(), history.clone()));
        }
        tokio::spawn(flush_history(history.clone()));
        let (shutdown, stopping) = watch::channel(false);
        let state = gateway::State::new(hub, &venues, history.clone(), cg, cfg, stopping);
        Self {
            router: gateway::router(Arc::new(state), cfg),
            history,
            shutdown: Arc::new(shutdown),
        }
    }

    /// What `axum::serve` runs: the router plus each connection's peer address (per-IP limits).
    pub fn app(&self) -> IntoMakeServiceWithConnectInfo<Router, SocketAddr> {
        self.router
            .clone()
            .into_make_service_with_connect_info::<SocketAddr>()
    }

    /// Tells open streams to close ("going away") so clients reconnect elsewhere.
    pub fn stopper(&self) -> impl Fn() + Send + 'static {
        let tx = self.shutdown.clone();
        move || {
            let _ = tx.send(true);
        }
    }
}

async fn flush_history(history: Arc<History>) {
    if !history.enabled() {
        return;
    }
    let mut tick = tokio::time::interval(HISTORY_FLUSH_EVERY);
    loop {
        tick.tick().await;
        if let Err(e) = history.flush().await {
            tracing::warn!(error = %e, "candle history flush failed; will retry");
        }
    }
}
