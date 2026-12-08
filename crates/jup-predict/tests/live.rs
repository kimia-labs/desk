//! Live mainnet READ-ONLY probes. Never builds or posts orders.
//! Run: `cargo test -p desk-jup-predict -- --ignored --test-threads=1`
//! Keyless by default; set `JUP_API_KEY` / `HELIUS_RPC_URL` to use them.

use desk_jup_predict::{Config, JupPredict};
use desk_model::{Pubkey, Venue};

/// Public wallet seen in `/trades` on 2026-12-07 (research probe).
const WALLET: &str = "CBKDGCmB4AYE7XVSurzL9LEQnQUyQ9JNqmmzf1nHzXCs";

fn venue() -> JupPredict {
    let mut cfg = Config::new(
        std::env::var("HELIUS_RPC_URL")
            .unwrap_or_else(|_| "https://api.mainnet-beta.solana.com".into()),
    );
    cfg.api_key = std::env::var("JUP_API_KEY").ok().filter(|k| !k.is_empty());
    JupPredict::new(cfg)
}

#[tokio::test]
#[ignore = "live mainnet"]
async fn live_events_market_book_candles() {
    let v = venue();
    let events = v.events().await.unwrap();
    let markets = v.markets().await.unwrap();
    assert!(!events.is_empty() && !markets.is_empty());
    let m = &markets[0];
    println!(
        "{} events, {} markets; first {} {}",
        events.len(),
        markets.len(),
        m.symbol,
        m.name
    );
    assert!(m.symbol.starts_with("POLY-"));

    let t = v.ticker(&m.symbol).await.unwrap();
    assert!((0.0..=1.0).contains(&t.last), "{t:?}");
    let b = v.book(&m.symbol).await.unwrap();
    println!(
        "ticker {} | book {} bids / {} asks",
        t.last,
        b.bids.len(),
        b.asks.len()
    );
    for l in b.bids.iter().chain(&b.asks) {
        assert!(l.price > 0.0 && l.price < 1.0);
    }
    if let (Some(bid), Some(ask)) = (b.bids.first(), b.asks.first()) {
        assert!(
            bid.price <= ask.price + 1e-9,
            "crossed book {bid:?} {ask:?}"
        );
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let c = v.candles(&m.symbol, "1h", now - 86_400, now).await.unwrap();
    println!("{} 1h candles", c.len());
}

/// Our data (Polymarket, from this device) must match what Jupiter itself quotes: for the top
/// open markets, our best bid/ask equals Jupiter's `sellYesPriceUsd`/`buyYesPriceUsd` within a
/// tick (both read at nearly the same moment). Also: a fee quote and the live stream.
#[tokio::test]
#[ignore = "live mainnet"]
async fn live_polymarket_data_matches_jupiter() {
    use desk_model::{Event, OrderSide, Side, Size, Subscription};
    let v = venue();
    let markets = v.markets().await.unwrap();
    let client = reqwest::Client::new();
    let (mut checked, mut matched) = (0, 0);
    for m in markets.iter().take(30) {
        let jup: serde_json::Value = client
            .get(format!(
                "https://api.jup.ag/prediction/v1/markets/{}",
                m.symbol
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if jup["status"] != "open" {
            continue;
        }
        let micro = |k: &str| jup["pricing"][k].as_f64().map(|x| x / 1e6);
        let (Some(jbid), Some(jask)) = (micro("sellYesPriceUsd"), micro("buyYesPriceUsd")) else {
            continue;
        };
        let b = v.book(&m.symbol).await.unwrap();
        let (Some(bid), Some(ask)) = (b.bids.first(), b.asks.first()) else {
            continue;
        };
        checked += 1;
        let ok = (bid.price - jbid).abs() <= 0.0011 && (ask.price - jask).abs() <= 0.0011;
        matched += ok as usize;
        println!(
            "{} ours {:.3}/{:.3} jupiter {:.3}/{:.3} {}",
            m.symbol,
            bid.price,
            ask.price,
            jbid,
            jask,
            if ok { "ok" } else { "DIFF" }
        );
        if checked == 10 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(2_100)).await; // Jupiter keyless budget
    }
    assert!(checked >= 5, "too few open markets checked: {checked}");
    assert!(matched * 10 >= checked * 9, "{matched}/{checked} matched");

    let sym = &markets[0].symbol;
    let q = v
        .quote(
            sym,
            OrderSide::Buy,
            Side::Yes,
            &Size::Usd("10".parse().unwrap()),
        )
        .await
        .unwrap();
    println!("quote $10 Yes {sym}: {q:?}");
    assert!(q.contracts > 0.0 && q.fee_usd > 0.0 && q.total_usd <= 10.0 + 1e-9);

    let (_stx, srx) = tokio::sync::watch::channel(vec![Subscription::Book {
        symbol: sym.clone(),
    }]);
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let got = async {
        loop {
            if let Some(Event::Book { book, .. }) = rx.recv().await {
                return book;
            }
        }
    };
    let book = tokio::select! {
        _ = v.run(srx, tx) => panic!("run ended"),
        b = tokio::time::timeout(std::time::Duration::from_secs(20), got) => b.expect("no WS book in 20s"),
    };
    println!(
        "ws book {} bids / {} asks",
        book.bids.len(),
        book.asks.len()
    );
    assert!(!book.bids.is_empty() || !book.asks.is_empty());
}

#[tokio::test]
#[ignore = "live mainnet"]
async fn live_positions_public_wallet() {
    let v = venue();
    // Prefer a wallet that just traded (likely holds a position); fall back to the probed one.
    let recent: Option<String> = async {
        let t: serde_json::Value = reqwest::get("https://api.jup.ag/prediction/v1/trades")
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        t["data"]
            .as_array()?
            .iter()
            .find(|r| r["action"] == "buy")?["ownerPubkey"]
            .as_str()
            .map(str::to_owned)
    }
    .await;
    let owner = Pubkey::from_base58(recent.as_deref().unwrap_or(WALLET)).unwrap();
    println!("wallet {owner}");
    let a = v.account(&owner).await.unwrap();
    println!(
        "{} positions, equity {} uPnL {}",
        a.positions.len(),
        a.equity_usd,
        a.u_pnl
    );
    let pending = v.pending_orders(&owner).await.unwrap();
    println!("{} pending orders", pending.len());
}
