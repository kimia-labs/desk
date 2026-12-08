//! In-process pub/sub. Venue events come in once; every client session reads one broadcast
//! and keeps the topics it holds. Topics are reference counted: the first holder makes the
//! venue subscribe upstream, the last one leaving makes it unsubscribe.
//!
//! ponytail: every session sees every event and filters (O(sessions × events)). Fine to a few
//! thousand sessions; past that, shard the broadcast per topic or move to NATS (plan P3).

mod topic;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use desk_engine::merge_books;
use desk_model::{Book, Event, Subscription, VenueId, VenueStatus};
use desk_wire::{BookUpdate, StatusUpdate, StreamEvent};
use tokio::sync::{broadcast, watch};

pub use topic::{Topic, market_id, merged_market_id};

/// Levels per side in a merged book; clients trim to their own depth.
pub const MERGED_DEPTH: usize = 50;
/// Events buffered per session before it lags (and is resynced from snapshots).
const BROADCAST_CAPACITY: usize = 4_096;

/// One routed event. `topic: None` goes to every session (venue status).
#[derive(Debug)]
pub struct Published {
    pub topic: Option<Topic>,
    pub event: StreamEvent,
}

#[derive(Default)]
struct State {
    refs: HashMap<Topic, usize>,
    /// Last snapshot per topic (ticker, book, merged book, latest candle bar), for new holders.
    latest: HashMap<Topic, StreamEvent>,
    /// Per-venue books of symbols someone holds a merged book for.
    books: HashMap<(VenueId, String), Book>,
    status: HashMap<VenueId, VenueStatus>,
}

pub struct Hub {
    venues: Vec<VenueId>,
    perps: Vec<VenueId>,
    routes: HashMap<VenueId, watch::Sender<Vec<Subscription>>>,
    state: Mutex<State>,
    tx: broadcast::Sender<Arc<Published>>,
}

impl Hub {
    pub fn new(venues: &[VenueId]) -> Arc<Self> {
        Arc::new(Self {
            venues: venues.to_vec(),
            perps: venues
                .iter()
                .copied()
                .filter(|&v| v != VenueId::JupiterPredict)
                .collect(),
            routes: venues
                .iter()
                .map(|&v| (v, watch::channel(vec![]).0))
                .collect(),
            state: Mutex::default(),
            tx: broadcast::channel(BROADCAST_CAPACITY).0,
        })
    }

    /// The desired subscription set to hand to `Venue::run`.
    pub fn upstream(&self, venue: VenueId) -> watch::Receiver<Vec<Subscription>> {
        self.routes[&venue].subscribe()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Published>> {
        self.tx.subscribe()
    }

    pub fn venues(&self) -> &[VenueId] {
        &self.venues
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A session moves from `old` to `new` topics. Returns snapshots of the added topics.
    pub fn retopic(&self, old: &HashSet<Topic>, new: &HashSet<Topic>) -> Vec<StreamEvent> {
        let mut st = self.lock();
        for t in old.difference(new) {
            release(&mut st, t);
        }
        let mut snaps = vec![];
        for t in new.difference(old) {
            *st.refs.entry(t.clone()).or_default() += 1;
            snaps.extend(st.latest.get(t).cloned());
        }
        let want = self.desired(&st);
        drop(st);
        self.route(want);
        snaps
    }

    /// Current snapshots of `topics` plus every venue status (connect and lag resync).
    pub fn snapshot(&self, topics: &HashSet<Topic>) -> Vec<StreamEvent> {
        let st = self.lock();
        let mut out: Vec<StreamEvent> = st
            .status
            .iter()
            .map(|(&venue, &status)| StreamEvent::Status(StatusUpdate { venue, status }))
            .collect();
        out.extend(topics.iter().filter_map(|t| st.latest.get(t).cloned()));
        out
    }

    pub fn statuses(&self) -> HashMap<VenueId, VenueStatus> {
        self.lock().status.clone()
    }

    /// Latest book for a held topic, if any (saves a REST call upstream).
    pub fn latest_book(&self, venue: VenueId, symbol: &str) -> Option<Book> {
        let topic = Topic::Book {
            venue,
            symbol: symbol.into(),
        };
        match self.lock().latest.get(&topic) {
            Some(StreamEvent::Book(b)) => Some(b.book.clone()),
            _ => None,
        }
    }

    /// Route one venue event to the sessions holding its topic.
    pub fn publish(&self, ev: Event) {
        let mut out = vec![];
        {
            let mut st = self.lock();
            match ev {
                Event::Status { venue, status } => {
                    st.status.insert(venue, status);
                    if status == VenueStatus::Disconnected {
                        forget_books(&mut st, venue);
                    }
                    out.push(Published {
                        topic: None,
                        event: StreamEvent::Status(StatusUpdate { venue, status }),
                    });
                }
                Event::Account(_) => {} // P1: accounts need auth
                ev => {
                    let event = StreamEvent::from(ev);
                    let Some(topic) = Topic::of_event(&event, &self.venues) else {
                        return;
                    };
                    if let (Topic::Book { venue, symbol }, StreamEvent::Book(b)) = (&topic, &event)
                    {
                        out.extend(self.merge(&mut st, *venue, symbol, &b.book));
                    }
                    let held = st.refs.contains_key(&topic);
                    // Tickers are kept even unheld (Pacifica streams every market), so a new
                    // holder gets one at once. Other unheld events (only merged, or late after
                    // release) are neither routed nor kept.
                    if (held || matches!(topic, Topic::Ticker { .. }))
                        && !matches!(topic, Topic::Trades { .. })
                    {
                        st.latest.insert(topic.clone(), event.clone());
                    }
                    if held {
                        out.push(Published {
                            topic: Some(topic),
                            event,
                        });
                    }
                }
            }
        }
        for p in out {
            // Err = no session connected; nothing to do.
            let _ = self.tx.send(Arc::new(p));
        }
    }

    /// Fold a venue book into the merged book of its symbol, when someone holds that.
    fn merge(
        &self,
        st: &mut State,
        venue: VenueId,
        symbol: &str,
        book: &Book,
    ) -> Option<Published> {
        let topic = Topic::Merged {
            symbol: symbol.into(),
        };
        if !st.refs.contains_key(&topic) || !self.perps.contains(&venue) {
            return None;
        }
        st.books.insert((venue, symbol.into()), book.clone());
        // Venue order, so equal-price rows don't swap between updates.
        let books = self
            .perps
            .iter()
            .filter_map(|&v| st.books.get(&(v, symbol.to_owned())));
        let event = StreamEvent::Book(BookUpdate {
            market_id: merged_market_id(symbol),
            book: merge_books(books, MERGED_DEPTH, None),
        });
        st.latest.insert(topic.clone(), event.clone());
        Some(Published {
            topic: Some(topic),
            event,
        })
    }

    fn desired(&self, st: &State) -> HashMap<VenueId, Vec<Subscription>> {
        let mut want: HashMap<VenueId, Vec<Subscription>> = HashMap::new();
        for t in st.refs.keys() {
            for (v, s) in t.upstream(&self.perps) {
                let l = want.entry(v).or_default();
                if !l.contains(&s) {
                    l.push(s);
                }
            }
        }
        want
    }

    fn route(&self, mut want: HashMap<VenueId, Vec<Subscription>>) {
        for (v, tx) in &self.routes {
            let new = want.remove(v).unwrap_or_default();
            tx.send_if_modified(|cur| {
                let same = cur.len() == new.len() && new.iter().all(|s| cur.contains(s));
                if !same {
                    *cur = new;
                }
                !same
            });
        }
    }
}

fn release(st: &mut State, t: &Topic) {
    let Some(n) = st.refs.get_mut(t) else { return };
    *n -= 1;
    if *n > 0 {
        return;
    }
    st.refs.remove(t);
    st.latest.remove(t);
    if let Topic::Merged { symbol } = t {
        st.books.retain(|(_, s), _| s != symbol);
    }
}

/// A dropped connection's books are stale: never hand them to a new holder.
fn forget_books(st: &mut State, venue: VenueId) {
    st.latest.retain(|t, _| match t {
        Topic::Book { venue: v, .. } => *v != venue,
        Topic::Merged { .. } => false, // rebuilt from the remaining venues on their next update
        _ => true,
    });
    st.books.retain(|(v, _), _| *v != venue);
}

#[cfg(test)]
mod tests;
