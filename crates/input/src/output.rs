//! What the engine asks the side-effect layer to do.

use crate::InputEvent;

/// A mouse button the engine can press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// A change to the default playback device volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeOp {
    Up,
    Down,
    ToggleMute,
}

/// One side effect, produced by [`crate::engine::Engine`] and performed by
/// [`crate::dispatch::Dispatcher`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// Relative pointer move in pixels.
    MoveMouse {
        dx: i32,
        dy: i32,
    },
    /// Wheel deltas in wheel units (120 = one notch). `v > 0` scrolls up, `h > 0` right.
    Wheel {
        v: i32,
        h: i32,
    },
    MouseButton {
        button: MouseButton,
        down: bool,
    },
    /// Tap a chord: press in order, release in reverse order.
    KeyChord {
        vks: Vec<u16>,
    },
    /// Hold a key down (released later by [`Output::KeyUp`]).
    KeyDown(u16),
    KeyUp(u16),
    Volume(VolumeOp),
    /// Report to the agent.
    Emit(InputEvent),
}
