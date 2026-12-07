//! Policy tests with a fake vault (counts prompts) and a fake clock.

use super::*;
use ed25519_dalek::{Verifier, VerifyingKey};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
struct FakeVault {
    items: Mutex<HashMap<String, Vec<u8>>>,
    prompts: AtomicUsize,
    cancel: AtomicBool,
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
    fn seal(&self, seed: &Seed) -> Result<Secret<Vec<u8>>> {
        Ok(Secret::new(seed.expose().iter().map(|b| b ^ 0x5a).collect()))
    }
    fn open(&self, blob: &[u8], _reason: &str) -> Result<Seed> {
        self.prompts.fetch_add(1, Ordering::SeqCst);
        if self.cancel.load(Ordering::SeqCst) {
            return Err(Error::Signer("cancelled".into()));
        }
        let mut s = [0u8; 32];
        for (o, b) in s.iter_mut().zip(blob) {
            *o = b ^ 0x5a;
        }
        Ok(Seed::new(s))
    }
}

struct FakeClock(Arc<Mutex<Instant>>);

impl Clock for FakeClock {
    fn now(&self) -> Instant {
        *guard(&self.0)
    }
}

struct Rig {
    ks: Keystore,
    vault: Arc<FakeVault>,
    time: Arc<Mutex<Instant>>,
}

impl Rig {
    fn new() -> Self {
        let vault = Arc::new(FakeVault::default());
        let time = Arc::new(Mutex::new(Instant::now()));
        let ks = Keystore::new(Box::new(vault.clone()), Box::new(FakeClock(time.clone())));
        Self { ks, vault, time }
    }
    fn prompts(&self) -> usize {
        self.vault.prompts.load(Ordering::SeqCst)
    }
    fn advance(&self, mins: u64) {
        *guard(&self.time) += Duration::from_secs(mins * 60);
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
    for p in [SignPurpose::Approve, SignPurpose::Deposit, SignPurpose::Withdraw] {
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
    r.ks.sign_blocking(PACIFICA_AGENT, b"x", SignPurpose::Trade).unwrap();
    assert_eq!(guard(&r.ks.0.unlocked).keys.len(), 2);
    r.ks.lock();
    assert!(guard(&r.ks.0.unlocked).keys.is_empty());
    r.sign(SignPurpose::Trade).unwrap();
    assert_eq!(r.prompts(), 3);
    // Mode change also wipes.
    r.ks.set_mode(TouchIdMode::EveryTrade).unwrap();
    assert!(guard(&r.ks.0.unlocked).keys.is_empty());
}

#[test]
fn cancel_is_signer_error_and_caches_nothing() {
    let r = Rig::new();
    r.ks.create(MAIN).unwrap();
    r.ks.set_mode(TouchIdMode::Window { minutes: 5 }).unwrap();
    r.vault.cancel.store(true, Ordering::SeqCst);
    assert!(matches!(r.sign(SignPurpose::Trade), Err(Error::Signer(_))));
    assert!(guard(&r.ks.0.unlocked).keys.is_empty());
}

#[test]
fn window_bounds() {
    let r = Rig::new();
    assert!(r.ks.set_mode(TouchIdMode::Window { minutes: 0 }).is_err());
    assert!(r.ks.set_mode(TouchIdMode::Window { minutes: 61 }).is_err());
    let m: TouchIdMode = serde_json::from_str(r#"{"mode":"window","minutes":15}"#).unwrap();
    assert_eq!(m, TouchIdMode::Window { minutes: 15 });
    assert_eq!(serde_json::to_string(&TouchIdMode::EveryTrade).unwrap(), r#"{"mode":"every_trade"}"#);
}

#[test]
fn import_export_delete_and_no_overwrite() {
    let r = Rig::new();
    let pk = r.ks.import(MAIN, ALL_ALL).unwrap();
    assert_eq!(pk.to_string(), "14CCvQzQzHCVgZM3j9soPnXuJXh1RmCfwLVUcdfbZVBS");
    assert!(r.ks.create(MAIN).is_err(), "never overwrite a key");
    assert!(r.ks.import_watch_only(MAIN, &pk.to_string()).is_err());

    r.ks.set_mode(TouchIdMode::Window { minutes: 60 }).unwrap();
    r.sign(SignPurpose::Trade).unwrap();
    let exported = r.ks.export(MAIN).unwrap();
    let _ = r.ks.export(MAIN).unwrap();
    assert_eq!(r.prompts(), 3, "export always prompts, even inside a window");
    assert!(!format!("{exported:?}").contains(exported.expose().as_str()));

    r.ks.delete(MAIN).unwrap();
    assert_eq!(r.ks.pubkey(MAIN).unwrap(), None);
    assert!(guard(&r.ks.0.unlocked).keys.is_empty());
    assert_eq!(r.ks.import(MAIN, exported.expose()).unwrap(), pk);
}

#[test]
fn watch_only_cannot_sign() {
    let r = Rig::new();
    let pk = r.ks.import_watch_only(MAIN, "14CCvQzQzHCVgZM3j9soPnXuJXh1RmCfwLVUcdfbZVBS").unwrap();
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
    vk.verify(b"{\"a\":1}", &ed25519_dalek::Signature::from_bytes(&sig.0)).unwrap();
    assert!(r.ks.signer("nope").is_err());
}
