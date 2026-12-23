//! Thin SDL3 layer: gamepad subsystem only (no video), raw events -> [`PadEvent`].
//!
//! `SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS=1` is set before init: the helper never owns the
//! foreground window (LogonUI does), so focus-gated input would otherwise be dropped.
//!
//! All latched state (trigger hysteresis, stick direction) is kept per pad and dropped when
//! the pad goes away, so a Bluetooth drop mid-chord cannot leave a modifier stuck.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Result, anyhow};
use sdl3::event::Event;
use sdl3::gamepad::{Axis, Button as SdlButton, Gamepad};
use sdl3::joystick::JoystickId;
use sdl3::{EventPump, GamepadSubsystem, Sdl};

use super::grid::Dir;
use super::nav::Stick;
use super::shortcuts::{Face, Modifiers};
use super::state::{Button, Input, PadId};

/// Trigger value that counts as pressed (about 50 %).
const TRIGGER_PRESS: i16 = 16_000;
/// Trigger value below which it counts as released (about 25 %).
const TRIGGER_RELEASE: i16 = 8_000;

/// Controller event after normalisation; every pad-originated event names its pad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PadEvent {
    /// A pad-state input (buttons, triggers).
    Input(PadId, Input),
    /// A direction started being held (D-pad or stick).
    DirDown(PadId, Dir),
    /// A direction stopped being held.
    DirUp(PadId, Dir),
    /// A gamepad was opened (name, SDL instance id).
    Connected(String, PadId),
    /// A gamepad went away (SDL instance id).
    Disconnected(PadId),
}

/// What an SDL button means to the pad: a button, a direction, or nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mapped {
    Button(Button),
    Dir(Dir),
}

/// Map an SDL gamepad button (position-based names, so Xbox A / PS Cross = South).
pub fn map_button(b: SdlButton) -> Option<Mapped> {
    Some(match b {
        SdlButton::South => Mapped::Button(Button::Face(Face::South)),
        SdlButton::East => Mapped::Button(Button::Face(Face::East)),
        SdlButton::West => Mapped::Button(Button::Face(Face::West)),
        SdlButton::North => Mapped::Button(Button::Face(Face::North)),
        SdlButton::Start => Mapped::Button(Button::Start),
        SdlButton::Back => Mapped::Button(Button::Back),
        SdlButton::Guide => Mapped::Button(Button::Guide),
        SdlButton::LeftShoulder => Mapped::Button(Button::LeftShoulder),
        SdlButton::RightShoulder => Mapped::Button(Button::RightShoulder),
        SdlButton::DPadUp => Mapped::Dir(Dir::Up),
        SdlButton::DPadDown => Mapped::Dir(Dir::Down),
        SdlButton::DPadLeft => Mapped::Dir(Dir::Left),
        SdlButton::DPadRight => Mapped::Dir(Dir::Right),
        _ => return None,
    })
}

/// Trigger hysteresis: returns `Some(new_state)` on a threshold crossing.
pub fn trigger_edge(held: bool, value: i16) -> Option<bool> {
    if !held && value >= TRIGGER_PRESS {
        Some(true)
    } else if held && value < TRIGGER_RELEASE {
        Some(false)
    } else {
        None
    }
}

/// Latched per-pad input state.
#[derive(Debug, Clone, Copy, Default)]
struct Latch {
    stick: Stick,
    lt: bool,
    rt: bool,
}

/// One open gamepad and its latches.
struct Open {
    pad: Gamepad,
    latch: Latch,
}

/// Open gamepads and event pump.
pub struct Pads {
    _sdl: Sdl,
    subsystem: GamepadSubsystem,
    pump: EventPump,
    open: HashMap<JoystickId, Open>,
}

impl Pads {
    /// Initialise SDL with only the gamepad subsystem.
    pub fn new() -> Result<Self> {
        sdl3::hint::set("SDL_JOYSTICK_ALLOW_BACKGROUND_EVENTS", "1");
        // Or SDL swallows Ctrl+C and the preview cannot be ended.
        sdl3::hint::set("SDL_NO_SIGNAL_HANDLERS", "1");
        let sdl = sdl3::init().map_err(|e| anyhow!("SDL_Init: {e}"))?;
        let subsystem = sdl.gamepad().map_err(|e| anyhow!("SDL gamepad: {e}"))?;
        let pump = sdl.event_pump().map_err(|e| anyhow!("SDL events: {e}"))?;
        Ok(Self {
            _sdl: sdl,
            subsystem,
            pump,
            open: HashMap::new(),
        })
    }

    /// Wait up to `timeout` for events and return all that are pending.
    pub fn wait(&mut self, timeout: Duration) -> Vec<PadEvent> {
        let mut out = Vec::new();
        if let Some(ev) = self.pump.wait_event_timeout(timeout) {
            self.convert(ev, &mut out);
            while let Some(ev) = self.pump.poll_event() {
                self.convert(ev, &mut out);
            }
        }
        out
    }

    /// Re-read the physically held modifiers of every open pad and reset all latches to
    /// match (stick direction cleared). Called whenever the pad is shown or hidden.
    pub fn resync(&mut self) -> Vec<(PadId, Modifiers)> {
        self.pump.pump_events();
        self.open
            .iter_mut()
            .map(|(id, o)| {
                let lt = o.pad.axis(Axis::TriggerLeft) >= TRIGGER_PRESS;
                let rt = o.pad.axis(Axis::TriggerRight) >= TRIGGER_PRESS;
                o.latch = Latch {
                    stick: Stick::default(),
                    lt,
                    rt,
                };
                let mods = Modifiers {
                    lb: o.pad.button(SdlButton::LeftShoulder),
                    rb: o.pad.button(SdlButton::RightShoulder),
                    lt,
                    rt,
                };
                (u32::from(*id), mods)
            })
            .collect()
    }

    fn convert(&mut self, ev: Event, out: &mut Vec<PadEvent>) {
        match ev {
            Event::GamepadAdded { which, .. } => {
                if let Ok(pad) = self.subsystem.open(which) {
                    let name = pad.name().unwrap_or_else(|| "gamepad".into());
                    self.open.insert(
                        which,
                        Open {
                            pad,
                            latch: Latch::default(),
                        },
                    );
                    out.push(PadEvent::Connected(name, u32::from(which)));
                }
            }
            Event::GamepadRemoved { which, .. } => {
                // Dropping the entry drops its latches too.
                self.open.remove(&which);
                out.push(PadEvent::Disconnected(u32::from(which)));
            }
            Event::GamepadButtonDown { which, button, .. } if self.open.contains_key(&which) => {
                let id = u32::from(which);
                match map_button(button) {
                    Some(Mapped::Button(b)) => out.push(PadEvent::Input(id, Input::Pressed(b))),
                    Some(Mapped::Dir(d)) => out.push(PadEvent::DirDown(id, d)),
                    None => {}
                }
            }
            Event::GamepadButtonUp { which, button, .. } if self.open.contains_key(&which) => {
                let id = u32::from(which);
                match map_button(button) {
                    Some(Mapped::Button(b)) => out.push(PadEvent::Input(id, Input::Released(b))),
                    Some(Mapped::Dir(d)) => out.push(PadEvent::DirUp(id, d)),
                    None => {}
                }
            }
            Event::GamepadAxisMotion {
                which, axis, value, ..
            } => {
                let id = u32::from(which);
                if let Some(o) = self.open.get_mut(&which) {
                    axis_event(&mut o.latch, id, axis, value, out);
                }
            }
            _ => {}
        }
    }
}

/// Apply one axis update to a pad's latches.
fn axis_event(latch: &mut Latch, id: PadId, axis: Axis, value: i16, out: &mut Vec<PadEvent>) {
    match axis {
        Axis::LeftX | Axis::LeftY => {
            let before = latch.stick.held();
            if let Some(now) = latch.stick.update(axis == Axis::LeftX, value) {
                if let Some(d) = before {
                    out.push(PadEvent::DirUp(id, d));
                }
                if let Some(d) = now {
                    out.push(PadEvent::DirDown(id, d));
                }
            }
        }
        Axis::TriggerLeft => {
            if let Some(down) = trigger_edge(latch.lt, value) {
                latch.lt = down;
                out.push(PadEvent::Input(id, Input::LeftTrigger(down)));
            }
        }
        Axis::TriggerRight => {
            if let Some(down) = trigger_edge(latch.rt, value) {
                latch.rt = down;
                out.push(PadEvent::Input(id, Input::RightTrigger(down)));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positional_mapping() {
        assert_eq!(
            map_button(SdlButton::South),
            Some(Mapped::Button(Button::Face(Face::South)))
        );
        assert_eq!(
            map_button(SdlButton::DPadLeft),
            Some(Mapped::Dir(Dir::Left))
        );
        assert_eq!(map_button(SdlButton::Touchpad), None);
        assert_eq!(map_button(SdlButton::LeftStick), None);
    }

    #[test]
    fn trigger_hysteresis() {
        assert_eq!(trigger_edge(false, 10_000), None);
        assert_eq!(trigger_edge(false, 20_000), Some(true));
        assert_eq!(trigger_edge(true, 10_000), None);
        assert_eq!(trigger_edge(true, 1_000), Some(false));
    }

    #[test]
    fn latches_are_per_pad() {
        let (mut a, mut b) = (Latch::default(), Latch::default());
        let mut out = Vec::new();
        axis_event(&mut a, 1, Axis::TriggerLeft, 30_000, &mut out);
        assert_eq!(out, vec![PadEvent::Input(1, Input::LeftTrigger(true))]);
        out.clear();
        // Pad 2's trigger at rest does not release pad 1's latch, and vice versa.
        axis_event(&mut b, 2, Axis::TriggerLeft, 0, &mut out);
        assert!(out.is_empty());
        assert!(a.lt && !b.lt);
        axis_event(&mut b, 2, Axis::LeftX, 30_000, &mut out);
        assert_eq!(out, vec![PadEvent::DirDown(2, Dir::Right)]);
        assert_eq!(a.stick.held(), None);
    }
}
