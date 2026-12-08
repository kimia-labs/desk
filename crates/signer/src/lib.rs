//! desk-signer: ed25519 Solana keys stored in the macOS Keychain (service "Desk"), unlocked
//! with Touch ID / password, signing via `desk_model::Signer`. See README.md.
//!
//! Policy (`Keystore::sign_blocking`):
//! - `TouchIdMode::EveryTrade` (default): every signature prompts.
//! - `TouchIdMode::Window { minutes }`: one prompt keeps the key in memory for `minutes`, for
//!   `SignPurpose::Trade` / `Login` only. `Approve` / `Deposit` / `Withdraw` and `export` always
//!   prompt and never open a window.
//! - `Keystore::lock()` wipes every unlocked key. The app calls it on sleep, screen lock and quit.

mod import;
#[cfg(target_os = "macos")]
mod macos;

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime};

use async_trait::async_trait;
use desk_model::{Error, Pubkey, Result, SignPurpose, Signature, Signer};
use ed25519_dalek::{Signer as _, SigningKey};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

pub use import::{SOLANA_PATH, parse_secret, seed_from_base58, seed_from_mnemonic, slip10_ed25519};
#[cfg(target_os = "macos")]
pub use macos::{KeychainVault, Protection};

/// Keychain service name for every item this crate writes.
pub const SERVICE: &str = "Desk";
/// Main wallet key name.
pub const MAIN: &str = "main";
/// Pacifica agent key name. Same protection as `MAIN` (agent keys can likely withdraw).
pub const PACIFICA_AGENT: &str = "pacifica_agent";

/// Secret value: zeroized on drop, `Debug` redacted. Read with `expose()`.
pub struct Secret<T: Zeroize>(Zeroizing<T>);

impl<T: Zeroize> Secret<T> {
    pub fn new(v: T) -> Self {
        Self(Zeroizing::new(v))
    }
    pub fn expose(&self) -> &T {
        &self.0
    }
}

impl<T: Zeroize> fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// 32-byte ed25519 seed (the Solana "private key" half).
pub type Seed = Secret<[u8; 32]>;

pub fn pubkey_of(seed: &Seed) -> Pubkey {
    Pubkey(
        SigningKey::from_bytes(seed.expose())
            .verifying_key()
            .to_bytes(),
    )
}

/// User pref (Settings > Security). JSON: `{"mode":"every_trade"}` | `{"mode":"window","minutes":15}`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum TouchIdMode {
    #[default]
    EveryTrade,
    /// UI offers 5 / 15 / 60. Accepted range 1..=60.
    Window { minutes: u32 },
}

/// Storage + unlock backend. Real: `KeychainVault` (macOS). Tests: in-memory fake.
/// `open` is the only call that may prompt (Touch ID / password); this is the injectable
/// authenticator the policy logic is tested against.
///
/// Sealed plaintext is `seed || pubkey` (64 bytes); `Keystore` checks the binding on open.
pub trait Vault: Send + Sync {
    /// Plain Keychain item under `SERVICE`. No prompt. `None` if missing.
    fn get(&self, account: &str) -> Result<Option<Secret<Vec<u8>>>>;
    /// Create or replace.
    fn set(&self, account: &str, data: &[u8]) -> Result<()>;
    /// Ok if missing.
    fn delete(&self, account: &str) -> Result<()>;
    /// Wrap secret bytes for storage with the strongest protection available. Must not prompt.
    fn seal(&self, plain: &[u8]) -> Result<Secret<Vec<u8>>>;
    /// Prompt the user (showing `reason`), then unwrap. `Error::Signer("cancelled")` if declined.
    fn open(&self, blob: &[u8], reason: &str) -> Result<Secret<Vec<u8>>>;
    /// True if `blob` uses weaker protection than `seal` now gives (re-sealed after open).
    fn stale(&self, _blob: &[u8]) -> bool {
        false
    }
    /// Protection `seal` gives, for logs.
    fn kind(&self) -> &'static str {
        "custom"
    }
}

/// Monotonic + wall time. Unlock windows end when either passes the deadline: `Instant` stops
/// during system sleep on macOS, wall time does not.
pub trait Clock: Send + Sync {
    fn now(&self) -> (Instant, SystemTime);
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> (Instant, SystemTime) {
        (Instant::now(), SystemTime::now())
    }
}

/// Named keys (`MAIN`, `PACIFICA_AGENT`, ...) plus API-key helpers. Cheap to clone.
///
/// Keychain accounts: `pub:<name>` base58 pubkey (watch-only if alone), `key:<name>` sealed
/// `seed || pubkey`, `api:<name>` plain API secret.
#[derive(Clone)]
pub struct Keystore(Arc<Inner>);

struct Inner {
    vault: Box<dyn Vault>,
    clock: Box<dyn Clock>,
    state: Mutex<State>,
    /// Serializes prompts so concurrent trades share one Touch ID.
    prompt: Mutex<()>,
}

#[derive(Default)]
struct State {
    mode: TouchIdMode,
    /// `SigningKey` zeroizes itself on drop.
    keys: HashMap<String, Unlocked>,
    /// Bumped by `lock` / `set_mode` / `delete` so an in-flight prompt does not cache.
    epoch: u64,
}

struct Unlocked {
    key: SigningKey,
    until: Instant,
    until_wall: SystemTime,
}

impl State {
    fn purge(&mut self, (now, wall): (Instant, SystemTime)) {
        self.keys
            .retain(|_, u| now < u.until && wall < u.until_wall);
    }
}

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if ok {
        Ok(())
    } else {
        Err(Error::Signer(format!(
            "bad key name {name:?}: use [a-z0-9_]"
        )))
    }
}

fn reason(purpose: SignPurpose, name: &str) -> String {
    let what = match purpose {
        SignPurpose::Trade => "sign a trade",
        SignPurpose::Login => "log in to a venue",
        SignPurpose::Approve => "approve a venue setup",
        SignPurpose::Deposit => "sign a deposit",
        SignPurpose::Withdraw => "sign a WITHDRAWAL",
    };
    format!("{what} with your {name} key")
}

fn window_for(mode: TouchIdMode, purpose: SignPurpose) -> Option<Duration> {
    match (mode, purpose) {
        (TouchIdMode::Window { minutes }, SignPurpose::Trade | SignPurpose::Login) => {
            Some(Duration::from_secs(u64::from(minutes) * 60))
        }
        _ => None,
    }
}

fn check_expected(key: &SigningKey, expect: Option<Pubkey>) -> Result<()> {
    match expect {
        Some(pk) if pk.0 != key.verifying_key().to_bytes() => Err(Error::Signer(format!(
            "key changed since this signer was made (want {pk})"
        ))),
        _ => Ok(()),
    }
}

impl fmt::Debug for Keystore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = guard(&self.0.state);
        let names: Vec<&String> = s.keys.keys().collect();
        f.debug_struct("Keystore")
            .field("mode", &s.mode)
            .field("unlocked", &names)
            .finish()
    }
}

impl Keystore {
    pub fn new(vault: Box<dyn Vault>, clock: Box<dyn Clock>) -> Self {
        Self(Arc::new(Inner {
            vault,
            clock,
            state: Mutex::default(),
            prompt: Mutex::new(()),
        }))
    }

    /// Real Keychain backend; picks Secure Enclave or the dev fallback and logs which.
    #[cfg(target_os = "macos")]
    pub fn keychain() -> Self {
        Self::new(Box::new(KeychainVault::new()), Box::new(SystemClock))
    }

    pub fn mode(&self) -> TouchIdMode {
        guard(&self.0.state).mode
    }

    /// Changing mode wipes unlocked keys.
    pub fn set_mode(&self, mode: TouchIdMode) -> Result<()> {
        if let TouchIdMode::Window { minutes } = mode
            && !(1..=60).contains(&minutes)
        {
            return Err(Error::Signer(format!("window {minutes} min: want 1..=60")));
        }
        let mut s = guard(&self.0.state);
        s.mode = mode;
        s.keys.clear();
        s.epoch += 1;
        Ok(())
    }

    /// Wipe every unlocked key from memory. Call on sleep, screen lock, app quit (window end is
    /// automatic).
    pub fn lock(&self) {
        let mut s = guard(&self.0.state);
        s.keys.clear();
        s.epoch += 1;
    }

    /// New random keypair. Refuses to overwrite an existing name.
    pub fn create(&self, name: &str) -> Result<Pubkey> {
        let mut seed = Seed::new([0u8; 32]);
        getrandom::fill(&mut seed.0[..]).map_err(|e| Error::Signer(format!("rng: {e}")))?;
        self.store(name, &seed)
    }

    /// Base58 (64-byte keypair or 32-byte seed) or BIP39 phrase (m/44'/501'/0'/0').
    pub fn import(&self, name: &str, secret: &str) -> Result<Pubkey> {
        self.store(name, &parse_secret(secret)?)
    }

    /// Watch-only: balances/positions, no signing.
    pub fn import_watch_only(&self, name: &str, pubkey: &str) -> Result<Pubkey> {
        check_name(name)?;
        let pk = Pubkey::from_base58(pubkey.trim())?;
        self.ensure_free(name)?;
        self.0
            .vault
            .set(&format!("pub:{name}"), pk.to_string().as_bytes())?;
        Ok(pk)
    }

    fn ensure_free(&self, name: &str) -> Result<()> {
        let v = &self.0.vault;
        if v.get(&format!("pub:{name}"))?.is_some() || v.get(&format!("key:{name}"))?.is_some() {
            return Err(Error::Signer(format!(
                "key {name:?} exists; delete it first"
            )));
        }
        Ok(())
    }

    fn store(&self, name: &str, seed: &Seed) -> Result<Pubkey> {
        check_name(name)?;
        self.ensure_free(name)?;
        let pk = pubkey_of(seed);
        let blob = self.seal(seed)?;
        self.0.vault.set(&format!("key:{name}"), blob.expose())?;
        if let Err(e) = self
            .0
            .vault
            .set(&format!("pub:{name}"), pk.to_string().as_bytes())
        {
            let _ = self.0.vault.delete(&format!("key:{name}"));
            return Err(e);
        }
        tracing::info!(name, pubkey = %pk, protection = self.0.vault.kind(), "desk-signer: key stored");
        Ok(pk)
    }

    fn seal(&self, seed: &Seed) -> Result<Secret<Vec<u8>>> {
        let mut plain = Secret::new(Vec::with_capacity(64));
        plain.0.extend_from_slice(seed.expose());
        plain.0.extend_from_slice(&pubkey_of(seed).0);
        self.0.vault.seal(plain.expose())
    }

    /// `None` if no such key.
    pub fn pubkey(&self, name: &str) -> Result<Option<Pubkey>> {
        let Some(raw) = self.0.vault.get(&format!("pub:{name}"))? else {
            return Ok(None);
        };
        let s = std::str::from_utf8(raw.expose()).map_err(|e| Error::Decode(e.to_string()))?;
        Pubkey::from_base58(s).map(Some)
    }

    /// False for watch-only or missing keys.
    pub fn can_sign(&self, name: &str) -> Result<bool> {
        Ok(self.0.vault.get(&format!("key:{name}"))?.is_some())
    }

    /// Phantom-importable base58 64-byte keypair. Always prompts.
    pub fn export(&self, name: &str) -> Result<Secret<String>> {
        let _p = guard(&self.0.prompt);
        let seed = self.open(name, &format!("EXPORT your {name} private key"))?;
        let s = import::to_base58_keypair(&seed);
        Ok(Secret::new(s.as_str().to_owned()))
    }

    /// Removes key, pubkey and any unlocked copy; in-flight prompts will not cache. Ok if missing.
    pub fn delete(&self, name: &str) -> Result<()> {
        {
            let mut s = guard(&self.0.state);
            s.keys.remove(name);
            s.epoch += 1;
        }
        self.0.vault.delete(&format!("key:{name}"))?;
        self.0.vault.delete(&format!("pub:{name}"))
    }

    /// `Signer` for venue crates, pinned to the key's current pubkey: if the key is later
    /// replaced, this signer refuses to sign. Watch-only keys fail at sign time.
    pub fn signer(&self, name: &str) -> Result<KeySigner> {
        let pubkey = self
            .pubkey(name)?
            .ok_or_else(|| Error::Signer(format!("no key {name:?}")))?;
        Ok(KeySigner {
            ks: self.clone(),
            name: name.to_owned(),
            pubkey,
        })
    }

    /// Blocking (may show Touch ID). Async callers go through `KeySigner`.
    pub fn sign_blocking(&self, name: &str, msg: &[u8], purpose: SignPurpose) -> Result<Signature> {
        Ok(self.sign_inner(name, &[msg], purpose, None)?.remove(0))
    }

    /// All `msgs` under one prompt.
    fn sign_inner(
        &self,
        name: &str,
        msgs: &[&[u8]],
        purpose: SignPurpose,
        expect: Option<Pubkey>,
    ) -> Result<Vec<Signature>> {
        let sign_all = |k: &SigningKey| {
            msgs.iter()
                .map(|m| Signature(k.sign(m).to_bytes()))
                .collect()
        };
        let _p = guard(&self.0.prompt);
        // Mode and epoch read together: a concurrent set_mode/lock/delete bumps the epoch, so
        // this prompt's result is never cached under a stale mode.
        let (epoch, window) = {
            let mut s = guard(&self.0.state);
            let window = window_for(s.mode, purpose);
            if window.is_some() {
                s.purge(self.0.clock.now());
                if let Some(u) = s.keys.get(name) {
                    check_expected(&u.key, expect)?;
                    return Ok(sign_all(&u.key));
                }
            }
            (s.epoch, window)
        };
        let seed = self.open(name, &reason(purpose, name))?;
        let key = SigningKey::from_bytes(seed.expose());
        check_expected(&key, expect)?;
        let sig = sign_all(&key);
        if let Some(w) = window {
            let mut s = guard(&self.0.state);
            if s.epoch == epoch {
                let (now, wall) = self.0.clock.now();
                s.keys.insert(
                    name.to_owned(),
                    Unlocked {
                        key,
                        until: now + w,
                        until_wall: wall + w,
                    },
                );
                drop(s);
                self.schedule_expiry(w);
            }
        }
        Ok(sig)
    }

    /// Wipe expired keys when the window ends, not just at the next sign. The app should also
    /// call `lock()` on wake/sleep; this timer alone stalls while the Mac sleeps.
    // ponytail: one sleeping thread per unlock; fine at a few unlocks per hour.
    fn schedule_expiry(&self, after: Duration) {
        let weak: Weak<Inner> = Arc::downgrade(&self.0);
        std::thread::spawn(move || {
            std::thread::sleep(after);
            if let Some(inner) = weak.upgrade() {
                let now = inner.clock.now();
                guard(&inner.state).purge(now);
            }
        });
    }

    /// Prompts. Checks the sealed pubkey matches the seed and `pub:<name>`, and upgrades a
    /// weaker blob (dev fallback) to the current protection.
    fn open(&self, name: &str, why: &str) -> Result<Seed> {
        let account = format!("key:{name}");
        let blob = self
            .0
            .vault
            .get(&account)?
            .ok_or_else(|| Error::Signer(format!("{name:?} is watch-only or missing")))?;
        let plain = self.0.vault.open(blob.expose(), why)?;
        let p = plain.expose();
        if p.len() != 64 {
            return Err(Error::Signer(format!("{name:?}: bad sealed key length")));
        }
        let seed = Seed::new(p[..32].try_into().expect("32"));
        let pk = pubkey_of(&seed);
        if pk.0 != p[32..] || Some(pk) != self.pubkey(name)? {
            return Err(Error::Signer(format!(
                "{name:?}: stored key does not match its pubkey"
            )));
        }
        if self.0.vault.stale(blob.expose()) {
            let new = self.0.vault.seal(p)?;
            self.0.vault.set(&account, new.expose())?;
            tracing::info!(
                name,
                protection = self.0.vault.kind(),
                "desk-signer: key re-sealed"
            );
        }
        Ok(seed)
    }

    /// API secret (Jupiter key, ...) under `api:<name>`. No prompt.
    pub fn set_api_secret(&self, name: &str, secret: &[u8]) -> Result<()> {
        check_name(name)?;
        self.0.vault.set(&format!("api:{name}"), secret)
    }

    pub fn api_secret(&self, name: &str) -> Result<Option<Secret<Vec<u8>>>> {
        self.0.vault.get(&format!("api:{name}"))
    }

    pub fn delete_api_secret(&self, name: &str) -> Result<()> {
        self.0.vault.delete(&format!("api:{name}"))
    }
}

/// One named key as a `desk_model::Signer`.
#[derive(Clone)]
pub struct KeySigner {
    ks: Keystore,
    name: String,
    pubkey: Pubkey,
}

impl fmt::Debug for KeySigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeySigner")
            .field("name", &self.name)
            .field("pubkey", &self.pubkey)
            .finish()
    }
}

#[async_trait]
impl Signer for KeySigner {
    fn pubkey(&self) -> Pubkey {
        self.pubkey
    }

    async fn sign(&self, message: &[u8], purpose: SignPurpose) -> Result<Signature> {
        let (ks, name, msg, pk) = (
            self.ks.clone(),
            self.name.clone(),
            message.to_vec(),
            self.pubkey,
        );
        tokio::task::spawn_blocking(move || ks.sign_inner(&name, &[&msg], purpose, Some(pk)))
            .await
            .map_err(|e| Error::Signer(format!("sign task: {e}")))?
            .map(|mut s| s.remove(0))
    }

    async fn sign_many(
        &self,
        messages: &[Vec<u8>],
        purpose: SignPurpose,
    ) -> Result<Vec<Signature>> {
        let (ks, name, msgs, pk) = (
            self.ks.clone(),
            self.name.clone(),
            messages.to_vec(),
            self.pubkey,
        );
        tokio::task::spawn_blocking(move || {
            let refs: Vec<&[u8]> = msgs.iter().map(Vec::as_slice).collect();
            ks.sign_inner(&name, &refs, purpose, Some(pk))
        })
        .await
        .map_err(|e| Error::Signer(format!("sign task: {e}")))?
    }
}

#[cfg(test)]
mod tests;
