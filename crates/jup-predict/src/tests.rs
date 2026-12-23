//! Venue-level tests against the fake API + RPC server. No network.

use std::time::Duration;

use desk_model::{
    Decimal, Error, Event, OrderKind, OrderRequest, OrderSide, OrderStatus, Pubkey, Side, Signer,
    Size, Subscription, TimeInForce, Venue, VenueStatus,
};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

use crate::fake::{Fake, serve};
use crate::tx::Tx;
use crate::tx::tests::{FakeSigner, build_tx};
use crate::{Config, JupPredict, USDC_MINT};

fn fx(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn venue(f: &Fake) -> JupPredict {
    venue_in(f, None)
}

fn venue_in(f: &Fake, state_dir: Option<std::path::PathBuf>) -> JupPredict {
    JupPredict::new(Config {
        base_url: f.url.clone(),
        api_key: None,
        rpc_url: format!("{}/rpc", f.url),
        max_rps: Some(1000.0),
        state_dir,
        clob_url: format!("{}/clob", f.url),
        gamma_url: format!("{}/gamma", f.url),
        ws_url: "ws://127.0.0.1:9/unused".into(),
    })
}

/// Polymarket Yes token of `POLY-1` (not in the events fixture: found via Gamma).
const TOK1: &str = "111";
/// Yes token of `POLY-3215008` (from the events fixture).
const TOK_FED: &str =
    "111662129652828266889360374468657435151479595863413519836161861837506140152890";

fn gamma_market() -> Value {
    json!({"id": "1", "conditionId": "0xc1", "question": "q", "closed": false,
        "outcomes": "[\"Yes\", \"No\"]", "outcomePrices": "[\"0.97\", \"0.03\"]",
        "clobTokenIds": format!("[\"{TOK1}\", \"222\"]"),
        "orderPriceMinTickSize": 0.001, "orderMinSize": 5,
        "feesEnabled": true, "feeSchedule": {"rate": 0.05}})
}

fn pm_book(token: &str) -> Value {
    json!({"market": "0xc1", "asset_id": token, "timestamp": "1700000000000", "hash": "h",
        "bids": [{"price": "0.967", "size": "10"}, {"price": "0.969", "size": "100"}],
        "asks": [{"price": "0.973", "size": "5"}, {"price": "0.971", "size": "7"}],
        "min_order_size": "5", "tick_size": "0.001"})
}

/// Polymarket CLOB + Gamma, under `/clob` and `/gamma`.
fn polymarket(m: &str, p: &str, b: &Value) -> Option<(u16, Value)> {
    let tokens = || -> Vec<String> {
        b.as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x["token_id"].as_str().map(str::to_owned))
            .collect()
    };
    let path = p.split('?').next().unwrap();
    Some(match (m, path) {
        ("GET", "/gamma/markets/1") => (200, gamma_market()),
        ("GET", "/gamma/markets") => (200, json!([gamma_market()])),
        ("GET", "/clob/book") => (200, pm_book(p.split("token_id=").nth(1).unwrap_or(""))),
        ("POST", "/clob/midpoints") => (
            200,
            tokens().into_iter().map(|t| (t, json!("0.97"))).collect(),
        ),
        ("POST", "/clob/prices") => (
            200,
            tokens()
                .into_iter()
                .map(|t| (t, json!({"BUY": "0.969", "SELL": "0.971"})))
                .collect(),
        ),
        ("GET", "/clob/prices-history") => (
            200,
            json!({"history": [
                {"t": 1_796_048_113, "p": 0.9615}, {"t": 1_796_048_412, "p": 0.97},
                {"t": 1_796_049_000, "p": 0.9}]}),
        ),
        _ if p.starts_with("/clob") || p.starts_with("/gamma") => (404, json!({"error": p})),
        _ => return None,
    })
}

fn tmp_dir(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "jup-{tag}-{}-{:?}",
        crate::http::now_ms(),
        std::thread::current().id()
    ))
}

#[derive(Clone)]
struct Sc {
    user: [u8; 32],
    lamports: u64,
    usdc: u64,
    /// USDC the simulated tx takes from the wallet.
    take_usdc: u64,
    /// Token-2022 balance of some other mint, and what the simulated tx takes from it.
    take_other: u64,
    height: u64,
    /// Post-simulation tampering.
    wallet_owner_after: &'static str,
    token_owner_after: Option<&'static str>,
    delegate_after: Option<&'static str>,
    close_authority_after: Option<&'static str>,
}

const OTHER_MINT: &str = "DezXAZ8z7PnrnRJjz3wXBoRgixCa6xjnB7YaB1pPB263";
const ATTACKER: &str = "AttackerAttackerAttackerAttackerAttacker111";

impl Sc {
    fn new(user: Pubkey) -> Self {
        Self {
            user: user.0,
            lamports: 1_000_000_000,
            usdc: 100_000_000,
            take_usdc: 10_000_000,
            take_other: 0,
            height: 100,
            wallet_owner_after: crate::tx::SYSTEM_PROGRAM,
            token_owner_after: None,
            delegate_after: None,
            close_authority_after: None,
        }
    }
}

fn built(user: [u8; 32], with_context: bool) -> Value {
    let mut v = json!({
        "transaction": build_tx(user, None).to_b64(),
        "txMeta": {"blockhash": "x", "lastValidBlockHeight": 1000},
        "order": {"orderPubkey": "ELqr4QiefocbfzsA7SsAtLJQsLLarxQT8pUTawQBVm1x"},
    });
    if with_context {
        v["execution"] =
            json!({"endpoint": "/api/v1/execute", "context": {"type": "create_order"}});
    }
    v
}

fn token(
    mint: &str,
    owner: &str,
    amount: u64,
    delegate: Option<&str>,
    close: Option<&str>,
) -> Value {
    let mut info = json!({"mint": mint, "owner": owner, "state": "initialized",
        "tokenAmount": {"amount": amount.to_string(), "decimals": 6}});
    if let Some(d) = delegate {
        info["delegate"] = json!(d);
        info["delegatedAmount"] = json!({"amount": amount.to_string(), "decimals": 6});
    }
    if let Some(c) = close {
        info["closeAuthority"] = json!(c);
    }
    json!({"lamports": 2_039_280, "owner": crate::tx::TOKEN_PROGRAM, "data": {"parsed": {"info": info, "type": "account"}}})
}

fn rpc(sc: &Sc, b: &Value) -> Value {
    let user = Pubkey(sc.user).to_string();
    match b["method"].as_str().unwrap() {
        "getBalance" => json!({"value": sc.lamports}),
        "getTokenAccountsByOwner" if b["params"][1]["programId"] == crate::tx::TOKEN_PROGRAM => {
            json!({"value": [{"pubkey": "UsdcAta", "account": token(USDC_MINT, &user, sc.usdc, None, None)}]})
        }
        "getTokenAccountsByOwner" => {
            json!({"value": [{"pubkey": "OtherAta", "account": token(OTHER_MINT, &user, 1_000_000, None, None)}]})
        }
        "simulateTransaction" => {
            let addrs = b["params"][1]["accounts"]["addresses"].as_array().unwrap();
            let towner = sc.token_owner_after.unwrap_or(&user);
            let (d, c) = (sc.delegate_after, sc.close_authority_after);
            let accts: Vec<Value> = addrs
                .iter()
                .map(|a| match a.as_str().unwrap() {
                    "UsdcAta" => token(USDC_MINT, towner, sc.usdc - sc.take_usdc, d, c),
                    "OtherAta" => token(OTHER_MINT, &user, 1_000_000 - sc.take_other, None, None),
                    _ => json!({"lamports": sc.lamports - 5_000_000, "owner": sc.wallet_owner_after, "data": ["", "base64"]}),
                })
                .collect();
            json!({"value": {"err": null, "logs": [], "accounts": accts}})
        }
        "getBlockHeight" => json!(sc.height),
        "sendTransaction" => json!("sent"),
        "getSignatureStatuses" => {
            json!({"value": [{"confirmationStatus": "confirmed", "err": null}]})
        }
        m => panic!("unexpected rpc {m}"),
    }
}

fn handler(sc: Sc) -> impl Fn(&str, &str, &Value) -> (u16, Value) + Send + Sync + 'static {
    move |m, p, b| {
        if p.starts_with("/rpc") {
            return (
                200,
                json!({"jsonrpc": "2.0", "id": 1, "result": rpc(&sc, b)}),
            );
        }
        if let Some(r) = polymarket(m, p, b) {
            return r;
        }
        let path = p.split('?').next().unwrap();
        match (m, path) {
            ("POST", "/orders") => (200, built(sc.user, true)),
            ("POST", "/execute") => {
                let tx = Tx::from_b64(b["signedTransaction"].as_str().unwrap()).unwrap();
                (
                    200,
                    json!({"status": "Success", "signature": tx.signature_b58(), "error": null}),
                )
            }
            ("POST", "/positions/NONE/claim") => (200, json!({"message": "no claim required"})),
            ("POST", p) if p.ends_with("/claim") => (200, built(sc.user, false)),
            ("GET", p) if p.starts_with("/orders/status/") => (200, fx("order_status.json")),
            ("GET", "/positions") => (200, fx("positions.json")),
            ("GET", "/orders") => (
                200,
                json!({"data": [{"pubkey": "OrdPk1", "marketId": "POLY-1", "isYes": false, "isBuy": true,
                                  "contractsMicro": "2500000", "createdAt": 1765100000}]}),
            ),
            ("GET", "/events") => (200, fx("events.json")),
            _ => (404, json!({"code": "not_found", "message": p})),
        }
    }
}

fn buy(usd: &str) -> OrderRequest {
    OrderRequest {
        client_id: "c1".into(),
        symbol: "POLY-3215008".into(),
        side: OrderSide::Buy,
        outcome: Some(Side::Yes),
        kind: OrderKind::Market { slippage_bps: None },
        size: Size::Usd(usd.parse().unwrap()),
        reduce_only: false,
        leverage: None,
        take_profit: None,
        stop_loss: None,
    }
}

#[tokio::test]
async fn wallet_balances_read_sol_and_usdc_only() {
    let user = FakeSigner::new(1).pubkey();
    let mut sc = Sc::new(user);
    sc.lamports = 2_500_000_000;
    sc.usdc = 12_340_000;
    let f = serve(handler(sc)).await;
    let (sol, usdc) = venue(&f).wallet_balances(&user).await.unwrap();
    assert_eq!((sol, usdc), (2.5, 12.34), "Token-2022 other mint ignored");
}

#[tokio::test]
async fn buy_signs_only_user_slot_and_executes() {
    let signer = FakeSigner::new(1);
    let f = serve(handler(Sc::new(signer.pubkey()))).await;
    let v = venue(&f);
    let r = v.place_order(&buy("10.0000009"), &signer).await.unwrap();
    assert_eq!(r.status, OrderStatus::Pending);
    assert_eq!(
        r.venue_order_id.as_deref(),
        Some("ELqr4QiefocbfzsA7SsAtLJQsLLarxQT8pUTawQBVm1x")
    );

    let orders = f.calls("/orders");
    assert_eq!(orders.len(), 1);
    assert_eq!(
        orders[0]["depositAmount"], "10000000",
        "rounded down to micro-USD"
    );
    assert_eq!(orders[0]["isYes"], true);
    assert_eq!(orders[0]["depositMint"], USDC_MINT);

    let exec = &f.calls("/execute")[0];
    assert_eq!(exec["context"], json!({"type": "create_order"}));
    let sent = Tx::from_b64(exec["signedTransaction"].as_str().unwrap()).unwrap();
    let orig = build_tx(signer.pubkey().0, None);
    assert_eq!(sent.message, orig.message, "message + blockhash untouched");
    assert_eq!(
        sent.signatures[1], orig.signatures[1],
        "co-signer slot untouched"
    );
    let vk = ed25519_dalek::VerifyingKey::from_bytes(&signer.pubkey().0).unwrap();
    vk.verify_strict(
        &sent.message,
        &ed25519_dalek::Signature::from_bytes(&sent.signatures[0]),
    )
    .unwrap();
    assert_eq!(r.tx_signature, Some(sent.signature_b58()));
    assert_eq!(f.rpc_calls("simulateTransaction"), 1);

    // reconcile by client id
    let st = v
        .order_status(&signer.pubkey(), "c1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(st.status, OrderStatus::PartiallyFilled);
    assert!(matches!(
        v.order_status(&signer.pubkey(), "nope").await,
        Err(Error::Unknown(_))
    ));
}

#[tokio::test]
async fn guard_blocks_tx_taking_more_than_deposit() {
    let signer = FakeSigner::new(1);
    let mut sc = Sc::new(signer.pubkey());
    sc.take_usdc = 50_000_000;
    let f = serve(handler(sc)).await;
    let e = venue(&f)
        .place_order(&buy("10"), &signer)
        .await
        .unwrap_err();
    assert!(
        matches!(&e, Error::Rejected { code, .. } if code == "tx_guard"),
        "{e:?}"
    );
    assert!(f.calls("/execute").is_empty());
}

#[tokio::test]
async fn guard_blocks_authority_and_other_mint_drains() {
    let signer = FakeSigner::new(1);
    type Tamper = fn(&mut Sc);
    let cases: [(&str, Tamper); 5] = [
        ("other mint drained", |s| s.take_other = 1),
        ("wallet reassigned", |s| {
            s.wallet_owner_after = "AssignedProgram1111111111111111111111111111"
        }),
        ("token owner changed", |s| {
            s.token_owner_after = Some(ATTACKER)
        }),
        ("delegate approved", |s| s.delegate_after = Some(ATTACKER)),
        ("close authority set", |s| {
            s.close_authority_after = Some(ATTACKER)
        }),
    ];
    for (name, tamper) in cases {
        let mut sc = Sc::new(signer.pubkey());
        tamper(&mut sc);
        let f = serve(handler(sc)).await;
        let e = venue(&f)
            .place_order(&buy("10"), &signer)
            .await
            .unwrap_err();
        assert!(
            matches!(&e, Error::Rejected { code, .. } if code == "tx_guard"),
            "{name}: {e:?}"
        );
        assert!(f.calls("/execute").is_empty(), "{name}");
        // both token programs were enumerated
        let progs: Vec<Value> = f
            .calls("/rpc")
            .iter()
            .filter(|b| b["method"] == "getTokenAccountsByOwner")
            .map(|b| b["params"][1]["programId"].clone())
            .collect();
        assert_eq!(
            progs,
            vec![
                json!(crate::tx::TOKEN_PROGRAM),
                json!(crate::tx::TOKEN_2022_PROGRAM)
            ],
            "{name}"
        );
    }
}

#[tokio::test]
async fn keyed_urls_never_leak_into_errors() {
    // Closed port → connect error on both the RPC and the API client.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    let v = JupPredict::new(Config {
        base_url: format!("http://127.0.0.1:{port}/v1?api-key=SECRETKEY"),
        api_key: None,
        rpc_url: format!("http://127.0.0.1:{port}/?api-key=SECRETKEY"),
        max_rps: Some(1000.0),
        state_dir: None,
        clob_url: format!("http://127.0.0.1:{port}"),
        gamma_url: format!("http://127.0.0.1:{port}"),
        ws_url: format!("ws://127.0.0.1:{port}"),
    });
    let signer = FakeSigner::new(1);
    let errs = [
        v.rpc.lamports("x").await.unwrap_err(),
        v.rpc.send("AA==").await.unwrap_err(),
        v.book("POLY-1").await.unwrap_err(),
        v.place_order(&buy("10"), &signer).await.unwrap_err(),
        v.claim("P", &signer).await.unwrap_err(),
    ];
    for e in errs {
        let (s, d) = (e.to_string(), format!("{e:?}"));
        assert!(!s.contains("SECRETKEY") && !d.contains("SECRETKEY"), "{d}");
        assert!(matches!(e, Error::Network(_)), "{d}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_execute_is_not_a_false_unknown() {
    let signer = FakeSigner::new(1);
    let inner = handler(Sc::new(signer.pubkey()));
    let f = serve(move |m: &str, p: &str, b: &Value| {
        if p == "/execute" {
            std::thread::sleep(Duration::from_millis(600)); // slower than the read timeout below
        }
        inner(m, p, b)
    })
    .await;
    let mut v = venue(&f);
    v.http.timeout = Duration::from_millis(200);
    let r = v.place_order(&buy("10"), &signer).await.unwrap();
    assert_eq!(r.status, OrderStatus::Pending);
}

#[tokio::test]
async fn insufficient_sol_rejected_before_signing() {
    let signer = FakeSigner::new(1);
    let mut sc = Sc::new(signer.pubkey());
    sc.lamports = 5_000_000;
    let f = serve(handler(sc)).await;
    let e = venue(&f)
        .place_order(&buy("10"), &signer)
        .await
        .unwrap_err();
    assert!(
        matches!(&e, Error::Rejected { code, .. } if code == "insufficient_sol"),
        "{e:?}"
    );
    assert!(f.calls("/execute").is_empty());
}

#[tokio::test]
async fn expired_blockhash_rebuilds_once_then_errors() {
    let signer = FakeSigner::new(1);
    let mut sc = Sc::new(signer.pubkey());
    sc.height = 995; // within EXPIRY_MARGIN of lastValidBlockHeight 1000
    let f = serve(handler(sc)).await;
    let e = venue(&f)
        .place_order(&buy("10"), &signer)
        .await
        .unwrap_err();
    assert!(
        matches!(&e, Error::Rejected { code, .. } if code == "blockhash_expired"),
        "{e:?}"
    );
    assert_eq!(f.calls("/orders").len(), 2);
    assert!(f.calls("/execute").is_empty());
}

#[tokio::test]
async fn foreign_tx_rejected() {
    let signer = FakeSigner::new(1);
    // API builds a tx whose fee payer is someone else
    let f = serve(handler(Sc::new(FakeSigner::new(2).pubkey()))).await;
    let e = venue(&f)
        .place_order(&buy("10"), &signer)
        .await
        .unwrap_err();
    assert!(
        matches!(&e, Error::Rejected { code, .. } if code == "tx_verify_failed"),
        "{e:?}"
    );
    assert!(f.calls("/execute").is_empty());
}

#[tokio::test]
async fn geo_block_maps() {
    let f = serve(|_: &str, _: &str, _: &Value| {
        (403, json!({"type": "permission_error", "code": "unsupported_region", "message": "Trading is not available in your region"}))
    })
    .await;
    let e = venue(&f)
        .place_order(&buy("10"), &FakeSigner::new(1))
        .await
        .unwrap_err();
    assert!(matches!(e, Error::GeoBlocked), "{e:?}");
}

#[tokio::test]
async fn execute_network_failure_is_unknown() {
    let signer = FakeSigner::new(1);
    let inner = handler(Sc::new(signer.pubkey()));
    let f = serve(move |m: &str, p: &str, b: &Value| {
        if p == "/execute" {
            (502, json!("bad gateway"))
        } else {
            inner(m, p, b)
        }
    })
    .await;
    let e = venue(&f)
        .place_order(&buy("10"), &signer)
        .await
        .unwrap_err();
    assert!(
        matches!(&e, Error::Unknown(m) if m.contains("tx ")),
        "{e:?}"
    );
}

#[tokio::test]
async fn local_validation() {
    let f = serve(|_: &str, p: &str, _: &Value| panic!("no request expected: {p}")).await;
    let v = venue(&f);
    let s = FakeSigner::new(1);
    let code = |e: Error| match e {
        Error::Rejected { code, .. } => code,
        e => panic!("{e:?}"),
    };
    assert_eq!(
        code(v.place_order(&buy("4.999999"), &s).await.unwrap_err()),
        "min_order"
    );
    let mut r = buy("10");
    r.kind = OrderKind::Limit {
        price: Decimal::new(5, 1),
        tif: TimeInForce::Gtc,
    };
    assert_eq!(
        code(v.place_order(&r, &s).await.unwrap_err()),
        "market_only"
    );
    r.kind = OrderKind::Stop {
        trigger_price: Decimal::new(5, 1),
        limit_price: None,
    };
    assert_eq!(
        code(v.place_order(&r, &s).await.unwrap_err()),
        "market_only"
    );
    let mut r = buy("10");
    r.outcome = None;
    assert_eq!(
        code(v.place_order(&r, &s).await.unwrap_err()),
        "outcome_required"
    );
    let mut r = buy("10");
    r.size = Size::Base(Decimal::ONE);
    assert_eq!(code(v.place_order(&r, &s).await.unwrap_err()), "bad_size");
    let mut r = buy("10");
    r.side = OrderSide::Sell;
    r.size = Size::Base("0.009".parse().unwrap());
    assert_eq!(
        code(v.place_order(&r, &s).await.unwrap_err()),
        "bad_size",
        "rounds to 0 shares"
    );
    assert_eq!(
        code(v.cancel_order("POLY-1", "x", &s).await.unwrap_err()),
        "no_cancel"
    );
}

#[tokio::test]
async fn sell_rounds_shares_down_and_targets_position() {
    let signer = FakeSigner::new(1);
    let mut sc = Sc::new(signer.pubkey());
    sc.take_usdc = 0;
    let f = serve(handler(sc)).await;
    let v = venue(&f);
    let mut r = buy("0");
    r.side = OrderSide::Sell;
    r.symbol = "POLY-555".into();
    r.outcome = Some(Side::No);
    r.size = Size::Base("1.239".parse().unwrap());
    v.place_order(&r, &signer).await.unwrap();
    let body = &f.calls("/orders")[0];
    assert_eq!(body["contractsMicro"], "1230000");
    assert_eq!(body["isBuy"], false);
    assert_eq!(
        body["positionPubkey"],
        "5yXyKEnUZzMkdS4DwG6zdmKMmtaYsK2v3wqEZy6R5FMP"
    );

    r.client_id = "c2".into();
    r.size = Size::Base(Decimal::from(300));
    let e = v.place_order(&r, &signer).await.unwrap_err();
    assert!(
        matches!(&e, Error::Rejected { code, .. } if code == "exceeds_position"),
        "{e:?}"
    );
    r.outcome = Some(Side::Yes);
    r.size = Size::Base(Decimal::ONE);
    let e = v.place_order(&r, &signer).await.unwrap_err();
    assert!(
        matches!(&e, Error::Rejected { code, .. } if code == "no_position"),
        "{e:?}"
    );
}

#[tokio::test]
async fn claim_via_own_rpc() {
    let signer = FakeSigner::new(1);
    let f = serve(handler(Sc::new(signer.pubkey()))).await;
    let v = venue(&f);
    assert_eq!(v.claim("NONE", &signer).await.unwrap(), None);
    let sig = v
        .claim("3h1zGmCwsRJnVk5BuRNMLacsjsuE3fEWRzMmHSzTnvzq", &signer)
        .await;
    // fake simulate takes 10 USDC by default → claim guard (max 0 out) must refuse
    assert!(
        matches!(&sig, Err(Error::Rejected { code, .. }) if code == "tx_guard"),
        "{sig:?}"
    );

    let mut sc = Sc::new(signer.pubkey());
    sc.take_usdc = 0;
    let f = serve(handler(sc)).await;
    let sig = venue(&f)
        .claim("3h1zGmCwsRJnVk5BuRNMLacsjsuE3fEWRzMmHSzTnvzq", &signer)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(f.rpc_calls("sendTransaction"), 1);
    assert!(f.calls("/execute").is_empty());
    let sent = f
        .calls("/rpc")
        .into_iter()
        .find(|b| b["method"] == "sendTransaction")
        .unwrap();
    assert_eq!(
        Tx::from_b64(sent["params"][0].as_str().unwrap())
            .unwrap()
            .signature_b58(),
        sig
    );
}

#[tokio::test]
async fn reads_via_fake() {
    let f = serve(handler(Sc::new(Pubkey([0; 32])))).await;
    let v = venue(&f);
    assert_eq!(v.events().await.unwrap().len(), 2);
    assert_eq!(v.markets().await.unwrap().len(), 3);
    // Only markets with Polymarket ids in the list get a ticker (one batch call).
    let t = v.tickers().await.unwrap();
    assert_eq!(t.len(), 1);
    assert_eq!(
        (t[0].market_id.as_str(), t[0].last),
        ("jupiter_predict:POLY-3215008", 0.97)
    );
    assert_eq!(
        f.calls("/clob/midpoints")[0],
        json!([{"token_id": TOK_FED}])
    );
    assert_eq!(f.calls("/events").len(), 1, "events cached");

    // POLY-1 isn't listed: its ids come from Gamma, once.
    let b = v.book("POLY-1").await.unwrap();
    assert_eq!(
        (b.bids[0].price, b.asks[0].price),
        (0.969, 0.971),
        "best first"
    );
    assert_eq!(v.ticker("POLY-1").await.unwrap().last, 0.97);
    let c = v.candles("POLY-1", "15m", 0, i64::MAX).await.unwrap();
    assert_eq!(c.len(), 2);
    assert_eq!((c[0].open, c[0].close), (0.9615, 0.97));
    assert!(v.candles("POLY-1", "7m", 0, 1).await.is_err());
    assert_eq!(f.calls("/gamma/markets/1").len(), 1, "ids cached");
    assert!(f.calls("/orderbook").is_empty() && f.calls("/markets/").is_empty());

    // Team markets (POLY-<n>-<idx>) are never guessed from Gamma ids.
    assert!(matches!(
        v.book("POLY-7-1").await,
        Err(Error::Rejected { code, .. }) if code == "unknown_market"
    ));

    // Fee preview: $20 Yes buy on POLY-1's asks (0.971 ×7, 0.973 ×5 ≈ $12), venue rate 0.05.
    let q = v
        .quote(
            "POLY-1",
            OrderSide::Buy,
            Side::Yes,
            &Size::Usd("20".parse().unwrap()),
        )
        .await
        .unwrap();
    assert!(q.partial, "12 contracts can't absorb $20");
    assert!((q.contracts - 12.0).abs() < 1e-9);
    let fee = crate::fees(7.0, 0.971, 0.05);
    let fee2 = crate::fees(5.0, 0.973, 0.05);
    assert!((q.fee_usd - (fee.0 + fee.1 + fee2.0 + fee2.1)).abs() < 1e-9);
    assert!((q.total_usd - (q.notional_usd + q.fee_usd)).abs() < 1e-9);
    // No sell walks the Yes asks flipped: 1 − 0.971 = 0.029 first.
    let q = v
        .quote(
            "POLY-1",
            OrderSide::Sell,
            Side::No,
            &Size::Base("3".parse().unwrap()),
        )
        .await
        .unwrap();
    assert!((q.avg_price - 0.029).abs() < 1e-9);
    assert_eq!(
        f.calls("/gamma/markets?").len(),
        0,
        "fee rate came with the Gamma lookup"
    );
    let a = v.account(&Pubkey([0; 32])).await.unwrap();
    assert_eq!(a.positions.len(), 3);
    assert_eq!(a.status, VenueStatus::Ok);
    assert_eq!(
        a.available_usd,
        Some(100.0),
        "USDC only, other mints ignored"
    );
    assert_eq!(a.open_orders.len(), 1);
    let o = &a.open_orders[0];
    assert_eq!(
        (o.symbol.as_str(), o.venue_order_id.as_str()),
        ("POLY-1", "OrdPk1")
    );
    assert_eq!(
        (o.side, o.outcome, o.status),
        (OrderSide::Buy, Some(Side::No), OrderStatus::Pending)
    );
    assert!((o.size - 2.5).abs() < 1e-9);
    assert_eq!(o.created_at, Some(1_765_100_000_000));
    assert!((a.equity_usd - (58.12 * 0.08 + 117.254 + 10.0)).abs() < 1e-9);
}

/// Fake Polymarket market WebSocket: on subscribe, sends a snapshot of each asked token, then
/// one price change moving the best bid of the first token. Ignores PINGs.
async fn ws_serve() -> String {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", l.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((sock, _)) = l.accept().await {
            tokio::spawn(async move {
                let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
                while let Some(Ok(Message::Text(t))) = ws.next().await {
                    let Ok(sub) = serde_json::from_str::<Value>(&t) else {
                        continue;
                    };
                    let ids: Vec<String> = sub["assets_ids"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect();
                    let snap: Vec<Value> = ids
                        .iter()
                        .map(|t| {
                            let mut b = pm_book(t);
                            b["event_type"] = json!("book");
                            b
                        })
                        .collect();
                    ws.send(Message::text(Value::from(snap).to_string()))
                        .await
                        .unwrap();
                    let change = json!({"event_type": "price_change", "market": "0xc1",
                        "timestamp": "1700000000001",
                        "price_changes": [{"asset_id": ids[0], "price": "0.970", "size": "50",
                            "side": "BUY", "best_bid": "0.970", "best_ask": "0.971"}]});
                    ws.send(Message::text(change.to_string())).await.unwrap();
                    let trade = json!({"event_type": "last_trade_price", "asset_id": ids[0],
                        "price": "0.971", "size": "12", "side": "BUY",
                        "timestamp": "1700000000002"});
                    ws.send(Message::text(trade.to_string())).await.unwrap();
                }
            });
        }
    });
    url
}

#[tokio::test]
async fn run_streams_market_data_from_polymarket_and_polls_account() {
    let f = serve(handler(Sc::new(Pubkey([0; 32])))).await;
    let v = JupPredict::new(Config {
        ws_url: ws_serve().await,
        ..venue(&f).cfg.clone()
    });
    let sym = || "POLY-1".to_string();
    let (_stx, srx) = watch::channel(vec![
        Subscription::Ticker { symbol: sym() },
        Subscription::Book { symbol: sym() },
        Subscription::Trades { symbol: sym() },
        Subscription::Candles {
            symbol: sym(),
            interval: "1m".into(),
        },
        Subscription::Account {
            owner: Pubkey([0; 32]),
        },
    ]);
    let (tx, mut rx) = mpsc::channel(64);
    let id = "jupiter_predict:POLY-1";
    let (mut ok, mut books, mut mids, mut trade, mut candle, mut account) =
        (false, 0, vec![], false, false, false);
    let collect = async {
        while !(ok && books >= 2 && mids.len() >= 2 && trade && candle && account) {
            match rx.recv().await.unwrap() {
                Event::Status {
                    status: VenueStatus::Ok,
                    ..
                } => ok = true,
                Event::Book { market_id, .. } if market_id == id => books += 1,
                Event::Ticker(t) if t.market_id == id => mids.push(t.last),
                Event::Trades { market_id, trades } if market_id == id => {
                    trade = trades[0].size == 12.0;
                }
                Event::Candle { market_id, .. } if market_id == id => candle = true,
                Event::Account(_) => account = true,
                _ => {}
            }
        }
    };
    tokio::select! {
        r = v.run(srx, tx) => panic!("run exited: {r:?}"),
        r = tokio::time::timeout(Duration::from_secs(10), collect) => r.unwrap(),
    }
    // snapshot mid (0.969+0.971)/2, then the bid moves to 0.970
    assert!(
        (mids[0] - 0.970).abs() < 1e-9 && (mids[1] - 0.9705).abs() < 1e-9,
        "{mids:?}"
    );
    assert!(
        f.calls("/orderbook").is_empty(),
        "no market data from Jupiter"
    );
}

#[test]
fn status_is_the_worse_of_account_and_feed() {
    use crate::worst;
    use VenueStatus::*;
    assert_eq!(worst(None, None), None);
    assert_eq!(worst(Some(Ok), None), Some(Ok));
    assert_eq!(worst(Some(Ok), Some(Stale)), Some(Stale));
    assert_eq!(worst(Some(Disconnected), Some(Stale)), Some(Disconnected));
}

#[tokio::test]
async fn run_returns_when_subs_dropped() {
    let f = serve(handler(Sc::new(Pubkey([0; 32])))).await;
    let v = venue(&f);
    let (stx, srx) = watch::channel(vec![]);
    let (tx, _rx) = mpsc::channel(4);
    drop(stx);
    tokio::time::timeout(Duration::from_secs(2), v.run(srx, tx))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn events_cache_single_flight_and_serves_stale_while_refreshing() {
    let inner = handler(Sc::new(Pubkey([0; 32])));
    let f = serve(move |m: &str, p: &str, b: &Value| {
        if p.starts_with("/events") {
            std::thread::sleep(Duration::from_millis(400));
        }
        inner(m, p, b)
    })
    .await;
    let v = std::sync::Arc::new(venue(&f));
    // concurrent cold loads → one fetch
    let (a, b) = tokio::join!(v.events(), v.markets());
    assert_eq!((a.unwrap().len(), b.unwrap().len()), (2, 3));
    assert_eq!(f.calls("/events").len(), 1);
    // expire the cache, start a refresh, and read while it is in flight
    {
        let mut c = v.events.lock().unwrap();
        let ev = c.as_ref().unwrap().1.clone();
        *c = Some((tokio::time::Instant::now() - Duration::from_secs(3600), ev));
    }
    let v2 = v.clone();
    let refresh = tokio::spawn(async move { v2.tickers().await.unwrap().len() });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let t0 = std::time::Instant::now();
    assert_eq!(v.events().await.unwrap().len(), 2);
    assert!(
        t0.elapsed() < Duration::from_millis(200),
        "stale served without waiting: {:?}",
        t0.elapsed()
    );
    assert_eq!(
        refresh.await.unwrap(),
        1,
        "tickers only for markets with Polymarket ids"
    );
    assert_eq!(f.calls("/events").len(), 2);
}

// ---- order tracking / reconciliation (double-buy protection) ----

#[tokio::test]
async fn order_record_survives_restart() {
    let signer = FakeSigner::new(1);
    let f = serve(handler(Sc::new(signer.pubkey()))).await;
    let dir = tmp_dir("restart");
    venue_in(&f, Some(dir.clone()))
        .place_order(&buy("10"), &signer)
        .await
        .unwrap();
    // fresh instance = app restart
    let st = venue_in(&f, Some(dir.clone()))
        .order_status(&signer.pubkey(), "c1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(st.status, OrderStatus::PartiallyFilled);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn unknown_client_id_is_never_reported_absent() {
    let f = serve(handler(Sc::new(Pubkey([0; 32])))).await;
    let e = venue(&f)
        .order_status(&Pubkey([0; 32]), "never-recorded")
        .await
        .unwrap_err();
    assert!(matches!(e, Error::Unknown(_)), "{e:?}");
}

/// Token accounts the RPC didn't list can't be guarded, so nothing is signed.
#[tokio::test]
async fn missing_token_accounts_block_the_order() {
    let signer = FakeSigner::new(1);
    let inner = handler(Sc::new(signer.pubkey()));
    let f = serve(move |m: &str, p: &str, b: &Value| {
        if b["method"] == "getTokenAccountsByOwner" {
            return (200, json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        }
        inner(m, p, b)
    })
    .await;
    let e = venue(&f)
        .place_order(&buy("10"), &signer)
        .await
        .unwrap_err();
    assert!(matches!(e, Error::Decode(_)), "{e:?}");
    assert!(f.calls("/execute").is_empty());
}

#[tokio::test]
async fn persist_failure_blocks_send() {
    let signer = FakeSigner::new(1);
    let f = serve(handler(Sc::new(signer.pubkey()))).await;
    let file = tmp_dir("notadir");
    std::fs::write(&file, b"x").unwrap();
    let e = venue_in(&f, Some(file.clone()))
        .place_order(&buy("10"), &signer)
        .await
        .unwrap_err();
    assert!(matches!(e, Error::Other(_)), "{e:?}");
    assert!(f.calls("/execute").is_empty());
    std::fs::remove_file(file).unwrap();
}

#[tokio::test]
async fn rebuild_tracks_second_attempt_only() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let signer = FakeSigner::new(1);
    let inner = handler(Sc::new(signer.pubkey()));
    let (builds, heights) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let f = serve(move |m: &str, p: &str, b: &Value| {
        if p == "/orders" && m == "POST" {
            let n = builds.fetch_add(1, SeqCst) + 1;
            let (_, mut v) = inner(m, p, b);
            v["order"]["orderPubkey"] = json!(format!("OrderPk{n}"));
            return (200, v);
        }
        if p == "/rpc" && b["method"] == "getBlockHeight" {
            let h = if heights.fetch_add(1, SeqCst) == 0 {
                995
            } else {
                100
            }; // 1st attempt expired
            return (200, json!({"jsonrpc": "2.0", "id": 1, "result": h}));
        }
        inner(m, p, b)
    })
    .await;
    let v = venue(&f);
    let r = v.place_order(&buy("10"), &signer).await.unwrap();
    assert_eq!(f.calls("/orders").len(), 2);
    assert_eq!(r.venue_order_id.as_deref(), Some("OrderPk2"));
    let t = v.tracks.get("c1").unwrap();
    assert_eq!(t.order_pubkey.as_deref(), Some("OrderPk2"));
    assert_eq!(
        Some(t.signature),
        r.tx_signature,
        "record pairs attempt-2 pubkey with attempt-2 signature"
    );
    v.order_status(&signer.pubkey(), "c1").await.unwrap();
    let paths: Vec<String> = f
        .log
        .lock()
        .unwrap()
        .iter()
        .map(|c| c.1.clone())
        .filter(|p| p.starts_with("/orders/status/"))
        .collect();
    assert_eq!(paths, vec!["/orders/status/OrderPk2"]);
}

#[tokio::test]
async fn missing_order_pubkey_reconciles_by_signature() {
    use std::sync::atomic::Ordering::SeqCst;
    let signer = FakeSigner::new(1);
    let inner = handler(Sc::new(signer.pubkey()));
    let status = std::sync::Arc::new(std::sync::Mutex::new(
        json!({"confirmationStatus": "confirmed", "err": null}),
    ));
    let height = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(100));
    let (s2, h2) = (status.clone(), height.clone());
    let f = serve(move |m: &str, p: &str, b: &Value| {
        let rpc = |r: Value| (200, json!({"jsonrpc": "2.0", "id": 1, "result": r}));
        match (m, p) {
            ("POST", "/orders") => {
                let (_, mut v) = inner(m, p, b);
                v.as_object_mut().unwrap().remove("order");
                (200, v)
            }
            (_, "/rpc") if b["method"] == "getSignatureStatuses" => {
                rpc(json!({"value": [*s2.lock().unwrap()]}))
            }
            (_, "/rpc") if b["method"] == "getBlockHeight" => rpc(json!(h2.load(SeqCst))),
            _ => inner(m, p, b),
        }
    })
    .await;
    let v = venue(&f);
    let r = v.place_order(&buy("10"), &signer).await.unwrap();
    assert_eq!(r.venue_order_id, None);
    let st = v
        .order_status(&signer.pubkey(), "c1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(st.status, OrderStatus::Pending);
    assert_eq!(st.tx_signature, r.tx_signature);
    // not landed, blockhash still valid → still Pending (could land)
    *status.lock().unwrap() = Value::Null;
    assert_eq!(
        v.order_status(&signer.pubkey(), "c1")
            .await
            .unwrap()
            .unwrap()
            .status,
        OrderStatus::Pending
    );
    // expired but seen at processed → may still confirm, never absent
    height.store(2000, SeqCst);
    *status.lock().unwrap() = json!({"confirmationStatus": "processed", "err": null});
    assert!(matches!(
        v.order_status(&signer.pubkey(), "c1").await,
        Err(Error::Unknown(_))
    ));
    // not landed and expired → proven absent
    *status.lock().unwrap() = Value::Null;
    assert_eq!(v.order_status(&signer.pubkey(), "c1").await.unwrap(), None);
    // same client id again → rejected before anything is built
    let n = f.calls("/orders").len();
    let e = v.place_order(&buy("10"), &signer).await.unwrap_err();
    assert!(
        matches!(e, Error::Rejected { ref code, .. } if code == "duplicate_client_id"),
        "{e:?}"
    );
    assert_eq!(f.calls("/orders").len(), n);
}
