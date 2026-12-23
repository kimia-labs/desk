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
const LOGIN_HEADER: &str = "phoenix-wallet-login-v1";
/// Longest nonce life we sign for: a far expiry makes the signature replayable longer.
const MAX_NONCE_TTL_S: i64 = 15 * 60;

#[derive(Debug, Deserialize)]
pub struct Nonce {
    pub nonce_id: String,
    pub message: String,
}

// No `Debug` from here to `Session`: what holds a token or a signature must not reach a log.
#[derive(Serialize)]
struct LoginReq<'a> {
    wallet_pubkey: String,
    signature: String,
    nonce_id: &'a str,
}

#[derive(Serialize)]
struct RefreshReq<'a> {
    refresh_token: &'a str,
}

#[derive(Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub expires_in: u64,
    pub refresh_token: String,
    pub refresh_expires_in: u64,
}

#[derive(Clone)]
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
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        // Login signs silently in the unlock window: sign only the exact expected shape.
        check_login_message(&n.message, &pk, &n.nonce_id, now)?;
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

/// Exactly `{LOGIN_HEADER}\nwallet:{pk}\nnonce:{nonce_id}\nexpires_at:{RFC 3339 UTC}`, expiring
/// within `MAX_NONCE_TTL_S` of `now` (unix s).
pub fn check_login_message(msg: &str, pk: &str, nonce_id: &str, now: i64) -> Result<()> {
    let bad = |why: &str| {
        Err(Error::Auth(format!(
            "refusing to sign login message: {why}"
        )))
    };
    let lines: Vec<&str> = msg.split('\n').collect();
    let [head, wallet, nonce, expiry] = lines[..] else {
        return bad("unexpected shape");
    };
    if head != LOGIN_HEADER {
        return bad("unknown header");
    }
    if wallet.strip_prefix("wallet:") != Some(pk) {
        return bad("not this wallet");
    }
    if nonce_id.is_empty() || nonce.strip_prefix("nonce:") != Some(nonce_id) {
        return bad("nonce mismatch");
    }
    match expiry.strip_prefix("expires_at:").and_then(unix_utc) {
        Some(t) if t > now && t <= now + MAX_NONCE_TTL_S => Ok(()),
        Some(_) => bad("expired or too far out"),
        None => bad("bad expiry"),
    }
}

/// Strict `YYYY-MM-DDTHH:MM:SSZ` -> unix seconds.
fn unix_utc(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let shape = b.len() == 20
        && [
            (4, b'-'),
            (7, b'-'),
            (10, b'T'),
            (13, b':'),
            (16, b':'),
            (19, b'Z'),
        ]
        .iter()
        .all(|&(i, c)| b[i] == c);
    let n = |a: usize, z: usize| {
        b[a..z]
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| s[a..z].parse::<i64>().ok())
            .flatten()
    };
    if !shape {
        return None;
    }
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (hh, mm, ss) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // Days from civil (Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let (era, mp) = (y.div_euclid(400), (m + 9) % 12);
    let yoe = y - era * 400;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + (153 * mp + 2) / 5 + d - 1;
    Some((era * 146_097 + doe - 719_468) * 86_400 + hh * 3600 + mm * 60 + ss)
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
        let now = 1_796_601_600 - 300; // 5 min before expires_at
        assert!(check_login_message(&n.message, "abc", "nonce-1", now).is_ok());
    }

    #[test]
    fn login_message_rejects_anything_else() {
        let msg = |w: &str, n: &str, e: &str| {
            format!("phoenix-wallet-login-v1\nwallet:{w}\nnonce:{n}\nexpires_at:{e}")
        };
        let ok = msg("abc", "n1", "2026-12-07T00:00:00Z");
        let now = 1_796_601_600 - 60;
        let chk = |m: &str, n: i64| check_login_message(m, "abc", "n1", n).is_ok();
        assert!(chk(&ok, now));
        assert!(!chk(&ok, now + 60), "expired");
        assert!(!chk(&ok, now - MAX_NONCE_TTL_S), "too far out");
        assert!(!chk(&msg("abcd", "n1", "2026-12-07T00:00:00Z"), now));
        assert!(!chk(&msg("abc", "n2", "2026-12-07T00:00:00Z"), now));
        assert!(!chk(&msg("abc", "n1", "2026-12-07T00:00:00+01:00"), now));
        assert!(!chk(&format!("{ok}\ntransfer:all"), now));
        assert!(!chk(&ok.replace("-v1", "-v2"), now));
        assert!(!chk("abc n1", now));
        assert!(
            !check_login_message(&msg("abc", "", "2026-12-07T00:00:00Z"), "abc", "", now).is_ok()
        );
        assert_eq!(unix_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(unix_utc("2000-02-29T12:34:56Z"), Some(951_827_696));
        assert_eq!(unix_utc("2026-13-01T00:00:00Z"), None);
        assert_eq!(unix_utc("2026-+1-01T00:00:00Z"), None);
    }
}
