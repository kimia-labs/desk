//! Live READ-ONLY probes against public Polymarket endpoints. Never places orders.
//! Run: `cargo test -p desk-polymarket -- --ignored --nocapture`

use std::collections::HashSet;
use std::time::Duration;

use desk_polymarket::{CLOB_URL, Clob, GAMMA_URL, Gamma, WS_URL, WsEvent, market_stream};
use tokio::sync::{mpsc, watch};

/// Highest 24h-volume open market, so the test doesn't rot when a hardcoded one closes.
async fn active_market_id() -> String {
    let v: serde_json::Value = reqwest::get(format!(
        "{GAMMA_URL}/markets?active=true&closed=false&order=volume24hr&ascending=false&limit=1"
    ))
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    v[0]["id"].as_str().unwrap().to_string()
}

#[tokio::test]
#[ignore = "live network"]
async fn live_gamma_clob_ws() {
    let id = active_market_id().await;
    let m = Gamma::new(GAMMA_URL).market(&id).await.unwrap();
    println!(
        "market {} {:?} tick {} min {} prices {:?}",
        m.id, m.question, m.tick, m.min_size, m.outcome_prices
    );
    assert!(!m.closed && m.resolved.is_none());
    let [yes, no] = m.tokens.clone();

    let clob = Clob::new(CLOB_URL);
    let b = clob.book(&yes).await.unwrap();
    let (bb, ba) = (b.best_bid().unwrap(), b.best_ask().unwrap());
    println!(
        "book bid {bb:?} ask {ba:?} levels {}/{}",
        b.bids.len(),
        b.asks.len()
    );
    assert!(bb.price < ba.price);
    assert_eq!(b.tick_size, Some(m.tick));

    let toks = vec![yes.clone(), no.clone()];
    let mids = clob.midpoints(&toks).await.unwrap();
    let px = clob.best_prices(&toks).await.unwrap();
    println!("mids {mids:?} prices {px:?}");
    assert!((mids[&yes] + mids[&no] - 1.0).abs() < 0.05);
    assert_eq!(px[&yes].0, Some(bb.price));
    assert_eq!(px[&yes].1, Some(ba.price));

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    // 40 days: three windows.
    let h = clob
        .price_history(&yes, now - 40 * 86_400, now, 60)
        .await
        .unwrap();
    println!(
        "history {} points, first {:?} last {:?}",
        h.len(),
        h.first(),
        h.last()
    );
    assert!(!h.is_empty());
    assert!(h.windows(2).all(|w| w[0].0 < w[1].0));

    let (want_tx, want_rx) = watch::channel(HashSet::from([yes.clone(), no.clone()]));
    let (tx, mut rx) = mpsc::channel(256);
    let task = tokio::spawn(market_stream(WS_URL.into(), want_rx, tx));
    let mut books = 0;
    let mut trades = 0;
    let _ = tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(e) = rx.recv().await {
            match e {
                WsEvent::Book(b) => {
                    books += 1;
                    if books <= 2 {
                        println!(
                            "ws book {}.. bid {:?} ask {:?}",
                            &b.token[..8],
                            b.best_bid(),
                            b.best_ask()
                        );
                    }
                }
                WsEvent::Trade { .. } => trades += 1,
                e => println!("ws {e:?}"),
            }
        }
    })
    .await;
    println!("ws: {books} book events, {trades} trades in 15s");
    assert!(books >= 2);
    drop(want_tx);
    task.await.unwrap();
}
