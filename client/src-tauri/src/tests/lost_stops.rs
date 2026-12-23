//! Stop-losses that went missing while Desk was closed: which orders are asked about, and when.

use desk_model::StopCheck;

use super::venue_extras::linked;
use super::*;

fn entry(id: &str, stop: bool) -> OrderRequest {
    OrderRequest {
        client_id: id.into(),
        stop_loss: stop.then(tp),
        ..req()
    }
}

/// An order of an earlier run that rested, as the log keeps it.
async fn sent_before(r: &Rig, hl: &FakeVenue) {
    hl.rests.store(true, Ordering::SeqCst);
    for (id, stop) in [("plain", false), ("rested", true)] {
        let req = entry(id, stop);
        r.app.place_order(VenueId::Hyperliquid, &req).await.unwrap();
    }
    hl.rests.store(false, Ordering::SeqCst);
    let whole = entry("whole", true);
    r.app
        .place_order(VenueId::Hyperliquid, &whole)
        .await
        .unwrap();
    hl.is_down.store(true, Ordering::SeqCst);
    let refused = entry("refused", true);
    let sent = r.app.place_order(VenueId::Hyperliquid, &refused).await;
    assert!(sent.is_err());
    hl.is_down.store(false, Ordering::SeqCst);
}

/// The app opened again over the same files: nothing asked yet.
async fn restarted(r: &Rig) {
    *r.app.lost_stops.lock().await = Default::default();
}

fn asked(hl: &FakeVenue) -> Vec<(Vec<String>, bool)> {
    let all = std::mem::take(&mut *hl.restores.lock().unwrap());
    all.into_iter()
        .map(|(e, signs)| (e.into_iter().map(|e| e.client_id).collect(), signs))
        .collect()
}

#[tokio::test]
async fn a_missing_stop_waits_for_the_unlock_and_is_set_once() {
    let (r, hl) = linked(&temp_dir()).await;
    sent_before(&r, &hl).await;
    restarted(&r).await;
    r.app.lock();
    hl.restored.lock().unwrap().extend([
        StopCheck::Locked("NO stop-loss: locked".into()),
        StopCheck::Set(Some("stop set now".into())),
    ]);
    let rested = || vec!["rested".to_owned()];
    r.app.restore_stops().await;
    r.app.restore_stops().await;
    assert_eq!(asked(&hl), [(rested(), false)], "told once, then waits");
    assert_eq!(r.app.take_notices(), ["NO stop-loss: locked"]);

    r.app.session_unlock(None).await.unwrap();
    r.app.restore_stops().await;
    r.app.restore_stops().await;
    let calls = hl.restores.lock().unwrap().clone();
    assert_eq!(
        calls[0].0[0].stop_loss,
        Some(tp()),
        "the level it was sent with"
    );
    assert_eq!(asked(&hl), [(rested(), true)]);
    assert_eq!(r.app.take_notices(), ["stop set now"]);

    // dealt with for good, also if the trader removes the stop later
    restarted(&r).await;
    r.app.restore_stops().await;
    assert!(asked(&hl).is_empty());
}

#[tokio::test]
async fn a_stop_that_cant_be_set_or_checked_is_told() {
    let (r, hl) = linked(&temp_dir()).await;
    sent_before(&r, &hl).await;
    restarted(&r).await;
    let later = || StopCheck::Later(Some("network down".into()));
    (hl.restored.lock().unwrap()).extend((0..6).map(|_| later()));
    for _ in 0..6 {
        r.app.restore_stops().await;
    }
    let told = r.app.take_notices();
    assert!(
        told.len() == 1 && told[0].contains("network down"),
        "{told:?}"
    );
    let missing = StopCheck::Missing("NO stop-loss".into());
    (hl.restored.lock().unwrap()).extend([missing.clone(), missing]);
    r.app.restore_stops().await;
    r.app.restore_stops().await;
    assert_eq!(r.app.take_notices(), ["NO stop-loss"]);
    // still missing: said again after the next start
    restarted(&r).await;
    r.app.restore_stops().await;
    assert_eq!(r.app.take_notices(), ["NO stop-loss"]);
}

#[tokio::test]
async fn lines_of_older_versions_are_asked_about_without_a_level() {
    let (r, hl) = linked(&temp_dir()).await;
    sent_before(&r, &hl).await;
    r.app.order_log().await.unwrap();
    let file = r.dir.join("orders.jsonl");
    let old: String = (std::fs::read_to_string(&file).unwrap().lines())
        .map(|l| {
            let mut v: serde_json::Value = serde_json::from_str(l).unwrap();
            v.as_object_mut().unwrap().remove("stopLoss");
            format!("{v}\n")
        })
        .collect();
    std::fs::write(&file, old).unwrap();
    restarted(&r).await;
    r.app.restore_stops().await;
    let calls = hl.restores.lock().unwrap().clone();
    let asked: Vec<_> = (calls[0].0.iter())
        .map(|e| (e.client_id.as_str(), e.stop_loss.clone()))
        .collect();
    assert_eq!(asked, [("rested", None)]);
}
