//! Send records per client id: the server-time deadline after which the signed order can no
//! longer execute. Persisted (`Records`) so `order_status` can prove "never landed" after a restart.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::records::Records;
use crate::{Error, OrderResult, Result};

/// History can lag acceptance; wait this long past the signature deadline before calling it dead.
pub const HISTORY_LAG_MS: i64 = 30_000;
const KEEP_MS: i64 = 24 * 3600 * 1000;

pub struct Intents {
    records: Records,
    map: Mutex<HashMap<String, i64>>,
}

impl Intents {
    /// `file` is the venue's own record file, e.g. `pacifica-intents.json`.
    pub fn load(dir: Option<PathBuf>, file: &str) -> Self {
        let (records, map) = Records::open(dir.as_deref(), file);
        Self {
            records,
            map: Mutex::new(map),
        }
    }

    pub fn problem(&self) -> Option<String> {
        self.records.problem()
    }

    /// Record before sending; a failed persist aborts the send.
    pub fn record(&self, client_id: &str, deadline_ms: i64, now_ms: i64) -> Result<()> {
        let mut m = self.map.lock().unwrap();
        m.retain(|_, d| *d > now_ms - KEEP_MS);
        let d = m.entry(client_id.to_string()).or_insert(deadline_ms);
        *d = (*d).max(deadline_ms); // a retry with the same id extends, never shortens
        self.records.save(&*m)
    }

    pub fn deadline(&self, client_id: &str) -> Option<i64> {
        self.map.lock().unwrap().get(client_id).copied()
    }
}

/// `Ok(None)` only once the signature has expired (plus history lag) and the venue shows nothing.
pub fn verdict(
    found: Option<OrderResult>,
    deadline: Option<i64>,
    now_ms: i64,
) -> Result<Option<OrderResult>> {
    match (found, deadline) {
        (Some(r), _) => Ok(Some(r)),
        (None, Some(d)) if now_ms > d + HISTORY_LAG_MS => Ok(None),
        (None, Some(d)) => Err(Error::Unknown(format!(
            "not visible yet; may still land for {}s",
            (d + HISTORY_LAG_MS - now_ms) / 1000
        ))),
        (None, None) => Err(Error::Unknown(
            "no send record for this client id; cannot prove it never landed".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OrderStatus;

    #[test]
    fn persists_atomically_and_reloads() {
        let dir =
            std::env::temp_dir().join(format!("desk-pacifica-intents-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = Intents::load(Some(dir.clone()), "pacifica-intents.json");
        a.record("c1", 1_000, 0).unwrap();
        a.record("c1", 500, 0).unwrap(); // never shortens
        a.record("old", -KEEP_MS - 10, 0).unwrap();
        a.record("c2", 2_000, 0).unwrap(); // prunes "old"
        let b = Intents::load(Some(dir.clone()), "pacifica-intents.json");
        assert_eq!(b.deadline("c1"), Some(1_000));
        assert_eq!(b.deadline("c2"), Some(2_000));
        assert_eq!(b.deadline("old"), None);
        assert!(!dir.join("pacifica-intents.json.tmp").exists());
        std::fs::remove_dir_all(&dir).unwrap();
        // Unwritable dir: refuse (caller must not send).
        let bad = Intents::load(Some(PathBuf::from("/nonexistent/desk")), "x.json");
        assert!(bad.record("c", 1, 0).is_err());
    }

    #[test]
    fn none_only_after_deadline_and_lag() {
        let r = OrderResult {
            client_id: "c".into(),
            venue_order_id: None,
            status: OrderStatus::Open,
            filled_size: 0.0,
            avg_price: None,
            tx_signature: None,
            message: None,
        };
        assert!(verdict(Some(r), None, 0).unwrap().is_some());
        assert!(matches!(
            verdict(None, Some(10_000), 10_000 + HISTORY_LAG_MS),
            Err(Error::Unknown(_))
        ));
        assert!(
            verdict(None, Some(10_000), 10_001 + HISTORY_LAG_MS)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            verdict(None, None, i64::MAX),
            Err(Error::Unknown(_))
        ));
    }
}
