use desk_model::Error;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum ErrorKind {
    Network,
    Timeout,
    Http,
    RateLimited,
    Rejected,
    GeoBlocked,
    NotOnboarded,
    Auth,
    Signer,
    Decode,
    /// Order may or may not have reached the venue: call `order_status` before retrying.
    Unknown,
    Other,
}

/// Every app command's error, and every desk-server REST error body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS), ts(optional_fields))]
pub struct ErrorDto {
    pub kind: ErrorKind,
    pub message: String,
    /// Venue code (`Rejected`) or HTTP status (`Http`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
}

impl From<Error> for ErrorDto {
    fn from(e: Error) -> Self {
        let message = match &e {
            // the code travels in `code`; the user reads the venue's sentence, not "rejected (1): …"
            Error::Rejected { message, .. } => message.clone(),
            _ => e.to_string(),
        };
        let (kind, code, retry_after_ms) = match e {
            Error::Network(_) => (ErrorKind::Network, None, None),
            Error::Timeout => (ErrorKind::Timeout, None, None),
            Error::Http { status, .. } => (ErrorKind::Http, Some(status.to_string()), None),
            Error::RateLimited { retry_after_ms } => {
                (ErrorKind::RateLimited, None, Some(retry_after_ms))
            }
            Error::Rejected { code, .. } => (ErrorKind::Rejected, Some(code), None),
            Error::GeoBlocked => (ErrorKind::GeoBlocked, None, None),
            Error::NotOnboarded => (ErrorKind::NotOnboarded, None, None),
            Error::Auth(_) => (ErrorKind::Auth, None, None),
            Error::Signer(_) => (ErrorKind::Signer, None, None),
            Error::Decode(_) => (ErrorKind::Decode, None, None),
            Error::Unknown(_) => (ErrorKind::Unknown, None, None),
            Error::Other(_) => (ErrorKind::Other, None, None),
        };
        Self {
            kind,
            message,
            code,
            retry_after_ms,
        }
    }
}
