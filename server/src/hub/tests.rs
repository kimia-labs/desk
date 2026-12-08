use desk_model::{Candle, Level, Ticker};

use super::topic::parse_market_id;
use super::*;

const VENUES: [VenueId; 3] = [VenueId::Pacifica, VenueId::Phoenix, VenueId::JupiterPredict];

fn set(topics: &[Topic]) -> HashSet<Topic> {
    topics.iter().cloned().collect()
}

fn ticker_topic(venue: VenueId, symbol: &str) -> Topic {
    Topic::Ticker {
        venue,
        symbol: symbol.into(),
    }
}

fn ticker(venue: VenueId, symbol: &str, last: f64) -> Event {
    Event::Ticker(Ticker {
        market_id: market_id(venue, symbol),
        last,
        mark: None,
        change24h: 0.0,
        high24h: None,
        low24h: None,
        volume24h: None,
        open_interest_usd: None,
        funding_long: None,
        funding_short: None,
        index_price: None,
        next_funding_at: None,
        updated_at: 1,
    })
}

fn book(venue: VenueId, symbol: &str, bid: f64) -> Event {
    Event::Book {
        market_id: market_id(venue, symbol),
        book: Book {
            bids: vec![Level {
                price: bid,
                size: 1.0,
                venue,
            }],
            asks: vec![],
            updated_at: 1,
        },
    }
}

fn upstream(hub: &Hub, venue: VenueId) -> Vec<Subscription> {
    hub.upstream(venue).borrow().clone()
}

fn drain(rx: &mut broadcast::Receiver<Arc<Published>>) -> Vec<Arc<Published>> {
    std::iter::from_fn(|| rx.try_recv().ok()).collect()
}

#[test]
fn first_holder_subscribes_upstream_last_one_unsubscribes() {
    let hub = Hub::new(&VENUES);
    let sol = set(&[ticker_topic(VenueId::Pacifica, "SOL")]);
    hub.retopic(&set(&[]), &sol);
    hub.retopic(&set(&[]), &sol);
    assert_eq!(
        upstream(&hub, VenueId::Pacifica),
        [Subscription::Ticker {
            symbol: "SOL".into()
        }]
    );
    hub.retopic(&sol, &set(&[]));
    assert_eq!(
        upstream(&hub, VenueId::Pacifica).len(),
        1,
        "one holder left"
    );
    hub.retopic(&sol, &set(&[]));
    assert!(upstream(&hub, VenueId::Pacifica).is_empty());
}

#[test]
fn merged_book_subscribes_every_perp_venue_not_predictions() {
    let hub = Hub::new(&VENUES);
    hub.retopic(
        &set(&[]),
        &set(&[Topic::Merged {
            symbol: "BTC".into(),
        }]),
    );
    let want = [Subscription::Book {
        symbol: "BTC".into(),
    }];
    assert_eq!(upstream(&hub, VenueId::Pacifica), want);
    assert_eq!(upstream(&hub, VenueId::Phoenix), want);
    assert!(upstream(&hub, VenueId::JupiterPredict).is_empty());
}

#[test]
fn new_holder_gets_the_latest_snapshot() {
    let hub = Hub::new(&VENUES);
    let sol = set(&[ticker_topic(VenueId::Phoenix, "SOL")]);
    assert!(hub.retopic(&set(&[]), &sol).is_empty(), "nothing yet");
    hub.publish(ticker(VenueId::Phoenix, "SOL", 1.0));
    hub.publish(ticker(VenueId::Phoenix, "SOL", 2.0));
    let snaps = hub.retopic(&set(&[]), &sol);
    assert!(matches!(&snaps[..], [StreamEvent::Ticker(t)] if t.last == 2.0));
}

#[test]
fn events_for_unheld_topics_are_dropped_and_not_kept() {
    let hub = Hub::new(&VENUES);
    let mut rx = hub.subscribe();
    hub.publish(book(VenueId::Phoenix, "ETH", 1.0));
    assert!(drain(&mut rx).is_empty());
    let eth = set(&[Topic::Book {
        venue: VenueId::Phoenix,
        symbol: "ETH".into(),
    }]);
    assert!(hub.retopic(&set(&[]), &eth).is_empty(), "no stale snapshot");
}

/// Pacifica streams every market's ticker: the hub keeps them all, unheld, but routes none.
#[test]
fn unheld_tickers_are_kept_for_the_next_holder() {
    let hub = Hub::new(&VENUES);
    let mut rx = hub.subscribe();
    hub.publish(ticker(VenueId::Pacifica, "ETH", 7.0));
    assert!(drain(&mut rx).is_empty(), "nobody holds it: not routed");
    let eth = set(&[ticker_topic(VenueId::Pacifica, "ETH")]);
    let snaps = hub.retopic(&set(&[]), &eth);
    assert!(matches!(&snaps[..], [StreamEvent::Ticker(t)] if t.last == 7.0));
}

#[test]
fn released_topic_forgets_its_snapshot() {
    let hub = Hub::new(&VENUES);
    let sol = set(&[ticker_topic(VenueId::Phoenix, "SOL")]);
    hub.retopic(&set(&[]), &sol);
    hub.publish(ticker(VenueId::Phoenix, "SOL", 1.0));
    hub.retopic(&sol, &set(&[]));
    assert!(hub.retopic(&set(&[]), &sol).is_empty());
}

#[test]
fn merged_book_combines_venues_and_is_published() {
    let hub = Hub::new(&VENUES);
    let merged = Topic::Merged {
        symbol: "SOL".into(),
    };
    hub.retopic(&set(&[]), &set(std::slice::from_ref(&merged)));
    let mut rx = hub.subscribe();
    hub.publish(book(VenueId::Pacifica, "SOL", 100.0));
    hub.publish(book(VenueId::Phoenix, "SOL", 101.0));
    let last = drain(&mut rx).pop().unwrap();
    assert_eq!(last.topic.as_ref(), Some(&merged));
    let StreamEvent::Book(b) = &last.event else {
        panic!("book")
    };
    assert_eq!(b.market_id, "merged:SOL");
    let bids: Vec<(f64, VenueId)> = b.book.bids.iter().map(|l| (l.price, l.venue)).collect();
    assert_eq!(
        bids,
        [(101.0, VenueId::Phoenix), (100.0, VenueId::Pacifica)]
    );
}

#[test]
fn disconnect_reaches_everyone_and_drops_stale_books() {
    let hub = Hub::new(&VENUES);
    let topics = set(&[
        Topic::Book {
            venue: VenueId::Phoenix,
            symbol: "SOL".into(),
        },
        ticker_topic(VenueId::Phoenix, "SOL"),
    ]);
    hub.retopic(&set(&[]), &topics);
    hub.publish(book(VenueId::Phoenix, "SOL", 1.0));
    hub.publish(ticker(VenueId::Phoenix, "SOL", 1.0));
    let mut rx = hub.subscribe();
    hub.publish(Event::Status {
        venue: VenueId::Phoenix,
        status: VenueStatus::Disconnected,
    });
    let got = drain(&mut rx);
    assert!(
        matches!(&got[..], [p] if p.topic.is_none()),
        "status goes to all"
    );
    assert!(hub.latest_book(VenueId::Phoenix, "SOL").is_none());
    let snap = hub.snapshot(&topics);
    assert_eq!(snap.len(), 2, "status + ticker, no book: {snap:?}");
}

#[test]
fn trades_are_routed_but_never_replayed() {
    let hub = Hub::new(&VENUES);
    let topic = Topic::Trades {
        venue: VenueId::Pacifica,
        symbol: "SOL".into(),
    };
    hub.retopic(&set(&[]), &set(std::slice::from_ref(&topic)));
    let mut rx = hub.subscribe();
    hub.publish(Event::Trades {
        market_id: "pacifica:SOL".into(),
        trades: vec![],
    });
    assert_eq!(drain(&mut rx).len(), 1);
    assert!(hub.snapshot(&set(&[topic])).is_empty());
}

#[test]
fn candle_topic_keeps_the_latest_bar() {
    let hub = Hub::new(&VENUES);
    let topic = Topic::Candles {
        venue: VenueId::Pacifica,
        symbol: "SOL".into(),
        interval: "1m".into(),
    };
    hub.retopic(&set(&[]), &set(std::slice::from_ref(&topic)));
    let bar = |close| Event::Candle {
        market_id: "pacifica:SOL".into(),
        interval: "1m".into(),
        candle: Candle {
            time: 60,
            open: 1.0,
            high: 2.0,
            low: 0.5,
            close,
            volume: 3.0,
        },
    };
    hub.publish(bar(1.5));
    hub.publish(bar(1.7));
    let snap = hub.snapshot(&set(&[topic]));
    assert!(matches!(&snap[..], [StreamEvent::Candle(c)] if c.candle.close == 1.7));
}

#[test]
fn market_ids_parse_for_configured_venues_only() {
    assert_eq!(
        parse_market_id("jupiter_predict:POLY:X", &VENUES),
        Some((VenueId::JupiterPredict, "POLY:X".into()))
    );
    assert_eq!(parse_market_id("pacifica:SOL", &[VenueId::Phoenix]), None);
    assert_eq!(parse_market_id("SOL", &VENUES), None);
}
