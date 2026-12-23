//! Cross-venue views computed once in Rust: the unified account (`Desk`) and merged orderbooks,
//! plus the algo order runner (`algo`) and the venue stream supervisor (`run_venue`).

pub mod algo;
pub mod pair;
mod supervise;

pub use supervise::run_venue;

use desk_model::{Book, Desk, Level, VenueAccount, VenueId, VenueStatus};

/// Latest `VenueAccount` per venue, in a fixed venue order. Every venue is always listed,
/// including ones that need a key or are disconnected.
#[derive(Debug, Clone)]
pub struct Accounts {
    venues: Vec<VenueAccount>,
}

fn empty(venue: VenueId, status: VenueStatus) -> VenueAccount {
    VenueAccount {
        venue,
        status,
        equity_usd: 0.0,
        u_pnl: 0.0,
        positions: vec![],
        open_orders: vec![],
        collateral_usd: None,
        available_usd: None,
        margin_used_usd: None,
        balances: vec![],
        pools: vec![],
        twaps: vec![],
    }
}

impl Accounts {
    pub fn new(venues: &[VenueId], status: VenueStatus) -> Self {
        Self {
            venues: venues.iter().map(|&v| empty(v, status)).collect(),
        }
    }

    /// Forget all balances (wallet removed / switched) and set every venue to `status`.
    pub fn reset(&mut self, status: VenueStatus) {
        for a in &mut self.venues {
            *a = empty(a.venue, status);
        }
    }

    /// Replace a venue's snapshot, keeping its status. Returns true if anything changed.
    pub fn set_account(&mut self, mut acct: VenueAccount) -> bool {
        match self.venues.iter_mut().find(|a| a.venue == acct.venue) {
            Some(a) => {
                // snapshots always say Ok; status comes only from set_status
                acct.status = a.status;
                if *a == acct {
                    return false;
                }
                *a = acct;
                true
            }
            None => {
                self.venues.push(acct);
                true
            }
        }
    }

    /// Connection health from the stream. Ignored while the venue needs a key: that is about
    /// the wallet, not the socket. Returns true if anything changed.
    pub fn set_status(&mut self, venue: VenueId, status: VenueStatus) -> bool {
        match self.venues.iter_mut().find(|a| a.venue == venue) {
            Some(a) if a.status != status && a.status != VenueStatus::NeedsKey => {
                a.status = status;
                true
            }
            _ => false,
        }
    }

    pub fn desk(&self) -> Desk {
        Desk {
            total_equity_usd: self.venues.iter().map(|a| a.equity_usd).sum(),
            u_pnl: self.venues.iter().map(|a| a.u_pnl).sum(),
            venues: self.venues.clone(),
        }
    }
}

/// Merge per-venue books for one symbol into one book, best first. Equal prices from different
/// venues stay separate levels (each keeps its venue tag). `include` = None keeps all venues.
pub fn merge_books<'a>(
    books: impl IntoIterator<Item = &'a Book>,
    depth: usize,
    include: Option<&[VenueId]>,
) -> Book {
    let keep = |l: &&Level| include.is_none_or(|v| v.contains(&l.venue));
    let (mut bids, mut asks, mut updated_at) = (vec![], vec![], 0);
    for b in books {
        bids.extend(b.bids.iter().filter(keep).cloned());
        asks.extend(b.asks.iter().filter(keep).cloned());
        updated_at = updated_at.max(b.updated_at);
    }
    // Stable sort: equal prices keep input (venue) order.
    bids.sort_by(|a, b| b.price.total_cmp(&a.price));
    asks.sort_by(|a, b| a.price.total_cmp(&b.price));
    bids.truncate(depth);
    asks.truncate(depth);
    Book {
        bids,
        asks,
        updated_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use VenueId::*;

    fn lv(price: f64, size: f64, venue: VenueId) -> Level {
        Level { price, size, venue }
    }

    fn acct(venue: VenueId, eq: f64, pnl: f64) -> VenueAccount {
        VenueAccount {
            equity_usd: eq,
            u_pnl: pnl,
            ..empty(venue, VenueStatus::Ok)
        }
    }

    #[test]
    fn desk_sums_and_lists_all_venues() {
        let mut a = Accounts::new(
            &[Pacifica, Phoenix, JupiterPredict],
            VenueStatus::Disconnected,
        );
        assert!(a.set_account(acct(Pacifica, 100.0, 5.0)));
        assert!(
            !a.set_account(acct(Pacifica, 100.0, 5.0)),
            "same snapshot is not a change"
        );
        assert!(a.set_account(acct(JupiterPredict, 20.5, -1.5)));
        let d = a.desk();
        assert_eq!(d.total_equity_usd, 120.5);
        assert_eq!(d.u_pnl, 3.5);
        assert_eq!(
            d.venues.iter().map(|v| v.venue).collect::<Vec<_>>(),
            vec![Pacifica, Phoenix, JupiterPredict]
        );
        assert_eq!(d.venues[1].status, VenueStatus::Disconnected);
    }

    #[test]
    fn snapshot_keeps_status() {
        let mut a = Accounts::new(&[Pacifica], VenueStatus::Disconnected);
        assert!(a.set_status(Pacifica, VenueStatus::Stale));
        assert!(a.set_account(acct(Pacifica, 1.0, 0.0)));
        assert_eq!(a.desk().venues[0].status, VenueStatus::Stale);
    }

    #[test]
    fn status_updates_and_needs_key_sticks() {
        let mut a = Accounts::new(&[Pacifica, Phoenix], VenueStatus::NeedsKey);
        assert!(
            !a.set_status(Pacifica, VenueStatus::Ok),
            "no wallet: socket status ignored"
        );
        assert_eq!(a.desk().venues[0].status, VenueStatus::NeedsKey);
        a.reset(VenueStatus::Disconnected);
        assert!(a.set_status(Pacifica, VenueStatus::Stale));
        assert!(!a.set_status(Pacifica, VenueStatus::Stale));
        a.set_account(acct(Phoenix, 10.0, 0.0));
        a.reset(VenueStatus::NeedsKey);
        let d = a.desk();
        assert_eq!(d.total_equity_usd, 0.0);
        assert!(d.venues.iter().all(|v| v.status == VenueStatus::NeedsKey));
    }

    #[test]
    fn merge_orders_best_first_keeps_equal_prices_apart() {
        let p = Book {
            bids: vec![lv(100.0, 1.0, Pacifica), lv(99.0, 2.0, Pacifica)],
            asks: vec![lv(101.0, 1.0, Pacifica)],
            updated_at: 5,
        };
        let x = Book {
            bids: vec![lv(100.0, 3.0, Phoenix), lv(99.5, 1.0, Phoenix)],
            asks: vec![lv(100.5, 4.0, Phoenix), lv(101.0, 2.0, Phoenix)],
            updated_at: 7,
        };
        let m = merge_books([&p, &x], 10, None);
        assert_eq!(
            m.bids,
            vec![
                lv(100.0, 1.0, Pacifica),
                lv(100.0, 3.0, Phoenix),
                lv(99.5, 1.0, Phoenix),
                lv(99.0, 2.0, Pacifica)
            ]
        );
        assert_eq!(
            m.asks,
            vec![
                lv(100.5, 4.0, Phoenix),
                lv(101.0, 1.0, Pacifica),
                lv(101.0, 2.0, Phoenix)
            ]
        );
        assert_eq!(m.updated_at, 7);
    }

    #[test]
    fn merge_depth_and_filter() {
        let p = Book {
            bids: vec![lv(100.0, 1.0, Pacifica)],
            asks: vec![lv(101.0, 1.0, Pacifica)],
            updated_at: 1,
        };
        let x = Book {
            bids: vec![lv(100.5, 1.0, Phoenix), lv(99.0, 1.0, Phoenix)],
            asks: vec![lv(100.8, 1.0, Phoenix)],
            updated_at: 2,
        };
        let m = merge_books([&p, &x], 1, None);
        assert_eq!(m.bids, vec![lv(100.5, 1.0, Phoenix)]);
        assert_eq!(m.asks, vec![lv(100.8, 1.0, Phoenix)]);
        let only = merge_books([&p, &x], 10, Some(&[Pacifica]));
        assert_eq!(only.bids, vec![lv(100.0, 1.0, Pacifica)]);
        assert_eq!(only.asks, vec![lv(101.0, 1.0, Pacifica)]);
        let none = merge_books(std::iter::empty(), 10, None);
        assert!(none.bids.is_empty() && none.asks.is_empty() && none.updated_at == 0);
    }
}
