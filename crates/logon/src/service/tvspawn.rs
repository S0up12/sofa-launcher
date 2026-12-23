//! Start the sandboxed `tv-on` child (thin Win32 layer). The service never runs TV network
//! code itself; see `crate::tvchild` for the child side and [`crate::tv_wire`] for the
//! protocol.
//!
//! Sandbox (shared parts in [`super::sandbox`]):
//! - token: the service token via `CreateRestrictedToken(DISABLE_MAX_PRIVILEGE)` (no
//!   privileges but SeChangeNotify), then the integrity label lowered to
//!   [`TV_CHILD_INTEGRITY`] (Low, S-1-16-4096: no write access to anything not labelled Low,
//!   no write/handle access to SYSTEM-integrity processes); session 0, no desktop of its own,
//!   no window;
//! - job: `KILL_ON_JOB_CLOSE`, `DIE_ON_UNHANDLED_EXCEPTION`, `ACTIVE_PROCESS` = 1, and a
//!   [`TV_CHILD_MEMORY_LIMIT`]; the service terminates the job after
//!   [`crate::tv_wire::CHILD_KILL_AFTER`] or when a user signs in;
//! - mitigations + child-process policy, and a handle list so the child inherits exactly its
//!   two pipe ends;
//! - stdin: anonymous pipe carrying the request (never the command line); stdout + stderr:
//!   one anonymous pipe the service reads (bounded) and logs sanitised.

use std::fs::File;
use std::io::{Read, Write};
use std::os::windows::io::FromRawHandle;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result};
use windows::Win32::Foundation::{
    HANDLE, HANDLE_FLAG_INHERIT, HLOCAL, LocalFree, SetHandleInformation, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows::Win32::Security::{
    CreateWellKnownSid, GetLengthSid, PSID, SID_AND_ATTRIBUTES, SetTokenInformation,
    TOKEN_MANDATORY_LABEL, TokenIntegrityLevel, WELL_KNOWN_SID_TYPE, WinLowLabelSid,
};
use windows::Win32::System::JobObjects::{JOB_OBJECT_LIMIT_PROCESS_MEMORY, TerminateJobObject};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::SystemServices::SE_GROUP_INTEGRITY;
use windows::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject};
use windows::core::{Owned, PCWSTR};

use super::sandbox::{self, Launch, StdHandles};
use crate::tv_wire::{self, exit};

/// Integrity level of the tv-on child: Low (S-1-16-4096).
///
/// FALLBACK (needs real-hardware verification): if WOL / HTTP / WebSocket / TLS fail at Low
/// integrity, change this to `windows::Win32::Security::WinMediumLabelSid` (S-1-16-8192).
/// Never leave the child at System integrity.
pub const TV_CHILD_INTEGRITY: WELL_KNOWN_SID_TYPE = WinLowLabelSid;
/// Per-process memory cap for the child (a power-on needs a few MiB).
pub const TV_CHILD_MEMORY_LIMIT: usize = 256 * 1024 * 1024;
/// Pipe buffer size; larger than any request, so writing it never blocks.
const PIPE_BUFFER: u32 = 2 * tv_wire::MAX_REQUEST_BYTES as u32;
const _: () = assert!(PIPE_BUFFER as usize > tv_wire::MAX_REQUEST_BYTES);

/// A running tv-on child.
pub struct TvChild {
    process: Owned<HANDLE>,
    // Closing the job kills the child (KILL_ON_JOB_CLOSE).
    job: Owned<HANDLE>,
    output: mpsc::Receiver<Vec<u8>>,
}

impl TvChild {
    /// Wait up to `ms`; the exit code if the child has exited.
    pub fn wait(&self, ms: u32) -> Option<u32> {
        // SAFETY: valid process handle owned by self.
        if unsafe { WaitForSingleObject(*self.process, ms) } != WAIT_OBJECT_0 {
            return None;
        }
        let mut code = 0u32;
        // SAFETY: valid process handle, out pointer.
        unsafe { GetExitCodeProcess(*self.process, &mut code) }.ok()?;
        Some(code)
    }

    /// Terminate the job (the child) and wait briefly for it to go.
    pub fn kill(&self) {
        // SAFETY: valid job / process handles; failure means it already exited.
        unsafe {
            let _ = TerminateJobObject(*self.job, exit::KILLED);
            WaitForSingleObject(*self.process, 2000);
        }
    }

    /// The child's output (at most [`tv_wire::MAX_OUTPUT_BYTES`]); call after it exited.
    pub fn output(&self) -> Vec<u8> {
        self.output
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or_default()
    }
}

/// Command line of the child: `"<exe>" tv-on` (no data on it).
pub fn command_line(exe: &Path) -> String {
    format!("\"{}\" tv-on", exe.display())
}

/// Start the child and hand it `request` over stdin.
pub fn spawn(exe: &Path, request: &[u8]) -> Result<TvChild> {
    spawn_command(exe, command_line(exe), request)
}

fn spawn_command(exe: &Path, command_line: String, request: &[u8]) -> Result<TvChild> {
    anyhow::ensure!(
        request.len() <= tv_wire::MAX_REQUEST_BYTES,
        "request too large"
    );
    let token = sandbox::restricted_primary_token()?;
    set_integrity(*token, TV_CHILD_INTEGRITY)?;
    let job = sandbox::job(&job_limits())?;

    let (in_read, in_write) = pipe(Side::Read)?;
    // The whole request fits the pipe buffer: write it and close our end before the child
    // exists, so it reads request + EOF and the service never blocks on it.
    let mut stdin = into_file(in_write);
    stdin
        .write_all(request)
        .and_then(|()| stdin.flush())
        .context("write request to the TV child pipe")?;
    drop(stdin);
    let (out_read, out_write) = pipe(Side::Write)?;
    let process = sandbox::launch(
        &token,
        &job,
        &Launch {
            exe,
            command_line,
            desktop: None,
            std: Some(StdHandles {
                input: *in_read,
                output: *out_write,
                error: *out_write,
            }),
            label: "TV child",
        },
    )?;
    // Only the child may hold these ends, or EOF would never come.
    drop(in_read);
    drop(out_write);
    let output = match read_in_background(into_file(out_read)) {
        Ok(rx) => rx,
        Err(e) => {
            // SAFETY: valid job handle; never leave an unwatched child.
            unsafe {
                let _ = TerminateJobObject(*job, exit::KILLED);
            }
            return Err(e);
        }
    };
    Ok(TvChild {
        process,
        job,
        output,
    })
}

/// Job limits: the shared single-process limits plus a memory cap.
fn job_limits() -> windows::Win32::System::JobObjects::JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
    let mut info = sandbox::single_process_limits();
    info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    info.ProcessMemoryLimit = TV_CHILD_MEMORY_LIMIT;
    info
}

/// Which end of a pipe the child gets.
enum Side {
    Read,
    Write,
}

/// Anonymous pipe `(read, write)`; only the child's end is made inheritable.
fn pipe(child_end: Side) -> Result<(Owned<HANDLE>, Owned<HANDLE>)> {
    let (mut r, mut w) = (HANDLE::default(), HANDLE::default());
    // SAFETY: out pointers; default security, not inheritable.
    unsafe { CreatePipe(&mut r, &mut w, None, PIPE_BUFFER) }.context("CreatePipe")?;
    // SAFETY: freshly created handles we own from here on.
    let (r, w) = unsafe { (Owned::new(r), Owned::new(w)) };
    let child = match child_end {
        Side::Read => *r,
        Side::Write => *w,
    };
    // SAFETY: valid handle we own.
    unsafe { SetHandleInformation(child, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }
        .context("SetHandleInformation(inherit)")?;
    Ok((r, w))
}

/// Move an owned handle into a `File` (which closes it on drop).
fn into_file(h: Owned<HANDLE>) -> File {
    let raw = *h;
    std::mem::forget(h);
    // SAFETY: we owned `raw`; ownership moves into the File.
    unsafe { File::from_raw_handle(raw.0) }
}

/// Read until EOF on a thread, keeping at most [`tv_wire::MAX_OUTPUT_BYTES`] (the rest is
/// drained and dropped so the child never blocks on a full pipe).
fn read_in_background(file: File) -> Result<mpsc::Receiver<Vec<u8>>> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("tv-child-out".into())
        .spawn(move || {
            let _ = tx.send(read_bounded(file, tv_wire::MAX_OUTPUT_BYTES));
        })
        .context("spawn output reader")?;
    Ok(rx)
}

fn read_bounded(mut r: impl Read, max: usize) -> Vec<u8> {
    let mut kept = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        match r.read(&mut buf) {
            Ok(0) | Err(_) => return kept,
            Ok(n) => {
                let room = max.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
        }
    }
}

/// Lower `token`'s mandatory integrity label to `level` (lowering needs no privilege).
pub fn set_integrity(token: HANDLE, level: WELL_KNOWN_SID_TYPE) -> Result<()> {
    // SECURITY_MAX_SID_SIZE is 68 bytes.
    let mut sid_buf = [0u64; 9];
    let mut len = size_of_val(&sid_buf) as u32;
    let sid = PSID(sid_buf.as_mut_ptr().cast());
    // SAFETY: writable buffer of `len` bytes.
    unsafe { CreateWellKnownSid(level, None, Some(sid), &mut len) }
        .context("CreateWellKnownSid(integrity label)")?;
    write_integrity(token, sid)
}

/// [`set_integrity`] for a level without a well-known name (`S-1-16-..`). Raising needs the
/// service's own privileges.
pub fn set_integrity_sid(token: HANDLE, level: PCWSTR) -> Result<()> {
    let mut sid = PSID::default();
    // SAFETY: a NUL-terminated constant and an out pointer; freed below.
    unsafe { ConvertStringSidToSidW(level, &mut sid) }.context("ConvertStringSidToSidW")?;
    let result = write_integrity(token, sid);
    // SAFETY: allocated by ConvertStringSidToSidW, as documented.
    unsafe { LocalFree(Some(HLOCAL(sid.0))) };
    result
}

/// `sid` must be a valid SID.
fn write_integrity(token: HANDLE, sid: PSID) -> Result<()> {
    let label = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
            Sid: sid,
            Attributes: SE_GROUP_INTEGRITY as u32,
        },
    };
    // SAFETY: the caller passes a valid SID, which outlives the call.
    let size = size_of::<TOKEN_MANDATORY_LABEL>() as u32 + unsafe { GetLengthSid(sid) };
    // SAFETY: TOKEN_MANDATORY_LABEL followed by its SID; size as documented.
    unsafe {
        SetTokenInformation(
            token,
            TokenIntegrityLevel,
            (&label as *const TOKEN_MANDATORY_LABEL).cast(),
            size,
        )
    }
    .context("SetTokenInformation(TokenIntegrityLevel)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Security::{
        EqualSid, GetTokenInformation, WinMediumLabelSid, WinSystemLabelSid,
    };

    /// The keyboard helper's level lies between the user's programs and elevated ones.
    #[test]
    fn a_level_without_a_name_can_be_set() {
        use windows::core::w;
        let token = sandbox::restricted_primary_token().unwrap();
        // Low, by its number (a test may only lower the level).
        set_integrity_sid(*token, w!("S-1-16-4096")).unwrap();
        assert!(integrity_is(*token, WinLowLabelSid));
        assert!(set_integrity_sid(*token, w!("nonsense")).is_err());
    }

    fn integrity_is(token: HANDLE, level: WELL_KNOWN_SID_TYPE) -> bool {
        let mut buf = vec![0u64; 16];
        let mut len = 0u32;
        // SAFETY: writable buffer of the given size.
        unsafe {
            GetTokenInformation(
                token,
                TokenIntegrityLevel,
                Some(buf.as_mut_ptr().cast()),
                (buf.len() * 8) as u32,
                &mut len,
            )
        }
        .unwrap();
        // SAFETY: the buffer holds a TOKEN_MANDATORY_LABEL whose SID points inside it.
        let label = unsafe { &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL) };
        let mut want = [0u64; 9];
        let mut wlen = size_of_val(&want) as u32;
        let wsid = PSID(want.as_mut_ptr().cast());
        // SAFETY: writable buffer.
        unsafe { CreateWellKnownSid(level, None, Some(wsid), &mut wlen) }.unwrap();
        // SAFETY: both SIDs valid.
        unsafe { EqualSid(label.Label.Sid, wsid) }.is_ok()
    }

    #[test]
    fn child_token_is_low_integrity_without_privileges() {
        assert_eq!(TV_CHILD_INTEGRITY, WinLowLabelSid);
        // Works unprivileged on the test process's own token.
        let t = sandbox::restricted_primary_token().unwrap();
        set_integrity(*t, TV_CHILD_INTEGRITY).unwrap();
        assert!(integrity_is(*t, WinLowLabelSid));
        assert!(!integrity_is(*t, WinMediumLabelSid));
        // Raising it again is not possible without privilege.
        assert!(set_integrity(*t, WinSystemLabelSid).is_err());
    }

    #[test]
    fn job_has_memory_cap_and_single_process() {
        let j = job_limits();
        assert_eq!(j.BasicLimitInformation.ActiveProcessLimit, 1);
        assert!(
            j.BasicLimitInformation
                .LimitFlags
                .contains(JOB_OBJECT_LIMIT_PROCESS_MEMORY)
        );
        assert_eq!(j.ProcessMemoryLimit, TV_CHILD_MEMORY_LIMIT);
        sandbox::job(&j).unwrap();
    }

    #[test]
    fn command_line_carries_no_data() {
        let cmd = command_line(Path::new(r"C:\Program Files\sofa\sofa-logon.exe"));
        assert_eq!(cmd, r#""C:\Program Files\sofa\sofa-logon.exe" tv-on"#);
    }

    #[test]
    fn bounded_reader_keeps_prefix_and_drains() {
        let data = vec![b'x'; 10_000];
        let got = read_bounded(&data[..], 100);
        assert_eq!(got.len(), 100);
        assert_eq!(read_bounded(&b"hi\n"[..], 100), b"hi\n");
    }

    #[test]
    fn sandboxed_child_runs_with_pipes() {
        // End-to-end through the real sandbox (restricted token, Low integrity, job,
        // mitigations, handle list, pipes) with a system binary instead of `tv-on`:
        // `findstr` would need a child process, so only cmd's built-in `echo` is used.
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let cmd = Path::new(&system).join(r"System32\cmd.exe");
        let child = spawn_command(
            &cmd,
            format!("\"{}\" /d /c echo sofa-ok", cmd.display()),
            b"{}",
        )
        .unwrap();
        let mut code = None;
        for _ in 0..100 {
            code = child.wait(100);
            if code.is_some() {
                break;
            }
        }
        if code.is_none() {
            child.kill();
        }
        assert_eq!(code, Some(0));
        let out = String::from_utf8(child.output()).unwrap();
        assert_eq!(out.trim(), "sofa-ok");
    }
}
