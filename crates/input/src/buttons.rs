//! Button sets and press/release edge detection.
//!
//! A [`ButtonSet`] is a tiny bitset over [`Button`], cheap to copy and compare every tick.

use sofa_core::settings::Button;

/// Every [`Button`], in declaration order (index `i` is bit `i` of a [`ButtonSet`]).
pub const ALL_BUTTONS: [Button; 19] = [
    Button::South,
    Button::East,
    Button::West,
    Button::North,
    Button::Back,
    Button::Guide,
    Button::Start,
    Button::LeftStick,
    Button::RightStick,
    Button::LeftShoulder,
    Button::RightShoulder,
    Button::LeftTrigger,
    Button::RightTrigger,
    Button::DpadUp,
    Button::DpadDown,
    Button::DpadLeft,
    Button::DpadRight,
    Button::Misc1,
    Button::Touchpad,
];

/// Trigger travel (0..1) above which a released trigger counts as pressed.
pub const TRIGGER_PRESS: f32 = 0.5;
/// Trigger travel below which a pressed trigger counts as released (hysteresis against chatter).
pub const TRIGGER_RELEASE: f32 = 0.4;

/// Bit index of a button. Exhaustive on purpose: a new [`Button`] variant fails to compile here.
const fn index(button: Button) -> u32 {
    match button {
        Button::South => 0,
        Button::East => 1,
        Button::West => 2,
        Button::North => 3,
        Button::Back => 4,
        Button::Guide => 5,
        Button::Start => 6,
        Button::LeftStick => 7,
        Button::RightStick => 8,
        Button::LeftShoulder => 9,
        Button::RightShoulder => 10,
        Button::LeftTrigger => 11,
        Button::RightTrigger => 12,
        Button::DpadUp => 13,
        Button::DpadDown => 14,
        Button::DpadLeft => 15,
        Button::DpadRight => 16,
        Button::Misc1 => 17,
        Button::Touchpad => 18,
    }
}

/// A set of buttons held at one instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct ButtonSet(u32);

impl ButtonSet {
    /// No buttons.
    pub const EMPTY: Self = Self(0);

    /// The four D-pad directions.
    pub const DPAD: Self = Self(
        (1 << index(Button::DpadUp))
            | (1 << index(Button::DpadDown))
            | (1 << index(Button::DpadLeft))
            | (1 << index(Button::DpadRight)),
    );

    pub fn contains(self, button: Button) -> bool {
        self.0 & (1 << index(button)) != 0
    }

    pub fn insert(&mut self, button: Button) {
        self.0 |= 1 << index(button);
    }

    pub fn remove(&mut self, button: Button) {
        self.0 &= !(1 << index(button));
    }

    /// Insert or remove `button` depending on `held`.
    pub fn set(&mut self, button: Button, held: bool) {
        if held {
            self.insert(button);
        } else {
            self.remove(button);
        }
    }

    /// Copy without `button`.
    #[must_use]
    pub fn without(mut self, button: Button) -> Self {
        self.remove(button);
        self
    }

    #[must_use]
    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub fn intersection(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }

    /// Buttons in `self` but not in `other`.
    #[must_use]
    pub fn difference(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Buttons in the set, in [`ALL_BUTTONS`] order.
    pub fn iter(self) -> impl Iterator<Item = Button> {
        ALL_BUTTONS.into_iter().filter(move |b| self.contains(*b))
    }
}

impl FromIterator<Button> for ButtonSet {
    fn from_iter<I: IntoIterator<Item = Button>>(iter: I) -> Self {
        let mut set = Self::EMPTY;
        for b in iter {
            set.insert(b);
        }
        set
    }
}

/// What changed between two snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Edges {
    /// Held now, not before.
    pub pressed: ButtonSet,
    /// Held before, not now.
    pub released: ButtonSet,
}

/// Press/release edges from the previous and the current held set.
pub fn edges(previous: ButtonSet, current: ButtonSet) -> Edges {
    Edges {
        pressed: current.difference(previous),
        released: previous.difference(current),
    }
}

/// Whether an analog trigger counts as a pressed button, with hysteresis:
/// press above [`TRIGGER_PRESS`], release below [`TRIGGER_RELEASE`].
pub fn trigger_pressed(value: f32, was_pressed: bool) -> bool {
    if was_pressed {
        value >= TRIGGER_RELEASE
    } else {
        value > TRIGGER_PRESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_buttons_match_bit_indices() {
        for (i, b) in ALL_BUTTONS.iter().enumerate() {
            assert_eq!(index(*b) as usize, i, "{b:?}");
        }
    }

    #[test]
    fn insert_remove_contains() {
        let mut s = ButtonSet::EMPTY;
        assert!(s.is_empty());
        s.insert(Button::South);
        s.insert(Button::Touchpad);
        assert!(s.contains(Button::South));
        assert!(s.contains(Button::Touchpad));
        assert!(!s.contains(Button::East));
        s.remove(Button::South);
        assert!(!s.contains(Button::South));
        s.set(Button::East, true);
        assert!(s.contains(Button::East));
        s.set(Button::East, false);
        assert!(!s.contains(Button::East));
    }

    #[test]
    fn iter_is_in_declaration_order() {
        let s: ButtonSet = [Button::Touchpad, Button::South, Button::DpadUp]
            .into_iter()
            .collect();
        let v: Vec<_> = s.iter().collect();
        assert_eq!(v, vec![Button::South, Button::DpadUp, Button::Touchpad]);
    }

    #[test]
    fn set_operations() {
        let a: ButtonSet = [Button::South, Button::East].into_iter().collect();
        let b: ButtonSet = [Button::East, Button::West].into_iter().collect();
        assert_eq!(a.union(b).iter().count(), 3);
        assert_eq!(a.intersection(b).iter().collect::<Vec<_>>(), [Button::East]);
        assert_eq!(a.difference(b).iter().collect::<Vec<_>>(), [Button::South]);
        assert_eq!(
            a.without(Button::South).iter().collect::<Vec<_>>(),
            [Button::East]
        );
        assert_eq!(ButtonSet::DPAD.iter().count(), 4);
    }

    #[test]
    fn edges_detect_press_and_release() {
        let prev: ButtonSet = [Button::South, Button::East].into_iter().collect();
        let cur: ButtonSet = [Button::East, Button::North].into_iter().collect();
        let e = edges(prev, cur);
        assert_eq!(e.pressed.iter().collect::<Vec<_>>(), [Button::North]);
        assert_eq!(e.released.iter().collect::<Vec<_>>(), [Button::South]);
    }

    #[test]
    fn no_edges_when_unchanged() {
        let s: ButtonSet = [Button::South].into_iter().collect();
        assert_eq!(edges(s, s), Edges::default());
    }

    #[test]
    fn trigger_hysteresis() {
        assert!(!trigger_pressed(0.5, false));
        assert!(trigger_pressed(0.51, false));
        assert!(trigger_pressed(0.45, true), "stays pressed inside the band");
        assert!(!trigger_pressed(0.39, true));
        assert!(
            !trigger_pressed(0.45, false),
            "does not press inside the band"
        );
    }
}
