//! Small Win32 helpers shared by the service and the helper.

use anyhow::{Context, Result};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{
    GetTokenInformation, IsWellKnownSid, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation,
    TokenUser, WinLocalSystemSid,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::Owned;

/// NUL-terminated UTF-16 copy of `s`.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// UTF-16 buffer (possibly NUL-terminated) to `String`.
pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// The current process token, opened for query.
fn process_token() -> Result<Owned<HANDLE>> {
    let mut token = HANDLE::default();
    // SAFETY: GetCurrentProcess is a pseudo handle; `token` receives a new handle we own.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
        .context("OpenProcessToken")?;
    // SAFETY: `token` is a valid handle we own from here on.
    Ok(unsafe { Owned::new(token) })
}

/// True if this process runs as LocalSystem (S-1-5-18).
pub fn is_local_system() -> Result<bool> {
    let token = process_token()?;
    let mut buf = vec![0u64; 64]; // 512 bytes, 8-aligned: plenty for TOKEN_USER + SID.
    let mut len = 0u32;
    // SAFETY: buffer is writable and its size is passed; on success it holds a TOKEN_USER.
    unsafe {
        GetTokenInformation(
            *token,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            (buf.len() * 8) as u32,
            &mut len,
        )
    }
    .context("GetTokenInformation(TokenUser)")?;
    // SAFETY: the buffer starts with a TOKEN_USER whose SID points inside the buffer.
    let user = unsafe { &*(buf.as_ptr() as *const TOKEN_USER) };
    // SAFETY: the SID pointer is valid while `buf` lives.
    Ok(unsafe { IsWellKnownSid(user.User.Sid, WinLocalSystemSid) }.as_bool())
}

/// True if the process token is elevated (admin with UAC consent, or SYSTEM).
pub fn is_elevated() -> Result<bool> {
    let token = process_token()?;
    let mut elevation = TOKEN_ELEVATION::default();
    let mut len = 0u32;
    // SAFETY: `elevation` is a correctly sized out buffer.
    unsafe {
        GetTokenInformation(
            *token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
    }
    .context("GetTokenInformation(TokenElevation)")?;
    Ok(elevation.TokenIsElevated != 0)
}

/// Fail with a clear message unless the process runs elevated.
pub fn require_elevation() -> Result<()> {
    if !is_elevated().unwrap_or(false) {
        anyhow::bail!(
            "administrator rights required: run this from an elevated terminal (Run as administrator)"
        );
    }
    Ok(())
}

/// Milliseconds since an arbitrary process-local origin (monotonic).
pub fn now_ms() -> u64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_roundtrip() {
        let w = wide("winsta0\\winlogon");
        assert_eq!(w.last(), Some(&0));
        assert_eq!(from_wide(&w), "winsta0\\winlogon");
        assert_eq!(from_wide(&[0x41, 0x42]), "AB");
    }

    #[test]
    fn test_process_is_not_system() {
        // Tests never run as SYSTEM; this exercises the token code path.
        assert!(!is_local_system().unwrap());
        is_elevated().unwrap();
    }
}
