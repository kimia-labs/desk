use std::collections::HashMap;

use crate::StreamEvent;

/// Pending stream events. Snapshots (ticker, book, candle bar, account, desk) are latest-wins
/// per key: a newer one drops the queued older one and moves to the end, keeping causal order.
#[derive(Default)]
pub struct Batch {
    events: Vec<Option<StreamEvent>>,
    latest: HashMap<String, usize>,
}

impl Batch {
    pub fn push(&mut self, ev: StreamEvent) {
        if let Some(key) = ev.snapshot_key()
            && let Some(old) = self.latest.insert(key, self.events.len())
        {
            self.events[old] = None;
        }
        self.events.push(Some(ev));
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// JSON arrays of the pending events, each under `max_bytes` unless one event alone is bigger.
    pub fn drain_json(&mut self, max_bytes: usize) -> Vec<String> {
        self.latest.clear();
        let mut chunks = vec![];
        let mut cur = String::new();
        for ev in self.events.drain(..).flatten() {
            let json = match serde_json::to_string(&ev) {
                Ok(j) => j,
                Err(e) => {
                    tracing::warn!(error = %e, "stream event not serialized");
                    continue;
                }
            };
            if !cur.is_empty() && cur.len() + json.len() + 2 > max_bytes {
                chunks.push(std::mem::take(&mut cur) + "]");
            }
            cur.push(if cur.is_empty() { '[' } else { ',' });
            cur.push_str(&json);
        }
        if !cur.is_empty() {
            chunks.push(cur + "]");
        }
        chunks
    }
}

#[cfg(test)]
mod tests {
    use desk_model::{Book, Event, VenueId, VenueStatus};

    use super::*;

    fn book_ev(market_id: &str, updated_at: i64) -> StreamEvent {
        StreamEvent::from(Event::Book {
            market_id: market_id.into(),
            book: Book {
                bids: vec![],
                asks: vec![],
                updated_at,
            },
        })
    }

    fn status_ev() -> StreamEvent {
        StreamEvent::from(Event::Status {
            venue: VenueId::Phoenix,
            status: VenueStatus::Disconnected,
        })
    }

    fn parse_chunks(chunks: &[String]) -> Vec<serde_json::Value> {
        chunks
            .iter()
            .flat_map(|c| serde_json::from_str::<Vec<serde_json::Value>>(c).unwrap())
            .collect()
    }

    #[test]
    fn keeps_latest_snapshot_per_market_in_causal_order() {
        let mut b = Batch::default();
        b.push(book_ev("phoenix:SOL", 1));
        b.push(status_ev());
        b.push(book_ev("phoenix:SOL", 2));
        b.push(book_ev("pacifica:SOL", 3));
        b.push(status_ev());
        let got = parse_chunks(&b.drain_json(usize::MAX));
        let shape: Vec<(String, i64)> = got
            .iter()
            .map(|e| {
                let t = e["type"].as_str().unwrap().to_owned();
                (t, e["data"]["book"]["updatedAt"].as_i64().unwrap_or(0))
            })
            .collect();
        assert_eq!(
            shape,
            vec![
                ("status".into(), 0),
                ("book".into(), 2),
                ("book".into(), 3),
                ("status".into(), 0),
            ]
        );
        assert!(
            b.is_empty() && b.drain_json(usize::MAX).is_empty(),
            "drained"
        );
    }

    #[test]
    fn chunks_stay_under_the_size_limit() {
        let mut b = Batch::default();
        for i in 0..20 {
            b.push(book_ev(&format!("phoenix:M{i}"), i));
        }
        let one = serde_json::to_string(&book_ev("phoenix:M10", 10))
            .unwrap()
            .len();
        let max = one * 3 + 4;
        let chunks = b.drain_json(max);
        assert!(chunks.len() >= 7, "split into several messages");
        assert!(chunks.iter().all(|c| c.len() <= max));
        assert_eq!(parse_chunks(&chunks).len(), 20, "nothing lost");
        b.push(book_ev("phoenix:BIG", 1));
        assert_eq!(
            b.drain_json(10).len(),
            1,
            "an oversize event still goes, alone"
        );
    }

    #[test]
    fn events_round_trip_through_json() {
        let ev = book_ev("merged:SOL", 7);
        let json = serde_json::to_string(&ev).unwrap();
        assert_eq!(serde_json::from_str::<StreamEvent>(&json).unwrap(), ev);
    }
}
