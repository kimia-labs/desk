//! How many trips to the venue an order takes, against a local server that is `LATENCY` away.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use desk_model::*;
use desk_pacifica::{Config, Pacifica};
use ed25519_dalek::{Signer as _, SigningKey};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

const LATENCY: Duration = Duration::from_millis(100);

struct Key(SigningKey);

#[async_trait]
impl Signer for Key {
    fn pubkey(&self) -> Pubkey {
        Pubkey(self.0.verifying_key().to_bytes())
    }
    async fn sign(&self, m: &[u8], _: SignPurpose) -> Result<Signature> {
        Ok(Signature(self.0.sign(m).to_bytes()))
    }
}

/// How the fake socket treats an order.
#[derive(Clone, Copy, PartialEq)]
enum Socket {
    Accepts,
    /// Takes it, then hangs up without a word.
    HangsUp,
    /// Doesn't know the request.
    Refuses,
}

/// `(when it arrived, what)`.
type Log = Arc<Mutex<Vec<(Instant, String)>>>;

fn rest_answer(path: &str) -> Value {
    let data = match path {
        "/info" => json!([{"symbol":"SOL","tick_size":"0.01","min_tick":"0","max_tick":"1000000",
            "lot_size":"0.01","max_leverage":20,"isolated_only":false,"min_order_size":"10",
            "max_order_size":"5000000","instrument_type":"perpetual"}]),
        "/info/prices" => json!([{"symbol":"SOL","mark":"100"}]),
        "/account/settings" => json!({"margin_settings":[{"symbol":"SOL","leverage":5}]}),
        "/orders" => {
            json!([{"order_id":77,"client_order_id":"00000000-0000-0000-0000-00000000000a",
            "symbol":"SOL","side":"bid","price":"90","initial_amount":"1","filled_amount":"0",
            "cancelled_amount":"0","order_type":"limit"}])
        }
        "/positions" => json!([]),
        "/orders/create_market" => json!({"order_id": 1}),
        _ => json!({}),
    };
    json!({"success": true, "data": data})
}

async fn rest(log: Log) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            let log = log.clone();
            tokio::spawn(async move {
                let mut buf = vec![];
                loop {
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    let whole = text.split_once("\r\n\r\n").and_then(|(head, body)| {
                        let len = head.to_lowercase();
                        let len = len.split("content-length: ").nth(1);
                        let len = len.map_or(0, |r| r.lines().next().unwrap().parse().unwrap());
                        (body.len() >= len).then(|| head.split(' ').nth(1).unwrap().to_owned())
                    });
                    let Some(target) = whole else {
                        let mut chunk = [0; 4096];
                        match c.read(&mut chunk).await {
                            Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                            _ => return,
                        }
                        continue;
                    };
                    buf.clear();
                    let path = target.split('?').next().unwrap();
                    log.lock().unwrap().push((Instant::now(), path.to_owned()));
                    tokio::time::sleep(LATENCY).await;
                    let a = rest_answer(path).to_string();
                    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json";
                    let out = format!("{head}\r\nContent-Length: {}\r\n\r\n{a}", a.len());
                    if c.write_all(out.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    url
}

async fn socket(log: Log, how: Socket) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((c, _)) = l.accept().await {
            let mut ws = tokio_tungstenite::accept_async(c).await.unwrap();
            while let Some(Ok(Message::Text(t))) = ws.next().await {
                let v: Value = serde_json::from_str(&t).unwrap();
                if v["params"]["source"] == "prices" {
                    let p = json!({"channel":"prices","data":[{"symbol":"SOL","mark":"100"}]});
                    ws.send(Message::text(p.to_string())).await.unwrap();
                }
                let Some(id) = v["id"].as_str() else { continue };
                let op = v["params"].as_object().unwrap().keys().next().unwrap();
                log.lock()
                    .unwrap()
                    .push((Instant::now(), format!("socket {op}")));
                tokio::time::sleep(LATENCY).await;
                let a = match how {
                    Socket::HangsUp => break,
                    Socket::Accepts => json!({"code":200,"id":id,"data":{"i":1,"s":"SOL"}}),
                    Socket::Refuses => json!({"code":400,"id":id,"err":"unknown method"}),
                };
                ws.send(Message::text(a.to_string())).await.unwrap();
            }
        }
    });
    url
}

fn order() -> OrderRequest {
    OrderRequest {
        client_id: "00000000-0000-0000-0000-00000000000a".into(),
        symbol: "SOL".into(),
        side: OrderSide::Buy,
        outcome: None,
        kind: OrderKind::Market { slippage_bps: None },
        size: Size::Base(Decimal::ONE),
        reduce_only: false,
        leverage: Some(5),
        take_profit: None,
        stop_loss: None,
    }
}

struct Venue_ {
    p: Arc<Pacifica>,
    key: Key,
    log: Log,
    _subs: watch::Sender<Vec<Subscription>>,
}

/// Connected and settled, as in a running app: markets known, account streamed.
async fn running(how: Option<Socket>) -> Venue_ {
    let log = Log::default();
    let ws_url = match how {
        Some(how) => socket(log.clone(), how).await,
        None => "ws://127.0.0.1:9".into(),
    };
    let p = Arc::new(Pacifica::new(Config {
        rest_url: rest(log.clone()).await,
        ws_url,
        ..Config::default()
    }));
    p.markets().await.unwrap();
    let key = Key(SigningKey::from_bytes(&[7; 32]));
    let owner = key.pubkey();
    let (subs, rx) = watch::channel(vec![Subscription::Account { owner }]);
    let (tx, mut events) = mpsc::channel(256);
    let run = p.clone();
    tokio::spawn(async move { run.run(rx, tx).await });
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    tokio::time::sleep(Duration::from_secs(1)).await;
    log.lock().unwrap().clear();
    Venue_ {
        p,
        key,
        log,
        _subs: subs,
    }
}

impl Venue_ {
    /// Requests up to the one that carries the order, and how long until the venue had it.
    async fn send(&self) -> (Result<OrderResult>, Vec<String>, Duration) {
        let began = Instant::now();
        let r = self.p.place_order(&order(), &self.key).await;
        let log = self.log.lock().unwrap();
        let last = log.iter().rposition(|(_, w)| w.contains("create_market"));
        let last = last.expect("order sent");
        let what = log[..=last].iter().map(|(_, w)| w.clone()).collect();
        (r, what, log[last].0 - began)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_order_goes_out_at_once_while_the_stream_is_up() {
    let (r, trips, took) = running(Some(Socket::Accepts)).await.send().await;
    println!("stream up: {trips:?} order at the venue after {took:?}");
    r.unwrap();
    assert_eq!(trips, ["socket create_market_order"]);
    assert!(took < LATENCY, "nothing is asked first: {took:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_the_stream_reads_run_side_by_side() {
    let (r, mut trips, took) = running(None).await.send().await;
    println!("stream down: {trips:?} order at the venue after {took:?}");
    r.unwrap();
    assert_eq!(trips.pop().unwrap(), "/orders/create_market");
    trips.sort();
    assert_eq!(trips, ["/account/settings", "/info/prices"]);
    assert!(took < LATENCY * 2, "{took:?}");
}

/// Written but never answered: it may have been placed, so it is looked up, not sent again.
#[tokio::test(flavor = "multi_thread")]
async fn an_order_lost_on_the_socket_is_never_sent_again() {
    let v = running(Some(Socket::HangsUp)).await;
    let (r, trips, _) = v.send().await;
    assert_eq!(trips, ["socket create_market_order"]);
    assert_eq!(
        r.unwrap().venue_order_id.as_deref(),
        Some("77"),
        "looked up"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_order_the_socket_does_not_take_goes_over_rest_once() {
    let v = running(Some(Socket::Refuses)).await;
    let (r, trips, _) = v.send().await;
    r.unwrap();
    assert_eq!(
        trips,
        ["socket create_market_order", "/orders/create_market"]
    );
}

/// Known from the stream: a cancel needs no look at the order first.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_is_one_trip() {
    let v = running(Some(Socket::Accepts)).await;
    v.p.cancel_order("SOL", "77", &v.key).await.unwrap();
    let log: Vec<_> = (v.log.lock().unwrap().iter())
        .map(|(_, w)| w.clone())
        .collect();
    assert_eq!(log, ["socket cancel_order"]);
}
