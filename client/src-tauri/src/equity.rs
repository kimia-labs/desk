//! Local equity history for the Portfolio chart. Each venue account snapshot is logged (at most
//! one row per venue per minute) to `equity.jsonl`; a history point sums the latest known
//! equity of every venue, so a venue that hasn't loaded yet never shows as a drop to zero.
//!
//! ponytail: only covers time the app was open, kept 30 days, read whole on each query (a few
//! MB at most). Server-side account history (desk-server P1) replaces it.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use desk_model::{Pubkey, VenueAccount, VenueId};
use serde::{Deserialize, Serialize};

use crate::dto::{EquityPoint, VenueEquity};

const FILE: &str = "equity.jsonl";
const BUCKET_MS: i64 = 60_000;
const KEEP_MS: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Serialize, Deserialize)]
struct Row {
    /// Unix ms.
    t: i64,
    owner: String,
    venue: VenueId,
    eq: f64,
    upnl: f64,
}

pub struct EquityLog {
    path: PathBuf,
    /// Last minute bucket written per (owner, venue).
    last: Mutex<HashMap<(String, VenueId), i64>>,
}

impl EquityLog {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join(FILE),
            last: Mutex::default(),
        }
    }

    /// Log a venue snapshot unless that venue already has a row this minute.
    pub fn record(&self, owner: &Pubkey, acct: &VenueAccount, now_ms: i64) {
        let owner = owner.to_string();
        let bucket = now_ms.div_euclid(BUCKET_MS);
        {
            let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
            if last.insert((owner.clone(), acct.venue), bucket) == Some(bucket) {
                return;
            }
        }
        let row = Row {
            t: now_ms,
            owner,
            venue: acct.venue,
            eq: acct.equity_usd,
            upnl: acct.u_pnl,
        };
        let res = serde_json::to_string(&row)
            .map_err(std::io::Error::other)
            .and_then(|line| {
                let mut f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.path)?;
                writeln!(f, "{line}")
            });
        if let Err(e) = res {
            tracing::warn!(error = %e, "equity history not written");
        }
    }

    /// Points in `[from, to]` (unix ms) for `owner`, one per logged row, each the sum of every
    /// venue's latest equity at that time (rows before `from` seed the sum).
    pub fn history(&self, owner: &Pubkey, from: i64, to: i64) -> Vec<EquityPoint> {
        let owner = owner.to_string();
        let mut latest: HashMap<VenueId, VenueEquity> = HashMap::new();
        let mut out: Vec<EquityPoint> = vec![];
        for row in self
            .rows()
            .into_iter()
            .filter(|r| r.owner == owner && r.t <= to)
        {
            latest.insert(
                row.venue,
                VenueEquity {
                    venue: row.venue,
                    equity_usd: row.eq,
                    u_pnl: row.upnl,
                    at: row.t,
                },
            );
            if row.t < from {
                continue;
            }
            let mut venues: Vec<VenueEquity> = latest.values().cloned().collect();
            venues.sort_by_key(|v| v.venue.as_str());
            let point = EquityPoint {
                time: row.t,
                total_equity_usd: latest.values().map(|v| v.equity_usd).sum(),
                u_pnl: latest.values().map(|v| v.u_pnl).sum(),
                venues,
            };
            // Same minute: keep only the latest sum.
            match out.last_mut() {
                Some(p) if p.time.div_euclid(BUCKET_MS) == row.t.div_euclid(BUCKET_MS) => {
                    *p = point
                }
                _ => out.push(point),
            }
        }
        out
    }

    /// Open PnL when the day began: the last row in the 12 hours before `day`, else the first
    /// one after it (app opened later), with its time. None with neither.
    pub fn u_pnl_at(&self, owner: &Pubkey, venue: VenueId, day: i64) -> Option<(i64, f64)> {
        const CARRY_MS: i64 = 12 * 60 * 60 * 1000;
        let owner = owner.to_string();
        let rows = self.rows();
        let mine = || rows.iter().filter(|r| r.owner == owner && r.venue == venue);
        mine()
            .rfind(|r| r.t < day && r.t >= day - CARRY_MS)
            .or_else(|| mine().find(|r| r.t >= day))
            .map(|r| (r.t, r.upnl))
    }

    /// Drop rows older than 30 days. Call at startup.
    pub fn compact(&self, now_ms: i64) {
        let rows = self.rows();
        let keep: Vec<&Row> = rows.iter().filter(|r| r.t >= now_ms - KEEP_MS).collect();
        if keep.len() == rows.len() {
            return;
        }
        let body: String = keep
            .iter()
            .filter_map(|r| serde_json::to_string(r).ok())
            .map(|l| l + "\n")
            .collect();
        if let Err(e) = std::fs::write(&self.path, body) {
            tracing::warn!(error = %e, "equity history not compacted");
        }
    }

    /// Unreadable lines (a torn last write) are skipped.
    fn rows(&self) -> Vec<Row> {
        std::fs::read_to_string(&self.path)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use desk_model::VenueStatus;

    use super::*;

    fn acct(venue: VenueId, eq: f64) -> VenueAccount {
        VenueAccount {
            venue,
            status: VenueStatus::Ok,
            equity_usd: eq,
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

    /// Fresh dir per call (tests run in parallel).
    fn dir() -> PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let d = std::env::temp_dir().join(format!("desk-equity-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const MIN: i64 = 60_000;

    #[test]
    fn sums_latest_per_venue_without_fake_drops() {
        let log = EquityLog::new(&dir());
        let me = Pubkey([1; 32]);
        log.record(&me, &acct(VenueId::Phoenix, 100.0), 0);
        log.record(&me, &acct(VenueId::Pacifica, 50.0), MIN);
        log.record(&me, &acct(VenueId::Phoenix, 110.0), 2 * MIN);
        let h = log.history(&me, 0, 10 * MIN);
        let totals: Vec<f64> = h.iter().map(|p| p.total_equity_usd).collect();
        assert_eq!(totals, [100.0, 150.0, 160.0]);
        assert_eq!(h[2].venues.len(), 2);
        let at = |v| h[2].venues.iter().find(|x| x.venue == v).unwrap().at;
        assert_eq!(
            (at(VenueId::Phoenix), at(VenueId::Pacifica)),
            (2 * MIN, MIN),
            "each venue keeps the time it was read"
        );
    }

    #[test]
    fn one_row_per_venue_per_minute_and_range_is_seeded() {
        let log = EquityLog::new(&dir());
        let me = Pubkey([1; 32]);
        log.record(&me, &acct(VenueId::Phoenix, 1.0), 0);
        log.record(&me, &acct(VenueId::Phoenix, 2.0), 30_000); // same minute: skipped
        log.record(&me, &acct(VenueId::Pacifica, 5.0), 5 * MIN);
        let h = log.history(&me, 5 * MIN, 10 * MIN);
        assert_eq!(h.len(), 1);
        assert_eq!(
            h[0].total_equity_usd, 6.0,
            "phoenix row before `from` still counts"
        );
    }

    #[test]
    fn open_pnl_at_the_day_start_says_when_it_was_read() {
        let log = EquityLog::new(&dir());
        let (me, day) = (Pubkey([1; 32]), 100 * MIN);
        assert_eq!(log.u_pnl_at(&me, VenueId::Phoenix, day), None);
        log.record(&me, &acct(VenueId::Phoenix, 1.0), day + 5 * MIN);
        let at = |v| log.u_pnl_at(&me, v, day).map(|r| r.0);
        assert_eq!(at(VenueId::Phoenix), Some(day + 5 * MIN), "opened late");
        log.record(&me, &acct(VenueId::Pacifica, 1.0), day - MIN);
        log.record(&me, &acct(VenueId::Pacifica, 1.0), day + 6 * MIN);
        assert_eq!(at(VenueId::Pacifica), Some(day - MIN));
    }

    #[test]
    fn other_wallets_are_ignored_and_old_rows_compacted() {
        let log = EquityLog::new(&dir());
        let (me, other) = (Pubkey([1; 32]), Pubkey([2; 32]));
        log.record(&other, &acct(VenueId::Phoenix, 999.0), 0);
        log.record(&me, &acct(VenueId::Phoenix, 1.0), 0);
        assert_eq!(log.history(&me, 0, MIN)[0].total_equity_usd, 1.0);
        log.record(&me, &acct(VenueId::Phoenix, 2.0), KEEP_MS + 2 * MIN);
        log.compact(KEEP_MS + 2 * MIN);
        assert_eq!(log.rows().len(), 1);
    }
}
