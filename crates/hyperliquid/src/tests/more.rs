//! Builder-deployed perps, spot, isolated margin, and what the venue runs itself.

use super::*;
use desk_model::TwapRequest;

fn d(s: &str) -> Decimal {
    s.parse().unwrap()
}

/// Two builder exchanges and one spot pair next to `base()`.
fn wide() -> Script {
    let mut s = base();
    let dexs = json!([null, {"name": "xyz"}, {"name": "flx"}]);
    s.info.insert("perpDexs", [dexs].into());
    let list = |name: &str, max: u32| {
        json!([{"universe": [{"name":"filler","szDecimals":1,"maxLeverage":5},
            {"name":name,"szDecimals":3,"maxLeverage":max}]}, [{"markPx":"1"}, {"markPx":"390"}]])
    };
    s.info
        .insert("metaAndAssetCtxs:xyz", [list("xyz:TSLA", 20)].into());
    let mut gold = list("flx:GOLD", 10);
    gold[0]["universe"][1]["marginMode"] = json!("strictIsolated");
    s.info.insert("metaAndAssetCtxs:flx", [gold].into());
    let spot = json!([
        {"tokens": [{"name":"USDC","szDecimals":8,"index":0},{"name":"HYPE","szDecimals":2,"index":150}],
         "universe": [{"name":"@107","tokens":[150,0],"index":107}]},
        [{"coin":"PURR/USDC","markPx":"0.07"},{"coin":"@107","markPx":"65"}]
    ]);
    s.info.insert("spotMetaAndAssetCtxs", [spot].into());
    s
}

fn state(equity: &str, positions: Value) -> Value {
    json!({"marginSummary":{"accountValue":equity,"totalMarginUsed":"0"},"withdrawable":equity,
           "assetPositions":positions})
}

fn accounts(s: &mut Script, spot: Value, mode: &str) {
    let tsla = json!([{"position":{"coin":"xyz:TSLA","szi":"2","entryPx":"390","positionValue":"780",
        "leverage":{"type":"isolated","value":10},"marginUsed":"78"}}]);
    s.info
        .insert("clearinghouseState", [state("100", json!([]))].into());
    s.info
        .insert("clearinghouseState:xyz", [state("80", tsla)].into());
    s.info
        .insert("clearinghouseState:flx", [state("0", json!([]))].into());
    s.info.insert("spotClearinghouseState", [spot].into());
    s.info.insert("userAbstraction", [json!(mode)].into());
    s.info.insert("frontendOpenOrders", [json!([])].into());
}

#[tokio::test]
async fn orders_name_builder_and_spot_markets_by_their_ids() {
    let mut s = wide();
    let placed = || answer(json!([{"resting": {"oid": 1}}]));
    s.exchange = [placed(), placed()].into();
    let (hl, script) = fake(s).await;
    let markets = hl.markets().await.unwrap();
    let ids: Vec<_> = markets.iter().map(|m| m.id.as_str()).collect();
    assert!(ids.contains(&"hyperliquid:BTC") && ids.contains(&"hyperliquid:xyz:TSLA"));
    assert!(ids.contains(&"hyperliquid:@107"));
    assert_eq!(hl.tickers().await.unwrap().len(), markets.len());

    let key = TestKey::new();
    let mut tsla = limit(1);
    tsla.symbol = "xyz:TSLA".into();
    tsla.kind = OrderKind::Market { slippage_bps: None };
    hl.place_order(&tsla, &key).await.unwrap();
    let mut hype = limit(2);
    hype.symbol = "@107".into();
    hl.place_order(&hype, &key).await.unwrap();
    let sent = &script.lock().unwrap().sent;
    assert_eq!(sent[0]["orders"][0]["a"], 110_001);
    assert_eq!(
        sent[0]["orders"][0]["p"], "391.95",
        "its own mark, not a main market's"
    );
    assert_eq!(sent[1]["orders"][0]["a"], 10_107);
}

#[tokio::test]
async fn the_account_covers_builder_exchanges_and_reads_idle_ones_rarely() {
    let mut s = wide();
    let coins = json!({"balances":[{"coin":"HYPE","total":"2","hold":"0"}]});
    accounts(&mut s, coins, "default");
    let (hl, script) = fake(s).await;
    let a = hl.account(&ME).await.unwrap();
    assert_eq!((a.equity_usd, a.positions.len()), (180.0, 1));
    assert_eq!(a.pools[0].group, "xyz");
    assert_eq!(a.balances[0].usd, Some(130.0));
    hl.account(&ME).await.unwrap();
    let asked = script.lock().unwrap().asked.clone();
    let count = |k: &str| asked.iter().filter(|a| *a == k).count();
    assert_eq!(count("clearinghouseState:xyz"), 2);
    assert_eq!(count("clearinghouseState:flx"), 1);
    assert_eq!(count("userAbstraction"), 1);
    // a position there is known, so leaving it out would hide it
    script
        .lock()
        .unwrap()
        .info
        .insert("clearinghouseState:xyz", VecDeque::new());
    assert!(hl.account(&ME).await.is_err());
}

/// Without prices a unified account's coins would look like money lost.
#[tokio::test]
async fn a_unified_account_with_coins_needs_their_prices() {
    let mut s = wide();
    let coins = json!({"balances":[{"coin":"HYPE","total":"2","hold":"0"}]});
    accounts(&mut s, coins, "unifiedAccount");
    let good = s
        .info
        .insert("spotMetaAndAssetCtxs", VecDeque::new())
        .unwrap();
    let (hl, script) = fake(s).await;
    assert!(hl.account(&ME).await.is_err());
    script
        .lock()
        .unwrap()
        .info
        .insert("spotMetaAndAssetCtxs", good);
    assert_eq!(hl.account(&ME).await.unwrap().equity_usd, 130.0);
}

#[tokio::test]
async fn margin_mode_and_margin_follow_the_market() {
    let done = || json!({"status":"ok","response":{"type":"default"}});
    let mut s = wide();
    accounts(&mut s, json!({"balances":[]}), "default");
    s.exchange = [done(), done(), done()].into();
    let cross = json!({"leverage": {"type": "cross", "value": 7}});
    s.info.insert("activeAssetData", [cross].into());
    let (hl, script) = fake(s).await;
    let key = TestKey::new();
    assert_eq!(
        hl.margin_mode(&ME, "SOL").await.unwrap(),
        Some(MarginMode::Cross)
    );
    assert_eq!(
        hl.margin_mode(&ME, "flx:GOLD").await.unwrap(),
        Some(MarginMode::Isolated)
    );
    assert_eq!(hl.margin_mode(&ME, "@107").await.unwrap(), None);

    // same mode: nothing to send. Another: the leverage stays
    hl.set_margin_mode("SOL", MarginMode::Cross, &key)
        .await
        .unwrap();
    hl.set_margin_mode("SOL", MarginMode::Isolated, &key)
        .await
        .unwrap();
    for refused in ["flx:GOLD", "@107"] {
        let r = hl.set_margin_mode(refused, MarginMode::Cross, &key).await;
        assert!(matches!(r, Err(Error::Rejected { .. })), "{refused}");
    }
    hl.move_margin("xyz:TSLA", Side::Long, d("-12.5"), &key)
        .await
        .unwrap();
    let r = |side, usd: &str| {
        let (hl, key, usd) = (&hl, &key, d(usd));
        async move { hl.move_margin("xyz:TSLA", side, usd, key).await }
    };
    assert!(r(Side::Short, "5").await.is_err(), "no short is open");
    assert!(r(Side::Long, "0.0000001").await.is_err());
    let e = hl.move_margin("flx:GOLD", Side::Long, d("-1"), &key).await;
    assert!(matches!(e, Err(Error::Rejected { code, .. }) if code == "keeps_margin"));
    let sent = &script.lock().unwrap().sent;
    assert_eq!(
        sent[..],
        [
            json!({"type":"updateLeverage","asset":1,"isCross":false,"leverage":7}),
            json!({"type":"updateIsolatedMargin","asset":110_001,"isBuy":true,"ntli":-12_500_000}),
        ]
    );
}

fn twap_request() -> TwapRequest {
    TwapRequest {
        symbol: "SOL".into(),
        side: OrderSide::Buy,
        size: d("3.456"),
        minutes: 30,
        reduce_only: false,
        randomize: true,
        leverage: None,
    }
}

fn twap_row(id: u64, coin: &str) -> Value {
    json!({"time":1,"twapId":id,"status":{"status":"activated"},"state":{"coin":coin,"side":"B",
        "sz":"3.45","executedSz":"0.0","executedNtl":"0.0","minutes":30,"reduceOnly":false,
        "randomize":true,"timestamp":now_ms()}})
}

fn twap_answer(status: Value) -> Value {
    json!({"status":"ok","response":{"type":"twapOrder","data":{"status":status}}})
}

#[tokio::test]
async fn a_venue_twap_starts_and_a_lost_answer_is_looked_up() {
    let mut s = base();
    s.exchange = [
        twap_answer(json!({"running":{"twapId":77}})),
        twap_answer(json!({"error":"Invalid TWAP duration: 1 min(s)"})),
    ]
    .into();
    let (hl, script) = fake(s).await;
    let key = TestKey::new();
    let req = twap_request();
    assert_eq!(hl.start_twap(&req, &key).await.unwrap(), "77");
    let sent = script.lock().unwrap().sent[0].clone();
    assert_eq!(
        sent,
        json!({"type":"twapOrder","twap":{"a":1,"b":true,"s":"3.45","r":false,"m":30,"t":true}})
    );
    let e = hl.start_twap(&req, &key).await.unwrap_err().to_string();
    assert!(e.contains("Invalid TWAP duration"), "{e}");
    // nothing scripted: the answer is lost
    let lost = hl.start_twap(&req, &key).await;
    assert!(matches!(lost, Err(Error::Unknown(_))));
    let rows = json!([twap_row(5, "BTC"), twap_row(78, "SOL")]);
    script
        .lock()
        .unwrap()
        .info
        .insert("twapHistory", [rows].into());
    assert_eq!(hl.start_twap(&req, &key).await.unwrap(), "78");
    assert_eq!(script.lock().unwrap().sent.len(), 4, "never sent twice");
}

/// Panic and the loss limit go through these two: a TWAP must not be missed by either.
#[tokio::test]
async fn cancel_all_ends_the_venues_twaps_and_the_account_lists_them() {
    let mut s = base();
    let rows = json!([twap_row(7, "SOL"), twap_row(8, "BTC")]);
    s.info.insert("twapHistory", [rows].into());
    accounts(&mut s, json!({"balances":[]}), "default");
    let limit_row = json!([{"coin":"SOL","side":"B","oid":1,"orderType":"Limit"}]);
    s.info.insert("frontendOpenOrders", [limit_row].into());
    let ok = || twap_answer(json!("success"));
    s.exchange = [
        ok(),
        ok(),
        answer(json!(["success"])),
        twap_answer(json!({"error":"TWAP was never placed"})),
        ok(),
        answer(json!(["success"])),
    ]
    .into();
    let (hl, script) = fake(s).await;
    let key = TestKey::new();
    let a = hl.account(&ME).await.unwrap();
    assert_eq!(a.twaps.len(), 2);
    assert_eq!(hl.cancel_all(None, &key).await.unwrap(), 3);
    {
        let sent = &script.lock().unwrap().sent;
        assert_eq!(sent[0], json!({"type":"twapCancel","a":1,"t":7}));
        assert_eq!(sent[1], json!({"type":"twapCancel","a":0,"t":8}));
        assert_eq!(sent[2]["type"], "cancel");
    }
    // one refusal: the other TWAP and the order still go
    let e = hl.cancel_all(None, &key).await.unwrap_err().to_string();
    assert!(e.contains("stopped 1 of 2"), "{e}");
    assert_eq!(script.lock().unwrap().sent.len(), 6);
    // the stream's word is enough, and one market's TWAPs leave the others alone
    let btc = parse::twap(9, &twap_row(9, "BTC")["state"]).unwrap();
    hl.set_twaps(Some(vec![btc]));
    script.lock().unwrap().exchange = [answer(json!(["success"]))].into();
    assert_eq!(hl.cancel_all(Some("SOL"), &key).await.unwrap(), 1);
}

#[tokio::test]
async fn an_order_on_an_unread_market_is_not_passed_over() {
    let mut s = base();
    let rows = json!([{"coin":"new:COIN","side":"B","oid":1,"orderType":"Limit"},
                      {"coin":"#12","side":"B","oid":2,"orderType":"Limit"}]);
    s.info.insert("frontendOpenOrders", [rows].into());
    let (hl, _) = fake(s).await;
    let e = hl.cancel_all(None, &TestKey::new()).await.unwrap_err();
    assert!(e.to_string().contains("new:COIN"), "{e}");
}

/// cargo test -p desk-hyperliquid live_more -- --ignored
#[tokio::test]
#[ignore = "network, read-only"]
async fn live_more_markets() {
    let hl = Hyperliquid::new(Config::default());
    let markets = hl.markets().await.unwrap();
    let of = |id: &str| markets.iter().find(|m| m.id == id).unwrap().clone();
    assert_eq!(of("hyperliquid:@107").name, "HYPE/USDC");
    assert_eq!(of("hyperliquid:xyz:TSLA").max_leverage, Some(20));
    let ids: HashSet<_> = markets.iter().map(|m| &m.id).collect();
    assert_eq!(ids.len(), markets.len(), "ids are unique");
    let now = now_ms() / 1000;
    for symbol in ["@107", "xyz:TSLA"] {
        assert!(!hl.book(symbol).await.unwrap().bids.is_empty());
        let bars = hl.candles(symbol, "1h", now - 86_400, now).await.unwrap();
        assert!(bars.len() > 20, "{symbol}");
        let m = hl.meta(symbol).await.unwrap();
        assert!(hl.mark(&m).await.unwrap() > Decimal::ZERO);
    }
    println!("{} markets", markets.len());
}
