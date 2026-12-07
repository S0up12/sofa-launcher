//! A plain dark screen over the desktop while the launcher starts again after a game (it was
//! closed to free its memory). It can wait, hidden, for the game's window to go: Windows
//! reports that at once, long before the game session counts as over. It fades out once the
//! launcher says it is drawn.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAK, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, UpdateWindow};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EVENT_OBJECT_DESTROY,
    EVENT_OBJECT_HIDE, GetSystemMetrics, GetWindowThreadProcessId, HWND_TOPMOST, IsIconic,
    LWA_ALPHA, MSG, MsgWaitForMultipleObjects, OBJID_WINDOW, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, WINEVENT_OUTOFCONTEXT, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("sofa-cover");
/// The launcher's background (#0b0d12) as 0x00BBGGRR.
const COLOR: COLORREF = COLORREF(0x0012_0D0B);
/// A launcher that never reports must not leave the screen dark.
const LIMIT: Duration = Duration::from_secs(4);
const FADE: Duration = Duration::from_millis(300);
const FRAME_MS: u32 = 10;
/// While hidden only a window event or this wakes the thread.
const IDLE_MS: u32 = 100;

#[derive(Debug, Default)]
struct Flags {
    lift: AtomicBool,
    up: AtomicBool,
}

/// The cover while it waits or is up; dropping it fades it out.
#[derive(Debug)]
pub struct Cover(Arc<Flags>);

impl Cover {
    /// Cover the screen now.
    pub fn show() -> Self {
        Self::spawn(None, false)
    }

    /// Cover the screen as soon as the window `game` (an `HWND`) is hidden or destroyed.
    pub fn watch(game: isize) -> Self {
        Self::spawn(Some(game), false)
    }

    /// Cover the screen as soon as `game` is minimised or gone, checked often: only for the
    /// moment the Guide menu takes to come up.
    pub fn watch_minimize(game: isize) -> Self {
        Self::spawn(Some(game), true)
    }

    /// It is on screen (false once it starts to fade).
    pub fn is_up(&self) -> bool {
        self.0.up.load(Ordering::Relaxed)
    }

    fn spawn(game: Option<isize>, minimize: bool) -> Self {
        let flags = Arc::new(Flags::default());
        flags.up.store(game.is_none(), Ordering::Relaxed);
        let theirs = flags.clone();
        std::thread::spawn(move || {
            if let Err(e) = run(game, minimize, &theirs) {
                tracing::warn!("cover screen: {e}");
            }
        });
        Self(flags)
    }
}

impl Drop for Cover {
    fn drop(&mut self) {
        self.0.lift.store(true, Ordering::Relaxed);
    }
}

thread_local! {
    /// The window this cover thread waits for, and whether it went.
    static WATCHED: Cell<isize> = const { Cell::new(0) };
    static GONE: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "system" fn gone(
    _: HWINEVENTHOOK,
    _: u32,
    hwnd: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object == OBJID_WINDOW.0 && hwnd.0 as isize == WATCHED.get() {
        GONE.set(true);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: the arguments Windows passed, handed on.
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

/// Handle what arrived (window events come as messages), after at most `wait_ms`.
fn pump(wait_ms: u32) {
    // SAFETY: no handles to wait on; one MSG written and dispatched on this thread.
    unsafe {
        MsgWaitForMultipleObjects(None, false, wait_ms, QS_ALLINPUT);
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&msg);
        }
    }
}

/// Wait hidden until the window `game` goes (or, with `minimize`, is minimised). False: lifted first, or it cannot be watched.
fn wait_for(game: isize, minimize: bool, flags: &Flags) -> bool {
    WATCHED.set(game);
    // SAFETY: an out-of-context hook on the window's process, removed on this thread below;
    // the callback only touches this thread's cells.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(HWND(game as *mut _), Some(&mut pid));
        // Process 0 would watch every window.
        if pid == 0 {
            return false;
        }
        let hook = SetWinEventHook(
            EVENT_OBJECT_DESTROY,
            EVENT_OBJECT_HIDE,
            None,
            Some(gone),
            pid,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        if hook.is_invalid() {
            tracing::warn!("cannot watch the game's window");
            return false;
        }
        while !GONE.get() && !flags.lift.load(Ordering::Relaxed) {
            if minimize && IsIconic(HWND(game as *mut _)).as_bool() {
                GONE.set(true);
                break;
            }
            pump(if minimize { FRAME_MS } else { IDLE_MS });
        }
        let _ = UnhookWinEvent(hook);
    }
    GONE.get() && !flags.lift.load(Ordering::Relaxed)
}

/// Set a boolean DWM attribute of our own window.
fn set_dwm(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, on: bool) {
    let value = windows::core::BOOL::from(on);
    // SAFETY: a live window and a BOOL of the size passed.
    let result = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute,
            (&raw const value).cast(),
            size_of_val(&value) as u32,
        )
    };
    if let Err(e) = result {
        tracing::warn!("cover screen attribute {}: {e}", attribute.0);
    }
}

/// Show `hwnd` at the top of the top-most windows, without focus.
fn raise(hwnd: HWND) {
    // SAFETY: plain call on a window of this thread.
    let result = unsafe {
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        )
    };
    if let Err(e) = result {
        tracing::warn!("showing the cover screen: {e}");
    }
}

fn run(game: Option<isize>, minimize: bool, flags: &Flags) -> windows::core::Result<()> {
    // SAFETY: a window created, pumped and destroyed on this thread only; the class strings
    // are static and the brush lives as long as the process-wide class that owns it.
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hbrBackground: CreateSolidBrush(COLOR),
            lpszClassName: CLASS,
            ..Default::default()
        };
        // Fails from the second time on: the class is already there.
        RegisterClassW(&class);
        // Made before waiting, so showing it is a single call.
        // shortcut: primary screen only, the launcher's; follow its monitor if that changes.
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            CLASS,
            PCWSTR::null(),
            WS_POPUP,
            0,
            0,
            GetSystemMetrics(SM_CXSCREEN),
            GetSystemMetrics(SM_CYSCREEN),
            None,
            None,
            None,
            None,
        )?;
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
        // Shown and painted ahead, but cloaked (not on screen, no cost to the game): showing
        // a window takes up to some frames, uncloaking a ready one is immediate.
        set_dwm(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, true);
        set_dwm(hwnd, DWMWA_CLOAK, true);
        raise(hwnd);
        let _ = UpdateWindow(hwnd);
        if game.is_some_and(|game| !wait_for(game, minimize, flags)) {
            return DestroyWindow(hwnd);
        }
        set_dwm(hwnd, DWMWA_CLOAK, false);
        // To the top of the top-most windows now: others may have come above since.
        raise(hwnd);
        flags.up.store(true, Ordering::Relaxed);
        tracing::info!(watched = game.is_some(), "cover screen up");
        flags.up.store(true, Ordering::Relaxed);
        let up = Instant::now();
        while !flags.lift.load(Ordering::Relaxed) && up.elapsed() < LIMIT {
            pump(FRAME_MS);
        }
        flags.up.store(false, Ordering::Relaxed);
        let lifted = flags.lift.load(Ordering::Relaxed);
        tracing::info!(
            lifted,
            after_ms = up.elapsed().as_millis(),
            "cover screen fading"
        );
        let fade = Instant::now();
        while fade.elapsed() < FADE {
            let left = 1.0 - fade.elapsed().as_secs_f32() / FADE.as_secs_f32();
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), (255.0 * left) as u8, LWA_ALPHA);
            pump(FRAME_MS);
        }
        DestroyWindow(hwnd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "darkens the primary screen for a moment"]
    fn goes_up_when_the_watched_window_is_destroyed() {
        // SAFETY: a small window of the built-in class, created and destroyed on this thread.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        let cover = Cover::watch(window.0 as isize);
        std::thread::sleep(Duration::from_millis(300));
        assert!(!cover.is_up());
        // SAFETY: the window created above, on its own thread.
        unsafe { DestroyWindow(window) }.unwrap();
        // How long until the screen really shows the cover's colour.
        let gone = Instant::now();
        // SAFETY: the screen's DC, released below.
        let screen = unsafe { windows::Win32::Graphics::Gdi::GetDC(None) };
        while unsafe { windows::Win32::Graphics::Gdi::GetPixel(screen, 400, 400) } != COLOR {
            assert!(gone.elapsed() < Duration::from_secs(1), "cover never seen");
        }
        println!("on screen after {} ms", gone.elapsed().as_millis());
        unsafe { windows::Win32::Graphics::Gdi::ReleaseDC(None, screen) };
        assert!(cover.is_up());
    }
}
