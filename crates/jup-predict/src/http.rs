//! REST client: optional `x-api-key`, client-side rate limiter, error mapping on the body `code`.

use std::sync::Mutex;
use std::time::Duration;

use desk_model::{Error, Result};
use serde_json::Value;
use tokio::time::Instant;

/// Who gets the next request slot when the budget is contended. Lower = first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Prio {
    /// User-triggered order / claim / execute.
    Trade = 0,
    Account = 1,
    /// Event lists (cached, refreshed slowly). Market data never uses this budget: it comes
    /// from Polymarket.
    Events = 2,
}

/// A waiter older than this jumps ahead of every non-aged waiter (no starvation).
const AGE_AFTER: Duration = Duration::from_secs(10);
/// Give up instead of queueing forever (e.g. after a long 429 pause).
const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(60);

struct LimState {
    next: Instant,
    /// Waiters per class: [aged, Trade, Account, Market, Events].
    /// [aged, Trade, Account, Events]
    waiting: [usize; 4],
}

/// ONE request budget for the whole venue: slots `1/rps` apart, handed out by priority, with
/// aging so low priorities still get a share under sustained high-priority load.
pub(crate) struct Limiter {
    interval: Duration,
    st: Mutex<LimState>,
}

/// Decrements the waiting count even if the acquiring future is dropped.
struct Waiting<'a>(&'a Limiter, usize);
impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.st.lock().unwrap().waiting[self.1] -= 1;
    }
}

impl Limiter {
    pub fn new(rps: f64) -> Self {
        Self {
            interval: Duration::from_secs_f64(1.0 / rps.max(0.01)),
            st: Mutex::new(LimState {
                next: Instant::now(),
                waiting: [0; 4],
            }),
        }
    }

    pub async fn acquire(&self, prio: Prio) -> Result<()> {
        let start = Instant::now();
        let mut w = Waiting(self, prio as usize + 1);
        self.st.lock().unwrap().waiting[w.1] += 1;
        loop {
            let wait_until = {
                let mut st = self.st.lock().unwrap();
                let now = Instant::now();
                if w.1 != 0 && now - start >= AGE_AFTER {
                    st.waiting[w.1] -= 1;
                    st.waiting[0] += 1;
                    w.1 = 0;
                }
                if now - start >= ACQUIRE_TIMEOUT {
                    return Err(Error::Timeout);
                }
                let higher_waiting = st.waiting[..w.1].iter().any(|&n| n > 0);
                if now >= st.next && !higher_waiting {
                    st.next = now + self.interval;
                    return Ok(());
                }
                // ponytail: re-poll every 50ms while a higher priority is queued; a waker
                // queue only matters at far higher request rates than this venue allows.
                let at = if higher_waiting {
                    st.next.max(now) + Duration::from_millis(50)
                } else {
                    st.next
                };
                let deadline = if w.1 == 0 {
                    start + ACQUIRE_TIMEOUT
                } else {
                    start + AGE_AFTER
                };
                at.min(deadline)
            };
            tokio::time::sleep_until(wait_until).await;
        }
    }

    /// Push every caller back after a 429 / exhausted window.
    pub fn pause(&self, d: Duration) {
        let mut st = self.st.lock().unwrap();
        st.next = st.next.max(Instant::now() + d);
    }
}

pub(crate) struct Http {
    client: reqwest::Client,
    base: String,
    key: Option<String>,
    pub limiter: Limiter,
    /// Per-request timeout for reads and builds.
    pub timeout: Duration,
}

/// `/execute` may legitimately take until the blockhash expires (~60–90 s); timing out
/// earlier would turn a landed order into a false `Error::Unknown`.
pub(crate) const EXECUTE_TIMEOUT: Duration = Duration::from_secs(90);

impl Http {
    pub fn new(base: &str, key: Option<String>, rps: f64) -> Self {
        let client = reqwest::Client::builder().build().expect("reqwest client");
        Self {
            client,
            base: base.trim_end_matches('/').to_string(),
            key,
            limiter: Limiter::new(rps),
            timeout: Duration::from_secs(15),
        }
    }

    pub async fn get(&self, prio: Prio, path: &str, query: &[(&str, String)]) -> Result<Value> {
        self.send(
            prio,
            self.client
                .get(format!("{}{path}", self.base))
                .query(query)
                .timeout(self.timeout),
        )
        .await
    }

    pub async fn post(&self, prio: Prio, path: &str, body: &Value) -> Result<Value> {
        self.post_timeout(prio, path, body, self.timeout).await
    }

    pub async fn post_timeout(
        &self,
        prio: Prio,
        path: &str,
        body: &Value,
        timeout: Duration,
    ) -> Result<Value> {
        self.send(
            prio,
            self.client
                .post(format!("{}{path}", self.base))
                .json(body)
                .timeout(timeout),
        )
        .await
    }

    async fn send(&self, prio: Prio, mut rb: reqwest::RequestBuilder) -> Result<Value> {
        if let Some(k) = &self.key {
            rb = rb.header("x-api-key", k);
        }
        self.limiter.acquire(prio).await?;
        let resp = rb.send().await.map_err(net_err)?;
        let status = resp.status().as_u16();
        let h = resp.headers();
        let hdr = |n: &str| h.get(n).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let req_id = hdr("x-api-gateway-request-id").unwrap_or_default();
        let remaining: Option<i64> = hdr("x-ratelimit-remaining").and_then(|s| s.parse().ok());
        let reset_ms = hdr("x-ratelimit-reset")
            .and_then(|s| s.parse::<u64>().ok())
            .map(|reset| reset.saturating_mul(1000).saturating_sub(now_ms() as u64));
        let body = resp.text().await.map_err(net_err)?;
        if status == 429 || remaining.is_some_and(|r| r <= 0) {
            let wait = reset_ms
                .filter(|&ms| ms > 0 && ms < 60_000)
                .unwrap_or(2_000);
            self.limiter.pause(Duration::from_millis(wait));
        }
        if !(200..300).contains(&status) {
            tracing::debug!(status, req_id, body = %truncate(&body), "jup-predict http error");
            return Err(map_error(
                status,
                &body,
                reset_ms.unwrap_or(2_000).min(60_000),
            ));
        }
        serde_json::from_str(&body).map_err(|e| Error::Decode(format!("{e}: {}", truncate(&body))))
    }
}

/// Strips the URL: a keyed RPC URL (`?api-key=…`) must never reach errors or logs.
pub(crate) fn net_err(e: reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::Timeout
    } else {
        Error::Network(e.without_url().to_string())
    }
}

/// Jupiter errors: `{type, message, code, param?, request_id}`. Match on `code`, not status.
pub(crate) fn map_error(status: u16, body: &str, retry_after_ms: u64) -> Error {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let code = v["code"].as_str().unwrap_or_default().to_string();
    let message = v["message"].as_str().unwrap_or(body).to_string();
    if code == "unsupported_region" || message.contains("not available in your region") {
        return Error::GeoBlocked;
    }
    match status {
        429 => Error::RateLimited { retry_after_ms },
        401 | 403 => Error::Auth(message),
        400 | 404 | 409 | 422 => Error::Rejected {
            code: if code.is_empty() {
                status.to_string()
            } else {
                code
            },
            message,
        },
        _ => Error::Http {
            status,
            body: truncate(body),
        },
    }
}

fn truncate(s: &str) -> String {
    s.chars().take(300).collect()
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_mapping() {
        let geo = r#"{"type":"permission_error","message":"Trading is not available in your region","code":"unsupported_region"}"#;
        assert!(matches!(map_error(403, geo, 0), Error::GeoBlocked));
        assert!(matches!(map_error(400, geo, 0), Error::GeoBlocked));
        let min = r#"{"type":"invalid_request_error","message":"Minimum order is $5","code":"create_order_failed"}"#;
        match map_error(400, min, 0) {
            Error::Rejected { code, message } => {
                assert_eq!(code, "create_order_failed");
                assert_eq!(message, "Minimum order is $5");
            }
            e => panic!("{e:?}"),
        }
        assert!(matches!(
            map_error(429, "[API Gateway] Too many requests", 1500),
            Error::RateLimited {
                retry_after_ms: 1500
            }
        ));
        assert!(matches!(map_error(401, "{}", 0), Error::Auth(_)));
        assert!(matches!(
            map_error(502, "bad gateway", 0),
            Error::Http { status: 502, .. }
        ));
        let nf = r#"{"message":"No order history found","code":"order_history_not_found"}"#;
        assert!(
            matches!(map_error(404, nf, 0), Error::Rejected { code, .. } if code == "order_history_not_found")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn limiter_spaces_calls() {
        let l = Limiter::new(2.0);
        let t0 = Instant::now();
        l.acquire(Prio::Account).await.unwrap();
        l.acquire(Prio::Account).await.unwrap();
        l.acquire(Prio::Account).await.unwrap();
        assert_eq!(t0.elapsed(), Duration::from_millis(1000));
        l.pause(Duration::from_secs(5));
        l.acquire(Prio::Account).await.unwrap();
        assert!(t0.elapsed() >= Duration::from_secs(5));
    }

    #[tokio::test(start_paused = true)]
    async fn limiter_ages_low_priority_and_times_out() {
        use std::sync::Arc;
        let l = Arc::new(Limiter::new(1.0));
        // A Trade waiter is always queued: without aging Events would starve forever.
        let l2 = l.clone();
        let hog = tokio::spawn(async move {
            loop {
                l2.acquire(Prio::Trade).await.unwrap();
            }
        });
        tokio::task::yield_now().await;
        let t0 = Instant::now();
        l.acquire(Prio::Events).await.unwrap();
        let waited = t0.elapsed();
        assert!(
            waited >= AGE_AFTER && waited <= AGE_AFTER + Duration::from_secs(2),
            "{waited:?}"
        );
        hog.abort();
        let _ = hog.await;

        // Budget paused past the timeout → bounded wait, then Error::Timeout.
        l.pause(Duration::from_secs(600));
        let t0 = Instant::now();
        assert!(matches!(l.acquire(Prio::Trade).await, Err(Error::Timeout)));
        assert_eq!(t0.elapsed(), ACQUIRE_TIMEOUT);
        assert_eq!(l.st.lock().unwrap().waiting, [0; 4]);
    }

    #[tokio::test(start_paused = true)]
    async fn limiter_serves_higher_priority_first() {
        use std::sync::Arc;
        let l = Arc::new(Limiter::new(1.0));
        l.acquire(Prio::Events).await.unwrap(); // budget now spent for 1s
        let order = Arc::new(Mutex::new(vec![]));
        let mut tasks = vec![];
        for p in [Prio::Events, Prio::Account, Prio::Trade] {
            let (l, order) = (l.clone(), order.clone());
            tasks.push(tokio::spawn(async move {
                l.acquire(p).await.unwrap();
                order.lock().unwrap().push(p);
            }));
            tokio::task::yield_now().await;
        }
        for t in tasks {
            t.await.unwrap();
        }
        assert_eq!(
            *order.lock().unwrap(),
            vec![Prio::Trade, Prio::Account, Prio::Events]
        );
        assert_eq!(l.st.lock().unwrap().waiting, [0; 4]);
    }
}
