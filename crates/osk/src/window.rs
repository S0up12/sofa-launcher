//! The keyboard window: a top-most, non-activating layered popup on its own UI thread.
//!
//! All mutable UI state lives in a thread-local on the UI thread. Win32 calls that can send
//! messages back into the window procedure (`SetWindowPos`, `ShowWindow`, `SetWindowRgn`,
//! `BeginPaint`) are made while that state is *not* borrowed, and the window procedure uses
//! `try_borrow` so a re-entrant message can never panic across the FFI boundary.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::SyncSender;

use windows::Win32::Foundation::{
    COLORREF, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateRoundRectRgn, EndPaint, GetMonitorInfoW, HMONITOR, InvalidateRect,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    MonitorFromWindow, PAINTSTRUCT, SetWindowRgn,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetForegroundWindow, GetMessageW,
    HWND_TOPMOST, IDC_ARROW, KillTimer, LWA_ALPHA, LoadCursorW, MA_NOACTIVATE, MSG,
    PostQuitMessage, RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow, TranslateMessage, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DPICHANGED, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_PAINT, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use crate::OskError;
use crate::OskInput;
use crate::geometry::{Metrics, PxRect};
use crate::layout::Focus;
use crate::msg::{WM_OSK_HIDE, WM_OSK_INPUT, WM_OSK_SHOW, WM_OSK_TOGGLE, decode};
use crate::paint::{self, View};
use crate::state::{KeyOut, OskState};
use crate::typing;

const CLASS_NAME: PCWSTR = w!("sofa-osk");
/// Window opacity (0-255).
const ALPHA: u8 = 235;
/// `WM_MOUSELEAVE` (lives in `Win32_UI_Controls`, not worth a feature for one constant).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Timer that clears the pressed-key flash.
const TIMER_PRESS: usize = 1;
const PRESS_FLASH_MS: u32 = 120;

/// UI-thread state.
struct Ui {
    state: OskState,
    metrics: Metrics,
    visible: Arc<AtomicBool>,
    on_visibility: Rc<dyn Fn(bool) + Send>,
    hover: Option<Focus>,
    pressed: Option<Focus>,
    /// Last interaction came from the gamepad: draw the focus highlight.
    gamepad: bool,
    /// `TrackMouseEvent(TME_LEAVE)` is armed.
    tracking: bool,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

/// Runs `f` on the UI state; `None` if there is none or it is already borrowed (re-entrancy).
fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|cell| match cell.try_borrow_mut() {
        Ok(mut ui) => ui.as_mut().map(f),
        Err(_) => {
            tracing::debug!("osk: re-entrant message skipped");
            None
        }
    })
}

/// UI thread entry point: creates the window, reports it through `ready`, pumps messages.
pub(crate) fn run(
    on_visibility: Box<dyn Fn(bool) + Send>,
    visible: Arc<AtomicBool>,
    ready: SyncSender<Result<isize, OskError>>,
) {
    // Per-monitor-v2 for this thread only, whatever the process default is: window
    // coordinates and GetDpiForMonitor are then physical pixels and we scale ourselves.
    // SAFETY: affects only the calling thread.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let hwnd = match create_window() {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let state = OskState::new();
    let (work, dpi) = target_monitor();
    let metrics = Metrics::new(
        work.width(),
        work.height(),
        dpi,
        state.width_units(),
        state.row_count(),
    );
    UI.with(|cell| {
        *cell.borrow_mut() = Some(Ui {
            state,
            metrics,
            visible,
            on_visibility: Rc::from(on_visibility),
            hover: None,
            pressed: None,
            gamepad: true,
            tracking: false,
        });
    });
    let _ = ready.send(Ok(hwnd.0 as isize));
    tracing::debug!("osk: UI thread ready");

    let mut msg = MSG::default();
    // SAFETY: standard message loop on the thread that owns the window.
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    UI.with(|cell| cell.borrow_mut().take());
    tracing::debug!("osk: UI thread exiting");
}

fn create_window() -> Result<HWND, OskError> {
    // SAFETY: class registration and window creation with valid, static arguments.
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None).map_err(OskError::Window)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW).map_err(OskError::Window)?,
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 {
            let err = windows::core::Error::from_thread();
            if err.code() != ERROR_CLASS_ALREADY_EXISTS.to_hresult() {
                return Err(OskError::Window(err));
            }
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            CLASS_NAME,
            w!("sofa keyboard"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(OskError::Window)?;
        SetLayeredWindowAttributes(hwnd, COLORREF(0), ALPHA, LWA_ALPHA)
            .map_err(OskError::Window)?;
        Ok(hwnd)
    }
}

/// Work area and effective DPI of the monitor holding the foreground window (primary if none).
fn target_monitor() -> (PxRect, u32) {
    // SAFETY: read-only queries with valid out-pointers.
    unsafe {
        let fg = GetForegroundWindow();
        let mon: HMONITOR = if fg.is_invalid() {
            MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY)
        } else {
            MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST)
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if GetMonitorInfoW(mon, &mut info).as_bool() {
            let r = info.rcWork;
            PxRect {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            }
        } else {
            PxRect {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_err() {
            dx = 96;
        }
        (work, dx)
    }
}

fn invalidate(hwnd: HWND) {
    // SAFETY: `hwnd` is our window; no erase, so nothing is sent synchronously.
    unsafe {
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

/// Sizes and places the window on the foreground window's monitor and shows it without
/// activating it. Fires `on_visibility(true)` if it was hidden.
fn show(hwnd: HWND) {
    let (work, dpi) = target_monitor();
    let Some((rect, radius, became_visible, cb)) = with_ui(|ui| {
        ui.metrics = Metrics::new(
            work.width(),
            work.height(),
            dpi,
            ui.state.width_units(),
            ui.state.row_count(),
        );
        let was = ui.visible.swap(true, Ordering::SeqCst);
        if !was {
            ui.hover = None;
            ui.pressed = None;
            ui.gamepad = true;
        }
        (
            ui.metrics.place(work),
            ui.metrics.radius,
            !was,
            ui.on_visibility.clone(),
        )
    }) else {
        return;
    };
    // SAFETY: our window; the region handle is owned by the system after SetWindowRgn.
    unsafe {
        let d = 4 * radius;
        let rgn = CreateRoundRectRgn(0, 0, rect.width() + 1, rect.height() + 1, d, d);
        if !rgn.is_invalid() {
            SetWindowRgn(hwnd, Some(rgn), false);
        }
        if let Err(e) = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            rect.left,
            rect.top,
            rect.width(),
            rect.height(),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        ) {
            tracing::warn!("osk: SetWindowPos failed: {e}");
        }
    }
    invalidate(hwnd);
    if became_visible {
        tracing::debug!(?rect, dpi, "osk: shown");
        cb(true);
    }
}

/// Hides the window. Fires `on_visibility(false)` if it was visible.
fn hide(hwnd: HWND) {
    let Some(Some(cb)) = with_ui(|ui| {
        ui.visible
            .swap(false, Ordering::SeqCst)
            .then(|| ui.on_visibility.clone())
    }) else {
        return;
    };
    // SAFETY: our window and timer.
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
        let _ = KillTimer(Some(hwnd), TIMER_PRESS);
    }
    tracing::debug!("osk: hidden");
    cb(false);
}

fn toggle(hwnd: HWND) {
    match with_ui(|ui| ui.visible.load(Ordering::SeqCst)) {
        Some(true) => hide(hwnd),
        Some(false) => show(hwnd),
        None => {}
    }
}

/// Repaints, arms the press flash if needed, types the outputs and handles `Close`.
fn deliver(hwnd: HWND, outs: Vec<KeyOut>, flash: bool) {
    invalidate(hwnd);
    if flash {
        // SAFETY: our window; replaces any running flash timer.
        unsafe {
            SetTimer(Some(hwnd), TIMER_PRESS, PRESS_FLASH_MS, None);
        }
    }
    typing::send(&outs);
    if outs.contains(&KeyOut::Close) {
        hide(hwnd);
    }
}

/// Gamepad input. Ignored while hidden so nothing is typed blind.
fn on_input(hwnd: HWND, input: OskInput) {
    let Some(Some(outs)) = with_ui(|ui| {
        if !ui.visible.load(Ordering::SeqCst) {
            return None;
        }
        ui.gamepad = true;
        let outs = ui.state.apply(input);
        if input == OskInput::Press {
            ui.pressed = Some(ui.state.focus());
        }
        Some(outs)
    }) else {
        return;
    };
    deliver(hwnd, outs, input == OskInput::Press);
}

/// Client coordinates from a mouse message's `lParam`.
fn mouse_pos(lp: LPARAM) -> (i32, i32) {
    let x = (lp.0 & 0xFFFF) as u16 as i16 as i32;
    let y = ((lp.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    (x, y)
}

fn on_click(hwnd: HWND, lp: LPARAM) {
    let (x, y) = mouse_pos(lp);
    let Some(Some(outs)) = with_ui(|ui| {
        let hit = ui.metrics.hit_test(ui.state.page(), x, y)?;
        ui.gamepad = false;
        let outs = ui.state.press_at(hit);
        ui.pressed = Some(hit);
        Some(outs)
    }) else {
        return;
    };
    deliver(hwnd, outs, true);
}

fn on_mouse_move(hwnd: HWND, lp: LPARAM) {
    let (x, y) = mouse_pos(lp);
    let Some((changed, arm)) = with_ui(|ui| {
        let hit = ui.metrics.hit_test(ui.state.page(), x, y);
        let changed = hit != ui.hover;
        ui.hover = hit;
        let arm = !ui.tracking;
        ui.tracking = true;
        (changed, arm)
    }) else {
        return;
    };
    if arm {
        let mut tme = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: hwnd,
            dwHoverTime: 0,
        };
        // SAFETY: valid struct for our window.
        if unsafe { TrackMouseEvent(&mut tme) }.is_err() {
            with_ui(|ui| ui.tracking = false);
        }
    }
    if changed {
        invalidate(hwnd);
    }
}

fn on_mouse_leave(hwnd: HWND) {
    if with_ui(|ui| {
        ui.tracking = false;
        ui.hover.take().is_some()
    }) == Some(true)
    {
        invalidate(hwnd);
    }
}

fn on_timer(hwnd: HWND) {
    // SAFETY: our window and timer.
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_PRESS);
    }
    if with_ui(|ui| ui.pressed.take().is_some()) == Some(true) {
        invalidate(hwnd);
    }
}

fn on_paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    // SAFETY: BeginPaint/EndPaint pair on our window inside WM_PAINT; the UI state is only
    // borrowed between them, after BeginPaint has sent any synchronous messages.
    unsafe {
        let hdc = BeginPaint(hwnd, &mut ps);
        if !hdc.is_invalid() {
            UI.with(|cell| {
                if let Ok(ui) = cell.try_borrow()
                    && let Some(ui) = ui.as_ref()
                {
                    paint::draw(
                        hdc,
                        &View {
                            state: &ui.state,
                            metrics: &ui.metrics,
                            hover: ui.hover,
                            pressed: ui.pressed,
                            show_focus: ui.gamepad,
                        },
                    );
                }
            });
        }
        let _ = EndPaint(hwnd, &ps);
    }
}

fn on_destroy() {
    let cb = with_ui(|ui| {
        ui.visible
            .swap(false, Ordering::SeqCst)
            .then(|| ui.on_visibility.clone())
    })
    .flatten();
    if let Some(cb) = cb {
        cb(false);
    }
    // SAFETY: ends this thread's message loop.
    unsafe { PostQuitMessage(0) };
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // Clicks must never take focus from the app being typed into.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            on_paint(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            on_click(hwnd, lp);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            on_mouse_move(hwnd, lp);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            on_mouse_leave(hwnd);
            LRESULT(0)
        }
        WM_TIMER if wp.0 == TIMER_PRESS => {
            on_timer(hwnd);
            LRESULT(0)
        }
        WM_OSK_SHOW => {
            show(hwnd);
            LRESULT(0)
        }
        WM_OSK_HIDE => {
            hide(hwnd);
            LRESULT(0)
        }
        WM_OSK_TOGGLE => {
            toggle(hwnd);
            LRESULT(0)
        }
        WM_OSK_INPUT => {
            if let Some(input) = decode(wp.0) {
                on_input(hwnd, input);
            }
            LRESULT(0)
        }
        // We size ourselves for the target monitor on every show, so ignore the suggestion.
        WM_DPICHANGED => LRESULT(0),
        WM_DISPLAYCHANGE => {
            if with_ui(|ui| ui.visible.load(Ordering::SeqCst)) == Some(true) {
                show(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            on_destroy();
            LRESULT(0)
        }
        // SAFETY: forwarding the unmodified message.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_pos_is_signed() {
        assert_eq!(mouse_pos(LPARAM(0x0020_0010)), (16, 32));
        assert_eq!(mouse_pos(LPARAM(0xFFFF_FFFE)), (-2, -1));
    }
}
