//! On-screen keyboard: native top-most, non-activating window driven by controller nav.
//!
//! Contract with sofa-agent (do not change without the lead):
//! - `spawn(on_visibility)` starts the keyboard on its own UI thread and returns an `OskHandle`.
//!   Its `serve_helper` moves the window to a helper process while one is connected.
//! - Gamepad mode: the agent maps controller input to [`OskInput`].
//! - Pointer mode: the controller mouse clicks keys directly; the window never takes focus.
//!
//! Modules: [`layout`] and [`state`] are the pure model (pages, focus navigation, shift,
//! what each input types). The window, painter and `SendInput` code are private.

pub mod layout;
pub mod state;

mod geometry;
mod helper;
mod msg;
mod paint;
mod typing;
mod window;

use std::sync::mpsc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::UnboundedSender;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

use helper::Command;
pub use helper::run_helper;
use sofa_core::settings::PadStyle;
pub use state::KeyOut;

/// Controller-level commands for the keyboard (gamepad mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

/// The keyboard's window in this process. Dropping it closes the window and ends its thread.
struct Window {
    /// As an integer so it is `Send + Sync`.
    hwnd: isize,
}

impl Window {
    /// Starts the UI thread (keyboard hidden). Both callbacks run on it: `on_visibility` when
    /// the keyboard is shown or hidden, including by its Close key, `type_keys` for what was
    /// pressed.
    fn open(
        on_visibility: impl Fn(bool) + Send + 'static,
        type_keys: impl Fn(&[KeyOut]) + Send + 'static,
    ) -> Result<Self, OskError> {
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("sofa-osk".into())
            .spawn(move || window::run(Box::new(on_visibility), Box::new(type_keys), ready_tx))?;
        let hwnd = ready_rx.recv().map_err(|_| OskError::UiThreadExited)??;
        Ok(Self { hwnd })
    }

    fn post(&self, msg: u32, wparam: usize) {
        let hwnd = HWND(self.hwnd as *mut core::ffi::c_void);
        // SAFETY: posting to a window owned by our UI thread; fails harmlessly if it is gone.
        if let Err(e) = unsafe { PostMessageW(Some(hwnd), msg, WPARAM(wparam), LPARAM(0)) } {
            tracing::warn!("osk: PostMessage({msg:#x}) failed: {e}");
        }
    }

    fn send(&self, command: Command) {
        match command {
            Command::Show(field) => self.post(
                msg::WM_OSK_SHOW,
                field.map_or(0, |(top, bottom)| msg::encode_field(top, bottom)),
            ),
            Command::Hide => self.post(msg::WM_OSK_HIDE, 0),
            Command::Toggle => self.post(msg::WM_OSK_TOGGLE, 0),
            Command::Input(input) => self.post(msg::WM_OSK_INPUT, msg::encode(input)),
            Command::Pad(style) => {
                if let Some(i) = msg::PADS.iter().position(|p| *p == style) {
                    self.post(msg::WM_OSK_PAD, i);
                }
            }
            // Read when the keyboard is drawn, so before it shows is soon enough.
            Command::Dutch(dutch) => sofa_core::i18n::set_dutch(dutch),
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.post(WM_CLOSE, 0);
    }
}

/// The helper process with the keyboard above the Start menu ([`helper`]).
#[derive(Default)]
struct Helper {
    commands: Option<UnboundedSender<Command>>,
    visible: bool,
    /// The controller's pointer has to click the keys: Windows keeps the agent's clicks away
    /// from the helper, so the agent's own window is used.
    pointer: bool,
}

struct Shared {
    own: Window,
    helper: Mutex<Helper>,
    on_visibility: Arc<dyn Fn(bool) + Send + Sync>,
}

/// Handle to the on-screen keyboard. Cheap to clone; every method returns immediately.
#[derive(Clone)]
pub struct OskHandle {
    shared: Arc<Shared>,
}

impl OskHandle {
    fn helper(&self) -> MutexGuard<'_, Helper> {
        (self.shared.helper.lock()).unwrap_or_else(PoisonError::into_inner)
    }

    /// To the helper's window if there is one, else to our own.
    fn send(&self, command: Command) {
        let helper = self.helper();
        match &helper.commands {
            Some(commands) if !helper.pointer => {
                let _ = commands.send(command);
            }
            _ => self.shared.own.send(command),
        }
    }

    fn set_helper(&self, commands: Option<UnboundedSender<Command>>) {
        // Whichever window is up belongs to the one that is no longer used.
        self.shared.own.send(Command::Hide);
        self.helper_visible(false);
        self.helper().commands = commands;
    }

    fn helper_visible(&self, visible: bool) {
        // Not under the lock: the callback may use the handle.
        let changed = std::mem::replace(&mut self.helper().visible, visible) != visible;
        if changed {
            (self.shared.on_visibility)(visible);
        }
    }

    #[cfg(test)]
    fn has_helper(&self) -> bool {
        self.helper().commands.is_some()
    }

    /// Whether the controller moves a pointer over the keys instead of the highlight.
    pub fn set_pointer(&self, pointer: bool) {
        if self.helper().pointer != pointer {
            self.send(Command::Hide);
            self.helper().pointer = pointer;
        }
    }

    /// Shows the keyboard at the bottom, or at the top if it would cover a text field between
    /// these screen heights.
    pub fn show_clear_of(&self, top: i32, bottom: i32) {
        self.send(Command::Show(Some((top, bottom))));
    }

    /// Shows the keyboard if hidden, hides it if shown.
    pub fn toggle(&self) {
        self.send(Command::Toggle);
    }

    /// The controller whose buttons are drawn on the keys that have one.
    pub fn set_pad(&self, style: PadStyle) {
        self.send(Command::Pad(style));
    }

    /// The language of the text on the keys, also in the helper process.
    pub fn set_dutch(&self, dutch: bool) {
        self.send(Command::Dutch(dutch));
    }

    /// Feeds a gamepad command. Ignored while the keyboard is hidden.
    pub fn input(&self, input: OskInput) {
        self.send(Command::Input(input));
    }
}

/// Starts the keyboard, hidden. `on_visibility` runs on another thread whenever it is shown
/// (`true`) or hidden (`false`), including by its Close key.
pub fn spawn(on_visibility: impl Fn(bool) + Send + Sync + 'static) -> Result<OskHandle, OskError> {
    let on_visibility: Arc<dyn Fn(bool) + Send + Sync> = Arc::new(on_visibility);
    let own = Arc::clone(&on_visibility);
    Ok(OskHandle {
        shared: Arc::new(Shared {
            own: Window::open(
                move |v| own(v),
                |keys| {
                    typing::send(keys);
                },
            )?,
            helper: Mutex::default(),
            on_visibility,
        }),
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
