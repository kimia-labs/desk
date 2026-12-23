//! Saved state that must survive a crash: written whole or not at all, with the copy before it
//! kept beside it.

use std::ffi::OsString;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// One writer at a time: two would share the temp file.
static WRITING: Mutex<()> = Mutex::new(());

fn beside(path: &Path, ext: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(ext);
    name.into()
}

pub fn save<T: Serialize + ?Sized>(path: &Path, value: &T) -> std::io::Result<()> {
    let json = serde_json::to_vec(value)?;
    let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let tmp = beside(path, ".tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&tmp)?;
    f.write_all(&json)?;
    f.sync_all()?;
    match std::fs::rename(path, beside(path, ".bak")) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => std::fs::rename(tmp, path),
    }
}

/// What was saved (None: nothing), and what to tell the user when it had to be the older copy
/// or was lost.
pub struct Loaded<T> {
    pub value: Option<T>,
    pub problem: Option<String>,
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match std::fs::read(path) {
        Ok(raw) => serde_json::from_slice(&raw)
            .map(Some)
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// `what` names it to the user ("algos"). An unreadable file is kept as `.bad`.
pub fn load<T: DeserializeOwned>(path: &Path, what: &str) -> Loaded<T> {
    let main = read(path);
    if let Ok(Some(value)) = main {
        return Loaded {
            value: Some(value),
            problem: None,
        };
    }
    if let Err(e) = &main {
        tracing::warn!(error = %e, path = %path.display(), "saved file unreadable");
        let _ = std::fs::rename(path, beside(path, ".bad"));
    }
    let older = read(&beside(path, ".bak"));
    let problem = match (&main, &older) {
        (Ok(_), Ok(None)) => None,
        (_, Ok(Some(_))) => Some(format!(
            "The saved {what} could not be read, so Desk uses the copy before it. Check your \
             positions and open orders"
        )),
        _ => Some(format!(
            "The saved {what} could not be read. Check your positions and open orders"
        )),
    };
    Loaded {
        value: older.ok().flatten(),
        problem,
    }
}

pub fn remove(path: &Path) -> std::io::Result<()> {
    for ext in ["", ".bak", ".bad", ".tmp"] {
        match std::fs::remove_file(beside(path, ext)) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_file_falls_back_to_the_copy_before_it_and_says_so() {
        let dir = std::env::temp_dir().join(format!("desk-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("n.json");
        let get = || load::<u32>(&path, "numbers");
        assert!(
            get().value.is_none() && get().problem.is_none(),
            "first run"
        );
        save(&path, &1).unwrap();
        save(&path, &2).unwrap();
        assert!(get().value == Some(2) && get().problem.is_none());

        std::fs::write(&path, b"{\"half").unwrap();
        let l = get();
        assert_eq!(l.value, Some(1));
        assert!(l.problem.unwrap().contains("numbers"));
        assert!(beside(&path, ".bad").exists());

        // a crash between the two renames
        assert_eq!(get().value, Some(1));
        std::fs::write(&path, b"").unwrap();
        std::fs::write(beside(&path, ".bak"), b"").unwrap();
        let l = get();
        assert!(l.value.is_none() && l.problem.is_some());
        remove(&path).unwrap();
        assert!(get().problem.is_none());
    }
}
