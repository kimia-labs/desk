//! Per-client-order record written BEFORE a signed tx is sent, so `order_status` can reconcile
//! after `Error::Unknown` or an app restart. Persisted to `state_dir` with an atomic rename.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use desk_model::{Error, Result};
use serde::{Deserialize, Serialize};

use crate::http::now_ms;

const FILE: &str = "jup-predict-orders.json";
const KEEP_MS: i64 = 7 * 24 * 3600 * 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Track {
    /// From the build response; absent if Jupiter didn't return one.
    pub order_pubkey: Option<String>,
    /// The exact tx that was (about to be) sent.
    pub signature: String,
    pub last_valid_block_height: u64,
    pub created_ms: i64,
}

pub(crate) struct Tracks {
    path: Option<PathBuf>,
    map: Mutex<HashMap<String, Track>>,
    /// Ids with a place_order in flight (not yet recorded).
    claimed: Mutex<HashSet<String>>,
}

impl Tracks {
    pub fn open(dir: Option<PathBuf>) -> Self {
        let path = dir.map(|d| d.join(FILE));
        let map = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| {
                serde_json::from_slice(&b)
                    .map_err(|e| {
                        tracing::warn!("jup-predict: unreadable order records, starting empty: {e}")
                    })
                    .ok()
            })
            .unwrap_or_default();
        Self {
            path,
            map: Mutex::new(map),
            claimed: Mutex::default(),
        }
    }

    pub fn get(&self, client_id: &str) -> Option<Track> {
        self.map.lock().unwrap().get(client_id).cloned()
    }

    /// Reserve `client_id` for one place_order; known or in-flight ids are rejected.
    pub fn claim(&self, client_id: &str) -> Result<()> {
        let map = self.map.lock().unwrap();
        if map.contains_key(client_id)
            || !self.claimed.lock().unwrap().insert(client_id.to_string())
        {
            return Err(Error::Rejected {
                code: "duplicate_client_id".into(),
                message: client_id.into(),
            });
        }
        Ok(())
    }

    /// End the in-flight claim; a recorded id stays blocked via the map.
    pub fn release(&self, client_id: &str) {
        self.claimed.lock().unwrap().remove(client_id);
    }

    /// Insert and persist. Errors mean the caller must NOT send.
    pub fn record(&self, client_id: &str, t: Track) -> Result<()> {
        let mut map = self.map.lock().unwrap();
        let cutoff = now_ms() - KEEP_MS;
        map.retain(|_, t| t.created_ms > cutoff);
        map.insert(client_id.to_string(), t);
        let Some(path) = &self.path else {
            return Ok(());
        };
        let io = |e: std::io::Error| Error::Other(format!("could not persist order record: {e}"));
        let bytes = serde_json::to_vec(&*map).map_err(|e| Error::Other(e.to_string()))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, bytes).map_err(io)?;
        std::fs::rename(&tmp, path).map_err(io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(sig: &str, created_ms: i64) -> Track {
        Track {
            order_pubkey: Some("O".into()),
            signature: sig.into(),
            last_valid_block_height: 9,
            created_ms,
        }
    }

    #[test]
    fn persists_across_reopen_and_prunes() {
        let dir = std::env::temp_dir().join(format!("jup-track-{}", now_ms()));
        let a = Tracks::open(Some(dir.clone()));
        a.record("old", t("s0", 1)).unwrap();
        a.record("c1", t("s1", now_ms())).unwrap();
        let b = Tracks::open(Some(dir.clone()));
        assert_eq!(b.get("c1"), Some(t("s1", a.get("c1").unwrap().created_ms)));
        assert_eq!(b.get("old"), None, "pruned");
        assert!(!dir.join("jup-predict-orders.json.tmp").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn claim_rejects_in_flight_and_recorded() {
        let tr = Tracks::open(None);
        tr.claim("c").unwrap();
        assert!(tr.claim("c").is_err(), "in flight");
        tr.release("c");
        tr.claim("c").unwrap();
        tr.record("c", t("s", now_ms())).unwrap();
        tr.release("c");
        assert!(tr.claim("c").is_err(), "recorded");
    }

    #[test]
    fn unwritable_dir_errors() {
        let file = std::env::temp_dir().join(format!("jup-track-file-{}", now_ms()));
        std::fs::write(&file, b"x").unwrap();
        let tr = Tracks::open(Some(file.clone())); // a file, not a dir
        assert!(tr.record("c", t("s", now_ms())).is_err());
        std::fs::remove_file(file).unwrap();
    }
}
