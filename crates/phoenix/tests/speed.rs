//! How long a Phoenix order takes to leave, against a local server that is `LATENCY` away.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use desk_model::*;
use desk_phoenix::{Config, Phoenix};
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

/// `(when it arrived, what)`.
type Log = Arc<Mutex<Vec<(Instant, String)>>>;

fn answer(path: &str, method: &str) -> Value {
    let rpc = |r: Value| json!({"jsonrpc": "2.0", "id": 1, "result": r});
    match (path, method) {
        ("/v1/view/exchange/markets", _) => json!([{"symbol": "SOL", "marketStatus": "active",
            "marketPubkey": "71Si24E4uc3oCaPbPZTozC1ptSNNqygjjebxSmErSsC2",
            "splinePubkey": "EVhkquLbfm5rDRXtZu9FoyDSXX5mYq2EYU6yD8zfKEqM",
            "tickSize": 100, "baseLotsDecimals": 2, "assetId": 0}]),
        ("/v1/view/exchange/keys", _) => {
            json!({"canonicalMint":"PhUsd11YkbjSaWjFncfAAmatntsjx3MgDR9B6g1ks3A",
            "globalVault":"csZXgw2G58hbiWc9ndxaxrQVYVvqdXgQzYLuznEzHJu",
            "perpAssetMap":"2nHGAaEw3D5dd4hVueaUNoygkQFmoeKqRQWnSPqSMFUC",
            "globalTraderIndex":["HCrPXLByGqRh2szQi3gj7oRdRVBNi1gccAyn4CQCT3HK"],
            "activeTraderBuffer":["2U32rSzzrQS3eVmGHsnbw5kcqKF3wQXpHGd3hMq5YJok"],
            "withdrawQueue":"3c3NTwpg7yW91FxijkHBXwVH1xUifun3Z8TC5eW5Si3K"})
        }
        (_, "getSlot" | "getBlockHeight") => rpc(json!(1_000)),
        (_, "getPriorityFeeEstimate") => rpc(json!({"priorityFeeEstimate": 5_000.0})),
        (_, "simulateTransaction") => {
            rpc(json!({"value": {"err": null, "unitsConsumed": 100_000, "logs": []}}))
        }
        (_, "getLatestBlockhash") => rpc(json!({"value": {
            "blockhash": "11111111111111111111111111111111", "lastValidBlockHeight": 2_000}})),
        (_, "sendTransaction") => rpc(json!("sig")),
        (_, "getSignatureStatuses") => {
            rpc(json!({"value": [{"err": null, "confirmationStatus": "confirmed"}]}))
        }
        // landed but refused: read back without a real event log
        (_, "getTransaction") => rpc(json!({"meta": {"err": "refused"}})),
        (_, "") if path.contains("orderbook") => {
            json!({"bids": [[60.0, 10.0]], "asks": [[61.0, 10.0]]})
        }
        _ => json!(null),
    }
}

async fn http(log: Log) -> String {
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
                        let low = head.to_lowercase();
                        let len = low.split("content-length: ").nth(1);
                        let len = len.map_or(0, |r| r.lines().next().unwrap().parse().unwrap());
                        let path = head.split(' ').nth(1).unwrap().to_owned();
                        (body.len() >= len).then(|| (path, body.to_owned()))
                    });
                    let Some((path, body)) = whole else {
                        let mut chunk = [0; 4096];
                        match c.read(&mut chunk).await {
                            Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                            _ => return,
                        }
                        continue;
                    };
                    buf.clear();
                    let v: Value = serde_json::from_str(&body).unwrap_or_default();
                    let method = v["method"].as_str().unwrap_or("");
                    let what = if method.is_empty() { &path } else { method };
                    log.lock().unwrap().push((Instant::now(), what.to_owned()));
                    tokio::time::sleep(LATENCY).await;
                    let a = answer(&path, method).to_string();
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

/// Sends the SOL book every 100 ms.
async fn stream() -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((c, _)) = l.accept().await {
            let mut ws = tokio_tungstenite::accept_async(c).await.unwrap();
            ws.next().await;
            for slot in 1_000.. {
                let b = json!({"channel": "l2Book", "coin": "SOL", "slot": slot, "slotIndex": 0,
                    "bids": [[60.0, 10.0]], "asks": [[61.0, 10.0]]});
                if ws.send(Message::text(b.to_string())).await.is_err() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    });
    url
}

/// `(ms until the transaction was sent, ms until the answer, requests before the send)`.
async fn time_a_market_order(with_stream: bool) -> (u128, u128, Vec<String>) {
    let log = Log::default();
    let url = http(log.clone()).await;
    let p = Arc::new(Phoenix::new(Config {
        api_url: url.clone(),
        rpc_url: url,
        ws_url: stream().await,
        rest_rps: 1_000.0,
        ..Default::default()
    }));
    p.markets().await.unwrap();
    let (_subs, subs) = watch::channel(vec![Subscription::Book {
        symbol: "SOL".into(),
    }]);
    let (tx, mut rx) = mpsc::channel(64);
    if with_stream {
        let run = p.clone();
        tokio::spawn(async move { run.run(subs, tx).await });
        while !matches!(rx.recv().await, Some(Event::Book { .. })) {}
        tokio::spawn(async move { while rx.recv().await.is_some() {} });
    }
    let order = OrderRequest {
        client_id: "0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a6b".into(),
        symbol: "SOL".into(),
        side: OrderSide::Buy,
        outcome: None,
        kind: OrderKind::Market { slippage_bps: None },
        size: Size::Base(Decimal::ONE),
        reduce_only: false,
        leverage: None,
        take_profit: None,
        stop_loss: None,
    };
    let key = Key(SigningKey::from_bytes(&[7; 32]));
    log.lock().unwrap().clear();
    let start = Instant::now();
    p.place_order(&order, &key).await.unwrap();
    let total = start.elapsed().as_millis();
    let log = log.lock().unwrap();
    let sent = log.iter().position(|(_, w)| w == "sendTransaction");
    let sent = sent.unwrap();
    let before = log[..sent].iter().map(|(_, w)| w.clone()).collect();
    ((log[sent].0 - start).as_millis(), total, before)
}

#[tokio::test]
async fn a_market_order_leaves_after_one_trip_with_the_stream() {
    let (sent, total, before) = time_a_market_order(true).await;
    println!("stream up: sent after {sent} ms, answered after {total} ms: {before:?}");
    assert!(before.iter().any(|w| w == "simulateTransaction"));
    assert!(before.len() == 3 && sent < 190, "{sent} ms, {before:?}");
}

#[tokio::test]
async fn a_market_order_leaves_after_two_trips_without_the_stream() {
    let (sent, total, before) = time_a_market_order(false).await;
    println!("stream down: sent after {sent} ms, answered after {total} ms: {before:?}");
    assert!(before.len() == 5 && sent < 290, "{sent} ms, {before:?}");
}
