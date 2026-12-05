//! A snapshot of one pad (or of all pads merged) at one instant.

use sofa_core::settings::Stick;

use crate::buttons::ButtonSet;

/// Buttons and axes of a pad. Sticks are `-1..1` (SDL convention: +x right, +y down),
/// triggers `0..1`. Triggers also appear in `buttons` as `LeftTrigger`/`RightTrigger`
/// once they pass the press threshold.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PadSnapshot {
    pub buttons: ButtonSet,
    pub left: (f32, f32),
    pub right: (f32, f32),
    pub left_trigger: f32,
    pub right_trigger: f32,
}

impl PadSnapshot {
    /// Combine several pads so that any of them can drive: buttons are unioned, each stick
    /// takes the most deflected pad's value, triggers take the maximum.
    pub fn merge<'a>(pads: impl IntoIterator<Item = &'a PadSnapshot>) -> PadSnapshot {
        let mut out = PadSnapshot::default();
        for p in pads {
            out.buttons = out.buttons.union(p.buttons);
            if magnitude(p.left) > magnitude(out.left) {
                out.left = p.left;
            }
            if magnitude(p.right) > magnitude(out.right) {
                out.right = p.right;
            }
            out.left_trigger = out.left_trigger.max(p.left_trigger);
            out.right_trigger = out.right_trigger.max(p.right_trigger);
        }
        out
    }

    /// Value of one stick.
    pub fn stick(&self, stick: Stick) -> (f32, f32) {
        match stick {
            Stick::Left => self.left,
            Stick::Right => self.right,
        }
    }
}

/// The stick that is not `stick`.
pub fn other_stick(stick: Stick) -> Stick {
    match stick {
        Stick::Left => Stick::Right,
        Stick::Right => Stick::Left,
    }
}

fn magnitude((x, y): (f32, f32)) -> f32 {
    x.hypot(y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sofa_core::settings::Button;

    #[test]
    fn merge_unions_buttons_and_takes_strongest_stick() {
        let mut a = PadSnapshot::default();
        a.buttons.insert(Button::South);
        a.left = (0.2, 0.0);
        a.right = (0.0, 0.9);
        a.left_trigger = 0.3;
        let mut b = PadSnapshot::default();
        b.buttons.insert(Button::East);
        b.left = (-0.8, 0.1);
        b.right = (0.1, 0.0);
        b.right_trigger = 0.7;

        let m = PadSnapshot::merge([&a, &b]);
        assert!(m.buttons.contains(Button::South) && m.buttons.contains(Button::East));
        assert_eq!(m.left, (-0.8, 0.1));
        assert_eq!(m.right, (0.0, 0.9));
        assert_eq!(m.left_trigger, 0.3);
        assert_eq!(m.right_trigger, 0.7);
    }

    #[test]
    fn merge_of_nothing_is_neutral() {
        assert_eq!(PadSnapshot::merge([]), PadSnapshot::default());
    }

    #[test]
    fn stick_selection() {
        let s = PadSnapshot {
            left: (1.0, 0.0),
            right: (0.0, 1.0),
            ..Default::default()
        };
        assert_eq!(s.stick(Stick::Left), (1.0, 0.0));
        assert_eq!(s.stick(other_stick(Stick::Left)), (0.0, 1.0));
        assert_eq!(other_stick(Stick::Right), Stick::Left);
    }
}
