//! On-screen keyboard: native top-most, non-activating window driven by controller nav.
//!
//! Contract with sofa-agent (do not change without the lead):
//! - `spawn(on_visibility)` starts the keyboard on its own UI thread and returns an `OskHandle`
//!   with `show`, `hide`, `toggle`, `is_visible` and `input(OskInput)`.
//! - Gamepad mode: the agent maps controller input to [`OskInput`].
//! - Pointer mode: the controller mouse clicks keys directly; the window never takes focus.
//!
//! Modules: [`layout`] and [`state`] are the pure model (pages, focus navigation, shift,
//! what each input types). The window, painter and `SendInput` code are private.

pub mod layout;
pub mod state;

mod geometry;
mod msg;
mod paint;
mod typing;
mod window;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

use sofa_core::settings::PadStyle;
pub use state::KeyOut;

/// Controller-level commands for the keyboard (gamepad mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OskInput {
    Up,
    Down,
    Left,
    Right,
    /// Type the highlighted key.
    Press,
    Backspace,
    Space,
    /// Toggle shift (double-press = caps lock).
    Shift,
    Enter,
    /// Switch letters <-> numbers/symbols page.
    Symbols,
    Close,
}

/// Errors starting the keyboard.
#[derive(Debug, thiserror::Error)]
pub enum OskError {
    #[error("could not start the keyboard UI thread: {0}")]
    Thread(#[from] std::io::Error),
    #[error("could not create the keyboard window: {0}")]
    Window(#[from] windows::core::Error),
    #[error("the keyboard UI thread exited during startup")]
    UiThreadExited,
}

/// State shared by every clone of a handle. Dropping the last one closes the window and
/// ends the UI thread.
struct Shared {
    /// The window, as an integer so the handle is `Send + Sync`.
    hwnd: isize,
    visible: Arc<AtomicBool>,
}

impl Shared {
    fn post(&self, msg: u32, wparam: usize) {
        let hwnd = HWND(self.hwnd as *mut core::ffi::c_void);
        // SAFETY: posting to a window owned by our UI thread; fails harmlessly if it is gone.
        if let Err(e) = unsafe { PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(0)) } {
            tracing::warn!("osk: PostMessage({msg:#x}) failed: {e}");
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.post(WM_CLOSE, 0);
    }
}

/// Handle to the on-screen keyboard. Cheap to clone; every method posts to the UI thread
/// and returns immediately.
#[derive(Clone)]
pub struct OskHandle {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for OskHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OskHandle")
            .field("visible", &self.is_visible())
            .finish()
    }
}

impl OskHandle {
    /// Shows the keyboard at the bottom of the foreground window's monitor.
    pub fn show(&self) {
        self.shared.post(msg::WM_OSK_SHOW, 0);
    }

    /// Shows the keyboard at the bottom, or at the top if it would cover a text field between
    /// these screen heights.
    pub fn show_clear_of(&self, top: i32, bottom: i32) {
        self.shared
            .post(msg::WM_OSK_SHOW, msg::encode_field(top, bottom));
    }

    /// Hides the keyboard.
    pub fn hide(&self) {
        self.shared.post(msg::WM_OSK_HIDE, 0);
    }

    /// Shows the keyboard if hidden, hides it if shown.
    pub fn toggle(&self) {
        self.shared.post(msg::WM_OSK_TOGGLE, 0);
    }

    /// Whether the keyboard is visible (as of the last show/hide the UI thread processed).
    pub fn is_visible(&self) -> bool {
        self.shared.visible.load(Ordering::SeqCst)
    }

    /// The controller whose buttons are drawn on the keys that have one.
    pub fn set_pad(&self, style: PadStyle) {
        if let Some(i) = msg::PADS.iter().position(|p| *p == style) {
            self.shared.post(msg::WM_OSK_PAD, i);
        }
    }

    /// Feeds a gamepad command. Ignored while the keyboard is hidden.
    pub fn input(&self, input: OskInput) {
        self.shared.post(msg::WM_OSK_INPUT, msg::encode(input));
    }
}

/// Starts the keyboard on a dedicated UI thread (hidden). `on_visibility` runs on that thread
/// whenever the keyboard is shown (`true`) or hidden (`false`), including by its Close key.
pub fn spawn(on_visibility: impl Fn(bool) + Send + 'static) -> Result<OskHandle, OskError> {
    let visible = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let thread_visible = Arc::clone(&visible);
    thread::Builder::new()
        .name("sofa-osk".into())
        .spawn(move || window::run(Box::new(on_visibility), thread_visible, ready_tx))?;
    let hwnd = ready_rx.recv().map_err(|_| OskError::UiThreadExited)??;
    Ok(OskHandle {
        shared: Arc::new(Shared { hwnd, visible }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync_clone<T: Send + Sync + Clone>() {}

    #[test]
    fn handle_is_send_sync_clone() {
        assert_send_sync_clone::<OskHandle>();
    }
}
