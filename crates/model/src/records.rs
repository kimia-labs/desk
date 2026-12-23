//! A venue's order records: what proves an order was (or wasn't) sent. Written whole and synced
//! before the send, and never replaced by an empty set because they couldn't be read.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{Error, Result};

#[derive(Default)]
pub struct Records {
    /// None = memory only.
    path: Option<PathBuf>,
    problem: Option<String>,
    /// The file is still there and holds what was not read: saving would destroy it.
    is_blocked: bool,
}

impl Records {
    /// What `file` holds, empty when there is none. One that can't be read is moved aside: refusing
    /// orders instead would also block closing a position.
    pub fn open<T: DeserializeOwned + Default>(dir: Option<&Path>, file: &str) -> (Self, T) {
        let mut it = Self {
            path: dir.map(|d| d.join(file)),
            problem: None,
            is_blocked: false,
        };
        let Some(path) = &it.path else {
            return (it, T::default());
        };
        let damage = match std::fs::read(path) {
            Ok(raw) => match serde_json::from_slice(&raw) {
                Ok(value) => return (it, value),
                Err(e) => e.to_string(),
            },
            Err(e) if e.kind() == ErrorKind::NotFound => return (it, T::default()),
            Err(e) => e.to_string(),
        };
        match move_aside(path) {
            Ok(kept) => {
                it.problem = Some(format!(
                    "The saved order records in {file} could not be read ({damage}). Desk kept them as \
                     {kept} and started new ones. Check your open orders and positions before you \
                     send an order again"
                ));
            }
            Err(e) => {
                it.problem = Some(format!(
                    "The saved order records in {file} could not be read ({damage}) or set aside \
                     ({e}). Desk refuses every order on that venue, closing included: use the \
                     venue's own site, fix the file and restart Desk"
                ));
                it.is_blocked = true;
            }
        }
        (it, T::default())
    }

    /// What the user must know about the records `open` found.
    pub fn problem(&self) -> Option<String> {
        self.problem.clone()
    }

    /// On disk when it returns; on an error the order must not be sent.
    pub fn save<T: Serialize>(&self, value: &T) -> Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if self.is_blocked {
            let why = self.problem.as_deref().unwrap_or_default();
            return Err(Error::Other(format!("order not sent. {why}")));
        }
        write(path, value)
            .map_err(|e| Error::Other(format!("cannot save the order record, not sent: {e}")))
    }
}

fn write<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let json = serde_json::to_vec(value)?;
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&json)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)?;
    // the rename itself is only on disk once its directory is
    std::fs::File::open(dir)?.sync_all()
}

/// To the first free `.bad`, `.bad2`…; returns that file's name.
fn move_aside(path: &Path) -> std::io::Result<String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut n = 1;
    loop {
        let kept = match n {
            1 => format!("{name}.bad"),
            n => format!("{name}.bad{n}"),
        };
        // a link, unlike a rename, never replaces a file that is there
        match std::fs::hard_link(path, path.with_file_name(&kept)) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
            Ok(()) => return std::fs::remove_file(path).map(|()| kept),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "x-orders.json";

    fn tmpdir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("desk-records-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn open(dir: &Path) -> (Records, Vec<u32>) {
        Records::open(Some(dir), FILE)
    }

    #[test]
    fn damaged_records_are_kept_aside_every_time() {
        let d = tmpdir("damaged");
        let (r, v) = open(&d);
        assert!(v.is_empty() && r.problem().is_none(), "first run");
        for (raw, kept) in [("[1,", "x-orders.json.bad"), ("", "x-orders.json.bad2")] {
            std::fs::write(d.join(FILE), raw).unwrap();
            let (r, v) = open(&d);
            assert!(v.is_empty());
            assert!(r.problem().unwrap().contains(kept));
            r.save(&vec![7]).unwrap();
            assert_eq!(std::fs::read_to_string(d.join(kept)).unwrap(), raw);
        }
        let (r, v) = open(&d);
        assert!(v == [7] && r.problem().is_none());
        assert_eq!(
            std::fs::read_to_string(d.join("x-orders.json.bad")).unwrap(),
            "[1,"
        );
        std::fs::remove_dir_all(d).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_records_are_set_aside_or_block_saving() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmpdir("unreadable");
        let path = d.join(FILE);
        let kept = d.join("x-orders.json.bad");
        let mode = |p: &Path, m| {
            std::fs::set_permissions(p, PermissionsExt::from_mode(m)).unwrap();
        };
        std::fs::write(&path, "[1]").unwrap();
        mode(&path, 0o000);
        if std::fs::read(&path).is_ok() {
            return; // root reads anything
        }
        mode(&d, 0o500); // can't be moved either
        let (r, _) = open(&d);
        assert!(r.problem().unwrap().contains("closing included"));
        mode(&d, 0o700);
        assert!(r.save(&vec![2]).is_err());

        let (r, _) = open(&d);
        r.save(&vec![2]).unwrap();
        assert_eq!(open(&d).1, [2], "trading goes on");
        mode(&kept, 0o600);
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "[1]");
        std::fs::remove_dir_all(d).unwrap();
    }
}
