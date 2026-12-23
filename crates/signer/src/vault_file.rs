//! Encrypted wallet file (`wallet.vault`), opened by password or Touch ID. Same on every OS.
//!
//! - A random X25519 key pair is the file key. Items are sealed to its public half (ECIES:
//!   ephemeral X25519, HKDF-SHA256, XChaCha20-Poly1305), so adding a key never needs a prompt.
//! - The secret half is stored twice: wrapped by Argon2id(password) in the file, and (Touch ID
//!   on) sealed in the OS vault as `vault:dek` (Keychain: Secure Enclave or dev fallback).
//! - A wrong password fails the AEAD tag; no password hash is stored.
//! - `pub:*` / `key:*` live in the file. `api:*` (venue API secrets) stay in the OS vault.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use desk_model::{Error, Result};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::{Secret, Vault, guard};

/// Error text when the file is locked and only a password can open it. The UI matches on it.
pub const PASSWORD_REQUIRED: &str = "password required";
const VERSION: u32 = 1;
const DEK: &str = "vault:dek";
const WRAP_AAD: &[u8] = b"desk-vault/v1/secret";
const SEAL_INFO: &[u8] = b"desk-vault/v1/seal";
const TAG_FILE: u8 = 3;
/// Argon2id cost: 64 MiB, 3 passes (about 0.3 s on an M1).
const COST: Kdf = Kdf {
    m_kib: 64 * 1024,
    t: 3,
    p: 1,
    salt: String::new(),
};

#[derive(Clone, Serialize, Deserialize)]
struct Kdf {
    m_kib: u32,
    t: u32,
    p: u32,
    salt: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Header {
    kdf: Kdf,
    /// X25519 public key, base64.
    pk: String,
    /// nonce || XChaCha20-Poly1305(KEK, secret), base64.
    wrapped: String,
    touch_id: bool,
}

#[derive(Clone, Serialize, Deserialize, Default)]
struct File {
    v: u32,
    /// None until a password is set.
    header: Option<Header>,
    /// account -> base64 bytes.
    items: BTreeMap<String, String>,
}

pub struct FileVault {
    path: PathBuf,
    os: Box<dyn Vault>,
    cost: Kdf,
    file: Mutex<File>,
    /// Held across every read-change-write, so two changes can't drop each other's key.
    writing: Mutex<()>,
}

pub(crate) fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| Error::Signer(format!("rng: {e}")))?;
    Ok(b)
}

fn b64(s: &str) -> Result<Vec<u8>> {
    B64.decode(s)
        .map_err(|_| Error::Signer("wallet file is corrupt".into()))
}

fn corrupt() -> Error {
    Error::Signer("wallet file is corrupt or was tampered with".into())
}

/// Any non-empty password (user decision: no minimum length; the UI shows strength).
pub fn check_password(pw: &str) -> Result<()> {
    if pw.is_empty() {
        return Err(Error::Signer("password can't be empty".into()));
    }
    Ok(())
}

fn kek(pw: &str, kdf: &Kdf) -> Result<Zeroizing<[u8; 32]>> {
    let params = Params::new(kdf.m_kib, kdf.t, kdf.p, Some(32))
        .map_err(|e| Error::Signer(format!("kdf params: {e}")))?;
    let mut out = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pw.as_bytes(), &b64(&kdf.salt)?, &mut out[..])
        .map_err(|e| Error::Signer(format!("kdf: {e}")))?;
    Ok(out)
}

fn aead(key: &[u8; 32]) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(key.into())
}

/// nonce(24) || ciphertext.
fn encrypt(key: &[u8; 32], plain: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    let nonce = random::<24>()?;
    let ct = aead(key)
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad })
        .map_err(|_| Error::Signer("encrypt failed".into()))?;
    Ok([&nonce[..], &ct].concat())
}

fn decrypt(key: &[u8; 32], blob: &[u8], aad: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if blob.len() < 24 {
        return None;
    }
    let (nonce, ct) = blob.split_at(24);
    aead(key)
        .decrypt(XNonce::from_slice(nonce), Payload { msg: ct, aad })
        .ok()
        .map(Zeroizing::new)
}

fn seal_key(shared: &[u8; 32], eph: &[u8; 32], pk: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    let mut key = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(Some(&[&eph[..], &pk[..]].concat()), shared)
        .expand(SEAL_INFO, &mut key[..])
        .expect("32 bytes is a valid HKDF length");
    key
}

impl FileVault {
    /// Loads `path` if it exists. `os` holds `api:*` and the Touch ID copy of the file key.
    pub fn open(path: impl Into<PathBuf>, os: Box<dyn Vault>) -> Result<Arc<Self>> {
        Self::with_cost(path.into(), os, COST)
    }

    /// Tests only: a weak KDF so password tests run fast.
    #[cfg(any(test, feature = "test-util"))]
    pub fn cheap(path: &Path, os: Box<dyn Vault>) -> Result<Arc<Self>> {
        let cost = Kdf {
            m_kib: 8,
            t: 1,
            p: 1,
            salt: String::new(),
        };
        Self::with_cost(path.into(), os, cost)
    }

    fn with_cost(path: PathBuf, os: Box<dyn Vault>, cost: Kdf) -> Result<Arc<Self>> {
        let file = Mutex::new(load(&path)?);
        Ok(Arc::new(Self {
            path,
            os,
            cost,
            file,
            writing: Mutex::default(),
        }))
    }

    /// The part of this file that holds one wallet's keys. `id` is `MAIN` for the wallet from
    /// before a file could hold several (its items keep their names), else `w<number>`.
    pub fn slot(self: &Arc<Self>, id: &str) -> Slot {
        Slot {
            file: self.clone(),
            prefix: if id == crate::MAIN {
                String::new()
            } else {
                format!("{id}_")
            },
        }
    }

    /// Ids of the wallets stored here beside `MAIN`, lowest number first.
    pub fn slots(&self) -> Vec<String> {
        let file = guard(&self.file);
        let mut numbers: Vec<u32> = file
            .items
            .keys()
            .filter_map(|k| {
                let (id, name) = k.strip_prefix("pub:w")?.split_once('_')?;
                (name == crate::MAIN).then(|| id.parse().ok())?
            })
            .collect();
        numbers.sort_unstable();
        numbers.into_iter().map(|n| format!("w{n}")).collect()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A password has been set.
    pub fn is_set_up(&self) -> bool {
        guard(&self.file).header.is_some()
    }

    /// Holds no wallet.
    pub fn is_empty(&self) -> bool {
        guard(&self.file).items.is_empty()
    }

    pub fn touch_id(&self) -> bool {
        guard(&self.file)
            .header
            .as_ref()
            .is_some_and(|h| h.touch_id)
    }

    /// First run: set the password (and optionally store a Touch ID copy of the file key).
    pub fn init(&self, password: &str, touch_id: bool) -> Result<()> {
        check_password(password)?;
        if self.is_set_up() {
            return Err(Error::Signer("wallet file already has a password".into()));
        }
        let secret = StaticSecret::from(random::<32>()?);
        let header = Header {
            pk: B64.encode(PublicKey::from(&secret).as_bytes()),
            touch_id: false,
            ..self.wrap(&secret, password)?
        };
        let writing = guard(&self.writing);
        let mut f = guard(&self.file).clone();
        f.header = Some(header);
        self.save(f)?;
        drop(writing);
        if touch_id {
            self.store_touch_id(&secret)?;
        }
        Ok(())
    }

    /// Ok if `password` opens this file.
    pub fn verify(&self, password: &str) -> Result<()> {
        self.secret(Some(password), "").map(drop)
    }

    /// Re-wraps the file key under `new` with a fresh salt. Items are untouched.
    pub fn change_password(&self, old: &str, new: &str) -> Result<()> {
        check_password(new)?;
        let secret = self.secret(Some(old), "")?;
        let _writing = guard(&self.writing);
        let mut f = guard(&self.file).clone();
        let h = f.header.as_mut().ok_or_else(not_set_up)?;
        let w = self.wrap(&secret, new)?;
        h.kdf = w.kdf;
        h.wrapped = w.wrapped;
        self.save(f)
    }

    /// Turning Touch ID on needs the password once; off just drops the OS copy.
    pub fn set_touch_id(&self, enabled: bool, password: &str) -> Result<()> {
        let secret = self.secret(Some(password), "")?;
        if enabled {
            return self.store_touch_id(&secret);
        }
        self.os.delete(DEK)?;
        let _writing = guard(&self.writing);
        let mut f = guard(&self.file).clone();
        f.header.as_mut().ok_or_else(not_set_up)?.touch_id = false;
        self.save(f)
    }

    /// Deletes the file and the Touch ID copy (forgot password: re-import from the phrase).
    pub fn destroy(&self) -> Result<()> {
        self.os.delete(DEK)?;
        let _writing = guard(&self.writing);
        match std::fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::Signer(format!("delete wallet file: {e}"))),
        }
        *guard(&self.file) = empty();
        Ok(())
    }

    fn store_touch_id(&self, secret: &StaticSecret) -> Result<()> {
        let blob = self.os.seal(secret.as_bytes())?;
        self.os.set(DEK, blob.expose())?;
        let _writing = guard(&self.writing);
        let mut f = guard(&self.file).clone();
        f.header.as_mut().ok_or_else(not_set_up)?.touch_id = true;
        self.save(f)
    }

    /// KDF params + wrapped secret for `password` (pk/touch_id left for the caller).
    fn wrap(&self, secret: &StaticSecret, password: &str) -> Result<Header> {
        let kdf = Kdf {
            salt: B64.encode(random::<16>()?),
            ..self.cost.clone()
        };
        let key = kek(password, &kdf)?;
        Ok(Header {
            wrapped: B64.encode(encrypt(&key, secret.as_bytes(), WRAP_AAD)?),
            kdf,
            pk: String::new(),
            touch_id: false,
        })
    }

    /// The file key: from `password`, else Touch ID (prompting with `why`), else
    /// `PASSWORD_REQUIRED`.
    fn secret(&self, password: Option<&str>, why: &str) -> Result<StaticSecret> {
        let h = guard(&self.file).header.clone().ok_or_else(not_set_up)?;
        let raw: Zeroizing<Vec<u8>> = match password {
            Some(pw) => {
                let key = kek(pw, &h.kdf)?;
                decrypt(&key, &b64(&h.wrapped)?, WRAP_AAD)
                    .ok_or_else(|| Error::Signer("wrong password".into()))?
            }
            None if h.touch_id => {
                let blob = self
                    .os
                    .get(DEK)?
                    .ok_or_else(|| Error::Signer(PASSWORD_REQUIRED.into()))?;
                Zeroizing::new(self.os.open(blob.expose(), why)?.expose().clone())
            }
            None => return Err(Error::Signer(PASSWORD_REQUIRED.into())),
        };
        let bytes: [u8; 32] = raw.as_slice().try_into().map_err(|_| corrupt())?;
        let secret = StaticSecret::from(bytes);
        if B64.encode(PublicKey::from(&secret).as_bytes()) != h.pk {
            return Err(corrupt());
        }
        Ok(secret)
    }

    fn public(&self) -> Result<[u8; 32]> {
        let h = guard(&self.file).header.clone().ok_or_else(not_set_up)?;
        b64(&h.pk)?.try_into().map_err(|_| corrupt())
    }

    /// Atomic: temp file (0600), fsync, rename. Memory changes only after the disk write.
    fn save(&self, f: File) -> Result<()> {
        let io = |e: std::io::Error| Error::Signer(format!("write wallet file: {e}"));
        let json = serde_json::to_vec_pretty(&f).map_err(|e| Error::Signer(e.to_string()))?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let tmp = self.path.with_extension("vault.tmp");
        {
            use std::io::Write;
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
            let mut w = opts.open(&tmp).map_err(io)?;
            w.write_all(&json).map_err(io)?;
            w.sync_all().map_err(io)?;
        }
        std::fs::rename(&tmp, &self.path).map_err(io)?;
        *guard(&self.file) = f;
        Ok(())
    }

    fn update(&self, f: impl FnOnce(&mut BTreeMap<String, String>)) -> Result<()> {
        let _writing = guard(&self.writing);
        let mut file = guard(&self.file).clone();
        f(&mut file.items);
        self.save(file)
    }
}

fn not_set_up() -> Error {
    Error::Signer("wallet has no password yet".into())
}

fn empty() -> File {
    File {
        v: VERSION,
        ..File::default()
    }
}

fn load(path: &Path) -> Result<File> {
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty()),
        Err(e) => return Err(Error::Signer(format!("read wallet file: {e}"))),
    };
    let f: File = serde_json::from_slice(&raw).map_err(|_| corrupt())?;
    if f.v != VERSION {
        return Err(Error::Signer(format!(
            "wallet file version {} is not supported by this app",
            f.v
        )));
    }
    Ok(f)
}

/// Opens one `seal` blob with the file key.
fn open_item(secret: &StaticSecret, pk: &[u8; 32], blob: &[u8]) -> Result<Secret<Vec<u8>>> {
    if blob.len() < 1 + 32 + 24 || blob[0] != TAG_FILE {
        return Err(corrupt());
    }
    let eph: [u8; 32] = blob[1..33].try_into().expect("32");
    let shared = secret.diffie_hellman(&PublicKey::from(eph));
    if !shared.was_contributory() {
        return Err(corrupt());
    }
    let key = seal_key(shared.as_bytes(), &eph, pk);
    let plain = decrypt(&key, &blob[33..], &[]).ok_or_else(corrupt)?;
    Ok(Secret::new(plain.to_vec()))
}

fn in_os(account: &str) -> bool {
    !(account.starts_with("key:") || account.starts_with("pub:"))
}

impl Vault for Arc<FileVault> {
    fn get(&self, account: &str) -> Result<Option<Secret<Vec<u8>>>> {
        if in_os(account) {
            return self.os.get(account);
        }
        let v = guard(&self.file).items.get(account).cloned();
        v.map(|s| b64(&s).map(Secret::new)).transpose()
    }

    fn exists(&self, account: &str) -> Result<bool> {
        if in_os(account) {
            return self.os.exists(account);
        }
        Ok(guard(&self.file).items.contains_key(account))
    }

    fn set(&self, account: &str, data: &[u8]) -> Result<()> {
        if in_os(account) {
            return self.os.set(account, data);
        }
        let v = B64.encode(data);
        self.update(|items| {
            items.insert(account.into(), v);
        })
    }

    fn delete(&self, account: &str) -> Result<()> {
        if in_os(account) {
            return self.os.delete(account);
        }
        if !guard(&self.file).items.contains_key(account) {
            return Ok(());
        }
        self.update(|items| {
            items.remove(account);
        })
    }

    /// tag(1) || ephemeral pk(32) || nonce(24) || ciphertext. Never prompts.
    fn seal(&self, plain: &[u8]) -> Result<Secret<Vec<u8>>> {
        let pk = self.public()?;
        let eph = StaticSecret::from(random::<32>()?);
        let eph_pk = PublicKey::from(&eph).to_bytes();
        let shared = eph.diffie_hellman(&PublicKey::from(pk));
        let key = seal_key(shared.as_bytes(), &eph_pk, &pk);
        let ct = encrypt(&key, plain, &[])?;
        Ok(Secret::new([&[TAG_FILE][..], &eph_pk, &ct].concat()))
    }

    fn open(&self, blob: &[u8], reason: &str) -> Result<Secret<Vec<u8>>> {
        Ok(self.open_many(&[blob], reason)?.remove(0))
    }

    fn open_many(&self, blobs: &[&[u8]], reason: &str) -> Result<Vec<Secret<Vec<u8>>>> {
        self.open_many_with(blobs, reason, None)
    }

    fn open_many_with(
        &self,
        blobs: &[&[u8]],
        reason: &str,
        password: Option<&str>,
    ) -> Result<Vec<Secret<Vec<u8>>>> {
        let secret = self.secret(password, reason)?;
        let pk = PublicKey::from(&secret).to_bytes();
        blobs.iter().map(|b| open_item(&secret, &pk, b)).collect()
    }

    fn kind(&self) -> &'static str {
        "encrypted file"
    }
}

/// One wallet's keys inside a `FileVault` that holds several. A `Keystore` over it can't name,
/// and so can't open or sign with, another wallet's keys.
pub struct Slot {
    file: Arc<FileVault>,
    prefix: String,
}

impl Slot {
    /// `key:main` -> `key:w2_main`. OS-vault items (`api:*`) are shared.
    fn at(&self, account: &str) -> String {
        match account.split_once(':') {
            Some((kind, name)) if !in_os(account) => format!("{kind}:{}{name}", self.prefix),
            _ => account.to_owned(),
        }
    }
}

impl Vault for Slot {
    fn get(&self, account: &str) -> Result<Option<Secret<Vec<u8>>>> {
        self.file.get(&self.at(account))
    }
    fn exists(&self, account: &str) -> Result<bool> {
        self.file.exists(&self.at(account))
    }
    fn set(&self, account: &str, data: &[u8]) -> Result<()> {
        self.file.set(&self.at(account), data)
    }
    fn delete(&self, account: &str) -> Result<()> {
        self.file.delete(&self.at(account))
    }
    fn seal(&self, plain: &[u8]) -> Result<Secret<Vec<u8>>> {
        self.file.seal(plain)
    }
    fn open(&self, blob: &[u8], reason: &str) -> Result<Secret<Vec<u8>>> {
        self.file.open(blob, reason)
    }
    fn open_many(&self, blobs: &[&[u8]], reason: &str) -> Result<Vec<Secret<Vec<u8>>>> {
        self.file.open_many(blobs, reason)
    }
    fn open_many_with(
        &self,
        blobs: &[&[u8]],
        reason: &str,
        password: Option<&str>,
    ) -> Result<Vec<Secret<Vec<u8>>>> {
        self.file.open_many_with(blobs, reason, password)
    }
    fn kind(&self) -> &'static str {
        self.file.kind()
    }
}
