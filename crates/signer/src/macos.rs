//! Real `Vault`: macOS Keychain items under service "Desk", seeds wrapped by a Secure Enclave
//! P-256 key (userPresence) or, when the build can't use the Secure Enclave, stored in the
//! login keychain and gated by a LocalAuthentication prompt. See README.md.
//!
//! Secret bytes never go through `CFData::from_buffer` / `to_vec`: inputs are wrapped NoCopy,
//! outputs are copied once into a `Secret` and the CF buffer is wiped before release.

use std::ptr;
use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::data::CFData;
use core_foundation::dictionary::CFDictionary;
use core_foundation::error::CFError;
use core_foundation::string::CFString;
use core_foundation_sys::base::{
    CFIndex, CFRelease, CFTypeRef, kCFAllocatorDefault, kCFAllocatorNull,
};
use core_foundation_sys::data::{
    CFDataCreateWithBytesNoCopy, CFDataGetBytePtr, CFDataGetLength, CFDataRef,
};
use desk_model::{Error, Result};
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_foundation::{NSError, NSString};
use objc2_local_authentication::{LAAccessControlOperation, LAContext, LAPolicy};
use security_framework::access_control::{ProtectionMode, SecAccessControl};
use security_framework::item::{
    ItemClass, ItemSearchOptions, KeyClass, Location, Reference, SearchResult,
};
use security_framework::key::{Algorithm, GenerateKeyOptions, KeyType, SecKey, Token};
use security_framework::passwords;
use security_framework_sys::access_control::{
    kSecAccessControlPrivateKeyUsage, kSecAccessControlUserPresence,
};
use security_framework_sys::base::SecKeyRef;
use security_framework_sys::item::{
    kSecAttrAccount, kSecAttrKeyClass, kSecAttrKeyClassPrivate, kSecAttrLabel, kSecAttrService,
    kSecClass, kSecClassGenericPassword, kSecClassKey, kSecReturnData, kSecReturnRef,
    kSecUseAuthenticationContext, kSecUseDataProtectionKeychain, kSecValueData,
};
use security_framework_sys::key::{SecKeyCreateDecryptedData, SecKeyCreateEncryptedData};
use security_framework_sys::keychain_item::{SecItemAdd, SecItemCopyMatching, SecItemUpdate};

use crate::{SERVICE, Secret, Vault};

const SE_LABEL: &str = "Desk wrap key";
const ALG: Algorithm = Algorithm::ECIESEncryptionCofactorVariableIVX963SHA256AESGCM;
/// First byte of every stored seed blob.
const TAG_SE: u8 = 1;
const TAG_PLAIN: u8 = 2;
/// A prompt nobody answers must not hold the signing mutex forever.
const PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

const ERR_NOT_FOUND: i32 = -25300; // errSecItemNotFound
const ERR_DUPLICATE: i32 = -25299; // errSecDuplicateItem
const ERR_USER_CANCELED: isize = -128; // errSecUserCanceled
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
        match find_se_key(None).and_then(|k| k.map_or_else(create_se_key, Ok)) {
            Ok(k) => {
                tracing::info!(
                    "desk-signer: protection = Secure Enclave key wrap (older login-keychain keys \
                     are re-sealed on first use)"
                );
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
        if self.se.is_some() {
            Protection::SecureEnclave
        } else {
            Protection::LoginKeychain
        }
    }

    /// Deletes the Secure Enclave wrap key. Every SE-sealed seed becomes unrecoverable.
    pub fn delete_wrap_key() -> Result<()> {
        let mut o = ItemSearchOptions::new();
        o.class(ItemClass::key())
            .key_class(KeyClass::private())
            .label(SE_LABEL)
            .ignore_legacy_keychains();
        match o.delete() {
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

fn cfstr(s: CFStringRefStatic) -> CFType {
    // SAFETY: Security framework constants are valid for the process lifetime.
    unsafe { CFString::wrap_under_get_rule(s) }.as_CFType()
}

type CFStringRefStatic = core_foundation_sys::string::CFStringRef;

fn dict(pairs: &[(CFStringRefStatic, CFType)]) -> CFDictionary<CFType, CFType> {
    let pairs: Vec<(CFType, CFType)> = pairs.iter().map(|(k, v)| (cfstr(*k), v.clone())).collect();
    CFDictionary::from_CFType_pairs(&pairs)
}

/// CFData over `bytes` without copying. `bytes` must outlive the returned value.
fn cf_nocopy(bytes: &[u8]) -> CFData {
    // SAFETY: kCFAllocatorNull = CF never frees `bytes`; caller keeps them alive.
    unsafe {
        CFData::wrap_under_create_rule(CFDataCreateWithBytesNoCopy(
            kCFAllocatorDefault,
            bytes.as_ptr(),
            bytes.len() as CFIndex,
            kCFAllocatorNull,
        ))
    }
}

/// Copy a CF-owned secret into a `Secret`, wipe the CF buffer, release it.
///
/// # Safety
/// `d` must be a +1 CFDataRef.
unsafe fn take_secret(d: CFDataRef) -> Secret<Vec<u8>> {
    unsafe {
        let len = CFDataGetLength(d) as usize;
        let p = CFDataGetBytePtr(d) as *mut u8;
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(std::slice::from_raw_parts(p, len));
        // ponytail: writes through CFData's immutable pointer; it is our own heap copy.
        for i in 0..len {
            ptr::write_volatile(p.add(i), 0);
        }
        CFRelease(d as CFTypeRef);
        Secret::new(out)
    }
}

fn wrap_key_access() -> std::result::Result<SecAccessControl, String> {
    // userPresence (not biometryCurrentSet): password fallback works and enrolling a new
    // finger does not brick the key.
    SecAccessControl::create_with_protection(
        Some(ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly),
        kSecAccessControlPrivateKeyUsage | kSecAccessControlUserPresence,
    )
    .map_err(|e| format!("access control: {e}"))
}

/// Private SE key ref. With `ctx`, key operations reuse that already-evaluated LAContext.
fn find_se_key(ctx: Option<&LAContext>) -> std::result::Result<Option<SecKey>, String> {
    let Some(ctx) = ctx else {
        let mut o = ItemSearchOptions::new();
        o.class(ItemClass::key())
            .key_class(KeyClass::private())
            .label(SE_LABEL)
            .ignore_legacy_keychains();
        return match o.load_refs(true).search() {
            Ok(v) => Ok(v.into_iter().find_map(|r| match r {
                SearchResult::Ref(Reference::Key(k)) => Some(k),
                _ => None,
            })),
            Err(e) if e.code() == ERR_NOT_FOUND => Ok(None),
            Err(e) => Err(format!("find: {e}")),
        };
    };
    // SAFETY: an LAContext is a valid CFTypeRef (toll-free id); dict retains it.
    let ctx_cf = unsafe { CFType::wrap_under_get_rule(ctx as *const LAContext as CFTypeRef) };
    let q = unsafe {
        dict(&[
            (kSecClass, cfstr(kSecClassKey)),
            (kSecAttrKeyClass, cfstr(kSecAttrKeyClassPrivate)),
            (kSecAttrLabel, CFString::new(SE_LABEL).as_CFType()),
            (kSecReturnRef, CFBoolean::true_value().as_CFType()),
            (
                kSecUseDataProtectionKeychain,
                CFBoolean::true_value().as_CFType(),
            ),
            (kSecUseAuthenticationContext, ctx_cf),
        ])
    };
    let mut ret: CFTypeRef = ptr::null();
    match unsafe { SecItemCopyMatching(q.as_concrete_TypeRef(), &mut ret) } {
        0 => Ok(Some(unsafe {
            SecKey::wrap_under_create_rule(ret as SecKeyRef)
        })),
        ERR_NOT_FOUND => Ok(None),
        s => Err(format!("find: OSStatus {s}")),
    }
}

fn create_se_key() -> std::result::Result<SecKey, String> {
    let mut o = GenerateKeyOptions::default();
    o.set_key_type(KeyType::ec_sec_prime_random())
        .set_size_in_bits(256)
        .set_label(SE_LABEL)
        .set_token(Token::SecureEnclave)
        .set_location(Location::DataProtectionKeychain)
        .set_access_control(wrap_key_access()?);
    SecKey::new(&o).map_err(|e| format!("create: {} ({})", e.description(), e.code()))
}

fn password_query(account: &str) -> Vec<(CFStringRefStatic, CFType)> {
    unsafe {
        vec![
            (kSecClass, cfstr(kSecClassGenericPassword)),
            (kSecAttrService, CFString::new(SERVICE).as_CFType()),
            (kSecAttrAccount, CFString::new(account).as_CFType()),
        ]
    }
}

fn cancel_or(code: isize, what: &str) -> Error {
    if code == ERR_USER_CANCELED || LA_CANCEL.contains(&code) {
        Error::Signer("cancelled".into())
    } else {
        Error::Signer(format!("{what}: {code}"))
    }
}

impl Vault for KeychainVault {
    fn get(&self, account: &str) -> Result<Option<Secret<Vec<u8>>>> {
        let mut q = password_query(account);
        q.push((
            unsafe { kSecReturnData },
            CFBoolean::true_value().as_CFType(),
        ));
        let q = dict(&q);
        let mut ret: CFTypeRef = ptr::null();
        match unsafe { SecItemCopyMatching(q.as_concrete_TypeRef(), &mut ret) } {
            // SAFETY: kSecReturnData alone returns a +1 CFData.
            0 => Ok(Some(unsafe { take_secret(ret as CFDataRef) })),
            ERR_NOT_FOUND => Ok(None),
            s => Err(Error::Signer(format!(
                "keychain read {account}: OSStatus {s}"
            ))),
        }
    }

    fn exists(&self, account: &str) -> Result<bool> {
        let q = dict(&password_query(account));
        match unsafe { SecItemCopyMatching(q.as_concrete_TypeRef(), ptr::null_mut()) } {
            0 => Ok(true),
            ERR_NOT_FOUND => Ok(false),
            s => Err(Error::Signer(format!(
                "keychain lookup {account}: OSStatus {s}"
            ))),
        }
    }

    fn set(&self, account: &str, data: &[u8]) -> Result<()> {
        let value = cf_nocopy(data);
        let mut add = password_query(account);
        add.push((unsafe { kSecValueData }, value.as_CFType()));
        let add = dict(&add);
        let status = match unsafe { SecItemAdd(add.as_concrete_TypeRef(), ptr::null_mut()) } {
            ERR_DUPLICATE => {
                let q = dict(&password_query(account));
                let upd = dict(&[(unsafe { kSecValueData }, value.as_CFType())]);
                unsafe { SecItemUpdate(q.as_concrete_TypeRef(), upd.as_concrete_TypeRef()) }
            }
            s => s,
        };
        if status == 0 {
            Ok(())
        } else {
            Err(Error::Signer(format!(
                "keychain write {account}: OSStatus {status}"
            )))
        }
    }

    fn delete(&self, account: &str) -> Result<()> {
        match passwords::delete_generic_password(SERVICE, account) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERR_NOT_FOUND => Ok(()),
            Err(e) => Err(Error::Signer(format!("keychain delete {account}: {e}"))),
        }
    }

    fn seal(&self, plain: &[u8]) -> Result<Secret<Vec<u8>>> {
        let Some(k) = &self.se else {
            let mut out = Vec::with_capacity(plain.len() + 1);
            out.push(TAG_PLAIN);
            out.extend_from_slice(plain);
            return Ok(Secret::new(out));
        };
        let public = k
            .public_key()
            .ok_or_else(|| Error::Signer("SE public key".into()))?;
        let input = cf_nocopy(plain);
        let mut err = ptr::null_mut();
        // SAFETY: valid key, algorithm constant, data; result is +1 or null with +1 error.
        let ct = unsafe {
            SecKeyCreateEncryptedData(
                public.as_concrete_TypeRef(),
                ALG.into(),
                input.as_concrete_TypeRef(),
                &mut err,
            )
        };
        if ct.is_null() {
            let e = unsafe { CFError::wrap_under_create_rule(err) };
            return Err(Error::Signer(format!("SE encrypt: {}", e.code())));
        }
        let ct = unsafe { CFData::wrap_under_create_rule(ct) };
        let mut out = Vec::with_capacity(ct.len() as usize + 1);
        out.push(TAG_SE);
        out.extend_from_slice(ct.bytes());
        Ok(Secret::new(out))
    }

    fn open(&self, blob: &[u8], reason: &str) -> Result<Secret<Vec<u8>>> {
        Ok(self.open_many(&[blob], reason)?.remove(0))
    }

    /// One prompt for every blob: the evaluated context is reused for each decrypt.
    fn open_many(&self, blobs: &[&[u8]], reason: &str) -> Result<Vec<Secret<Vec<u8>>>> {
        let mut any_se = false;
        for b in blobs {
            match (b.first(), &self.se) {
                (Some(&TAG_SE), Some(_)) => any_se = true,
                (Some(&TAG_SE), None) => {
                    return Err(Error::Signer(
                        "key is sealed by the Secure Enclave; this build cannot use it (unsigned dev build?)".into(),
                    ));
                }
                (Some(&TAG_PLAIN), _) => {}
                _ => return Err(Error::Signer("unknown key blob format".into())),
            }
        }
        if !any_se {
            authenticate(reason, None)?;
            return Ok(blobs.iter().map(|b| Secret::new(b[1..].to_vec())).collect());
        }
        // Evaluate the key's access control with OUR reason, then hand that context to the key
        // lookup so the decrypts do not prompt again.
        let ac = wrap_key_access().map_err(Error::Signer)?;
        let ctx = authenticate(reason, Some(&ac))?;
        let key = find_se_key(Some(&ctx))
            .map_err(Error::Signer)?
            .ok_or_else(|| Error::Signer("Secure Enclave wrap key missing".into()))?;
        blobs
            .iter()
            .map(|b| {
                if b[0] == TAG_PLAIN {
                    return Ok(Secret::new(b[1..].to_vec()));
                }
                let input = CFData::from_buffer(&b[1..]); // ciphertext, not secret
                let mut err = ptr::null_mut();
                let pt = unsafe {
                    SecKeyCreateDecryptedData(
                        key.as_concrete_TypeRef(),
                        ALG.into(),
                        input.as_concrete_TypeRef(),
                        &mut err,
                    )
                };
                if pt.is_null() {
                    let e = unsafe { CFError::wrap_under_create_rule(err) };
                    return Err(cancel_or(e.code(), "SE decrypt"));
                }
                // SAFETY: +1 CFData from SecKeyCreateDecryptedData.
                Ok(unsafe { take_secret(pt) })
            })
            .collect()
    }

    fn stale(&self, blob: &[u8]) -> bool {
        self.se.is_some() && blob.first() == Some(&TAG_PLAIN)
    }

    fn kind(&self) -> &'static str {
        match self.protection() {
            Protection::SecureEnclave => "secure_enclave",
            Protection::LoginKeychain => "login_keychain",
        }
    }
}

/// Blocking LocalAuthentication prompt (Touch ID, Apple Watch, or login password) showing
/// `reason`. With `ac`, evaluates that access control for key decryption. Returns the
/// evaluated context. Times out after `PROMPT_TIMEOUT` and invalidates the context.
fn authenticate(reason: &str, ac: Option<&SecAccessControl>) -> Result<Retained<LAContext>> {
    let (tx, rx) = mpsc::channel::<(bool, isize)>();
    let reply = RcBlock::new(move |ok: Bool, err: *mut NSError| {
        // SAFETY: LA passes a valid NSError or null.
        let code = unsafe { err.as_ref() }.map_or(0, |e| e.code());
        let _ = tx.send((ok.as_bool(), code));
    });
    let reason = NSString::from_str(reason);
    // SAFETY: plain ObjC calls; the reply block only holds an mpsc Sender. `ctx` stays alive
    // (owned here) until the reply arrives or we invalidate it.
    let ctx = unsafe { LAContext::new() };
    // Touch ID only: hide the sheet's "Use Password" button. The login password is the fallback
    // only when Touch ID can't be used at all (no sensor, lid closed, locked out).
    unsafe { ctx.setLocalizedFallbackTitle(Some(&NSString::from_str(""))) };
    let policy = if unsafe {
        ctx.canEvaluatePolicy_error(LAPolicy::DeviceOwnerAuthenticationWithBiometrics)
    }
    .is_ok()
    {
        LAPolicy::DeviceOwnerAuthenticationWithBiometrics
    } else {
        LAPolicy::DeviceOwnerAuthentication
    };
    unsafe {
        match ac {
            Some(ac) => {
                // security-framework's SecAccessControl and objc2-security's are the same CF object.
                let ac = &*(ac.as_concrete_TypeRef() as *const objc2_security::SecAccessControl);
                ctx.evaluateAccessControl_operation_localizedReason_reply(
                    ac,
                    LAAccessControlOperation::UseKeyDecrypt,
                    &reason,
                    &reply,
                );
            }
            None => ctx.evaluatePolicy_localizedReason_reply(policy, &reason, &reply),
        }
    }
    match rx.recv_timeout(PROMPT_TIMEOUT) {
        Ok((true, _)) => Ok(ctx),
        Ok((false, c)) => Err(cancel_or(c, "authentication failed (LAError)")),
        Err(_) => {
            unsafe { ctx.invalidate() };
            Err(Error::Signer("authentication timed out".into()))
        }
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
        println!(
            "SE: {:?}",
            find_se_key(None)
                .and_then(|k| k.map_or_else(create_se_key, Ok))
                .map(|_| "ok")
        );
        println!("protection = {:?}", KeychainVault::new().protection());
    }

    /// Full flow on the real Keychain: expect ONE Touch ID prompt, then cleans up.
    #[test]
    #[ignore = "manual: touch id"]
    fn create_sign_delete_real() {
        let ks = Keystore::new(Box::new(KeychainVault::new()), Box::new(SystemClock));
        let name = "desk_signer_test";
        let _ = ks.delete(name);
        let r = ks
            .create(name)
            .and_then(|_| ks.sign_blocking(name, b"hi", SignPurpose::Trade));
        ks.delete(name).unwrap();
        r.unwrap();
    }
}
