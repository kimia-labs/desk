//! One long-running stream per venue, all feeding the hub (and candle history).

use std::sync::Arc;

use desk_engine::run_venue;
use desk_model::{Event, Venue};
use tokio::sync::{Notify, mpsc};

use crate::history::History;
use crate::hub::Hub;

const EVENT_QUEUE: usize = 4_096;

pub fn start(venues: &[Arc<dyn Venue>], hub: Arc<Hub>, history: Arc<History>) {
    let (tx, mut rx) = mpsc::channel(EVENT_QUEUE);
    for v in venues {
        let restart = Arc::new(Notify::new());
        tokio::spawn(run_venue(
            v.clone(),
            hub.upstream(v.id()),
            tx.clone(),
            restart,
        ));
    }
    tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            if let Event::Candle {
                market_id,
                interval,
                candle,
            } = &ev
            {
                history.record(market_id, interval, candle);
            }
            hub.publish(ev);
        }
    });
}
