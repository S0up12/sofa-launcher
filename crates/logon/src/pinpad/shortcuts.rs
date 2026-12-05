//! Direct-digit shortcuts: a held modifier plus a face button types a digit without moving
//! the focus ("buttons correlate with numbers").
//!
//! | Held | South | East | West | North |
//! |------|-------|------|------|-------|
//! | LB   | 1     | 2    | 3    | 4     |
//! | RB   | 5     | 6    | 7    | 8     |
//! | LT   | 9     | -    | -    | -     |
//! | RT   | 0     | -    | -    | -     |
//!
//! Exactly one modifier must be held. With two or more held, or an unmapped combination
//! (e.g. LT+East), the press is swallowed ([`Shortcut::Ignored`]) instead of falling back to
//! the face button's normal action, so a sloppy chord never types the wrong thing.

/// A face button, named by position (Xbox A = South, B = East, X = West, Y = North).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    South,
    East,
    West,
    North,
}

/// Modifier buttons currently held.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub lb: bool,
    pub rb: bool,
    pub lt: bool,
    pub rt: bool,
}

impl Modifiers {
    fn count(&self) -> usize {
        [self.lb, self.rb, self.lt, self.rt]
            .iter()
            .filter(|&&held| held)
            .count()
    }
}

/// What a face-button press means given the held modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shortcut {
    /// No modifier held: use the button's normal pad action.
    Normal,
    /// Type this digit.
    Digit(u8),
    /// A modifier is held but the chord has no meaning: do nothing.
    Ignored,
}

/// Resolve a face-button press against the held modifiers.
pub fn resolve(mods: Modifiers, face: Face) -> Shortcut {
    match mods.count() {
        0 => return Shortcut::Normal,
        1 => {}
        _ => return Shortcut::Ignored,
    }
    let offset = match face {
        Face::South => 0,
        Face::East => 1,
        Face::West => 2,
        Face::North => 3,
    };
    if mods.lb {
        Shortcut::Digit(1 + offset)
    } else if mods.rb {
        Shortcut::Digit(5 + offset)
    } else if face == Face::South {
        Shortcut::Digit(if mods.lt { 9 } else { 0 })
    } else {
        Shortcut::Ignored
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FACES: [Face; 4] = [Face::South, Face::East, Face::West, Face::North];

    #[test]
    fn no_modifier_is_normal() {
        for f in FACES {
            assert_eq!(resolve(Modifiers::default(), f), Shortcut::Normal);
        }
    }

    #[test]
    fn lb_and_rb_rows() {
        let lb = Modifiers {
            lb: true,
            ..Default::default()
        };
        let rb = Modifiers {
            rb: true,
            ..Default::default()
        };
        let got_lb: Vec<_> = FACES.iter().map(|&f| resolve(lb, f)).collect();
        let got_rb: Vec<_> = FACES.iter().map(|&f| resolve(rb, f)).collect();
        assert_eq!(got_lb, (1..=4).map(Shortcut::Digit).collect::<Vec<_>>());
        assert_eq!(got_rb, (5..=8).map(Shortcut::Digit).collect::<Vec<_>>());
    }

    #[test]
    fn triggers_only_south() {
        let lt = Modifiers {
            lt: true,
            ..Default::default()
        };
        let rt = Modifiers {
            rt: true,
            ..Default::default()
        };
        assert_eq!(resolve(lt, Face::South), Shortcut::Digit(9));
        assert_eq!(resolve(rt, Face::South), Shortcut::Digit(0));
        assert_eq!(resolve(lt, Face::East), Shortcut::Ignored);
        assert_eq!(resolve(rt, Face::North), Shortcut::Ignored);
    }

    #[test]
    fn two_modifiers_are_ignored() {
        let both = Modifiers {
            lb: true,
            rb: true,
            ..Default::default()
        };
        assert_eq!(resolve(both, Face::South), Shortcut::Ignored);
    }
}
