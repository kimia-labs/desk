//! CSV exports: one new file each under `<app data>/exports`, never overwritten (the user may have
//! edited the last one).

use std::io::{Error, ErrorKind, Result, Write};
use std::path::{Path, PathBuf};

const DIR: &str = "exports";

/// `name` has no extension: letters, digits and `-` only, so it can't leave the folder.
pub fn save(data_dir: &Path, name: &str, csv: &str) -> Result<PathBuf> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return Err(Error::new(ErrorKind::InvalidInput, "bad file name"));
    }
    let dir = data_dir.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{name}.csv"));
    std::fs::File::create_new(&path)?.write_all(csv.as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_once_and_only_inside_the_folder() {
        let dir = std::env::temp_dir().join(format!("desk-exports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = save(&dir, "fills-1", "a,b\n").unwrap();
        assert_eq!(path, dir.join("exports/fills-1.csv"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a,b\n");
        assert!(save(&dir, "fills-1", "other").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a,b\n");
        for bad in ["", "../x", "a/b", "a.app"] {
            assert!(save(&dir, bad, "").is_err(), "{bad}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
