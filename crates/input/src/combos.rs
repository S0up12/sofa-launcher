//! Combo state machine: hold `combo.hold`, press `combo.press` -> fire `combo.action`.
//!
//! Rules (documented contract):
//! - A button that is the `hold` of any combo is a **modifier**. Its press is deferred: its
//!   own binding does not fire on press. On release it fires as a *tap* (press + release at
//!   once) only if no combo fired while it was held; otherwise nothing fires. So a modifier
//!   loses hold-to-hold semantics (no drag with it), by design.
//! - The `press` button that completes a combo is **consumed**: neither its press nor its
//!   later release reaches the normal binding.
//! - Pressing a non-combo button while a modifier is held fires that button's binding
//!   normally and does not count as "a combo happened".
//! - With several modifiers held, the most recently pressed one that has a matching combo
//!   wins; one press fires at most one combo. Pressing `press` again while still holding
//!   fires the combo again (e.g. repeated volume steps).
//! - In one tick, presses are processed before releases, and modifier presses before other
//!   presses, so a hold and a press landing in the same tick still form the combo.

use sofa_core::settings::{Button, Combo};

use crate::buttons::{ButtonSet, Edges};

/// What the binding layer should do after the combo layer has looked at the edges.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComboOutcome {
    /// Indices into the combo list, in firing order.
    pub fired: Vec<usize>,
    /// Buttons whose binding should be pressed normally.
    pub press: Vec<Button>,
    /// Buttons whose binding should be released normally.
    pub release: Vec<Button>,
    /// Modifier buttons released without a combo: fire their binding as a tap.
    pub tap: Vec<Button>,
}

#[derive(Debug, Clone, Copy)]
struct HeldModifier {
    button: Button,
    used: bool,
}

/// Tracks held modifiers and consumed buttons across ticks.
#[derive(Debug, Clone, Default)]
pub struct ComboTracker {
    /// Held modifiers in press order.
    modifiers: Vec<HeldModifier>,
    /// Buttons whose remaining press/release must be swallowed.
    consumed: ButtonSet,
}

impl ComboTracker {
    /// Process one tick of edges against `combos`.
    pub fn step(&mut self, combos: &[Combo], edges: &Edges) -> ComboOutcome {
        let mut out = ComboOutcome::default();
        let is_modifier = |b: Button| combos.iter().any(|c| c.hold == b);

        let presses = edges
            .pressed
            .iter()
            .filter(|b| is_modifier(*b))
            .chain(edges.pressed.iter().filter(|b| !is_modifier(*b)));
        for b in presses {
            if let Some((combo_idx, mod_idx)) = self.find_combo(combos, b) {
                out.fired.push(combo_idx);
                self.modifiers[mod_idx].used = true;
                self.consumed.insert(b);
                if is_modifier(b) {
                    self.modifiers.push(HeldModifier {
                        button: b,
                        used: true,
                    });
                }
            } else if is_modifier(b) {
                self.modifiers.push(HeldModifier {
                    button: b,
                    used: false,
                });
            } else {
                out.press.push(b);
            }
        }

        for b in edges.released.iter() {
            let held_mod = self
                .modifiers
                .iter()
                .position(|m| m.button == b)
                .map(|i| self.modifiers.remove(i));
            if self.consumed.contains(b) {
                self.consumed.remove(b);
            } else if let Some(m) = held_mod {
                if !m.used {
                    out.tap.push(b);
                }
            } else {
                out.release.push(b);
            }
        }
        out
    }

    /// Most recent held modifier with a combo whose `press` is `b`: `(combo index, modifier index)`.
    fn find_combo(&self, combos: &[Combo], b: Button) -> Option<(usize, usize)> {
        self.modifiers
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, m)| m.button != b)
            .find_map(|(mi, m)| {
                combos
                    .iter()
                    .position(|c| c.hold == m.button && c.press == b)
                    .map(|ci| (ci, mi))
            })
    }

    /// Forget all state; every button in `held` is treated as consumed, so its eventual
    /// release fires nothing (used on mode or settings changes).
    pub fn reset(&mut self, held: ButtonSet) {
        self.modifiers.clear();
        self.consumed = held;
    }

    /// Buttons that are held but must not act on their own right now (consumed buttons
    /// and pending modifiers).
    pub fn suppressed(&self) -> ButtonSet {
        self.modifiers
            .iter()
            .map(|m| m.button)
            .collect::<ButtonSet>()
            .union(self.consumed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buttons::edges;
    use Button::*;
    use sofa_core::settings::Action;

    fn combos() -> Vec<Combo> {
        vec![
            Combo {
                hold: RightStick,
                press: DpadLeft,
                action: Action::VolumeDown,
            },
            Combo {
                hold: RightStick,
                press: DpadRight,
                action: Action::VolumeUp,
            },
            Combo {
                hold: Back,
                press: DpadRight,
                action: Action::OpenShell,
            },
        ]
    }

    /// Drive the tracker through a sequence of held sets.
    struct Rig {
        t: ComboTracker,
        prev: ButtonSet,
        combos: Vec<Combo>,
    }

    impl Rig {
        fn new() -> Self {
            Self {
                t: ComboTracker::default(),
                prev: ButtonSet::EMPTY,
                combos: combos(),
            }
        }
        fn to(&mut self, held: &[Button]) -> ComboOutcome {
            let cur: ButtonSet = held.iter().copied().collect();
            let out = self.t.step(&self.combos, &edges(self.prev, cur));
            self.prev = cur;
            out
        }
    }

    #[test]
    fn plain_button_passes_through() {
        let mut r = Rig::new();
        assert_eq!(r.to(&[South]).press, [South]);
        assert_eq!(r.to(&[]).release, [South]);
    }

    #[test]
    fn combo_fires_and_consumes_press_button() {
        let mut r = Rig::new();
        let o = r.to(&[RightStick]);
        assert!(o.press.is_empty(), "modifier press is deferred");
        let o = r.to(&[RightStick, DpadLeft]);
        assert_eq!(o.fired, [0]);
        assert!(o.press.is_empty(), "press button's binding must not fire");
        let o = r.to(&[RightStick]);
        assert!(o.release.is_empty(), "consumed release swallowed");
        let o = r.to(&[]);
        assert!(o.tap.is_empty(), "modifier used by a combo: no tap");
        assert!(o.release.is_empty());
    }

    #[test]
    fn unused_modifier_taps_on_release() {
        let mut r = Rig::new();
        r.to(&[RightStick]);
        let o = r.to(&[]);
        assert_eq!(o.tap, [RightStick]);
        assert!(o.release.is_empty());
    }

    #[test]
    fn non_combo_button_under_modifier_fires_normally() {
        let mut r = Rig::new();
        r.to(&[RightStick]);
        let o = r.to(&[RightStick, South]);
        assert_eq!(o.press, [South]);
        assert!(o.fired.is_empty());
        assert_eq!(r.to(&[RightStick]).release, [South]);
        assert_eq!(r.to(&[]).tap, [RightStick], "still unused");
    }

    #[test]
    fn repeated_press_fires_again() {
        let mut r = Rig::new();
        r.to(&[RightStick]);
        assert_eq!(r.to(&[RightStick, DpadRight]).fired, [1]);
        r.to(&[RightStick]);
        assert_eq!(r.to(&[RightStick, DpadRight]).fired, [1]);
    }

    #[test]
    fn simultaneous_hold_and_press_forms_combo() {
        let mut r = Rig::new();
        let o = r.to(&[RightStick, DpadLeft]);
        assert_eq!(o.fired, [0]);
        assert!(o.press.is_empty());
    }

    #[test]
    fn press_without_modifier_is_normal() {
        let mut r = Rig::new();
        assert_eq!(r.to(&[DpadLeft]).press, [DpadLeft]);
    }

    #[test]
    fn press_before_modifier_is_not_a_combo() {
        let mut r = Rig::new();
        assert_eq!(r.to(&[DpadLeft]).press, [DpadLeft]);
        let o = r.to(&[DpadLeft, RightStick]);
        assert!(o.fired.is_empty());
        assert_eq!(r.to(&[RightStick]).release, [DpadLeft]);
    }

    #[test]
    fn most_recent_modifier_wins() {
        let mut r = Rig::new();
        r.to(&[RightStick]);
        r.to(&[RightStick, Back]);
        assert_eq!(r.to(&[RightStick, Back, DpadRight]).fired, [2]);
        // Back was used, RightStick was not.
        let o = r.to(&[RightStick]);
        assert!(o.tap.is_empty());
        assert_eq!(r.to(&[]).tap, [RightStick]);
    }

    #[test]
    fn release_modifier_before_press_button() {
        let mut r = Rig::new();
        r.to(&[RightStick]);
        r.to(&[RightStick, DpadLeft]);
        let o = r.to(&[DpadLeft]);
        assert!(o.tap.is_empty() && o.release.is_empty());
        let o = r.to(&[]);
        assert!(
            o.release.is_empty(),
            "consumed press button stays swallowed"
        );
    }

    #[test]
    fn reset_swallows_held_releases_and_suppressed_reports() {
        let mut r = Rig::new();
        r.to(&[RightStick, South]);
        assert!(r.t.suppressed().contains(RightStick));
        assert!(!r.t.suppressed().contains(South));
        r.t.reset(r.prev);
        assert!(r.t.suppressed().contains(South));
        let o = r.to(&[]);
        assert_eq!(o, ComboOutcome::default());
        assert!(r.t.suppressed().is_empty());
    }
}
