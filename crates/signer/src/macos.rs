//! Real `Vault`: macOS Keychain items under service "Desk", seeds wrapped by a Secure Enclave
//! P-256 key (userPresence) or, when the build can't use the Secure Enclave, stored in the
//! login keychain and gated by a LocalAuthentication prompt. See README.md.

use std::sync::mpsc;

use block2::RcBlock;
use desk_model::{Error, Result};
use objc2::runtime::Bool;
use objc2_foundation::{NSError, NSString};
use objc2_local_authentication::{LAContext, LAPolicy};
use security_framework::access_control::{ProtectionMode, SecAccessControl};
use security_framework::item::{ItemClass, ItemSearchOptions, KeyClass, Location, Reference, SearchResult};
use security_framework::key::{Algorithm, GenerateKeyOptions, KeyType, SecKey, Token};
use security_framework::passwords;
use security_framework_sys::access_control::{kSecAccessControlPrivateKeyUsage, kSecAccessControlUserPresence};

use crate::{SERVICE, Secret, Seed, Vault};

const SE_LABEL: &str = "Desk wrap key";
const ALG: Algorithm = Algorithm::ECIESEncryptionCofactorVariableIVX963SHA256AESGCM;
/// First byte of every stored seed blob.
const TAG_SE: u8 = 1;
const TAG_PLAIN: u8 = 2;

const ERR_NOT_FOUND: i32 = -25300; // errSecItemNotFound
const ERR_USER_CANCELED: i32 = -128; // errSecUserCanceled
// LAError: userCancel, systemCancel, appCancel.
const LA_CANCEL: [isize; 3] = [-2, -4, -9];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    /// Seeds ECIES-encrypted to a non-extractable Secure Enclave key; decrypt needs Touch ID or
    /// the login password (userPresence). Needs a signed build (see README).
    SecureEnclave,
    /// Dev fallback: seed in the login keychain; LAContext prompt before use. App-level gate
    /// only, any process the keychain ACL trusts can read the item.
    LoginKeychain,
}

pub struct KeychainVault {
    se: Option<SecKey>,
}

impl KeychainVault {
    /// Uses (or creates) the Secure Enclave wrap key; falls back with a warning if unavailable.
    pub fn new() -> Self {
        match find_se_key().and_then(|k| k.map_or_else(create_se_key, Ok)) {
            Ok(k) => {
                tracing::info!("desk-signer: protection = Secure Enclave key wrap");
                Self { se: Some(k) }
            }
            Err(e) => {
                tracing::warn!(
                    "desk-signer: Secure Enclave unavailable ({e}); protection = login keychain + \
                     Touch ID prompt (dev fallback, weaker). Sign the app with keychain-access-groups \
                     to enable it."
                );
                Self { se: None }
            }
        }
    }

    pub fn protection(&self) -> Protection {
        if self.se.is_some() { Protection::SecureEnclave } else { Protection::LoginKeychain }
    }

    /// Deletes the Secure Enclave wrap key. Every SE-sealed seed becomes unrecoverable.
    pub fn delete_wrap_key() -> Result<()> {
        match se_search().delete() {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERR_NOT_FOUND => Ok(()),
            Err(e) => Err(Error::Signer(format!("delete wrap key: {e}"))),
        }
    }
}

impl Default for KeychainVault {
    fn default() -> Self {
        Self::new()
    }
}

fn se_search() -> ItemSearchOptions {
    let mut o = ItemSearchOptions::new();
    o.class(ItemClass::key()).key_class(KeyClass::private()).label(SE_LABEL).ignore_legacy_keychains();
    o
}

fn find_se_key() -> std::result::Result<Option<SecKey>, String> {
    match se_search().load_refs(true).search() {
        Ok(v) => Ok(v.into_iter().find_map(|r| match r {
            SearchResult::Ref(Reference::Key(k)) => Some(k),
            _ => None,
        })),
        Err(e) if e.code() == ERR_NOT_FOUND => Ok(None),
        Err(e) => Err(format!("find: {e}")),
    }
}

fn create_se_key() -> std::result::Result<SecKey, String> {
    // userPresence (not biometryCurrentSet): password fallback works and enrolling a new
    // finger does not brick the key.
    let ac = SecAccessControl::create_with_protection(
        Some(ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly),
        kSecAccessControlPrivateKeyUsage | kSecAccessControlUserPresence,
    )
    .map_err(|e| format!("access control: {e}"))?;
    let mut o = GenerateKeyOptions::default();
    o.set_key_type(KeyType::ec_sec_prime_random())
        .set_size_in_bits(256)
        .set_label(SE_LABEL)
        .set_token(Token::SecureEnclave)
        .set_location(Location::DataProtectionKeychain)
        .set_access_control(ac);
    SecKey::new(&o).map_err(|e| format!("create: {} ({})", e.description(), e.code()))
}

impl Vault for KeychainVault {
    fn get(&self, account: &str) -> Result<Option<Secret<Vec<u8>>>> {
        match passwords::get_generic_password(SERVICE, account) {
            Ok(v) => Ok(Some(Secret::new(v))),
            Err(e) if e.code() == ERR_NOT_FOUND => Ok(None),
            Err(e) => Err(Error::Signer(format!("keychain read {account}: {e}"))),
        }
    }

    fn set(&self, account: &str, data: &[u8]) -> Result<()> {
        passwords::set_generic_password(SERVICE, account, data)
            .map_err(|e| Error::Signer(format!("keychain write {account}: {e}")))
    }

    fn delete(&self, account: &str) -> Result<()> {
        match passwords::delete_generic_password(SERVICE, account) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERR_NOT_FOUND => Ok(()),
            Err(e) => Err(Error::Signer(format!("keychain delete {account}: {e}"))),
        }
    }

    fn seal(&self, seed: &Seed) -> Result<Secret<Vec<u8>>> {
        let mut out = vec![];
        match &self.se {
            Some(k) => {
                let public = k.public_key().ok_or_else(|| Error::Signer("SE public key".into()))?;
                let ct = public
                    .encrypt_data(ALG, seed.expose())
                    .map_err(|e| Error::Signer(format!("SE encrypt: {}", e.code())))?;
                out.push(TAG_SE);
                out.extend(ct);
            }
            None => {
                out.reserve_exact(33);
                out.push(TAG_PLAIN);
                out.extend_from_slice(seed.expose());
            }
        }
        Ok(Secret::new(out))
    }

    fn open(&self, blob: &[u8], reason: &str) -> Result<Seed> {
        let plain = match (blob.first(), &self.se) {
            (Some(&TAG_SE), Some(k)) => {
                // System Touch ID / password sheet comes from the SE access control.
                let pt = k.decrypt_data(ALG, &blob[1..]).map_err(|e| {
                    if e.code() == ERR_USER_CANCELED as isize || LA_CANCEL.contains(&e.code()) {
                        Error::Signer("cancelled".into())
                    } else {
                        Error::Signer(format!("SE decrypt: {}", e.code()))
                    }
                })?;
                Secret::new(pt)
            }
            (Some(&TAG_SE), None) => {
                return Err(Error::Signer(
                    "key is sealed by the Secure Enclave; this build cannot use it (unsigned dev build?)".into(),
                ));
            }
            (Some(&TAG_PLAIN), _) => {
                prompt(reason)?;
                Secret::new(blob[1..].to_vec())
            }
            _ => return Err(Error::Signer("unknown key blob format".into())),
        };
        let bytes: [u8; 32] = plain
            .expose()
            .as_slice()
            .try_into()
            .map_err(|_| Error::Signer("bad seed length".into()))?;
        Ok(Seed::new(bytes))
    }
}

/// Blocking LocalAuthentication prompt: Touch ID, Apple Watch, or login password.
fn prompt(reason: &str) -> Result<()> {
    let (tx, rx) = mpsc::channel::<(bool, isize)>();
    let reply = RcBlock::new(move |ok: Bool, err: *mut NSError| {
        // SAFETY: LA passes a valid NSError or null.
        let code = unsafe { err.as_ref() }.map_or(0, |e| e.code());
        let _ = tx.send((ok.as_bool(), code));
    });
    // SAFETY: plain ObjC calls; the reply block is Send-safe (only an mpsc Sender).
    unsafe {
        let ctx = LAContext::new();
        ctx.evaluatePolicy_localizedReason_reply(
            LAPolicy::DeviceOwnerAuthentication,
            &NSString::from_str(reason),
            &reply,
        );
    }
    match rx.recv() {
        Ok((true, _)) => Ok(()),
        Ok((false, c)) if LA_CANCEL.contains(&c) => Err(Error::Signer("cancelled".into())),
        Ok((false, c)) => Err(Error::Signer(format!("authentication failed (LAError {c})"))),
        Err(_) => Err(Error::Signer("authentication reply dropped".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Keystore, SystemClock};
    use desk_model::SignPurpose;

    /// No prompt. Creates and removes only `api:desk_signer_test` under service "Desk".
    #[test]
    #[ignore = "manual: touch id"]
    fn keychain_roundtrip() {
        let v = KeychainVault { se: None };
        let acct = "api:desk_signer_test";
        v.set(acct, b"one").unwrap();
        v.set(acct, b"two").unwrap();
        assert_eq!(v.get(acct).unwrap().unwrap().expose(), b"two");
        v.delete(acct).unwrap();
        assert!(v.get(acct).unwrap().is_none());
        v.delete(acct).unwrap();
    }

    /// Prints which protection this binary gets. May create the SE wrap key (signed builds).
    #[test]
    #[ignore = "manual: touch id"]
    fn probe_protection() {
        println!("SE: {:?}", find_se_key().and_then(|k| k.map_or_else(create_se_key, Ok)).map(|_| "ok"));
        println!("protection = {:?}", KeychainVault::new().protection());
    }

    /// Full flow on the real Keychain: expect ONE Touch ID prompt, then cleans up.
    #[test]
    #[ignore = "manual: touch id"]
    fn create_sign_delete_real() {
        let ks = Keystore::new(Box::new(KeychainVault::new()), Box::new(SystemClock));
        let name = "desk_signer_test";
        let _ = ks.delete(name);
        let r = ks.create(name).and_then(|_| ks.sign_blocking(name, b"hi", SignPurpose::Trade));
        ks.delete(name).unwrap();
        r.unwrap();
    }
}
