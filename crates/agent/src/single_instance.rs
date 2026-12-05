//! One agent per user session, enforced with a named mutex. A second start with `--open`
//! (a shortcut, through the shell) asks the running agent to open the launcher through a
//! named event.

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
    WaitForSingleObject,
};
use windows::core::HSTRING;

/// Mutex name for the agent (per session, hence `Local\`).
pub const MUTEX_NAME: &str = r"Local\sofa-agent";
/// Set by a second start to have the running agent open the launcher (same session).
#[cfg(not(test))]
const OPEN_EVENT: &str = r"Local\sofa-agent-open";
/// Tests must not reach a running agent (it would open the launcher).
#[cfg(test)]
const OPEN_EVENT: &str = r"Local\sofa-agent-open-test";

/// Ask the running agent to open the launcher; false when none listens.
pub fn signal_open() -> bool {
    // SAFETY: plain Win32 calls on a handle opened and closed here.
    unsafe {
        let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(OPEN_EVENT)) else {
            return false;
        };
        let set = SetEvent(event).is_ok();
        let _ = CloseHandle(event);
        set
    }
}

/// Call `on_open` on a thread each time [`signal_open`] is called, for the agent's life.
pub fn listen_open(on_open: impl Fn() + Send + 'static) -> windows::core::Result<()> {
    // SAFETY: plain Win32 call; auto-reset event, never closed (lives as long as the agent).
    let event = unsafe { CreateEventW(None, false, false, &HSTRING::from(OPEN_EVENT))? };
    // HANDLE is not Send; the raw value is (the handle stays open).
    let raw = event.0 as usize;
    std::thread::Builder::new()
        .name("sofa-open".into())
        .spawn(move || {
            // SAFETY: `raw` is the event created above, valid for the process's life.
            while unsafe { WaitForSingleObject(HANDLE(raw as *mut _), INFINITE) } == WAIT_OBJECT_0 {
                on_open();
            }
        })
        .map_err(|e| windows::core::Error::new(windows::core::HRESULT(-1), e.to_string()))?;
    Ok(())
}

/// Held for the life of the process; releases the mutex on drop.
#[derive(Debug)]
pub struct InstanceGuard(HANDLE);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateMutexW and is closed exactly once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Claim [`MUTEX_NAME`]. `Ok(None)` means another agent already runs in this session.
pub fn acquire() -> windows::core::Result<Option<InstanceGuard>> {
    acquire_named(MUTEX_NAME)
}

/// Claim the named mutex `name`; `Ok(None)` if it already exists.
pub fn acquire_named(name: &str) -> windows::core::Result<Option<InstanceGuard>> {
    // SAFETY: plain Win32 call; the name is a valid null-terminated HSTRING.
    unsafe {
        let handle = CreateMutexW(None, false, &HSTRING::from(name))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return Ok(None);
        }
        Ok(Some(InstanceGuard(handle)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_acquire_fails_until_first_is_dropped() {
        let name = format!(
            r"Local\sofa-test-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        );
        let first = acquire_named(&name).unwrap();
        assert!(first.is_some());
        assert!(acquire_named(&name).unwrap().is_none());
        drop(first);
        assert!(acquire_named(&name).unwrap().is_some());
    }

    #[test]
    fn open_signal_reaches_the_listener() {
        let (tx, rx) = std::sync::mpsc::channel();
        listen_open(move || {
            let _ = tx.send(());
        })
        .unwrap();
        assert!(signal_open());
        assert!(rx.recv_timeout(std::time::Duration::from_secs(2)).is_ok());
    }
}
