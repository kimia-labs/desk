use desk_model::{Subscription, VenueId};
use desk_wire::{BookVenue, MERGED_PREFIX, StreamEvent, Sub};

/// One stream clients can subscribe to. Many clients share one topic; the hub keeps one
/// upstream venue subscription per topic for as long as anyone holds it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Topic {
    Ticker {
        venue: VenueId,
        symbol: String,
    },
    Book {
        venue: VenueId,
        symbol: String,
    },
    /// Cross-venue book over every perp venue; clients trim depth and venues themselves.
    Merged {
        symbol: String,
    },
    Candles {
        venue: VenueId,
        symbol: String,
        interval: String,
    },
    Trades {
        venue: VenueId,
        symbol: String,
    },
    /// Fed by the CoinGecko stream, not a venue.
    PoolStats {
        pool: String,
    },
    /// Fed by the CoinGecko stream, not a venue.
    Launches,
}

impl Topic {
    pub fn from_sub(sub: &Sub) -> Self {
        match sub.clone() {
            Sub::Ticker { venue, symbol } => Self::Ticker { venue, symbol },
            Sub::Book {
                venue: BookVenue::Venue(venue),
                symbol,
                ..
            } => Self::Book { venue, symbol },
            Sub::Book {
                venue: BookVenue::Merged(_),
                symbol,
                ..
            } => Self::Merged { symbol },
            Sub::Candles {
                venue,
                symbol,
                interval,
            } => Self::Candles {
                venue,
                symbol,
                interval,
            },
            Sub::Trades { venue, symbol } => Self::Trades { venue, symbol },
            Sub::PoolStats { pool } => Self::PoolStats { pool },
            Sub::Launches => Self::Launches,
        }
    }

    /// The topic an event belongs to. None for events every client gets (venue status) and
    /// for ones the server doesn't route (accounts, app-only events).
    pub fn of_event(ev: &StreamEvent, venues: &[VenueId]) -> Option<Self> {
        let market = |id: &str| parse_market_id(id, venues);
        match ev {
            StreamEvent::Ticker(t) => {
                market(&t.market_id).map(|(venue, symbol)| Self::Ticker { venue, symbol })
            }
            StreamEvent::Book(b) => match b.market_id.split_once(':') {
                Some((MERGED_PREFIX, symbol)) => Some(Self::Merged {
                    symbol: symbol.into(),
                }),
                _ => market(&b.market_id).map(|(venue, symbol)| Self::Book { venue, symbol }),
            },
            StreamEvent::Candle(c) => market(&c.market_id).map(|(venue, symbol)| Self::Candles {
                venue,
                symbol,
                interval: c.interval.clone(),
            }),
            StreamEvent::Trades(t) => {
                market(&t.market_id).map(|(venue, symbol)| Self::Trades { venue, symbol })
            }
            StreamEvent::PoolStats(p) => Some(Self::PoolStats {
                pool: p.pool.clone(),
            }),
            StreamEvent::Launch(_) => Some(Self::Launches),
            StreamEvent::Status(_)
            | StreamEvent::Account(_)
            | StreamEvent::Desk(_)
            | StreamEvent::Algo(_)
            | StreamEvent::Pair(_) => None,
        }
    }

    /// Venue subscriptions this topic needs upstream.
    pub fn upstream(&self, perps: &[VenueId]) -> Vec<(VenueId, Subscription)> {
        match self.clone() {
            Self::Ticker { venue, symbol } => vec![(venue, Subscription::Ticker { symbol })],
            Self::Book { venue, symbol } => vec![(venue, Subscription::Book { symbol })],
            Self::Merged { symbol } => perps
                .iter()
                .map(|&v| {
                    (
                        v,
                        Subscription::Book {
                            symbol: symbol.clone(),
                        },
                    )
                })
                .collect(),
            Self::Candles {
                venue,
                symbol,
                interval,
            } => {
                vec![(venue, Subscription::Candles { symbol, interval })]
            }
            Self::Trades { venue, symbol } => vec![(venue, Subscription::Trades { symbol })],
            Self::PoolStats { .. } | Self::Launches => vec![],
        }
    }

    pub fn is_cg_only(&self) -> bool {
        matches!(self, Self::PoolStats { .. } | Self::Launches)
    }

    pub fn venue(&self) -> Option<VenueId> {
        match self {
            Self::Ticker { venue, .. }
            | Self::Book { venue, .. }
            | Self::Candles { venue, .. }
            | Self::Trades { venue, .. } => Some(*venue),
            Self::Merged { .. } | Self::PoolStats { .. } | Self::Launches => None,
        }
    }
}

/// "{venue}:{symbol}" → (venue, symbol), for configured venues only.
pub fn parse_market_id(id: &str, venues: &[VenueId]) -> Option<(VenueId, String)> {
    let (prefix, symbol) = id.split_once(':')?;
    let venue = venues.iter().copied().find(|v| v.as_str() == prefix)?;
    Some((venue, symbol.to_owned()))
}

pub fn market_id(venue: VenueId, symbol: &str) -> String {
    format!("{}:{symbol}", venue.as_str())
}

pub fn merged_market_id(symbol: &str) -> String {
    format!("{MERGED_PREFIX}:{symbol}")
}
