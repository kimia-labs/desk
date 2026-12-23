//! Money in and out. The venues' own lists, and a record of every deposit, withdrawal and wallet
//! send Desk made (`transfers.json`), kept because Pacifica's list has no transaction ids and the
//! chain keeps no list of sends.
//!
//! An unknown result stays `sent` here and is looked up on the chain later, never sent again.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use desk_model::{Decimal, Error, Result, VenueId};
use desk_phoenix::tx::{Landed, Rpc, after_expiry};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::app::{App, unix_ms};
use crate::dto::VenueTransfers;
use crate::files;
use crate::history::farthest_back;
use crate::order_log::clean;

const FILE: &str = "transfers.json";
/// Longer than a send waits for its confirmation.
const STILL_SENDING_MS: i64 = crate::spot::CONFIRM_TIMEOUT.as_millis() as i64 + 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MoveKind {
    Deposit,
    Withdrawal,
    /// From the wallet to another address.
    Send,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MoveStatus {
    /// Went out; whether it arrived isn't known.
    Sent,
    /// Confirmed on Solana, or taken by a venue that gives no transaction id.
    Done,
    /// Nothing moved.
    Failed,
}

/// One deposit, withdrawal or send Desk made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OwnMove {
    pub id: String,
    pub owner: String,
    pub kind: MoveKind,
    /// None for a send.
    pub venue: Option<VenueId>,
    /// "SOL", "USDC" or a mint.
    pub asset: String,
    /// Always positive.
    pub amount: f64,
    /// Where a send went.
    pub to: Option<String>,
    /// Unix ms.
    pub at: i64,
    pub status: MoveStatus,
    /// Solana signature.
    pub tx: Option<String>,
    /// Why it failed.
    pub note: Option<String>,
    /// Block height after which `tx` can't land any more.
    #[ts(type = "number | null")]
    pub last_valid: Option<u64>,
}

pub struct Moves {
    path: PathBuf,
    writing: Mutex<()>,
}

impl Moves {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join(FILE),
            writing: Mutex::default(),
        }
    }

    fn read(&self) -> Result<Vec<OwnMove>> {
        match std::fs::read(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            r => r
                .map_err(|e| e.to_string())
                .and_then(|raw| serde_json::from_slice(&raw).map_err(|e| e.to_string()))
                .map_err(|e| Error::Other(format!("The saved transfers can't be read: {e}"))),
        }
    }

    fn change(&self, f: impl FnOnce(&mut Vec<OwnMove>)) -> Result<()> {
        let _one = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.read()?;
        f(&mut all);
        files::save(&self.path, &all)
            .map_err(|e| Error::Other(format!("The transfer can't be recorded: {e}")))
    }

    /// Before anything is sent. A send must not go out when this fails.
    pub fn add(&self, m: OwnMove) -> Result<()> {
        self.change(|all| all.push(m))
    }

    /// True when the outcome is news: it wasn't settled before.
    pub fn settle(
        &self,
        id: &str,
        status: MoveStatus,
        tx: Option<String>,
        note: Option<String>,
    ) -> bool {
        let mut is_news = false;
        let set = self.change(|all| {
            if let Some(m) = all.iter_mut().find(|m| m.id == id) {
                is_news = m.status == MoveStatus::Sent && status != MoveStatus::Sent;
                m.status = status;
                m.tx = tx.or(m.tx.take());
                m.note = note;
            }
        });
        if let Err(e) = set {
            tracing::warn!(error = %e, "transfer outcome not recorded");
            return false;
        }
        is_news
    }

    pub fn forget(&self, id: &str) {
        if let Err(e) = self.change(|all| all.retain(|m| m.id != id)) {
            tracing::warn!(error = %e, "transfer that never went out still on record");
        }
    }

    /// Newest first.
    pub fn of(&self, owner: &str) -> Result<Vec<OwnMove>> {
        let mut all = self.read()?;
        all.retain(|m| m.owner == owner);
        all.sort_by_key(|m| std::cmp::Reverse(m.at));
        Ok(all)
    }
}

/// `Error::Unknown` of a sent transaction starts with its signature.
fn sig_in(e: &Error) -> Option<String> {
    let Error::Unknown(m) = e else { return None };
    let word = m.split([':', ' ']).next()?;
    let is_sig = (80..=88).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_alphanumeric());
    is_sig.then(|| word.to_owned())
}

/// What became of a sent transaction. None: can't be said yet.
async fn outcome(rpc: &Rpc, m: &OwnMove) -> Result<Option<(MoveStatus, Option<String>)>> {
    let Some(sig) = &m.tx else { return Ok(None) };
    let landed = match rpc.status(sig).await? {
        Some((err, conf)) if conf != "processed" => {
            if err.is_null() {
                Landed::Ok
            } else {
                Landed::Failed(err)
            }
        }
        _ => match m.last_valid {
            Some(last) if rpc.block_height().await? > last => after_expiry(rpc, sig).await?,
            _ => return Ok(None),
        },
    };
    Ok(Some(match landed {
        Landed::Ok => (MoveStatus::Done, None),
        Landed::Failed(e) => (MoveStatus::Failed, Some(format!("Failed on Solana: {e}"))),
        Landed::Expired => (
            MoveStatus::Failed,
            Some("It never reached Solana and can't any more. Nothing moved".into()),
        ),
    }))
}

/// Second: the ones whose outcome is news.
async fn settle_open(
    moves: &Moves,
    rpc: &Rpc,
    owner: &str,
) -> Result<(Vec<OwnMove>, Vec<OwnMove>)> {
    let mut news = vec![];
    for m in moves.of(owner)? {
        // a young one is still being waited for by the call that sent it
        if m.status != MoveStatus::Sent || unix_ms() - m.at < STILL_SENDING_MS {
            continue;
        }
        match outcome(rpc, &m).await {
            Ok(Some((status, note))) => {
                if moves.settle(&m.id, status, None, note.clone()) {
                    news.push(OwnMove { status, note, ..m });
                }
            }
            Ok(None) => {}
            Err(e) => tracing::debug!(error = %e, "transfer not checked"),
        }
    }
    Ok((moves.of(owner)?, news))
}

impl App {
    /// Records a venue deposit or withdrawal around `run`. The record failing stops nothing: the
    /// venue lists it too. `tx`: the signature in the answer.
    pub(crate) async fn recorded<T>(
        &self,
        kind: MoveKind,
        venue: VenueId,
        asset: &str,
        amount: Decimal,
        run: impl Future<Output = Result<T>>,
        tx: impl Fn(&T) -> Option<String>,
    ) -> Result<T> {
        let id = desk_engine::pair::new_id();
        let added = self.owner().and_then(|owner| {
            self.moves.add(OwnMove {
                id: id.clone(),
                owner: owner.to_string(),
                kind,
                venue: Some(venue),
                asset: asset.into(),
                amount: amount.to_string().parse().unwrap_or_default(),
                to: None,
                at: unix_ms(),
                status: MoveStatus::Sent,
                tx: None,
                note: None,
                last_valid: None,
            })
        });
        if let Err(e) = added {
            tracing::warn!(error = %e, "transfer not recorded");
        }
        let out = run.await;
        match &out {
            Ok(v) => {
                self.moves.settle(&id, MoveStatus::Done, tx(v), None);
            }
            Err(Error::Signer(_)) => self.moves.forget(&id),
            Err(e) => {
                let status = match e {
                    Error::Unknown(_) => MoveStatus::Sent,
                    _ => MoveStatus::Failed,
                };
                (self.moves).settle(&id, status, sig_in(e), Some(clean(&e.to_string())));
            }
        }
        out
    }

    /// What Desk itself moved for the connected wallet, newest first. Looks up the ones whose
    /// result isn't known yet.
    pub async fn own_transfers(&self) -> Result<Vec<OwnMove>> {
        let owner = self.owner()?.to_string();
        let rpc = Rpc::new(&crate::rpc_url());
        let (all, news) = settle_open(&self.moves, &rpc, &owner).await?;
        for m in news.iter().filter(|m| m.kind == MoveKind::Send) {
            let what = format!(
                "Your send of {} {} to {}",
                m.amount,
                m.asset,
                m.to.as_deref().unwrap_or_default()
            );
            self.notice(match &m.note {
                None => format!("{what} arrived"),
                Some(why) => format!("{what} did not go through. {why}"),
            });
        }
        Ok(all)
    }

    /// What every perp venue lists for the connected wallet, from Desk or not.
    pub async fn venue_transfers(&self) -> Result<Vec<VenueTransfers>> {
        let owner = self.owner()?;
        let mut out = vec![];
        for venue in self.perp_venues() {
            let v = self.venue(venue)?.clone();
            let (from, rows) = farthest_back(|since| v.transfers(&owner, since)).await;
            let (transfers, problem) = match rows {
                Ok(rows) => (rows, None),
                Err(Error::NotOnboarded) => (vec![], None),
                Err(e) => (vec![], Some(e.to_string())),
            };
            out.push(VenueTransfers {
                venue,
                transfers,
                from,
                problem,
            });
        }
        if self.owner()? != owner {
            return Err(Error::Other("the wallet changed, open this again".into()));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::spot::fake_rpc;

    fn sent(id: &str, last_valid: Option<u64>) -> OwnMove {
        OwnMove {
            id: id.into(),
            owner: "me".into(),
            kind: MoveKind::Send,
            venue: None,
            asset: "SOL".into(),
            amount: 1.0,
            to: Some("you".into()),
            at: 5,
            status: MoveStatus::Sent,
            tx: Some("s1g".into()),
            note: None,
            last_valid,
        }
    }

    fn moves(name: &str) -> Moves {
        let dir = std::env::temp_dir().join(format!("desk-moves-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Moves::new(&dir)
    }

    #[tokio::test]
    async fn an_unknown_send_is_settled_from_the_chain_and_never_guessed() {
        let status = |v: Value| json!({ "value": [v] });
        let seen = |err: Value| status(json!({"err": err, "confirmationStatus": "finalized"}));
        let gone = status(Value::Null);
        for (answer, height, last_valid, want) in [
            (seen(Value::Null), 0, Some(100), MoveStatus::Done),
            (seen(json!("Broke")), 0, Some(100), MoveStatus::Failed),
            (gone.clone(), 100, Some(100), MoveStatus::Sent),
            (gone.clone(), 101, Some(100), MoveStatus::Failed),
            // can't be ruled out without the height
            (gone, 9_999, None, MoveStatus::Sent),
        ] {
            let m = moves("settle");
            m.add(sent("a", last_valid)).unwrap();
            let rpc = fake_rpc(&[
                ("getSignatureStatuses", answer),
                ("getBlockHeight", json!(height)),
            ]);
            let (got, news) = settle_open(&m, &rpc, "me").await.unwrap();
            assert_eq!(got[0].status, want);
            assert_eq!(news.len(), usize::from(want != MoveStatus::Sent));
            assert!(settle_open(&m, &rpc, "me").await.unwrap().1.is_empty());
            assert_eq!(m.of("me").unwrap()[0].status, want, "kept on disk");
            assert!(m.of("other").unwrap().is_empty());
        }
    }

    #[test]
    fn an_unreadable_record_refuses_a_send() {
        let m = moves("broken");
        std::fs::write(&m.path, "{").unwrap();
        assert!(m.add(sent("a", None)).is_err());
    }

    #[test]
    fn the_signature_is_read_from_an_unknown_result() {
        let sig = desk_model::Signature([7; 64]).to_base58();
        let e = Error::Unknown(format!("{sig}: not confirmed in 90s"));
        assert_eq!(sig_in(&e), Some(sig.clone()));
        assert_eq!(sig_in(&Error::Unknown("timed out".into())), None);
        assert_eq!(sig_in(&Error::Other(sig)), None);
    }
}
