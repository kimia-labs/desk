use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

/// One error type for every venue so the UI can show a consistent reason.
#[derive(Debug, Clone, Error)]
pub enum Error {
    #[error("network: {0}")]
    Network(String),
    #[error("timeout")]
    Timeout,
    #[error("http {status}: {body}")]
    Http { status: u16, body: String },
    #[error("rate limited, retry in {retry_after_ms}ms")]
    RateLimited { retry_after_ms: u64 },
    /// Venue refused the request (bad params, insufficient margin…). `code` is the venue's own.
    #[error("rejected ({code}): {message}")]
    Rejected { code: String, message: String },
    #[error("not available in your region")]
    GeoBlocked,
    /// Wallet has no account on the venue yet (Pacifica 404 "Account not found", Phoenix unregistered).
    #[error("not onboarded")]
    NotOnboarded,
    /// Missing/invalid API key or login.
    #[error("auth: {0}")]
    Auth(String),
    /// Signing failed or user cancelled Touch ID.
    #[error("signer: {0}")]
    Signer(String),
    #[error("decode: {0}")]
    Decode(String),
    /// Request may or may not have reached the venue (5xx / timeout after send).
    /// Caller must reconcile by client order id before retrying.
    #[error("outcome unknown: {0}")]
    Unknown(String),
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// An account history with more rows than Desk reads in one go.
    pub fn too_long(what: &str) -> Self {
        Self::Rejected {
            code: "too_long".into(),
            message: format!("{what}: too many rows to read"),
        }
    }
}
