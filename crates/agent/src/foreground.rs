//! Foreground-window helpers: who is in front (input mode) and Stripped-mode Guide
//! (minimise whatever window, usually a game, is in front).

use std::collections::HashMap;

use windows::Win32::Foundation::POINT;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, EnumWindows, FindWindowExW, GWL_EXSTYLE,
    GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetShellWindow, GetWindowLongW,
    GetWindowRect, GetWindowThreadProcessId, IsGUIThread, IsHungAppWindow, IsIconic,
    IsWindowVisible, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOWMINNOACTIVE, SW_SHOWNA,
    SetForegroundWindow, ShowWindow, ShowWindowAsync, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN, SetCursorPos,
};
use windows::core::{BOOL, PCWSTR, w};

/// Window classes of the desktop and taskbar, which must never be minimised.
const SHELL_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
];

/// Whether `class` belongs to the Windows desktop/taskbar.
pub fn is_shell_class(class: &str) -> bool {
    SHELL_CLASSES.contains(&class)
}

/// Minimise the foreground window unless it is the desktop, the taskbar, or owned by one of
/// `skip_pids` (the agent itself, the sofa shell). Returns whether a window was minimised.
///
/// Uses `ShowWindowAsync` so a hung game cannot block the agent.
pub fn minimize_foreground(skip_pids: &[u32]) -> bool {
    // SAFETY: plain Win32 queries on window handles; no pointers kept.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || hwnd == GetShellWindow() || hwnd == GetDesktopWindow() {
            return false;
        }
        let class = class_name(hwnd);
        if is_shell_class(&class) {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if skip_pids.contains(&pid) {
            return false;
        }
        tracing::info!(pid, class, "minimising foreground window");
        ShowWindowAsync(hwnd, SW_MINIMIZE).as_bool()
    }
}

/// Let process `pid` ([`ASFW_ANY`] = any process) take the foreground with its next
/// `SetForegroundWindow`. Only works while this process may set the foreground itself,
/// which a background agent often may not; the shell's own focus code is the fallback.
pub fn allow_set_foreground(pid: u32) {
    // SAFETY: plain Win32 call.
    if let Err(e) = unsafe { AllowSetForegroundWindow(pid) } {
        tracing::debug!(pid, "AllowSetForegroundWindow: {e}");
    }
}

/// The pid to pass to [`allow_set_foreground`] before showing the shell: the connected
/// shell (it receives the Show), else the one we started, else any process.
pub fn shell_grant(connected: Option<u32>, own: Option<u32>) -> u32 {
    connected.or(own).unwrap_or(ASFW_ANY)
}

/// Whether the foreground pid `fg` is the sofa shell: the one this agent started (`own`)
/// or the one connected over the pipe (`connected`, e.g. a dev shell).
pub fn is_shell_pid(fg: Option<u32>, own: Option<u32>, connected: Option<u32>) -> bool {
    fg.is_some_and(|fg| own == Some(fg) || connected == Some(fg))
}

/// Process id owning the foreground window, if there is one.
pub fn foreground_pid() -> Option<u32> {
    // SAFETY: plain Win32 queries; no pointers kept.
    unsafe {
        let hwnd = GetForegroundWindow();
        // A window that was just hidden or minimised can stay "foreground" until something
        // else is activated; it is not what the user is looking at.
        if hwnd.is_invalid() || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        (pid != 0).then_some(pid)
    }
}

/// Hide or show the taskbar on every monitor. While the launcher waits behind a game's own
/// launcher window, Windows would otherwise draw the taskbar over it. Showing only touches
/// taskbars that are hidden, so an auto-hide taskbar is left alone; the agent also calls
/// it at start and exit in case a previous run died with the taskbar hidden.
pub fn set_taskbar_hidden(hidden: bool) {
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut prev: Option<HWND> = None;
        // SAFETY: plain Win32 calls on handles FindWindowExW just returned.
        unsafe {
            while let Ok(hwnd) = FindWindowExW(None, prev, class, PCWSTR::null()) {
                if IsWindowVisible(hwnd).as_bool() == hidden {
                    let _ = ShowWindow(hwnd, if hidden { SW_HIDE } else { SW_SHOWNA });
                }
                prev = Some(hwnd);
            }
        }
    }
}

/// A normal window lying above the launcher (`shell_pids`) and overlapping it, e.g. a
/// game's installer or launcher that Windows did not let take the foreground. Skips
/// `skip_pids` (the agent's own on-screen keyboard), tool/overlay windows and the taskbar.
pub fn window_over_shell(shell_pids: &[u32], skip_pids: &[u32]) -> Option<HWND> {
    // SAFETY: read-only queries on handles that may go stale (they then fail).
    unsafe {
        // Candidates are the windows before the launcher's.
        let mut above = Vec::new();
        for hwnd in top_level_windows() {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                continue;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                continue;
            }
            if shell_pids.contains(&pid) {
                return above
                    .into_iter()
                    .find(|(_, r)| overlaps(r, &rect))
                    .map(|(h, _)| h);
            }
            if pid != 0
                && !skip_pids.contains(&pid)
                && !is_overlay(hwnd)
                && !is_shell_class(&class_name(hwnd))
                && rect.right > rect.left
                && rect.bottom > rect.top
            {
                above.push((hwnd, rect));
            }
        }
        None
    }
}

/// Smallest window [`app_windows`] counts: a store's dialogs are larger, its notifications
/// (a game finished downloading) smaller.
const MIN_APP_SIZE: (i32, i32) = (300, 150);

/// Visible, not minimised windows of the programs whose full path `matches`, top first, as
/// plain numbers. Dialogs count; menus, tooltips and notifications do not.
pub fn app_windows(matches: impl Fn(&str) -> bool) -> Vec<isize> {
    let mut checked: HashMap<u32, bool> = HashMap::new();
    top_level_windows()
        .into_iter()
        .filter(|&hwnd| {
            let mut pid = 0u32;
            let mut rect = RECT::default();
            // SAFETY: read-only queries on a handle that may go stale (they then fail).
            let shown = unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                IsWindowVisible(hwnd).as_bool()
                    && !IsIconic(hwnd).as_bool()
                    && !is_overlay(hwnd)
                    && GetWindowRect(hwnd, &mut rect).is_ok()
            };
            shown
                && rect.right - rect.left >= MIN_APP_SIZE.0
                && rect.bottom - rect.top >= MIN_APP_SIZE.1
                && *checked.entry(pid).or_insert_with(|| {
                    sofa_input::process_exe_path(pid).is_some_and(|e| matches(&e))
                })
        })
        .map(|hwnd| hwnd.0 as isize)
        .collect()
}

/// Every top-level window in z-order, top first.
fn top_level_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the &mut Vec<HWND> passed below, alive for the whole EnumWindows.
        unsafe { &mut *(lparam.0 as *mut Vec<HWND>) }.push(hwnd);
        true.into()
    }
    let mut windows: Vec<HWND> = Vec::new();
    // SAFETY: the callback only touches `windows` through lparam, which outlives the call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut windows as *mut _ as isize)) };
    windows
}

/// A tool or overlay window (menu, tooltip, notification), not an app's own.
fn is_overlay(hwnd: HWND) -> bool {
    // SAFETY: read-only query; a stale handle just fails.
    let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0 | WS_EX_TRANSPARENT.0) != 0
}

fn overlaps(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

/// Give `hwnd` the foreground (restoring it first if minimised: a full-screen game
/// minimises when it loses the foreground), attaching to the current foreground thread's
/// input queue to get past the foreground lock (the agent is a background process).
/// Returns whether it is in front now.
pub fn activate(hwnd: HWND) -> bool {
    // SAFETY: plain Win32 calls on a handle that may be stale (they then fail); the input
    // attachment is always undone before returning.
    unsafe {
        // AttachThreadInput needs this thread to have a message queue.
        let _ = IsGUIThread(true);
        // Restoring waits for the window's own thread: never for a game that hangs.
        if IsIconic(hwnd).as_bool() && !IsHungAppWindow(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let fg_thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let ours = GetCurrentThreadId();
        let attached = fg_thread != 0
            && fg_thread != ours
            && AttachThreadInput(ours, fg_thread, true).as_bool();
        let _ = SetForegroundWindow(hwnd);
        let _ = BringWindowToTop(hwnd);
        if attached {
            let _ = AttachThreadInput(ours, fg_thread, false);
        }
        GetForegroundWindow() == hwnd
    }
}

/// Minimise a window from [`app_windows`], without waiting for it.
pub fn minimize(window: isize) {
    // SAFETY: plain call on a handle that may be stale (it then fails).
    let _ = unsafe { ShowWindowAsync(HWND(window as *mut _), SW_SHOWMINNOACTIVE) };
}

/// [`activate`] for a window from [`app_windows`].
pub fn activate_raw(window: isize) -> bool {
    activate(HWND(window as *mut std::ffi::c_void))
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: buffer is valid for its length.
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..usize::try_from(len).unwrap_or(0)])
}

/// The window in front, as a plain number (0: none).
pub fn foreground_window() -> isize {
    // SAFETY: plain query.
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize }
}

/// Move the mouse pointer to the bottom-right corner of the primary screen, out of sight.
pub fn park_cursor() {
    let (width, height) = primary_size();
    move_cursor(width - 1, height - 1);
}

/// Bring a parked pointer back to the middle of the screen. One the user has moved stays.
pub fn unpark_cursor() {
    let (width, height) = primary_size();
    let mut at = POINT::default();
    // SAFETY: writes one POINT.
    if unsafe { GetCursorPos(&mut at) }.is_ok() && (at.x, at.y) == (width - 1, height - 1) {
        move_cursor(width / 2, height / 2);
    }
}

fn primary_size() -> (i32, i32) {
    // SAFETY: plain queries.
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

fn move_cursor(x: i32, y: i32) {
    // SAFETY: plain call without pointers.
    if let Err(e) = unsafe { SetCursorPos(x, y) } {
        tracing::debug!("moving the cursor: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_and_taskbar_are_shell() {
        assert!(is_shell_class("Progman"));
        assert!(is_shell_class("Shell_TrayWnd"));
        assert!(!is_shell_class("UnityWndClass"));
    }

    #[test]
    fn shell_pid_matches_own_or_connected() {
        assert!(is_shell_pid(Some(10), Some(10), None));
        assert!(is_shell_pid(Some(20), Some(10), Some(20)), "dev shell");
        assert!(!is_shell_pid(Some(30), Some(10), Some(20)));
        assert!(!is_shell_pid(None, None, None));
        assert!(!is_shell_pid(None, Some(10), Some(20)));
    }

    #[test]
    fn overlap() {
        let r = |l, t, rt, b| RECT {
            left: l,
            top: t,
            right: rt,
            bottom: b,
        };
        assert!(overlaps(&r(0, 0, 10, 10), &r(5, 5, 20, 20)));
        assert!(
            !overlaps(&r(0, 0, 10, 10), &r(10, 0, 20, 10)),
            "touching edges"
        );
        assert!(
            !overlaps(&r(0, 0, 1920, 1080), &r(1920, 0, 3840, 1080)),
            "other monitor"
        );
    }

    #[test]
    fn grant_prefers_connected_shell() {
        assert_eq!(shell_grant(Some(20), Some(10)), 20);
        assert_eq!(shell_grant(None, Some(10)), 10);
        assert_eq!(shell_grant(None, None), ASFW_ANY);
    }
}
