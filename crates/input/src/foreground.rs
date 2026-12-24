//! Foreground-window and display queries (read-only Win32).

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor,
    MDT_EFFECTIVE_DPI, MDT_RAW_DPI, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_STYLE, GetClassNameW, GetCursorPos, GetDesktopWindow, GetForegroundWindow,
    GetShellWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, IsZoomed, WS_CAPTION, WS_THICKFRAME,
};
use windows::core::{BOOL, PWSTR};

/// Window classes of the desktop, taskbar and system UI (Start, Task View, search, Game
/// Bar overlays), which can cover a monitor but are not games.
const SHELL_CLASSES: [&str; 6] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "XamlExplorerHostIslandWindow",
    "Windows.UI.Core.CoreWindow",
];

/// Executables whose full-screen windows are not games: Explorer/system UI and browsers
/// (F11, full-screen video). Compared case-insensitively on the file name.
const NON_GAME_EXES: [&str; 12] = [
    "explorer.exe",
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "ApplicationFrameHost.exe",
    "LockApp.exe",
    "SearchHost.exe",
    "StartMenuExperienceHost.exe",
    "ShellExperienceHost.exe",
];

/// Whether the foreground window covers its whole monitor (exclusive or borderless
/// full-screen), ignoring system UI ([`SHELL_CLASSES`]), processes on the
/// [`is_non_game_exe`] denylist (browsers, Explorer), and maximised windows with a title
/// bar or resize frame. The agent uses this to pick [`crate::Mode::Game`].
///
/// This is the fallback heuristic for games outside the library (the agent first checks
/// [`foreground_exe_path`] against library install folders). It is still true for sofa's
/// own launcher (the caller checks its pid) and for other frameless full-screen apps.
pub fn foreground_is_fullscreen() -> bool {
    let _dpi = PerMonitorDpi::enter();
    // SAFETY: read-only queries on a window handle that may vanish at any time; every
    // call tolerates a stale handle by failing, which we map to `false`.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || hwnd == GetDesktopWindow() || hwnd == GetShellWindow() {
            return false;
        }
        // A just-hidden window (e.g. the launcher after Back) can stay "foreground" until
        // something else is activated; it covers nothing the user sees.
        if is_shell_class(&class_name(hwnd))
            || IsIconic(hwnd).as_bool()
            || !IsWindowVisible(hwnd).as_bool()
        {
            return false;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        if is_app_window(style, IsZoomed(hwnd).as_bool()) {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if process_exe_name(pid).is_some_and(|exe| is_non_game_exe(&exe)) {
            return false;
        }
        let mut window = RECT::default();
        if GetWindowRect(hwnd, &mut window).is_err() {
            return false;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return false;
        }
        covers(&window, &info.rcMonitor)
    }
}

/// Display scale (effective DPI / 96) of the monitor under the cursor; 1.0 if unknown.
pub(crate) fn cursor_display_scale() -> f32 {
    let _dpi = PerMonitorDpi::enter();
    // SAFETY: read-only queries with valid out-pointers.
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return 1.0;
        }
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let (mut x, mut y) = (0u32, 0u32);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_err() || x == 0 {
            return 1.0;
        }
        x as f32 / 96.0
    }
}

/// Height of the monitor under the cursor in pixels, and in inches if the screen tells.
pub(crate) fn cursor_display_height() -> Option<(i32, Option<f32>)> {
    let _dpi = PerMonitorDpi::enter();
    // SAFETY: read-only queries with valid out-pointers.
    unsafe {
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return None;
        }
        let height = info.rcMonitor.bottom - info.rcMonitor.top;
        let (mut x, mut y) = (0u32, 0u32);
        let known = GetDpiForMonitor(monitor, MDT_RAW_DPI, &mut x, &mut y).is_ok() && y > 0;
        Some((height, known.then_some(height as f32 / y as f32)))
    }
}

/// Where the cursor is.
pub(crate) fn cursor_at() -> Option<(i32, i32)> {
    let _dpi = PerMonitorDpi::enter();
    let mut pt = POINT::default();
    // SAFETY: writes one POINT.
    unsafe { GetCursorPos(&mut pt) }.ok()?;
    Some((pt.x, pt.y))
}

/// Temporarily makes the current thread per-monitor DPI aware, so window, monitor and
/// cursor coordinates are all physical pixels; restores the previous context on drop.
pub(crate) struct PerMonitorDpi(DPI_AWARENESS_CONTEXT);

impl PerMonitorDpi {
    pub(crate) fn enter() -> Self {
        // SAFETY: only changes this thread's DPI context; restored in Drop.
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for PerMonitorDpi {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: restores the context returned by the matching call above.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    // SAFETY: buffer is valid for its length; failure returns 0.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn is_shell_class(name: &str) -> bool {
    SHELL_CLASSES.contains(&name)
}

/// Whether the foreground process `exe` (file name or full path) is on the non-game
/// denylist ([`NON_GAME_EXES`]: Explorer, system UI hosts, browsers).
pub fn is_non_game_exe(exe: &str) -> bool {
    let name = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    NON_GAME_EXES.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// A maximised window with a title bar or a resize frame is an app filling the screen
/// (e.g. a frameless editor with an auto-hidden taskbar), not a full-screen game.
fn is_app_window(style: u32, zoomed: bool) -> bool {
    let captioned = style & WS_CAPTION.0 == WS_CAPTION.0;
    let resizable = style & WS_THICKFRAME.0 != 0;
    zoomed && (captioned || resizable)
}

/// Full path of the executable owning the foreground window, if there is one and it can
/// be queried (an elevated process may refuse). The agent matches it against the install
/// folders of library games to pick [`crate::Mode::Game`].
pub fn foreground_exe_path() -> Option<PathBuf> {
    // SAFETY: read-only queries; a stale handle just fails.
    let pid = unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_invalid() || !is_game_sized(hwnd) {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid
    };
    process_exe_path(pid).map(PathBuf::from)
}

/// Executables owning a visible top-level window (each once); minimised windows count only
/// with `include_minimized`. The agent uses it to see when a just-launched game has put up
/// a window, and when a running game's windows are all gone (it exited).
pub fn visible_window_exe_paths(include_minimized: bool) -> Vec<PathBuf> {
    let mut pids: Vec<u32> = Vec::new();
    for (_, pid) in visible_windows(include_minimized) {
        if !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    pids.into_iter()
        .filter_map(process_exe_path)
        .map(PathBuf::from)
        .collect()
}

/// The topmost game-sized window whose executable `matches` (e.g. lies in a library game's
/// folder), else a minimised one: an exclusive full-screen game minimises when the launcher
/// takes the front. The agent brings it in front of the launcher.
pub fn top_window_where(matches: impl Fn(&Path) -> bool) -> Option<HWND> {
    let mut checked: Vec<(u32, bool)> = Vec::new();
    let (minimized, shown): (Vec<_>, Vec<_>) = visible_windows(true)
        .into_iter()
        // SAFETY: read-only query; a stale handle just fails.
        .partition(|&(hwnd, _)| unsafe { IsIconic(hwnd) }.as_bool());
    for (hwnd, pid) in shown.into_iter().chain(minimized) {
        let hit = match checked.iter().find(|(p, _)| *p == pid) {
            Some(&(_, hit)) => hit,
            None => {
                let hit = process_exe_path(pid).is_some_and(|exe| matches(Path::new(&exe)));
                checked.push((pid, hit));
                hit
            }
        };
        if hit {
            return Some(hwnd);
        }
    }
    None
}

/// Visible game-sized top-level windows (minimised ones with `include_minimized`) with
/// their process ids, in z-order, top first.
fn visible_windows(include_minimized: bool) -> Vec<(HWND, u32)> {
    struct Ctx {
        windows: Vec<(HWND, u32)>,
        include_minimized: bool,
    }
    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam is the &mut Ctx passed below, alive for the whole EnumWindows.
        let ctx = unsafe { &mut *(lparam.0 as *mut Ctx) };
        // SAFETY: read-only queries on a handle EnumWindows just gave us.
        unsafe {
            let minimized = IsIconic(hwnd).as_bool();
            if IsWindowVisible(hwnd).as_bool()
                && (ctx.include_minimized || !minimized)
                && (minimized || is_game_sized(hwnd))
            {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid != 0 {
                    ctx.windows.push((hwnd, pid));
                }
            }
        }
        true.into()
    }
    let mut ctx = Ctx {
        windows: Vec::new(),
        include_minimized,
    };
    // SAFETY: the callback only touches `ctx` through lparam, which outlives the call.
    let _ = unsafe { EnumWindows(Some(collect), LPARAM(&mut ctx as *mut _ as isize)) };
    ctx.windows
}

/// Smallest window that can be a game's: installers and update dialogs that live in a
/// game's folder (e.g. BattlEye's) are smaller, and must keep the controller mouse.
const MIN_GAME_SIZE: (i32, i32) = (640, 480);

/// Whether `hwnd` could be a game window rather than a dialog from the game's folder.
fn is_game_sized(hwnd: HWND) -> bool {
    let mut rect = RECT::default();
    // SAFETY: read-only query; a stale handle just fails.
    let ok = unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok();
    ok && class_name(hwnd) != "#32770" && big_enough(&rect)
}

fn big_enough(r: &RECT) -> bool {
    r.right - r.left >= MIN_GAME_SIZE.0 && r.bottom - r.top >= MIN_GAME_SIZE.1
}

/// File name of process `pid`'s executable, if it can be queried.
fn process_exe_name(pid: u32) -> Option<String> {
    let path = process_exe_path(pid)?;
    path.rsplit('\\').next().map(str::to_owned)
}

/// Full Win32 path of process `pid`'s executable, if it can be queried.
fn process_exe_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: limited query access only; the handle is closed before returning and the
    // buffer is valid for the length passed.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Whether `window` covers all of `monitor`.
fn covers(window: &RECT, monitor: &RECT) -> bool {
    monitor.right > monitor.left
        && monitor.bottom > monitor.top
        && window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn dialogs_are_not_game_sized() {
        assert!(!big_enough(&rect(0, 0, 500, 380)), "installer dialog");
        assert!(
            big_enough(&rect(100, 100, 740, 580)),
            "640x480 windowed game"
        );
        assert!(big_enough(&rect(0, 0, 3840, 2160)));
    }

    #[test]
    fn covers_exact_and_larger() {
        let mon = rect(0, 0, 3840, 2160);
        assert!(covers(&rect(0, 0, 3840, 2160), &mon));
        assert!(covers(&rect(-8, -8, 3848, 2168), &mon));
    }

    #[test]
    fn does_not_cover_partial_or_other_monitor() {
        let mon = rect(1920, 0, 3840, 1080);
        assert!(!covers(&rect(1920, 0, 3840, 1040), &mon), "taskbar visible");
        assert!(!covers(&rect(0, 0, 1920, 1080), &mon));
        assert!(
            !covers(&rect(0, 0, 0, 0), &rect(0, 0, 0, 0)),
            "empty monitor"
        );
    }

    #[test]
    fn shell_classes() {
        assert!(is_shell_class("Progman"));
        assert!(is_shell_class("WorkerW"));
        assert!(is_shell_class("Shell_TrayWnd"));
        assert!(!is_shell_class("UnrealWindow"));
        assert!(
            is_shell_class("XamlExplorerHostIslandWindow"),
            "Task View / Start"
        );
        assert!(
            is_shell_class("Windows.UI.Core.CoreWindow"),
            "Start, search, Game Bar"
        );
    }

    #[test]
    fn non_game_exes() {
        assert!(is_non_game_exe("chrome.exe"));
        assert!(is_non_game_exe("MSEDGE.EXE"));
        assert!(is_non_game_exe(
            r"C:\Program Files\Mozilla Firefox\firefox.exe"
        ));
        assert!(is_non_game_exe("C:/Windows/explorer.exe"));
        assert!(is_non_game_exe("applicationframehost.exe"));
        assert!(is_non_game_exe("StartMenuExperienceHost.exe"));
        assert!(!is_non_game_exe("eldenring.exe"));
        assert!(!is_non_game_exe(r"C:\Games\chrome.exe.bak"));
        assert!(!is_non_game_exe(""));
    }

    #[test]
    fn maximised_framed_windows_are_apps() {
        let popup = 0x8000_0000u32; // WS_POPUP: typical borderless game
        assert!(!is_app_window(popup, false));
        assert!(
            !is_app_window(popup, true),
            "maximised popup can still be a game"
        );
        assert!(is_app_window(WS_CAPTION.0, true));
        assert!(
            is_app_window(popup | WS_THICKFRAME.0, true),
            "frameless but resizable"
        );
        assert!(
            !is_app_window(WS_CAPTION.0 | WS_THICKFRAME.0, false),
            "not maximised"
        );
    }

    #[test]
    fn own_process_name_is_queryable() {
        let name = process_exe_name(std::process::id()).unwrap();
        assert!(name.to_ascii_lowercase().ends_with(".exe"), "{name}");
        assert_eq!(process_exe_name(0), None);
    }

    #[test]
    fn own_process_path_is_absolute() {
        let path = PathBuf::from(process_exe_path(std::process::id()).unwrap());
        assert!(path.is_absolute(), "{}", path.display());
        assert_eq!(process_exe_path(0), None);
    }

    #[test]
    fn queries_do_not_panic() {
        // Read-only; result depends on the machine running the tests.
        let _ = foreground_is_fullscreen();
        let _ = foreground_exe_path();
        let s = cursor_display_scale();
        assert!(s > 0.0);
    }
}
