//! Launch the helpers in a session (thin Win32 layer): the PIN pad on the secure desktop, and
//! the on-screen keyboard on the user's desktop.
//!
//! The keyboard ([`Kind::Keyboard`]) takes the same steps with another token: the signed-in
//! user's, without privileges, with UIAccess (so the keyboard is above the Start menu) and at
//! an integrity level just above the user's other programs, as Windows itself gives a
//! UIAccess program, so those cannot tamper with it. It only draws: the user's own agent types.
//!
//! The PIN pad:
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
use windows::Win32::Security::{
    SetTokenInformation, TOKEN_INFORMATION_CLASS, TokenSessionId, TokenUIAccess,
};
use windows::Win32::System::Threading::{GetProcessId, TerminateProcess, WaitForSingleObject};
use windows::core::{Owned, PCWSTR, w};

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

/// Which helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    PinPad,
    Keyboard,
}

impl Kind {
    fn subcommand(self) -> &'static str {
        match self {
            Self::PinPad => "pinpad",
            Self::Keyboard => "keyboard",
        }
    }

    fn desktop(self) -> &'static str {
        match self {
            Self::PinPad => SECURE_DESKTOP,
            Self::Keyboard => "winsta0\\default",
        }
    }
}

/// Command line for the helper: `"<exe>" pinpad` or `"<exe>" keyboard`.
pub fn helper_command_line(exe: &Path, kind: Kind) -> String {
    format!("\"{}\" {}", exe.display(), kind.subcommand())
}

/// Start a helper in `session`. The PIN pad falls back to a token without UIAccess if process
/// creation fails with it; a keyboard without it is of no use (the agent has its own).
pub fn spawn(exe: &Path, session: u32, kind: Kind) -> Result<Helper> {
    match spawn_with(exe, session, kind, true) {
        Err(e) if kind == Kind::PinPad => {
            logln!("start with UIAccess failed ({e:#}); retrying without");
            spawn_with(exe, session, kind, false)
        }
        result => result,
    }
}

fn spawn_with(exe: &Path, session: u32, kind: Kind, ui_access: bool) -> Result<Helper> {
    let token = match kind {
        Kind::PinPad => pinpad_token(session)?,
        Kind::Keyboard => keyboard_token(session)?,
    };
    if ui_access {
        set_flag(&token, TokenUIAccess, 1).context("SetTokenInformation(TokenUIAccess)")?;
    }
    let job = sandbox::job(&sandbox::single_process_limits())?;
    let desktop = kind.desktop();
    let label = kind.subcommand();
    let process = sandbox::launch(
        &token,
        &job,
        &Launch {
            exe,
            command_line: helper_command_line(exe, kind),
            desktop: Some(desktop),
            std: None,
            label,
        },
    )?;
    // SAFETY: valid process handle.
    let pid = unsafe { GetProcessId(*process) };
    logln!("{label} started pid={pid} session={session} desktop={desktop} uiaccess={ui_access}");
    Ok(Helper {
        session,
        process,
        _job: job,
    })
}

/// Restricted SYSTEM primary token bound to `session`.
fn pinpad_token(session: u32) -> Result<Owned<HANDLE>> {
    let token = sandbox::restricted_primary_token()?;
    set_flag(&token, TokenSessionId, session).context("SetTokenInformation(TokenSessionId)")?;
    Ok(token)
}

/// Restricted token of the user signed in to `session` (already bound to it).
fn keyboard_token(session: u32) -> Result<Owned<HANDLE>> {
    let token = sandbox::restricted_user_token(session)?;
    super::tvspawn::set_integrity_sid(*token, KEYBOARD_INTEGRITY)?;
    Ok(token)
}

/// Medium integrity + 0x10.
const KEYBOARD_INTEGRITY: PCWSTR = w!("S-1-16-8208");

fn set_flag(
    token: &Owned<HANDLE>,
    class: TOKEN_INFORMATION_CLASS,
    value: u32,
) -> windows::core::Result<()> {
    // SAFETY: u32 in, size matches.
    unsafe {
        SetTokenInformation(
            **token,
            class,
            (&value as *const u32).cast(),
            size_of::<u32>() as u32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_line_is_quoted() {
        let exe = Path::new(r"C:\Program Files\sofa\sofa-logon.exe");
        let cmd = helper_command_line(exe, Kind::PinPad);
        assert_eq!(cmd, r#""C:\Program Files\sofa\sofa-logon.exe" pinpad"#);
        assert!(helper_command_line(exe, Kind::Keyboard).ends_with(r#"" keyboard"#));
    }
}
