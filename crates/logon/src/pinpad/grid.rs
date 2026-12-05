//! PIN pad grid model: a 3x4 keypad and the focus movement rules.
//!
//! Layout:
//! ```text
//! 1 2 3
//! 4 5 6
//! 7 8 9
//! ⌫ 0 ✓
//! ```
//! Movement rules: Left/Right wrap within the row (3 -> 1), Up/Down clamp at the top and
//! bottom rows (no wrap, so the user can't overshoot from 2 to ✓ by accident).

/// One key on the pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A digit 0-9.
    Digit(u8),
    /// Delete the last digit.
    Backspace,
    /// Submit the PIN.
    Submit,
}

/// A navigation direction (D-pad or left stick).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

/// Number of columns.
pub const COLS: usize = 3;
/// Number of rows.
pub const ROWS: usize = 4;

/// The keypad layout, row-major.
pub const LAYOUT: [[Key; COLS]; ROWS] = [
    [Key::Digit(1), Key::Digit(2), Key::Digit(3)],
    [Key::Digit(4), Key::Digit(5), Key::Digit(6)],
    [Key::Digit(7), Key::Digit(8), Key::Digit(9)],
    [Key::Backspace, Key::Digit(0), Key::Submit],
];

/// Focus position on the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grid {
    row: usize,
    col: usize,
}

impl Default for Grid {
    /// Focus starts on `5`, the centre, which minimises moves to any digit.
    fn default() -> Self {
        Self { row: 1, col: 1 }
    }
}

impl Grid {
    /// Current focus as `(row, col)`.
    pub fn focus(&self) -> (usize, usize) {
        (self.row, self.col)
    }

    /// The focused key.
    pub fn focused(&self) -> Key {
        LAYOUT[self.row][self.col]
    }

    /// Move the focus one step in `dir` (horizontal wrap, vertical clamp).
    pub fn step(&mut self, dir: Dir) {
        match dir {
            Dir::Left => self.col = (self.col + COLS - 1) % COLS,
            Dir::Right => self.col = (self.col + 1) % COLS,
            Dir::Up => self.row = self.row.saturating_sub(1),
            Dir::Down => self.row = (self.row + 1).min(ROWS - 1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_on_five() {
        assert_eq!(Grid::default().focused(), Key::Digit(5));
    }

    #[test]
    fn horizontal_wraps_within_row() {
        let mut g = Grid::default();
        g.step(Dir::Right);
        assert_eq!(g.focused(), Key::Digit(6));
        g.step(Dir::Right);
        assert_eq!(g.focused(), Key::Digit(4));
        g.step(Dir::Left);
        assert_eq!(g.focused(), Key::Digit(6));
    }

    #[test]
    fn vertical_clamps() {
        let mut g = Grid::default();
        g.step(Dir::Up);
        g.step(Dir::Up);
        g.step(Dir::Up);
        assert_eq!(g.focused(), Key::Digit(2));
        for _ in 0..6 {
            g.step(Dir::Down);
        }
        assert_eq!(g.focused(), Key::Digit(0));
        g.step(Dir::Left);
        assert_eq!(g.focused(), Key::Backspace);
        g.step(Dir::Left);
        assert_eq!(g.focused(), Key::Submit);
    }

    #[test]
    fn every_digit_appears_once() {
        let mut seen = [0u8; 10];
        for row in LAYOUT {
            for key in row {
                if let Key::Digit(d) = key {
                    seen[d as usize] += 1;
                }
            }
        }
        assert!(seen.iter().all(|&n| n == 1));
    }
}
