//! Which wallets are on this Mac, their names, and the one in use.
//!
//! Every wallet's keys live in one `wallet.vault` under one password. The first wallet keeps the
//! names it always had (`key:main`, ...), so an older Desk still opens it and nothing is moved or
//! rewritten; later ones add a prefix (`key:w2_main`, see `FileVault::slot`). The vault decides
//! which wallets exist. `wallets.json` only adds names and the last choice, so losing it or a
//! crash before it is written loses no wallet.
//!
//! Each wallet also has its own folder for venue links, algos and pairs: the data folder itself
//! for the first one (again as before), `wallets/<id>/` for the others.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use desk_model::{Error, Result};
use desk_signer::{FileVault, Keystore, MAIN, SystemClock};
use serde::{Deserialize, Serialize};

use crate::app::{KeyStores, cached_pubkey};
use crate::dto::{WalletInfo, WalletKind};

/// The wallet from before Desk held several.
pub const FIRST: &str = "main";
const FILE: &str = "wallets.json";
const DIR: &str = "wallets";
const NAME_MAX: usize = 32;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Meta {
    pub name: String,
    /// Made here, and the user hasn't confirmed its recovery phrase or exported its key.
    pub needs_backup: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub active: String,
    pub wallets: BTreeMap<String, Meta>,
}

pub struct Wallets {
    pub file: Arc<FileVault>,
    file_keys: Keystore,
    /// Set while the first wallet is still in the Keychain (`wallet_migrate` clears it).
    pub legacy: Mutex<Option<Keystore>>,
    root: PathBuf,
    saved: Mutex<Saved>,
    on_locked: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn check_wallet_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(Error::Rejected {
            code: "wallet_name".into(),
            message: format!("a wallet name has 1 to {NAME_MAX} characters"),
        });
    }
    Ok(name.to_owned())
}

impl Wallets {
    pub fn new(stores: KeyStores, root: &Path) -> Self {
        let KeyStores {
            file,
            file_keys,
            legacy,
        } = stores;
        let saved = match std::fs::read(root.join(FILE)) {
            Ok(raw) => serde_json::from_slice(&raw).unwrap_or_else(|e| {
                tracing::warn!(error = %e, "wallets.json unreadable; wallet names lost");
                Saved::default()
            }),
            Err(_) => Saved::default(),
        };
        Self {
            file,
            file_keys,
            legacy: Mutex::new(legacy),
            root: root.to_owned(),
            saved: Mutex::new(saved),
            on_locked: Mutex::default(),
        }
    }

    /// The first wallet's keys: in the Keychain until moved, else in the file.
    fn first(&self) -> Keystore {
        lock(&self.legacy)
            .clone()
            .unwrap_or_else(|| self.file_keys.clone())
    }

    pub fn file_keys(&self) -> &Keystore {
        &self.file_keys
    }

    /// A store that reaches this wallet's keys and no other's.
    pub fn keystore(&self, id: &str) -> Keystore {
        if id == FIRST {
            return self.first();
        }
        let ks = Keystore::new(Box::new(self.file.slot(id)), Box::new(SystemClock));
        if let Err(e) = ks.set_mode(self.file_keys.mode()) {
            tracing::warn!(error = %e, "security mode not applied");
        }
        if let Some(f) = lock(&self.on_locked).clone() {
            ks.on_lock(move || f());
        }
        ks
    }

    pub fn is_in_keychain(&self, id: &str) -> bool {
        id == FIRST && lock(&self.legacy).is_some()
    }

    /// Both stores of the first wallet.
    pub fn first_keys(&self) -> Vec<Keystore> {
        lock(&self.legacy)
            .iter()
            .cloned()
            .chain([self.file_keys.clone()])
            .collect()
    }

    pub fn on_locked(&self, f: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.on_locked) = Some(f);
    }

    pub fn dir(&self, id: &str) -> PathBuf {
        if id == FIRST {
            return self.root.clone();
        }
        self.root.join(DIR).join(id)
    }

    /// Ids of the wallets in the vault, oldest first.
    fn ids(&self) -> Vec<String> {
        let first = self.first().has_pubkey(MAIN).unwrap_or(false);
        first
            .then(|| FIRST.to_owned())
            .into_iter()
            .chain(self.file.slots())
            .collect()
    }

    /// The wallet to open at launch. The first one also when its Keychain can't be read right
    /// now: that must not quietly open another wallet.
    pub fn last_active(&self) -> String {
        let (saved, ids) = (lock(&self.saved).active.clone(), self.ids());
        if ids.contains(&saved) || (saved == FIRST && ids.is_empty()) {
            return saved;
        }
        if self.first().has_pubkey(MAIN).is_err() {
            return FIRST.into();
        }
        ids.into_iter().next().unwrap_or_else(|| FIRST.into())
    }

    pub fn list(&self, active: &str) -> Vec<WalletInfo> {
        let saved = lock(&self.saved).clone();
        let mut out = vec![];
        for (n, id) in self.ids().into_iter().enumerate() {
            let keys = self.keystore(&id);
            let pubkey = match cached_pubkey(&keys, &self.dir(&id), MAIN) {
                Ok(Some(pk)) => pk,
                Ok(None) => continue,
                Err(e) => {
                    tracing::warn!(error = %e, id, "wallet not read");
                    continue;
                }
            };
            let meta = saved.wallets.get(&id).cloned().unwrap_or_default();
            out.push(WalletInfo {
                name: match meta.name.as_str() {
                    "" => format!("Wallet {}", n + 1),
                    name => name.to_owned(),
                },
                pubkey: pubkey.to_string(),
                kind: if keys.can_sign(MAIN).unwrap_or(false) {
                    WalletKind::Key
                } else {
                    WalletKind::WatchOnly
                },
                active: id == active,
                needs_backup: meta.needs_backup,
                id,
            });
        }
        out
    }

    /// Where the next wallet goes. The first slot again once it is empty, so an older Desk
    /// finds a wallet too.
    pub fn free_id(&self) -> Result<String> {
        if !self.first().has_pubkey(MAIN)? {
            return Ok(FIRST.into());
        }
        let last = self
            .file
            .slots()
            .into_iter()
            .filter_map(|s| s[1..].parse().ok());
        Ok(format!("w{}", last.max().unwrap_or(1u32) + 1))
    }

    /// Changes names or the active wallet: on disk first (temp file, rename), then in memory.
    pub fn update(&self, f: impl FnOnce(&mut Saved)) -> Result<()> {
        let mut saved = lock(&self.saved);
        let mut next = saved.clone();
        f(&mut next);
        let path = self.root.join(FILE);
        let tmp = path.with_extension("json.tmp");
        serde_json::to_vec_pretty(&next)
            .map_err(std::io::Error::other)
            .and_then(|j| std::fs::write(&tmp, j))
            .and_then(|()| std::fs::rename(&tmp, &path))
            .map_err(|e| Error::Other(format!("wallet list not saved: {e}")))?;
        *saved = next;
        Ok(())
    }
}
