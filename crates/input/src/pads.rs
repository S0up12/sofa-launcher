//! SDL3 gamepads: hot-plug and per-tick state reading. No video subsystem.
//!
//! [`Pads::open`] sets the hints that matter for a windowless background process, initialises
//! only the gamepad subsystem (SDL adds joystick + events itself) and opens every pad that
//! is already connected. [`Pads::poll`] pumps SDL, handles add/remove events and refreshes
//! each pad's [`PadSnapshot`].
//!
//! SDL is single-instance per process: only one `Pads` may exist at a time, and it must be
//! created, used and dropped on the same thread.

use sdl3::event::Event;
use sdl3::gamepad::{Axis, Button as SdlButton, Gamepad, GamepadType};
use sdl3::joystick::JoystickId;
use sdl3::{EventPump, GamepadSubsystem, Sdl};
use sofa_core::settings::Button;

use crate::InputError;
use crate::buttons::trigger_pressed;
use crate::state::PadSnapshot;
use crate::virtual_pad::VIRTUAL_IDS;

/// SDL hints set before init. Values are what sofa needs; anything not listed keeps SDL's
/// default (notably HIDAPI on, so PS4/PS5/Switch/8BitDo work over Bluetooth, and XInput on).
const HINTS: [(&str, &str); 2] = [
    // Critical: sofa never has a focused SDL window; without this SDL drops pad input
    // whenever another app is in the foreground.
    ("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1"),
    // Device detection on its own thread (SDL 3.4's default, stated explicitly): with no
    // video subsystem nobody else pumps the Win32 device-change messages.
    ("SDL_JOYSTICK_THREAD", "1"),
];

/// SDL gamepad buttons sofa understands, and their sofa names.
const BUTTON_MAP: [(SdlButton, Button); 17] = [
    (SdlButton::South, Button::South),
    (SdlButton::East, Button::East),
    (SdlButton::West, Button::West),
    (SdlButton::North, Button::North),
    (SdlButton::Back, Button::Back),
    (SdlButton::Guide, Button::Guide),
    (SdlButton::Start, Button::Start),
    (SdlButton::LeftStick, Button::LeftStick),
    (SdlButton::RightStick, Button::RightStick),
    (SdlButton::LeftShoulder, Button::LeftShoulder),
    (SdlButton::RightShoulder, Button::RightShoulder),
    (SdlButton::DPadUp, Button::DpadUp),
    (SdlButton::DPadDown, Button::DpadDown),
    (SdlButton::DPadLeft, Button::DpadLeft),
    (SdlButton::DPadRight, Button::DpadRight),
    // Share / Create / capture.
    (SdlButton::Misc1, Button::Misc1),
    // PlayStation touchpad click.
    (SdlButton::Touchpad, Button::Touchpad),
];

/// A pad appeared or disappeared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PadEvent {
    Connected { id: u32, name: String },
    Disconnected { id: u32, name: String },
}

/// One open pad.
struct OpenPad {
    id: JoystickId,
    name: String,
    pad: Gamepad,
    snapshot: PadSnapshot,
    /// An Xbox pad (games read it through XInput themselves).
    xbox: bool,
    /// Sofa's own virtual pad: not reported and not read, or it would echo its own input.
    hidden: bool,
}

/// All open pads plus the SDL context. Field order matters: pads close before SDL quits.
pub struct Pads {
    open: Vec<OpenPad>,
    pending: Vec<PadEvent>,
    /// sofa's virtual pad is plugged in: Xbox 360 pads that appear now are taken for it.
    virtual_active: bool,
    pump: EventPump,
    gamepads: GamepadSubsystem,
    _sdl: Sdl,
}

impl Pads {
    /// Set hints, initialise SDL (gamepad subsystem only) and open connected pads.
    pub fn open() -> Result<Self, InputError> {
        for (name, value) in HINTS {
            if !sdl3::hint::set(name, value) {
                tracing::warn!("could not set SDL hint {name}={value}");
            }
        }
        let sdl = sdl3::init().map_err(sdl_err)?;
        let gamepads = sdl.gamepad().map_err(sdl_err)?;
        let pump = sdl.event_pump().map_err(sdl_err)?;
        let mut pads = Self {
            open: Vec::new(),
            pending: Vec::new(),
            virtual_active: false,
            pump,
            gamepads,
            _sdl: sdl,
        };
        match pads.gamepads.gamepads() {
            Ok(ids) => {
                for id in ids {
                    pads.add(id);
                }
            }
            Err(e) => tracing::warn!("SDL could not list gamepads: {e}"),
        }
        Ok(pads)
    }

    /// Pump SDL, handle hot-plug and refresh every pad's snapshot. Returns hot-plug events
    /// since the last call (including pads found by [`Pads::open`]).
    pub fn poll(&mut self) -> Vec<PadEvent> {
        // Pumping also updates gamepad state (SDL_UpdateJoysticks) without a video subsystem.
        self.pump.pump_events();
        while let Some(event) = self.pump.poll_event() {
            match event {
                Event::GamepadAdded { which, .. } => self.add(which),
                Event::GamepadRemoved { which, .. } => self.remove(which),
                _ => {}
            }
        }
        for p in &mut self.open {
            p.snapshot = read(&p.pad, &p.snapshot);
        }
        std::mem::take(&mut self.pending)
    }

    /// Every open pad: `(SDL instance id, name, state)`.
    pub fn pads(&self) -> impl Iterator<Item = (u32, &str, &PadSnapshot)> {
        self.real()
            .map(|p| (p.id.raw(), p.name.as_str(), &p.snapshot))
    }

    /// All pads merged so any of them can drive.
    pub fn merged(&self) -> PadSnapshot {
        PadSnapshot::merge(self.real().map(|p| &p.snapshot))
    }

    /// No pad is connected (sofa's virtual pad does not count).
    pub fn is_empty(&self) -> bool {
        self.real().next().is_none()
    }

    /// A real Xbox pad is connected (a game can read it without a virtual pad).
    pub fn has_xbox_pad(&self) -> bool {
        self.real().any(|p| p.xbox)
    }

    /// (vendor, product) ids of the real pads.
    pub fn real_ids(&self) -> Vec<(u16, u16)> {
        self.real()
            .filter_map(|p| Some((p.pad.vendor_id()?, p.pad.product_id()?)))
            .collect()
    }

    /// Call right before plugging in the virtual pad (`true`) and after unplugging it.
    // shortcut: a real wired Xbox 360 pad connected while the virtual one is plugged in is
    // hidden from sofa too (the game still reads it) until it reconnects.
    pub fn set_virtual_active(&mut self, active: bool) {
        self.virtual_active = active;
    }

    /// Put the DualSense light bar back to SDL's own colour for the first player (a game
    /// that drives the pad itself, like Control, leaves its colour on after it quits).
    /// ponytail: player 1's blue for every pad; per-player colours if two pads ever matter.
    pub fn reset_light(&mut self) {
        for p in self.open.iter_mut().filter(|p| !p.hidden) {
            if matches!(p.pad.real_type(), GamepadType::PS5)
                && let Err(e) = p.pad.set_led(0x00, 0x00, 0x40)
            {
                tracing::warn!("could not reset the light of {}: {e}", p.name);
            }
        }
    }

    fn real(&self) -> impl Iterator<Item = &OpenPad> {
        self.open.iter().filter(|p| !p.hidden)
    }

    fn add(&mut self, id: JoystickId) {
        if self.open.iter().any(|p| p.id == id) {
            return;
        }
        match self.gamepads.open(id) {
            Ok(pad) => {
                let name = pad
                    .name()
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| "Unknown controller".to_owned());
                let hidden = self.virtual_active
                    && (pad.vendor_id(), pad.product_id())
                        == (Some(VIRTUAL_IDS.0), Some(VIRTUAL_IDS.1));
                let xbox = matches!(pad.real_type(), GamepadType::Xbox360 | GamepadType::XboxOne);
                if hidden {
                    tracing::info!("virtual Xbox pad is up (id {id})");
                    self.open.push(OpenPad {
                        id,
                        name,
                        pad,
                        snapshot: PadSnapshot::default(),
                        xbox,
                        hidden,
                    });
                    return;
                }
                tracing::info!("controller connected: {name} (id {id})");
                if name.to_ascii_lowercase().contains("steam") {
                    tracing::warn!(
                        "{name} is a Steam virtual pad: Steam Input is translating this \
                         controller. If the pointer or buttons misbehave, turn off Steam's \
                         Desktop Layout / desktop controller configuration"
                    );
                }
                self.pending.push(PadEvent::Connected {
                    id: id.raw(),
                    name: name.clone(),
                });
                self.open.push(OpenPad {
                    id,
                    name,
                    pad,
                    snapshot: PadSnapshot::default(),
                    xbox,
                    hidden,
                });
            }
            Err(e) => tracing::warn!("could not open gamepad {id}: {e}"),
        }
    }

    fn remove(&mut self, id: JoystickId) {
        if let Some(i) = self.open.iter().position(|p| p.id == id) {
            let p = self.open.remove(i);
            if p.hidden {
                return;
            }
            tracing::info!("controller disconnected: {} (id {id})", p.name);
            self.pending.push(PadEvent::Disconnected {
                id: id.raw(),
                name: p.name,
            });
        }
    }
}

/// Read one pad's state. `prev` is needed for trigger hysteresis.
fn read(pad: &Gamepad, prev: &PadSnapshot) -> PadSnapshot {
    let mut s = PadSnapshot {
        left: (axis(pad, Axis::LeftX), axis(pad, Axis::LeftY)),
        right: (axis(pad, Axis::RightX), axis(pad, Axis::RightY)),
        left_trigger: axis(pad, Axis::TriggerLeft).max(0.0),
        right_trigger: axis(pad, Axis::TriggerRight).max(0.0),
        ..Default::default()
    };
    for (sdl_button, button) in BUTTON_MAP {
        s.buttons.set(button, pad.button(sdl_button));
    }
    let lt = trigger_pressed(s.left_trigger, prev.buttons.contains(Button::LeftTrigger));
    let rt = trigger_pressed(s.right_trigger, prev.buttons.contains(Button::RightTrigger));
    s.buttons.set(Button::LeftTrigger, lt);
    s.buttons.set(Button::RightTrigger, rt);
    s
}

/// SDL axis (-32768..32767, triggers 0..32767) to -1..1.
fn axis(pad: &Gamepad, a: Axis) -> f32 {
    normalize_axis(pad.axis(a))
}

fn normalize_axis(raw: i16) -> f32 {
    (f32::from(raw) / 32767.0).clamp(-1.0, 1.0)
}

fn sdl_err(e: impl std::fmt::Display) -> InputError {
    InputError::Sdl(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buttons::ALL_BUTTONS;

    #[test]
    fn axis_normalisation() {
        assert_eq!(normalize_axis(0), 0.0);
        assert_eq!(normalize_axis(32767), 1.0);
        assert_eq!(normalize_axis(-32768), -1.0);
        assert!((normalize_axis(16384) - 0.5).abs() < 0.001);
    }

    #[test]
    fn button_map_covers_every_physical_button() {
        // Every sofa button except the trigger pseudo-buttons comes from SDL exactly once.
        for b in ALL_BUTTONS {
            let n = BUTTON_MAP.iter().filter(|(_, m)| *m == b).count();
            let expected = usize::from(!matches!(b, Button::LeftTrigger | Button::RightTrigger));
            assert_eq!(n, expected, "{b:?}");
        }
    }
}
