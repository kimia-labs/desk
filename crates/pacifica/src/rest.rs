//! HTTP transport: envelope parsing, error mapping, credit limiter, server clock offset.

use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

use desk_model::{Error, Result};
use reqwest::{StatusCode, header::HeaderMap};
use serde_json::Value;
use std::sync::Mutex;

/// Longest the limiter will queue a call before giving up with `RateLimited`.
const MAX_QUEUE: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) struct Rest {
    http: reqwest::Client,
    base: String,
    limiter: Limiter,
    /// server_ms - local_ms, 0 until a `Date` header shows real skew.
    clock_offset_ms: AtomicI64,
}

/// Is this call a write? Decides how ambiguous failures map.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Read,
    Write,
}

impl Rest {
    pub fn new(base: &str, api_key: Option<&str>) -> Self {
        let mut headers = HeaderMap::new();
        if let Some(k) = api_key
            && let Ok(v) = k.parse()
        {
            headers.insert("PF-API-KEY", v);
        }
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .default_headers(headers)
            .build()
            .expect("reqwest client");
        // Live IP quota is 100 credits/60s (docs say 125; API config key 300).
        let quota = if api_key.is_some() { 300.0 } else { 100.0 };
        Self {
            http,
            base: base.trim_end_matches('/').to_string(),
            limiter: Limiter::new(quota),
            clock_offset_ms: AtomicI64::new(0),
        }
    }

    pub fn now_ms(&self) -> i64 {
        local_ms() + self.clock_offset_ms.load(Ordering::Relaxed)
    }

    /// GET (never with a body: CloudFront answers 403). Returns the envelope's `data`.
    pub async fn get(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        self.get_envelope(path, query).await.map(data)
    }

    /// Whole envelope, for `next_cursor` / `has_more` / `last_order_id`.
    pub async fn get_envelope(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        self.limiter.acquire(cost(path), Prio::Read).await?;
        let res = self
            .http
            .get(format!("{}{path}", self.base))
            .query(query)
            .send()
            .await;
        self.finish(res, Kind::Read).await
    }

    /// Credits for a write. Call BEFORE signing so a queue wait never eats the signature's expiry.
    pub async fn acquire(&self, path: &str, prio: Prio) -> Result<()> {
        self.limiter.acquire(cost(path), prio).await
    }

    /// POST a signed body. Credits must already be taken via `acquire`.
    pub async fn post(&self, path: &str, body: &Value) -> Result<Value> {
        let res = self
            .http
            .post(format!("{}{path}", self.base))
            .json(body)
            .send()
            .await;
        self.finish(res, Kind::Write).await.map(data)
    }

    async fn finish(&self, res: reqwest::Result<reqwest::Response>, kind: Kind) -> Result<Value> {
        let res = res.map_err(|e| transport_error(e, kind))?;
        let status = res.status();
        self.observe_date(res.headers());
        let reset_ms = reset_ms(res.headers());
        let body = res.text().await.map_err(|e| transport_error(e, kind))?;
        if status == StatusCode::TOO_MANY_REQUESTS {
            self.limiter.drain(reset_ms);
        }
        parse_envelope(status.as_u16(), &body, kind, reset_ms)
    }

    /// `Date` is whole seconds, so skew under ~1.5s is noise and ignored.
    /// CDN-cached responses (`/info` is max-age=300) carry a frozen `Date`: skip any with
    /// an `age` header or `x-cache: Hit…`, or the offset would go minutes stale.
    fn observe_date(&self, h: &HeaderMap) {
        let hit = h
            .get("x-cache")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.to_ascii_lowercase().starts_with("hit"));
        if hit || h.contains_key("age") {
            return;
        }
        let Some(date) = h.get("date").and_then(|v| v.to_str().ok()) else {
            return;
        };
        let Ok(t) = httpdate::parse_http_date(date) else {
            return;
        };
        let Ok(d) = t.duration_since(UNIX_EPOCH) else {
            return;
        };
        let server = d.as_millis() as i64 + 500;
        let off = server - local_ms();
        self.clock_offset_ms
            .store(if off.abs() > 1500 { off } else { 0 }, Ordering::Relaxed);
    }
}

pub(crate) fn local_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Strips the URL: reqwest puts it in the message, and a keyed URL must never reach errors/logs.
pub(crate) fn transport_error(e: reqwest::Error, kind: Kind) -> Error {
    let e = e.without_url();
    if e.is_connect() {
        // Never reached the venue: safe either way.
        return Error::Network(e.to_string());
    }
    match kind {
        Kind::Write => Error::Unknown(e.to_string()),
        Kind::Read if e.is_timeout() => Error::Timeout,
        Kind::Read => Error::Network(e.to_string()),
    }
}

/// Seconds to window reset from `ratelimit: "credits";r=990;t=13`, in ms.
fn reset_ms(h: &HeaderMap) -> u64 {
    h.get("ratelimit")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| {
            s.split(';')
                .find_map(|p| p.trim().strip_prefix("t=")?.parse::<u64>().ok())
        })
        .map(|t| t * 1000)
        .unwrap_or(60_000)
}

/// Envelope `{success, data, error, code, error_id}` → `data` or a typed error.
/// Order: HTTP class first for geo/429/5xx, then `error_id` → message → code.
pub(crate) fn parse_envelope(status: u16, body: &str, kind: Kind, reset_ms: u64) -> Result<Value> {
    let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let msg = v
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let error_id = v.get("error_id").and_then(Value::as_str).unwrap_or("");
    let low = format!("{msg} {body}").to_lowercase();

    if status == 429 || error_id == "rate_limited" {
        return Err(Error::RateLimited {
            retry_after_ms: reset_ms,
        });
    }
    if status == 403 && low.contains("restricted region") {
        return Err(Error::GeoBlocked);
    }
    if msg == "Account not found" {
        return Err(Error::NotOnboarded);
    }
    if status >= 500 {
        let text = if msg.is_empty() { truncate(body) } else { msg };
        return Err(match kind {
            Kind::Write => Error::Unknown(format!("http {status}: {text}")),
            Kind::Read => Error::Http { status, body: text },
        });
    }
    if (200..300).contains(&status) && v.get("success").and_then(Value::as_bool) != Some(false) {
        if v.is_null() {
            // A write that got 2xx was accepted somehow: unreadable ≠ failed.
            return Err(match kind {
                Kind::Write => Error::Unknown(format!(
                    "http {status}, unreadable body: {}",
                    truncate(body)
                )),
                Kind::Read => Error::Decode(format!("not json: {}", truncate(body))),
            });
        }
        return Ok(v);
    }
    if v.is_null() {
        // Non-JSON (CloudFront HTML 403 etc.).
        return Err(Error::Http {
            status,
            body: truncate(body),
        });
    }
    if low.contains("beta access") {
        return Err(Error::Rejected {
            code: "beta_access_required".into(),
            message: msg,
        });
    }
    let code = match error_id {
        // whatever its error_id is called: the one code that means an earlier send landed
        _ if v["code"] == 36 => "36".into(),
        "" | "unspecified" => v
            .get("code")
            .map(|c| c.to_string())
            .unwrap_or_else(|| status.to_string()),
        id => id.to_string(),
    };
    Err(Error::Rejected { code, message: msg })
}

/// Envelope → `data`. Some endpoints return a bare body without `success`.
pub(crate) fn data(mut v: Value) -> Value {
    if v.get("success").is_some() && v.get("data").is_some() {
        return v["data"].take();
    }
    v
}

fn truncate(s: &str) -> String {
    s.chars().take(300).collect()
}

/// Credit cost in tenths (the header's unit), from live probes / docs.
fn cost(path: &str) -> u32 {
    match path {
        "/kline" | "/kline/mark" => 120,
        "/orders/history" | "/trades/history" | "/funding_rate/history" => 90,
        "/orders/cancel" | "/orders/cancel_all" => 5,
        _ => 10,
    }
}

/// Who gets credits when they're short.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Prio {
    /// Market data / reconciliation reads: can't dip into the last `READ_RESERVE` of the bucket.
    Read,
    /// New orders, account ops.
    Write,
    /// Cancels and reduce-only closes: never queued or refused locally (the venue may still 429).
    Critical,
}

/// Share of the bucket reads leave for writes.
const READ_RESERVE: f64 = 0.2;

/// Token bucket, refilled continuously at `quota` credits per 60s.
pub(crate) struct Limiter {
    cap: f64,
    state: Mutex<(f64, Instant)>,
}

impl Limiter {
    pub fn new(quota_credits: f64) -> Self {
        let cap = quota_credits * 10.0;
        Self {
            cap,
            state: Mutex::new((cap, Instant::now())),
        }
    }

    /// Takes `cost` tenths, waiting (lock released) up to `MAX_QUEUE`.
    pub async fn acquire(&self, cost: u32, prio: Prio) -> Result<()> {
        let cost = cost as f64;
        let floor = match prio {
            Prio::Critical => f64::NEG_INFINITY,
            Prio::Write => 0.0,
            Prio::Read => self.cap * READ_RESERVE,
        };
        let give_up = Instant::now() + MAX_QUEUE;
        loop {
            let wait = {
                let mut s = self.state.lock().unwrap();
                let now = Instant::now();
                s.0 = (s.0 + now.duration_since(s.1).as_secs_f64() * self.cap / 60.0).min(self.cap);
                s.1 = now;
                if s.0 - cost >= floor {
                    s.0 -= cost;
                    return Ok(());
                }
                Duration::from_secs_f64((floor + cost - s.0) * 60.0 / self.cap)
            };
            if Instant::now() + wait > give_up {
                return Err(Error::RateLimited {
                    retry_after_ms: wait.as_millis() as u64,
                });
            }
            tokio::time::sleep(wait).await;
        }
    }

    /// After a 429: nothing left until the server's window resets (Critical still goes).
    pub fn drain(&self, reset_ms: u64) {
        let mut s = self.state.lock().unwrap();
        s.0 = -(reset_ms as f64) * self.cap / 60_000.0;
        s.1 = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_errors() {
        let e = |status, body: &str, kind| parse_envelope(status, body, kind, 13_000).unwrap_err();
        assert!(matches!(
            e(
                403,
                r#"{"success":false,"error":"Forbidden: restricted region","code":403}"#,
                Kind::Read
            ),
            Error::GeoBlocked
        ));
        assert!(matches!(
            e(
                404,
                r#"{"success":false,"data":null,"error":"Account not found","code":404,"error_id":"unspecified"}"#,
                Kind::Read
            ),
            Error::NotOnboarded
        ));
        assert!(matches!(
            e(
                404,
                r#"{"success":false,"error":"Not found","code":404}"#,
                Kind::Read
            ),
            Error::Rejected { .. }
        ));
        assert!(matches!(
            e(429, "", Kind::Read),
            Error::RateLimited {
                retry_after_ms: 13_000
            }
        ));
        assert!(matches!(
            e(500, r#"{"error":"Internal server error"}"#, Kind::Write),
            Error::Unknown(_)
        ));
        assert!(matches!(
            e(503, "oops", Kind::Read),
            Error::Http { status: 503, .. }
        ));
        assert!(matches!(
            e(200, "<html>proxy</html>", Kind::Write),
            Error::Unknown(_)
        ));
        assert!(matches!(e(200, "", Kind::Write), Error::Unknown(_)));
        assert!(matches!(e(200, "<html>", Kind::Read), Error::Decode(_)));
        assert!(matches!(
            e(403, "<html>cloudfront</html>", Kind::Read),
            Error::Http { status: 403, .. }
        ));
        match e(
            403,
            r#"{"error":"Beta access required. Signer must redeem a valid beta code.","code":403}"#,
            Kind::Write,
        ) {
            Error::Rejected { code, .. } => assert_eq!(code, "beta_access_required"),
            x => panic!("{x:?}"),
        }
        match e(
            422,
            r#"{"success":false,"error":"Order amount too low","code":7,"error_id":"invalid_amount"}"#,
            Kind::Write,
        ) {
            Error::Rejected { code, message } => {
                assert_eq!(code, "invalid_amount");
                assert_eq!(message, "Order amount too low");
            }
            x => panic!("{x:?}"),
        }
        match e(
            200,
            r#"{"success":false,"data":null,"error":"nope","code":400}"#,
            Kind::Read,
        ) {
            Error::Rejected { code, .. } => assert_eq!(code, "400"),
            x => panic!("{x:?}"),
        }
    }

    #[test]
    fn unwraps_data() {
        let d = data(
            parse_envelope(
                200,
                r#"{"success":true,"data":{"order_id":5},"error":null}"#,
                Kind::Write,
                0,
            )
            .unwrap(),
        );
        assert_eq!(d["order_id"], 5);
        let d = data(parse_envelope(200, r#"{"order_id":5}"#, Kind::Write, 0).unwrap());
        assert_eq!(d["order_id"], 5);
    }

    #[test]
    fn parses_reset_header() {
        let mut h = HeaderMap::new();
        h.insert("ratelimit", "\"credits\";r=990;t=13".parse().unwrap());
        assert_eq!(reset_ms(&h), 13_000);
        assert_eq!(reset_ms(&HeaderMap::new()), 60_000);
    }

    #[test]
    fn date_header_sets_offset_only_on_real_skew() {
        let r = Rest::new("http://x", None);
        let mut h = HeaderMap::new();
        let ahead = SystemTime::now() + Duration::from_secs(30);
        h.insert("date", httpdate::fmt_http_date(ahead).parse().unwrap());
        r.observe_date(&h);
        let off = r.clock_offset_ms.load(Ordering::Relaxed);
        assert!((28_500..=31_500).contains(&off), "{off}");
        h.insert(
            "date",
            httpdate::fmt_http_date(SystemTime::now()).parse().unwrap(),
        );
        r.observe_date(&h);
        assert_eq!(r.clock_offset_ms.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn cached_date_is_ignored() {
        let r = Rest::new("http://x", None);
        let stale = SystemTime::now() - Duration::from_secs(168);
        let mut h = HeaderMap::new();
        h.insert("date", httpdate::fmt_http_date(stale).parse().unwrap());
        h.insert("age", "168".parse().unwrap());
        r.observe_date(&h);
        assert_eq!(r.clock_offset_ms.load(Ordering::Relaxed), 0);
        h.remove("age");
        h.insert("x-cache", "Hit from cloudfront".parse().unwrap());
        r.observe_date(&h);
        assert_eq!(r.clock_offset_ms.load(Ordering::Relaxed), 0);
        h.insert("x-cache", "Miss from cloudfront".parse().unwrap());
        r.observe_date(&h);
        assert!(r.clock_offset_ms.load(Ordering::Relaxed) < -150_000);
    }

    #[tokio::test(start_paused = true)]
    async fn limiter_waits_then_refuses() {
        let l = Limiter::new(1.0); // 10 tenths per 60s
        l.acquire(10, Prio::Write).await.unwrap();
        let t = tokio::time::Instant::now();
        // Needs 6s of refill for 1 tenth: queued, not refused.
        l.acquire(1, Prio::Write).await.unwrap();
        assert!(t.elapsed() >= Duration::from_secs(5));
        // 120 tenths would need ~12 minutes: refused.
        assert!(matches!(
            l.acquire(120, Prio::Write).await,
            Err(Error::RateLimited { .. })
        ));
        l.drain(30_000);
        assert!(matches!(
            l.acquire(10, Prio::Write).await,
            Err(Error::RateLimited { .. })
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn priorities_reads_reserve_criticals_bypass() {
        let l = Limiter::new(10.0); // 100 tenths, reads keep 20 back
        l.acquire(90, Prio::Write).await.unwrap();
        // Read would dip into the reserve: needs 12s of refill → refused.
        assert!(matches!(
            l.acquire(10, Prio::Read).await,
            Err(Error::RateLimited { .. })
        ));
        // Write may use the reserve, immediately.
        let t = tokio::time::Instant::now();
        l.acquire(10, Prio::Write).await.unwrap();
        assert_eq!(t.elapsed(), Duration::ZERO);
        // After a 429 drain, cancels/closes still go out at once; writes don't.
        l.drain(60_000);
        l.acquire(5, Prio::Critical).await.unwrap();
        assert_eq!(t.elapsed(), Duration::ZERO);
        assert!(matches!(
            l.acquire(10, Prio::Write).await,
            Err(Error::RateLimited { .. })
        ));
    }
}
