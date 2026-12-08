//! `FileVault`: encrypted wallet file behind `Keystore`.

use tempfile::TempDir;

use super::*;

const PW: &str = "correct horse battery";

struct FileRig {
    ks: Keystore,
    file: Arc<FileVault>,
    os: Arc<FakeVault>,
    time: Arc<Mutex<(Instant, SystemTime)>>,
    dir: TempDir,
}

impl FileRig {
    fn new(touch_id: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let os = Arc::new(FakeVault::default());
        let time = Arc::new(Mutex::new((Instant::now(), SystemTime::now())));
        let (ks, file) = open_store(&dir, &os, &time);
        file.init(PW, touch_id).unwrap();
        Self {
            ks,
            file,
            os,
            time,
            dir,
        }
    }
    /// Fresh process: same file on disk, nothing in memory.
    fn reopen(&mut self) {
        (self.ks, self.file) = open_store(&self.dir, &self.os, &self.time);
    }
    fn path(&self) -> PathBuf {
        self.dir.path().join("wallet.vault")
    }
    fn prompts(&self) -> usize {
        self.os.prompts.load(Ordering::SeqCst)
    }
    fn advance_secs(&self, s: u64) {
        let mut t = guard(&self.time);
        t.0 += Duration::from_secs(s);
        t.1 += Duration::from_secs(s);
    }
    fn sign(&self, p: SignPurpose) -> Result<Signature> {
        self.ks.sign_blocking(MAIN, b"msg", p)
    }
    fn edit_file(&self, f: impl FnOnce(&mut serde_json::Value)) {
        let mut v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(self.path()).unwrap()).unwrap();
        f(&mut v);
        std::fs::write(self.path(), serde_json::to_vec(&v).unwrap()).unwrap();
    }
}

fn open_store(
    dir: &TempDir,
    os: &Arc<FakeVault>,
    time: &Arc<Mutex<(Instant, SystemTime)>>,
) -> (Keystore, Arc<FileVault>) {
    let file = FileVault::cheap(&dir.path().join("wallet.vault"), Box::new(os.clone())).unwrap();
    let ks = Keystore::new(Box::new(file.clone()), Box::new(FakeClock(time.clone())));
    (ks, file)
}

fn err(r: Result<impl fmt::Debug>) -> String {
    match r.unwrap_err() {
        Error::Signer(s) => s,
        e => panic!("{e:?}"),
    }
}

/// Flips one bit of a base64 item.
fn flip(v: &mut serde_json::Value) {
    let s = v.as_str().unwrap();
    let mut b = B64.decode(s).unwrap();
    let last = b.len() - 1;
    b[last] ^= 1;
    *v = B64.encode(b).into();
}

use base64::{Engine, engine::general_purpose::STANDARD as B64};
use std::path::PathBuf;

#[test]
fn password_unlocks_after_restart_and_address_needs_no_unlock() {
    let mut r = FileRig::new(false);
    let pk = r.ks.create(MAIN).unwrap();
    r.reopen();
    assert_eq!(
        r.ks.pubkey(MAIN).unwrap(),
        Some(pk),
        "address readable while locked"
    );
    assert_eq!(err(r.sign(SignPurpose::Trade)), PASSWORD_REQUIRED);
    r.ks.unlock(Some(PW)).unwrap();
    r.sign(SignPurpose::Trade).unwrap();
    assert_eq!(r.prompts(), 0, "no Touch ID involved");
}

#[test]
fn wrong_or_empty_password_fails_short_is_allowed() {
    let r = FileRig::new(false);
    r.ks.create(MAIN).unwrap();
    assert_eq!(err(r.ks.unlock(Some("wrong password!"))), "wrong password");
    let fresh = || {
        let dir = tempfile::tempdir().unwrap();
        let f = FileVault::cheap(
            &dir.path().join("w"),
            Box::new(Arc::new(FakeVault::default())),
        );
        (f.unwrap(), dir)
    };
    let (f, _d) = fresh();
    assert_eq!(err(f.init("", false)), "password can't be empty");
    let (f, _d) = fresh();
    f.init("1234", false).unwrap();
    f.verify("1234").unwrap();
    assert!(err(f.change_password("1234", "")).contains("empty"));
}

#[test]
fn touch_id_unlocks_with_one_prompt() {
    let mut r = FileRig::new(true);
    r.ks.create(MAIN).unwrap();
    r.ks.create(PACIFICA_AGENT).unwrap();
    r.reopen();
    assert!(r.file.touch_id());
    r.ks.unlock(None).unwrap();
    r.sign(SignPurpose::Trade).unwrap();
    assert_eq!(r.prompts(), 1);
    r.file.set_touch_id(false, PW).unwrap();
    r.ks.lock();
    assert_eq!(err(r.ks.unlock(None)), PASSWORD_REQUIRED);
}

#[test]
fn tampered_item_header_or_swapped_items_fail() {
    let mut r = FileRig::new(false);
    r.ks.create(MAIN).unwrap();
    r.ks.create("other").unwrap();
    r.edit_file(|v| flip(&mut v["items"]["key:main"]));
    r.reopen();
    assert!(r.ks.unlock(Some(PW)).is_err(), "flipped item");

    let mut r = FileRig::new(false);
    r.ks.create(MAIN).unwrap();
    r.edit_file(|v| flip(&mut v["header"]["wrapped"]));
    r.reopen();
    assert!(r.ks.unlock(Some(PW)).is_err(), "flipped header");

    let mut r = FileRig::new(false);
    r.ks.create(MAIN).unwrap();
    r.ks.create("other").unwrap();
    r.edit_file(|v| {
        let other = v["items"]["key:other"].clone();
        v["items"]["key:main"] = other;
    });
    r.reopen();
    assert!(r.ks.unlock(Some(PW)).is_err(), "swapped items");
}

#[test]
fn change_password_keeps_keys() {
    let mut r = FileRig::new(false);
    let pk = r.ks.create(MAIN).unwrap();
    let new = "a new long password";
    assert_eq!(
        err(r.file.change_password("nope nope nope", new)),
        "wrong password"
    );
    r.file.change_password(PW, new).unwrap();
    r.reopen();
    assert!(r.ks.unlock(Some(PW)).is_err());
    r.ks.unlock(Some(new)).unwrap();
    assert_eq!(r.ks.signer(MAIN).unwrap().pubkey(), pk);
    r.sign(SignPurpose::Trade).unwrap();
}

#[test]
fn approval_is_single_use_and_expires() {
    let r = FileRig::new(false);
    r.ks.create(MAIN).unwrap();
    r.ks.unlock(Some(PW)).unwrap();
    assert_eq!(err(r.sign(SignPurpose::Withdraw)), PASSWORD_REQUIRED);
    r.ks.confirm(Some(PW)).unwrap();
    r.sign(SignPurpose::Withdraw).unwrap();
    assert_eq!(
        err(r.sign(SignPurpose::Withdraw)),
        PASSWORD_REQUIRED,
        "used up"
    );
    r.ks.confirm(Some(PW)).unwrap();
    r.advance_secs(APPROVAL_TTL.as_secs());
    assert!(r.sign(SignPurpose::Deposit).is_err(), "expired");
    r.ks.confirm(Some(PW)).unwrap();
    r.ks.lock();
    assert!(r.sign(SignPurpose::Approve).is_err(), "lock clears it");
    assert!(r.ks.confirm(Some("wrong password!")).is_err());
}

#[test]
fn phrase_and_private_key_import_and_export() {
    let r = FileRig::new(false);
    let (pk, phrase) = r.ks.create_with_phrase(MAIN).unwrap();
    assert_eq!(phrase.expose().split(' ').count(), 12);
    assert_eq!(
        pubkey_of(&parse_secret(phrase.expose()).unwrap()),
        pk,
        "Phantom path"
    );

    let exported = r.ks.export(MAIN, Some(PW)).unwrap();
    let other = FileRig::new(false);
    assert_eq!(
        other.ks.import(MAIN, exported.expose()).unwrap(),
        pk,
        "64-byte key"
    );
    let seed = bs58::encode(parse_secret(exported.expose()).unwrap().expose()).into_string();
    assert_eq!(other.ks.import("seed", &seed).unwrap(), pk, "32-byte seed");
    assert_eq!(other.ks.import("words", ALL_ALL).unwrap(), {
        let s = parse_secret(ALL_ALL).unwrap();
        pubkey_of(&s)
    });
}

#[test]
fn file_is_private_and_holds_no_plain_seed() {
    let r = FileRig::new(false);
    let exported = {
        r.ks.create(MAIN).unwrap();
        r.ks.export(MAIN, Some(PW)).unwrap()
    };
    let seed = parse_secret(exported.expose()).unwrap();
    let raw = std::fs::read(r.path()).unwrap();
    let text = String::from_utf8_lossy(&raw);
    assert!(!text.contains(exported.expose().as_str()));
    assert!(!text.contains(&B64.encode(seed.expose())));
    assert!(!raw.windows(32).any(|w| w == seed.expose()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(r.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn migration_moves_keys_and_only_deletes_after_check() {
    let legacy = Rig::new();
    let main = legacy.ks.create(MAIN).unwrap();
    let agent = legacy.ks.create(PACIFICA_AGENT).unwrap();

    let mut r = FileRig::new(false);
    assert!(legacy.ks.migrate_into(&r.ks, "wrong password!").is_err());
    assert!(
        legacy.ks.can_sign(MAIN).unwrap(),
        "failed check: legacy intact"
    );

    legacy.ks.migrate_into(&r.ks, PW).unwrap();
    assert!(!legacy.ks.has_pubkey(MAIN).unwrap());
    assert!(!legacy.ks.has_pubkey(PACIFICA_AGENT).unwrap());
    r.reopen();
    r.ks.unlock(Some(PW)).unwrap();
    assert_eq!(r.ks.pubkey(MAIN).unwrap(), Some(main));
    assert_eq!(r.ks.pubkey(PACIFICA_AGENT).unwrap(), Some(agent));
    r.sign(SignPurpose::Trade).unwrap();
}

#[test]
fn migration_keeps_watch_only() {
    let legacy = Rig::new();
    let pk = Pubkey([7; 32]);
    legacy.ks.import_watch_only(MAIN, &pk.to_string()).unwrap();
    let r = FileRig::new(false);
    legacy.ks.migrate_into(&r.ks, PW).unwrap();
    assert_eq!(r.ks.pubkey(MAIN).unwrap(), Some(pk));
    assert!(!r.ks.can_sign(MAIN).unwrap());
}
