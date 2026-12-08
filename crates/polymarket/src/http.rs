//! Shared REST plumbing: JSON GET/POST, error mapping to `desk_model::Error`.

use std::time::Duration;

use desk_model::{Error, Result};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Used when a 429 carries no `Retry-After`.
const DEFAULT_RETRY_MS: u64 = 2_000;

pub(crate) struct Http {
    client: reqwest::Client,
    base: String,
}

impl Http {
    pub fn new(base: &str) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .expect("reqwest client");
        Self {
            client,
            base: base.trim_end_matches('/').to_string(),
        }
    }

    pub async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T> {
        let url = format!("{}{path}", self.base);
        send(self.client.get(url).query(query)).await
    }

    /// Polymarket's batch reads are POSTs (no auth, no side effects).
    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T> {
        let url = format!("{}{path}", self.base);
        send(self.client.post(url).json(body)).await
    }
}

async fn send<T: DeserializeOwned>(rb: reqwest::RequestBuilder) -> Result<T> {
    let resp = rb.send().await.map_err(net_err)?;
    let status = resp.status().as_u16();
    let retry_after_ms = resp
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<f64>().ok())
        .map(|secs| (secs * 1000.0) as u64);
    let body = resp.text().await.map_err(net_err)?;
    if !(200..300).contains(&status) {
        tracing::debug!(status, body = %truncate(&body), "polymarket http error");
        return Err(map_error(status, &body, retry_after_ms));
    }
    serde_json::from_str(&body).map_err(|e| Error::Decode(format!("{e}: {}", truncate(&body))))
}

fn net_err(e: reqwest::Error) -> Error {
    if e.is_timeout() {
        Error::Timeout
    } else {
        Error::Network(e.without_url().to_string())
    }
}

/// Polymarket errors: `{"error": "..."}` (Gamma adds `type`). No machine codes, so the status is
/// the code.
pub(crate) fn map_error(status: u16, body: &str, retry_after_ms: Option<u64>) -> Error {
    match status {
        429 => Error::RateLimited {
            retry_after_ms: retry_after_ms.unwrap_or(DEFAULT_RETRY_MS),
        },
        400 | 404 | 422 => {
            let v: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            Error::Rejected {
                code: status.to_string(),
                message: v["error"].as_str().unwrap_or(body).to_string(),
            }
        }
        _ => Error::Http {
            status,
            body: truncate(body),
        },
    }
}

/// Polymarket sends every price/size as a decimal string.
pub(crate) fn num(s: &str) -> Result<f64> {
    s.parse()
        .map_err(|_| Error::Decode(format!("bad number {s:?}")))
}

fn truncate(s: &str) -> String {
    s.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_mapping() {
        let nf = r#"{"error":"No orderbook exists for the requested token id"}"#;
        assert!(matches!(
            map_error(404, nf, None),
            Error::Rejected { code, message } if code == "404" && message.starts_with("No orderbook")
        ));
        let gamma = r#"{"type":"not found error","error":"id not found"}"#;
        assert!(
            matches!(map_error(404, gamma, None), Error::Rejected { message, .. } if message == "id not found")
        );
        let long = r#"{"error":"invalid filters: 'startTs' and 'endTs' interval is too long"}"#;
        assert!(matches!(map_error(400, long, None), Error::Rejected { .. }));
        assert!(matches!(
            map_error(429, "", Some(3_000)),
            Error::RateLimited {
                retry_after_ms: 3_000
            }
        ));
        assert!(matches!(
            map_error(429, "", None),
            Error::RateLimited {
                retry_after_ms: DEFAULT_RETRY_MS
            }
        ));
        assert!(matches!(
            map_error(502, "bad gateway", None),
            Error::Http { status: 502, .. }
        ));
    }
}
