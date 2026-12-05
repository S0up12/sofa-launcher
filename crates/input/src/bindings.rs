//! Settings -> ready-to-run bindings (key chords parsed once, invalid entries reported).

use std::collections::BTreeMap;

use sofa_core::settings::{Action, Button, Combo, InputSettings};

use crate::InputEvent;
use crate::keys::parse_chord;
use crate::output::{MouseButton, Output, VolumeOp};

/// A parsed [`Action`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Binding {
    Mouse(MouseButton),
    /// A single key: held while the button is held.
    Key(u16),
    /// Several keys: tapped on press.
    Chord(Vec<u16>),
    Volume(VolumeOp),
    Emit(InputEvent),
    Nothing,
}

impl Binding {
    /// Parse an action. Returns an error message for unparseable key chords.
    pub fn from_action(action: &Action) -> Result<Self, String> {
        Ok(match action {
            Action::LeftClick => Binding::Mouse(MouseButton::Left),
            Action::RightClick => Binding::Mouse(MouseButton::Right),
            Action::MiddleClick => Binding::Mouse(MouseButton::Middle),
            Action::Keys { keys } => {
                let vks = parse_chord(keys).map_err(|e| e.to_string())?;
                match vks.as_slice() {
                    [vk] => Binding::Key(*vk),
                    _ => Binding::Chord(vks),
                }
            }
            Action::VolumeUp => Binding::Volume(VolumeOp::Up),
            Action::VolumeDown => Binding::Volume(VolumeOp::Down),
            Action::VolumeMute => Binding::Volume(VolumeOp::ToggleMute),
            Action::ToggleKeyboard => Binding::Emit(InputEvent::ToggleKeyboard),
            Action::OpenShell => Binding::Emit(InputEvent::OpenShell),
            Action::None => Binding::Nothing,
        })
    }

    /// Outputs for a one-shot use (combo, or a deferred modifier tap): press and release
    /// at once.
    pub fn tap(&self) -> Vec<Output> {
        match self {
            Binding::Mouse(button) => vec![
                Output::MouseButton {
                    button: *button,
                    down: true,
                },
                Output::MouseButton {
                    button: *button,
                    down: false,
                },
            ],
            Binding::Key(vk) => vec![Output::KeyChord { vks: vec![*vk] }],
            Binding::Chord(vks) => vec![Output::KeyChord { vks: vks.clone() }],
            Binding::Volume(op) => vec![Output::Volume(*op)],
            Binding::Emit(ev) => vec![Output::Emit(ev.clone())],
            Binding::Nothing => Vec::new(),
        }
    }
}

/// Settings compiled for the engine.
#[derive(Debug, Clone)]
pub struct Compiled {
    pub settings: InputSettings,
    pub bindings: BTreeMap<Button, Binding>,
    /// Valid combos (Guide and self-combos removed), aligned with `combo_actions`.
    pub combos: Vec<Combo>,
    pub combo_actions: Vec<Binding>,
}

impl Compiled {
    /// Compile settings. Invalid entries are dropped and described in the returned warnings.
    pub fn new(settings: InputSettings) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        let mut bindings = BTreeMap::new();
        for (button, action) in &settings.bindings {
            if *button == Button::Guide {
                warnings.push("binding on Guide ignored: Guide is reserved".to_owned());
                continue;
            }
            match Binding::from_action(action) {
                Ok(b) => {
                    bindings.insert(*button, b);
                }
                Err(e) => warnings.push(format!("binding on {button:?} ignored: {e}")),
            }
        }
        let mut combos = Vec::new();
        let mut combo_actions = Vec::new();
        for c in &settings.combos {
            if c.hold == Button::Guide || c.press == Button::Guide {
                warnings.push(format!("combo {c:?} ignored: Guide is reserved"));
                continue;
            }
            if c.hold == c.press {
                warnings.push(format!("combo {c:?} ignored: hold and press are the same"));
                continue;
            }
            match Binding::from_action(&c.action) {
                Ok(b) => {
                    combos.push(c.clone());
                    combo_actions.push(b);
                }
                Err(e) => warnings.push(format!("combo {c:?} ignored: {e}")),
            }
        }
        (
            Self {
                settings,
                bindings,
                combos,
                combo_actions,
            },
            warnings,
        )
    }

    /// The binding for `button`, or [`Binding::Nothing`].
    pub fn binding(&self, button: Button) -> &Binding {
        self.bindings.get(&button).unwrap_or(&Binding::Nothing)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_MENU, VK_TAB};

    #[test]
    fn defaults_compile_cleanly() {
        let (c, warnings) = Compiled::new(InputSettings::default());
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(c.binding(Button::South), &Binding::Mouse(MouseButton::Left));
        assert_eq!(c.binding(Button::East), &Binding::Key(VK_ESCAPE.0));
        assert_eq!(
            c.binding(Button::Back),
            &Binding::Chord(vec![VK_MENU.0, VK_TAB.0])
        );
        assert_eq!(
            c.binding(Button::North),
            &Binding::Emit(InputEvent::ToggleKeyboard)
        );
        assert_eq!(c.binding(Button::Touchpad), &Binding::Nothing);
        assert_eq!(c.combos.len(), 4);
        assert_eq!(c.combo_actions.len(), 4);
    }

    #[test]
    fn invalid_entries_are_dropped_with_warnings() {
        let mut s = InputSettings::default();
        s.bindings.insert(
            Button::South,
            Action::Keys {
                keys: "Ctrl+Nope".into(),
            },
        );
        s.bindings.insert(Button::Guide, Action::LeftClick);
        s.combos.push(Combo {
            hold: Button::Guide,
            press: Button::South,
            action: Action::VolumeUp,
        });
        s.combos.push(Combo {
            hold: Button::South,
            press: Button::South,
            action: Action::VolumeUp,
        });
        let (c, warnings) = Compiled::new(s);
        assert_eq!(warnings.len(), 4, "{warnings:?}");
        assert!(warnings.iter().any(|w| w.contains("Nope")), "{warnings:?}");
        assert_eq!(c.binding(Button::South), &Binding::Nothing);
        assert_eq!(c.binding(Button::Guide), &Binding::Nothing);
        assert_eq!(c.combos.len(), 4);
    }

    #[test]
    fn tap_outputs() {
        assert_eq!(
            Binding::Mouse(MouseButton::Right).tap(),
            vec![
                Output::MouseButton {
                    button: MouseButton::Right,
                    down: true
                },
                Output::MouseButton {
                    button: MouseButton::Right,
                    down: false
                }
            ]
        );
        assert_eq!(
            Binding::Key(5).tap(),
            vec![Output::KeyChord { vks: vec![5] }]
        );
        assert!(Binding::Nothing.tap().is_empty());
    }
}
