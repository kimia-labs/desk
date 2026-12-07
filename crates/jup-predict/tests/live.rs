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
