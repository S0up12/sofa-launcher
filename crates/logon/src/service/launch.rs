//! Launch the pinpad helper on the secure desktop of a session (thin Win32 layer).
//!
//! Call sequence (service runs as LocalSystem in session 0):
//! 1. `OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY | ..)`
//! 2. `CreateRestrictedToken(own, DISABLE_MAX_PRIVILEGE)`: same SYSTEM user, groups and System
//!    integrity, but every privilege except SeChangeNotify removed. The helper parses
//!    arbitrary HID input through SDL, so a parser bug must not hand out SeTcb, SeDebug,
//!    SeImpersonate, SeAssignPrimaryToken, ...
//! 3. `DuplicateTokenEx(.., TOKEN_ALL_ACCESS, SecurityImpersonation, TokenPrimary)`
//! 4. `SetTokenInformation(dup, TokenSessionId, console_session)` (needs SeTcbPrivilege in the
//!    *service's* token, which LocalSystem holds enabled)
//! 5. `SetTokenInformation(dup, TokenUIAccess, 1)`: puts the helper's windows in the
//!    UIAccess z-order band, above LogonUI, like the logon-screen On-Screen Keyboard. If this
//!    or a later step fails, the whole sequence is retried once without it.
//! 6. Job object: `KILL_ON_JOB_CLOSE` (the helper can't outlive the service even if the
//!    service crashes), `DIE_ON_UNHANDLED_EXCEPTION`, and `ACTIVE_PROCESS` with a limit of 1
//!    (the helper can never start a child).
//!
//! Steps 1-3, 6-8 are shared with the tv-on child ([`super::sandbox`]).
//! 7. `CreateProcessAsUserW(dup, exe, "\"exe\" pinpad", .., CREATE_SUSPENDED |
//!    DETACHED_PROCESS | EXTENDED_STARTUPINFO_PRESENT, env = inherit,
//!    STARTUPINFOEXW{ lpDesktop = "winsta0\\winlogon", attributes })` with
//!    - `PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY`: no remote images, prefer System32 images;
//!    - `PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY`: child process creation restricted.
//!
//!    An attribute the OS rejects in `UpdateProcThreadAttribute` is logged and skipped; if
//!    `CreateProcessAsUserW` rejects the attribute list as a whole (invalid parameter / not
//!    supported), it is retried once without attributes. Neither fails the launch.
//! 8. `AssignProcessToJobObject` then `ResumeThread`; if either fails the suspended process is
//!    terminated and the launch fails (a helper stuck suspended must not count as alive).

use std::path::Path;

use anyhow::{Context, Result};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::{SetTokenInformation, TokenSessionId, TokenUIAccess};
use windows::Win32::System::Threading::{GetProcessId, TerminateProcess, WaitForSingleObject};
use windows::core::Owned;

use super::sandbox::{self, Launch};
use crate::logln;

/// Desktop the helper is created on.
pub const SECURE_DESKTOP: &str = "winsta0\\winlogon";

/// A running helper process.
pub struct Helper {
    pub session: u32,
    process: Owned<HANDLE>,
    // Closing the job kills the helper (KILL_ON_JOB_CLOSE); held for that reason.
    _job: Owned<HANDLE>,
}

impl Helper {
    /// Whether the process is still running.
    pub fn alive(&self) -> bool {
        sandbox::alive(*self.process)
    }

    /// Terminate and wait briefly for exit. Dropping also kills it via the job.
    pub fn kill(self) {
        // SAFETY: valid process handle; failure means it already exited.
        unsafe {
            let _ = TerminateProcess(*self.process, 0);
            WaitForSingleObject(*self.process, 2000);
        }
    }
}

/// Command line for the helper: `"<exe>" pinpad`.
pub fn helper_command_line(exe: &Path) -> String {
    format!("\"{}\" pinpad", exe.display())
}

/// Start the helper in `session` on the secure desktop. Tries a UIAccess token first and
/// falls back to a plain one if process creation with it fails.
pub fn spawn(exe: &Path, session: u32) -> Result<Helper> {
    match spawn_with(exe, session, true) {
        Ok(h) => Ok(h),
        Err(e) => {
            logln!("start with UIAccess failed ({e:#}); retrying without");
            spawn_with(exe, session, false)
        }
    }
}

fn spawn_with(exe: &Path, session: u32, ui_access: bool) -> Result<Helper> {
    let token = helper_token(session, ui_access)?;
    let job = sandbox::job(&sandbox::single_process_limits())?;
    let process = sandbox::launch(
        &token,
        &job,
        &Launch {
            exe,
            command_line: helper_command_line(exe),
            desktop: Some(SECURE_DESKTOP),
            std: None,
            label: "helper",
        },
    )?;
    // SAFETY: valid process handle.
    let pid = unsafe { GetProcessId(*process) };
    logln!(
        "helper started pid={pid} session={session} desktop={SECURE_DESKTOP} uiaccess={ui_access}"
    );
    Ok(Helper {
        session,
        process,
        _job: job,
    })
}

/// Restricted SYSTEM primary token bound to `session`, optionally with the UIAccess flag
/// (higher z-order band).
fn helper_token(session: u32, ui_access: bool) -> Result<Owned<HANDLE>> {
    let dup = sandbox::restricted_primary_token()?;
    // SAFETY: u32 in, size matches.
    unsafe {
        SetTokenInformation(
            *dup,
            TokenSessionId,
            (&session as *const u32).cast(),
            size_of::<u32>() as u32,
        )
    }
    .context("SetTokenInformation(TokenSessionId)")?;

    if ui_access {
        let flag: u32 = 1;
        // SAFETY: u32 in, size matches.
        unsafe {
            SetTokenInformation(
                *dup,
                TokenUIAccess,
                (&flag as *const u32).cast(),
                size_of::<u32>() as u32,
            )
        }
        .context("SetTokenInformation(TokenUIAccess)")?;
    }
    Ok(dup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_is_quoted() {
        let cmd = helper_command_line(Path::new(r"C:\Program Files\sofa\sofa-logon.exe"));
        assert_eq!(cmd, r#""C:\Program Files\sofa\sofa-logon.exe" pinpad"#);
    }
}
