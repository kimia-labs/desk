//! Every own fill and funding payment, kept on disk per wallet and venue account, so the record
//! outlives a restart and what a venue still lists. It says since when nothing is missing.
//!
//! shortcut: one JSON file per account, written whole when something new came in; use append-only
//! files if accounts pass some 100 000 fills.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use desk_model::{
    Error, Fill, FillHistory, FundingPayment, OrderSide, Pubkey, Result, Venue, VenueId,
};
use serde::{Deserialize, Serialize};

use crate::app::{App, unix_ms};
use crate::dto::VenueHistory;
use crate::files;

const DIR: &str = "history";
const HOUR_MS: i64 = 60 * 60 * 1000;
/// Read again on every refresh: venues list a row a little after it happened.
const OVERLAP_MS: i64 = HOUR_MS;
/// How far back a list is asked for when a venue has too many rows for one read.
const BACK_DAYS: [i64; 4] = [365, 180, 90, 30];

#[derive(Clone, Default, Serialize, Deserialize)]
struct Saved {
    fills: Vec<Fill>,
    /// Unix ms since when no fill is missing. None: never read.
    from: Option<i64>,
    funding: Vec<FundingPayment>,
    funding_from: Option<i64>,
    /// The venue was asked for all it has, so older fills than `from` can't be had.
    is_whole: bool,
}

impl Saved {
    /// Where the next read starts to have everything since `need`.
    fn since(&self, need: i64) -> i64 {
        match self.from {
            Some(from) if from <= need || self.is_whole => {
                let newest = self.fills.first().map_or(from, |f| f.at);
                (newest - OVERLAP_MS).max(from)
            }
            _ => need,
        }
    }

    /// True when a fill came in that wasn't there. The newer copy of a fill wins.
    fn add(&mut self, read: FillHistory) -> bool {
        let key = |f: &Fill| (f.id.clone(), f.side == OrderSide::Buy);
        let newest = self.fills.first().map(|f| f.at).max(self.from);
        self.from = Some(match (self.from, newest) {
            // the two overlap: together they reach as far back as either
            (Some(from), Some(newest)) if read.complete_from <= newest => {
                from.min(read.complete_from)
            }
            _ => read.complete_from,
        });
        let mut all = read.fills;
        let mut seen = HashSet::new();
        let had = self.fills.len();
        all.append(&mut self.fills);
        all.retain(|f| seen.insert(key(f)));
        all.sort_by_key(|f| std::cmp::Reverse(f.at));
        self.fills = all;
        self.fills.len() != had
    }

    /// Everything from `since` on is replaced: a payment has no id to tell copies apart by.
    fn set_funding(&mut self, since: i64, rows: Vec<FundingPayment>) {
        self.funding.retain(|f| f.at < since);
        self.funding.extend(rows);
        self.funding.sort_by_key(|f| std::cmp::Reverse(f.at));
        self.funding_from.get_or_insert(since);
    }
}

/// All rows of a list, or as far back as the venue lets it be read in one go. First: since when.
pub(crate) async fn farthest_back<T, F>(read: impl Fn(i64) -> F) -> (i64, Result<Vec<T>>)
where
    F: Future<Output = Result<Vec<T>>>,
{
    let mut since = 0;
    let mut rows = read(since).await;
    for days in BACK_DAYS {
        if !matches!(&rows, Err(Error::Rejected { code, .. }) if code == "too_long") {
            break;
        }
        since = unix_ms() - days * 24 * HOUR_MS;
        rows = read(since).await;
    }
    (since, rows)
}

pub struct History {
    dir: PathBuf,
    saved: Mutex<HashMap<String, Saved>>,
}

/// `account`: the venue's own name for it. Another linked Hyperliquid account is another record.
fn key(owner: &Pubkey, venue: VenueId, account: &str) -> String {
    format!("{owner}-{}-{account}", venue.as_str())
}

impl History {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join(DIR),
            saved: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Saved>> {
        self.saved.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }

    /// Reads or changes one record. `change` says whether it has to be saved.
    fn with<T>(&self, key: &str, change: impl FnOnce(&mut Saved) -> (T, bool)) -> T {
        let mut all = self.lock();
        let saved = all.entry(key.to_owned()).or_insert_with(|| {
            // an unreadable file is read from the venue again
            let loaded = files::load::<Saved>(&self.path(key), "trade history");
            loaded.value.unwrap_or_default()
        });
        let (out, is_changed) = change(saved);
        if is_changed {
            let written = std::fs::create_dir_all(&self.dir)
                .and_then(|()| files::save(&self.path(key), saved));
            if let Err(e) = written {
                tracing::warn!(error = %e, "trade history not saved");
            }
        }
        out
    }

    /// Reads what is new. `need`: unix ms the record must reach back to. Returns the fills since
    /// then, and since when none is missing.
    pub async fn read_fills(
        &self,
        v: &dyn Venue,
        owner: &Pubkey,
        account: &str,
        need: i64,
    ) -> Result<FillHistory> {
        let key = key(owner, v.id(), account);
        let since = self.with(&key, |s| (s.since(need), false));
        let read = v.fills_since(owner, since).await?;
        Ok(self.with(&key, |s| {
            let was = (s.from, s.is_whole);
            let is_new = s.add(read);
            s.is_whole |= need == 0;
            let out = FillHistory {
                fills: (s.fills.iter().filter(|f| f.at >= need).cloned()).collect(),
                complete_from: s.from.unwrap_or(need),
            };
            (out, is_new || was != (s.from, s.is_whole))
        }))
    }

    async fn read_funding(&self, v: &dyn Venue, owner: &Pubkey, account: &str) -> Result<()> {
        let key = key(owner, v.id(), account);
        let from = self.with(&key, |s| {
            let newest = s.funding.first().map(|f| f.at).max(s.funding_from);
            let since =
                (s.funding_from).map(|from| (newest.unwrap_or(from) - OVERLAP_MS).max(from));
            (since, false)
        });
        let read = |since| v.funding_payments(owner, since);
        let (since, rows) = match from {
            Some(since) => (since, read(since).await),
            None => farthest_back(read).await,
        };
        let rows = rows?;
        self.with(&key, |s| {
            let had = (s.funding.len(), s.funding_from);
            s.set_funding(since, rows);
            ((), had != (s.funding.len(), s.funding_from))
        });
        Ok(())
    }

    /// Refreshes and returns the whole record. A failed read still gives what is on disk.
    async fn venue(&self, v: &dyn Venue, owner: &Pubkey, account: &str) -> VenueHistory {
        let fine = |r: Result<()>| match r {
            Err(Error::NotOnboarded) => Ok(true),
            r => r.map(|()| false),
        };
        let fills = fine(self.read_fills(v, owner, account, 0).await.map(drop));
        let funding = fine(self.read_funding(v, owner, account).await);
        let has_no_account = matches!(fills, Ok(true));
        let problem = [&fills, &funding]
            .into_iter()
            .find_map(|r| r.as_ref().err());
        let problem = problem.map(ToString::to_string);
        self.with(&key(owner, v.id(), account), |s| {
            let out = VenueHistory {
                venue: v.id(),
                fills: s.fills.clone(),
                from: s.from.or(has_no_account.then_some(0)),
                funding: s.funding.clone(),
                funding_from: s.funding_from.or(has_no_account.then_some(0)),
                problem,
            };
            (out, false)
        })
    }
}

impl App {
    /// Every perp venue's whole trade record of the connected wallet, brought up to date first.
    /// The first read of a busy account takes minutes, so it holds no lock.
    pub async fn trade_history(&self) -> Result<Vec<VenueHistory>> {
        let owner = self.owner()?;
        let account = |id| self.account_name(id, &owner);
        let perps: Vec<(Arc<dyn Venue>, String)> = (self.perp_venues())
            .filter_map(|id| Some((self.venue(id).ok()?.clone(), account(id)?)))
            .collect();
        let mut out = vec![];
        for (v, name) in &perps {
            out.push(self.history.venue(v.as_ref(), &owner, name).await);
            if self.owner()? != owner || account(v.id()).as_deref() != Some(name) {
                return Err(Error::Other("the wallet changed, open this again".into()));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(id: &str, at: i64) -> Fill {
        Fill {
            id: id.into(),
            venue: VenueId::Phoenix,
            symbol: "SOL".into(),
            side: OrderSide::Sell,
            price: 1.0,
            size: 1.0,
            fee_usd: 0.0,
            pnl_usd: None,
            at,
            order_id: None,
            tx_sig: None,
        }
    }

    fn read(fills: &[(&str, i64)], complete_from: i64) -> FillHistory {
        FillHistory {
            fills: fills.iter().map(|(id, at)| fill(id, *at)).collect(),
            complete_from,
        }
    }

    #[test]
    fn a_gap_moves_the_complete_date_and_copies_are_dropped() {
        let mut s = Saved::default();
        assert_eq!(s.since(500), 500);
        assert!(s.add(read(&[("a", 1_000)], 500)));
        assert!(!s.add(read(&[("a", 1_000)], 500)), "the same fill again");
        assert!(s.add(read(&[("b", 2_000), ("a", 1_000)], 1_000)));
        assert_eq!((s.fills.len(), s.from), (2, Some(500)));

        // older ones, asked for later
        assert_eq!(s.since(0), 0);
        s.add(read(&[("0", 100), ("a", 1_000)], 0));
        assert_eq!((s.fills.len(), s.from), (3, Some(0)));
        assert_eq!(s.fills[0].id, "b", "newest first");

        // the venue dropped fills Desk never saw
        s.add(read(&[("z", 9_000)], 8_000));
        assert_eq!((s.fills.len(), s.from), (4, Some(8_000)));

        // both sides of a trade with oneself are fills
        let mut other = fill("z", 9_000);
        other.side = OrderSide::Buy;
        assert!(s.add(FillHistory {
            fills: vec![other],
            complete_from: 9_000
        }));
    }

    #[test]
    fn a_refresh_reads_only_what_is_new_and_funding_is_never_doubled() {
        let mut s = Saved::default();
        s.add(read(&[("a", 10 * HOUR_MS)], 5 * HOUR_MS));
        assert_eq!(s.since(6 * HOUR_MS), 9 * HOUR_MS);
        assert_eq!(s.since(0), 0, "not asked for everything yet");
        s.is_whole = true;
        assert_eq!(s.since(0), 9 * HOUR_MS);

        let pay = |at| FundingPayment {
            symbol: "SOL".into(),
            payout_usd: 1.0,
            position_size: 1.0,
            at,
        };
        s.set_funding(0, vec![pay(1), pay(5)]);
        s.set_funding(5, vec![pay(5), pay(9)]);
        assert_eq!(s.funding.len(), 3);
        assert_eq!(s.funding_from, Some(0));
    }
}
