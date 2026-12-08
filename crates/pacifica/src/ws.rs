//! WebSocket stream: subscription diffing, JSON ping, stale/dead detection,
//! jittered reconnect, `li` stale-drop, full-snapshot Book/Account events.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::time::Duration;

use desk_model::{Event, Market, Pubkey, Result, Subscription, VenueId, VenueStatus};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, interval, sleep};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

use crate::Pacifica;
use crate::parse::{self, AccountState};

/// Server drops a socket 60s after the client's last send; ping well inside that.
const PING_EVERY: Duration = Duration::from_secs(25);
/// Book ticks every ~250ms, prices every ~1–3s: silence this long means stale.
const STALE_AFTER: Duration = Duration::from_secs(5);
/// Pongs alone arrive every 25s; past this the socket is dead.
const DEAD_AFTER: Duration = Duration::from_secs(40);
/// Hard server cap is 24h; recycle before it.
const MAX_LIFETIME: Duration = Duration::from_secs(23 * 3600);
type HiLoFetch<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<()>> + Send + 'a>>;
const BACKOFF_BASE_MS: u64 = 500;
const BACKOFF_CAP_MS: u64 = 30_000;

/// Equal jitter: half the exponential delay fixed, half random. `r` is any random u64.
pub(crate) fn backoff(attempt: u32, r: u64) -> Duration {
    let exp = BACKOFF_BASE_MS
        .saturating_mul(1u64 << attempt.min(16))
        .min(BACKOFF_CAP_MS);
    let half = exp / 2;
    Duration::from_millis(half + r % (half + 1))
}

fn random() -> u64 {
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

/// What the desired subscriptions mean on the wire, plus routing for incoming data.
#[derive(Default)]
pub(crate) struct WsState {
    tickers: HashSet<String>,
    books: HashSet<String>,
    candles: HashSet<(String, String)>,
    trades: HashSet<String>,
    pub account: Option<Pubkey>,
    last_li: HashMap<String, i64>,
    pub acct: AccountState,
    have_info: bool,
    have_positions: bool,
}

impl WsState {
    /// Sets desired subs; returns the wire `params` set (JSON strings, so diffable).
    pub fn set_desired(&mut self, subs: &[Subscription]) -> BTreeSet<String> {
        self.tickers.clear();
        self.books.clear();
        self.candles.clear();
        self.trades.clear();
        let mut account = None;
        let mut wire = BTreeSet::new();
        for s in subs {
            match s {
                Subscription::Ticker { symbol } => {
                    self.tickers.insert(symbol.clone());
                }
                Subscription::Book { symbol } => {
                    self.books.insert(symbol.clone());
                    wire.insert(json!({"source":"book","symbol":symbol,"agg_level":1}).to_string());
                }
                Subscription::Candles { symbol, interval } => {
                    self.candles.insert((symbol.clone(), interval.clone()));
                    wire.insert(
                        json!({"source":"candle","symbol":symbol,"interval":interval}).to_string(),
                    );
                }
                Subscription::Trades { symbol } => {
                    self.trades.insert(symbol.clone());
                    wire.insert(json!({"source":"trades","symbol":symbol}).to_string());
                }
                // ponytail: one account per connection; account_* messages carry no owner, so a
                // second owner can't be told apart. Desk is single-wallet. Add a socket per owner if not.
                Subscription::Account { owner } => {
                    if account.is_none() {
                        account = Some(*owner);
                    } else if account != Some(*owner) {
                        tracing::warn!(%owner, "pacifica ws: only one account stream supported; ignoring");
                    }
                }
            }
        }
        if let Some(owner) = account {
            let a = owner.to_string();
            wire.insert(json!({"source":"account_info","account":a}).to_string());
            wire.insert(json!({"source":"account_positions","account":a}).to_string());
            wire.insert(json!({"source":"account_order_updates","account":a}).to_string());
        }
        if account != self.account {
            self.account = account;
            self.have_info = false;
            self.have_positions = false;
            self.acct.info = Default::default();
            self.acct.positions.clear();
            self.acct.orders.clear();
        }
        // Prices drive tickers and account marks (uPnL).
        if !self.tickers.is_empty() || account.is_some() {
            wire.insert(json!({"source":"prices"}).to_string());
        }
        wire
    }

    pub fn seed(&mut self, st: AccountState) {
        self.acct = st;
        self.have_info = true;
        self.have_positions = true;
    }

    fn account_event(&self) -> Option<Event> {
        (self.account.is_some() && self.have_info && self.have_positions)
            .then(|| Event::Account(self.acct.snapshot()))
    }

    pub fn handle(&mut self, text: &str) -> Vec<Event> {
        let Ok(v) = serde_json::from_str::<Value>(text) else {
            tracing::warn!(text, "pacifica ws: non-json");
            return vec![];
        };
        let d = &v["data"];
        match v.get("channel").and_then(Value::as_str) {
            Some("book") => {
                let Some(sym) = d.get("s").and_then(Value::as_str) else {
                    return vec![];
                };
                if !self.books.contains(sym) {
                    return vec![];
                }
                if let Some(li) = d.get("li").and_then(Value::as_i64) {
                    let last = self.last_li.entry(sym.to_string()).or_insert(i64::MIN);
                    if li <= *last {
                        return vec![]; // out of order
                    }
                    *last = li;
                }
                match parse::book(d) {
                    Ok(book) => vec![Event::Book {
                        market_id: Market::make_id(VenueId::Pacifica, sym),
                        book,
                    }],
                    Err(e) => {
                        tracing::warn!(%e, "pacifica ws: bad book");
                        vec![]
                    }
                }
            }
            Some("prices") => {
                let rows = d.as_array().map(Vec::as_slice).unwrap_or_default();
                let mut out: Vec<Event> = rows
                    .iter()
                    .filter(|r| {
                        r.get("symbol")
                            .and_then(Value::as_str)
                            .is_some_and(|s| self.tickers.contains(s))
                    })
                    .filter_map(parse::ticker)
                    .map(Event::Ticker)
                    .collect();
                if self.account.is_some() {
                    self.acct.marks.extend(parse::marks(d));
                    out.extend(self.account_event());
                }
                out
            }
            Some("candle") => {
                let (Some(s), Some(i)) = (
                    d.get("s").and_then(Value::as_str),
                    d.get("i").and_then(Value::as_str),
                ) else {
                    return vec![];
                };
                if !self.candles.contains(&(s.to_string(), i.to_string())) {
                    return vec![];
                }
                parse::candle(d)
                    .map(|candle| {
                        vec![Event::Candle {
                            market_id: Market::make_id(VenueId::Pacifica, s),
                            interval: i.to_string(),
                            candle,
                        }]
                    })
                    .unwrap_or_default()
            }
            Some("trades") => {
                let rows = d.as_array().map(Vec::as_slice).unwrap_or_default();
                let Some(sym) = rows
                    .first()
                    .and_then(|r| r.get("s"))
                    .and_then(Value::as_str)
                else {
                    return vec![];
                };
                if !self.trades.contains(sym) {
                    return vec![];
                }
                let trades: Vec<_> = rows.iter().filter_map(parse::trade).collect();
                if trades.is_empty() {
                    return vec![];
                }
                vec![Event::Trades {
                    market_id: Market::make_id(VenueId::Pacifica, sym),
                    trades,
                }]
            }
            Some("account_info") if self.account.is_some() => {
                self.acct.info = parse::info_ws(d);
                self.have_info = true;
                self.account_event().into_iter().collect()
            }
            Some("account_positions") if self.account.is_some() => match parse::positions_ws(d) {
                Ok(p) => {
                    self.acct.positions = p;
                    self.have_positions = true;
                    self.account_event().into_iter().collect()
                }
                Err(e) => {
                    tracing::warn!(%e, "pacifica ws: bad positions");
                    vec![]
                }
            },
            Some("account_order_updates") if self.account.is_some() => {
                match parse::apply_order_updates(&mut self.acct.orders, d) {
                    Ok(()) => self.account_event().into_iter().collect(),
                    Err(e) => {
                        tracing::warn!(%e, "pacifica ws: bad orders");
                        vec![]
                    }
                }
            }
            Some(_) => vec![], // subscribe acks, pong
            None => {
                if v.get("code").is_some() {
                    tracing::warn!(text, "pacifica ws: error");
                }
                vec![]
            }
        }
    }
}

enum Exit {
    Done,
    Reconnect { healthy: bool },
}

pub(crate) async fn run(
    p: &Pacifica,
    mut subs: watch::Receiver<Vec<Subscription>>,
    tx: mpsc::Sender<Event>,
) -> Result<()> {
    let mut attempt = 0u32;
    loop {
        match session(p, &mut subs, &tx).await {
            Exit::Done => return Ok(()),
            Exit::Reconnect { healthy } => {
                if status(&tx, VenueStatus::Disconnected).await.is_err() {
                    return Ok(());
                }
                if healthy {
                    attempt = 0;
                }
                let wait = backoff(attempt, random());
                attempt = attempt.saturating_add(1);
                tracing::info!(?wait, "pacifica ws: reconnecting");
                tokio::select! {
                    _ = sleep(wait) => {}
                    _ = tx.closed() => return Ok(()),
                    r = subs.changed() => if r.is_err() { return Ok(()) },
                }
            }
        }
    }
}

async fn status(tx: &mpsc::Sender<Event>, s: VenueStatus) -> std::result::Result<(), ()> {
    tx.send(Event::Status {
        venue: VenueId::Pacifica,
        status: s,
    })
    .await
    .map_err(drop)
}

async fn session(
    p: &Pacifica,
    subs: &mut watch::Receiver<Vec<Subscription>>,
    tx: &mpsc::Sender<Event>,
) -> Exit {
    let Ok(mut req) = p.cfg.ws_url.as_str().into_client_request() else {
        tracing::error!(url = %p.cfg.ws_url, "pacifica ws: bad url");
        return Exit::Reconnect { healthy: false };
    };
    if let Some(k) = p.cfg.api_key.as_deref().and_then(|k| k.parse().ok()) {
        req.headers_mut().insert("PF-API-KEY", k);
    }
    let ws = match tokio_tungstenite::connect_async(req).await {
        Ok((ws, _)) => ws,
        Err(e) => {
            tracing::warn!(%e, "pacifica ws: connect failed");
            return Exit::Reconnect { healthy: false };
        }
    };
    let (mut w, mut r) = ws.split();
    if status(tx, VenueStatus::Ok).await.is_err() {
        return Exit::Done;
    }

    let mut st = WsState::default();
    let mut active: BTreeSet<String> = BTreeSet::new();
    let started = Instant::now();
    let mut last_msg = Instant::now();
    let mut stale = false;
    let mut got_any = false;
    let mut ping = interval(PING_EVERY);
    let mut check = interval(Duration::from_secs(1));
    let mut changed = true; // apply the current set on connect
    // Single-flight 24h high/low refresh, one symbol at a time.
    let mut hilo_fetch: Option<HiLoFetch<'_>> = None;

    loop {
        if changed {
            changed = false;
            let desired = subs.borrow_and_update().clone();
            let prev_owner = st.account;
            let wire = st.set_desired(&desired);
            let mut msgs: Vec<String> = active
                .difference(&wire)
                .map(|s| format!(r#"{{"method":"unsubscribe","params":{s}}}"#))
                .collect();
            msgs.extend(
                wire.difference(&active)
                    .map(|s| format!(r#"{{"method":"subscribe","params":{s}}}"#)),
            );
            for m in msgs {
                if w.send(Message::text(m)).await.is_err() {
                    return Exit::Reconnect { healthy: got_any };
                }
            }
            active = wire;
            // Fresh REST snapshot for a new account stream (and on every reconnect, since state is per session).
            if let Some(owner) = st.account.filter(|o| Some(*o) != prev_owner) {
                match p.account_state(&owner).await {
                    Ok(s) => {
                        st.seed(s);
                        if let Some(e) = st.account_event()
                            && tx.send(e).await.is_err()
                        {
                            return Exit::Done;
                        }
                    }
                    Err(e) => {
                        tracing::warn!(%e, "pacifica ws: account seed failed; waiting for stream")
                    }
                }
            }
        }
        tokio::select! {
            m = r.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    last_msg = Instant::now();
                    got_any = true;
                    if stale {
                        stale = false;
                        if status(tx, VenueStatus::Ok).await.is_err() { return Exit::Done; }
                    }
                    for mut e in st.handle(t.as_str()) {
                        if let Event::Ticker(t) = &mut e { p.fill_hilo(t); }
                        if tx.send(e).await.is_err() { return Exit::Done; }
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return Exit::Reconnect { healthy: got_any },
                Some(Ok(_)) => last_msg = Instant::now(), // ws-level ping/pong
            },
            _ = ping.tick() => {
                if w.send(Message::text(r#"{"method":"ping"}"#)).await.is_err() {
                    return Exit::Reconnect { healthy: got_any };
                }
            }
            _ = check.tick() => {
                let quiet = last_msg.elapsed();
                if quiet > DEAD_AFTER || started.elapsed() > MAX_LIFETIME {
                    return Exit::Reconnect { healthy: got_any };
                }
                if !stale && !active.is_empty() && quiet > STALE_AFTER {
                    stale = true;
                    if status(tx, VenueStatus::Stale).await.is_err() { return Exit::Done; }
                }
                if hilo_fetch.is_none() && let Some(sym) = p.hilo.stale(&st.tickers) {
                    hilo_fetch = Some(Box::pin(p.refresh_hilo(sym)));
                }
            }
            r = async { hilo_fetch.as_mut().expect("guarded").await }, if hilo_fetch.is_some() => {
                hilo_fetch = None;
                if let Err(e) = r { tracing::debug!(%e, "pacifica 24h high/low load failed"); }
            }
            r = subs.changed() => {
                if r.is_err() {
                    let _ = w.close().await;
                    return Exit::Done;
                }
                changed = true;
            }
            _ = tx.closed() => return Exit::Done,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;
    use desk_model::Venue;
    use tokio::net::TcpListener;

    fn book_msg(sym: &str, li: i64, bid: &str) -> String {
        format!(
            r#"{{"channel":"book","data":{{"s":"{sym}","l":[[{{"p":"{bid}","a":"1","n":1}}],[{{"p":"99","a":"2","n":1}}]],"t":1,"li":{li}}}}}"#
        )
    }

    #[test]
    fn backoff_grows_capped_and_jittered() {
        assert_eq!(backoff(0, 0), Duration::from_millis(250));
        assert_eq!(
            backoff(0, u64::MAX),
            Duration::from_millis(250 + u64::MAX % 251)
        );
        assert!(backoff(0, 7) <= Duration::from_millis(500));
        assert_eq!(backoff(3, 0), Duration::from_millis(2000));
        assert_eq!(backoff(20, 0), Duration::from_millis(15_000));
        assert!(backoff(u32::MAX, u64::MAX) <= Duration::from_millis(30_000));
    }

    #[test]
    fn diffs_wire_subscriptions() {
        let mut st = WsState::default();
        let owner = Pubkey([1; 32]);
        let w1 = st.set_desired(&[
            Subscription::Book {
                symbol: "SOL".into(),
            },
            Subscription::Ticker {
                symbol: "BTC".into(),
            },
            Subscription::Ticker {
                symbol: "SOL".into(),
            },
        ]);
        assert_eq!(w1.len(), 2); // book SOL + one shared prices
        let w2 = st.set_desired(&[
            Subscription::Candles {
                symbol: "SOL".into(),
                interval: "1m".into(),
            },
            Subscription::Account { owner },
            Subscription::Account {
                owner: Pubkey([2; 32]),
            },
        ]);
        assert_eq!(st.account, Some(owner));
        let added: Vec<_> = w2.difference(&w1).collect();
        let removed: Vec<_> = w1.difference(&w2).collect();
        assert_eq!(
            removed,
            vec![&json!({"source":"book","symbol":"SOL","agg_level":1}).to_string()]
        );
        assert_eq!(added.len(), 4); // candle + account_info/positions/orders; prices kept
        assert!(w2.contains(&json!({"source":"prices"}).to_string()));
        assert!(st.set_desired(&[]).is_empty());
    }

    #[test]
    fn drops_out_of_order_and_unsubscribed() {
        let mut st = WsState::default();
        st.set_desired(&[Subscription::Book {
            symbol: "SOL".into(),
        }]);
        assert_eq!(st.handle(&book_msg("SOL", 10, "98")).len(), 1);
        assert!(st.handle(&book_msg("SOL", 9, "97")).is_empty());
        assert!(st.handle(&book_msg("SOL", 10, "97")).is_empty());
        assert!(st.handle(&book_msg("BTC", 11, "97")).is_empty());
        match &st.handle(&book_msg("SOL", 11, "98.5"))[..] {
            [Event::Book { market_id, book }] => {
                assert_eq!(market_id, "pacifica:SOL");
                assert_eq!(book.bids[0].price, 98.5);
                assert_eq!(book.asks[0].size, 2.0);
            }
            x => panic!("{x:?}"),
        }
        assert!(st.handle(r#"{"channel":"pong"}"#).is_empty());
        assert!(
            st.handle(r#"{"code":400,"err":"Invalid subscription parameters.","t":1}"#)
                .is_empty()
        );
        assert!(st.handle("garbage").is_empty());
    }

    #[test]
    fn routes_trades() {
        let mut st = WsState::default();
        let w = st.set_desired(&[Subscription::Trades {
            symbol: "BTC".into(),
        }]);
        assert!(w.contains(&json!({"source":"trades","symbol":"BTC"}).to_string()));
        // Shape captured live; second row a liquidation.
        let msg = r#"{"channel":"trades","data":[{"h":1,"s":"BTC","a":"0.00025","p":"47314","d":"open_long","tc":"normal","t":1796665046334,"li":1,"it":0},{"h":2,"s":"BTC","a":"1","p":"47000","d":"close_long","tc":"market_liquidation","t":1796665046335,"li":2,"it":0}]}"#;
        match &st.handle(msg)[..] {
            [Event::Trades { market_id, trades }] => {
                assert_eq!(market_id, "pacifica:BTC");
                assert_eq!(trades[0].side, desk_model::OrderSide::Buy);
                assert!(!trades[0].liquidation);
                assert_eq!(trades[1].side, desk_model::OrderSide::Sell);
                assert!(trades[1].liquidation);
            }
            x => panic!("{x:?}"),
        }
        assert!(st.handle(&msg.replace("BTC", "SOL")).is_empty());
    }

    #[test]
    fn routes_tickers_candles_and_account() {
        let mut st = WsState::default();
        let owner = Pubkey([1; 32]);
        st.set_desired(&[
            Subscription::Ticker {
                symbol: "SOL".into(),
            },
            Subscription::Candles {
                symbol: "SOL".into(),
                interval: "1m".into(),
            },
            Subscription::Account { owner },
        ]);
        let prices = r#"{"channel":"prices","data":[{"symbol":"SOL","mark":"110","funding":"0.0000125","yesterday_price":"100","volume_24h":"5","timestamp":5},{"symbol":"BTC","mark":"50000"}]}"#;
        // No account event until both info and positions arrived.
        let ev = st.handle(prices);
        assert!(matches!(&ev[..], [Event::Ticker(t)] if t.market_id == "pacifica:SOL"));
        assert!(st.handle(r#"{"channel":"account_info","data":{"b":"1000","ae":"1010","as":"900","mu":"100"}}"#).is_empty());
        let ev = st.handle(r#"{"channel":"account_positions","data":[{"s":"SOL","d":"bid","a":"1","p":"100","m":"0","i":false,"l":null,"li":3}]}"#);
        match &ev[..] {
            [Event::Account(a)] => {
                assert_eq!(a.equity_usd, 1010.0);
                assert_eq!(a.positions[0].u_pnl, 10.0);
            }
            x => panic!("{x:?}"),
        }
        let ev = st.handle(r#"{"channel":"account_order_updates","data":[{"i":9,"I":"c","s":"SOL","d":"ask","ip":"130","a":"1","f":"0","os":"open","ct":1}]}"#);
        assert!(matches!(&ev[..], [Event::Account(a)] if a.open_orders[0].venue_order_id == "9"));
        // Price tick re-emits the account with the new mark.
        let ev = st.handle(&prices.replace("\"110\"", "\"120\""));
        assert!(matches!(&ev[1], Event::Account(a) if a.positions[0].u_pnl == 20.0));
        let ev = st.handle(r#"{"channel":"candle","data":{"t":1796601600000,"T":1796601660000,"s":"SOL","i":"1m","o":"1","c":"2","h":"3","l":"0.5","v":"10","n":3}}"#);
        assert!(
            matches!(&ev[..], [Event::Candle { interval, candle, .. }] if interval == "1m" && candle.time == 1796601600)
        );
        assert!(st.handle(r#"{"channel":"candle","data":{"t":1,"s":"SOL","i":"5m","o":"1","c":"2","h":"3","l":"0.5","v":"10"}}"#).is_empty());
        // Dropping the account sub clears its state.
        st.set_desired(&[]);
        assert!(
            st.handle(r#"{"channel":"account_info","data":{"b":"1"}}"#)
                .is_empty()
        );
    }

    /// Fake server: conn 1 sends a book, goes silent (→ Stale), closes (→ Disconnected);
    /// client reconnects and resubscribes on conn 2.
    #[tokio::test]
    async fn stale_disconnect_reconnect_with_fake_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let mut subs_seen = vec![];
            for conn in 0..2 {
                let (sock, _) = listener.accept().await.unwrap();
                let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
                let Some(Ok(Message::Text(t))) = ws.next().await else {
                    panic!("no subscribe")
                };
                subs_seen.push(t.to_string());
                ws.send(Message::text(book_msg("SOL", 10 + conn, "98")))
                    .await
                    .unwrap();
                ws.send(Message::text(book_msg("SOL", 5, "1")))
                    .await
                    .unwrap(); // stale li, dropped
                if conn == 0 {
                    sleep(STALE_AFTER + Duration::from_secs(2)).await;
                    ws.close(None).await.unwrap();
                } else {
                    sleep(Duration::from_secs(1)).await;
                }
            }
            subs_seen
        });

        let p = Pacifica::new(Config {
            ws_url: url,
            rest_url: "http://127.0.0.1:9".into(),
            ..Config::default()
        });
        let (stx, srx) = watch::channel(vec![Subscription::Book {
            symbol: "SOL".into(),
        }]);
        let (tx, mut rx) = mpsc::channel(64);
        let client = tokio::spawn(async move { p.run(srx, tx).await });

        let mut seen = vec![];
        while seen
            .iter()
            .filter(|s: &&String| s.starts_with("book"))
            .count()
            < 2
        {
            let e = tokio::time::timeout(Duration::from_secs(20), rx.recv())
                .await
                .expect("event")
                .expect("open");
            seen.push(match e {
                Event::Book { book, .. } => format!("book {}", book.bids[0].price),
                Event::Status { status, .. } => format!("{status:?}"),
                x => format!("{x:?}"),
            });
        }
        assert_eq!(
            seen,
            ["Ok", "book 98", "Stale", "Disconnected", "Ok", "book 98"]
        );
        drop(stx);
        tokio::time::timeout(Duration::from_secs(5), client)
            .await
            .expect("run returns")
            .unwrap()
            .unwrap();
        let subs = server.await.unwrap();
        assert!(
            subs.iter()
                .all(|s| s.contains(r#""method":"subscribe""#) && s.contains(r#""source":"book""#))
        );
    }
}
