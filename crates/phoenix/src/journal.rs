//! Client-id -> signed tx journal. Phoenix keeps no client ids in trader state, so this is how
//! `order_status` finds an order after `Error::Unknown`, including across app restarts.
//!
//! - `claim` inserts a placeholder under the same lock as the duplicate check (no double send
//!   on double-click / retry during Touch ID).
//! - `record` stores the signature and persists (tmp + rename) BEFORE the first send.
//! - `release` drops a placeholder that never got signed.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use desk_model::{Error, Result};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::units::reject;

/// Entries older than this are pruned on save.
const KEEP_SECS: u64 = 7 * 24 * 3600;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sent {
    /// None = claimed, not signed yet.
    pub sig: Option<String>,
    pub symbol: String,
    pub last_valid: u64,
    pub lots: u64,
    /// Unix seconds.
    pub at: u64,
}

pub struct Journal {
    path: Option<PathBuf>,
    map: Mutex<HashMap<String, Sent>>,
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Journal {
    /// `dir = None` keeps the journal in memory only (orders become unreconcilable by id after
    /// restart and `order_status` falls back to chain history).
    pub fn open(dir: Option<&Path>) -> Self {
        let path = dir.map(|d| d.join("phoenix-orders.json"));
        let map = path
            .as_deref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<HashMap<String, Sent>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, s)| s.sig.is_some()) // unsigned placeholders from a crash were never sent
            .collect();
        Self {
            path,
            map: Mutex::new(map),
        }
    }

    pub async fn claim(&self, client_id: &str, symbol: &str) -> Result<()> {
        let mut m = self.map.lock().await;
        if m.contains_key(client_id) {
            return Err(reject("duplicate_client_id", client_id));
        }
        m.insert(
            client_id.to_string(),
            Sent {
                sig: None,
                symbol: symbol.to_string(),
                last_valid: 0,
                lots: 0,
                at: now_s(),
            },
        );
        Ok(())
    }

    /// Persist the signed tx; an error here must abort the send.
    pub async fn record(
        &self,
        client_id: &str,
        sig: &str,
        last_valid: u64,
        lots: u64,
    ) -> Result<()> {
        let mut m = self.map.lock().await;
        let e = m
            .get_mut(client_id)
            .ok_or_else(|| Error::Other(format!("{client_id} not claimed")))?;
        e.sig = Some(sig.to_string());
        e.last_valid = last_valid;
        e.lots = lots;
        e.at = now_s();
        self.save(&mut m)
    }

    /// Drop the placeholder if it was never signed (failure before signing = nothing sent).
    pub async fn release_unsigned(&self, client_id: &str) {
        let mut m = self.map.lock().await;
        if m.get(client_id).is_some_and(|s| s.sig.is_none()) {
            m.remove(client_id);
        }
    }

    pub async fn get(&self, client_id: &str) -> Option<Sent> {
        self.map.lock().await.get(client_id).cloned()
    }

    fn save(&self, m: &mut HashMap<String, Sent>) -> Result<()> {
        let cutoff = now_s().saturating_sub(KEEP_SECS);
        m.retain(|_, s| s.at >= cutoff);
        let Some(path) = &self.path else {
            return Ok(());
        };
        let signed: HashMap<&String, &Sent> = m.iter().filter(|(_, s)| s.sig.is_some()).collect();
        let bytes = serde_json::to_vec(&signed).map_err(|e| Error::Other(e.to_string()))?;
        let tmp = path.with_extension("json.tmp");
        let io = |e: std::io::Error| Error::Other(format!("order journal: {e}"));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        std::fs::write(&tmp, bytes).map_err(io)?;
        std::fs::rename(&tmp, path).map_err(io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("desk-phoenix-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[tokio::test]
    async fn claim_is_atomic_with_duplicate_check() {
        let j = Journal::open(None);
        j.claim("a", "SOL").await.unwrap();
        assert!(
            matches!(j.claim("a", "SOL").await, Err(Error::Rejected { code, .. }) if code == "duplicate_client_id")
        );
        // Failure before signing frees the id; after signing it stays taken.
        j.release_unsigned("a").await;
        j.claim("a", "SOL").await.unwrap();
        j.record("a", "sig1", 10, 5).await.unwrap();
        j.release_unsigned("a").await;
        assert!(j.claim("a", "SOL").await.is_err());
    }

    #[tokio::test]
    async fn survives_restart_and_drops_unsigned() {
        let d = tmpdir("journal");
        let j = Journal::open(Some(&d));
        j.claim("signed", "SOL").await.unwrap();
        j.record("signed", "sigX", 99, 3).await.unwrap();
        j.claim("unsigned", "BTC").await.unwrap();
        j.record("signed", "sigX", 99, 3).await.unwrap(); // re-save while placeholder exists
        assert!(!d.join("phoenix-orders.json.tmp").exists());
        drop(j);
        let j2 = Journal::open(Some(&d));
        let s = j2.get("signed").await.unwrap();
        assert_eq!(
            (s.sig.as_deref(), s.last_valid, s.lots),
            (Some("sigX"), 99, 3)
        );
        assert!(j2.get("unsigned").await.is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
