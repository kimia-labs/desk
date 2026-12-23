//! The venue starts an entry's take-profit / stop-loss only once ALL of it filled, and drops them
//! when the rest is cancelled. Until then the filled part gets exits of its own ("guards"), known
//! by a client id that names the entry. Each account read is checked against what was done.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use desk_model::{Decimal, Error, Result, Signer, TpSl};
use rust_decimal::prelude::ToPrimitive;
use serde_json::{Value, json};

use crate::{Hyperliquid, order, parse, unguarded};

const RETRY: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 5_000 });
/// Checks of an entry that left the list without a clear end, before giving up on it.
const MAX_CHECKS: u8 = 5;
const MARK: &str = "0x6b696d69";
pub(crate) const CANT_SIGN: &str =
    "Desk can't sign on its own while it is locked or asks for every trade";

/// A stable id per entry, leg and size: a repeat can't be placed twice.
fn guard_id(entry: u64, kind: &str, size: Decimal) -> String {
    leg_id(entry, u8::from(kind == "sl"), size)
}

/// `leg`: 0 take-profit, 1 stop-loss, 2 stop-loss set after a restart.
pub(crate) fn leg_id(entry: u64, leg: u8, size: Decimal) -> String {
    let units = (size * Decimal::from(1_000_000)).to_u64().unwrap_or(0) & 0xff_ffff;
    format!("{MARK}{leg:02x}{units:06x}{entry:016x}")
}

/// The entry a guard row belongs to.
pub(crate) fn guarded_entry(row: &Value) -> Option<u64> {
    let id = row["cloid"].as_str()?.strip_prefix(MARK)?;
    u64::from_str_radix(id.get(8..)?, 16).ok()
}

fn leg_kind(row: &Value) -> &'static str {
    if parse::is_take_profit_row(row) {
        "tp"
    } else {
        "sl"
    }
}

fn children(entry: &Value) -> &[Value] {
    entry["children"].as_array().map_or(&[], Vec::as_slice)
}

pub(crate) fn filled(entry: &Value) -> Decimal {
    let size = parse::dec(entry, "origSz").unwrap_or_default();
    size - parse::dec(entry, "sz").unwrap_or(size)
}

/// An entry's fill and the exits it needs.
pub(crate) struct Fill<'a> {
    pub entry: u64,
    pub coin: &'a str,
    /// The exits buy: the entry was a sell.
    pub buy: bool,
    pub filled: Decimal,
    /// What the exits close: the fill, or what is left of the position.
    pub size: Decimal,
    pub legs: Vec<(TpSl, &'static str)>,
}

impl<'a> Fill<'a> {
    pub fn of_row(entry: u64, row: &'a Value, filled: Decimal, size: Decimal) -> Self {
        Self {
            entry,
            coin: row["coin"].as_str().unwrap_or_default(),
            buy: row["side"] == "A",
            filled,
            size,
            legs: (children(row).iter())
                .filter_map(|c| Some((parse::exit_level(c)?, leg_kind(c))))
                .collect(),
        }
    }

    pub fn has_stop(&self) -> bool {
        self.legs.iter().any(|(_, kind)| *kind == "sl")
    }
}

#[derive(Default)]
pub(crate) struct Guards {
    /// Open entries that carry a take-profit / stop-loss.
    seen: HashMap<u64, Value>,
    /// The size an entry's exits were set for. Never redone: the trader may have removed them.
    done: HashMap<u64, Decimal>,
    /// Entries that ended and need nothing more.
    over: HashSet<u64>,
    checks: HashMap<u64, u8>,
    failed: HashMap<u64, Instant>,
    told: HashSet<u64>,
    /// Positions of the last read.
    perp: Value,
    due: Vec<Due>,
}

#[derive(Clone)]
enum Due {
    /// Part of an open entry filled; the size is what is held of it.
    Grew(u64, Value, Decimal),
    /// An entry left the open orders.
    Gone(u64),
}

impl Guards {
    /// Works out what an account read asks for.
    pub fn plan(&mut self, perp: &Value, orders: &Value) {
        self.due.clear();
        self.perp = perp.clone();
        let rows = || orders.as_array().into_iter().flatten();
        let open: HashSet<u64> = rows().filter_map(|r| r["oid"].as_u64()).collect();
        for r in rows().filter(|r| !children(r).is_empty()) {
            let Some(oid) = r["oid"].as_u64() else {
                continue;
            };
            self.seen.insert(oid, r.clone());
            // a position read older than the fill is smaller: the next read asks for the rest
            let size = filled(r).min(held(perp, &r["coin"], r["side"] == "B"));
            if size > self.done.get(&oid).copied().unwrap_or_default() {
                self.due.push(Due::Grew(oid, r.clone(), size));
            }
        }
        let known = self
            .seen
            .keys()
            .copied()
            .chain(rows().filter_map(guarded_entry));
        let gone: HashSet<u64> = known
            .filter(|oid| !open.contains(oid) && !self.over.contains(oid))
            .collect();
        self.due.extend(gone.into_iter().map(Due::Gone));
        let failed = &self.failed;
        self.due.retain(|d| {
            let (Due::Grew(oid, ..) | Due::Gone(oid)) = d;
            failed.get(oid).is_none_or(|at| at.elapsed() >= RETRY)
        });
    }

    /// The account reads follow this entry, so its end won't be missed.
    pub fn follows(&self, entry: u64) -> bool {
        self.seen.contains_key(&entry)
    }

    pub fn set_done(&mut self, entry: u64, size: Decimal) {
        self.done.insert(entry, size);
    }

    fn end(&mut self, entry: u64) {
        self.over.insert(entry);
        self.seen.remove(&entry);
    }
}

/// Size held on `coin` in that direction.
pub(crate) fn held(perp: &Value, coin: &Value, is_long: bool) -> Decimal {
    let rows = perp["assetPositions"].as_array().into_iter().flatten();
    rows.map(|r| &r["position"])
        .filter(|p| p["coin"] == *coin)
        .find_map(|p| parse::dec(p, "szi"))
        .filter(|s| s.is_sign_positive() == is_long)
        .unwrap_or_default()
        .abs()
}

impl Hyperliquid {
    pub(crate) fn guards(&self) -> std::sync::MutexGuard<'_, Guards> {
        self.guards.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn has_due_guards(&self) -> bool {
        !self.guards().due.is_empty()
    }

    /// `rows`: the coin's open orders, None when there can't be a guard yet. New exits go in
    /// before the smaller ones they replace come out.
    pub(crate) async fn guard(
        &self,
        fill: &Fill<'_>,
        rows: Option<&[(u64, u64, Value)]>,
        signer: &dyn Signer,
    ) -> Result<()> {
        let _one = self.guarding.lock().await;
        let done = self.guards().done.get(&fill.entry).copied();
        if done.is_some_and(|d| d >= fill.size) {
            return Ok(());
        }
        let m = self.meta(fill.coin).await?;
        let same = |r: &Value, kind: &str| {
            parse::is_exit(r) && leg_kind(r) == kind && (r["side"] == "B") == fill.buy
        };
        let mine = |r: &Value| guarded_entry(r) == Some(fill.entry);
        let rows = rows.unwrap_or_default();
        let covers = |r: &Value| {
            parse::is_position_exit(r)
                || mine(r) && parse::dec(r, "sz").is_some_and(|s| s >= fill.size)
        };
        let missing: Vec<_> = (fill.legs.iter())
            .filter(|(_, kind)| !rows.iter().any(|(_, _, r)| same(r, kind) && covers(r)))
            .collect();
        if !missing.is_empty() {
            let legs = (missing.iter())
                .map(|(level, kind)| {
                    let id = guard_id(fill.entry, kind, fill.size);
                    order::exit(&m, fill.buy, fill.size, level, kind, Some(id))
                })
                .collect::<Result<_>>()?;
            self.place_exits(legs, "na", signer).await?;
        }
        // 0: the venue named no order
        if fill.entry != 0 {
            self.guards().set_done(fill.entry, fill.size);
        }
        let old: Vec<_> = (rows.iter())
            .filter(|(_, _, r)| mine(r) && missing.iter().any(|(_, kind)| same(r, kind)))
            .map(|(asset, oid, _)| (*asset, *oid))
            .collect();
        // reduce-only, so a leftover can't open anything
        if let Err(e) = self.cancel(&old, signer).await {
            tracing::warn!(%e, "hyperliquid: smaller exits not removed");
        }
        Ok(())
    }

    /// Does what the last account read asked for. Returns what the trader must be told.
    pub(crate) async fn run_guards(&self, signer: Option<&dyn Signer>) -> Vec<String> {
        let due = std::mem::take(&mut self.guards().due);
        let mut out = vec![];
        for d in due {
            let (Due::Grew(oid, ..) | Due::Gone(oid)) = d;
            let done = match &d {
                Due::Grew(_, row, held) => {
                    let fill = Fill::of_row(oid, row, filled(row), *held);
                    self.guard_fill(&fill, signer).await
                }
                Due::Gone(_) => self.settle_gone(oid, signer).await,
            };
            let mut g = self.guards();
            match done {
                Ok(()) => {
                    g.failed.remove(&oid);
                    g.told.remove(&oid);
                }
                Err(message) => {
                    g.failed.insert(oid, Instant::now());
                    if let Some(m) = message.filter(|_| g.told.insert(oid)) {
                        out.push(m);
                    }
                }
            }
        }
        out
    }

    /// `Err(None)`: try again later, nothing to say yet.
    async fn guard_fill(
        &self,
        fill: &Fill<'_>,
        signer: Option<&dyn Signer>,
    ) -> std::result::Result<(), Option<String>> {
        let placed = async {
            let signer = signer.ok_or_else(|| Error::Signer(CANT_SIGN.into()))?;
            let rows = self
                .open_rows(&self.current_user()?, Some(fill.coin))
                .await?;
            self.guard(fill, Some(&rows), signer).await
        };
        placed.await.map_err(|e| {
            let what = unguarded(fill.has_stop(), &e);
            Some(format!(
                "Hyperliquid filled {} {} of an open order. {what}",
                fill.filled.normalize(),
                fill.coin
            ))
        })
    }

    /// An entry left the open orders: filled (its own exits are live, so the guards go), or ended
    /// part-filled (the guards must hold all of the fill).
    async fn settle_gone(
        &self,
        entry: u64,
        signer: Option<&dyn Signer>,
    ) -> std::result::Result<(), Option<String>> {
        let later = |_: Error| None;
        let user = self.current_user().map_err(later)?;
        let v = self
            .info(json!({"type": "orderStatus", "user": user, "oid": entry}))
            .await
            .map_err(later)?;
        let row = &v["order"]["order"];
        let filled = filled(row);
        let is_live = matches!(v["order"]["status"].as_str(), Some("open" | "triggered"));
        let seen = self.guards().seen.get(&entry).cloned();
        if v["status"] != "order" {
            return self.give_up_later(entry, None);
        }
        if v["order"]["status"] == "filled" {
            return self.drop_guards(entry, &user, row, signer).await;
        }
        let whole = parse::dec(row, "origSz").is_some_and(|size| filled >= size);
        // ended early yet nothing left: the size can't be trusted
        if is_live || whole {
            return self.give_up_later(entry, seen.as_ref());
        }
        if let Some(seen) = seen.filter(|_| !filled.is_zero()) {
            let held = held(&self.guards().perp, &seen["coin"], seen["side"] == "B");
            // closed already, or read before the fill
            if held.is_zero() {
                return self.give_up_later(entry, None);
            }
            let fill = Fill::of_row(entry, &seen, filled, filled.min(held));
            self.guard_fill(&fill, signer).await?;
            if held < filled {
                return self.give_up_later(entry, None);
            }
        }
        self.guards().end(entry);
        Ok(())
    }

    fn give_up_later(
        &self,
        entry: u64,
        seen: Option<&Value>,
    ) -> std::result::Result<(), Option<String>> {
        let mut g = self.guards();
        let checks = g.checks.entry(entry).or_default();
        *checks += 1;
        if *checks < MAX_CHECKS {
            return Err(None);
        }
        g.end(entry);
        let coin = seen.and_then(|r| r["coin"].as_str());
        Err(coin.map(|coin| {
            format!("Hyperliquid ended your {coin} order but doesn't show how much filled. Check that the position has a stop-loss")
        }))
    }

    /// Cancels the guards of a filled entry, each only once the entry's own exit is there.
    async fn drop_guards(
        &self,
        entry: u64,
        user: &str,
        row: &Value,
        signer: Option<&dyn Signer>,
    ) -> std::result::Result<(), Option<String>> {
        let _one = self.guarding.lock().await;
        let rows = self.open_rows(user, row["coin"].as_str());
        let rows = rows.await.map_err(|_| None)?;
        let (mine, others): (Vec<_>, Vec<_>) = (rows.iter())
            .filter(|(_, _, r)| parse::is_exit(r))
            .partition(|(_, _, r)| guarded_entry(r) == Some(entry));
        let has_own = |g: &Value| {
            others.iter().any(|(_, _, r)| {
                leg_kind(r) == leg_kind(g)
                    && r["side"] == g["side"]
                    && parse::dec(r, "triggerPx") == parse::dec(g, "triggerPx")
                    && parse::dec(r, "sz") >= parse::dec(g, "sz")
            })
        };
        let ids: Vec<_> = (mine.iter())
            .filter(|(_, _, r)| has_own(r))
            .map(|(asset, oid, _)| (*asset, *oid))
            .collect();
        let left = mine.len() - ids.len();
        if !ids.is_empty() {
            let signer = signer.ok_or(None)?;
            let (_, refused) = self.cancel(&ids, signer).await.map_err(|_| None)?;
            if refused.is_some() {
                return Err(None);
            }
        }
        // its own exits can take a moment; without them the guards stay
        if left > 0 {
            return self.give_up_later(entry, None);
        }
        self.guards().end(entry);
        Ok(())
    }
}
