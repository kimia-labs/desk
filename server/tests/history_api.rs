//! `/v1/history/*`: on-demand pages from the venue, shared through the in-memory block cache.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use desk_model::{
    Book, Candle, Error, Event, FundingRate, Market, OrderRequest, OrderResult, Pubkey, Result,
    Signer, Subscription, Ticker, Venue, VenueAccount, VenueId,
};
use desk_server::{Config, History, Server};
use serde_json::Value;
use tokio::sync::{mpsc, watch};

const H: i64 = 3600;

/// Hourly bars and funding from `listing` on. Counts calls and checks the per-request cap.
struct Listed {
    listing: i64,
    candle_calls: AtomicUsize,
    funding_calls: AtomicUsize,
}

#[async_trait]
impl Venue for Listed {
    fn id(&self) -> VenueId {
        VenueId::Phoenix
    }
    async fn markets(&self) -> Result<Vec<Market>> {
        Ok(vec![])
    }
    async fn tickers(&self) -> Result<Vec<Ticker>> {
        Ok(vec![])
    }
    async fn book(&self, _: &str) -> Result<Book> {
        Err(Error::Other("unused".into()))
    }
    async fn candles(&self, _: &str, _: &str, from: i64, to: i64) -> Result<Vec<Candle>> {
        self.candle_calls.fetch_add(1, Ordering::SeqCst);
        assert!(
            (to - from) / H < 2_500,
            "one block = one venue request under its cap"
        );
        Ok((from.max(self.listing)..=to)
            .step_by(H as usize)
            .map(|t| Candle {
                time: t,
                open: 1.0,
                high: 1.0,
                low: 1.0,
                close: 1.0,
                volume: 1.0,
            })
            .collect())
    }
    async fn funding_history(&self, _: &str, from: i64, to: i64) -> Result<Vec<FundingRate>> {
        self.funding_calls.fetch_add(1, Ordering::SeqCst);
        let now = now_s() / H * H * 1000;
        Ok((self.listing * 1000..=now)
            .step_by(3_600_000)
            .filter(|t| (from..=to).contains(t))
            .map(|time| FundingRate { time, rate: 1e-4 })
            .collect())
    }
    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        Err(Error::NotOnboarded)
    }
    async fn run(
        &self,
        _: watch::Receiver<Vec<Subscription>>,
        _: mpsc::Sender<Event>,
    ) -> Result<()> {
        Ok(())
    }
    async fn place_order(&self, _: &OrderRequest, _: &dyn Signer) -> Result<OrderResult> {
        Err(Error::Other("unused".into()))
    }
    async fn cancel_order(&self, _: &str, _: &str, _: &dyn Signer) -> Result<()> {
        Err(Error::Other("unused".into()))
    }
    async fn order_status(&self, _: &Pubkey, _: &str) -> Result<Option<OrderResult>> {
        Err(Error::Other("unused".into()))
    }
}

fn now_s() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

async fn get(url: String) -> Value {
    reqwest::get(url).await.unwrap().json().await.unwrap()
}

/// Follows `next` to the end; returns (rows, pages).
async fn all_pages(base: &str, mut from: i64) -> (usize, usize) {
    let (mut rows, mut pages) = (0, 0);
    loop {
        let p = get(format!("{base}&from={from}")).await;
        rows += p["rows"].as_array().expect("rows").len();
        pages += 1;
        match p["next"].as_i64() {
            Some(n) => from = n,
            None => return (rows, pages),
        }
    }
}

#[tokio::test]
async fn pages_fetch_on_demand_and_share_cached_blocks() {
    let last = now_s() / H * H - H;
    let venue = Arc::new(Listed {
        listing: last - 5_999 * H, // 6000 hourly bars: more than two Phoenix requests
        candle_calls: AtomicUsize::new(0),
        funding_calls: AtomicUsize::new(0),
    });
    let cfg = Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        database_url: None,
        rpc_url: String::new(),
        pacifica_api_key: None,
        cors_origins: vec![],
        max_sessions: 2,
        max_sessions_per_ip: 20,
        trust_proxy: false,
        log_json: false,
        cg_api_key: None,
        cg_base_url: String::new(),
        cg_ws_url: String::new(),
        cg_rpm: 0,
        cg_daily_credits: 0,
        cg_funding_exchanges: vec![],
    };
    let server = Server::start(vec![venue.clone()], History::disabled(), &cfg);
    let listener = tokio::net::TcpListener::bind(cfg.bind).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = server.app();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let candles = format!(
        "http://{addr}/v1/history/candles?venue=phoenix&symbol=BTC&interval=1h&to={last}&limit=1000"
    );
    let (rows, pages) = all_pages(&candles, venue.listing).await;
    assert_eq!((rows, pages), (6_000, 6));
    let first_pass = venue.candle_calls.load(Ordering::SeqCst);
    assert!(
        first_pass <= 4,
        "aligned 2500-bar blocks, not one call per page: {first_pass}"
    );
    // A second backtest over the same range is served from memory.
    assert_eq!(all_pages(&candles, venue.listing).await, (6_000, 6));
    assert_eq!(venue.candle_calls.load(Ordering::SeqCst), first_pass);

    let funding = format!(
        "http://{addr}/v1/history/funding?venue=phoenix&symbol=BTC&to={}&limit=2000",
        last * 1000
    );
    assert_eq!(all_pages(&funding, venue.listing * 1000).await, (6_000, 3));
    assert_eq!(
        all_pages(&funding, 0).await,
        (6_000, 3),
        "no empty pages before listing"
    );
    assert_eq!(
        venue.funding_calls.load(Ordering::SeqCst),
        1,
        "whole history cached once"
    );

    let bad = get(format!("{candles}&from={last}&limit=0")).await;
    assert_eq!(bad["kind"], "rejected", "{bad}");
}
