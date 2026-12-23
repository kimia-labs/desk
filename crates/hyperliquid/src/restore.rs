//! Stop-losses lost while Desk was closed: the venue drops an entry's stop when the entry ends
//! part-filled, and only a running Desk notices (see `guard`). A stop is set again only when the
//! fills show that the position is still the one the entry built; any doubt is told instead.

use std::collections::BTreeSet;

use desk_model::{Decimal, Error, Result, SentStop, Signer, StopCheck};
use serde_json::{Value, json};

use crate::guard::{self, CANT_SIGN};
use crate::{Hyperliquid, order, parse, unguarded};

type Found = Vec<(String, StopCheck)>;

fn sum<'a>(rows: impl Iterator<Item = &'a Value>) -> Decimal {
    rows.filter_map(|r| parse::dec(r, "sz")).sum()
}

/// The fills since the position was last flat or on the other side, and whether that moment is
/// among them. None: they don't lead to `held` (signed), a trade came between the two reads.
/// Goes by time only: the venue names no order for fills of the same millisecond.
fn since_open<'a>(fills: &'a Value, coin: &str, held: Decimal) -> Option<(Vec<&'a Value>, bool)> {
    let mut rows = vec![];
    let (mut opened, mut newest) = (None, None);
    for f in fills.as_array()?.iter().filter(|f| f["coin"] == coin) {
        let (at, start) = (f["time"].as_i64()?, parse::dec(f, "startPosition")?);
        if start.is_zero() || start.is_sign_positive() != held.is_sign_positive() {
            opened = opened.max(Some(at));
        }
        newest = newest.max(Some(at));
        rows.push((at, start, f));
    }
    let ends_at_held = |(at, start, f): &(i64, Decimal, &Value)| {
        let size = parse::dec(f, "sz").unwrap_or_default();
        let end = if f["side"] == "B" {
            start + size
        } else {
            start - size
        };
        Some(*at) == newest && end == held
    };
    if !rows.is_empty() && !rows.iter().any(ends_at_held) {
        return None;
    }
    rows.retain(|(at, ..)| Some(*at) >= opened);
    Some((
        rows.into_iter().map(|(.., f)| f).collect(),
        opened.is_some(),
    ))
}

impl Hyperliquid {
    pub(crate) async fn restore(&self, entries: &[SentStop], signer: Option<&dyn Signer>) -> Found {
        let _one = self.guarding.lock().await;
        let mut out = vec![];
        let mut fills = None;
        let coins: BTreeSet<&str> = entries.iter().map(|e| e.symbol.as_str()).collect();
        for coin in coins {
            let of_coin: Vec<_> = entries.iter().filter(|e| e.symbol == coin).collect();
            let done = self.restore_coin(coin, &of_coin, &mut fills, signer, &mut out);
            if let Err(e) = done.await {
                for x in of_coin {
                    if !out.iter().any(|(id, _)| *id == x.client_id) {
                        out.push((x.client_id.clone(), StopCheck::Later(Some(e.to_string()))));
                    }
                }
            }
        }
        out
    }

    async fn status_row(&self, user: &str, oid: &str) -> Result<Value> {
        self.info(json!({"type": "orderStatus", "user": user, "oid": oid}))
            .await
    }

    async fn restore_coin(
        &self,
        coin: &str,
        entries: &[&SentStop],
        fills: &mut Option<Value>,
        signer: Option<&dyn Signer>,
        out: &mut Found,
    ) -> Result<()> {
        let user = self.current_user()?;
        let perp = self.perp_state(&user, parse::dex_of(coin)).await?;
        let long = guard::held(&perp, &json!(coin), true);
        let short = guard::held(&perp, &json!(coin), false);
        let (is_long, held) = (!long.is_zero(), long.max(short));
        if held.is_zero() {
            return Ok(());
        }
        let fills = match fills {
            Some(f) => f,
            None => fills.insert(
                self.info(json!({"type": "userFills", "user": user}))
                    .await?,
            ),
        };
        let (life, has_opening) = since_open(fills, coin, long - short)
            .ok_or_else(|| Error::Other("its fills don't match the position yet".into()))?;
        let (entry_side, exit_side) = if is_long { ("B", "A") } else { ("A", "B") };
        let filled_by = |oid: &str| {
            sum((life.iter().copied()).filter(|f| {
                f["side"] == entry_side && f["oid"].as_u64().is_some_and(|o| o.to_string() == oid)
            }))
        };

        let open = self.open_rows(&user, Some(coin)).await?;
        let stops: Vec<&Value> = (open.iter().map(|(_, _, r)| r))
            .filter(|r| {
                parse::is_exit(r) && !parse::is_take_profit_row(r) && r["side"] == exit_side
            })
            .collect();
        let has_position_stop = stops.iter().any(|r| parse::is_position_exit(r));
        let of_guards = |entry: Option<u64>| {
            sum((stops.iter().copied()).filter(|r| guard::guarded_entry(r) == entry))
        };
        // whose they are can't be told
        let others = of_guards(None);
        let mut covered = sum(stops.iter().copied());

        for e in entries {
            let known = e.venue_order_id.as_deref().map(filled_by);
            if has_opening && known.is_some_and(|f| f.is_zero()) {
                continue;
            }
            // the venue never took an order without one
            let Ok(cloid) = order::cloid(&e.client_id) else {
                continue;
            };
            let v = self.status_row(&user, &cloid).await?;
            let row = &v["order"]["order"];
            let status = v["order"]["status"].as_str().unwrap_or_default();
            let entry = row["oid"].as_u64();
            let (fill, is_sure) = match entry.filter(|_| v["status"] == "order") {
                Some(oid) => {
                    if status == "filled" || row["side"] != entry_side {
                        continue;
                    }
                    if matches!(status, "open" | "triggered") {
                        if !self.guards().follows(oid) {
                            out.push((e.client_id.clone(), StopCheck::Later(None)));
                        }
                        continue;
                    }
                    let here = filled_by(&oid.to_string());
                    let said = guard::filled(row);
                    // ended early yet nothing left: the size can't be trusted
                    let is_whole = parse::dec(row, "origSz").is_some_and(|s| said >= s);
                    if here.is_zero() && (has_opening || said.is_zero()) {
                        continue;
                    }
                    let fill = if is_whole { here } else { here.max(said) };
                    (fill, !here.is_zero())
                }
                // the venue no longer knows the order, but shows its fills
                None => match known.filter(|f| !f.is_zero()) {
                    Some(f) => (f, false),
                    None => continue,
                },
            };
            let entry = entry.unwrap_or_default();
            let mut is_there = has_position_stop || covered >= held;
            for leg in [1, 2] {
                if is_there || !is_sure {
                    break;
                }
                // set before: the trader may have removed it since. Not so when the venue did
                let v = self
                    .status_row(&user, &guard::leg_id(entry, leg, fill))
                    .await?;
                let s = v["order"]["status"].as_str().unwrap_or_default();
                is_there = v["status"] == "order"
                    && s != "scheduledCancel"
                    && !s.to_lowercase().ends_with("rejected");
            }
            let need = fill - of_guards(Some(entry));
            let gap = held - covered;
            if is_there || is_sure && need <= Decimal::ZERO {
                out.push((e.client_id.clone(), StopCheck::Set(None)));
                continue;
            }
            let about = format!(
                "Hyperliquid filled {} {coin} of an order that ended before Desk could set its stop-loss.",
                fill.normalize()
            );
            let is_clear = is_sure && (others.is_zero() || gap <= need);
            let checked = match &e.stop_loss {
                _ if !is_clear => StopCheck::Missing(format!(
                    "{about} Part of the position may have NO stop-loss: check it now"
                )),
                None => StopCheck::Missing(format!(
                    "{about} That part has NO stop-loss, and its level is not on record: set one now"
                )),
                Some(level) => {
                    let m = self.meta(coin).await?;
                    let mark = self.mark(&m).await?;
                    let at = level.trigger_price;
                    let size = need.min(gap);
                    let is_past = if is_long { mark <= at } else { mark >= at };
                    match signer {
                        _ if is_past => StopCheck::Missing(format!(
                            "{about} That part has NO stop-loss, and the price is already past its \
                             level of {at}: close it or set a new stop now"
                        )),
                        None => StopCheck::Locked(format!(
                            "{about} {}",
                            unguarded(true, &Error::Signer(CANT_SIGN.into()))
                        )),
                        Some(signer) => {
                            let id = Some(guard::leg_id(entry, 2, fill));
                            let placed = async {
                                let leg = order::exit(&m, !is_long, size, level, "sl", id)?;
                                self.place_exits(vec![leg], "na", signer).await
                            };
                            match placed.await {
                                Ok(()) => {
                                    covered += size;
                                    self.guards().set_done(entry, fill);
                                    StopCheck::Set(Some(format!(
                                        "{about} Its stop-loss at {at} is set now for {} {coin}; \
                                         a take-profit it had is not",
                                        size.normalize()
                                    )))
                                }
                                // nothing landed
                                Err(
                                    e @ (Error::Network(_)
                                    | Error::Timeout
                                    | Error::RateLimited { .. }),
                                ) => StopCheck::Later(Some(e.to_string())),
                                Err(e @ Error::Signer(_)) => {
                                    StopCheck::Locked(format!("{about} {}", unguarded(true, &e)))
                                }
                                Err(e) => {
                                    StopCheck::Missing(format!("{about} {}", unguarded(true, &e)))
                                }
                            }
                        }
                    }
                }
            };
            out.push((e.client_id.clone(), checked));
        }
        Ok(())
    }
}
