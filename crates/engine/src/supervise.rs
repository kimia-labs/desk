//! Keep a venue's stream running: restart `Venue::run` with backoff, or at once on request.

use std::sync::Arc;
use std::time::{Duration, Instant};

use desk_model::{Event, Subscription, Venue, VenueStatus};
use tokio::sync::{Notify, mpsc, watch};

const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(30);
/// A run that lasted this long counts as healthy: backoff starts over.
const BACKOFF_RESET: Duration = Duration::from_secs(30);

/// Runs until `tx` closes or the venue returns `Ok`. A failed run emits `Disconnected`, then
/// waits (1 s doubling to 30 s) before retrying; `restart` cuts the wait or the live run short.
pub async fn run_venue(
    v: Arc<dyn Venue>,
    subs: watch::Receiver<Vec<Subscription>>,
    tx: mpsc::Sender<Event>,
    restart: Arc<Notify>,
) {
    let venue = v.id();
    let mut backoff = BACKOFF_MIN;
    loop {
        let started = Instant::now();
        let run = tokio::select! {
            r = v.run(subs.clone(), tx.clone()) => r,
            () = restart.notified() => {
                tracing::info!(venue = venue.as_str(), "venue restart requested");
                backoff = BACKOFF_MIN;
                continue;
            }
        };
        match run {
            Ok(()) => return,
            Err(e) => {
                tracing::warn!(venue = venue.as_str(), error = %e, retry_in = ?backoff, "venue stream failed");
                let down = Event::Status {
                    venue,
                    status: VenueStatus::Disconnected,
                };
                if tx.send(down).await.is_err() {
                    return;
                }
            }
        }
        if started.elapsed() >= BACKOFF_RESET {
            backoff = BACKOFF_MIN;
        }
        tokio::select! {
            () = tokio::time::sleep(backoff) => backoff = (backoff * 2).min(BACKOFF_MAX),
            () = restart.notified() => backoff = BACKOFF_MIN,
        }
    }
}
