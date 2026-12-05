//! Sleep, restart and shut down the PC (tray menu, later the shell's power menu).
//!
//! All three need `SeShutdownPrivilege`, which standard users hold but is disabled by
//! default, so it is enabled on the process token first. Blocking calls: run them off the
//! async runtime's worker threads (`spawn_blocking`).

use std::mem::size_of;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_NOT_ALL_ASSIGNED, ERROR_SUCCESS, GetLastError, HANDLE, LUID, WIN32_ERROR,
};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
    SE_SHUTDOWN_NAME, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::{
    InitiateShutdownW, SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_OTHER, SHUTDOWN_FLAGS,
    SHUTDOWN_POWEROFF, SHUTDOWN_RESTART,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::PCWSTR;

/// Put the PC to sleep (S3 / modern standby; not hibernate). Returns after wake-up.
pub fn sleep() -> anyhow::Result<()> {
    enable_shutdown_privilege()?;
    // SAFETY: plain Win32 call.
    if unsafe { SetSuspendState(false, false, false) } {
        Ok(())
    } else {
        Err(windows::core::Error::from_thread()).context("SetSuspendState")
    }
}

/// When this agent last started a restart, so `WM_ENDSESSION` leaves the TV on (the PC is
/// back in a minute). Cleared if the restart fails or is cancelled; also expires after
/// [`RESTART_WINDOW`] in case another app vetoed it before this one was asked.
static AGENT_RESTART: Mutex<Option<Instant>> = Mutex::new(None);

/// How long an agent-started restart counts as the reason for a session end.
pub const RESTART_WINDOW: Duration = Duration::from_secs(120);

/// Whether a restart requested at `requested` still explains a session end at `now`.
pub fn restart_pending(requested: Option<Instant>, now: Instant) -> bool {
    requested.is_some_and(|at| now.saturating_duration_since(at) < RESTART_WINDOW)
}

fn agent_restart() -> std::sync::MutexGuard<'static, Option<Instant>> {
    AGENT_RESTART.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether the session is ending because of [`restart`].
pub fn agent_restart_pending() -> bool {
    restart_pending(*agent_restart(), Instant::now())
}

/// Forget a pending [`restart`] (the session end was cancelled).
pub fn clear_agent_restart() {
    *agent_restart() = None;
}

/// Restart the PC. Apps get the normal chance to close. The TV is left on.
pub fn restart() -> anyhow::Result<()> {
    *agent_restart() = Some(Instant::now());
    initiate(SHUTDOWN_RESTART).inspect_err(|_| clear_agent_restart())
}

/// Power the PC off (full shutdown, not hybrid/fast startup).
pub fn shut_down() -> anyhow::Result<()> {
    initiate(SHUTDOWN_POWEROFF)
}

fn initiate(flags: SHUTDOWN_FLAGS) -> anyhow::Result<()> {
    enable_shutdown_privilege()?;
    // SAFETY: plain Win32 call with null machine name (local) and no message.
    let code = unsafe {
        InitiateShutdownW(
            PCWSTR::null(),
            PCWSTR::null(),
            0,
            flags,
            SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_FLAG_PLANNED,
        )
    };
    let code = WIN32_ERROR(code);
    if code != ERROR_SUCCESS {
        return Err(windows::core::Error::from_hresult(code.to_hresult()))
            .context("InitiateShutdownW");
    }
    Ok(())
}

/// Enable `SeShutdownPrivilege` on this process's token.
pub fn enable_shutdown_privilege() -> anyhow::Result<()> {
    let mut token = HANDLE::default();
    // SAFETY: valid out-pointers; the token handle is closed before returning.
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .context("OpenProcessToken")?;
        let result = adjust(token);
        let _ = CloseHandle(token);
        result
    }
}

/// SAFETY: `token` must be a valid token handle with TOKEN_ADJUST_PRIVILEGES access.
unsafe fn adjust(token: HANDLE) -> anyhow::Result<()> {
    let mut luid = LUID::default();
    // SAFETY: per function contract.
    unsafe {
        LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut luid)
            .context("LookupPrivilegeValueW")?;
        let privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: luid,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        AdjustTokenPrivileges(
            token,
            false,
            Some(&privileges),
            size_of::<TOKEN_PRIVILEGES>() as u32,
            None,
            None,
        )
        .context("AdjustTokenPrivileges")?;
        // Succeeds even when the privilege is not held; that case sets the last error.
        if GetLastError() == ERROR_NOT_ALL_ASSIGNED {
            bail!("this account does not hold SeShutdownPrivilege");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only touches this test process's own token; never sleeps or shuts down.
    #[test]
    fn shutdown_privilege_can_be_enabled() {
        enable_shutdown_privilege().unwrap();
    }

    #[test]
    fn agent_restart_expires() {
        let at = Instant::now();
        assert!(!restart_pending(None, at));
        assert!(restart_pending(Some(at), at));
        assert!(restart_pending(Some(at), at + RESTART_WINDOW / 2));
        assert!(!restart_pending(Some(at), at + RESTART_WINDOW));
        // A clock oddity (now before request) still counts as pending.
        assert!(restart_pending(Some(at + RESTART_WINDOW), at));
    }
}
