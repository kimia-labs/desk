//! Which `solana` feeds ride the CoinGecko socket and which are polled. The socket carries
//! trades and candles, at most `LIVE_PER_KIND` of each; the rest and tickers are polled.

use std::collections::BTreeSet;

use desk_model::Subscription;

/// Credit budget cap; past it a feed is polled.
pub const LIVE_PER_KIND: usize = 2;

/// `mint` is the market symbol of a `solana` spot market.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Feed {
    Trades { mint: String },
    Candles { mint: String, interval: String },
    Ticker { mint: String },
}

impl Feed {
    fn from_sub(sub: &Subscription) -> Option<Self> {
        Some(match sub.clone() {
            Subscription::Trades { symbol } => Self::Trades { mint: symbol },
            Subscription::Candles { symbol, interval } => Self::Candles {
                mint: symbol,
                interval,
            },
            Subscription::Ticker { symbol } => Self::Ticker { mint: symbol },
            Subscription::Book { .. } | Subscription::Account { .. } => return None,
        })
    }

    fn same_kind(&self, other: &Self) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    pub live: BTreeSet<Feed>,
    pub polled: BTreeSet<Feed>,
}

/// Feeds already live stay live while wanted, so a new holder never bumps an open stream.
pub fn plan(subs: &[Subscription], live_now: &BTreeSet<Feed>, socket_up: bool) -> Plan {
    let wanted: BTreeSet<Feed> = subs.iter().filter_map(Feed::from_sub).collect();
    let mut out = Plan::default();
    let sticky = wanted.iter().filter(|f| live_now.contains(f));
    for feed in sticky.chain(wanted.iter().filter(|f| !live_now.contains(f))) {
        let streamable = socket_up && !matches!(feed, Feed::Ticker { .. });
        let room = out.live.iter().filter(|l| l.same_kind(feed)).count() < LIVE_PER_KIND;
        if streamable && room {
            out.live.insert(feed.clone());
        } else {
            out.polled.insert(feed.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trades(mint: &str) -> Subscription {
        Subscription::Trades {
            symbol: mint.into(),
        }
    }

    fn candles(mint: &str, interval: &str) -> Subscription {
        Subscription::Candles {
            symbol: mint.into(),
            interval: interval.into(),
        }
    }

    fn feed(sub: &Subscription) -> Feed {
        Feed::from_sub(sub).unwrap()
    }

    #[test]
    fn caps_live_per_kind_and_polls_the_rest() {
        let subs = [
            trades("A"),
            trades("B"),
            trades("C"),
            candles("A", "1m"),
            candles("A", "1s"),
            candles("B", "1m"),
            Subscription::Ticker { symbol: "A".into() },
        ];
        let p = plan(&subs, &BTreeSet::new(), true);
        let count = |set: &BTreeSet<Feed>, kind: &Subscription| {
            set.iter().filter(|f| f.same_kind(&feed(kind))).count()
        };
        assert_eq!(count(&p.live, &trades("X")), 2);
        assert_eq!(count(&p.live, &candles("X", "1m")), 2);
        assert_eq!(p.polled.len(), 3, "third trades, third candles, ticker");
        assert!(p.polled.contains(&Feed::Ticker { mint: "A".into() }));
    }

    #[test]
    fn live_feeds_stay_live() {
        let live = BTreeSet::from([feed(&trades("C")), feed(&trades("B"))]);
        let p = plan(&[trades("A"), trades("B"), trades("C")], &live, true);
        assert_eq!(p.live, live);
        assert_eq!(p.polled, BTreeSet::from([feed(&trades("A"))]));
    }

    #[test]
    fn socket_down_polls_everything() {
        let subs = [trades("A"), candles("A", "1m")];
        let p = plan(&subs, &BTreeSet::new(), false);
        assert!(p.live.is_empty());
        assert_eq!(p.polled.len(), 2);
    }

    #[test]
    fn books_and_accounts_ignored() {
        let subs = [Subscription::Book { symbol: "A".into() }];
        assert_eq!(plan(&subs, &BTreeSet::new(), true), Plan::default());
    }
}
