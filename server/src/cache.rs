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

/// A value from before its source was rate limited.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Old {
    pub age: Duration,
    /// How long until the source answers again.
    pub retry_after: Duration,
}

enum Entry<V> {
    Fresh {
        value: V,
        fetched_at: Instant,
    },
    Failed {
        error: Error,
        until: Instant,
        /// What the key held before it failed (caches that `keep_old`).
        old: Option<(V, Instant)>,
    },
}

impl<V> Entry<V> {
    fn into_old(self) -> Option<(V, Instant)> {
        match self {
            Self::Fresh { value, fetched_at } => Some((value, fetched_at)),
            Self::Failed { old, .. } => old,
        }
    }

    fn old_at(&self) -> Option<Instant> {
        match self {
            Self::Fresh { fetched_at, .. } => Some(*fetched_at),
            Self::Failed { old, .. } => old.as_ref().map(|(_, at)| *at),
        }
    }
}

impl<V: Clone> Entry<V> {
    fn to_result(&self) -> Result<(V, Option<Old>)> {
        match self {
            Self::Fresh { value, .. } => Ok((value.clone(), None)),
            Self::Failed {
                error: Error::RateLimited { retry_after_ms },
                old: Some((value, at)),
                ..
            } => {
                let old = Old {
                    age: at.elapsed(),
                    retry_after: Duration::from_millis(*retry_after_ms),
                };
                Ok((value.clone(), Some(old)))
            }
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
    /// Expired values kept, newest first, to stand in while the source is rate limited.
    keep_old: usize,
    slots: Mutex<HashMap<K, Slot<V>>>,
}

impl<K: Eq + Hash + Clone, V: Clone> TtlCache<K, V> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            keep_old: 0,
            slots: Mutex::default(),
        }
    }

    /// Keeps up to `n` expired values and answers with them while `fetch` is rate limited.
    pub fn keep_old(mut self, n: usize) -> Self {
        self.keep_old = n;
        self
    }

    /// One `fetch` per key, shared by waiters; errors cached `negative_ttl` (one upstream call per key).
    /// ponytail: evicted only by `sweep`; CoinGecko caches (user-supplied keys) must sweep.
    pub async fn get_or_fetch<F, Fut>(&self, key: K, fetch: F) -> Result<V>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V>>,
    {
        Ok(self.get_or_old(key, fetch).await?.0)
    }

    /// `get_or_fetch` that says so when an old value stands in for a rate-limited fetch.
    pub async fn get_or_old<F, Fut>(&self, key: K, fetch: F) -> Result<(V, Option<Old>)>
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
        let now = Instant::now;
        let entry = match fetch().await {
            Ok(value) => Entry::Fresh {
                value,
                fetched_at: now(),
            },
            Err(error) => Entry::Failed {
                until: now() + negative_ttl(&error),
                error,
                old: held
                    .take()
                    .filter(|_| self.keep_old > 0)
                    .and_then(Entry::into_old),
            },
        };
        let result = entry.to_result();
        *held = Some(entry);
        result
    }

    /// Drops expired entries (values and errors), keeping those being fetched and the newest
    /// `keep_old`. Caches with many keys (history blocks) call this periodically so memory
    /// stays bounded.
    pub fn sweep(&self) {
        let mut slots = self.slots.lock().unwrap_or_else(|e| e.into_inner());
        let mut old: Vec<Instant> = slots
            .values()
            .filter_map(|slot| slot.try_lock().ok()?.as_ref()?.old_at())
            .collect();
        old.sort_unstable_by(|a, b| b.cmp(a));
        old.truncate(self.keep_old);
        let oldest_kept = old.last().copied();
        slots.retain(|_, slot| match slot.try_lock() {
            Ok(held) => held.as_ref().is_some_and(|e| {
                self.is_live(e) || oldest_kept.is_some_and(|t| e.old_at().is_some_and(|at| at >= t))
            }),
            Err(_) => true,
        });
    }

    fn is_live(&self, entry: &Entry<V>) -> bool {
        match entry {
            Entry::Fresh { fetched_at, .. } => fetched_at.elapsed() < self.ttl,
            Entry::Failed { until, .. } => Instant::now() < *until,
        }
    }

    /// Ends every entry's life now, as if its time had passed.
    #[cfg(test)]
    pub fn expire_all(&self) {
        for slot in self.slots.lock().unwrap().values() {
            let mut held = slot.try_lock().unwrap();
            let old = held.take().and_then(Entry::into_old);
            *held = Some(Entry::Failed {
                error: Error::Timeout,
                until: Instant::now(),
                old,
            });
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

    #[tokio::test(start_paused = true)]
    async fn old_value_stands_in_while_rate_limited_only() {
        let cache = TtlCache::new(Duration::from_secs(1)).keep_old(1);
        let get = |r: Result<u32>| cache.get_or_old(1, || async { r });
        let limited = || {
            Err(Error::RateLimited {
                retry_after_ms: 60_000,
            })
        };
        assert_eq!(get(Ok(7)).await.unwrap(), (7, None));
        tokio::time::advance(Duration::from_secs(60)).await;
        cache.sweep();
        let age = |s| {
            Some(Old {
                age: Duration::from_secs(s),
                retry_after: Duration::from_secs(60),
            })
        };
        assert_eq!(get(limited()).await.unwrap(), (7, age(60)));
        tokio::time::advance(Duration::from_secs(60)).await;
        cache.sweep();
        assert_eq!(get(limited()).await.unwrap(), (7, age(120)));
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(get(Err(Error::Timeout)).await.is_err(), "only rate limits");
        tokio::time::advance(Duration::from_secs(60)).await;
        assert_eq!(get(Ok(8)).await.unwrap(), (8, None));
        cache.get_or_fetch(2, || async { Ok(9) }).await.unwrap();
        tokio::time::advance(Duration::from_secs(60)).await;
        cache.get_or_fetch(3, || async { Ok(9) }).await.unwrap();
        cache.sweep();
        assert_eq!(cache.len(), 1, "only the newest is kept");
    }
}
