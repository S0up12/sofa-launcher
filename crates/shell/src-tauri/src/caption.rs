//! Keeps Windows from painting a title bar into the launcher window, and keeps it from
//! being sized taller than wide while it is a window (the layouts size to the height).
//!
//! After a real game ran, the first Guide menu showed a classic, inactive-looking caption
//! ("sofa") across the top of the see-through menu, painted by `DefWindowProc` on
//! (de)activation (the window never had a caption style when logged). Passing -1 as
//! `lParam` of `WM_NCACTIVATE` tells `DefWindowProc` not to repaint the frame at all.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    WM_NCACTIVATE, WM_SIZING, WMSZ_LEFT, WMSZ_RIGHT, WMSZ_TOP,
};

/// Subclass id (any constant unique to this module).
const ID: usize = 0x50FA;

/// Hook `hwnd`'s messages. Call on the thread that owns it, before it is first shown.
pub fn install(hwnd: HWND) {
    // SAFETY: our own window on its own thread; the procedure lives for the program.
    if !unsafe { SetWindowSubclass(hwnd, Some(on_message), ID, 0) }.as_bool() {
        eprintln!("sofa-shell: caption guard not installed");
    }
}

unsafe extern "system" fn on_message(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_SIZING && crate::window::is_windowed() {
        // SAFETY: WM_SIZING's lParam is the RECT being dragged, ours to change.
        if let Some(rect) = unsafe { (lparam.0 as *mut RECT).as_mut() } {
            keep_landscape(rect, wparam.0 as u32);
        }
    }
    let lparam = if msg == WM_NCACTIVATE {
        LPARAM(-1)
    } else {
        lparam
    };
    // SAFETY: passes the message on down the subclass chain (tao's procedure).
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// A drag that would make `r` taller than wide: a side drag stops at square, any other drag
/// keeps the height at the width (moving the edge being dragged).
fn keep_landscape(r: &mut RECT, edge: u32) {
    let (width, height) = (r.right - r.left, r.bottom - r.top);
    if height <= width {
        return;
    }
    match edge {
        WMSZ_LEFT => r.left = r.right - height,
        WMSZ_RIGHT => r.right = r.left + height,
        // Top, or a top corner.
        e if e == WMSZ_TOP || e == WMSZ_TOP + 1 || e == WMSZ_TOP + 2 => r.top = r.bottom - width,
        _ => r.bottom = r.top + width,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{WMSZ_BOTTOM, WMSZ_BOTTOMRIGHT, WMSZ_TOPLEFT};

    fn rect(w: i32, h: i32) -> RECT {
        RECT {
            left: 100,
            top: 50,
            right: 100 + w,
            bottom: 50 + h,
        }
    }

    #[test]
    fn drags_never_make_it_taller_than_wide() {
        let wide = rect(1400, 900);
        let mut r = wide;
        keep_landscape(&mut r, WMSZ_BOTTOM);
        assert_eq!(r, wide);
        let mut r = rect(800, 900);
        keep_landscape(&mut r, WMSZ_LEFT);
        assert_eq!((r.left, r.right - r.left), (0, 900));
        let mut r = rect(1000, 1300);
        keep_landscape(&mut r, WMSZ_BOTTOM);
        assert_eq!((r.top, r.bottom), (50, 1050));
        let mut r = rect(1000, 1300);
        keep_landscape(&mut r, WMSZ_TOPLEFT);
        assert_eq!((r.top, r.bottom), (350, 1350));
        let mut r = rect(1000, 1300);
        keep_landscape(&mut r, WMSZ_BOTTOMRIGHT);
        assert_eq!(r.bottom - r.top, 1000);
    }
}
