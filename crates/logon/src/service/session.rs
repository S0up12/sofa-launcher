//! Session queries (thin WTS layer), used by the service and by the helper.

use windows::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTS_PROCESS_INFOW, WTS_SESSIONSTATE_LOCK, WTS_SESSIONSTATE_UNLOCK,
    WTSEnumerateProcessesW, WTSFreeMemory, WTSGetActiveConsoleSessionId, WTSINFOEXW,
    WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows::core::PWSTR;

use super::supervisor::{Console, SessionInfo};

/// Query the active console session: id, plus user / lock state (`None` if WTS failed).
pub fn query_console() -> Console {
    // SAFETY: no preconditions.
    let id = unsafe { WTSGetActiveConsoleSessionId() };
    if id == u32::MAX {
        return Console {
            session: None,
            info: None,
        };
    }
    Console {
        session: Some(id),
        info: query_session(id),
    }
}

/// Session id of this process.
pub fn own_session() -> Option<u32> {
    let mut id = 0u32;
    // SAFETY: valid out pointer.
    unsafe { ProcessIdToSessionId(std::process::id(), &mut id) }.ok()?;
    Some(id)
}

/// `true` only if WTS positively reports `info` as the lock screen (user signed in, session
/// locked) or the logon screen (no user signed in). Unknown or unlocked means "do not type".
pub fn is_secure_screen(info: Option<SessionInfo>) -> bool {
    matches!(
        info,
        Some(SessionInfo {
            user_signed_in: false,
            ..
        }) | Some(SessionInfo {
            user_signed_in: true,
            locked: Some(true),
        })
    )
}

/// User and lock state of `session` from `WTSSessionInfoEx`; `None` if the query failed.
pub fn query_session(session: u32) -> Option<SessionInfo> {
    let mut buf = PWSTR::null();
    let mut bytes = 0u32;
    // SAFETY: out pointers are valid; on success `buf` is freed with WTSFreeMemory below.
    unsafe { WTSQuerySessionInformationW(None, session, WTSSessionInfoEx, &mut buf, &mut bytes) }
        .ok()?;
    if buf.is_null() {
        return None;
    }
    let result = if (bytes as usize) >= size_of::<WTSINFOEXW>() {
        // SAFETY: the API returned at least a WTSINFOEXW; level 1 is the only defined level.
        let info = unsafe { &*(buf.0 as *const WTSINFOEXW) };
        if info.Level == 1 {
            // SAFETY: Level == 1 selects the WTSInfoExLevel1 union member.
            let l1 = unsafe { info.Data.WTSInfoExLevel1 };
            let user_signed_in = l1.UserName[0] != 0;
            // Documented quirk: values are swapped on Windows 7 / 2008 R2 only (not supported).
            let locked = match l1.SessionFlags as u32 {
                WTS_SESSIONSTATE_LOCK => Some(true),
                WTS_SESSIONSTATE_UNLOCK => Some(false),
                _ => None,
            };
            Some(SessionInfo {
                user_signed_in,
                locked,
            })
        } else {
            None
        }
    } else {
        None
    };
    // SAFETY: `buf` was allocated by WTSQuerySessionInformationW.
    unsafe { WTSFreeMemory(buf.0.cast()) };
    result
}

/// Whether a process named `exe` (case-insensitive) runs in `session`; `None` if the
/// enumeration failed. Name-based on purpose: a fake process can only make the caller skip
/// an action, never trigger one.
pub fn process_in_session(session: u32, exe: &str) -> Option<bool> {
    let mut list: *mut WTS_PROCESS_INFOW = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: out pointers are valid; on success `list` is freed with WTSFreeMemory below.
    unsafe { WTSEnumerateProcessesW(None, 0, 1, &mut list, &mut count) }.ok()?;
    if list.is_null() {
        return None;
    }
    // SAFETY: the API returned `count` entries at `list`.
    let entries = unsafe { std::slice::from_raw_parts(list, count as usize) };
    let found = entries.iter().any(|p| {
        p.SessionId == session
            && !p.pProcessName.is_null()
            // SAFETY: NUL-terminated name inside the API's buffer.
            && unsafe { p.pProcessName.to_string() }.is_ok_and(|n| n.eq_ignore_ascii_case(exe))
    });
    // SAFETY: allocated by WTSEnumerateProcessesW.
    unsafe { WTSFreeMemory(list.cast()) };
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(user: bool, locked: Option<bool>) -> Option<SessionInfo> {
        Some(SessionInfo {
            user_signed_in: user,
            locked,
        })
    }

    #[test]
    fn secure_screen_requires_positive_wts_answer() {
        assert!(is_secure_screen(info(false, None)), "logon screen");
        assert!(is_secure_screen(info(false, Some(false))), "logon screen");
        assert!(is_secure_screen(info(true, Some(true))), "lock screen");
        assert!(
            !is_secure_screen(info(true, Some(false))),
            "unlocked (UAC!)"
        );
        assert!(!is_secure_screen(info(true, None)), "flag unknown");
        assert!(!is_secure_screen(None), "query failed");
    }

    #[test]
    fn finds_own_process_in_own_session() {
        let id = own_session().unwrap();
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_string_lossy().to_uppercase();
        assert_eq!(process_in_session(id, &name), Some(true));
        assert_eq!(
            process_in_session(id, "no-such-process-sofa.exe"),
            Some(false)
        );
    }

    #[test]
    fn own_session_query_works() {
        let id = own_session().unwrap();
        // An interactive test run is unlocked: never a "secure screen".
        if id != 0
            && let Some(i) = query_session(id)
            && i.locked == Some(false)
        {
            assert!(!is_secure_screen(Some(i)));
        }
    }
}
