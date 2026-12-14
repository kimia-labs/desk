//! End to end: a real server on a local port, a fake venue, real WebSocket and HTTP clients.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use desk_model::{
    Book, Candle, Error, Event, FundingRate, Market, OrderRequest, OrderResult, Pubkey, Result,
    Signer, Subscription, Ticker, Venue, VenueAccount, VenueId,
};
use desk_server::{Config, History, Server};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

#[derive(Default)]
struct Fake {
    /// Latest desired subscription set the server handed the venue.
    subs: Mutex<Vec<Subscription>>,
    market_calls: AtomicUsize,
}

fn ticker(market_id: String, last: f64) -> Ticker {
    Ticker {
        market_id,
        last,
        mark: None,
        change24h: 0.0,
        high24h: None,
        low24h: None,
        volume24h: None,
        open_interest_usd: None,
        funding_long: None,
        funding_short: None,
        index_price: None,
        next_funding_at: None,
        market_cap_usd: None,
        fdv_usd: None,
        liquidity_usd: None,
        updated_at: 0,
    }
}

#[async_trait]
impl Venue for Fake {
    fn id(&self) -> VenueId {
        VenueId::Pacifica
    }
    async fn markets(&self) -> Result<Vec<Market>> {
        self.market_calls.fetch_add(1, Ordering::SeqCst);
        Ok(vec![])
    }
    async fn tickers(&self) -> Result<Vec<Ticker>> {
        Ok(vec![])
    }
    async fn book(&self, _: &str) -> Result<Book> {
        Ok(Book {
            bids: vec![],
            asks: vec![],
            updated_at: 0,
        })
    }
    async fn candles(&self, _: &str, _: &str, from: i64, _: i64) -> Result<Vec<Candle>> {
        Ok(vec![Candle {
            time: from,
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            volume: 0.0,
        }])
    }
    async fn account(&self, _: &Pubkey) -> Result<VenueAccount> {
        Err(Error::NotOnboarded)
    }
    async fn funding_history(&self, _: &str, _: i64, _: i64) -> Result<Vec<FundingRate>> {
        Ok([1_000, 2_000, 3_000]
            .map(|time| FundingRate { time, rate: 0.0001 })
            .into())
    }
    /// Emits a ticker for every subscribed symbol every 10 ms.
    async fn run(
        &self,
        mut subs: watch::Receiver<Vec<Subscription>>,
        tx: mpsc::Sender<Event>,
    ) -> Result<()> {
        let mut n = 0.0;
        loop {
            let cur = subs.borrow_and_update().clone();
            *self.subs.lock().unwrap() = cur.clone();
            for s in &cur {
                if let Subscription::Ticker { symbol } = s {
                    n += 1.0;
                    let t = ticker(format!("pacifica:{symbol}"), n);
                    if tx.send(Event::Ticker(t)).await.is_err() {
                        return Ok(());
                    }
                }
            }
            tokio::select! {
                r = subs.changed() => if r.is_err() { return Ok(()) },
                () = tokio::time::sleep(Duration::from_millis(10)) => {}
            }
        }
    }
    async fn place_order(&self, _: &OrderRequest, _: &dyn Signer) -> Result<OrderResult> {
        Err(Error::Other("read only".into()))
    }
    async fn cancel_order(&self, _: &str, _: &str, _: &dyn Signer) -> Result<()> {
        Err(Error::Other("read only".into()))
    }
    async fn order_status(&self, _: &Pubkey, _: &str) -> Result<Option<OrderResult>> {
        Err(Error::Other("read only".into()))
    }
}

struct Rig {
    addr: std::net::SocketAddr,
    fake: Arc<Fake>,
    stop: Box<dyn Fn()>,
}

async fn rig() -> Rig {
    rig_with(|_| {}).await
}

async fn rig_with(tweak: impl FnOnce(&mut Config)) -> Rig {
    let mut cfg = Config {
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
    tweak(&mut cfg);
    let fake = Arc::new(Fake::default());
    let server = Server::start(vec![fake.clone()], History::disabled(), &cfg);
    let listener = tokio::net::TcpListener::bind(cfg.bind).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = server.app();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Rig {
        addr,
        fake,
        stop: Box::new(server.stopper()),
    }
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(addr: std::net::SocketAddr) -> Ws {
    tokio_tungstenite::connect_async(format!("ws://{addr}/v1/stream"))
        .await
        .unwrap()
        .0
}

/// Next server event of `type`, skipping others. Panics after 2 s.
async fn next_event(ws: &mut Ws, kind: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match ws.next().await.unwrap().unwrap() {
                Message::Text(t) => {
                    let batch: Vec<Value> = serde_json::from_str(&t).unwrap();
                    if let Some(e) = batch.into_iter().find(|e| e["type"] == kind) {
                        return e;
                    }
                }
                Message::Close(f) => panic!("closed: {f:?}"),
                _ => {}
            }
        }
    })
    .await
    .expect("event in time")
}

async fn close_code(ws: &mut Ws) -> CloseCode {
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Close(Some(f)))) => return f.code,
                Some(Ok(_)) => {}
                other => panic!("expected close frame, got {other:?}"),
            }
        }
    })
    .await
    .expect("close in time")
}

async fn eventually(what: &str, check: impl Fn() -> bool) {
    for _ in 0..200 {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

const SUB_SOL: &str =
    r#"{"op":"set","subs":[{"type":"ticker","venue":"pacifica","symbol":"SOL"}]}"#;

#[tokio::test]
async fn stream_delivers_subscribed_events_and_releases_on_disconnect() {
    let r = rig().await;
    let mut ws = connect(r.addr).await;
    ws.send(Message::text(SUB_SOL)).await.unwrap();
    let ev = next_event(&mut ws, "ticker").await;
    assert_eq!(ev["data"]["marketId"], "pacifica:SOL");
    assert_eq!(
        *r.fake.subs.lock().unwrap(),
        [Subscription::Ticker {
            symbol: "SOL".into()
        }]
    );

    drop(ws);
    let fake = r.fake.clone();
    eventually("venue unsubscribed", move || {
        fake.subs.lock().unwrap().is_empty()
    })
    .await;
}

#[tokio::test]
async fn two_clients_share_one_upstream_subscription() {
    let r = rig().await;
    let (mut a, mut b) = (connect(r.addr).await, connect(r.addr).await);
    a.send(Message::text(SUB_SOL)).await.unwrap();
    b.send(Message::text(SUB_SOL)).await.unwrap();
    next_event(&mut a, "ticker").await;
    next_event(&mut b, "ticker").await;
    a.send(Message::text(r#"{"op":"set","subs":[]}"#))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(r.fake.subs.lock().unwrap().len(), 1, "b still holds SOL");
    next_event(&mut b, "ticker").await;
}

#[tokio::test]
async fn bad_message_closes_with_policy_violation() {
    let r = rig().await;
    let mut ws = connect(r.addr).await;
    ws.send(Message::text("hello")).await.unwrap();
    assert_eq!(close_code(&mut ws).await, CloseCode::Policy);
}

#[tokio::test]
async fn shutdown_tells_clients_to_reconnect() {
    let r = rig().await;
    let mut ws = connect(r.addr).await;
    ws.send(Message::text(SUB_SOL)).await.unwrap();
    next_event(&mut ws, "ticker").await;
    (r.stop)();
    assert_eq!(close_code(&mut ws).await, CloseCode::Away);
}

#[tokio::test]
async fn stream_count_is_capped() {
    let r = rig().await; // max_sessions = 2
    let _a = connect(r.addr).await;
    let _b = connect(r.addr).await;
    let third = tokio_tungstenite::connect_async(format!("ws://{}/v1/stream", r.addr)).await;
    assert!(third.is_err(), "503 instead of an upgrade");
}

#[tokio::test]
async fn streams_per_address_are_capped_and_freed_on_close() {
    let r = rig_with(|c| {
        c.max_sessions = 10;
        c.max_sessions_per_ip = 1;
    })
    .await;
    let url = format!("ws://{}/v1/stream", r.addr);
    let first = connect(r.addr).await;
    match tokio_tungstenite::connect_async(&url).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status(), 429)
        }
        other => panic!("expected 429, got {:?}", other.map(|_| ())),
    }
    drop(first);
    // The slot frees once the server sees the close.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while tokio_tungstenite::connect_async(&url).await.is_err() {
        assert!(tokio::time::Instant::now() < deadline, "slot never freed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Minimal HTTP/1.1 GET → (status, body). Keeps the test free of an HTTP client crate.
async fn get(addr: std::net::SocketAddr, path: &str) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = String::new();
    s.read_to_string(&mut raw).await.unwrap();
    let status = raw[9..12].parse().unwrap();
    let body = raw
        .split_once("\r\n\r\n")
        .map(|(_, b)| b.to_owned())
        .unwrap_or_default();
    (status, body)
}

#[tokio::test]
async fn perp_1s_candles_rejected_rest() {
    let r = rig().await;
    for path in [
        "/v1/candles?venue=pacifica&symbol=SOL&interval=1s&from=60&to=120",
        "/v1/history/candles?venue=pacifica&symbol=SOL&interval=1s&from=60&to=120",
    ] {
        let (status, body) = get(r.addr, path).await;
        assert_eq!(status, 400, "{path}: {body}");
    }
}

#[tokio::test]
async fn rest_reads_are_cached_and_validated() {
    let r = rig().await;
    assert_eq!(get(r.addr, "/v1/markets?venue=pacifica").await.0, 200);
    assert_eq!(get(r.addr, "/v1/markets?venue=pacifica").await.0, 200);
    assert_eq!(
        r.fake.market_calls.load(Ordering::SeqCst),
        1,
        "second read served from cache"
    );

    let (status, body) = get(r.addr, "/v1/markets?venue=phoenix").await;
    assert_eq!(status, 400, "venue not served: {body}");
    assert!(
        body.contains(r#""kind":"rejected""#),
        "ErrorDto body: {body}"
    );
    // Unknown venue / missing params: still an ErrorDto, not axum's plain text.
    for path in ["/v1/markets?venue=nope", "/v1/book?venue=pacifica"] {
        let (status, body) = get(r.addr, path).await;
        assert_eq!(status, 400, "{path}: {body}");
        assert!(body.contains(r#""kind":"rejected""#), "{path}: {body}");
    }

    let (status, body) = get(
        r.addr,
        "/v1/candles?venue=pacifica&symbol=SOL&interval=1m&from=60&to=120",
    )
    .await;
    assert_eq!(
        (status, body.contains(r#""time":60"#)),
        (200, true),
        "{body}"
    );
    assert_eq!(
        get(
            r.addr,
            "/v1/candles?venue=pacifica&symbol=SOL&interval=7m&from=0&to=60"
        )
        .await
        .0,
        400
    );
    assert_eq!(
        get(
            r.addr,
            "/v1/candles?venue=pacifica&symbol=SOL&interval=1m&from=0&to=999999999"
        )
        .await
        .0,
        400
    );

    let (status, body) = get(
        r.addr,
        "/v1/funding?venue=pacifica&symbol=SOL&from=1500&to=3000",
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let times: Vec<i64> = serde_json::from_str::<Vec<Value>>(&body)
        .unwrap()
        .iter()
        .map(|r| r["time"].as_i64().unwrap())
        .collect();
    assert_eq!(times, [2_000, 3_000], "range filtered: {body}");
    assert_eq!(
        get(r.addr, "/v1/funding?venue=pacifica&symbol=SOL&from=2&to=1")
            .await
            .0,
        400
    );

    let (status, body) = get(r.addr, "/health").await;
    assert_eq!(status, 200);
    assert!(body.contains(r#""db":"off""#), "{body}");
    // Served venues are listed even before anyone asks for their data.
    assert!(
        body.contains(r#""venues":{"#) && body.contains("pacifica"),
        "{body}"
    );
}
