//! Shared primitives for the restricted children the service starts (pinpad helper, tv-on
//! child): privilege-stripped token, kill-on-close job, mitigation attributes, and the
//! "create suspended -> assign to job -> resume" sequence.
//!
//! - Token: `CreateRestrictedToken(own, DISABLE_MAX_PRIVILEGE)` keeps the SYSTEM user and
//!   groups but removes every privilege except SeChangeNotify; then `DuplicateTokenEx(..,
//!   TokenPrimary)`. Callers adjust session / UIAccess / integrity on the duplicate.
//! - Job: `KILL_ON_JOB_CLOSE` (no child outlives the service), `DIE_ON_UNHANDLED_EXCEPTION`,
//!   `ACTIVE_PROCESS` = 1 (the child can never start another process).
//! - Attributes: `PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY` (no remote images, prefer System32),
//!   `PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY` (child creation restricted) and, when std
//!   handles are passed, `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` (inherit exactly those handles).
//!   An attribute the OS rejects in `UpdateProcThreadAttribute` is logged and skipped; if
//!   `CreateProcessAsUserW` rejects the list as a whole (invalid parameter / not supported),
//!   the launch is retried once without attributes.
//! - `AssignProcessToJobObject` then `ResumeThread`; if either fails the suspended process is
//!   terminated and the launch fails.
//! - `DETACHED_PROCESS`, not `CREATE_NO_WINDOW`: sofa-logon is a console-subsystem exe, and a
//!   console (even a hidden one) means the OS starts a `conhost.exe` child for it, which the
//!   child-process policy blocks; the process then dies in DLL init with 0xC0000142
//!   (`STATUS_DLL_INIT_FAILED`; reproduced by the tvspawn end-to-end test). Detached, no
//!   console and no conhost exist; std handles are only the pipes passed explicitly (or none).

use std::path::Path;

use anyhow::{Context, Result};
use windows::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED, HANDLE, WAIT_TIMEOUT,
};
use windows::Win32::Security::{
    CreateRestrictedToken, DISABLE_MAX_PRIVILEGE, DuplicateTokenEx, SecurityImpersonation,
    TOKEN_ACCESS_MASK, TOKEN_ALL_ACCESS, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY,
    TokenPrimary,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::RemoteDesktop::WTSQueryUserToken;
use windows::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateProcessAsUserW, DETACHED_PROCESS, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcessToken, PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES,
    STARTUPINFOEXW, STARTUPINFOW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::core::{Owned, PCWSTR, PWSTR};

use crate::logln;
use crate::win::wide;

/// `PROCESS_CREATION_MITIGATION_POLICY_IMAGE_LOAD_NO_REMOTE_ALWAYS_ON` (winnt.h).
const IMAGE_LOAD_NO_REMOTE_ALWAYS_ON: u64 = 1 << 52;
/// `PROCESS_CREATION_MITIGATION_POLICY_IMAGE_LOAD_PREFER_SYSTEM32_ALWAYS_ON` (winnt.h).
const IMAGE_LOAD_PREFER_SYSTEM32_ALWAYS_ON: u64 = 1 << 60;
/// Mitigation policy bits applied to every child at creation.
pub const MITIGATIONS: u64 = IMAGE_LOAD_NO_REMOTE_ALWAYS_ON | IMAGE_LOAD_PREFER_SYSTEM32_ALWAYS_ON;
/// `PROCESS_CREATION_CHILD_PROCESS_RESTRICTED`.
const CHILD_PROCESS_RESTRICTED: u32 = 0x1;

/// Standard handles for the child (must be inheritable; they become the handle list).
#[derive(Clone, Copy)]
pub struct StdHandles {
    pub input: HANDLE,
    pub output: HANDLE,
    pub error: HANDLE,
}

impl StdHandles {
    /// Distinct handles, for `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` (duplicates are rejected).
    fn distinct(&self) -> Vec<HANDLE> {
        let mut v = vec![self.input];
        for h in [self.output, self.error] {
            if !v.contains(&h) {
                v.push(h);
            }
        }
        v
    }
}

/// What to start.
pub struct Launch<'a> {
    pub exe: &'a Path,
    pub command_line: String,
    /// `winsta0\...` desktop, or `None` to inherit the service's.
    pub desktop: Option<&'a str>,
    /// Inherited std handles (the only handles inherited), or `None` for no inheritance.
    pub std: Option<StdHandles>,
    /// Name for log lines ("pinpad", "keyboard", "TV child").
    pub label: &'a str,
}

/// True if a `CreateProcessAsUserW` failure may be caused by the attribute list (old OS
/// without a given mitigation): then the launch is retried without attributes.
pub fn attributes_rejected(e: &windows::core::Error) -> bool {
    e.code() == ERROR_INVALID_PARAMETER.to_hresult() || e.code() == ERROR_NOT_SUPPORTED.to_hresult()
}

/// Create the process suspended with `token`, put it in `job`, resume it. Returns the process
/// handle. On any failure after creation the process is terminated.
pub fn launch(token: &Owned<HANDLE>, job: &Owned<HANDLE>, l: &Launch) -> Result<Owned<HANDLE>> {
    let handles = l.std.map(|s| s.distinct()).unwrap_or_default();
    let attrs = AttrList::new(&handles);
    let pi = match create(token, l, attrs.as_ref()) {
        Ok(pi) => pi,
        Err(e) if attrs.is_some() && attributes_rejected(&e) => {
            logln!(
                "process mitigations rejected ({e}); starting {} without them",
                l.label
            );
            create(token, l, None).context("CreateProcessAsUserW")?
        }
        Err(e) => return Err(e).context("CreateProcessAsUserW"),
    };
    drop(attrs);
    // SAFETY: both handles were just returned to us.
    let (process, thread) = unsafe { (Owned::new(pi.hProcess), Owned::new(pi.hThread)) };
    let abort = |why: anyhow::Error| -> anyhow::Error {
        // SAFETY: valid process handle; never let an unjobbed or stuck child live on.
        unsafe {
            let _ = TerminateProcess(*process, 1);
            WaitForSingleObject(*process, 2000);
        }
        why
    };

    // SAFETY: valid job and process handles.
    if let Err(e) = unsafe { AssignProcessToJobObject(**job, *process) } {
        return Err(abort(
            anyhow::Error::new(e).context("AssignProcessToJobObject"),
        ));
    }
    // SAFETY: valid, suspended primary thread.
    if unsafe { ResumeThread(*thread) } == u32::MAX {
        let e = windows::core::Error::from_thread();
        return Err(abort(anyhow::Error::new(e).context("ResumeThread")));
    }
    Ok(process)
}

/// Whether the process behind `h` is still running.
pub fn alive(h: HANDLE) -> bool {
    // SAFETY: caller passes a valid process handle.
    unsafe { WaitForSingleObject(h, 0) == WAIT_TIMEOUT }
}

/// `CreateProcessAsUserW`, suspended, with optional attribute list and std handles.
fn create(
    token: &Owned<HANDLE>,
    l: &Launch,
    attrs: Option<&AttrList>,
) -> windows::core::Result<PROCESS_INFORMATION> {
    let app = wide(&l.exe.to_string_lossy());
    let mut cmd = wide(&l.command_line);
    let mut desktop = l.desktop.map(wide);
    let mut si = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: desktop
                .as_mut()
                .map_or(PWSTR::null(), |d| PWSTR(d.as_mut_ptr())),
            ..Default::default()
        },
        ..Default::default()
    };
    let inherit = match l.std {
        Some(s) => {
            si.StartupInfo.dwFlags |= STARTF_USESTDHANDLES;
            si.StartupInfo.hStdInput = s.input;
            si.StartupInfo.hStdOutput = s.output;
            si.StartupInfo.hStdError = s.error;
            true
        }
        None => false,
    };
    let flags = creation_flags(attrs.is_some());
    if let Some(a) = attrs {
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.lpAttributeList = a.list;
    }
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: all buffers are NUL-terminated and outlive the call; `cmd` is mutable as the
    // API requires; the token is a primary token; with EXTENDED_STARTUPINFO_PRESENT `si` is a
    // full STARTUPINFOEXW whose list outlives the call; std handles (if any) are inheritable
    // and in the handle list.
    unsafe {
        CreateProcessAsUserW(
            Some(**token),
            PCWSTR(app.as_ptr()),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            inherit,
            flags,
            None,
            PCWSTR::null(),
            &si.StartupInfo,
            &mut pi,
        )
    }?;
    Ok(pi)
}

/// Process/thread attribute list with the mitigations (and an optional handle list). Values
/// are boxed so their addresses stay valid until `CreateProcessAsUserW`, as the API requires.
pub struct AttrList {
    _buf: Vec<u64>,
    list: LPPROC_THREAD_ATTRIBUTE_LIST,
    mitigations_value: Box<u64>,
    child_value: Box<u32>,
    handles: Box<[HANDLE]>,
}

impl AttrList {
    /// Build the list; attributes the OS rejects are logged and skipped. `None` if no
    /// attribute could be set at all. `inherit` (may be empty) becomes the handle list.
    pub fn new(inherit: &[HANDLE]) -> Option<Self> {
        let count = if inherit.is_empty() { 2 } else { 3 };
        let mut size = 0usize;
        // SAFETY: size query (fails with ERROR_INSUFFICIENT_BUFFER by design).
        let _ = unsafe { InitializeProcThreadAttributeList(None, count, None, &mut size) };
        if size == 0 {
            logln!("process attribute lists unsupported; starting without mitigations");
            return None;
        }
        let mut buf = vec![0u64; size.div_ceil(8)];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(buf.as_mut_ptr().cast());
        // SAFETY: `buf` has `size` bytes, 8-aligned.
        if let Err(e) =
            unsafe { InitializeProcThreadAttributeList(Some(list), count, None, &mut size) }
        {
            logln!("InitializeProcThreadAttributeList failed ({e}); no mitigations");
            return None;
        }
        let me = Self {
            _buf: buf,
            list,
            mitigations_value: Box::new(MITIGATIONS),
            child_value: Box::new(CHILD_PROCESS_RESTRICTED),
            handles: inherit.into(),
        };
        let mitigations: *const u64 = &*me.mitigations_value;
        let child: *const u32 = &*me.child_value;
        let mut entries = vec![
            (
                "mitigation policy",
                PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
                mitigations.cast(),
                size_of::<u64>(),
            ),
            (
                "child process policy",
                PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
                child.cast(),
                size_of::<u32>(),
            ),
        ];
        if !me.handles.is_empty() {
            entries.push((
                "handle list",
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                me.handles.as_ptr().cast(),
                size_of_val(&*me.handles),
            ));
        }
        let mut set = 0;
        for (name, attr, value, len) in entries {
            // SAFETY: initialised list; `value` points to boxed data of `len` bytes that lives
            // as long as `me`.
            match unsafe {
                UpdateProcThreadAttribute(me.list, 0, attr as usize, Some(value), len, None, None)
            } {
                Ok(()) => set += 1,
                Err(e) => logln!("process attribute '{name}' unsupported ({e}); skipped"),
            }
        }
        if set == 0 {
            return None;
        }
        Some(me)
    }
}

impl Drop for AttrList {
    fn drop(&mut self) {
        // SAFETY: the list was initialised in `new`.
        unsafe { DeleteProcThreadAttributeList(self.list) };
    }
}

/// The service's own token minus all privileges (user SID, groups and integrity unchanged).
pub fn restricted_primary_token() -> Result<Owned<HANDLE>> {
    let mut own = HANDLE::default();
    let access: TOKEN_ACCESS_MASK = TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY;
    // SAFETY: pseudo handle; `own` receives a handle we wrap immediately.
    unsafe { OpenProcessToken(GetCurrentProcess(), access, &mut own) }
        .context("OpenProcessToken")?;
    // SAFETY: freshly opened handle.
    restricted(unsafe { Owned::new(own) })
}

/// The token of the user signed in to `session`, minus all privileges. With UAC on this is
/// an administrator's ordinary token, not the elevated one.
pub fn restricted_user_token(session: u32) -> Result<Owned<HANDLE>> {
    let mut user = HANDLE::default();
    // SAFETY: out handle, wrapped immediately.
    unsafe { WTSQueryUserToken(session, &mut user) }.context("WTSQueryUserToken")?;
    // SAFETY: freshly returned handle.
    restricted(unsafe { Owned::new(user) })
}

/// A primary copy of `token` without privileges.
fn restricted(token: Owned<HANDLE>) -> Result<Owned<HANDLE>> {
    let mut restricted = HANDLE::default();
    // SAFETY: valid source token; no SID lists; out handle.
    unsafe {
        CreateRestrictedToken(
            *token,
            DISABLE_MAX_PRIVILEGE,
            None,
            None,
            None,
            &mut restricted,
        )
    }
    .context("CreateRestrictedToken(DISABLE_MAX_PRIVILEGE)")?;
    // SAFETY: freshly created handle.
    let restricted = unsafe { Owned::new(restricted) };

    let mut dup = HANDLE::default();
    // SAFETY: valid source token, out handle.
    unsafe {
        DuplicateTokenEx(
            *restricted,
            TOKEN_ALL_ACCESS,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut dup,
        )
    }
    .context("DuplicateTokenEx")?;
    // SAFETY: freshly duplicated handle.
    Ok(unsafe { Owned::new(dup) })
}

/// Job limits: kill on close, die on unhandled exception, one process.
pub fn single_process_limits() -> JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    info.BasicLimitInformation.ActiveProcessLimit = 1;
    info
}

/// Anonymous job with `limits`.
pub fn job(limits: &JOBOBJECT_EXTENDED_LIMIT_INFORMATION) -> Result<Owned<HANDLE>> {
    // SAFETY: anonymous job, default security.
    let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }.context("CreateJobObjectW")?;
    // SAFETY: freshly created handle.
    let job = unsafe { Owned::new(job) };
    // SAFETY: struct and size match the info class.
    unsafe {
        SetInformationJobObject(
            *job,
            JobObjectExtendedLimitInformation,
            (limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    }
    .context("SetInformationJobObject")?;
    Ok(job)
}

/// Creation flags: suspended until the process is in the job; detached (no console, so no
/// conhost child, see the module docs).
pub fn creation_flags(extended: bool) -> PROCESS_CREATION_FLAGS {
    let base = CREATE_SUSPENDED | DETACHED_PROCESS;
    if extended {
        base | EXTENDED_STARTUPINFO_PRESENT
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Security::{GetTokenInformation, TOKEN_PRIVILEGES, TokenPrivileges};

    #[test]
    fn mitigation_bits_match_winnt_h() {
        assert_eq!(MITIGATIONS, 0x1010_0000_0000_0000);
        assert_eq!(CHILD_PROCESS_RESTRICTED, 1);
        assert!(creation_flags(true).contains(EXTENDED_STARTUPINFO_PRESENT));
        assert!(creation_flags(true).contains(CREATE_SUSPENDED));
        assert!(!creation_flags(false).contains(EXTENDED_STARTUPINFO_PRESENT));
        assert!(creation_flags(false).contains(DETACHED_PROCESS));
        assert!(
            !creation_flags(true).contains(windows::Win32::System::Threading::CREATE_NO_WINDOW),
            "a console would need a conhost child, which the child-process policy blocks"
        );
    }

    #[test]
    fn job_allows_one_process_and_dies_with_service() {
        let j = single_process_limits().BasicLimitInformation;
        assert_eq!(j.ActiveProcessLimit, 1);
        assert!(j.LimitFlags.contains(JOB_OBJECT_LIMIT_ACTIVE_PROCESS));
        assert!(j.LimitFlags.contains(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE));
        // Creating the job needs no privilege.
        job(&single_process_limits()).unwrap();
    }

    #[test]
    fn only_invalid_or_unsupported_retries_without_attributes() {
        assert!(attributes_rejected(
            &ERROR_INVALID_PARAMETER.to_hresult().into()
        ));
        assert!(attributes_rejected(
            &ERROR_NOT_SUPPORTED.to_hresult().into()
        ));
        assert!(!attributes_rejected(
            &windows::Win32::Foundation::ERROR_ACCESS_DENIED
                .to_hresult()
                .into()
        ));
    }

    #[test]
    fn attribute_list_builds_on_this_os() {
        assert!(AttrList::new(&[]).is_some());
    }

    #[test]
    fn std_handles_are_deduplicated_for_the_handle_list() {
        let a = HANDLE(4 as _);
        let b = HANDLE(8 as _);
        let s = StdHandles {
            input: a,
            output: b,
            error: b,
        };
        assert_eq!(s.distinct(), vec![a, b]);
    }

    #[test]
    fn restricted_token_keeps_at_most_change_notify() {
        // Works unprivileged: restrict the test process's own token.
        let t = restricted_primary_token().unwrap();
        let mut buf = vec![0u64; 512];
        let mut len = 0u32;
        // SAFETY: writable buffer of the given size.
        unsafe {
            GetTokenInformation(
                *t,
                TokenPrivileges,
                Some(buf.as_mut_ptr().cast()),
                (buf.len() * 8) as u32,
                &mut len,
            )
        }
        .unwrap();
        // SAFETY: buffer holds a TOKEN_PRIVILEGES.
        let privs = unsafe { &*(buf.as_ptr() as *const TOKEN_PRIVILEGES) };
        assert!(
            privs.PrivilegeCount <= 1,
            "only SeChangeNotifyPrivilege may remain, got {}",
            privs.PrivilegeCount
        );
    }
}
