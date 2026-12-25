//! PIN pad state machine: visibility, focus, digit count and button dispatch.
//!
//! Hidden: only Guide, Back or Start do anything (they show the pad); everything else is
//! ignored so an invisible pad never types. Visible:
//! - D-pad / left stick: move focus ([`Input::Nav`]).
//! - South (A): press the focused key. East (B): backspace, or hide when no
//!   digit is left. Start: submit.
//! - Back or Guide: hide.
//! - LB/RB/LT/RT + face button: direct digit (see [`super::shortcuts`]).
//!
//! The state keeps a digit *count* for the dots display, never the digits themselves.
//!
//! Modifiers are tracked per pad, dropped when a pad disconnects ([`Pinpad::pad_removed`])
//! and cleared on every Show/Hide (then re-seeded from the physical state via
//! [`Pinpad::resync`]), so a pad that vanished mid-chord can't leave LB "held" forever.

use std::collections::BTreeMap;

use super::grid::{Dir, Grid, Key};
use super::keys::Action;
use super::shortcuts::{self, Face, Modifiers, Shortcut};

/// Controller buttons the pad cares about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Face(Face),
    Start,
    Back,
    Guide,
    LeftShoulder,
    RightShoulder,
}

/// Normalised controller input (the SDL layer maps raw events to these).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Pressed(Button),
    Released(Button),
    /// Left trigger crossed the press/release threshold.
    LeftTrigger(bool),
    /// Right trigger crossed the press/release threshold.
    RightTrigger(bool),
    /// One navigation step (initial press or repeat).
    Nav(Dir),
}

/// Side effects the platform layer must perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Show,
    Hide,
    /// Repaint (focus or dot count changed).
    Redraw,
    /// Send a keystroke for this action.
    Key(Action),
}

/// What the view needs to paint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct View {
    pub focus: (usize, usize),
    pub digits: usize,
}

/// SDL joystick instance id of the pad an input came from.
pub type PadId = u32;

/// The pad state.
#[derive(Debug, Clone, Default)]
pub struct Pinpad {
    visible: bool,
    grid: Grid,
    /// Held modifiers per pad (a chord only counts on the pad that holds it). Entries with
    /// nothing held are removed.
    mods: BTreeMap<PadId, Modifiers>,
    digits: usize,
}

impl Pinpad {
    /// Whether the pad is currently shown.
    pub fn visible(&self) -> bool {
        self.visible
    }

    /// Snapshot for drawing.
    pub fn view(&self) -> View {
        View {
            focus: self.grid.focus(),
            digits: self.digits,
        }
    }

    /// Held modifiers of one pad (none if the pad is unknown).
    fn mods_of(&self, pad: PadId) -> Modifiers {
        self.mods.get(&pad).copied().unwrap_or_default()
    }

    /// A pad went away: forget everything it was holding.
    pub fn pad_removed(&mut self, pad: PadId) {
        self.mods.remove(&pad);
    }

    /// Replace all modifier state with what the pads physically hold right now (called after
    /// every Show/Hide, which clear it).
    pub fn resync(&mut self, held: impl IntoIterator<Item = (PadId, Modifiers)>) {
        self.mods = held
            .into_iter()
            .filter(|(_, m)| *m != Modifiers::default())
            .collect();
    }

    /// Feed one input from `pad` and get the effects to perform, in order.
    pub fn handle(&mut self, pad: PadId, input: Input) -> Vec<Effect> {
        // Modifier tracking happens in every state so a chord held while opening still works
        // (Show clears it, then the platform layer re-seeds it via `resync`).
        let mut m = self.mods_of(pad);
        match input {
            Input::Pressed(Button::LeftShoulder) => m.lb = true,
            Input::Released(Button::LeftShoulder) => m.lb = false,
            Input::Pressed(Button::RightShoulder) => m.rb = true,
            Input::Released(Button::RightShoulder) => m.rb = false,
            Input::LeftTrigger(down) => m.lt = down,
            Input::RightTrigger(down) => m.rt = down,
            _ => {}
        }
        if m == Modifiers::default() {
            self.mods.remove(&pad);
        } else {
            self.mods.insert(pad, m);
        }
        if !self.visible {
            return match input {
                Input::Pressed(Button::Guide | Button::Back | Button::Start) => {
                    self.visible = true;
                    self.grid = Grid::default();
                    self.digits = 0;
                    self.mods.clear();
                    vec![Effect::Show]
                }
                _ => Vec::new(),
            };
        }
        match input {
            Input::Pressed(Button::Guide | Button::Back) => {
                self.visible = false;
                self.mods.clear();
                vec![Effect::Hide]
            }
            Input::Pressed(Button::Start) => self.emit(Action::Submit),
            Input::Nav(dir) => {
                self.grid.step(dir);
                vec![Effect::Redraw]
            }
            Input::Pressed(Button::Face(face)) => match shortcuts::resolve(m, face) {
                Shortcut::Digit(d) => self.emit(Action::Digit(d)),
                Shortcut::Ignored => Vec::new(),
                Shortcut::Normal => match face {
                    Face::South => self.emit(match self.grid.focused() {
                        Key::Digit(d) => Action::Digit(d),
                        Key::Backspace => Action::Backspace,
                        Key::Submit => Action::Submit,
                    }),
                    // Back: a digit, and with none left out of the pad.
                    Face::East if self.digits == 0 => {
                        self.visible = false;
                        self.mods.clear();
                        vec![Effect::Hide]
                    }
                    Face::East => self.emit(Action::Backspace),
                    Face::West | Face::North => Vec::new(),
                },
            },
            _ => Vec::new(),
        }
    }

    fn emit(&mut self, action: Action) -> Vec<Effect> {
        match action {
            Action::Digit(_) => self.digits = self.digits.saturating_add(1),
            Action::Backspace => self.digits = self.digits.saturating_sub(1),
            Action::Submit => self.digits = 0,
        }
        vec![Effect::Key(action), Effect::Redraw]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: PadId = 1;
    const Q: PadId = 2;

    #[test]
    fn modifiers_are_per_pad() {
        let mut p = Pinpad::default();
        press(&mut p, Button::Guide);
        p.handle(Q, Input::Pressed(Button::LeftShoulder));
        // LB on pad Q does not turn pad P's A into "1".
        assert_eq!(
            keys(&press(&mut p, Button::Face(Face::South))),
            vec![Action::Digit(5)]
        );
        let fx = p.handle(Q, Input::Pressed(Button::Face(Face::South)));
        assert_eq!(keys(&fx), vec![Action::Digit(1)]);
    }

    #[test]
    fn disconnect_mid_chord_clears_modifier() {
        let mut p = Pinpad::default();
        press(&mut p, Button::Guide);
        p.handle(P, Input::Pressed(Button::LeftShoulder));
        p.handle(P, Input::LeftTrigger(true));
        // Bluetooth drop: no release events ever arrive.
        p.pad_removed(P);
        assert_eq!(
            keys(&press(&mut p, Button::Face(Face::South))),
            vec![Action::Digit(5)],
            "A is a normal press again, not a stuck LB+A"
        );
    }

    #[test]
    fn show_and_hide_clear_then_resync() {
        let mut p = Pinpad::default();
        p.handle(P, Input::Pressed(Button::LeftShoulder));
        p.handle(P, Input::Pressed(Button::Guide));
        // Show cleared the (possibly stale) modifier ...
        assert_eq!(
            keys(&p.handle(P, Input::Pressed(Button::Face(Face::South)))),
            vec![Action::Digit(5)]
        );
        // ... and the platform re-seeds what is physically held.
        let lb = Modifiers {
            lb: true,
            ..Default::default()
        };
        p.resync([(P, lb), (Q, Modifiers::default())]);
        assert_eq!(
            keys(&p.handle(P, Input::Pressed(Button::Face(Face::South)))),
            vec![Action::Digit(1)]
        );
        p.handle(P, Input::Pressed(Button::Back));
        p.resync([]);
        press(&mut p, Button::Guide);
        assert_eq!(
            keys(&press(&mut p, Button::Face(Face::South))),
            vec![Action::Digit(5)]
        );
    }

    fn press(p: &mut Pinpad, b: Button) -> Vec<Effect> {
        let fx = p.handle(P, Input::Pressed(b));
        p.handle(P, Input::Released(b));
        fx
    }

    fn keys(fx: &[Effect]) -> Vec<Action> {
        fx.iter()
            .filter_map(|e| match e {
                Effect::Key(a) => Some(*a),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn hidden_ignores_everything_but_open_buttons() {
        let mut p = Pinpad::default();
        assert!(press(&mut p, Button::Face(Face::South)).is_empty());
        assert!(p.handle(P, Input::Nav(Dir::Up)).is_empty());
        p.handle(P, Input::Pressed(Button::LeftShoulder));
        assert!(press(&mut p, Button::Face(Face::South)).is_empty());
        assert!(!p.visible());
        for b in [Button::Guide, Button::Back, Button::Start] {
            let mut p = Pinpad::default();
            assert_eq!(press(&mut p, b), vec![Effect::Show]);
            assert!(p.visible());
        }
    }

    #[test]
    fn start_opens_without_submitting() {
        let mut p = Pinpad::default();
        assert_eq!(press(&mut p, Button::Start), vec![Effect::Show]);
        assert_eq!(keys(&press(&mut p, Button::Start)), vec![Action::Submit]);
    }

    #[test]
    fn back_and_guide_hide() {
        for b in [Button::Back, Button::Guide] {
            let mut p = Pinpad::default();
            press(&mut p, Button::Guide);
            assert_eq!(press(&mut p, b), vec![Effect::Hide]);
            assert!(!p.visible());
        }
    }

    #[test]
    fn b_deletes_and_then_closes() {
        let mut p = Pinpad::default();
        press(&mut p, Button::Guide);
        press(&mut p, Button::Face(Face::South));
        assert_eq!(
            keys(&press(&mut p, Button::Face(Face::East))),
            [Action::Backspace]
        );
        assert_eq!(press(&mut p, Button::Face(Face::East)), vec![Effect::Hide]);
        assert!(!p.visible());
    }

    #[test]
    fn navigate_and_press() {
        let mut p = Pinpad::default();
        press(&mut p, Button::Guide);
        assert_eq!(p.handle(P, Input::Nav(Dir::Up)), vec![Effect::Redraw]);
        let fx = press(&mut p, Button::Face(Face::South));
        assert_eq!(fx, vec![Effect::Key(Action::Digit(2)), Effect::Redraw]);
        assert_eq!(p.view().digits, 1);
        assert_eq!(
            keys(&press(&mut p, Button::Face(Face::East))),
            vec![Action::Backspace]
        );
        assert_eq!(p.view().digits, 0);
        assert!(press(&mut p, Button::Face(Face::West)).is_empty());
    }

    #[test]
    fn grid_special_keys() {
        let mut p = Pinpad::default();
        press(&mut p, Button::Guide);
        for _ in 0..3 {
            p.handle(P, Input::Nav(Dir::Down));
        }
        p.handle(P, Input::Nav(Dir::Right));
        assert_eq!(p.view().focus, (3, 2));
        press(&mut p, Button::Face(Face::South));
        assert_eq!(
            keys(&press(&mut p, Button::Face(Face::South))),
            vec![Action::Submit]
        );
        p.handle(P, Input::Nav(Dir::Right));
        assert_eq!(
            keys(&press(&mut p, Button::Face(Face::South))),
            vec![Action::Backspace]
        );
    }

    #[test]
    fn shortcuts_type_digits_and_suppress_normal_action() {
        let mut p = Pinpad::default();
        press(&mut p, Button::Guide);
        p.handle(P, Input::Pressed(Button::RightShoulder));
        assert_eq!(
            keys(&press(&mut p, Button::Face(Face::East))),
            vec![Action::Digit(6)]
        );
        p.handle(P, Input::Released(Button::RightShoulder));
        p.handle(P, Input::RightTrigger(true));
        assert_eq!(
            keys(&press(&mut p, Button::Face(Face::South))),
            vec![Action::Digit(0)]
        );
        assert!(press(&mut p, Button::Face(Face::East)).is_empty());
        p.handle(P, Input::RightTrigger(false));
        assert_eq!(p.view().digits, 2);
    }

    #[test]
    fn submit_and_reopen_reset_count() {
        let mut p = Pinpad::default();
        press(&mut p, Button::Guide);
        press(&mut p, Button::Face(Face::South));
        press(&mut p, Button::Start);
        assert_eq!(p.view().digits, 0);
        press(&mut p, Button::Face(Face::South));
        press(&mut p, Button::Back);
        press(&mut p, Button::Back);
        assert_eq!(p.view(), View::default().with_focus((1, 1)));
    }

    impl View {
        fn with_focus(mut self, focus: (usize, usize)) -> Self {
            self.focus = focus;
            self
        }
    }
}
