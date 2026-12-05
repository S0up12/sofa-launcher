//! Secrets (API keys, tokens) encrypted with DPAPI for the current Windows user.
//!
//! [`protect`]/[`unprotect`] wrap `CryptProtectData`/`CryptUnprotectData` (current-user
//! scope, no UI). [`store`]/[`load`] keep one blob per secret in `<dir>/secrets/<name>.bin`,
//! where `dir` is normally [`crate::paths::data_dir`]. Blobs only decrypt for the same user
//! on the same machine (or with a roaming profile).

use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::core::PCWSTR;

/// Sub-folder of the data dir that holds the encrypted blobs.
pub const SECRETS_DIR: &str = "secrets";

/// Errors from DPAPI or the secret store.
#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    /// Secret names may only contain ASCII letters, digits, `-` and `_`.
    #[error("invalid secret name {0:?} (use letters, digits, '-' or '_')")]
    InvalidName(String),
    /// The input is larger than DPAPI accepts (u32 length).
    #[error("secret too large for DPAPI")]
    TooLarge,
    #[error("secret I/O: {0}")]
    Io(#[from] io::Error),
    #[error("DPAPI: {0}")]
    Dpapi(#[from] windows::core::Error),
    #[error("stored secret is not valid UTF-8")]
    NotUtf8,
}

/// Encrypt `plain` for the current user.
pub fn protect(plain: &[u8]) -> Result<Vec<u8>, SecretError> {
    let input = blob_in(plain)?;
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` points at `plain`, which outlives the call; DPAPI only reads it.
    // `out` is a valid out-pointer and is freed by `take_blob`.
    unsafe {
        CryptProtectData(
            &input,
            PCWSTR::null(),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )?;
        Ok(take_blob(out, false))
    }
}

/// Decrypt a blob produced by [`protect`] for the current user.
pub fn unprotect(blob: &[u8]) -> Result<Vec<u8>, SecretError> {
    let input = blob_in(blob)?;
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: as in `protect`.
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )?;
        Ok(take_blob(out, true))
    }
}

/// Encrypt `value` and write it to `<dir>/secrets/<name>.bin` (atomically).
pub fn store(dir: &Path, name: &str, value: &str) -> Result<(), SecretError> {
    let path = secret_path(dir, name)?;
    let blob = protect(value.as_bytes())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("bin.tmp");
    std::fs::write(&tmp, blob)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Read and decrypt `<dir>/secrets/<name>.bin`. `Ok(None)` if it was never stored.
pub fn load(dir: &Path, name: &str) -> Result<Option<String>, SecretError> {
    let path = secret_path(dir, name)?;
    let blob = match std::fs::read(&path) {
        Ok(blob) => blob,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let plain = unprotect(&blob)?;
    String::from_utf8(plain)
        .map(Some)
        .map_err(|_| SecretError::NotUtf8)
}

/// Delete a stored secret. Missing is not an error.
pub fn remove(dir: &Path, name: &str) -> Result<(), SecretError> {
    match std::fs::remove_file(secret_path(dir, name)?) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

fn secret_path(dir: &Path, name: &str) -> Result<PathBuf, SecretError> {
    let valid = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !valid {
        return Err(SecretError::InvalidName(name.to_owned()));
    }
    Ok(dir.join(SECRETS_DIR).join(format!("{name}.bin")))
}

fn blob_in(data: &[u8]) -> Result<CRYPT_INTEGER_BLOB, SecretError> {
    Ok(CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).map_err(|_| SecretError::TooLarge)?,
        // DPAPI never writes through the input blob; the cast only satisfies the type.
        pbData: data.as_ptr().cast_mut(),
    })
}

/// Copy a DPAPI output blob into a `Vec`, optionally zero it, then `LocalFree` it.
///
/// # Safety
/// `blob` must come from a successful `CryptProtectData`/`CryptUnprotectData` call.
unsafe fn take_blob(blob: CRYPT_INTEGER_BLOB, wipe: bool) -> Vec<u8> {
    if blob.pbData.is_null() {
        return Vec::new();
    }
    let len = blob.cbData as usize;
    // SAFETY: DPAPI returned `len` readable bytes at `pbData`, allocated with LocalAlloc.
    unsafe {
        let data = std::slice::from_raw_parts(blob.pbData, len).to_vec();
        if wipe {
            std::ptr::write_bytes(blob.pbData, 0, len);
        }
        LocalFree(Some(HLOCAL(blob.pbData.cast())));
        data
    }
}
