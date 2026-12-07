//! Bring the launcher to the foreground from the background.
//!
//! The shell is shown on Guide while a game (or anything else) is in front. Windows'
//! foreground lock blocks a background process's `SetForegroundWindow`, so the window
//! would appear behind the game or without focus, and the agent would keep the pad in Game
//! mode. The agent calls `AllowSetForegroundWindow` for us first, but it is often not
//! allowed to grant that itself, so as a fallback this attaches our UI thread's input
//! queue to the foreground thread for the duration of the call (the classic way around
//! the lock), then detaches again.

//!
//! Hiding is the mirror problem: `ShowWindow(SW_HIDE)` activates nothing else, so the hidden
//! launcher stays the "foreground" window and the agent keeps the pad out of Desktop mode.
//! [`restore_previous`] hands the foreground back to the window that was in front before
//! the launcher was shown (or the desktop).

use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, SendInput};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetShellWindow, GetWindowThreadProcessId,
    HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, SW_RESTORE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, ShowWindow,
};

/// The window that was in front when the launcher took the foreground (0 = none).
static PREVIOUS: AtomicIsize = AtomicIsize::new(0);

fn to_raw(hwnd: HWND) -> isize {
    hwnd.0 as isize
}

fn from_raw(raw: isize) -> HWND {
    HWND(raw as *mut std::ffi::c_void)
}

/// Which window to give the foreground back to: the remembered one if it is still a live,
/// visible window that is not ours (a full-screen game minimises when it loses the
/// foreground, so minimised counts), otherwise the desktop.
fn pick_restore_target(
    previous: isize,
    own: isize,
    usable: impl Fn(isize) -> bool,
    desktop: isize,
) -> isize {
    if previous != 0 && previous != own && usable(previous) {
        previous
    } else {
        desktop
    }
}

/// A controller press is no input to Windows, so after Guide this process has no right to
/// take the foreground from a game. An empty mouse input (no move, no button) makes it the
/// process with the last input, which lifts the foreground lock; games see nothing.
fn claim_input() {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        ..Default::default()
    };
    // SAFETY: one fully initialised INPUT, its size passed along.
    unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
}

/// Remember the window in front (the game), for [`restore_previous`]. Call before showing
/// `own`: Tauri's own focus call may already take the foreground, and [`force_foreground`]
/// would then find only the launcher in front (closing the menu then focused the desktop).
pub fn remember_foreground(own: HWND) {
    // SAFETY: plain query.
    let front = unsafe { GetForegroundWindow() };
    if !front.is_invalid() && front != own {
        PREVIOUS.store(to_raw(front), Ordering::SeqCst);
    }
}

/// Give the foreground back when the launcher is hidden by the user (Back / close). Call
/// before hiding: once hidden, this process may no longer hand the foreground on, and the
/// taskbar ends up in front of a full-screen game.
/// Not used when the agent hides the launcher to start a game: the game should get it.
pub fn restore_previous(own: HWND) {
    set_topmost(own, false);
    let previous = PREVIOUS.swap(0, Ordering::SeqCst);
    // SAFETY: plain Win32 queries/calls on handles that may be stale (they then fail).
    unsafe {
        let target = pick_restore_target(
            previous,
            to_raw(own),
            |raw| {
                let h = from_raw(raw);
                IsWindow(Some(h)).as_bool() && IsWindowVisible(h).as_bool()
            },
            to_raw(GetShellWindow()),
        );
        if target != 0 {
            let h = from_raw(target);
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            claim_input();
            let _ = SetForegroundWindow(h);
        }
    }
}

/// Keep `own` above every normal window, or stop that.
pub fn set_topmost(own: HWND, on: bool) {
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: plain call on a handle that may be stale (it then fails).
    let _ = unsafe {
        SetWindowPos(
            own,
            Some(after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

/// Show `own` directly below the foreground window, without activating it: the launcher as
/// the backdrop of a running game. Does nothing while `own` is itself in front.
pub fn place_behind_foreground(own: HWND) {
    // SAFETY: plain Win32 calls on handles that may be stale (they then fail).
    unsafe {
        let front = GetForegroundWindow();
        if front.is_invalid() || front == own {
            return;
        }
        let _ = SetWindowPos(
            own,
            Some(front),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
}

/// Make `hwnd` (a window of this thread) the foreground window. Returns whether it is.
/// Call on the thread that owns `hwnd` (Tauri's main thread), after [`remember_foreground`]:
/// by now a full-screen game may have minimised, with the desktop in front.
pub fn force_foreground(hwnd: HWND) -> bool {
    // SAFETY: plain Win32 calls on window handles that may be stale (calls then fail);
    // the input attachment is always undone before returning.
    unsafe {
        claim_input();
        if SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd {
            return true;
        }
        let foreground = GetForegroundWindow();
        let fg_thread = GetWindowThreadProcessId(foreground, None);
        let our_thread = GetCurrentThreadId();
        let attached = fg_thread != 0
            && fg_thread != our_thread
            && AttachThreadInput(our_thread, fg_thread, true).as_bool();
        let _ = SetForegroundWindow(hwnd);
        let _ = BringWindowToTop(hwnd);
        if attached {
            let _ = AttachThreadInput(our_thread, fg_thread, false);
        }
        GetForegroundWindow() == hwnd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_previous_window_when_usable() {
        assert_eq!(pick_restore_target(42, 7, |_| true, 1), 42);
    }

    #[test]
    fn falls_back_to_desktop() {
        assert_eq!(
            pick_restore_target(0, 7, |_| true, 1),
            1,
            "nothing remembered"
        );
        assert_eq!(
            pick_restore_target(42, 7, |_| false, 1),
            1,
            "window gone/hidden"
        );
        assert_eq!(pick_restore_target(7, 7, |_| true, 1), 1, "never ourselves");
    }
}
