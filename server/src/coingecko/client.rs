//! CoinGecko REST client: keyed header, encoded paths, retries, status mapping, credit metering.

use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_model::{Error, Result};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};
use reqwest::{RequestBuilder, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Request;

use super::dto::KeyInfo;
use super::limit::{Class, Limiter, Meter, MeterState};
use crate::config::{Config, Secret};
use crate::history::now_secs;

const AUTH_HEADER: &str = "x-cg-pro-api-key";
const TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
/// First 5xx/network retry waits this long, the second three times as long (±20% each).
const RETRY_DELAY: Duration = Duration::from_millis(250);
const SERVER_RETRIES: u32 = 2;
const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(60);
const AUTH_REJECTED: &str = "CoinGecko key rejected";
/// Everything but RFC 3986 unreserved characters, so a segment can never add `/`, `?` or `#`.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub(crate) struct CgClient {
    http: reqwest::Client,
    base: String,
    ws_url: String,
    auth: HeaderValue,
    limiter: Limiter,
    meter: Mutex<Meter>,
    auth_failed: AtomicBool,
    retry_delay: Duration,
    daily_cap: u32,
}

impl fmt::Debug for CgClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CgClient")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

impl CgClient {
    pub fn new(key: &Secret, cfg: &Config) -> Result<Self> {
        let mut auth = HeaderValue::from_str(key.expose())
            .map_err(|_| Error::Auth("CoinGecko key is not a valid header value".into()))?;
        auth.set_sensitive(true);
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(network_error)?;
        Ok(Self {
            http,
            base: cfg.cg_base_url.trim_end_matches('/').to_owned(),
            ws_url: cfg.cg_ws_url.clone(),
            auth,
            limiter: Limiter::new(cfg.cg_rpm),
            meter: Mutex::new(Meter::new(f64::from(cfg.cg_daily_credits))),
            auth_failed: AtomicBool::new(false),
            retry_delay: RETRY_DELAY,
            daily_cap: cfg.cg_daily_credits,
        })
    }

    /// Set by any 401: the key is dead until restart, so no further upstream calls are made.
    pub fn auth_failed(&self) -> bool {
        self.auth_failed.load(Ordering::Relaxed)
    }

    /// GET `{base}/{path...}?{query}`. Every attempt, retries included, takes a limiter token.
    pub async fn get<T: DeserializeOwned>(
        &self,
        path: &[&str],
        query: &[(&str, String)],
        class: Class,
    ) -> Result<T> {
        self.meter.lock().unwrap().check(class, now_secs())?;
        let mut retries = Retries::default();
        loop {
            if self.auth_failed() {
                return Err(Error::Auth(AUTH_REJECTED.into()));
            }
            self.limiter.acquire(class).await?;
            let err = match self.send(path, query, class).await {
                Ok(value) => return Ok(value),
                Err(err) => err,
            };
            let Some(wait) = retries.next_wait(&err, class, self.retry_delay) else {
                return Err(err);
            };
            tokio::time::sleep(wait).await;
        }
    }

    /// Pulls `/key` into the meter: account-wide spend and the day's budget.
    pub async fn sync_key(&self) -> Result<()> {
        let key: KeyInfo = self.get(&["key"], &[], Class::System).await?;
        self.meter.lock().unwrap().sync(
            key.current_total_monthly_calls,
            key.current_remaining_monthly_calls,
            self.daily_cap,
            now_secs(),
        );
        Ok(())
    }

    /// Stream socket handshake, keyed by header like REST. Fails while REST calls would.
    pub fn socket_request(&self) -> Result<Request> {
        self.meter
            .lock()
            .unwrap()
            .check(Class::System, now_secs())?;
        if self.auth_failed() {
            return Err(Error::Auth(AUTH_REJECTED.into()));
        }
        let mut req = self
            .ws_url
            .as_str()
            .into_client_request()
            .map_err(|e| Error::Network(format!("bad CG_WS_URL: {e}")))?;
        req.headers_mut().insert(AUTH_HEADER, self.auth.clone());
        Ok(req)
    }

    /// Every socket data message is metered.
    pub fn ws_message(&self) {
        self.meter.lock().unwrap().ws_message(now_secs());
    }

    /// `(status, spent today, day budget)` for `/health`.
    pub fn usage(&self) -> (&'static str, f64, f64) {
        let now = now_secs();
        let meter = self.meter.lock().unwrap();
        let status = match (self.auth_failed(), meter.state(now)) {
            (true, _) => "auth_failed",
            (false, MeterState::Exhausted { .. }) => "exhausted",
            (false, MeterState::Open) => "ok",
        };
        (status, meter.spent_today(now), meter.budget())
    }

    async fn send<T: DeserializeOwned>(
        &self,
        path: &[&str],
        query: &[(&str, String)],
        class: Class,
    ) -> Result<T> {
        let response = self
            .request(path, query)
            .send()
            .await
            .map_err(network_error)?;
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS {
            let wait = retry_after(response.headers());
            self.limiter.cooldown(wait);
            return Err(Error::RateLimited {
                retry_after_ms: wait.as_millis() as u64,
            });
        }
        let body = response.bytes().await.map_err(network_error)?;
        if status != StatusCode::OK {
            return Err(self.fail(status.as_u16(), &body));
        }
        self.meter.lock().unwrap().spend(class, 1.0, now_secs());
        decode(&body)
    }

    fn fail(&self, status: u16, body: &[u8]) -> Error {
        let err = map_status(status, body);
        if matches!(err, Error::Auth(_)) {
            self.auth_failed.store(true, Ordering::Relaxed);
        }
        err
    }

    fn request(&self, path: &[&str], query: &[(&str, String)]) -> RequestBuilder {
        let mut url = self.base.clone();
        for segment in path {
            url.push('/');
            url.push_str(&seg(segment));
        }
        self.http
            .get(url)
            .header(AUTH_HEADER, self.auth.clone())
            .query(query)
    }
}

#[derive(Default)]
struct Retries {
    server: u32,
    rate_limited: bool,
}

impl Retries {
    /// How long to sleep before the next attempt, or `None` to give up with `err`.
    fn next_wait(&mut self, err: &Error, class: Class, base: Duration) -> Option<Duration> {
        match err {
            Error::Network(_) if self.server < SERVER_RETRIES => {
                let wait = jittered(base * 3u32.pow(self.server));
                self.server += 1;
                Some(wait)
            }
            // The limiter cooldown already holds the next acquire until Retry-After.
            Error::RateLimited { .. } if class != Class::Interactive && !self.rate_limited => {
                self.rate_limited = true;
                Some(Duration::ZERO)
            }
            _ => None,
        }
    }
}

/// CoinGecko's status plus `error_code` (top level or under `status`) as a desk error.
fn map_status(status: u16, body: &[u8]) -> Error {
    match (status, error_code(body)) {
        (401, _) | (_, Some(10002 | 10010)) => Error::Auth(AUTH_REJECTED.into()),
        (400, _) => rejected("cg_bad_request"),
        (403, Some(10005)) => rejected("cg_plan"),
        (403, _) => rejected("cg_blocked"),
        (404, _) => rejected("not_found"),
        (500.., _) => Error::Network(format!("CoinGecko http {status}")),
        _ => Error::Http {
            status,
            body: String::new(),
        },
    }
}

fn error_code(body: &[u8]) -> Option<u64> {
    let json: Value = serde_json::from_slice(body).ok()?;
    json["status"]["error_code"]
        .as_u64()
        .or_else(|| json["error_code"].as_u64())
}

fn rejected(code: &str) -> Error {
    Error::Rejected {
        code: code.into(),
        message: "CoinGecko refused the request".into(),
    }
}

/// serde_json messages can quote the body, so only the error class and position are kept.
fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<T> {
    serde_json::from_slice(body).map_err(|e| {
        Error::Decode(format!(
            "CoinGecko {:?} error at line {} column {}",
            e.classify(),
            e.line(),
            e.column()
        ))
    })
}

fn retry_after(headers: &HeaderMap) -> Duration {
    headers
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok()?.trim().parse().ok())
        .map_or(DEFAULT_RETRY_AFTER, Duration::from_secs)
}

/// reqwest puts the URL (path and query) in its messages; it must never reach errors or logs.
fn network_error(e: reqwest::Error) -> Error {
    Error::Network(e.without_url().to_string())
}

fn jittered(delay: Duration) -> Duration {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let unit = f64::from(nanos % 1_000) / 1_000.0;
    delay.mul_f64(0.8 + 0.4 * unit)
}

fn seg(s: &str) -> String {
    utf8_percent_encode(s, SEGMENT).to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::coingecko::fake::{Fake, Reply};
    use crate::history::now_secs;
    use serde_json::{Value, json};

    const CLOSED_PORT: &str = "http://127.0.0.1:9/api/v3";

    /// `CG_RPM=1` makes refill negligible, so token counts stay exact during a test.
    pub fn client(base: &str, key: &str) -> CgClient {
        let cfg = Config::from_lookup(|name| match name {
            "CG_API_KEY" => Some(key.into()),
            "CG_BASE_URL" => Some(base.into()),
            "CG_WS_URL" => Some("ws://127.0.0.1:9".into()),
            "CG_RPM" => Some("1".into()),
            _ => None,
        })
        .unwrap();
        let mut client = CgClient::new(cfg.cg_api_key.as_ref().unwrap(), &cfg).unwrap();
        client.retry_delay = Duration::from_millis(5);
        client
    }

    async fn get(client: &CgClient, path: &str) -> Result<Value> {
        client.get(&[path], &[], Class::Interactive).await
    }

    #[tokio::test]
    async fn sends_key_header_never_in_url() {
        let fake = Fake::start().await;
        fake.reply("/ping", [Reply::ok(json!({ "gecko_says": "ok" }))]);
        let client = client(&fake.url, "test");
        let query = [("vs_currency", "usd".to_owned())];
        let reply: Value = client
            .get(&["ping"], &query, Class::Interactive)
            .await
            .unwrap();
        assert_eq!(reply["gecko_says"], "ok");
        assert_eq!(fake.keys(), ["test"]);
        assert_eq!(fake.uris(), ["/ping?vs_currency=usd"]);
    }

    #[test]
    fn debug_never_shows_key() {
        let client = client(CLOSED_PORT, "test-key-xyz");
        let request = client.request(&["ping"], &[]).build().unwrap();
        for printed in [format!("{client:?}"), format!("{request:?}")] {
            assert!(!printed.contains("test-key-xyz"), "key leaked");
        }
    }

    #[tokio::test]
    async fn status_map() {
        let rejected = |code: &str| format!("Rejected {{ code: {code:?}");
        let rows = [
            (Reply::status(400, json!({})), rejected("cg_bad_request")),
            (Reply::status(401, json!({})), "Auth(".to_owned()),
            (Reply::error_code(403, 10005), rejected("cg_plan")),
            (Reply::error_code(403, 1020), rejected("cg_blocked")),
            (Reply::status(404, json!({})), rejected("not_found")),
            (
                Reply::status(429, json!({})).retry_after(7),
                "RateLimited { retry_after_ms: 7000 }".to_owned(),
            ),
            (Reply::status(500, json!({})), "Network(".to_owned()),
        ];
        let fake = Fake::start().await;
        for (row, (reply, expected)) in rows.into_iter().enumerate() {
            let path = format!("row{row}");
            fake.reply(&format!("/{path}"), [reply]);
            let err = get(&client(&fake.url, "test"), &path).await.unwrap_err();
            let printed = format!("{err:?}");
            assert!(printed.starts_with(&expected), "row {row}: {printed}");
        }
    }

    #[tokio::test]
    async fn auth_failure_sets_global_state() {
        let fake = Fake::start().await;
        fake.reply("/a", [Reply::status(401, json!({}))]);
        let client = client(&fake.url, "test");
        assert!(matches!(get(&client, "a").await, Err(Error::Auth(_))));
        assert!(client.auth_failed());
        assert!(matches!(get(&client, "a").await, Err(Error::Auth(_))));
        assert_eq!(fake.hits("/a"), 1);
    }

    #[tokio::test]
    async fn retries_5xx_twice_and_reacquire() {
        let fake = Fake::start().await;
        fake.reply("/a", [Reply::status(500, json!({}))]);
        let client = client(&fake.url, "test");
        let before = client.limiter.tokens();
        assert!(matches!(get(&client, "a").await, Err(Error::Network(_))));
        assert_eq!(fake.hits("/a"), 3);
        let taken = before - client.limiter.tokens();
        assert!((taken - 3.0).abs() < 0.01, "took {taken} tokens");
    }

    #[tokio::test]
    async fn meters_only_http_200() {
        let fake = Fake::start().await;
        fake.reply(
            "/a",
            [
                Reply::status(500, json!({})),
                Reply::ok(json!({ "ok": true })),
            ],
        );
        let client = client(&fake.url, "test");
        get(&client, "a").await.unwrap();
        assert_eq!(fake.hits("/a"), 2);
        assert_eq!(client.meter.lock().unwrap().spent_today(now_secs()), 1.0);
    }

    #[tokio::test]
    async fn network_error_message_has_no_url() {
        let client = client(CLOSED_PORT, "test");
        let query = [("query", "secret-query".to_owned())];
        let err = client
            .get::<Value>(&["coins", "list"], &query, Class::Interactive)
            .await
            .unwrap_err();
        let Error::Network(message) = err else {
            panic!("expected Network, got {err:?}");
        };
        for part in ["127.0.0.1:", "/coins", "secret-query"] {
            assert!(!message.contains(part), "{part} in {message}");
        }
    }

    #[tokio::test]
    async fn key_sync_feeds_meter() {
        let fake = Fake::start().await;
        let key = json!({ "rate_limit_request_per_minute": 500, "current_total_monthly_calls": 40, "current_remaining_monthly_calls": 0 });
        fake.reply("/key", [Reply::ok(key)]);
        let client = client(&fake.url, "test");
        client.sync_key().await.unwrap();
        let (status, spent, budget) = client.usage();
        assert_eq!((status, budget), ("exhausted", 0.0));
        assert_eq!(spent, 1.0, "the /key call itself is metered");
        let err = get(&client, "key").await.unwrap_err();
        assert!(matches!(err, Error::RateLimited { .. }), "{err:?}");
        assert_eq!(
            fake.hits("/key"),
            1,
            "exhausted meter makes no upstream call"
        );
    }

    #[test]
    fn path_segments_are_encoded() {
        assert_eq!(seg("a/b"), "a%2Fb");
    }
}
