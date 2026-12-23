//! The venue against a local fake of the HTTP API, plus read-only checks of the live one.

use super::*;
use crate::action::tests::TestKey;
use desk_model::{OrderSide, OrderStatus, Size, TimeInForce};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ME: Pubkey = Pubkey([7; 32]);

/// Answers by `type` for /info ("type:dex" for a builder exchange; the last one repeats) and in
/// order for /exchange.
#[derive(Default)]
struct Script {
    info: HashMap<&'static str, VecDeque<Value>>,
    exchange: VecDeque<Value>,
    sent: Vec<Value>,
    asked: Vec<String>,
}

async fn fake(script: Script) -> (Hyperliquid, Arc<Mutex<Script>>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let script = Arc::new(Mutex::new(script));
    let s = script.clone();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            let s = s.clone();
            tokio::spawn(async move {
                let mut buf = vec![];
                let (head, body) = loop {
                    let mut chunk = [0; 4096];
                    let n = c.read(&mut chunk).await.unwrap();
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else {
                        continue;
                    };
                    let len = head
                        .to_lowercase()
                        .split("content-length: ")
                        .nth(1)
                        .and_then(|r| r.lines().next()?.parse::<usize>().ok())
                        .unwrap();
                    if body.len() >= len {
                        break (head.to_owned(), body.to_owned());
                    }
                };
                let body: Value = serde_json::from_str(&body).unwrap();
                let answer = {
                    let mut s = s.lock().unwrap();
                    if head.starts_with("POST /exchange") {
                        s.sent.push(body["action"].clone());
                        s.exchange.pop_front()
                    } else {
                        let kind = body["type"].as_str().unwrap();
                        let dex = body["dex"].as_str().unwrap_or_default();
                        let key = match dex {
                            "" | "ALL_DEXS" => kind.to_owned(),
                            dex => format!("{kind}:{dex}"),
                        };
                        s.asked.push(key.clone());
                        let q = s.info.get_mut(key.as_str()).expect(&key);
                        if q.len() > 1 {
                            q.pop_front()
                        } else {
                            q.front().cloned()
                        }
                    }
                };
                // no answer scripted: drop the connection, as a network loss would
                let Some(answer) = answer else { return };
                let answer = answer.to_string();
                let out = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}",
                    answer.len()
                );
                c.write_all(out.as_bytes()).await.unwrap();
            });
        }
    });
    let hl = Hyperliquid::new(Config {
        url,
        state_dir: None,
    });
    hl.set_user(Some("0xme".into()));
    (hl, script)
}

fn base() -> Script {
    let meta = json!([
        {"universe": [{"name":"BTC","szDecimals":5,"maxLeverage":40},{"name":"SOL","szDecimals":2,"maxLeverage":20}]},
        [{"markPx":"47000"},{"markPx":"60"}]
    ]);
    let mut s = Script::default();
    s.info.insert("metaAndAssetCtxs", [meta].into());
    s.info.insert("perpDexs", [json!([null])].into());
    let no_spot = json!([{"tokens": [], "universe": []}, []]);
    s.info.insert("spotMetaAndAssetCtxs", [no_spot].into());
    s.info.insert("twapHistory", [json!([])].into());
    s
}

fn answer(statuses: Value) -> Value {
    json!({"status":"ok","response":{"type":"order","data":{"statuses":statuses}}})
}

fn limit(n: u8) -> OrderRequest {
    OrderRequest {
        client_id: format!("00000000-0000-4000-8000-0000000000{n:02}"),
        symbol: "SOL".into(),
        side: OrderSide::Buy,
        outcome: None,
        kind: OrderKind::Limit {
            price: "59".parse().unwrap(),
            tif: TimeInForce::Gtc,
        },
        size: Size::Base("1".parse().unwrap()),
        reduce_only: false,
        leverage: None,
        take_profit: None,
        stop_loss: None,
    }
}

#[tokio::test]
async fn a_batch_is_one_signed_action() {
    let mut s = base();
    s.exchange.push_back(answer(json!([
        {"resting": {"oid": 1}}, {"error": "Insufficient margin"}
    ])));
    let (hl, script) = fake(s).await;
    let r = hl
        .place_orders(&[limit(1), limit(2)], &TestKey::new())
        .await;
    assert_eq!(r[0].as_ref().unwrap().venue_order_id.as_deref(), Some("1"));
    assert!(matches!(&r[1], Err(Error::Rejected { message, .. }) if message.contains("margin")));
    let sent = &script.lock().unwrap().sent;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["orders"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn leverage_goes_first_and_blocks_the_order_when_refused() {
    let current = json!({"leverage": {"type": "cross", "value": 20}});
    let mut req = limit(1);
    req.leverage = Some(5);
    let mut s = base();
    s.info.insert("activeAssetData", [current].into());
    s.exchange
        .push_back(json!({"status":"err","response":"too low"}));
    let (hl, script) = fake(s).await;
    let r = hl.place_order(&req, &TestKey::new()).await;
    assert!(matches!(r, Err(Error::Rejected { message, .. }) if message.contains("not sent")));
    let sent = &script.lock().unwrap().sent;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["type"], "updateLeverage");
}

/// The answer is lost, the order is there: it must be found, and a retry must not send again.
#[tokio::test]
async fn a_lost_answer_is_looked_up_not_resent() {
    let open =
        json!({"status":"order","order":{"status":"open","order":{"oid":5,"sz":"1","origSz":"1"}}});
    let mut s = base();
    s.info.insert("orderStatus", [open].into());
    let (hl, script) = fake(s).await;
    let key = TestKey::new();
    let first = hl.place_order(&limit(1), &key).await.unwrap();
    assert_eq!(
        (first.status, first.venue_order_id.as_deref()),
        (OrderStatus::Open, Some("5"))
    );
    hl.place_order(&limit(1), &key).await.unwrap();
    assert_eq!(script.lock().unwrap().sent.len(), 1);
}

#[tokio::test]
async fn an_unseen_order_stays_unknown_until_it_expired() {
    let mut s = base();
    s.info
        .insert("orderStatus", [json!({"status":"unknownOid"})].into());
    let (hl, _) = fake(s).await;
    let id = limit(1).client_id;
    hl.intents.record(&id, now_ms(), now_ms()).unwrap();
    assert!(matches!(
        hl.order_status(&ME, &id).await,
        Err(Error::Unknown(_))
    ));
    let old = limit(2).client_id;
    hl.intents
        .record(&old, now_ms() - 60_000, now_ms())
        .unwrap();
    assert!(hl.order_status(&ME, &old).await.unwrap().is_none());
}

#[tokio::test]
async fn a_new_stop_is_placed_before_the_old_one_goes() {
    let stop = |oid: u64| json!({"coin":"SOL","side":"A","oid":oid,"orderType":"Stop Market","isPositionTpsl":true});
    // it came with the entry, so it isn't the position's own
    let child = json!({"coin":"SOL","side":"A","oid":3,"orderType":"Stop Market","isPositionTpsl":false,"reduceOnly":true});
    let short_entry = json!({"coin":"SOL","side":"A","oid":4,"orderType":"Stop Market","isPositionTpsl":false,"reduceOnly":false});
    let mut s = base();
    let position = json!({"assetPositions":[{"position":{"coin":"SOL","szi":"2.5"}}]});
    s.info.insert("clearinghouseState", [position].into());
    s.info.insert(
        "frontendOpenOrders",
        [
            json!([stop(1), child, short_entry]),
            json!([stop(1), child, short_entry, stop(2)]),
        ]
        .into(),
    );
    s.exchange = [
        answer(json!(["waitingForTrigger"])),
        answer(json!(["success", "success"])),
    ]
    .into();
    let (hl, script) = fake(s).await;
    let sl = TpSl {
        trigger_price: "55".parse().unwrap(),
        limit_price: None,
    };
    let key = TestKey::new();
    hl.set_position_tpsl("SOL", Side::Long, None, Some(&sl), &key)
        .await
        .unwrap();
    {
        let sent = &script.lock().unwrap().sent;
        assert_eq!(sent[0]["grouping"], "positionTpsl");
        assert_eq!(sent[0]["orders"][0]["s"], "2.5");
        assert_eq!(
            sent[1]["cancels"],
            json!([{"a": 1, "o": 1}, {"a": 1, "o": 3}])
        );
    }
    let wrong_side = hl
        .set_position_tpsl("SOL", Side::Short, None, Some(&sl), &key)
        .await;
    assert!(matches!(wrong_side, Err(Error::Rejected { .. })));
}

#[tokio::test]
async fn cancel_all_keeps_exits_and_reports_refusals() {
    let row = |oid: u64, kind: &str, reduce: bool| json!({"coin":"SOL","side":"B","oid":oid,"orderType":kind,"isPositionTpsl":false,"reduceOnly":reduce});
    let mut s = base();
    let rows = json!([
        row(1, "Limit", false),
        row(2, "Stop Market", true),
        row(3, "Stop Market", false),
        row(4, "Limit", true),
        row(5, "Take Profit Limit", true)
    ]);
    s.info.insert("frontendOpenOrders", [rows].into());
    s.exchange = [
        answer(json!(["success", "success", "success"])),
        answer(json!(["success", {"error": "Too busy"}, "success"])),
    ]
    .into();
    let (hl, script) = fake(s).await;
    let key = TestKey::new();
    assert_eq!(hl.cancel_all(None, &key).await.unwrap(), 3);
    let sent = script.lock().unwrap().sent[0]["cancels"].clone();
    assert_eq!(
        sent,
        json!([{"a": 1, "o": 1}, {"a": 1, "o": 3}, {"a": 1, "o": 4}])
    );
    let e = hl.cancel_all(None, &key).await.unwrap_err().to_string();
    assert!(e.contains("2 of 3") && e.contains("Too busy"), "{e}");
}

fn guarded(n: u8) -> OrderRequest {
    let mut req = limit(n);
    req.kind = OrderKind::Market { slippage_bps: None };
    req.stop_loss = Some(TpSl {
        trigger_price: "55".parse().unwrap(),
        limit_price: None,
    });
    req
}

/// The venue drops a part-filled order's own stop, so the filled part needs another.
#[tokio::test]
async fn a_part_fill_gets_its_own_stop() {
    let part = answer(json!([
        {"filled": {"totalSz": "0.4", "avgPx": "60", "oid": 1}}, "waitingForFill"
    ]));
    let mut s = base();
    s.exchange = [
        part,
        answer(json!(["waitingForTrigger"])),
        answer(json!([{"filled": {"totalSz": "0.4", "avgPx": "60", "oid": 3}}, "waitingForFill"])),
        answer(json!([{"error": "Bad trigger"}])),
    ]
    .into();
    let (hl, script) = fake(s).await;
    let key = TestKey::new();
    let r = hl.place_order(&guarded(1), &key).await.unwrap();
    assert_eq!(r.message, None);
    {
        let sent = &script.lock().unwrap().sent;
        assert_eq!(sent[1]["grouping"], "na");
        let stop = &sent[1]["orders"][0];
        assert_eq!((&stop["s"], &stop["r"]), (&json!("0.4"), &json!(true)));
        assert_eq!(stop["t"]["trigger"]["triggerPx"], "55");
    }
    let r = hl.place_order(&guarded(2), &key).await.unwrap();
    assert!(r.message.unwrap().contains("NO stop-loss"));
}

#[tokio::test]
async fn cancelling_a_part_filled_entry_keeps_its_stop() {
    let row = |sz: &str| {
        json!({"coin":"SOL","side":"B","oid":1,"orderType":"Limit","reduceOnly":false,
        "origSz":"1","sz":sz,"children":[{"coin":"SOL","side":"A","oid":2,"orderType":"Stop Market",
        "triggerPx":"55","limitPx":"49.5","reduceOnly":true}]})
    };
    let status = |sz: &str| json!({"status":"order","order":{"status":"open","order":row(sz)}});
    let mut s = base();
    // it fills further while the cancel is on its way
    s.info
        .insert("orderStatus", [status("0.9"), status("0.7")].into());
    s.info.insert("frontendOpenOrders", [json!([])].into());
    s.exchange = [
        answer(json!(["success"])),
        answer(json!(["waitingForTrigger"])),
    ]
    .into();
    let (hl, script) = fake(s).await;
    hl.cancel_order("SOL", "1", &TestKey::new()).await.unwrap();
    let sent = &script.lock().unwrap().sent;
    assert_eq!(sent[1]["orders"][0]["s"], "0.3");
    assert_eq!(sent[1]["orders"][0]["t"]["trigger"]["tpsl"], "sl");
}

/// An open entry for 1 SOL with a stop at 55, and what the account shows next to it.
fn entry(kind: &str, left: &str) -> Value {
    json!({"coin":"SOL","side":"B","oid":1,"orderType":kind,"reduceOnly":false,"tif":"Gtc",
    "limitPx":"59","origSz":"1","sz":left,"children":[own_stop()]})
}

fn own_stop() -> Value {
    json!({"coin":"SOL","side":"A","oid":2,"orderType":"Stop Market","triggerPx":"55",
    "limitPx":"49.5","sz":"1","origSz":"1","reduceOnly":true,"children":[]})
}

/// The guard as it was sent, as an open order.
fn placed_guard(sent: &Value, oid: u64) -> Value {
    let o = &sent["orders"][0];
    json!({"coin":"SOL","side":"A","oid":oid,"orderType":"Stop Market","reduceOnly":true,
    "triggerPx":o["t"]["trigger"]["triggerPx"],"limitPx":o["p"],"sz":o["s"],"origSz":o["s"],"cloid":o["c"]})
}

/// Reads the account with these rows, then does what the read asks for.
async fn read(
    hl: &Hyperliquid,
    script: &Mutex<Script>,
    held: &str,
    rows: Value,
    signer: Option<&dyn Signer>,
) -> Vec<String> {
    let perp = json!({"marginSummary":{"accountValue":"100","totalMarginUsed":"0"},"withdrawable":"100",
        "assetPositions":[{"position":{"coin":"SOL","szi":held,"entryPx":"59","positionValue":"59"}}]});
    {
        let info = &mut script.lock().unwrap().info;
        info.insert("clearinghouseState", [perp].into());
        info.insert("spotClearinghouseState", [json!({"balances":[]})].into());
        info.insert("userAbstraction", [json!("default")].into());
        info.insert("frontendOpenOrders", [rows].into());
    }
    hl.account(&ME).await.unwrap();
    hl.guard_fills(signer).await
}

#[tokio::test]
async fn a_resting_entry_is_guarded_as_it_fills() {
    let mut s = base();
    s.exchange = [
        answer(json!(["waitingForTrigger"])),
        answer(json!(["waitingForTrigger"])),
        answer(json!(["success"])),
        answer(json!(["success"])),
    ]
    .into();
    let (hl, script) = fake(s).await;
    let key = TestKey::new();
    let sent = |n: usize| script.lock().unwrap().sent[n].clone();
    let count = || script.lock().unwrap().sent.len();

    // nothing filled: nothing to do. Then a part, while nothing may sign: said once
    assert!(
        read(&hl, &script, "0", json!([entry("Limit", "1")]), None)
            .await
            .is_empty()
    );
    let part = json!([entry("Limit", "0.6")]);
    let told = read(&hl, &script, "0.4", part.clone(), None).await;
    assert!(told.len() == 1 && told[0].contains("0.4 SOL") && told[0].contains("NO stop-loss"));
    assert!(
        read(&hl, &script, "0.4", part.clone(), None)
            .await
            .is_empty()
    );
    assert_eq!(count(), 0);

    assert!(read(&hl, &script, "0.4", part, Some(&key)).await.is_empty());
    let first = sent(0)["orders"][0].clone();
    assert_eq!((&first["s"], &first["r"]), (&json!("0.4"), &json!(true)));
    assert_eq!(first["t"]["trigger"]["triggerPx"], "55");

    // already guarded; the trader may also have removed it: not put back
    let guard = placed_guard(&sent(0), 10);
    read(
        &hl,
        &script,
        "0.4",
        json!([entry("Limit", "0.6"), guard]),
        Some(&key),
    )
    .await;
    read(
        &hl,
        &script,
        "0.4",
        json!([entry("Limit", "0.6")]),
        Some(&key),
    )
    .await;
    assert_eq!(count(), 1);

    // more fills, first seen with the old position: a bigger one goes in, then the smaller one
    // comes out
    read(
        &hl,
        &script,
        "0.4",
        json!([entry("Limit", "0.3"), guard]),
        Some(&key),
    )
    .await;
    assert_eq!(count(), 1);
    read(
        &hl,
        &script,
        "0.7",
        json!([entry("Limit", "0.3"), guard]),
        Some(&key),
    )
    .await;
    assert_eq!(sent(1)["orders"][0]["s"], "0.7");
    assert_eq!(sent(2)["cancels"], json!([{"a": 1, "o": 10}]));

    // all filled: the entry's own stop is live, so the guard goes
    let status =
        json!({"status":"order","order":{"status":"filled","order":entry("Limit", "0.0")}});
    script
        .lock()
        .unwrap()
        .info
        .insert("orderStatus", [status].into());
    let guard = placed_guard(&sent(1), 11);
    // not while the entry's own stop isn't there yet
    read(&hl, &script, "1", json!([guard]), Some(&key)).await;
    assert_eq!(count(), 3);
    read(&hl, &script, "1", json!([own_stop(), guard]), Some(&key)).await;
    assert_eq!(sent(3)["cancels"], json!([{"a": 1, "o": 11}]));
    read(&hl, &script, "1", json!([own_stop()]), Some(&key)).await;
    assert_eq!(count(), 4);
}

/// A triggered stop entry that fills in part ends, and the venue drops its stop-loss with it.
#[tokio::test]
async fn a_part_filled_stop_entry_is_guarded() {
    let mut s = base();
    s.exchange = [answer(json!(["waitingForTrigger"]))].into();
    let ended =
        json!({"status":"order","order":{"status":"canceled","order":entry("Stop Market", "0.6")}});
    s.info.insert("orderStatus", [ended].into());
    let (hl, script) = fake(s).await;
    let key = TestKey::new();
    read(
        &hl,
        &script,
        "0",
        json!([entry("Stop Market", "1")]),
        Some(&key),
    )
    .await;
    for _ in 0..2 {
        assert!(
            read(&hl, &script, "0.4", json!([]), Some(&key))
                .await
                .is_empty()
        );
    }
    let sent = &script.lock().unwrap().sent;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["orders"][0]["s"], "0.4");
}

#[test]
fn an_open_limit_names_its_terms() {
    let perp = json!({"marginSummary":{"accountValue":"0"},"withdrawable":"0","assetPositions":[]});
    let terms = |tif: Value| {
        let mut row = entry("Limit", "1");
        row["timestamp"] = json!(1);
        row["tif"] = tif;
        let a = parse::account(parse::Read {
            perps: &[(String::new(), perp.clone())],
            spot: &json!({"balances":[]}),
            mode: "default",
            orders: &json!([row]),
            pairs: &[],
            twaps: vec![],
        })
        .unwrap();
        a.open_orders[0].terms.clone()
    };
    let t = terms(json!("Alo")).unwrap();
    assert!(t.post_only && t.take_profit.is_none());
    assert_eq!(t.stop_loss.unwrap().trigger_price, Decimal::from(55));
    assert!(!terms(json!("Gtc")).unwrap().post_only);
    assert_eq!(terms(Value::Null), None);
}

#[tokio::test]
async fn a_post_only_order_moves_in_one_action() {
    let mut s = base();
    s.exchange = [
        answer(json!([{"resting": {"oid": 2}}])),
        answer(json!([{"error": "Post only order would have immediately matched"}])),
    ]
    .into();
    let ended = json!({"coin":"SOL","side":"B","oid":1,"origSz":"1","sz":"0.4"});
    s.info.insert(
        "orderStatus",
        [json!({"status":"order","order":{"status":"canceled","order":ended}})].into(),
    );
    let (hl, script) = fake(s).await;
    let key = TestKey::new();
    // the venue would turn a plain limit into a post-only one, and may drop exits
    assert_eq!(hl.move_order("1", &limit(1), &key).await.unwrap(), None);
    let req = limit_alo(1);
    let mut with_stop = req.clone();
    with_stop.stop_loss = guarded(1).stop_loss;
    assert_eq!(hl.move_order("1", &with_stop, &key).await.unwrap(), None);
    assert!(script.lock().unwrap().sent.is_empty());

    let r = hl.move_order("1", &req, &key).await.unwrap().unwrap();
    assert_eq!(r.venue_order_id.as_deref(), Some("2"));
    let sent = script.lock().unwrap().sent.clone();
    let want = json!({"type":"batchModify","modifies":[{"oid":1,"order":
        {"a":1,"b":true,"p":"58","s":"1","r":false,"t":{"limit":{"tif":"Alo"}},
         "c":"0x00000000000040008000000000000001"}}]});
    assert_eq!(sent, [want], "no always_place flag");
    assert!(hl.move_order("1", &limit_alo(2), &key).await.is_err());
    let now = hl.on_book(&ME, "SOL", "1").await.unwrap().unwrap();
    assert_eq!((now.is_open, now.left), (false, "0.4".parse().unwrap()));
}

fn limit_alo(n: u8) -> OrderRequest {
    OrderRequest {
        kind: OrderKind::Limit {
            price: "58".parse().unwrap(),
            tif: TimeInForce::PostOnly,
        },
        ..limit(n)
    }
}

#[tokio::test]
async fn leverage_is_read_and_keeps_the_margin_mode() {
    let mut s = base();
    let now = json!({"leverage": {"type": "isolated", "value": 12}});
    s.info.insert("activeAssetData", [now].into());
    s.exchange
        .push_back(json!({"status":"ok","response":{"type":"default"}}));
    s.exchange
        .push_back(answer(json!([{"resting": {"oid": 1}}])));
    let (hl, script) = fake(s).await;
    assert_eq!(hl.leverage(&ME, "SOL").await.unwrap(), Some(12));
    let mut req = limit(1);
    req.leverage = Some(3);
    hl.place_order(&req, &TestKey::new()).await.unwrap();
    assert_eq!(script.lock().unwrap().sent[0]["isCross"], false);
}

/// The socket stays up while the account can't be read: the account must not look live.
#[tokio::test]
async fn an_unreadable_account_turns_stale() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    let reads = Arc::new(Mutex::new(0));
    let seen = reads.clone();
    tokio::spawn(async move {
        while let Ok((c, _)) = l.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut start = [0; 4];
                c.peek(&mut start).await.unwrap();
                if start.starts_with(b"GET") {
                    let mut ws = tokio_tungstenite::accept_async(c).await.unwrap();
                    while futures_util::StreamExt::next(&mut ws).await.is_some() {}
                } else {
                    *seen.lock().unwrap() += 1; // dropped: a failed read
                }
            });
        }
    });
    let hl = Hyperliquid::new(Config {
        url,
        state_dir: None,
    });
    hl.set_user(Some("0xme".into()));
    let (_subs, rx) = watch::channel(vec![Subscription::Account { owner: ME }]);
    let (tx, mut events) = mpsc::channel(16);
    tokio::spawn(async move { hl.run(rx, tx).await });
    let mut statuses = vec![];
    while statuses.last() != Some(&desk_model::VenueStatus::Stale) {
        let e = tokio::time::timeout(Duration::from_secs(4), events.recv()).await;
        if let Some(Event::Status { status, .. }) = e.expect("no stale status") {
            statuses.push(status);
        }
    }
    assert!(*reads.lock().unwrap() > 4, "retried soon");
}

#[tokio::test]
async fn approval_tells_agents_accounts_and_strangers_apart() {
    let mut s = base();
    let agent = json!({"role":"agent","data":{"user":"0xmaster"}});
    let roles = [
        agent.clone(),
        agent,
        json!({"role":"user"}),
        json!({"role":"missing"}),
        json!({}),
    ];
    s.info.insert("userRole", roles.into());
    let listed = json!([
        {"name":"other","address":"0xb","validUntil": 1},
        {"name":"Desk","address":"0xA","validUntil": 1_800_000_000_000_i64}
    ]);
    s.info.insert("extraAgents", [listed, json!([])].into());
    let (hl, script) = fake(s).await;
    let approved = |valid_until| Approval::Approved {
        account: "0xmaster".into(),
        valid_until,
    };
    let named = hl.approval("0xa").await.unwrap();
    assert_eq!(named, approved(Some(1_800_000_000_000)));
    assert_eq!(hl.approval("0xa").await.unwrap(), approved(None));
    assert_eq!(hl.approval("0xa").await.unwrap(), Approval::NotAnAgent);
    assert_eq!(hl.approval("0xa").await.unwrap(), Approval::Unknown);
    assert!(hl.approval("0xa").await.is_err());
    assert!(script.lock().unwrap().sent.is_empty(), "read-only");
}

#[tokio::test]
async fn a_dead_api_wallet_is_named_when_an_order_is_refused() {
    let mut s = base();
    s.exchange
        .push_back(json!({"status":"err","response":"User or API Wallet 0xabc does not exist."}));
    let (hl, _) = fake(s).await;
    let r = hl.place_order(&limit(1), &TestKey::new()).await;
    assert!(matches!(r, Err(Error::Rejected { code, .. }) if code == "agent_gone"));
}

#[tokio::test]
async fn nothing_is_sent_without_a_linked_account() {
    let (hl, script) = fake(base()).await;
    hl.set_user(None);
    let r = hl.place_order(&limit(1), &TestKey::new()).await;
    assert!(matches!(r, Err(Error::NotOnboarded)));
    assert!(hl.fills(&ME).await.unwrap().is_empty());
    assert!(script.lock().unwrap().sent.is_empty());
}

#[tokio::test]
async fn fills_since_pages_on_and_keeps_fills_of_the_same_millisecond() {
    let row = |tid: i64, at: i64| {
        json!({"coin":"SOL","px":"60","sz":"1","side":"B","time":at,"closedPnl":"0","fee":"0",
            "oid":1,"tid":tid + 1}) // 0 is the venue's dust conversion
    };
    // the first page ends in the middle of a millisecond
    let first: Vec<Value> = (0..2000).map(|i| row(i, 1000 + i.min(1998))).collect();
    let last = [
        row(1998, 2998),
        row(1999, 2998),
        row(2000, 2998),
        row(2001, 3000),
    ];
    let mut s = base();
    s.info
        .insert("userFillsByTime", [json!(first), json!(last)].into());
    let (hl, _) = fake(s).await;
    let h = hl.fills_since(&ME, 0).await.unwrap();
    assert_eq!((h.fills.len(), h.complete_from), (2002, 0));

    // as many as the venue keeps: what came before them is not known
    let page = |p: i64| {
        json!(
            (0..2000)
                .map(|i| row(p * 2000 + i, 5 + p * 2000 + i))
                .collect::<Vec<_>>()
        )
    };
    let mut s = base();
    let pages = (0..5).map(page).chain([json!([row(9999, 10_004)])]);
    s.info.insert("userFillsByTime", pages.collect());
    let (hl, _) = fake(s).await;
    let h = hl.fills_since(&ME, 0).await.unwrap();
    assert_eq!((h.fills.len(), h.complete_from), (10_000, 6));

    let mut s = base();
    let bad = json!([{"coin":"SOL","time":1,"tid":1}]);
    s.info.insert("userFillsByTime", [bad].into());
    let (hl, _) = fake(s).await;
    assert!(hl.fills_since(&ME, 0).await.is_err(), "never a silent hole");
}

/// cargo test -p desk-hyperliquid live -- --ignored
#[tokio::test]
#[ignore = "network, read-only"]
async fn live_market_data() {
    let hl = Hyperliquid::new(Config::default());
    let markets = hl.markets().await.unwrap();
    assert!(markets.iter().any(|m| m.symbol == "BTC") && markets.len() > 100);
    assert!(hl.tickers().await.unwrap().len() > 100);
    let now = now_ms() / 1000;
    let bars = hl.candles("SOL", "1h", now - 86_400, now).await.unwrap();
    assert!((23..=26).contains(&bars.len()), "{}", bars.len());
    let rates = hl
        .funding_history("SOL", now_ms() - 30 * 86_400_000, now_ms())
        .await
        .unwrap();
    assert!((715..=725).contains(&rates.len()), "{}", rates.len());

    let (_keep, subs) = watch::channel(vec![
        Subscription::Ticker {
            symbol: "BTC".into(),
        },
        Subscription::Book {
            symbol: "BTC".into(),
        },
        Subscription::Trades {
            symbol: "BTC".into(),
        },
        Subscription::Candles {
            symbol: "BTC".into(),
            interval: "1m".into(),
        },
    ]);
    let (tx, mut rx) = mpsc::channel(64);
    let mut seen = HashSet::new();
    let watch_all = async {
        while seen.len() < 4 {
            match rx.recv().await.unwrap() {
                Event::Ticker(_) => seen.insert("ticker"),
                Event::Book { .. } => seen.insert("book"),
                Event::Trades { .. } => seen.insert("trades"),
                Event::Candle { .. } => seen.insert("candle"),
                _ => false,
            };
        }
    };
    let both = async {
        tokio::select! { _ = hl.run(subs, tx) => {}, _ = watch_all => {} }
    };
    tokio::time::timeout(Duration::from_secs(40), both)
        .await
        .expect("all four streams");
}

/// A signed order from a key nobody approved: the live venue must recover the test key's own
/// address from the signature and refuse it. Proves the signature format; can't trade.
#[tokio::test]
#[ignore = "network"]
async fn live_signature_is_read_back_as_our_address() {
    let hl = Hyperliquid::new(Config {
        url: TESTNET.into(),
        state_dir: None,
    });
    hl.set_user(Some("0x0000000000000000000000000000000000000001".into()));
    // a throwaway key of our own: the SDK's is public and has an account on testnet
    let hex = "5b1d7f3c9ae24680b7d1f2c3a4958e6d70819fabcde0123456789a0b1c2d3e4f";
    let address = desk_signer::evm_address(&desk_signer::parse_evm_secret(hex).unwrap()).unwrap();
    let sent = hl.place_order(&limit(9), &TestKey::from_hex(hex)).await;
    let e = sent.unwrap_err().to_string().to_lowercase();
    assert!(e.contains(&address), "{e}");
}

mod more;
mod restore;
