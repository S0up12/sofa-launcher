//! Keeps Windows from painting a title bar into the launcher window.
//!
//! After a real game ran, the first Guide menu showed a classic, inactive-looking caption
//! ("sofa") across the top of the see-through menu, painted by `DefWindowProc` on
//! (de)activation (the window never had a caption style when logged). Passing -1 as
//! `lParam` of `WM_NCACTIVATE` tells `DefWindowProc` not to repaint the frame at all.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::WM_NCACTIVATE;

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
    let lparam = if msg == WM_NCACTIVATE {
        LPARAM(-1)
    } else {
        lparam
    };
    // SAFETY: passes the message on down the subclass chain (tao's procedure).
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}
