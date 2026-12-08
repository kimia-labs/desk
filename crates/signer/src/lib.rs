//! desk-signer: ed25519 Solana keys stored in the macOS Keychain (service "Desk"), unlocked
//! with Touch ID / password, signing via `desk_model::Signer`. See README.md.
//!
//! Policy (`Keystore::sign_blocking`):
//! - `TouchIdMode::Session { minutes }` (default, 30): one prompt (`unlock`, or the first trade
//!   while locked) loads every session key (`SESSION_KEYS`) into memory. They sign
//!   `SignPurpose::Trade` / `Login` without prompting until `minutes` pass with no activity
//!   (`touch` or a signature); `None` = until quit.
//! - `TouchIdMode::EveryTrade`: every signature prompts.
//! - `Approve` / `Deposit` / `Withdraw` and `export` always prompt and never unlock a session.
//!   With a password-only wallet the UI calls `Keystore::confirm` first: one single-use
//!   approval for the next such signature, valid `APPROVAL_TTL`.
//! - `Keystore::lock()` wipes every unlocked key. The app calls it on sleep, screen lock and quit.
//!
//! Storage: `FileVault` (encrypted `wallet.vault`, password or Touch ID) for new wallets;
//! `KeychainVault` for wallets made before it, until the user moves them (`migrate_into`).

mod import;
#[cfg(target_os = "macos")]
mod macos;
mod vault_file;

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
pub use vault_file::{FileVault, PASSWORD_REQUIRED, check_password};

/// Keychain service name for every item this crate writes.
pub const SERVICE: &str = "Desk";
/// Main wallet key name.
pub const MAIN: &str = "main";
/// Pacifica agent key name. Same protection as `MAIN` (agent keys can likely withdraw).
pub const PACIFICA_AGENT: &str = "pacifica_agent";
/// Trade keys a session unlock loads together, under one prompt.
pub const SESSION_KEYS: [&str; 2] = [MAIN, PACIFICA_AGENT];
/// Default idle auto-lock.
pub const DEFAULT_SESSION_MINUTES: u32 = 30;
/// How long a `confirm` approval waits for its sensitive signature.
pub const APPROVAL_TTL: Duration = Duration::from_secs(60);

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

/// User pref (Settings > Security). JSON: `{"mode":"every_trade"}` |
/// `{"mode":"session","minutes":30}` (`null` = until quit). The old `window` pref loads as a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum TouchIdMode {
    EveryTrade,
    /// Idle auto-lock. UI offers 15 / 30 / 60 / until quit. Accepted range 1..=60.
    #[serde(alias = "window")]
    Session {
        minutes: Option<u32>,
    },
}

impl Default for TouchIdMode {
    fn default() -> Self {
        Self::Session {
            minutes: Some(DEFAULT_SESSION_MINUTES),
        }
    }
}

/// `Keystore::status`. `lock_at` is when the idle timer runs out (None: locked or until quit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionStatus {
    pub unlocked: bool,
    pub lock_at: Option<SystemTime>,
}

/// Storage + unlock backend. Real: `KeychainVault` (macOS). Tests: in-memory fake.
/// `open` is the only call that may prompt (Touch ID / password); this is the injectable
/// authenticator the policy logic is tested against.
///
/// Sealed plaintext is `seed || pubkey` (64 bytes); `Keystore` checks the binding on open.
pub trait Vault: Send + Sync {
    /// Plain Keychain item under `SERVICE`. No prompt. `None` if missing.
    fn get(&self, account: &str) -> Result<Option<Secret<Vec<u8>>>>;
    /// Whether the item exists, without reading its data. Reading data can make macOS ask
    /// for the login password (any build the item's ACL doesn't trust, e.g. every dev rebuild).
    fn exists(&self, account: &str) -> Result<bool> {
        Ok(self.get(account)?.is_some())
    }
    /// Create or replace.
    fn set(&self, account: &str, data: &[u8]) -> Result<()>;
    /// Ok if missing.
    fn delete(&self, account: &str) -> Result<()>;
    /// Wrap secret bytes for storage with the strongest protection available. Must not prompt.
    fn seal(&self, plain: &[u8]) -> Result<Secret<Vec<u8>>>;
    /// Prompt the user (showing `reason`), then unwrap. `Error::Signer("cancelled")` if declined.
    fn open(&self, blob: &[u8], reason: &str) -> Result<Secret<Vec<u8>>>;
    /// Unwrap several blobs. Backends that can should prompt once (session unlock).
    fn open_many(&self, blobs: &[&[u8]], reason: &str) -> Result<Vec<Secret<Vec<u8>>>> {
        blobs.iter().map(|b| self.open(b, reason)).collect()
    }
    /// `open_many` with a typed password instead of a prompt. Only `FileVault` takes one.
    fn open_many_with(
        &self,
        blobs: &[&[u8]],
        reason: &str,
        password: Option<&str>,
    ) -> Result<Vec<Secret<Vec<u8>>>> {
        if password.is_some() {
            return Err(Error::Signer("this wallet has no password".into()));
        }
        self.open_many(blobs, reason)
    }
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
    /// Called (outside every lock) when unlocked keys are wiped.
    on_lock: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

#[derive(Default)]
struct State {
    mode: TouchIdMode,
    /// Session keys in memory. `SigningKey` zeroizes itself on drop.
    keys: HashMap<String, SigningKey>,
    /// Last activity (`touch` or a session signature): the idle timer counts from here.
    active: Option<(Instant, SystemTime)>,
    /// Bumped by `lock` / `set_mode` / `delete` / idle lock so an in-flight prompt does not
    /// cache and a stale expiry thread stops.
    epoch: u64,
    /// `confirm`: keys for the next sensitive signature, until the deadline. Single use.
    approval: Option<(Instant, HashMap<String, SigningKey>)>,
}

impl State {
    fn idle_limit(&self) -> Option<Duration> {
        match self.mode {
            TouchIdMode::Session { minutes: Some(m) } => {
                Some(Duration::from_secs(u64::from(m) * 60))
            }
            _ => None,
        }
    }

    /// When the idle timer runs out, on both clocks (`Instant` stops during system sleep on
    /// macOS, wall time does not).
    fn deadline(&self) -> Option<(Instant, SystemTime)> {
        let limit = self.idle_limit()?;
        let (at, wall) = self.active?;
        Some((at + limit, wall + limit))
    }

    /// Wipes keys whose idle timer ran out. True if this call locked the session.
    fn purge(&mut self, (now, wall): (Instant, SystemTime)) -> bool {
        let expired = self
            .deadline()
            .is_some_and(|(at, at_wall)| now >= at || wall >= at_wall);
        if !expired || self.keys.is_empty() {
            return false;
        }
        self.wipe();
        true
    }

    /// True if keys were held.
    fn wipe(&mut self) -> bool {
        let had = !self.keys.is_empty();
        self.keys.clear();
        self.approval = None;
        self.active = None;
        self.epoch += 1;
        had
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

/// Session keys sign these without a prompt; everything else always prompts.
fn session_covers(mode: TouchIdMode, purpose: SignPurpose) -> bool {
    matches!(mode, TouchIdMode::Session { .. })
        && matches!(purpose, SignPurpose::Trade | SignPurpose::Login)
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
            on_lock: Mutex::new(None),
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
        if let TouchIdMode::Session { minutes: Some(m) } = mode
            && !(1..=60).contains(&m)
        {
            return Err(Error::Signer(format!("auto-lock {m} min: want 1..=60")));
        }
        let had = {
            let mut s = guard(&self.0.state);
            s.mode = mode;
            s.wipe()
        };
        self.notify_locked(had);
        Ok(())
    }

    /// Wipe every unlocked key from memory. Call on sleep, screen lock, app quit (idle lock is
    /// automatic).
    pub fn lock(&self) {
        let had = guard(&self.0.state).wipe();
        self.notify_locked(had);
    }

    /// `f` runs whenever unlocked keys are wiped (idle, `lock`, mode change), never under a lock.
    pub fn on_lock(&self, f: impl Fn() + Send + Sync + 'static) {
        *guard(&self.0.on_lock) = Some(Arc::new(f));
    }

    fn notify_locked(&self, locked: bool) {
        let f = guard(&self.0.on_lock).clone();
        if let (true, Some(f)) = (locked, f) {
            f();
        }
    }

    /// One prompt (or `password`) loads every session key. Ok without a prompt when already
    /// unlocked, in `EveryTrade` mode, or with no signing key stored (watch-only).
    pub fn unlock(&self, password: Option<&str>) -> Result<()> {
        let _p = guard(&self.0.prompt);
        let mode = {
            let mut s = guard(&self.0.state);
            let locked = s.purge(self.0.clock.now());
            let mode = s.mode;
            drop(s);
            self.notify_locked(locked);
            mode
        };
        if !matches!(mode, TouchIdMode::Session { .. }) || self.status().unlocked {
            self.touch();
            return Ok(());
        }
        self.load_session(None, "unlock trading", password)
            .map(drop)
    }

    /// Proves the user is present (Touch ID or `password`) for the next `Approve` /
    /// `Deposit` / `Withdraw` signature, within `APPROVAL_TTL`. Works in every mode.
    pub fn confirm(&self, password: Option<&str>) -> Result<()> {
        let _p = guard(&self.0.prompt);
        let names = self.signable(SESSION_KEYS)?;
        if names.is_empty() {
            return Err(Error::Signer("no signing key stored".into()));
        }
        let keys = self.open_keys(&names, "confirm a sensitive action", password)?;
        let deadline = self.0.clock.now().0 + APPROVAL_TTL;
        guard(&self.0.state).approval = Some((deadline, keys.into_iter().collect()));
        Ok(())
    }

    /// Takes the pending approval (single use). `None` if missing, expired or not for `name`.
    fn take_approval(&self, name: &str) -> Option<SigningKey> {
        let now = self.0.clock.now().0;
        let (deadline, keys) = guard(&self.0.state).approval.take()?;
        if now >= deadline {
            return None;
        }
        keys.get(name).cloned()
    }

    fn signable<'a>(&self, names: impl IntoIterator<Item = &'a str>) -> Result<Vec<&'a str>> {
        let mut out: Vec<&str> = Vec::new();
        for n in names {
            if !out.contains(&n) && self.can_sign(n)? {
                out.push(n);
            }
        }
        Ok(out)
    }

    fn open_keys(
        &self,
        names: &[&str],
        why: &str,
        password: Option<&str>,
    ) -> Result<Vec<(String, SigningKey)>> {
        let seeds = self.open_many(names, why, password)?;
        Ok(names
            .iter()
            .zip(&seeds)
            .map(|(n, seed)| ((*n).to_owned(), SigningKey::from_bytes(seed.expose())))
            .collect())
    }

    /// User activity: restarts the idle timer while unlocked. Never prompts.
    pub fn touch(&self) {
        let now = self.0.clock.now();
        let mut s = guard(&self.0.state);
        let locked = s.purge(now);
        if !s.keys.is_empty() {
            s.active = Some(now);
        }
        drop(s);
        self.notify_locked(locked);
    }

    pub fn status(&self) -> SessionStatus {
        let mut s = guard(&self.0.state);
        let locked = s.purge(self.0.clock.now());
        let st = SessionStatus {
            unlocked: !s.keys.is_empty(),
            lock_at: s.deadline().filter(|_| !s.keys.is_empty()).map(|d| d.1),
        };
        drop(s);
        self.notify_locked(locked);
        st
    }

    /// Prompts once for every stored session key plus `extra`, caches them (if nothing
    /// changed meanwhile) and returns `extra`'s key. Caller holds `prompt`.
    fn load_session(
        &self,
        extra: Option<&str>,
        why: &str,
        password: Option<&str>,
    ) -> Result<Option<SigningKey>> {
        let names = self.signable(SESSION_KEYS.into_iter().chain(extra))?;
        if let Some(e) = extra
            && !names.contains(&e)
        {
            return Err(Error::Signer(format!("{e:?} is watch-only or missing")));
        }
        if names.is_empty() {
            return Ok(None);
        }
        let epoch = guard(&self.0.state).epoch;
        let keys = self.open_keys(&names, why, password)?;
        let wanted = extra.and_then(|e| keys.iter().find(|(n, _)| n == e).map(|(_, k)| k.clone()));
        let mut s = guard(&self.0.state);
        if s.epoch == epoch && matches!(s.mode, TouchIdMode::Session { .. }) {
            s.keys.extend(keys);
            s.active = Some(self.0.clock.now());
            let limit = s.idle_limit();
            drop(s);
            if let Some(limit) = limit {
                self.watch_idle(epoch, limit);
            }
        }
        Ok(wanted)
    }

    /// New random keypair. Refuses to overwrite an existing name.
    pub fn create(&self, name: &str) -> Result<Pubkey> {
        let mut seed = Seed::new([0u8; 32]);
        getrandom::fill(&mut seed.0[..]).map_err(|e| Error::Signer(format!("rng: {e}")))?;
        self.store(name, &seed)
    }

    /// New wallet from a fresh 12-word phrase (m/44'/501'/0'/0', Phantom-compatible). The
    /// phrase is returned once for the user to write down; it is not stored.
    pub fn create_with_phrase(&self, name: &str) -> Result<(Pubkey, Secret<String>)> {
        let entropy = Zeroizing::new(vault_file::random::<16>()?);
        let phrase = bip39::Mnemonic::from_entropy(&entropy[..])
            .map_err(|e| Error::Signer(format!("phrase: {e}")))?
            .to_string();
        let phrase = Secret::new(phrase);
        let pk = self.store(name, &seed_from_mnemonic(phrase.expose())?)?;
        Ok((pk, phrase))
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
        if v.exists(&format!("pub:{name}"))? || v.exists(&format!("key:{name}"))? {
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

    /// True if a key or watch-only pubkey is stored under `name`. Never prompts.
    pub fn has_pubkey(&self, name: &str) -> Result<bool> {
        self.0.vault.exists(&format!("pub:{name}"))
    }

    /// False for watch-only or missing keys. Never prompts.
    pub fn can_sign(&self, name: &str) -> Result<bool> {
        self.0.vault.exists(&format!("key:{name}"))
    }

    /// Phantom-importable base58 64-byte keypair. Always asks (Touch ID or `password`).
    pub fn export(&self, name: &str, password: Option<&str>) -> Result<Secret<String>> {
        let _p = guard(&self.0.prompt);
        let why = format!("EXPORT your {name} private key");
        let seed = self.open_many(&[name], &why, password)?.remove(0);
        let s = import::to_base58_keypair(&seed);
        Ok(Secret::new(s.as_str().to_owned()))
    }

    /// Removes key, pubkey and any unlocked copy; in-flight prompts will not cache. Ok if missing.
    pub fn delete(&self, name: &str) -> Result<()> {
        {
            let mut s = guard(&self.0.state);
            s.keys.remove(name);
            s.approval = None;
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
        let session = {
            let mut s = guard(&self.0.state);
            let session = session_covers(s.mode, purpose);
            let now = self.0.clock.now();
            let locked = session && s.purge(now);
            if let (true, Some(key)) = (session, s.keys.get(name)) {
                check_expected(key, expect)?;
                let sigs = sign_all(key);
                s.active = Some(now);
                return Ok(sigs);
            }
            drop(s);
            self.notify_locked(locked);
            session
        };
        let why = reason(purpose, name);
        let key = if session {
            // Locked: this prompt unlocks the whole session, then the trade goes out.
            self.load_session(Some(name), &why, None)?
                .ok_or_else(|| Error::Signer(format!("{name:?} is watch-only or missing")))?
        } else if let Some(key) = self.take_approval(name) {
            key
        } else {
            SigningKey::from_bytes(self.open_many(&[name], &why, None)?.remove(0).expose())
        };
        check_expected(&key, expect)?;
        Ok(sign_all(&key))
    }

    /// Locks when the idle timer runs out, not just at the next sign. Re-checks after activity
    /// moved the deadline; ends when the session `epoch` is over. The app also calls `lock()`
    /// on sleep; this thread stalls while the Mac sleeps.
    // ponytail: one sleeping thread per unlock; fine at a few unlocks per hour.
    fn watch_idle(&self, epoch: u64, limit: Duration) {
        let weak: Weak<Inner> = Arc::downgrade(&self.0);
        std::thread::spawn(move || {
            let mut wait = limit;
            loop {
                std::thread::sleep(wait.min(Duration::from_secs(60)));
                let Some(inner) = weak.upgrade() else { return };
                let ks = Keystore(inner);
                let mut s = guard(&ks.0.state);
                if s.epoch != epoch {
                    return;
                }
                let now = ks.0.clock.now();
                if s.purge(now) {
                    drop(s);
                    ks.notify_locked(true);
                    return;
                }
                wait = s
                    .deadline()
                    .map_or(limit, |(at, _)| at.saturating_duration_since(now.0));
            }
        });
    }

    /// One prompt (or `password`) for all `names`. Checks each sealed pubkey matches its seed
    /// and `pub:<name>`, and upgrades weaker blobs (dev fallback) to the current protection.
    fn open_many(&self, names: &[&str], why: &str, password: Option<&str>) -> Result<Vec<Seed>> {
        let mut blobs = Vec::with_capacity(names.len());
        for name in names {
            blobs.push(
                self.0
                    .vault
                    .get(&format!("key:{name}"))?
                    .ok_or_else(|| Error::Signer(format!("{name:?} is watch-only or missing")))?,
            );
        }
        let refs: Vec<&[u8]> = blobs.iter().map(|b| b.expose().as_slice()).collect();
        let plains = self.0.vault.open_many_with(&refs, why, password)?;
        let mut seeds = Vec::with_capacity(names.len());
        for ((name, blob), plain) in names.iter().zip(&blobs).zip(&plains) {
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
                self.0.vault.set(&format!("key:{name}"), new.expose())?;
                tracing::info!(
                    name,
                    protection = self.0.vault.kind(),
                    "desk-signer: key re-sealed"
                );
            }
            seeds.push(seed);
        }
        Ok(seeds)
    }

    /// Moves every session key (and watch-only pubkey) into `dest` (a password-protected
    /// `FileVault` store). One prompt here; `dest` is re-opened with `password` and checked
    /// before anything is deleted, so a failure part-way leaves this store intact. Re-runnable.
    pub fn migrate_into(&self, dest: &Keystore, password: &str) -> Result<()> {
        let _p = guard(&self.0.prompt);
        let names = self.signable(SESSION_KEYS)?;
        let seeds = self.open_many(&names, "move your wallet to the encrypted file", None)?;
        for (name, seed) in names.iter().zip(&seeds) {
            dest.store_or_keep(name, seed)?;
        }
        for name in SESSION_KEYS.iter().filter(|n| !names.contains(n)) {
            if let Some(pk) = self.pubkey(name)?
                && dest.pubkey(name)? != Some(pk)
            {
                dest.import_watch_only(name, &pk.to_string())?;
            }
        }
        let back = dest.open_many(&names, "verify", Some(password))?;
        if back
            .iter()
            .zip(&seeds)
            .any(|(a, b)| a.expose() != b.expose())
        {
            return Err(Error::Signer(
                "migration check failed; nothing deleted".into(),
            ));
        }
        self.lock();
        SESSION_KEYS.iter().try_for_each(|n| self.delete(n))
    }

    /// `store`, but Ok if `name` already holds this exact key (re-run after a partial move).
    fn store_or_keep(&self, name: &str, seed: &Seed) -> Result<()> {
        if self.pubkey(name)? == Some(pubkey_of(seed)) && self.can_sign(name)? {
            return Ok(());
        }
        self.store(name, seed).map(drop)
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
