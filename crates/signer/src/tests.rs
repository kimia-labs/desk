//! Policy tests with a fake vault (counts prompts) and a fake clock.

use super::*;
use ed25519_dalek::{Verifier, VerifyingKey};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Fake sealing: tag 1 = "strong" (xor), tag 2 = "weak/plain" (stale, like the dev fallback).
#[derive(Default)]
struct FakeVault {
    items: Mutex<HashMap<String, Vec<u8>>>,
    prompts: AtomicUsize,
    cancel: AtomicBool,
    /// Runs inside `open`, i.e. while the "Touch ID sheet" is up.
    during_open: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Vault for Arc<FakeVault> {
    fn get(&self, account: &str) -> Result<Option<Secret<Vec<u8>>>> {
        Ok(guard(&self.items).get(account).cloned().map(Secret::new))
    }
    fn set(&self, account: &str, data: &[u8]) -> Result<()> {
        guard(&self.items).insert(account.into(), data.to_vec());
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<()> {
        guard(&self.items).remove(account);
        Ok(())
    }
    fn seal(&self, plain: &[u8]) -> Result<Secret<Vec<u8>>> {
        Ok(Secret::new(
            [1].into_iter()
                .chain(plain.iter().map(|b| b ^ 0x5a))
                .collect(),
        ))
    }
    fn open(&self, blob: &[u8], _reason: &str) -> Result<Secret<Vec<u8>>> {
        self.prompts.fetch_add(1, Ordering::SeqCst);
        if let Some(f) = guard(&self.during_open).take() {
            f();
        }
        if self.cancel.load(Ordering::SeqCst) {
            return Err(Error::Signer("cancelled".into()));
        }
        Ok(Secret::new(match blob[0] {
            1 => blob[1..].iter().map(|b| b ^ 0x5a).collect(),
            _ => blob[1..].to_vec(),
        }))
    }
    fn stale(&self, blob: &[u8]) -> bool {
        blob[0] == 2
    }
}

struct FakeClock(Arc<Mutex<(Instant, SystemTime)>>);

impl Clock for FakeClock {
    fn now(&self) -> (Instant, SystemTime) {
        *guard(&self.0)
    }
}

struct Rig {
    ks: Keystore,
    vault: Arc<FakeVault>,
    time: Arc<Mutex<(Instant, SystemTime)>>,
}

impl Rig {
    fn new() -> Self {
        let vault = Arc::new(FakeVault::default());
        let time = Arc::new(Mutex::new((Instant::now(), SystemTime::now())));
        let ks = Keystore::new(Box::new(vault.clone()), Box::new(FakeClock(time.clone())));
        Self { ks, vault, time }
    }
    fn prompts(&self) -> usize {
        self.vault.prompts.load(Ordering::SeqCst)
    }
    /// Awake time passing: both clocks move.
    fn advance(&self, mins: u64) {
        let mut t = guard(&self.time);
        t.0 += Duration::from_secs(mins * 60);
        t.1 += Duration::from_secs(mins * 60);
    }
    /// Mac asleep: monotonic clock frozen, wall clock moves.
    fn sleep(&self, mins: u64) {
        guard(&self.time).1 += Duration::from_secs(mins * 60);
    }
    fn during_open(&self, f: impl Fn() + Send + 'static) {
        *guard(&self.vault.during_open) = Some(Box::new(f));
    }
    fn cached(&self) -> usize {
        guard(&self.ks.0.state).keys.len()
    }
    fn sign(&self, p: SignPurpose) -> Result<Signature> {
        self.ks.sign_blocking(MAIN, b"msg", p)
    }
}

const ALL_ALL: &str = "all all all all all all all all all all all all";

#[test]
fn every_trade_prompts_each_time() {
    let r = Rig::new();
    r.ks.create(MAIN).unwrap();
    for _ in 0..3 {
        r.sign(SignPurpose::Trade).unwrap();
    }
    assert_eq!(r.prompts(), 3);
}

#[test]
fn window_caches_trade_and_login_then_expires() {
    let r = Rig::new();
    r.ks.create(MAIN).unwrap();
    r.ks.set_mode(TouchIdMode::Window { minutes: 15 }).unwrap();
    r.sign(SignPurpose::Trade).unwrap();
    r.sign(SignPurpose::Trade).unwrap();
    r.sign(SignPurpose::Login).unwrap();
    assert_eq!(r.prompts(), 1);
    r.advance(14);
    r.sign(SignPurpose::Trade).unwrap();
    assert_eq!(r.prompts(), 1);
    r.advance(1);
    r.sign(SignPurpose::Trade).unwrap();
    assert_eq!(r.prompts(), 2, "window over -> prompt again");
}

#[test]
fn approve_deposit_withdraw_always_prompt_and_never_open_window() {
    let r = Rig::new();
    r.ks.create(MAIN).unwrap();
    r.ks.set_mode(TouchIdMode::Window { minutes: 60 }).unwrap();
    for p in [
        SignPurpose::Approve,
        SignPurpose::Deposit,
        SignPurpose::Withdraw,
    ] {
        r.sign(p).unwrap();
    }
    assert_eq!(r.prompts(), 3);
    r.sign(SignPurpose::Trade).unwrap();
    assert_eq!(r.prompts(), 4, "sensitive prompts did not unlock a window");
    r.sign(SignPurpose::Withdraw).unwrap();
    assert_eq!(r.prompts(), 5, "open window does not cover withdraw");
}

#[test]
fn lock_wipes_unlocked_keys() {
    let r = Rig::new();
    r.ks.create(MAIN).unwrap();
    r.ks.create(PACIFICA_AGENT).unwrap();
    r.ks.set_mode(TouchIdMode::Window { minutes: 5 }).unwrap();
    r.sign(SignPurpose::Trade).unwrap();
    r.ks.sign_blocking(PACIFICA_AGENT, b"x", SignPurpose::Trade)
        .unwrap();
    assert_eq!(r.cached(), 2);
    r.ks.lock();
    assert_eq!(r.cached(), 0);
    r.sign(SignPurpose::Trade).unwrap();
    assert_eq!(r.prompts(), 3);
    // Mode change also wipes.
    r.ks.set_mode(TouchIdMode::EveryTrade).unwrap();
    assert_eq!(r.cached(), 0);
}

#[test]
fn cancel_is_signer_error_and_caches_nothing() {
    let r = Rig::new();
    r.ks.create(MAIN).unwrap();
    r.ks.set_mode(TouchIdMode::Window { minutes: 5 }).unwrap();
    r.vault.cancel.store(true, Ordering::SeqCst);
    assert!(matches!(r.sign(SignPurpose::Trade), Err(Error::Signer(_))));
    assert_eq!(r.cached(), 0);
}

#[test]
fn window_bounds() {
    let r = Rig::new();
    assert!(r.ks.set_mode(TouchIdMode::Window { minutes: 0 }).is_err());
    assert!(r.ks.set_mode(TouchIdMode::Window { minutes: 61 }).is_err());
    let m: TouchIdMode = serde_json::from_str(r#"{"mode":"window","minutes":15}"#).unwrap();
    assert_eq!(m, TouchIdMode::Window { minutes: 15 });
    assert_eq!(
        serde_json::to_string(&TouchIdMode::EveryTrade).unwrap(),
        r#"{"mode":"every_trade"}"#
    );
}

#[test]
fn import_export_delete_and_no_overwrite() {
    let r = Rig::new();
    let pk = r.ks.import(MAIN, ALL_ALL).unwrap();
    assert_eq!(
        pk.to_string(),
        "14CCvQzQzHCVgZM3j9soPnXuJXh1RmCfwLVUcdfbZVBS"
    );
    assert!(r.ks.create(MAIN).is_err(), "never overwrite a key");
    assert!(r.ks.import_watch_only(MAIN, &pk.to_string()).is_err());

    r.ks.set_mode(TouchIdMode::Window { minutes: 60 }).unwrap();
    r.sign(SignPurpose::Trade).unwrap();
    let exported = r.ks.export(MAIN).unwrap();
    let _ = r.ks.export(MAIN).unwrap();
    assert_eq!(
        r.prompts(),
        3,
        "export always prompts, even inside a window"
    );
    assert!(!format!("{exported:?}").contains(exported.expose().as_str()));

    r.ks.delete(MAIN).unwrap();
    assert_eq!(r.ks.pubkey(MAIN).unwrap(), None);
    assert_eq!(r.cached(), 0);
    assert_eq!(r.ks.import(MAIN, exported.expose()).unwrap(), pk);
}

#[test]
fn watch_only_cannot_sign() {
    let r = Rig::new();
    let pk =
        r.ks.import_watch_only(MAIN, "14CCvQzQzHCVgZM3j9soPnXuJXh1RmCfwLVUcdfbZVBS")
            .unwrap();
    assert_eq!(r.ks.pubkey(MAIN).unwrap(), Some(pk));
    assert!(!r.ks.can_sign(MAIN).unwrap());
    assert!(r.sign(SignPurpose::Trade).is_err());
    assert_eq!(r.prompts(), 0);
}

#[test]
fn bad_names_rejected() {
    let r = Rig::new();
    for n in ["", "Main", "a:b", "../x"] {
        assert!(r.ks.create(n).is_err(), "{n:?}");
    }
}

#[test]
fn api_secrets_roundtrip() {
    let r = Rig::new();
    assert!(r.ks.api_secret("jupiter").unwrap().is_none());
    r.ks.set_api_secret("jupiter", b"k123").unwrap();
    let s = r.ks.api_secret("jupiter").unwrap().unwrap();
    assert_eq!(s.expose(), b"k123");
    assert_eq!(format!("{s:?}"), "Secret(<redacted>)");
    r.ks.delete_api_secret("jupiter").unwrap();
    assert!(r.ks.api_secret("jupiter").unwrap().is_none());
}

#[test]
fn debug_redacts_seed() {
    let seed = Seed::new([0xab; 32]);
    let s = format!("{seed:?} {:?}", Rig::new().ks);
    assert!(!s.contains("ab") && !s.contains("171"), "{s}");
}

#[tokio::test]
async fn signer_trait_signs_verifiable_ed25519() {
    let r = Rig::new();
    let pk = r.ks.create(PACIFICA_AGENT).unwrap();
    let signer = r.ks.signer(PACIFICA_AGENT).unwrap();
    assert_eq!(signer.pubkey(), pk);
    let sig = signer.sign(b"{\"a\":1}", SignPurpose::Trade).await.unwrap();
    let vk = VerifyingKey::from_bytes(&pk.0).unwrap();
    vk.verify(b"{\"a\":1}", &ed25519_dalek::Signature::from_bytes(&sig.0))
        .unwrap();
    assert!(r.ks.signer("nope").is_err());
}

#[tokio::test]
async fn sign_many_prompts_once_in_every_trade() {
    let r = Rig::new();
    let pk = r.ks.create(MAIN).unwrap();
    let signer = r.ks.signer(MAIN).unwrap();
    let msgs = vec![b"lev".to_vec(), b"order".to_vec()];
    let sigs = signer.sign_many(&msgs, SignPurpose::Trade).await.unwrap();
    assert_eq!(r.prompts(), 1);
    let vk = VerifyingKey::from_bytes(&pk.0).unwrap();
    for (m, s) in msgs.iter().zip(&sigs) {
        vk.verify(m, &ed25519_dalek::Signature::from_bytes(&s.0))
            .unwrap();
    }
}

// --- review regressions ---

/// #2: Instant stops during system sleep; the wall-clock deadline must still end the window.
#[test]
fn window_ends_after_system_sleep() {
    let r = Rig::new();
    r.ks.create(MAIN).unwrap();
    r.ks.set_mode(TouchIdMode::Window { minutes: 15 }).unwrap();
    r.sign(SignPurpose::Trade).unwrap();
    r.sleep(8 * 60);
    r.sign(SignPurpose::Trade).unwrap();
    assert_eq!(r.prompts(), 2);
}

/// #3: set_mode while the prompt is up must not cache under the old window.
#[test]
fn set_mode_during_prompt_does_not_cache() {
    let r = Rig::new();
    r.ks.create(MAIN).unwrap();
    r.ks.set_mode(TouchIdMode::Window { minutes: 60 }).unwrap();
    let ks = r.ks.clone();
    r.during_open(move || ks.set_mode(TouchIdMode::EveryTrade).unwrap());
    r.sign(SignPurpose::Trade).unwrap();
    assert_eq!(r.cached(), 0);
    r.sign(SignPurpose::Trade).unwrap();
    assert_eq!(r.prompts(), 2);
}

/// #4: delete while the prompt is up must not re-cache the deleted key.
#[test]
fn delete_during_prompt_does_not_cache() {
    let r = Rig::new();
    r.ks.create(MAIN).unwrap();
    r.ks.set_mode(TouchIdMode::Window { minutes: 60 }).unwrap();
    let ks = r.ks.clone();
    r.during_open(move || ks.delete(MAIN).unwrap());
    let _ = r.sign(SignPurpose::Trade);
    assert_eq!(r.cached(), 0);
}

/// #4: a signer made for the old key refuses once the name holds a different key.
#[tokio::test]
async fn old_signer_refuses_recreated_key() {
    let r = Rig::new();
    r.ks.create(MAIN).unwrap();
    r.ks.set_mode(TouchIdMode::Window { minutes: 60 }).unwrap();
    let old = r.ks.signer(MAIN).unwrap();
    old.sign(b"m", SignPurpose::Trade).await.unwrap();
    r.ks.delete(MAIN).unwrap();
    r.ks.create(MAIN).unwrap();
    assert!(
        old.sign(b"m", SignPurpose::Trade).await.is_err(),
        "fresh open path"
    );
    r.ks.sign_blocking(MAIN, b"m", SignPurpose::Trade).unwrap(); // caches new key
    assert!(
        old.sign(b"m", SignPurpose::Trade).await.is_err(),
        "cached path"
    );
}

/// #1: weaker (dev fallback) blobs are re-sealed with the current protection on first open.
#[test]
fn stale_blob_is_resealed_on_open() {
    let r = Rig::new();
    let seed = Seed::new([7; 32]);
    let pk = pubkey_of(&seed);
    let mut plain = vec![2u8];
    plain.extend_from_slice(seed.expose());
    plain.extend_from_slice(&pk.0);
    r.vault.set("key:main", &plain).unwrap();
    r.vault.set("pub:main", pk.to_string().as_bytes()).unwrap();
    r.sign(SignPurpose::Trade).unwrap();
    let blob = r.vault.get("key:main").unwrap().unwrap();
    assert_eq!(blob.expose()[0], 1, "re-sealed");
    assert_ne!(
        &blob.expose()[1..33],
        seed.expose(),
        "no plaintext seed left"
    );
    r.sign(SignPurpose::Trade).unwrap();
}

/// #1: `key:` and `pub:` are bound; swapping either alone (or both under an old signer) fails.
#[tokio::test]
async fn swapped_items_are_rejected() {
    let r = Rig::new();
    r.ks.create(MAIN).unwrap();
    r.ks.create("other").unwrap();
    let signer = r.ks.signer(MAIN).unwrap();
    let other_key = r.vault.get("key:other").unwrap().unwrap();
    let other_pub = r.vault.get("pub:other").unwrap().unwrap();

    r.vault.set("key:main", other_key.expose()).unwrap();
    assert!(r.sign(SignPurpose::Trade).is_err(), "key swapped, pub not");

    r.vault.set("pub:main", other_pub.expose()).unwrap();
    assert!(
        signer.sign(b"m", SignPurpose::Trade).await.is_err(),
        "both swapped, old signer"
    );

    // Blob whose embedded pubkey disagrees with its seed.
    let mut bad = r.vault.get("key:main").unwrap().unwrap().expose().clone();
    bad[40] ^= 1;
    r.vault.set("key:main", &bad).unwrap();
    assert!(r.sign(SignPurpose::Trade).is_err());
}
