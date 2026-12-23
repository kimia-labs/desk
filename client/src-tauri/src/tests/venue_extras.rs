//! The auto-cancel, and TWAPs the venue works itself.

use super::*;
use crate::app::unix_ms;

const MIN: i64 = 60_000;

/// An unlocked wallet with Hyperliquid linked.
pub(super) async fn linked(dir: &std::path::Path) -> (Rig, Arc<FakeVenue>) {
    let venues = vec![venue(VenueId::Hyperliquid, 0)];
    let r = rig_venues(venues, stores(&keys(), dir), dir.into());
    r.create().await;
    *r.setup.approval.lock().unwrap() = approved("0xaccount", None);
    let key = crate::app::Password::new(format!("0x{:064x}", 1));
    r.app.hyperliquid_link(key).await.unwrap();
    r.app.session_unlock(None).await.unwrap();
    let hl = r.venues[0].clone();
    (r, hl)
}

fn sent(v: &FakeVenue) -> Vec<Option<i64>> {
    std::mem::take(&mut v.schedules.lock().unwrap())
}

#[tokio::test]
async fn auto_cancel_is_off_until_set_and_renewed_only_when_due() {
    let (r, hl) = linked(&temp_dir()).await;
    r.app.dead_man_tick(unix_ms()).await;
    assert_eq!(r.app.dead_man_status().minutes, None);
    assert!(sent(&hl).is_empty(), "off by default");

    assert!(r.app.dead_man_set(Some(1), false).await.is_err());
    let now = unix_ms();
    let s = r.app.dead_man_set(Some(10), false).await.unwrap();
    let at = s.cancels_at.unwrap();
    assert!((now + 10 * MIN..now + 11 * MIN).contains(&at));
    assert_eq!(sent(&hl), [Some(at)]);
    r.app.dead_man_tick(now + MIN).await;
    assert!(sent(&hl).is_empty());
    r.app.dead_man_tick(now + 3 * MIN).await;
    assert_eq!(sent(&hl), [Some(now + 13 * MIN)]);

    r.app.dead_man_set(None, false).await.unwrap();
    assert_eq!(sent(&hl), [None]);
    assert!(!r.app.is_dead_man_set());
}

#[tokio::test]
async fn a_refusal_is_shown_and_leaves_it_off() {
    let (r, hl) = linked(&temp_dir()).await;
    hl.refuses.store(true, Ordering::SeqCst);
    let e = r.app.dead_man_set(Some(10), false).await.unwrap_err();
    assert!(e.to_string().contains("not enough volume"));
    assert_eq!(r.app.dead_man_status().minutes, None);

    // refused later: told once, and not asked again every few seconds
    hl.refuses.store(false, Ordering::SeqCst);
    r.app.dead_man_set(Some(10), false).await.unwrap();
    hl.refuses.store(true, Ordering::SeqCst);
    let later = unix_ms() + 5 * MIN;
    r.app.dead_man_tick(later).await;
    r.app.dead_man_tick(later + 1).await;
    let said = r.app.take_notices();
    assert!(said.len() == 1 && said[0].contains("not enough volume"));
    assert!(r.app.dead_man_status().problem.is_some());
}

/// Whatever Desk does on purpose must leave stop-losses where they are.
#[tokio::test]
async fn locking_quitting_and_switching_turn_it_off_first() {
    let (r, hl) = linked(&temp_dir()).await;
    let arm = async || {
        r.app.session_unlock(None).await.unwrap();
        r.app.dead_man_set(Some(10), false).await.unwrap();
        assert_eq!(sent(&hl).len(), 1);
    };
    arm().await;
    r.app.lock_safely().await;
    assert_eq!(sent(&hl), [None]);
    // locked: no prompt, no request
    r.app.dead_man_tick(unix_ms() + 2 * MIN).await;
    assert!(sent(&hl).is_empty());
    assert!(r.app.dead_man_status().problem.is_some());

    arm().await;
    assert_eq!(r.app.end_dead_man().await, None);
    assert_eq!(sent(&hl), [None]);
    // still here after all: back after a moment, not at once
    r.app.dead_man_tick(unix_ms()).await;
    assert!(sent(&hl).is_empty());
    r.app.dead_man_tick(unix_ms() + 2 * MIN).await;
    assert_eq!(sent(&hl).len(), 1);

    arm().await;
    r.app.wallet_disconnect().await.unwrap();
    assert_eq!(sent(&hl), [None]);
}

#[tokio::test]
async fn quitting_says_when_it_could_not_be_turned_off_or_should_stay() {
    let (r, hl) = linked(&temp_dir()).await;
    r.app.dead_man_set(Some(10), false).await.unwrap();
    hl.is_down.store(true, Ordering::SeqCst);
    let left = r.app.end_dead_man().await.unwrap();
    assert!(left.contains("stop-losses included"));
    hl.is_down.store(false, Ordering::SeqCst);
    r.app.dead_man_set(Some(10), true).await.unwrap();
    sent(&hl);
    assert_eq!(r.app.end_dead_man().await, None);
    assert!(sent(&hl).is_empty(), "the trader wants it to go off");
}

#[tokio::test]
async fn the_next_launch_tells_that_the_venue_cancelled_everything() {
    let dir = temp_dir();
    let (r, _) = linked(&dir).await;
    r.app.dead_man_set(Some(10), false).await.unwrap();
    let (again, _) = linked(&temp_dir()).await;
    drop(again);
    let venues = vec![venue(VenueId::Hyperliquid, 0)];
    let next = rig_venues(venues, stores(&keys(), &dir), dir);
    next.app.dead_man_tick(unix_ms()).await;
    assert!(next.app.take_notices().is_empty());
    next.app.dead_man_tick(unix_ms() + 11 * MIN).await;
    let said = next.app.take_notices();
    assert!(said[0].contains("stop-losses included"), "{said:?}");
}

fn venue_twap(id: &str, reduce_only: bool) -> VenueTwap {
    VenueTwap {
        venue: VenueId::Hyperliquid,
        id: id.into(),
        symbol: "SOL".into(),
        side: OrderSide::Buy,
        size: 10.0,
        filled: 1.0,
        avg_price: None,
        minutes: 60,
        reduce_only,
        started_at: 0,
    }
}

#[tokio::test]
async fn the_loss_limit_stops_venue_twaps_that_open_and_refuses_new_ones() {
    let (r, hl) = linked(&temp_dir()).await;
    *hl.lost.lock().unwrap() = Some(-300.0);
    let sells_coins = VenueTwap {
        symbol: "@107".into(),
        side: OrderSide::Sell,
        ..venue_twap("3", false)
    };
    let twaps = [venue_twap("1", false), venue_twap("2", true), sells_coins];
    *hl.twaps.lock().unwrap() = twaps.to_vec();
    let s = r.app.set_loss_limit(Some(100.0), false).await.unwrap();
    assert!(s.locked);
    assert_eq!(*hl.twaps.lock().unwrap(), twaps[1..]);
    let mut req = TwapRequest {
        symbol: "SOL".into(),
        side: OrderSide::Buy,
        size: Decimal::ONE,
        minutes: 30,
        reduce_only: false,
        randomize: true,
        leverage: None,
    };
    let start = |req| {
        let app = r.app.clone();
        async move { app.venue_twap_start(VenueId::Hyperliquid, &req).await }
    };
    assert!(start(req.clone()).await.is_err());
    let coins = TwapRequest {
        symbol: "@107".into(),
        side: OrderSide::Sell,
        ..req.clone()
    };
    assert_eq!(start(coins).await.unwrap(), "7");
    req.reduce_only = true;
    assert_eq!(start(req).await.unwrap(), "7");

    // locked session: it can't be stopped, so it is named
    let (r, hl) = linked(&temp_dir()).await;
    r.app.lock();
    *hl.lost.lock().unwrap() = Some(-300.0);
    *hl.twaps.lock().unwrap() = vec![venue_twap("1", false)];
    r.app.set_loss_limit(Some(100.0), false).await.unwrap();
    let said = r.app.take_notices();
    assert!(said[0].contains("a SOL TWAP on Hyperliquid"), "{said:?}");
}
