//! After a start: the stop-losses of orders that filled in part and ended while Desk was closed.
//! The order log says which orders had one, the venue what became of them (`restore_stops`).
//! Nothing here unlocks Desk or asks for Touch ID.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use desk_model::{Pubkey, SentStop, Signer, StopCheck, VenueId};
use desk_signer::TouchIdMode;

use crate::app::App;
use crate::order_log::{OrderAction, OrderLogEntry, OrderOutcomeKind};

const EVERY: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 5 });
const MAX_RETRY: Duration = Duration::from_secs(60);
/// Failed looks before the trader is told: a start without network is common.
const TELL_AFTER: u32 = 5;
const HL: VenueId = VenueId::Hyperliquid;

#[derive(Default)]
pub(crate) struct LostStops {
    /// The wallet `left` belongs to.
    owner: Option<Pubkey>,
    left: Vec<SentStop>,
    /// Client ids told as missing until Desk is unlocked.
    locked: HashSet<String>,
    tries: u32,
    next: Option<Instant>,
    is_log_told: bool,
}

/// Orders of the log whose stop-loss may be gone, newest first.
fn sent_stops(log: &[OrderLogEntry], wallet: &str) -> Vec<SentStop> {
    let mine = |e: &&OrderLogEntry| e.venue == HL && e.wallet.as_deref() == Some(wallet);
    // `restore` below writes one when an order needs no further look
    let settled: HashSet<&str> = (log.iter().filter(mine))
        .filter(|e| e.action == OrderAction::SetStops && e.outcome == OrderOutcomeKind::Accepted)
        .filter_map(|e| e.client_id.as_deref())
        .collect();
    (log.iter().filter(mine))
        .filter(|e| e.action == OrderAction::Place && e.outcome != OrderOutcomeKind::Refused)
        // filled whole at once: the venue started its stop
        .filter(|e| {
            !e.answer
                .as_deref()
                .unwrap_or_default()
                .starts_with("filled")
        })
        // lines of older versions name the stop in words only
        .filter(|e| e.stop_loss.is_some() || e.what.contains("stop-loss "))
        .filter_map(|e| {
            let client_id = e.client_id.clone()?;
            (!settled.contains(client_id.as_str())).then_some(SentStop {
                client_id,
                venue_order_id: e.venue_order_id.clone(),
                symbol: e.symbol.clone()?,
                stop_loss: e.stop_loss.clone(),
            })
        })
        .collect()
}

pub(crate) async fn run(app: Arc<App>) {
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        app.restore_stops().await;
    }
}

impl App {
    pub(crate) async fn restore_stops(&self) {
        let (Ok(venue), Ok(key), Ok(owner)) = (self.venue(HL), self.trade_key(HL), self.owner())
        else {
            return;
        };
        let mut s = self.lost_stops.lock().await;
        if s.owner != Some(owner) {
            let Some(log) = self.order_log.read().await else {
                if !std::mem::replace(&mut s.is_log_told, true) {
                    self.notice(
                        "The order log can't be read, so Desk can't check the stop-losses of \
                         orders that filled while it was closed. Check your Hyperliquid positions"
                            .into(),
                    );
                }
                return;
            };
            *s = LostStops {
                owner: Some(owner),
                left: sent_stops(&log, &owner.to_string()),
                ..LostStops::default()
            };
        }
        if s.left.is_empty() || s.next.is_some_and(|t| Instant::now() < t) {
            return;
        }
        // holds the wallet in use until the end
        let Ok(signer) = self.signer(key).await else {
            return;
        };
        if self.owner().ok() != s.owner {
            return;
        }
        let may_sign = self.keys().mode() != TouchIdMode::EveryTrade && !signer.is_locked();
        let ask: Vec<SentStop> = (s.left.iter())
            .filter(|e| may_sign || !s.locked.contains(&e.client_id))
            .cloned()
            .collect();
        if ask.is_empty() {
            return;
        }
        let signer = may_sign.then_some(&signer as &dyn Signer);
        let found = venue.restore_stops(&ask, signer).await;
        s.tries += 1;
        s.next = Some(Instant::now() + (RETRY * s.tries).min(MAX_RETRY));
        let mut again = HashSet::new();
        let mut unread = HashSet::new();
        for (id, check) in found {
            let symbol = (ask.iter().find(|e| e.client_id == id)).map(|e| e.symbol.as_str());
            let (is_set, told) = match check {
                StopCheck::Set(told) => (true, told),
                StopCheck::Missing(told) => (false, Some(told)),
                StopCheck::Locked(told) => {
                    if s.locked.insert(id.clone()) {
                        self.notice(told);
                    }
                    again.insert(id);
                    continue;
                }
                StopCheck::Later(why) => {
                    if let Some(why) = why.filter(|_| s.tries == TELL_AFTER)
                        && unread.insert(symbol)
                    {
                        self.notice(format!(
                            "Desk can't tell yet if an earlier {} order on Hyperliquid still has \
                             its stop-loss ({why}). Check the position; Desk keeps trying",
                            symbol.unwrap_or_default()
                        ));
                    }
                    again.insert(id);
                    continue;
                }
            };
            let what = "stop-loss of an order that filled in part".to_owned();
            let mut line =
                (self.order_log).draft(self.wallet_name(), HL, OrderAction::SetStops, symbol, what);
            line.named(&id);
            line.guarded(is_set, told.as_slice());
            told.into_iter().for_each(|t| self.notice(t));
        }
        let asked: HashSet<String> = ask.into_iter().map(|e| e.client_id).collect();
        (s.left).retain(|e| !asked.contains(&e.client_id) || again.contains(&e.client_id));
    }
}
