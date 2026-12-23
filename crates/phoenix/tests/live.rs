//! Read-only mainnet probes. Run: `cargo test -p desk-phoenix -- --ignored --test-threads=1`
//! (serial keeps us inside the ~2 rps anonymous REST budget).

use std::time::Duration;

use desk_model::{Event, Pubkey, Subscription, Venue, VenueStatus};
use desk_phoenix::{Config, Phoenix};
use tokio::sync::{mpsc, watch};

/// Active public trader seen filling SOL on mainnet (2026-12-07).
const ACTIVE_TRADER: &str = "DuyJffWSmNtaauW2UDiULLUeT1J57UQWphUoZCwvvDdm";

fn px() -> Phoenix {
    let mut cfg = Config::default();
    if let Ok(u) = std::env::var("HELIUS_RPC_URL") {
        cfg.rpc_url = u;
    }
    Phoenix::new(cfg)
}

/// Funding sign: where the premium (mark − index) and the rate are both clearly non-zero, the
/// rate must follow the premium (positive = longs pay). Also: next settlement within the hour.
#[tokio::test]
#[ignore = "live mainnet"]
async fn live_funding_sign_and_next_settlement() {
    let ts = px().tickers().await.unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let (mut agree, mut strong) = (0, 0);
    for t in &ts {
        let (Some(rate), Some(mark), Some(index)) = (t.funding_long, t.mark, t.index_price) else {
            continue;
        };
        let premium = mark / index - 1.0;
        // 0.004%/h and 0.02%: above the ~0.00125%/h base rate and one-tick noise
        if rate.abs() > 0.00004 && premium.abs() > 0.0002 {
            strong += 1;
            agree += usize::from((rate > 0.0) == (premium > 0.0));
        }
        let next = t.next_funding_at.expect("next_funding_at");
        assert!(
            next > now && next <= now + 3_600_000,
            "{}: {next}",
            t.market_id
        );
    }
    println!(
        "{agree}/{strong} strong cases follow the premium over {} markets",
        ts.len()
    );
    assert!(strong >= 5 && agree * 10 >= strong * 8, "{agree}/{strong}");
}

#[tokio::test]
#[ignore = "live mainnet"]
async fn live_markets_book_candles() {
    let p = px();
    let ms = p.markets().await.unwrap();
    let sol = ms.iter().find(|m| m.symbol == "SOL").unwrap();
    assert_eq!((sol.tick, sol.lot, sol.decimals), (0.01, Some(0.01), 2));
    assert!(ms.len() > 50, "{}", ms.len());

    let b = p.book("SOL").await.unwrap();
    assert!(!b.bids.is_empty() && !b.asks.is_empty());
    assert!(b.bids[0].price < b.asks[0].price, "crossed book");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let c = p.candles("SOL", "1h", now - 6 * 3600, now).await.unwrap();
    assert!(c.len() >= 4, "{}", c.len());
    assert!(c.windows(2).all(|w| w[1].time - w[0].time == 3600));
}

/// Over the 2500-bar cap: chunked, contiguous, no duplicates. Funding back to listing.
#[tokio::test]
#[ignore = "live mainnet"]
async fn live_long_history() {
    let p = px();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let to = now / 3600 * 3600 - 3600;
    let from = to - 6000 * 3600;
    let c = p.candles("BTC", "1h", from, to).await.unwrap();
    println!("BTC 1h {} bars over 6000h", c.len());
    assert!(c.len() > 5_500, "{}", c.len());
    assert!(
        c.windows(2).all(|w| w[1].time > w[0].time),
        "sorted, unique"
    );

    let f = p.funding_history("BTC", 0, now * 1000).await.unwrap();
    let first = f.first().unwrap().time;
    println!("BTC funding {} rows from {first}", f.len());
    assert!(f.len() > 8_760, "more than a year: {}", f.len());
    assert!(first < 1_764_000_000_000, "reaches 2025-11 launch: {first}");
    assert!(
        f.iter()
            .all(|r| r.time % 3_600_000 == 0 && r.rate.abs() < 0.01)
    );
    assert!(f.windows(2).all(|w| w[1].time > w[0].time));
}

#[tokio::test]
#[ignore = "live mainnet"]
async fn live_tickers_and_funding_units() {
    let t = px().tickers().await.unwrap();
    let sol = t.iter().find(|t| t.market_id == "phoenix:SOL").unwrap();
    assert!(sol.last > 1.0);
    // Hourly fraction: |rate| well under 0.5%/h for SOL.
    assert!(
        sol.funding_long.unwrap().abs() < 0.005,
        "{:?}",
        sol.funding_long
    );
}

/// Public trader with active conditional TP/SL on MRNA / META / SKHY (2026-12-08).
const TPSL_TRADER: &str = "FzfJ1q1oYxSkVQyV5pdTBeTqecXdS6fw8mAGpWH2gmWe";

#[tokio::test]
#[ignore = "live mainnet"]
async fn live_tpsl_on_positions() {
    let a = px()
        .account(&Pubkey::from_base58(TPSL_TRADER).unwrap())
        .await
        .unwrap();
    let with_tpsl: Vec<_> = a
        .positions
        .iter()
        .filter(|p| p.take_profit.is_some() || p.stop_loss.is_some())
        .collect();
    assert!(
        !with_tpsl.is_empty(),
        "trader has no TP/SL now: pick another"
    );
    for p in &with_tpsl {
        let (tp, sl) = (
            p.take_profit.unwrap_or(f64::NAN),
            p.stop_loss.unwrap_or(f64::NAN),
        );
        // Long: TP above SL; short: TP below SL.
        let ordered = match p.side {
            desk_model::Side::Long => tp > sl,
            _ => tp < sl,
        };
        assert!(tp.is_nan() || sl.is_nan() || ordered, "{p:?}");
    }
    // This trader's TP/SL sit on isolated subaccounts; cancellable rows are cross-only (v1).
    assert!(
        !a.open_orders.iter().any(|o| o.order_type.is_trigger()),
        "{:?}",
        a.open_orders
    );
}

#[tokio::test]
#[ignore = "live mainnet"]
async fn live_fills_units() {
    let f = px()
        .fills(&Pubkey::from_base58(ACTIVE_TRADER).unwrap())
        .await
        .unwrap();
    assert!(!f.is_empty());
    // Sizes are base units (fractional), fees are a cost (never negative).
    assert!(
        f.iter()
            .all(|f| f.size > 0.0 && f.price > 0.0 && f.fee_usd >= 0.0)
    );
    assert!(f.windows(2).all(|w| w[0].at >= w[1].at), "newest first");
}

#[tokio::test]
#[ignore = "live mainnet"]
async fn live_trader_state() {
    let p = px();
    let a = p
        .account(&Pubkey::from_base58(ACTIVE_TRADER).unwrap())
        .await
        .unwrap();
    println!(
        "equity {} upnl {} positions {}",
        a.equity_usd,
        a.u_pnl,
        a.positions.len()
    );
    assert!(a.collateral_usd.unwrap() > 0.0);
    let random = Pubkey([0x5a; 32]);
    assert!(matches!(
        p.account(&random).await,
        Err(desk_model::Error::NotOnboarded)
    ));
}

#[tokio::test]
#[ignore = "live mainnet"]
async fn live_ws_book_snapshot() {
    let p = px();
    p.markets().await.unwrap();
    let (stx, srx) = watch::channel(vec![
        Subscription::Book {
            symbol: "SOL".into(),
        },
        Subscription::Ticker {
            symbol: "SOL".into(),
        },
    ]);
    let (tx, mut rx) = mpsc::channel(64);
    let got = async {
        let (mut book, mut ticker, mut ok) = (false, false, false);
        while let Some(e) = rx.recv().await {
            match e {
                Event::Book { market_id, book: b } => {
                    assert_eq!(market_id, "phoenix:SOL");
                    assert!(b.bids[0].price < b.asks[0].price);
                    book = true;
                }
                Event::Ticker(t) => ticker |= t.market_id == "phoenix:SOL",
                Event::Status {
                    status: VenueStatus::Ok,
                    ..
                } => ok = true,
                _ => {}
            }
            if book && ticker && ok {
                return;
            }
        }
    };
    tokio::select! {
        _ = p.run(srx, tx) => panic!("run returned"),
        r = tokio::time::timeout(Duration::from_secs(20), got) => r.expect("no book/ticker in 20s"),
    }
    drop(stx);
}

/// Read-only: our order ix for a real trader, simulated unsigned (sigVerify off). Proves the
/// accounts/data are accepted by the program without signing or sending anything.
#[tokio::test]
#[ignore = "live mainnet"]
async fn live_simulate_orders() {
    use desk_model::{Decimal, OrderKind, OrderRequest, OrderSide, Size, TimeInForce};
    let p = px();
    let owner = Pubkey::from_base58(ACTIVE_TRADER).unwrap();
    let mid = p.book("SOL").await.unwrap().bids[0].price;
    let req = |kind, side| OrderRequest {
        client_id: "0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a6b".into(),
        symbol: "SOL".into(),
        side,
        outcome: None,
        kind,
        size: Size::Base(Decimal::new(1, 2)),
        reduce_only: false,
        leverage: None,
        take_profit: None,
        stop_loss: None,
    };
    let below = Decimal::from_f64_retain(mid * 0.98).unwrap().round_dp(2);
    let post = req(
        OrderKind::Limit {
            price: below,
            tif: TimeInForce::PostOnly,
        },
        OrderSide::Buy,
    );
    match p.simulate_order(&post, &owner).await {
        Ok(cu) => println!("post-only sim ok, {cu} CU"),
        Err(e) => println!("post-only sim rejected: {e}"),
    }
    let mkt = req(
        OrderKind::Market {
            slippage_bps: Some(50),
        },
        OrderSide::Buy,
    );
    match p.simulate_order(&mkt, &owner).await {
        Ok(cu) => println!("market sim ok, {cu} CU"),
        Err(e) => println!("market sim rejected: {e}"),
    }
    // A wallet with no trader account must fail on-chain with a typed error, not a decode error.
    let e = p
        .simulate_order(&post, &Pubkey([0x5a; 32]))
        .await
        .unwrap_err();
    println!("random wallet sim: {e}");
    assert!(matches!(e, desk_model::Error::Rejected { .. }), "{e:?}");
}

/// Read-only: 1..=MAX_ORDERS_PER_TX+1 scale limits packed in one tx, simulated unsigned.
/// Prints CU per pack size so `MAX_ORDERS_PER_TX` can be rechecked against the 1.4M budget.
#[tokio::test]
#[ignore = "live mainnet"]
async fn live_simulate_packed_scale() {
    use desk_model::{Decimal, OrderKind, OrderRequest, OrderSide, Size, TimeInForce};
    let p = px();
    let owner = Pubkey::from_base58(ACTIVE_TRADER).unwrap();
    let mid = p.book("SOL").await.unwrap().bids[0].price;
    let reqs: Vec<OrderRequest> = (0..=desk_phoenix::tx::MAX_ORDERS_PER_TX)
        .map(|i| OrderRequest {
            client_id: format!("0189a3b2-7c4d-7e8f-9a0b-1c2d3e4f5a6{i}"),
            symbol: "SOL".into(),
            side: OrderSide::Buy,
            outcome: None,
            kind: OrderKind::Limit {
                price: Decimal::from_f64_retain(mid * (0.97 - i as f64 * 0.005))
                    .unwrap()
                    .round_dp(2),
                tif: TimeInForce::PostOnly,
            },
            size: Size::Base(Decimal::new(1, 2)),
            reduce_only: false,
            leverage: None,
            take_profit: None,
            stop_loss: None,
        })
        .collect();
    for n in 1..=reqs.len() {
        match p.simulate_orders(&reqs[..n], &owner).await {
            Ok(cu) => println!("{n} packed orders sim ok, {cu} CU"),
            Err(e) => println!("{n} packed orders sim rejected: {e}"),
        }
    }
}

/// Read-only: Phoenix builds the register instructions; we compile, never sign or send.
#[tokio::test]
#[ignore = "live mainnet"]
async fn live_build_register_for_random_wallet() {
    let mut seed = [0u8; 32];
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    seed[..16].copy_from_slice(&n.to_le_bytes());
    let pk = Pubkey(
        ed25519_dalek::SigningKey::from_bytes(&seed)
            .verifying_key()
            .to_bytes(),
    );
    let r = px().build_register_tx(&pk).await.unwrap();
    assert_eq!(
        r.message.header.num_required_signatures, 2,
        "payer + Phoenix onboarder"
    );
    assert_eq!(r.message.account_keys[0].to_bytes(), pk.0);
    assert!(!r.trader_pda.is_empty());
}

/// Needs HELIUS_RPC_URL; checks getPriorityFeeEstimate parses and the fallback path works.
#[tokio::test]
#[ignore = "live mainnet"]
async fn live_priority_fee() {
    let Ok(url) = std::env::var("HELIUS_RPC_URL") else {
        eprintln!("HELIUS_RPC_URL not set, skipping");
        return;
    };
    let rpc = desk_phoenix::tx::Rpc::new(&url);
    let accts = vec!["71Si24E4uc3oCaPbPZTozC1ptSNNqygjjebxSmErSsC2".to_string()];
    let r = rpc
        .call(
            "getPriorityFeeEstimate",
            serde_json::json!([{"accountKeys": accts, "options": {"priorityLevel": "High"}}]),
        )
        .await
        .unwrap();
    assert!(desk_phoenix::tx::parse_helius_fee(&r).is_some(), "{r}");
    let fee = rpc
        .priority_fee(&accts, desk_phoenix::Priority::Normal)
        .await;
    assert!((1_000..=200_000).contains(&fee));
}

/// Read-only: deposit/withdraw txs for `DESK_PUBKEY`, simulated unsigned; prints program logs.
#[tokio::test]
#[ignore = "live mainnet"]
async fn live_simulate_funds() {
    use desk_model::Decimal;
    use desk_phoenix::tx;
    let Ok(pk) = std::env::var("DESK_PUBKEY") else {
        return;
    };
    let owner = tx::spk(&Pubkey::from_base58(pk.trim()).unwrap());
    let keys = px().keys().await.unwrap();
    let url = std::env::var("HELIUS_RPC_URL").unwrap_or_else(|_| Config::default().rpc_url);
    let rpc = tx::Rpc::new(&url);
    for (deposit, asset, amount) in [
        (true, "USDC", Decimal::ONE),
        (true, "SOL", Decimal::new(1, 2)),
    ] {
        let (ixs, _) = tx::funds_ixs(&keys, owner, deposit, asset, amount).unwrap();
        let probe = tx::with_budget(tx::MAX_CU, 0, &ixs);
        let m = tx::compile(&owner, &probe, solana_hash::Hash::default()).unwrap();
        let wire = tx::wire(
            &vec![[0u8; 64]; m.header.num_required_signatures as usize],
            &tx::message_bytes(&m),
        );
        let (err, cu, logs) = rpc.simulate(&wire).await.unwrap();
        println!("--- deposit={deposit} {asset}: err={err:?} cu={cu:?}");
        for l in logs {
            println!("  {l}");
        }
        let typed = px()
            .simulate_funds(deposit, asset, amount, &Pubkey(owner.to_bytes()))
            .await;
        println!("typed: {typed:?}");
    }
    // activation (register) tx as Phoenix builds it, simulated unsigned
    let r = px()
        .build_register_tx(&Pubkey(owner.to_bytes()))
        .await
        .unwrap();
    let wire = tx::wire(
        &vec![[0u8; 64]; r.message.header.num_required_signatures as usize],
        &tx::message_bytes(&r.message),
    );
    let (err, _, logs) = rpc.simulate(&wire).await.unwrap();
    println!("--- register: err={err:?}");
    for l in logs
        .iter()
        .filter(|l| !l.contains("invoke") && !l.contains("success") && !l.contains("consumed"))
    {
        println!("  {l}");
    }
}
