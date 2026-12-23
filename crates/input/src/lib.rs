//! Controller engine: SDL3 pads -> controller mouse, remaps, combos and nav events.
//!
//! Contract with sofa-agent (do not change without the lead):
//! - [`spawn`] starts a dedicated input thread and returns an [`InputHandle`].
//! - The engine performs desktop actions itself (pointer, scroll, clicks, keys, volume,
//!   combos) and reports only what the agent must route as [`InputEvent`]s.
//! - The agent switches behaviour with [`InputHandle::set_mode`].
//! - [`InputHandle::set_virtual_pad`] mirrors the pad onto a virtual Xbox pad (ViGEmBus)
//!   while a game that only reads XInput runs; it is fed in [`Mode::Game`] only.
//! - [`foreground_exe_path`] (matched against library install folders) and, as a fallback,
//!   [`foreground_is_fullscreen`] help the agent decide when to use [`Mode::Game`].
//!
//! Layout: pure logic ([`buttons`], [`keys`], `stick`, `combos`, `navrepeat`, `engine`) is
//! unit-tested without touching the system; side effects live in `inject` (SendInput),
//! `audio` (Core Audio volume), [`pads`] (SDL3) and `foreground` (window queries).
//!
//! Combo rule worth knowing: a button used as a combo `hold` loses its normal press; its own
//! binding fires as a tap on release, and only if no combo fired while it was held.

use sofa_core::ipc::Nav;
use sofa_core::settings::Button;

mod audio;
mod bindings;
pub mod buttons;
mod combos;
mod dispatch;
mod engine;
mod error;
mod foreground;
mod hidhide;
mod inject;
pub mod keys;
mod navrepeat;
mod output;
pub mod pads;
mod pointer_size;
mod runtime;
pub mod state;
mod stick;
mod virtual_pad;

pub use error::InputError;
pub use foreground::{
    foreground_exe_path, foreground_is_fullscreen, top_window_where, visible_window_exe_paths,
};
pub use inject::{INJECTED_SIGNATURE, hold_keys};
pub use runtime::{InputHandle, spawn};
pub use virtual_pad::driver_installed;

/// How the engine treats controller input right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Controller mouse, scroll, bindings and combos.
    #[default]
    Desktop,
    /// Launcher (console selector style) or on-screen keyboard has focus: D-pad and left stick
    /// emit [`InputEvent::Nav`] with key repeat; South = Accept, East = Back, Start = Menu.
    /// Other buttons emit [`InputEvent::Button`]. No pointer movement. Combos still work.
    Navigate,
    /// A game has focus: only combos and Guide.
    Game,
    /// Everything off except Guide.
    Paused,
}

/// Events the agent must route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputEvent {
    /// Navigation (only in [`Mode::Navigate`]).
    Nav(Nav),
    /// A non-navigation button was pressed (only in [`Mode::Navigate`]).
    Button(Button),
    /// The right stick moved, in percent (only in [`Mode::Navigate`]).
    Tilt {
        x: i8,
        y: i8,
    },
    /// Guide / PS / Home button pressed (all modes).
    Guide,
    /// A binding or combo asked for the on-screen keyboard.
    ToggleKeyboard,
    /// The controller mouse finished a left click.
    Clicked,
    /// A binding or combo asked for the launcher.
    OpenShell,
    ControllerConnected {
        name: String,
    },
    ControllerDisconnected {
        name: String,
    },
}
