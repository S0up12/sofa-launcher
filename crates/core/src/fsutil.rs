//! Durable JSON files: flushed atomic saves with a `.bak` of the previous good file, and
//! loads that fall back to that backup when the main file is missing, empty or corrupt.
//!
//! Save: write `<name>.tmp`, `sync_all` it, move the current file to `<name>.bak` if it is
//! valid JSON (so the backup is always the previous *good* version), then rename the temp
//! file over `<name>`. A crash between the two renames leaves no main file but a good
//! backup, which [`read_json`] picks up.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::{DeserializeOwned, IgnoredAny};

/// Where [`read_json`] got its value from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The main file.
    Main,
    /// Neither the main file nor a backup exists: the default value.
    Missing,
    /// The main file was missing, empty or corrupt; the `.bak` copy was used.
    Backup,
}

/// Errors from [`read_json`] and [`save_json`].
#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("I/O: {0}")]
    Io(#[from] io::Error),
    #[error("JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// `<path>.<suffix>` (e.g. `library.json` -> `library.json.bak`).
pub fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".");
    name.push(suffix);
    path.with_file_name(name)
}

/// The backup file [`save_json`] keeps next to `path`.
pub fn backup_path(path: &Path) -> PathBuf {
    with_suffix(path, "bak")
}

/// Write `bytes` to `path` durably: temp file, flush to disk, rotate the previous good
/// file to `.bak`, rename into place.
pub fn write_durable(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = with_suffix(path, "tmp");
    {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    if is_valid_json_file(path) {
        // Best effort: a failed rotation keeps the old backup, the save still goes on.
        let _ = std::fs::rename(path, backup_path(path));
    }
    std::fs::rename(&tmp, path)
}

/// Serialize `value` (pretty) and [`write_durable`] it.
pub fn save_json<T: Serialize + ?Sized>(path: &Path, value: &T) -> Result<(), FileError> {
    let text = serde_json::to_string_pretty(value)?;
    write_durable(path, text.as_bytes())?;
    Ok(())
}

/// Load `path`, falling back to its `.bak` when the main file is missing, empty or not
/// valid JSON. Both missing gives `T::default()`. An I/O error other than "not found" on
/// the main file is returned as is (the file may be fine but locked; the caller decides
/// whether to retry). If the main file is corrupt and no usable backup exists, the main
/// file's JSON error is returned.
pub fn read_json<T: DeserializeOwned + Default>(path: &Path) -> Result<(T, Origin), FileError> {
    let main_error = match std::fs::read(path) {
        Ok(bytes) if is_blank(&bytes) => None,
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(value) => return Ok((value, Origin::Main)),
            Err(e) => Some(e),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    let backup = std::fs::read(backup_path(path))
        .ok()
        .filter(|b| !is_blank(b))
        .and_then(|b| serde_json::from_slice(&b).ok());
    match (backup, main_error) {
        (Some(value), _) => Ok((value, Origin::Backup)),
        (None, Some(e)) => Err(e.into()),
        // Missing or empty main file and no backup: nothing was ever saved successfully.
        (None, None) => Ok((T::default(), Origin::Missing)),
    }
}

fn is_blank(bytes: &[u8]) -> bool {
    bytes.iter().all(u8::is_ascii_whitespace)
}

fn is_valid_json_file(path: &Path) -> bool {
    std::fs::read(path)
        .is_ok_and(|b| !is_blank(&b) && serde_json::from_slice::<IgnoredAny>(&b).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(path: &Path) -> Result<(Vec<u32>, Origin), FileError> {
        read_json(path)
    }

    #[test]
    fn save_keeps_previous_good_file_as_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("x.json");
        save_json(&path, &[1u32]).unwrap();
        assert!(!backup_path(&path).exists(), "nothing to back up yet");
        save_json(&path, &[2u32]).unwrap();
        assert_eq!(read(&path).unwrap(), (vec![2], Origin::Main));
        assert_eq!(read(&backup_path(&path)).unwrap(), (vec![1], Origin::Main));
        assert!(!with_suffix(&path, "tmp").exists());
    }

    #[test]
    fn corrupt_main_file_does_not_replace_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        save_json(&path, &[1u32]).unwrap();
        save_json(&path, &[2u32]).unwrap();
        std::fs::write(&path, "{broken").unwrap();
        save_json(&path, &[3u32]).unwrap();
        assert_eq!(read(&path).unwrap(), (vec![3], Origin::Main));
        assert_eq!(read(&backup_path(&path)).unwrap(), (vec![1], Origin::Main));
    }

    #[test]
    fn falls_back_to_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        save_json(&path, &[1u32]).unwrap();
        save_json(&path, &[2u32]).unwrap();
        for broken in ["", "  \r\n", "{not json", "\0\0\0\0"] {
            std::fs::write(&path, broken).unwrap();
            assert_eq!(
                read(&path).unwrap(),
                (vec![1], Origin::Backup),
                "{broken:?}"
            );
        }
        // Crash between the two renames: no main file at all.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(read(&path).unwrap(), (vec![1], Origin::Backup));
    }

    #[test]
    fn missing_or_empty_without_backup_is_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        assert_eq!(read(&path).unwrap(), (vec![], Origin::Missing));
        std::fs::write(&path, "").unwrap();
        assert_eq!(read(&path).unwrap(), (vec![], Origin::Missing));
    }

    #[test]
    fn corrupt_without_backup_is_a_json_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        std::fs::write(&path, "{not json").unwrap();
        assert!(matches!(read(&path), Err(FileError::Json(_))));
        // A corrupt backup does not help either.
        std::fs::write(backup_path(&path), "also broken").unwrap();
        assert!(matches!(read(&path), Err(FileError::Json(_))));
    }

    #[test]
    fn unreadable_main_file_is_an_io_error_even_with_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.json");
        std::fs::write(backup_path(&path), "[1]").unwrap();
        // A directory cannot be read as a file (stands in for a locked file).
        std::fs::create_dir(&path).unwrap();
        assert!(matches!(read(&path), Err(FileError::Io(_))));
    }
}
