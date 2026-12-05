//! Windows security helpers for the agent <-> shell pipe: a DACL that admits only the
//! current user and SYSTEM, the session id for a per-session pipe name, and a check that a
//! peer process runs as the same user.

use std::ffi::c_void;
use std::io;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertSidToStringSidW,
    ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_KERNEL_OBJECT,
};
use windows::Win32::Security::{
    DACL_SECURITY_INFORMATION, GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::core::{HSTRING, PWSTR};

/// SDDL for the pipe: protected DACL (nothing inherited), full access for SYSTEM and
/// `user_sid` only. Everyone else (other users, anonymous, network) is denied.
pub fn pipe_sddl(user_sid: &str) -> String {
    format!("D:P(A;;GA;;;SY)(A;;GA;;;{user_sid})")
}

/// The Terminal Services session of this process (`None` if the query fails).
pub fn current_session_id() -> Option<u32> {
    let mut session = 0u32;
    // SAFETY: plain query into a local out-parameter.
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }
        .ok()
        .map(|()| session)
}

/// String SID (`S-1-5-21-...`) of the user this process runs as.
pub fn current_user_sid() -> io::Result<String> {
    // SAFETY: the pseudo handle needs no closing.
    token_user_sid(unsafe { GetCurrentProcess() })
}

/// String SID of the user process `pid` runs as.
pub fn process_user_sid(pid: u32) -> io::Result<String> {
    // SAFETY: the handle is closed below; failures surface as errors.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?;
        let result = token_user_sid(process);
        let _ = CloseHandle(process);
        result
    }
}

/// Whether process `pid` runs as the same user as this process.
pub fn is_same_user(pid: u32) -> io::Result<bool> {
    Ok(process_user_sid(pid)?.eq_ignore_ascii_case(&current_user_sid()?))
}

/// Pid of the server end of the pipe whose client handle is `pipe`.
pub fn pipe_server_pid(pipe: HANDLE) -> io::Result<u32> {
    let mut pid = 0u32;
    // SAFETY: `pipe` is a live pipe handle owned by the caller.
    unsafe { GetNamedPipeServerProcessId(pipe, &mut pid) }?;
    Ok(pid)
}

/// The DACL of a kernel object (e.g. a pipe) as SDDL, for diagnostics and tests.
pub fn dacl_sddl(handle: HANDLE) -> io::Result<String> {
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: both returned buffers are LocalAlloc'd and freed here.
    unsafe {
        GetSecurityInfo(
            handle,
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
        .ok()?;
        let mut text = PWSTR::null();
        let result = ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut text,
            None,
        );
        LocalFree(Some(HLOCAL(descriptor.0)));
        result?;
        let sddl = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        sddl.map_err(io::Error::other)
    }
}

fn token_user_sid(process: HANDLE) -> io::Result<String> {
    let mut token = HANDLE::default();
    // SAFETY: the token handle is closed below; the TOKEN_USER is read from a buffer that
    // is 8-byte aligned and as large as GetTokenInformation asked for; the string SID is
    // freed with LocalFree as documented.
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token)?;
        let result = (|| -> io::Result<String> {
            let mut len = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
            if len == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut buf = vec![0u64; (len as usize).div_ceil(8)];
            GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                len,
                &mut len,
            )?;
            let user = &*buf.as_ptr().cast::<TOKEN_USER>();
            let mut text = PWSTR::null();
            ConvertSidToStringSidW(user.User.Sid, &mut text)?;
            let sid = text.to_string();
            LocalFree(Some(HLOCAL(text.0.cast())));
            sid.map_err(io::Error::other)
        })();
        let _ = CloseHandle(token);
        result
    }
}

/// `SECURITY_ATTRIBUTES` for `CreateNamedPipeW`, owning its security descriptor.
pub struct PipeSecurity {
    descriptor: PSECURITY_DESCRIPTOR,
    attributes: SECURITY_ATTRIBUTES,
}

// SAFETY: the descriptor is a private LocalAlloc block only this value touches (and frees);
// nothing in it is tied to the creating thread.
unsafe impl Send for PipeSecurity {}

impl PipeSecurity {
    /// Current user + SYSTEM only ([`pipe_sddl`]).
    pub fn current_user() -> io::Result<Self> {
        Self::from_sddl(&pipe_sddl(&current_user_sid()?))
    }

    /// From an SDDL string.
    pub fn from_sddl(sddl: &str) -> io::Result<Self> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: valid NUL-terminated string; the descriptor is freed in Drop.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &HSTRING::from(sddl),
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )?;
        }
        Ok(Self {
            descriptor,
            attributes: SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor.0,
                bInheritHandle: false.into(),
            },
        })
    }

    /// Pointer to the `SECURITY_ATTRIBUTES`, valid while `self` lives.
    pub fn as_mut_ptr(&mut self) -> *mut c_void {
        (&raw mut self.attributes).cast()
    }
}

impl Drop for PipeSecurity {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe {
            LocalFree(Some(HLOCAL(self.descriptor.0)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sddl_allows_only_system_and_user() {
        assert_eq!(
            pipe_sddl("S-1-5-21-1-2-3-1001"),
            "D:P(A;;GA;;;SY)(A;;GA;;;S-1-5-21-1-2-3-1001)"
        );
    }

    #[test]
    fn current_user_has_a_sid_and_matches_itself() {
        let sid = current_user_sid().unwrap();
        assert!(sid.starts_with("S-1-"), "{sid}");
        assert!(is_same_user(std::process::id()).unwrap());
        assert!(current_session_id().is_some());
    }

    #[test]
    fn descriptor_builds_for_current_user() {
        let mut sec = PipeSecurity::current_user().unwrap();
        assert!(!sec.as_mut_ptr().is_null());
        assert!(PipeSecurity::from_sddl("not sddl").is_err());
    }
}
