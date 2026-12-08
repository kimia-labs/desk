//! Short-lived, single-flight cache for upstream REST reads. Every client shares the server's
//! venue rate limits, so a burst of identical requests must turn into one upstream call.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use desk_model::Result;
use tokio::time::Instant;

type Slot<V> = Arc<tokio::sync::Mutex<Option<(Instant, V)>>>;

pub struct TtlCache<K, V> {
    ttl: Duration,
    slots: Mutex<HashMap<K, Slot<V>>>,
}

impl<K: Eq + Hash + Clone, V: Clone> TtlCache<K, V> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            slots: Mutex::default(),
        }
    }

    /// Fresh value, or one `fetch` shared by every caller waiting on the same key.
    /// Errors are not cached: the next caller tries again.
    ///
    /// ponytail: keys are never evicted; they are bounded by venues × markets.
    pub async fn get_or_fetch<F, Fut>(&self, key: K, fetch: F) -> Result<V>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V>>,
    {
        let slot = self
            .slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key)
            .or_default()
            .clone();
        let mut held = slot.lock().await;
        if let Some((at, v)) = &*held
            && at.elapsed() < self.ttl
        {
            return Ok(v.clone());
        }
        let v = fetch().await?;
        *held = Some((Instant::now(), v.clone()));
        Ok(v)
    }

    /// Drops expired entries (and failed ones), keeping those being fetched. Caches with many
    /// keys (history blocks) call this periodically so memory stays bounded.
    pub fn sweep(&self) {
        self.slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, slot| match slot.try_lock() {
                Ok(held) => held.as_ref().is_some_and(|(at, _)| at.elapsed() < self.ttl),
                Err(_) => true,
            });
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.slots.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use desk_model::Error;

    use super::*;

    #[tokio::test]
    async fn concurrent_callers_share_one_fetch() {
        let cache = Arc::new(TtlCache::new(Duration::from_secs(60)));
        let calls = Arc::new(AtomicUsize::new(0));
        let tasks: Vec<_> = (0..10)
            .map(|_| {
                let (cache, calls) = (cache.clone(), calls.clone());
                tokio::spawn(async move {
                    cache
                        .get_or_fetch("k", || async {
                            calls.fetch_add(1, Ordering::SeqCst);
                            tokio::time::sleep(Duration::from_millis(20)).await;
                            Ok(7)
                        })
                        .await
                })
            })
            .collect();
        for t in tasks {
            assert_eq!(t.await.unwrap().unwrap(), 7);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn refetches_after_ttl_and_never_caches_errors() {
        let cache = TtlCache::new(Duration::from_secs(1));
        let fail = cache
            .get_or_fetch(1, || async { Err::<u32, _>(Error::Timeout) })
            .await;
        assert!(fail.is_err());
        assert_eq!(cache.get_or_fetch(1, || async { Ok(1) }).await.unwrap(), 1);
        assert_eq!(
            cache.get_or_fetch(1, || async { Ok(2) }).await.unwrap(),
            1,
            "fresh"
        );
        tokio::time::advance(Duration::from_secs(2)).await;
        assert_eq!(
            cache.get_or_fetch(1, || async { Ok(3) }).await.unwrap(),
            3,
            "expired"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn sweep_drops_expired_and_failed_entries() {
        let cache = TtlCache::new(Duration::from_secs(10));
        cache.get_or_fetch(1, || async { Ok(1) }).await.unwrap();
        let _ = cache
            .get_or_fetch(2, || async { Err::<u32, _>(Error::Timeout) })
            .await;
        tokio::time::advance(Duration::from_secs(5)).await;
        cache.get_or_fetch(3, || async { Ok(3) }).await.unwrap();
        cache.sweep();
        assert_eq!(cache.len(), 2, "failed entry gone, both values still fresh");
        tokio::time::advance(Duration::from_secs(6)).await;
        cache.sweep();
        assert_eq!(cache.len(), 1, "1 expired, 3 still fresh");
    }
}
