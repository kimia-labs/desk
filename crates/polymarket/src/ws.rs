//! Market WebSocket: keeps a local book per wanted token and emits [`WsEvent`]s.
//!
//! Protocol (verified live 2026-12-08): subscribe on connect, add/remove ids on the open
//! socket, text `PING` every 10s (server answers `PONG`). The first message is a JSON array of
//! book snapshots; later messages are objects (sometimes arrays) tagged by `event_type`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

use desk_model::OrderSide;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, interval_at, sleep};
use tokio_tungstenite::tungstenite::Message;

use crate::book::{Book, LocalBook, RawBook};
use crate::http::num;

pub const WS_URL: &str = "wss://ws-subscriptions-clob.polymarket.com/ws/market";
/// Per-connection id cap (the real limit is undocumented). Ids beyond it are dropped + logged.
pub const MAX_IDS: usize = 500;
const PING_EVERY: Duration = Duration::from_secs(10);
/// No message (not even `PONG`) for this long: the socket is dead, reconnect.
const DEAD_AFTER: Duration = Duration::from_secs(30);
const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);
/// Levels per side in emitted books.
const DEPTH: usize = 50;

#[derive(Debug, Clone, PartialEq)]
pub enum WsEvent {
    /// Socket open and subscribed. Books follow.
    Connected,
    /// Socket lost; reconnecting with backoff. Books are stale until the next snapshot.
    Disconnected,
    /// Top 50 levels per side, after each snapshot and after each delta message.
    Book(Book),
    /// `side` as Polymarket reports it for the trade.
    Trade {
        token: String,
        price: f64,
        size: f64,
        side: OrderSide,
        ts_ms: i64,
    },
}

/// Runs until the `wanted` sender or the event receiver is dropped. Spawn it as a task.
/// Idle (no socket) while `wanted` is empty.
pub async fn market_stream(
    url: String,
    mut wanted: watch::Receiver<HashSet<String>>,
    tx: mpsc::Sender<WsEvent>,
) {
    let mut backoff = BACKOFF_MIN;
    loop {
        if wanted.wait_for(|w| !w.is_empty()).await.is_err() {
            return;
        }
        match session(&url, &mut wanted, &tx).await {
            Exit::Done => return,
            Exit::Reconnect { connected, healthy } => {
                if connected && tx.send(WsEvent::Disconnected).await.is_err() {
                    return;
                }
                if healthy {
                    backoff = BACKOFF_MIN;
                }
                tracing::info!(?backoff, "polymarket ws: reconnecting");
                tokio::select! {
                    _ = sleep(backoff) => {}
                    _ = tx.closed() => return,
                    r = wanted.changed() => if r.is_err() { return },
                }
                backoff = (backoff * 2).min(BACKOFF_MAX);
            }
        }
    }
}

enum Exit {
    Done,
    Reconnect { connected: bool, healthy: bool },
}

async fn session(
    url: &str,
    wanted: &mut watch::Receiver<HashSet<String>>,
    tx: &mpsc::Sender<WsEvent>,
) -> Exit {
    let failed = Exit::Reconnect {
        connected: false,
        healthy: false,
    };
    let ws = match tokio_tungstenite::connect_async(url).await {
        Ok((ws, _)) => ws,
        Err(e) => {
            tracing::warn!(%e, "polymarket ws: connect failed");
            return failed;
        }
    };
    let (mut w, mut r) = ws.split();
    let mut subscribed = capped(&wanted.borrow_and_update());
    let hello = json!({"assets_ids": subscribed, "type": "market", "custom_feature_enabled": true});
    if w.send(Message::text(hello.to_string())).await.is_err() {
        return failed;
    }
    if tx.send(WsEvent::Connected).await.is_err() {
        return Exit::Done;
    }

    let mut books: HashMap<String, LocalBook> = HashMap::new();
    let mut got_any = false;
    let mut last_msg = Instant::now();
    let mut ping = interval_at(Instant::now() + PING_EVERY, PING_EVERY);
    let lost = |healthy| Exit::Reconnect {
        connected: true,
        healthy,
    };
    loop {
        tokio::select! {
            ch = wanted.changed() => {
                if ch.is_err() {
                    return Exit::Done;
                }
                let next = capped(&wanted.borrow_and_update());
                for (op, ids) in [
                    ("unsubscribe", subscribed.difference(&next).collect::<Vec<_>>()),
                    ("subscribe", next.difference(&subscribed).collect()),
                ] {
                    if ids.is_empty() {
                        continue;
                    }
                    let m = json!({"operation": op, "assets_ids": ids});
                    if w.send(Message::text(m.to_string())).await.is_err() {
                        return lost(got_any);
                    }
                }
                books.retain(|t, _| next.contains(t));
                subscribed = next;
            }
            m = r.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    last_msg = Instant::now();
                    got_any = true;
                    for e in handle(t.as_str(), &subscribed, &mut books) {
                        if tx.send(e).await.is_err() {
                            return Exit::Done;
                        }
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return lost(got_any),
                Some(Ok(_)) => last_msg = Instant::now(), // ws-level ping/pong
            },
            _ = ping.tick() => {
                if last_msg.elapsed() > DEAD_AFTER {
                    tracing::warn!("polymarket ws: no message for {DEAD_AFTER:?}");
                    return lost(got_any);
                }
                if w.send(Message::text("PING")).await.is_err() {
                    return lost(got_any);
                }
            }
            _ = tx.closed() => return Exit::Done,
        }
    }
}

/// Sorted, at most [`MAX_IDS`].
fn capped(wanted: &HashSet<String>) -> BTreeSet<String> {
    if wanted.len() > MAX_IDS {
        tracing::warn!(
            wanted = wanted.len(),
            "polymarket ws: over {MAX_IDS} ids, extra ids dropped"
        );
    }
    let mut all: Vec<&String> = wanted.iter().collect();
    all.sort();
    all.into_iter().take(MAX_IDS).cloned().collect()
}

#[derive(Deserialize)]
struct RawChange {
    asset_id: String,
    price: String,
    size: String,
    side: String,
}

#[derive(Deserialize)]
#[serde(tag = "event_type", rename_all = "snake_case")]
enum Msg {
    Book(RawBook),
    PriceChange {
        price_changes: Vec<RawChange>,
        #[serde(default)]
        timestamp: String,
    },
    LastTradePrice {
        asset_id: String,
        price: String,
        size: String,
        side: String,
        #[serde(default)]
        timestamp: String,
    },
    MarketResolved {
        #[serde(default)]
        market: String,
    },
    /// `best_bid_ask`, `tick_size_change`, `new_market`, future types.
    #[serde(other)]
    Other,
}

fn side(s: &str) -> Option<OrderSide> {
    match s {
        "BUY" => Some(OrderSide::Buy),
        "SELL" => Some(OrderSide::Sell),
        _ => None,
    }
}

/// One socket text frame -> events. Books are emitted once per frame per touched token.
fn handle(
    text: &str,
    subscribed: &BTreeSet<String>,
    books: &mut HashMap<String, LocalBook>,
) -> Vec<WsEvent> {
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return vec![]; // "PONG"
    };
    let msgs = match v {
        Value::Array(a) => a,
        v => vec![v],
    };
    let mut out = vec![];
    let mut touched = BTreeSet::new();
    for m in msgs {
        match serde_json::from_value::<Msg>(m) {
            Ok(Msg::Book(raw)) => match raw.parse() {
                Ok(b) if subscribed.contains(&b.token) => {
                    books
                        .entry(b.token.clone())
                        .or_insert_with(|| LocalBook::new(b.token.clone()))
                        .snapshot(&b);
                    touched.insert(b.token);
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(%e, "polymarket ws: bad book"),
            },
            Ok(Msg::PriceChange {
                price_changes,
                timestamp,
            }) => {
                let ts = timestamp.parse().unwrap_or(0);
                for c in price_changes {
                    // Deltas before the token's snapshot are dropped; the snapshot covers them.
                    let Some(lb) = books.get_mut(&c.asset_id) else {
                        continue;
                    };
                    if let (Ok(p), Ok(s), Some(sd)) = (num(&c.price), num(&c.size), side(&c.side)) {
                        lb.apply(sd, p, s, ts);
                        touched.insert(c.asset_id);
                    }
                }
            }
            Ok(Msg::LastTradePrice {
                asset_id,
                price,
                size,
                side: sd,
                timestamp,
            }) if subscribed.contains(&asset_id) => {
                if let (Ok(price), Ok(size), Some(side)) = (num(&price), num(&size), side(&sd)) {
                    out.push(WsEvent::Trade {
                        token: asset_id,
                        price,
                        size,
                        side,
                        ts_ms: timestamp.parse().unwrap_or(0),
                    });
                }
            }
            Ok(Msg::MarketResolved { market }) => {
                tracing::info!(market, "polymarket ws: market resolved");
            }
            Ok(_) => {}
            Err(e) => tracing::debug!(%e, "polymarket ws: unparsed message"),
        }
    }
    out.extend(
        touched
            .into_iter()
            .map(|t| WsEvent::Book(books[&t].top(DEPTH))),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Level;
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    const SNAPSHOT: &str = include_str!("../tests/fixtures/ws_snapshot.json");
    const EVENTS: &str = include_str!("../tests/fixtures/ws_events.jsonl");
    const A: &str = "8077351031134730167836761678618167504307708651130165095377248922919635337796";
    const B: &str = "42865728742506860386768556888821101266630139112044622335353850919229585308601";

    fn lv(price: f64, size: f64) -> Level {
        Level { price, size }
    }

    fn book(e: WsEvent) -> Book {
        match e {
            WsEvent::Book(b) => b,
            e => panic!("want book, got {e:?}"),
        }
    }

    #[test]
    fn handle_replays_fixtures() {
        let subs: BTreeSet<String> = [A, B].map(String::from).into();
        let mut books = HashMap::new();
        let ev = handle(SNAPSHOT, &subs, &mut books);
        assert_eq!(ev.len(), 2);
        let a = book(ev[1].clone());
        assert_eq!(a.token, A);
        assert_eq!(a.best_bid(), Some(lv(0.987, 1037.9)));
        assert_eq!(a.best_ask(), Some(lv(0.989, 3853.5)));
        assert!(a.bids.iter().any(|l| l.price == 0.589));

        let lines: Vec<&str> = EVENTS.lines().collect();
        // price_change: removes A bid 0.589 and B ask 0.411.
        let ev = handle(lines[0], &subs, &mut books);
        let (b, a) = (book(ev[0].clone()), book(ev[1].clone()));
        assert!(!a.bids.iter().any(|l| l.price == 0.589));
        assert!(!b.asks.iter().any(|l| l.price == 0.411));
        // price_change: adds A bid 0.623 and B ask 0.377, sides stay ordered.
        let ev = handle(lines[1], &subs, &mut books);
        let (b, a) = (book(ev[0].clone()), book(ev[1].clone()));
        assert!(a.bids.contains(&lv(0.623, 104.0)));
        assert!(b.asks.contains(&lv(0.377, 104.0)));
        assert!(a.bids.windows(2).all(|w| w[0].price > w[1].price));
        assert!(b.asks.windows(2).all(|w| w[0].price < w[1].price));
        assert_eq!(a.best_bid(), Some(lv(0.987, 1037.9)));
        assert_eq!(b.best_ask(), Some(lv(0.013, 1037.9)));
        assert_eq!(a.ts_ms, 1796733217322);
        // best_bid_ask: ignored.
        assert!(handle(lines[2], &subs, &mut books).is_empty());
        // last_trade_price.
        assert_eq!(
            handle(lines[3], &subs, &mut books),
            vec![WsEvent::Trade {
                token: B.into(),
                price: 0.013,
                size: 230.769231,
                side: OrderSide::Buy,
                ts_ms: 1796733223514
            }]
        );
        // Later full snapshot (no tick_size) replaces B, keeps its tick.
        let b = book(handle(lines[4], &subs, &mut books).remove(0));
        assert_eq!(b.bids, vec![lv(0.011, 3853.5), lv(0.01, 15015.63)]);
        assert_eq!(b.asks, vec![lv(0.013, 807.13), lv(0.014, 41690.51)]);
        assert_eq!(b.tick_size, Some(0.001));

        for junk in [
            "PONG",
            "",
            r#"{"event_type":"tick_size_change","asset_id":"x"}"#,
            r#"{"event_type":"something_new"}"#,
            r#"{"no_type":1}"#,
        ] {
            assert!(handle(junk, &subs, &mut books).is_empty(), "{junk}");
        }
        // Unsubscribed tokens are ignored.
        let none = BTreeSet::new();
        assert!(handle(SNAPSHOT, &none, &mut HashMap::new()).is_empty());
    }

    #[test]
    fn caps_ids() {
        let many: HashSet<String> = (0..MAX_IDS + 7).map(|i| format!("{i:04}")).collect();
        let c = capped(&many);
        assert_eq!(c.len(), MAX_IDS);
        assert_eq!(c.first().unwrap(), "0000");
    }

    /// Next JSON text frame from the client, skipping `PING`. None once the client is gone.
    async fn next_json(
        ws: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    ) -> Option<Value> {
        loop {
            match ws.next().await? {
                Ok(Message::Text(t)) if t.as_str() != "PING" => {
                    return Some(serde_json::from_str(t.as_str()).unwrap());
                }
                Ok(_) => {}
                Err(_) => return None,
            }
        }
    }

    #[tokio::test]
    async fn fake_server_snapshot_delta_reconnect_resubscribe() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", l.local_addr().unwrap());
        // Everything the client sends, per connection.
        let (got_tx, mut got) = mpsc::unbounded_channel::<(usize, Value)>();
        tokio::spawn(async move {
            for conn in 0..2 {
                let (sock, _) = l.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
                got_tx
                    .send((conn, next_json(&mut ws).await.unwrap()))
                    .unwrap();
                if conn == 0 {
                    ws.send(Message::text(SNAPSHOT)).await.unwrap();
                    let delta = EVENTS.lines().next().unwrap();
                    ws.send(Message::text(delta)).await.unwrap();
                    got_tx
                        .send((conn, next_json(&mut ws).await.unwrap()))
                        .unwrap();
                    // Dropping `ws` here kills the connection.
                } else {
                    while next_json(&mut ws).await.is_some() {}
                }
            }
        });

        let (want_tx, want_rx) = watch::channel::<HashSet<String>>([A, B].map(String::from).into());
        let (ev_tx, mut ev) = mpsc::channel(64);
        let task = tokio::spawn(market_stream(url, want_rx, ev_tx));
        let t = Duration::from_secs(5);
        let mut recv = async || timeout(t, ev.recv()).await.unwrap().unwrap();

        let (conn, hello) = timeout(t, got.recv()).await.unwrap().unwrap();
        assert_eq!(conn, 0);
        assert_eq!(hello["type"], "market");
        assert_eq!(hello["custom_feature_enabled"], true);
        assert_eq!(hello["assets_ids"], json!([B, A]));

        assert_eq!(recv().await, WsEvent::Connected);
        assert_eq!(book(recv().await).token, B);
        let a = book(recv().await);
        assert!(a.bids.iter().any(|l| l.price == 0.589));
        // After the delta: both tokens re-emitted, level removed.
        let b = book(recv().await);
        assert!(!b.asks.iter().any(|l| l.price == 0.411));
        let a = book(recv().await);
        assert!(!a.bids.iter().any(|l| l.price == 0.589));
        assert_eq!(a.best_bid(), Some(lv(0.987, 1037.9)));

        // Add an id on the open socket: only the new one is sent.
        want_tx.send_modify(|w| {
            w.insert("C".into());
        });
        let (conn, diff) = timeout(t, got.recv()).await.unwrap().unwrap();
        assert_eq!(conn, 0);
        assert_eq!(diff, json!({"operation": "subscribe", "assets_ids": ["C"]}));

        // Server drops the socket: Disconnected, reconnect, resubscribe everything.
        assert_eq!(recv().await, WsEvent::Disconnected);
        let (conn, hello) = timeout(t, got.recv()).await.unwrap().unwrap();
        assert_eq!(conn, 1);
        assert_eq!(hello["assets_ids"], json!([B, A, "C"]));
        assert_eq!(recv().await, WsEvent::Connected);

        drop(want_tx);
        timeout(t, task).await.unwrap().unwrap();
    }
}
