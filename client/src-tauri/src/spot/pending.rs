//! Swaps that were signed and not settled yet, kept on disk from before the send until the UI has
//! journaled the outcome: an unconfirmed swap, or a crash in between, never loses the trade.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::*;
use crate::dto::{SwapCheck, SwapOutcome};

const FILE: &str = "swaps.json";
/// The file is read, changed and written back as a whole.
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Pending {
    pub owner: String,
    pub quote: SpotQuote,
    pub sig: String,
    pub last_valid: u64,
    /// Unix ms.
    pub sent_at: i64,
    /// By a spot order or copy trading: the window doesn't know it yet.
    #[serde(default)]
    pub auto: bool,
}

/// Quote ids of automatic swaps `execute` is still waiting on.
static BUSY: Mutex<Vec<String>> = Mutex::new(vec![]);

pub(super) struct Busy(String);

impl Busy {
    pub fn new(quote_id: &str) -> Self {
        BUSY.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(quote_id.into());
        Self(quote_id.into())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        (BUSY.lock().unwrap_or_else(|e| e.into_inner())).retain(|id| *id != self.0);
    }
}

pub(super) struct Book {
    path: PathBuf,
    pub is_auto: bool,
}

/// True when the swap of this quote was signed and its end isn't journaled yet, or can't be read.
pub(crate) fn is_on_record(app: &App, quote_id: &str) -> bool {
    let all = Book::new(app.data_dir()).read();
    all.map_or(true, |all| all.iter().any(|p| p.quote.quote_id == quote_id))
}

impl Book {
    pub fn new(dir: &Path) -> Self {
        Self {
            path: dir.join(FILE),
            is_auto: false,
        }
    }

    pub fn auto(dir: &Path) -> Self {
        Self {
            is_auto: true,
            ..Self::new(dir)
        }
    }

    fn read(&self) -> Result<Vec<Pending>> {
        match std::fs::read(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            r => r
                .map_err(|e| e.to_string())
                .and_then(|raw| serde_json::from_slice(&raw).map_err(|e| e.to_string()))
                .map_err(|e| Error::Other(format!("unconfirmed swaps unreadable: {e}"))),
        }
    }

    fn change(&self, f: impl FnOnce(&mut Vec<Pending>)) -> Result<()> {
        let _held = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.read()?;
        f(&mut all);
        let tmp = self.path.with_extension("json.tmp");
        serde_json::to_vec(&all)
            .map_err(std::io::Error::other)
            .and_then(|raw| std::fs::write(&tmp, raw))
            .and_then(|()| std::fs::rename(&tmp, &self.path))
            .map_err(|e| Error::Other(format!("unconfirmed swaps not saved: {e}")))
    }

    /// Before the send; an error means nothing may be sent.
    pub fn add(&self, p: Pending) -> Result<()> {
        self.change(|all| all.push(p))
    }

    pub fn remove(&self, quote_ids: &[String]) -> Result<()> {
        self.change(|all| all.retain(|p| !quote_ids.contains(&p.quote.quote_id)))
    }

    pub fn of(&self, owner: &str) -> Result<Vec<Pending>> {
        let _held = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        Ok((self.read()?.into_iter())
            .filter(|p| p.owner == owner)
            .collect())
    }
}

/// What became of a sent swap. `Dropped` only when it failed on-chain or can never land any more.
async fn check(rpc: &Rpc, p: &Pending) -> Result<SwapCheck> {
    let done = |outcome, result| SwapCheck {
        quote: p.quote.clone(),
        sent_at: p.sent_at,
        tx_signature: p.sig.clone(),
        outcome,
        result,
        auto: p.auto,
    };
    let landed = match rpc.status(&p.sig).await? {
        Some((err, conf)) if conf != "processed" => {
            if err.is_null() {
                Landed::Ok
            } else {
                Landed::Failed(err)
            }
        }
        _ if rpc.block_height().await? > p.last_valid => after_expiry(rpc, &p.sig).await?,
        _ => return Ok(done(SwapOutcome::Pending, None)),
    };
    if !matches!(landed, Landed::Ok) {
        return Ok(done(SwapOutcome::Dropped, None));
    }
    let (result, fee_usd) = settle(rpc, &p.quote, &p.owner, &p.sig).await;
    let result = SentOrder {
        result,
        latency_ms: None,
        fee_usd,
    };
    Ok(done(SwapOutcome::Filled, Some(result)))
}

/// Forgets the swaps the UI has journaled (`recorded`: quote ids), then looks up the rest of this
/// wallet's. One that can't be read now stays pending.
pub async fn unconfirmed(app: &App, recorded: &[String]) -> Result<Vec<SwapCheck>> {
    let owner = app.owner()?.to_string();
    let book = Book::new(app.data_dir());
    if !recorded.is_empty() {
        book.remove(recorded)?;
    }
    let rpc = Rpc::new(&crate::rpc_url());
    let mut out = vec![];
    for p in book.of(&owner)? {
        // `execute` is still waiting on this one itself; the window gets the answer of its own
        let is_busy = match p.auto {
            true => (BUSY.lock().unwrap_or_else(|e| e.into_inner())).contains(&p.quote.quote_id),
            false => {
                crate::app::unix_ms() - p.sent_at < CONFIRM_TIMEOUT.as_millis() as i64 + 10_000
            }
        };
        if is_busy {
            continue;
        }
        let checked = check(&rpc, &p).await;
        if let Ok(c) = &checked
            && c.outcome != SwapOutcome::Pending
        {
            let filled = c.result.as_ref().map(|r| &r.result);
            let id = &p.quote.quote_id;
            (app.order_log).found(Some(owner.clone()), VenueId::Solana, id, filled);
        }
        let found = checked.unwrap_or_else(|e| {
            tracing::debug!(sig = %p.sig, error = %e, "swap not checked");
            SwapCheck {
                quote: p.quote.clone(),
                sent_at: p.sent_at,
                tx_signature: p.sig.clone(),
                outcome: SwapOutcome::Pending,
                result: None,
                auto: p.auto,
            }
        });
        if p.auto {
            app.auto_resolved(&found);
        }
        out.push(found);
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::sync::Arc;

    use super::super::tests::{BONK, stored};
    use super::*;

    /// JSON server answering what `answer` makes of each request; also what it was asked.
    pub(crate) fn serve(
        answer: impl Fn(&Value) -> Value + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<Value>>>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(vec![]));
        let seen = asked.clone();
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    let lower = line.to_lowercase();
                    if let Some(n) = lower.strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let req: Value = serde_json::from_slice(&body).unwrap();
                let body = answer(&req).to_string();
                seen.lock().unwrap().push(req);
                let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close";
                write!(c, "{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (url, asked)
    }

    /// JSON-RPC node answering each method with a fixed result.
    pub(crate) fn rpc(answers: &[(&str, Value)]) -> Rpc {
        let answers: HashMap<String, Value> = answers
            .iter()
            .map(|(m, v)| (m.to_string(), v.clone()))
            .collect();
        let (url, _) = serve(
            move |req| json!({"jsonrpc": "2.0", "id": req["id"], "result": answers[req["method"].as_str().unwrap()]}),
        );
        Rpc::new(&url)
    }

    fn sent() -> Pending {
        Pending {
            owner: "me".into(),
            quote: stored().quote,
            sig: "s1g".into(),
            last_valid: 100,
            sent_at: 5,
            auto: false,
        }
    }

    fn status(err: Value) -> Value {
        json!({"value": [{"err": err, "confirmationStatus": "finalized"}]})
    }

    #[test]
    fn survives_a_restart_until_journaled() {
        let dir = std::env::temp_dir().join(format!("desk-swaps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let swap = sent();
        Book::new(&dir).add(swap.clone()).unwrap();
        let again = Book::new(&dir);
        assert_eq!(again.of("me").unwrap()[0].sig, "s1g");
        assert!(again.of("other wallet").unwrap().is_empty());
        again.remove(&[swap.quote.quote_id]).unwrap();
        assert!(again.of("me").unwrap().is_empty());
        // unreadable: refuse to send rather than overwrite what it holds
        std::fs::write(dir.join(FILE), "{").unwrap();
        assert!(again.add(sent()).is_err());
    }

    #[tokio::test]
    async fn a_swap_that_landed_after_all_is_filled_with_what_arrived() {
        let bal = |amt: &str| json!([{"owner": "me", "mint": BONK, "uiTokenAmount": {"uiAmountString": amt}}]);
        let tx =
            json!({"meta": {"preTokenBalances": bal("0"), "postTokenBalances": bal("535000")}});
        let rpc = rpc(&[
            ("getSignatureStatuses", status(Value::Null)),
            ("getTransaction", tx),
        ]);
        let swap = sent();
        let c = check(&rpc, &swap).await.unwrap();
        assert_eq!(c.outcome, SwapOutcome::Filled);
        let r = c.result.unwrap().result;
        assert_eq!(r.filled_size, 535_000.0);
        assert_eq!(r.client_id, swap.quote.quote_id);
    }

    #[tokio::test]
    async fn swaps_with_sol_are_booked_in_usd() {
        let rpc = rpc(&[
            ("getSignatureStatuses", status(Value::Null)),
            ("getTransaction", Value::Null),
        ]);
        let of = async |a: &str, b: &str, in_usd, out_usd| {
            let quote = SpotQuote {
                in_mint: a.into(),
                out_mint: b.into(),
                in_amount: 2.0,
                out_amount: 4.0,
                in_usd,
                out_usd,
                ..stored().quote
            };
            let (r, _) = settle(&rpc, &quote, "me", "s1g").await;
            (r.filled_size, r.avg_price.unwrap())
        };
        // 2 SOL at $200 for 4 tokens; 2 tokens for 4 SOL at $200
        assert_eq!(of(WSOL, BONK, 400.0, 396.0).await, (4.0, 100.0));
        assert_eq!(of(BONK, WSOL, 804.0, 800.0).await, (2.0, 400.0));
        assert_eq!(of(USDC_MINT, BONK, 2.0, 1.9).await, (4.0, 0.5));
    }

    #[tokio::test]
    async fn dropped_only_when_it_failed_or_can_never_land() {
        let outcome = async |answers: &[(&str, Value)]| {
            check(&rpc(answers), &sent()).await.map(|c| c.outcome)
        };
        let failed = [("getSignatureStatuses", status(json!("SlippageExceeded")))];
        assert_eq!(outcome(&failed).await.unwrap(), SwapOutcome::Dropped);
        let unseen = ("getSignatureStatuses", json!({"value": [null]}));
        let at = |h: u64| [unseen.clone(), ("getBlockHeight", json!(h))];
        assert_eq!(outcome(&at(100)).await.unwrap(), SwapOutcome::Pending);
        assert_eq!(outcome(&at(101)).await.unwrap(), SwapOutcome::Dropped);
    }
}
