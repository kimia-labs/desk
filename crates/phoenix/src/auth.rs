//! Optional JWT login (higher API limits, notifications). Trading does not need it.
//!
//! nonce -> sign exact UTF-8 `message` (SignPurpose::Login) -> access (900 s) + refresh (7 d, single use).
//! `access_token` refreshes when < REFRESH_EARLY remains; the refresh token rotates on every use.

use std::time::Duration;

use desk_model::{Error, Result, SignPurpose, Signer};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::rest::Http;

const REFRESH_EARLY: Duration = Duration::from_secs(120);

#[derive(Debug, Deserialize)]
pub struct Nonce {
    pub nonce_id: String,
    pub message: String,
}

#[derive(Debug, Serialize)]
struct LoginReq<'a> {
    wallet_pubkey: String,
    signature: String,
    nonce_id: &'a str,
}

#[derive(Debug, Serialize)]
struct RefreshReq<'a> {
    refresh_token: &'a str,
}

#[derive(Debug, Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub expires_in: u64,
    pub refresh_token: String,
    pub refresh_expires_in: u64,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub access_token: String,
    pub access_expires: Instant,
    pub refresh_token: String,
    pub refresh_expires: Instant,
}

impl Session {
    pub fn from_tokens(t: Tokens, now: Instant) -> Self {
        Self {
            access_token: t.access_token,
            access_expires: now + Duration::from_secs(t.expires_in),
            refresh_token: t.refresh_token,
            refresh_expires: now + Duration::from_secs(t.refresh_expires_in),
        }
    }
}

/// What `access_token` must do given the session and the clock.
#[derive(Debug, PartialEq, Eq)]
pub enum Need {
    Valid,
    Refresh,
    Login,
}

pub fn need(s: Option<&Session>, now: Instant) -> Need {
    match s {
        Some(s) if s.access_expires > now + REFRESH_EARLY => Need::Valid,
        Some(s) if s.refresh_expires > now + Duration::from_secs(5) => Need::Refresh,
        _ => Need::Login,
    }
}

#[derive(Default)]
pub struct Auth {
    session: Mutex<Option<Session>>,
}

impl Auth {
    /// Full login. Prompts Touch ID via the signer.
    pub async fn login(&self, http: &Http, signer: &dyn Signer) -> Result<String> {
        let pk = signer.pubkey().to_string();
        let n: Nonce = http
            .get(&format!("/v1/auth/nonce?wallet_pubkey={pk}"))
            .await?;
        if !n.message.contains(&pk) {
            return Err(Error::Auth("nonce message is not for this wallet".into()));
        }
        let sig = signer
            .sign(n.message.as_bytes(), SignPurpose::Login)
            .await?;
        let req = LoginReq {
            wallet_pubkey: pk,
            signature: sig.to_base58(),
            nonce_id: &n.nonce_id,
        };
        let t: Tokens = http
            .post("/v1/auth/login/wallet", &req, None)
            .await
            .map_err(auth_err)?;
        let s = Session::from_tokens(t, Instant::now());
        let tok = s.access_token.clone();
        *self.session.lock().await = Some(s);
        Ok(tok)
    }

    /// Valid bearer token, refreshing early; logs in again only if `signer` is given.
    pub async fn access_token(&self, http: &Http, signer: Option<&dyn Signer>) -> Result<String> {
        let mut guard = self.session.lock().await;
        match need(guard.as_ref(), Instant::now()) {
            Need::Valid => return Ok(guard.as_ref().expect("valid").access_token.clone()),
            Need::Refresh => {
                let rt = guard.as_ref().expect("refresh").refresh_token.clone();
                match http
                    .post::<Tokens, _>("/v1/auth/refresh", &RefreshReq { refresh_token: &rt }, None)
                    .await
                {
                    Ok(t) => {
                        let s = Session::from_tokens(t, Instant::now());
                        let tok = s.access_token.clone();
                        *guard = Some(s);
                        return Ok(tok);
                    }
                    // Terminal: invalid_refresh_token | refresh_expired | session_missing.
                    Err(Error::Http { status, .. }) if (400..500).contains(&status) => {
                        *guard = None
                    }
                    Err(e) => return Err(e),
                }
            }
            Need::Login => {}
        }
        drop(guard);
        match signer {
            Some(s) => self.login(http, s).await,
            None => Err(Error::Auth("phoenix login required".into())),
        }
    }

    /// Current refresh token, for the app to keep in the Keychain.
    pub async fn refresh_token(&self) -> Option<String> {
        self.session
            .lock()
            .await
            .as_ref()
            .map(|s| s.refresh_token.clone())
    }

    /// Restore from the Keychain; the next `access_token` call refreshes it.
    pub async fn restore(&self, refresh_token: String) {
        let now = Instant::now();
        *self.session.lock().await = Some(Session {
            access_token: String::new(),
            access_expires: now,
            refresh_token,
            refresh_expires: now + Duration::from_secs(7 * 24 * 3600),
        });
    }
}

fn auth_err(e: Error) -> Error {
    match e {
        Error::Http { status, body } if status == 400 || status == 401 => Error::Auth(body),
        e => e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_parse_and_refresh_window() {
        let t: Tokens = serde_json::from_str(
            r#"{"token_type":"Bearer","access_token":"a","expires_in":900,"refresh_token":"r","refresh_expires_in":604800}"#,
        )
        .unwrap();
        let now = Instant::now();
        let s = Session::from_tokens(t, now);
        assert_eq!(need(Some(&s), now), Need::Valid);
        assert_eq!(
            need(Some(&s), now + Duration::from_secs(790)),
            Need::Refresh
        );
        assert_eq!(
            need(Some(&s), now + Duration::from_secs(604_800)),
            Need::Login
        );
        assert_eq!(need(None, now), Need::Login);
    }

    #[test]
    fn nonce_parse() {
        let n: Nonce = serde_json::from_str(r#"{"nonce_id":"nonce-1","message":"phoenix-wallet-login-v1\nwallet:abc\nnonce:nonce-1\nexpires_at:2026-12-07T00:00:00Z","expires_at":"2026-12-07T00:00:00Z"}"#).unwrap();
        assert!(n.message.starts_with("phoenix-wallet-login-v1\nwallet:abc"));
    }
}
