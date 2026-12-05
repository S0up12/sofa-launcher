//! Minimal append-only file log under `%ProgramFiles%\sofa\logs` (SYSTEM only).
//!
//! Never log PIN digits, digit counts, passwords, tokens or anything derived from keystrokes.
//! Lines are state changes and errors only.
//!
//! The writer is LocalSystem, so all file access goes through [`crate::secure_fs`]: fixed
//! location under Program Files (never derived from the exe path, even after
//! `install --allow-unsafe-path`), folders created with a protected DACL and verified (owner,
//! DACL, no reparse point) on every start, the log file opened without following reparse
//! points and checked for links and final path, and rotation by renaming the validated handle.
//! On any mismatch file logging is skipped (stderr only).

use std::fs::File;
use std::io::Write;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    DELETE, FILE_APPEND_DATA, FILE_READ_ATTRIBUTES, OPEN_ALWAYS, SYNCHRONIZE,
};
use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::secure_fs;

/// Rotate (rename to `.old.log`) when the log grows past this size.
const MAX_BYTES: u64 = 1024 * 1024;

static LOG: Mutex<Option<File>> = Mutex::new(None);

/// `%ProgramFiles%\sofa\logs`.
pub fn log_dir() -> Result<PathBuf> {
    Ok(secure_fs::sofa_dir()?.join("logs"))
}

/// Open `<log_dir>\<name>.log`. Failure is non-fatal: logging then goes to stderr only.
///
/// Only LocalSystem may create the directory, so a normal user can never end up owning it.
pub fn init(name: &str) {
    if !crate::win::is_local_system().unwrap_or(false) {
        return;
    }
    match open_log(name) {
        Ok(file) => {
            if let Ok(mut guard) = LOG.lock() {
                *guard = Some(file);
            }
        }
        Err(e) => write(&format!("file logging disabled: {e:#}")),
    }
}

fn open_log(name: &str) -> Result<File> {
    let logs = log_dir()?;
    let sofa = logs
        .parent()
        .context("log dir has no parent")?
        .to_path_buf();
    for dir in [&sofa, &logs] {
        secure_fs::ensure_dir(dir)?;
    }
    secure_fs::verify_dir(&sofa)?;
    let logs_final = secure_fs::verify_dir(&logs)?;

    let path = logs.join(format!("{name}.log"));
    let (file, size) = open_checked(&path, &logs_final)?;
    if size <= MAX_BYTES {
        return Ok(file);
    }
    let old = logs.join(format!("{name}.old.log"));
    if let Err(e) = secure_fs::rename_handle(HANDLE(file.as_raw_handle().cast()), &old) {
        // Keep appending to the oversized file rather than losing the log.
        write(&format!("log rotation failed: {e:#}"));
        return Ok(file);
    }
    drop(file);
    Ok(open_checked(&path, &logs_final)?.0)
}

/// Open (create) the log file, validate the handle, return it and its size.
fn open_checked(path: &Path, dir_final: &str) -> Result<(File, u64)> {
    let h = secure_fs::open_file_no_follow(
        path,
        FILE_APPEND_DATA.0 | FILE_READ_ATTRIBUTES.0 | DELETE.0 | SYNCHRONIZE.0,
        OPEN_ALWAYS,
        None,
    )?;
    let info = secure_fs::check_file(*h, path, dir_final)?;
    // SAFETY: we own the handle; ownership moves into the File (append-only access, so every
    // write goes to the end of the file).
    let file = unsafe { File::from_raw_handle(h.0.cast()) };
    std::mem::forget(h);
    Ok((file, secure_fs::size_of_info(&info)))
}

/// Append one line with a local timestamp. Also echoes to stderr (visible in preview).
pub fn write(msg: &str) {
    // SAFETY: GetLocalTime has no preconditions.
    let t = unsafe { GetLocalTime() };
    let line = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} [{}] {msg}\n",
        t.wYear,
        t.wMonth,
        t.wDay,
        t.wHour,
        t.wMinute,
        t.wSecond,
        t.wMilliseconds,
        std::process::id()
    );
    eprint!("{line}");
    if let Ok(mut guard) = LOG.lock()
        && let Some(file) = guard.as_mut()
    {
        let _ = file.write_all(line.as_bytes());
    }
}

/// `format!`-style logging.
#[macro_export]
macro_rules! logln {
    ($($arg:tt)*) => { $crate::log::write(&format!($($arg)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secure_fs::tests::{dir_final, scratch};

    #[test]
    fn open_append_and_reopen() {
        let dir = scratch();
        let fin = dir_final(&dir);
        let path = dir.join("t.log");
        let (mut f, size) = open_checked(&path, &fin).unwrap();
        assert_eq!(size, 0);
        f.write_all(b"one\n").unwrap();
        drop(f);
        let (mut f, size) = open_checked(&path, &fin).unwrap();
        assert_eq!(size, 4);
        f.write_all(b"two\n").unwrap();
        drop(f);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn log_dir_is_under_sofa_dir() {
        assert!(log_dir().unwrap().ends_with(r"sofa\logs"));
    }
}
