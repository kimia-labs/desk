//! `Venue::run`: no WS/SSE exists, so each subscription is polled on its own cadence through the
//! shared priority-scheduled budget. Errors back off per subscription; no success for the
//! staleness budget → `Status::Stale`, next success → `Status::Ok`.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use desk_model::{Error, Event, Market, Result, Subscription, Venue, VenueId, VenueStatus};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::{JupPredict, api, http::now_ms};

/// Base cadence at 1 rps; scaled up when the budget is smaller (keyless 0.5 rps → ×2).
fn period(sub: &Subscription) -> Duration {
    Duration::from_secs(match sub {
        Subscription::Account { .. } => 10,
        Subscription::Ticker { .. } | Subscription::Book { .. } => 3,
        Subscription::Candles { .. } => 60,
    })
}

/// Account before market data when both are due.
fn rank(sub: &Subscription) -> u8 {
    matches!(sub, Subscription::Account { .. }) as u8 ^ 1
}

pub(crate) fn backoff(errors: u32) -> Duration {
    Duration::from_secs(1u64 << errors.clamp(1, 6)).min(Duration::from_secs(60))
}

async fn fetch(v: &JupPredict, sub: &Subscription) -> Result<Option<Event>> {
    Ok(Some(match sub {
        Subscription::Ticker { symbol } => Event::Ticker(v.ticker(symbol).await?),
        Subscription::Book { symbol } => {
            Event::Book { market_id: Market::make_id(VenueId::JupiterPredict, symbol), book: v.book(symbol).await? }
        }
        Subscription::Account { owner } => Event::Account(v.account(owner).await?),
        Subscription::Candles { symbol, interval } => {
            let step = api::interval_secs(interval).unwrap_or(300);
            let now = now_ms() / 1000;
            let Some(candle) = v.candles(symbol, interval, now - 2 * step, now).await?.pop() else {
                return Ok(None);
            };
            Event::Candle { market_id: Market::make_id(VenueId::JupiterPredict, symbol), interval: interval.clone(), candle }
        }
    }))
}

pub(crate) async fn run(v: &JupPredict, mut subs: watch::Receiver<Vec<Subscription>>, tx: mpsc::Sender<Event>) -> Result<()> {
    let slow = (1.0 / v.cfg.rps()).max(1.0);
    let stale_after = Duration::from_secs_f64(30.0 * slow);
    let status_ev = |status| Event::Status { venue: VenueId::JupiterPredict, status };
    // sub → (next due, consecutive errors)
    let mut due: HashMap<Subscription, (Instant, u32)> = HashMap::new();
    let mut last_ok = Instant::now();
    let mut status: Option<VenueStatus> = None;
    loop {
        let want: HashSet<Subscription> = subs.borrow_and_update().iter().cloned().collect();
        due.retain(|k, _| want.contains(k));
        for s in want {
            due.entry(s).or_insert((Instant::now(), 0));
        }
        let next = due.iter().min_by_key(|(s, (at, _))| (*at, rank(s))).map(|(s, (at, _))| (s.clone(), *at));
        let wake = match &next {
            Some((_, at)) if status != Some(VenueStatus::Stale) => (*at).min(last_ok + stale_after),
            Some((_, at)) => *at,
            None => Instant::now() + Duration::from_secs(3600),
        };
        tokio::select! {
            r = subs.changed() => {
                if r.is_err() { return Ok(()); }
                continue;
            }
            _ = tx.closed() => return Ok(()),
            _ = tokio::time::sleep_until(wake) => {}
        }
        if !due.is_empty() && last_ok.elapsed() >= stale_after && status != Some(VenueStatus::Stale) {
            status = Some(VenueStatus::Stale);
            if tx.send(status_ev(VenueStatus::Stale)).await.is_err() {
                return Ok(());
            }
        }
        let Some((sub, at)) = next else { continue };
        if Instant::now() < at {
            continue;
        }
        let res = fetch(v, &sub).await;
        let Some(slot) = due.get_mut(&sub) else { continue };
        match res {
            Ok(ev) => {
                last_ok = Instant::now();
                *slot = (last_ok + period(&sub).mul_f64(slow), 0);
                if status != Some(VenueStatus::Ok) {
                    status = Some(VenueStatus::Ok);
                    if tx.send(status_ev(VenueStatus::Ok)).await.is_err() {
                        return Ok(());
                    }
                }
                if let Some(ev) = ev
                    && tx.send(ev).await.is_err()
                {
                    return Ok(());
                }
            }
            Err(e) => {
                slot.1 += 1;
                let mut wait = backoff(slot.1);
                if let Error::RateLimited { retry_after_ms } = e {
                    wait = wait.max(Duration::from_millis(retry_after_ms));
                }
                tracing::warn!("jup-predict poll {sub:?}: {e}; retry in {wait:?}");
                slot.0 = Instant::now() + wait;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(backoff(1), Duration::from_secs(2));
        assert_eq!(backoff(2), Duration::from_secs(4));
        assert_eq!(backoff(5), Duration::from_secs(32));
        assert_eq!(backoff(6), Duration::from_secs(60));
        assert_eq!(backoff(50), Duration::from_secs(60));
    }

    #[test]
    fn account_ranks_first() {
        let owner = desk_model::Pubkey([0; 32]);
        assert!(rank(&Subscription::Account { owner }) < rank(&Subscription::Book { symbol: "x".into() }));
    }
}
