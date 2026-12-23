//! Stop-losses of entries that part-filled and ended while Desk was closed.

use super::*;

/// One buy or sell of the coin, from a signed position. Oldest `at` first in time.
fn fill(oid: u64, at: i64, side: &str, sz: &str, start: &str) -> Value {
    json!({"coin":"SOL","side":side,"px":"59","sz":sz,"time":at,"startPosition":start,
        "oid":oid,"tid":at})
}

fn entry_row(oid: u64, left: &str, status: &str) -> Value {
    json!({"status":"order","order":{"status":status,"order":{"coin":"SOL","side":"B","oid":oid,
        "origSz":"1","sz":left,"children":[]}}})
}

fn unknown() -> Value {
    json!({"status":"unknownOid"})
}

fn sent(n: u8, oid: u64) -> SentStop {
    SentStop {
        client_id: limit(n).client_id,
        venue_order_id: Some(oid.to_string()),
        symbol: "SOL".into(),
        stop_loss: guarded(n).stop_loss,
    }
}

/// `statuses`: the entry's, then those of the stops Desk may have set for it.
fn after(held: &str, fills: Value, open: Value, statuses: Vec<Value>) -> Script {
    let mut s = base();
    let perp = json!({"assetPositions":[{"position":{"coin":"SOL","szi":held}}]});
    s.info.insert("clearinghouseState", [perp].into());
    s.info.insert("userFills", [fills].into());
    s.info.insert("frontendOpenOrders", [open].into());
    s.info.insert("orderStatus", statuses.into());
    s
}

fn part_filled() -> (Value, Vec<Value>) {
    let fills = json!([fill(1, 10, "B", "0.4", "0")]);
    (fills, vec![entry_row(1, "0.6", "canceled"), unknown()])
}

async fn check(s: Script, entries: &[SentStop]) -> (Vec<StopCheck>, Vec<Value>) {
    let (hl, script) = fake(s).await;
    let found = hl.restore_stops(entries, Some(&TestKey::new())).await;
    let sent = script.lock().unwrap().sent.clone();
    (found.into_iter().map(|(_, c)| c).collect(), sent)
}

fn stop(oid: u64, sz: &str, more: Value) -> Value {
    let mut row = own_stop();
    row["oid"] = json!(oid);
    row["sz"] = json!(sz);
    for (k, v) in more.as_object().unwrap() {
        row[k] = v.clone();
    }
    row
}

#[tokio::test]
async fn a_part_filled_entry_gets_its_stop_back_once() {
    let (fills, statuses) = part_filled();
    let mut s = after("0.4", fills, json!([]), statuses);
    s.exchange = [answer(json!(["waitingForTrigger"]))].into();
    let (hl, script) = fake(s).await;
    let key = TestKey::new();

    // locked: said, nothing sent
    let found = hl.restore_stops(&[sent(1, 1)], None).await;
    assert!(matches!(&found[0].1, StopCheck::Locked(t) if t.contains("NO stop-loss")));
    assert!(script.lock().unwrap().sent.is_empty());

    let (_, statuses) = part_filled();
    (script.lock().unwrap().info).insert("orderStatus", statuses.into());
    let found = hl.restore_stops(&[sent(1, 1)], Some(&key)).await;
    assert!(matches!(&found[0].1, StopCheck::Set(Some(t)) if t.contains("0.4 SOL")));
    let first = script.lock().unwrap().sent[0].clone();
    let leg = &first["orders"][0];
    assert_eq!(
        (&leg["s"], &leg["r"], &leg["b"]),
        (&json!("0.4"), &json!(true), &json!(false))
    );
    assert_eq!(
        leg["t"]["trigger"],
        json!({"isMarket":true,"triggerPx":"55","tpsl":"sl"})
    );

    // the next start finds it; later still, the trader has removed it
    for (open, stop) in [
        (json!([placed_guard(&first, 9)]), unknown()),
        (json!([]), entry_row(9, "0.4", "canceled")),
    ] {
        let (_, mut statuses) = part_filled();
        statuses.push(stop);
        {
            let info = &mut script.lock().unwrap().info;
            info.insert("orderStatus", statuses.into());
            info.insert("frontendOpenOrders", [open].into());
        }
        let found = hl.restore_stops(&[sent(1, 1)], Some(&key)).await;
        assert_eq!(found[0].1, StopCheck::Set(None));
        assert_eq!(script.lock().unwrap().sent.len(), 1);
    }
}

#[tokio::test]
async fn an_existing_stop_is_never_doubled() {
    for open in [
        stop(5, "0", json!({"isPositionTpsl": true})),
        stop(5, "0.4", json!({})),
    ] {
        let (fills, statuses) = part_filled();
        let (found, sent) =
            check(after("0.4", fills, json!([open]), statuses), &[sent(1, 1)]).await;
        assert_eq!((found, sent.len()), (vec![StopCheck::Set(None)], 0));
    }
    // a stop of 1 for another entry: only the part without one gets it
    let fills = json!([fill(1, 10, "B", "0.4", "1"), fill(7, 5, "B", "1", "0")]);
    let (_, statuses) = part_filled();
    let open = json!([stop(5, "1", json!({}))]);
    let mut s = after("1.4", fills.clone(), open, statuses);
    s.exchange = [answer(json!(["waitingForTrigger"]))].into();
    let (_, placed) = check(s, &[sent(1, 1)]).await;
    assert_eq!(placed[0]["orders"][0]["s"], "0.4");
    // a stop of 0.4 that may be the trader's own for this very part
    let (_, statuses) = part_filled();
    let open = json!([stop(5, "0.4", json!({}))]);
    let (found, placed) = check(after("1.4", fills, open, statuses), &[sent(1, 1)]).await;
    assert!(matches!(&found[0], StopCheck::Missing(t) if t.contains("check it now")));
    assert!(placed.is_empty());
}

#[tokio::test]
async fn a_position_that_closed_turned_or_is_new_is_left_alone() {
    let closed = fill(8, 20, "A", "0.4", "0.4");
    let bought = fill(1, 10, "B", "0.4", "0");
    for (held, fills) in [
        ("0", json!([closed, bought])),
        ("-0.4", json!([fill(8, 20, "A", "0.8", "0.4"), bought])),
        ("0.4", json!([fill(9, 30, "B", "0.4", "0"), closed, bought])),
    ] {
        let (_, statuses) = part_filled();
        let (found, sent) = check(after(held, fills, json!([]), statuses), &[sent(1, 1)]).await;
        assert_eq!((found, sent.len()), (vec![], 0), "{held}");
    }
}

#[tokio::test]
async fn a_smaller_position_gets_a_smaller_stop() {
    let fills = json!([fill(8, 20, "A", "0.3", "0.4"), fill(1, 10, "B", "0.4", "0")]);
    let (_, statuses) = part_filled();
    let mut s = after("0.1", fills, json!([]), statuses);
    s.exchange = [answer(json!(["waitingForTrigger"]))].into();
    let (_, sent) = check(s, &[sent(1, 1)]).await;
    assert_eq!(sent[0]["orders"][0]["s"], "0.1");
}

/// The venue cancels every order, stops included, when a scheduled cancel comes due.
#[tokio::test]
async fn a_stop_the_venue_cancelled_itself_counts_as_missing() {
    let (fills, _) = part_filled();
    let gone = entry_row(9, "0.4", "scheduledCancel");
    let statuses = vec![entry_row(1, "0.6", "scheduledCancel"), gone, unknown()];
    let mut s = after("0.4", fills, json!([]), statuses);
    s.exchange = [answer(json!(["waitingForTrigger"]))].into();
    let (found, sent) = check(s, &[sent(1, 1)]).await;
    assert!(matches!(found[0], StopCheck::Set(Some(_))));
    assert_eq!(sent.len(), 1);
}

#[tokio::test]
async fn what_cant_be_done_safely_is_told_and_not_sent() {
    // the price (60) is past the level already
    let mut past = sent(1, 1);
    past.stop_loss.as_mut().unwrap().trigger_price = "61".parse().unwrap();
    let mut no_level = sent(1, 1);
    no_level.stop_loss = None;
    for (e, said) in [(past, "already past"), (no_level, "not on record")] {
        let (fills, statuses) = part_filled();
        let (found, sent) = check(after("0.4", fills, json!([]), statuses), &[e]).await;
        assert!(
            matches!(&found[0], StopCheck::Missing(t) if t.contains(said)),
            "{found:?}"
        );
        assert!(sent.is_empty());
    }
    // refused by the venue
    let (fills, statuses) = part_filled();
    let mut s = after("0.4", fills, json!([]), statuses);
    s.exchange = [answer(json!([{"error": "Bad trigger"}]))].into();
    let (found, _) = check(s, &[sent(1, 1)]).await;
    assert!(matches!(&found[0], StopCheck::Missing(t) if t.contains("Bad trigger")));
    // the position moved between the reads
    let (fills, statuses) = part_filled();
    let (found, sent) = check(after("0.9", fills, json!([]), statuses), &[sent(1, 1)]).await;
    assert!(matches!(found[0], StopCheck::Later(Some(_))) && sent.is_empty());
}

#[tokio::test]
async fn whole_and_open_entries_are_the_venues_and_the_guards() {
    let fills = json!([fill(1, 10, "B", "1", "0")]);
    let s = after("1", fills, json!([]), vec![entry_row(1, "0.0", "filled")]);
    assert_eq!(check(s, &[sent(1, 1)]).await, (vec![], vec![]));
    // open: asked again until the account reads follow it
    let (fills, _) = part_filled();
    let open = json!([entry("Limit", "0.6")]);
    let s = after(
        "0.4",
        fills,
        open.clone(),
        vec![entry_row(1, "0.6", "open")],
    );
    let (hl, script) = fake(s).await;
    let found = hl.restore_stops(&[sent(1, 1)], None).await;
    assert_eq!(found[0].1, StopCheck::Later(None));
    read(&hl, &script, "0.4", open, None).await;
    assert!(hl.restore_stops(&[sent(1, 1)], None).await.is_empty());
}
