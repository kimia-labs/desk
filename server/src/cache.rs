//! Short-lived, single-flight cache for upstream REST reads. Every client shares the server's
//! venue rate limits, so a burst of identical requests must turn into one upstream call.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use desk_model::{Error, Result};
use tokio::time::Instant;

const ERROR_TTL: Duration = Duration::from_secs(5);
const NOT_FOUND_TTL: Duration = Duration::from_secs(10 * 60);

enum Entry<V> {
    Fresh { value: V, fetched_at: Instant },
    Failed { error: Error, until: Instant },
}

impl<V: Clone> Entry<V> {
    fn of(result: &Result<V>) -> Self {
        match result {
            Ok(value) => Self::Fresh {
                value: value.clone(),
                fetched_at: Instant::now(),
            },
            Err(error) => Self::Failed {
                error: error.clone(),
                until: Instant::now() + negative_ttl(error),
            },
        }
    }

    fn to_result(&self) -> Result<V> {
        match self {
            Self::Fresh { value, .. } => Ok(value.clone()),
            Self::Failed { error, .. } => Err(error.clone()),
        }
    }
}

type Slot<V> = Arc<tokio::sync::Mutex<Option<Entry<V>>>>;

/// How long a failure is served before the next caller retries upstream.
fn negative_ttl(error: &Error) -> Duration {
    match error {
        Error::Rejected { code, .. } if code == "not_found" => NOT_FOUND_TTL,
        Error::RateLimited { retry_after_ms } => {
            ERROR_TTL.min(Duration::from_millis(*retry_after_ms))
        }
        _ => ERROR_TTL,
    }
}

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

    /// Live value or error, or one `fetch` shared by every caller waiting on the same key.
    /// Errors are cached briefly (`negative_ttl`) so a failing upstream sees one call per key.
    ///
    /// ponytail: keys are evicted only by `sweep`; caches that never sweep are bounded by
    /// venues × markets. CoinGecko caches (user-supplied keys) must sweep.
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
        if let Some(entry) = held.as_ref().filter(|e| self.is_live(e)) {
            return entry.to_result();
        }
        let result = fetch().await;
        *held = Some(Entry::of(&result));
        result
    }

    /// Drops expired entries (values and errors), keeping those being fetched. Caches with many
    /// keys (history blocks) call this periodically so memory stays bounded.
    pub fn sweep(&self) {
        self.slots
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|_, slot| match slot.try_lock() {
                Ok(held) => held.as_ref().is_some_and(|e| self.is_live(e)),
                Err(_) => true,
            });
    }

    fn is_live(&self, entry: &Entry<V>) -> bool {
        match entry {
            Entry::Fresh { fetched_at, .. } => fetched_at.elapsed() < self.ttl,
            Entry::Failed { until, .. } => Instant::now() < *until,
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.slots.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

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

    async fn fetch_counted(
        cache: &TtlCache<u32, u32>,
        calls: &AtomicUsize,
        result: Result<u32>,
    ) -> Result<u32> {
        cache
            .get_or_fetch(1, || async move {
                calls.fetch_add(1, Ordering::SeqCst);
                result
            })
            .await
    }

    #[tokio::test(start_paused = true)]
    async fn ten_callers_against_failing_fetch_make_one_call() {
        let cache = Arc::new(TtlCache::<&str, u32>::new(Duration::from_secs(60)));
        let calls = Arc::new(AtomicUsize::new(0));
        let tasks: Vec<_> = (0..10)
            .map(|_| {
                let (cache, calls) = (cache.clone(), calls.clone());
                tokio::spawn(async move {
                    cache
                        .get_or_fetch("k", || async {
                            calls.fetch_add(1, Ordering::SeqCst);
                            tokio::time::sleep(Duration::from_millis(20)).await;
                            Err(Error::Network("down".into()))
                        })
                        .await
                })
            })
            .collect();
        for t in tasks {
            assert!(matches!(t.await.unwrap(), Err(Error::Network(_))));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn errors_are_cached_briefly() {
        let cache = TtlCache::new(Duration::from_secs(1));
        let calls = AtomicUsize::new(0);
        let down = Err(Error::Network("down".into()));
        assert!(fetch_counted(&cache, &calls, down).await.is_err());
        tokio::time::advance(Duration::from_secs(4)).await;
        assert!(fetch_counted(&cache, &calls, Ok(1)).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        tokio::time::advance(Duration::from_secs(2)).await;
        assert_eq!(fetch_counted(&cache, &calls, Ok(1)).await.unwrap(), 1);
        assert_eq!(fetch_counted(&cache, &calls, Ok(2)).await.unwrap(), 1);
        tokio::time::advance(Duration::from_secs(2)).await;
        assert_eq!(fetch_counted(&cache, &calls, Ok(3)).await.unwrap(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn not_found_is_cached_ten_minutes() {
        let cache = TtlCache::new(Duration::from_secs(1));
        let calls = AtomicUsize::new(0);
        let gone = Err(Error::Rejected {
            code: "not_found".into(),
            message: "gone".into(),
        });
        assert!(fetch_counted(&cache, &calls, gone).await.is_err());
        tokio::time::advance(Duration::from_secs(9 * 60)).await;
        assert!(fetch_counted(&cache, &calls, Ok(1)).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        tokio::time::advance(Duration::from_secs(2 * 60)).await;
        assert_eq!(fetch_counted(&cache, &calls, Ok(1)).await.unwrap(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn negative_entry_respects_cooldown() {
        let cache = TtlCache::new(Duration::from_secs(1));
        let calls = AtomicUsize::new(0);
        let limited = Err(Error::RateLimited {
            retry_after_ms: 2_000,
        });
        assert!(fetch_counted(&cache, &calls, limited).await.is_err());
        tokio::time::advance(Duration::from_millis(1_900)).await;
        assert!(fetch_counted(&cache, &calls, Ok(1)).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        tokio::time::advance(Duration::from_millis(200)).await;
        assert_eq!(fetch_counted(&cache, &calls, Ok(1)).await.unwrap(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn sweep_drops_expired_and_failed_entries() {
        let cache = TtlCache::new(Duration::from_secs(10));
        cache.get_or_fetch(1, || async { Ok(1) }).await.unwrap();
        let _ = cache
            .get_or_fetch(2, || async { Err::<u32, _>(Error::Timeout) })
            .await;
        cache.sweep();
        assert_eq!(cache.len(), 2, "failed entry kept while negative-cached");
        tokio::time::advance(Duration::from_secs(6)).await;
        cache.get_or_fetch(3, || async { Ok(3) }).await.unwrap();
        cache.sweep();
        assert_eq!(cache.len(), 2, "failed entry gone, both values still fresh");
        tokio::time::advance(Duration::from_secs(5)).await;
        cache.sweep();
        assert_eq!(cache.len(), 1, "1 expired, 3 still fresh");
    }
}
