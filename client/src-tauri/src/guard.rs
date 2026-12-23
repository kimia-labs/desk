//! Daily loss limit: once today's PnL on the perp venues, summed over every wallet used today,
//! reaches the limit, only closing trades go through until 00:00 UTC. The lock is saved, so a restart doesn't lift it, and the limit
//! can't be raised or removed while locked.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use desk_model::{Error, Fill, OrderRequest, OrderSide, Pubkey, Result, VenueId};
use serde::{Deserialize, Serialize};

use crate::dto::LossLimit;
use crate::files;

const FILE: &str = "loss-limit.json";
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const UNREADABLE: &str = "The saved daily loss limit could not be read. Only closing trades go \
                          through until you set it again, or turn it off, in Settings";

/// 00:00 UTC of the day `now_ms` falls in.
pub fn day_start(now_ms: i64) -> i64 {
    now_ms.div_euclid(DAY_MS) * DAY_MS
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
struct Saved {
    limit_usd: Option<f64>,
    /// `day_start` of the day the limit was hit.
    locked_day: Option<i64>,
    /// Close everything when the limit is hit.
    #[serde(default)]
    flatten: bool,
    /// `day_start` that `pnl` belongs to.
    #[serde(default)]
    day: i64,
    /// PnL as last read, per wallet and venue: a switch or a restart must not start over.
    #[serde(default)]
    pnl: HashMap<String, f64>,
    /// The wallet to close everything of since `locked_day`; gone once that ran to its end. Saved
    /// with the lock, so a crash in between can't lose it.
    #[serde(default)]
    closing: Option<String>,
}

impl Saved {
    fn total(&self, day: i64) -> f64 {
        match self.day == day {
            true => self.pnl.values().sum(),
            false => 0.0,
        }
    }
}

#[derive(Default)]
struct State {
    saved: Saved,
    /// The limit was lost: nobody may trade as if there were none.
    is_unreadable: bool,
    /// When each wallet's open PnL on a venue was first read for the day (unix ms).
    starts: HashMap<String, i64>,
    unread: Vec<VenueId>,
}

pub struct LossGuard {
    path: PathBuf,
    state: Mutex<State>,
}

/// Realised today plus how far open PnL moved since the day began. Fees are taken off here,
/// except on Pacifica, whose PnL already is after fees (see `afterFee` in `lib/fills.ts`).
pub fn day_pnl(fills: &[Fill], day: i64, u_pnl: f64, u_pnl_at_start: f64) -> f64 {
    let realised: f64 = fills
        .iter()
        .filter(|f| f.at >= day)
        .map(|f| match (f.venue, f.pnl_usd) {
            (VenueId::Pacifica, Some(pnl)) => pnl,
            (_, pnl) => pnl.unwrap_or(0.0) - f.fee_usd,
        })
        .sum();
    realised + u_pnl - u_pnl_at_start
}

/// Can this order add risk? Reduce-only orders and selling held prediction shares or spot coins
/// can't.
pub fn opens(req: &OrderRequest) -> bool {
    let sells_shares = req.outcome.is_some() && req.side == OrderSide::Sell;
    !req.reduce_only && !sells_shares && !sells_spot(&req.symbol, req.side)
}

/// Selling a coin on Hyperliquid's spot book ("@107", "PURR/USDC"): only what is held can go.
pub fn sells_spot(symbol: &str, side: OrderSide) -> bool {
    symbol.contains(['@', '/']) && side == OrderSide::Sell
}

fn key(owner: &Pubkey, venue: VenueId) -> String {
    format!("{owner}:{}", venue.as_str())
}

impl LossGuard {
    /// Second: what to tell the user when the saved limit couldn't be read.
    pub fn new(dir: &Path) -> (Self, Option<String>) {
        let path = dir.join(FILE);
        let loaded = files::load::<Saved>(&path, "daily loss limit");
        let is_unreadable = loaded.value.is_none() && loaded.problem.is_some();
        let problem = match is_unreadable {
            true => Some(UNREADABLE.to_owned()),
            false => loaded.problem,
        };
        let guard = Self {
            path,
            state: Mutex::new(State {
                saved: loaded.value.unwrap_or_default(),
                is_unreadable,
                ..State::default()
            }),
        };
        (guard, problem)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, s: &Saved) -> Result<()> {
        files::save(&self.path, s).map_err(|e| Error::Other(format!("loss limit not saved: {e}")))
    }

    /// Another wallet: which venues couldn't be read was about the last one. What it made or
    /// lost today still counts.
    pub fn forget_unread(&self) {
        self.state().unread.clear();
    }

    pub fn status(&self, now_ms: i64) -> LossLimit {
        let day = day_start(now_ms);
        let s = self.state();
        LossLimit {
            limit_usd: s.saved.limit_usd,
            pnl_usd: s.saved.total(day),
            locked: s.saved.locked_day == Some(day),
            resets_at: day + DAY_MS,
            counted_since: s.starts.values().copied().filter(|t| *t > day).max(),
            unread: s.unread.clone(),
            flatten: s.saved.flatten,
            unreadable: s.is_unreadable,
        }
    }

    pub fn set(&self, limit_usd: Option<f64>, flatten: bool, now_ms: i64) -> Result<()> {
        let day = day_start(now_ms);
        let mut s = self.state();
        let refuse = |message: &str| Error::Rejected {
            code: "loss_limit".into(),
            message: message.into(),
        };
        if limit_usd.is_some_and(|l| !(l.is_finite() && l > 0.0)) {
            return Err(refuse("the limit must be above 0"));
        }
        if s.saved.locked_day == Some(day) {
            return Err(refuse(
                "today's limit was reached; change it after 00:00 UTC",
            ));
        }
        let next = Saved {
            limit_usd,
            locked_day: None,
            flatten,
            ..s.saved.clone()
        };
        self.save(&next)?;
        s.saved = next;
        s.is_unreadable = false;
        Ok(())
    }

    /// Venues that need reading now: none without a limit, or once locked for the day.
    pub fn is_watching(&self, now_ms: i64) -> bool {
        let s = self.state();
        s.saved.limit_usd.is_some() && s.saved.locked_day != Some(day_start(now_ms))
    }

    /// `at`: when the open PnL that today's is compared with was read.
    pub fn note_start(&self, owner: &Pubkey, venue: VenueId, at: i64) {
        self.state().starts.insert(key(owner, venue), at);
    }

    /// Records one round of readings (`None` = the venue couldn't be read, its last value
    /// stands). True when this round hit the limit.
    pub fn record(
        &self,
        owner: &Pubkey,
        readings: Vec<(VenueId, Option<f64>)>,
        now_ms: i64,
    ) -> bool {
        let day = day_start(now_ms);
        let mut s = self.state();
        s.unread = readings
            .iter()
            .filter(|r| r.1.is_none())
            .map(|r| r.0)
            .collect();
        let before = s.saved.clone();
        if s.saved.day != day {
            s.saved.day = day;
            s.saved.pnl.clear();
        }
        for (v, pnl) in readings {
            if let Some(pnl) = pnl {
                s.saved.pnl.insert(key(owner, v), pnl);
            }
        }
        let is_over = (s.saved.limit_usd).is_some_and(|l| s.saved.total(day) <= -l);
        let hit = is_over && s.saved.locked_day != Some(day);
        if hit {
            s.saved.locked_day = Some(day);
            s.saved.closing = s.saved.flatten.then(|| owner.to_string());
        }
        if s.saved != before
            && let Err(e) = self.save(&s.saved)
        {
            tracing::warn!(error = %e, "daily loss count not saved");
        }
        hit
    }

    pub fn has_closing(&self) -> bool {
        self.state().saved.closing.is_some()
    }

    /// Is everything `wallet` holds still to be closed?
    pub fn is_closing(&self, wallet: &str) -> bool {
        self.state().saved.closing.as_deref() == Some(wallet)
    }

    pub fn closing_ended(&self) {
        let mut s = self.state();
        s.saved.closing = None;
        if let Err(e) = self.save(&s.saved) {
            tracing::warn!(error = %e, "end of closing not saved");
        }
    }

    /// Past its day new positions may be open that the limit has nothing to do with: true when
    /// it gave up on one.
    pub fn drop_old_closing(&self, now_ms: i64) -> bool {
        let is_old = {
            let s = self.state();
            s.saved.closing.is_some() && s.saved.locked_day != Some(day_start(now_ms))
        };
        if is_old {
            self.closing_ended();
        }
        is_old
    }

    /// Venues whose oldest fills of today couldn't be had: counted as far as they go, and named.
    pub fn note_partial(&self, venues: Vec<VenueId>) {
        self.state().unread.extend(venues);
    }

    /// Refuses anything that can add risk while locked.
    pub fn check_open(&self, now_ms: i64) -> Result<()> {
        let s = self.status(now_ms);
        if s.unreadable {
            return Err(Error::Rejected {
                code: "loss_limit".into(),
                message: UNREADABLE.into(),
            });
        }
        if !s.locked {
            return Ok(());
        }
        Err(Error::Rejected {
            code: "loss_limit".into(),
            message: format!(
                "daily loss limit of ${} reached: only closing trades until 00:00 UTC",
                s.limit_usd.unwrap_or(0.0)
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOON: i64 = 20_000 * DAY_MS + DAY_MS / 2;

    fn guard(name: &str) -> LossGuard {
        let dir = std::env::temp_dir().join(format!("desk-guard-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        LossGuard::new(&dir).0
    }

    const ME: Pubkey = Pubkey([1; 32]);
    const OTHER: Pubkey = Pubkey([2; 32]);

    fn fill(pnl: f64, fee: f64, at: i64) -> Fill {
        Fill {
            id: "1".into(),
            venue: VenueId::Phoenix,
            symbol: "SOL".into(),
            side: OrderSide::Sell,
            price: 1.0,
            size: 1.0,
            fee_usd: fee,
            pnl_usd: Some(pnl),
            at,
            order_id: None,
            tx_sig: None,
        }
    }

    #[test]
    fn day_pnl_ignores_yesterday_and_open_pnl_carried_in() {
        let day = day_start(NOON);
        let fills = [fill(-30.0, 1.0, day), fill(-500.0, 1.0, day - 1)];
        // open PnL went from -20 to -35 today
        assert_eq!(day_pnl(&fills, day, -35.0, -20.0), -46.0);
        // Pacifica's PnL is after fees: they don't come off twice
        let pacifica = Fill {
            venue: VenueId::Pacifica,
            ..fill(-30.0, 1.0, day)
        };
        assert_eq!(day_pnl(&[pacifica], day, 0.0, 0.0), -30.0);
    }

    #[test]
    fn locks_at_the_limit_until_the_next_day() {
        let g = guard("lock");
        g.set(Some(100.0), false, NOON).unwrap();
        assert!(!g.record(&ME, vec![(VenueId::Phoenix, Some(-60.0))], NOON));
        assert!(g.check_open(NOON).is_ok());
        // the other venue pushes the total over; an unreadable one keeps its last value
        assert!(g.record(
            &ME,
            vec![(VenueId::Pacifica, Some(-40.0)), (VenueId::Phoenix, None)],
            NOON
        ));
        assert!(g.check_open(NOON).is_err());
        assert!(g.set(None, false, NOON).is_err() && g.set(Some(1e6), false, NOON).is_err());
        assert!(!g.is_watching(NOON));

        let restarted = LossGuard::new(g.path.parent().unwrap()).0;
        assert!(restarted.check_open(NOON).is_err());
        assert!(restarted.check_open(NOON + DAY_MS).is_ok());
        assert_eq!(restarted.status(NOON + DAY_MS).limit_usd, Some(100.0));
    }

    #[test]
    fn closing_is_due_once_a_day_and_survives_a_restart() {
        let g = guard("closing");
        let me = ME.to_string();
        g.set(Some(100.0), true, NOON).unwrap();
        assert!(!g.is_closing(&me));
        let over = || vec![(VenueId::Phoenix, Some(-150.0))];
        assert!(g.record(&ME, over(), NOON));
        let g = LossGuard::new(g.path.parent().unwrap()).0;
        assert!(g.is_closing(&me) && !g.is_closing(&OTHER.to_string()));
        assert!(!g.drop_old_closing(NOON));
        g.closing_ended();
        let g = LossGuard::new(g.path.parent().unwrap()).0;
        assert!(!g.record(&ME, over(), NOON + 1), "hit once a day");
        assert!(!g.has_closing());
        // the next day's is its own; one left from the day before is given up
        assert!(g.record(&ME, over(), NOON + DAY_MS));
        assert!(g.is_closing(&me) && g.drop_old_closing(NOON + 2 * DAY_MS));
        assert!(!g.has_closing());
        // not asked for
        let g = guard("closing-off");
        g.set(Some(100.0), false, NOON).unwrap();
        assert!(g.record(&ME, over(), NOON) && !g.has_closing());
    }

    #[test]
    fn says_when_the_day_was_joined_late() {
        let g = guard("late");
        let day = day_start(NOON);
        g.note_start(&ME, VenueId::Phoenix, day - 1);
        assert_eq!(g.status(NOON).counted_since, None);
        g.note_start(&ME, VenueId::Pacifica, day + 5);
        assert_eq!(g.status(NOON).counted_since, Some(day + 5));
        assert_eq!(g.status(NOON + DAY_MS).counted_since, None);
    }

    #[test]
    fn a_win_or_no_limit_never_locks() {
        let g = guard("free");
        assert!(!g.record(&ME, vec![(VenueId::Phoenix, Some(-1e9))], NOON));
        g.set(Some(100.0), false, NOON).unwrap();
        assert!(!g.record(&ME, vec![(VenueId::Phoenix, Some(100.0))], NOON));
        assert!(
            g.set(Some(0.0), false, NOON).is_err() && g.set(Some(f64::NAN), false, NOON).is_err()
        );
    }

    #[test]
    fn the_day_counts_every_wallet_and_survives_a_restart() {
        let g = guard("wallets");
        g.set(Some(100.0), true, NOON).unwrap();
        assert!(!g.record(&ME, vec![(VenueId::Phoenix, Some(-60.0))], NOON));
        g.forget_unread(); // wallet switched
        assert_eq!(g.status(NOON).pnl_usd, -60.0);
        let g = LossGuard::new(g.path.parent().unwrap()).0;
        assert_eq!(g.status(NOON).pnl_usd, -60.0);
        assert!(g.status(NOON).flatten);
        assert!(g.record(&OTHER, vec![(VenueId::Phoenix, Some(-40.0))], NOON));
        // a new day starts at zero
        let g = guard("wallets-2");
        g.set(Some(100.0), false, NOON).unwrap();
        g.record(&ME, vec![(VenueId::Phoenix, Some(-60.0))], NOON);
        assert!(!g.record(&OTHER, vec![(VenueId::Phoenix, Some(-60.0))], NOON + DAY_MS));
        assert_eq!(g.status(NOON + DAY_MS).pnl_usd, -60.0);
    }

    #[test]
    fn an_unreadable_limit_blocks_opening_until_it_is_set_again() {
        let g = guard("broken");
        g.set(Some(100.0), false, NOON).unwrap();
        std::fs::write(&g.path, b"{\"limit").unwrap();
        let (g, problem) = LossGuard::new(g.path.parent().unwrap());
        assert!(problem.is_some() && g.status(NOON).unreadable);
        assert!(g.check_open(NOON).is_err());
        g.set(None, false, NOON).unwrap();
        assert!(g.check_open(NOON).is_ok());
    }

    #[test]
    fn selling_a_spot_coin_opens_nothing() {
        let order = |symbol: &str, side| OrderRequest {
            client_id: "1".into(),
            symbol: symbol.into(),
            side,
            kind: desk_model::OrderKind::Market { slippage_bps: None },
            size: desk_model::Size::Base(1.into()),
            reduce_only: false,
            outcome: None,
            leverage: None,
            take_profit: None,
            stop_loss: None,
        };
        assert!(!opens(&order("@107", OrderSide::Sell)));
        assert!(!opens(&order("PURR/USDC", OrderSide::Sell)));
        assert!(opens(&order("@107", OrderSide::Buy)));
        // a perp sell is a short, a builder's too
        assert!(opens(&order("SOL", OrderSide::Sell)));
        assert!(opens(&order("xyz:TSLA", OrderSide::Sell)));
    }
}
