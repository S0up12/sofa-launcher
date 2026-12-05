//! Pure keyboard layout: pages, rows and keys measured in width units, plus focus navigation.
//!
//! A key is one unit tall; its width is given in units so rows can be uneven. Every row is
//! centred horizontally within the page width (the widest row), which gives the usual staggered
//! look. Nothing here touches Win32.

/// What a key does when it is activated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    /// Types this character. Letters follow the shift state.
    Char(char),
    /// One-shot shift; pressed again while shifted turns on caps lock.
    Shift,
    /// Switches between the letters and symbols pages.
    Symbols,
    Space,
    Backspace,
    Enter,
    Left,
    Right,
    /// Hides the keyboard.
    Close,
}

/// One key: an action and a width in units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    pub action: KeyAction,
    pub width: f32,
}

impl Key {
    /// A key of the given width.
    pub const fn new(action: KeyAction, width: f32) -> Self {
        Self { action, width }
    }

    /// A one-unit character key.
    pub const fn char(c: char) -> Self {
        Self::new(KeyAction::Char(c), 1.0)
    }
}

/// Position of a key on a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Focus {
    pub row: usize,
    pub col: usize,
}

impl Focus {
    /// Focus at `row`, `col`.
    pub const fn new(row: usize, col: usize) -> Self {
        Self { row, col }
    }
}

/// Which page is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageKind {
    #[default]
    Letters,
    Symbols,
}

impl PageKind {
    /// The other page.
    pub fn toggled(self) -> Self {
        match self {
            Self::Letters => Self::Symbols,
            Self::Symbols => Self::Letters,
        }
    }
}

/// Direction for focus movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

/// A page of keys, top row first. Rows are never empty.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    rows: Vec<Vec<Key>>,
}

impl Page {
    /// Builds a page from rows, dropping empty rows.
    pub fn new(rows: Vec<Vec<Key>>) -> Self {
        Self {
            rows: rows.into_iter().filter(|r| !r.is_empty()).collect(),
        }
    }

    /// All rows, top first.
    pub fn rows(&self) -> &[Vec<Key>] {
        &self.rows
    }

    /// The key at `focus`, if it exists.
    pub fn key(&self, focus: Focus) -> Option<&Key> {
        self.rows.get(focus.row)?.get(focus.col)
    }

    /// Width of one row in units.
    pub fn row_width(&self, row: usize) -> f32 {
        self.rows
            .get(row)
            .map_or(0.0, |r| r.iter().map(|k| k.width).sum())
    }

    /// Page width in units: the widest row.
    pub fn width(&self) -> f32 {
        (0..self.rows.len())
            .map(|r| self.row_width(r))
            .fold(0.0, f32::max)
    }

    /// Left edge of a row in units (rows are centred within the page width).
    pub fn row_offset(&self, row: usize) -> f32 {
        (self.width() - self.row_width(row)) / 2.0
    }

    /// Left edge and width of a key in units, or `None` if it does not exist.
    pub fn key_span(&self, focus: Focus) -> Option<(f32, f32)> {
        let row = self.rows.get(focus.row)?;
        let key = row.get(focus.col)?;
        let before: f32 = row[..focus.col].iter().map(|k| k.width).sum();
        Some((self.row_offset(focus.row) + before, key.width))
    }

    /// Horizontal centre of a key in units.
    pub fn key_center(&self, focus: Focus) -> Option<f32> {
        self.key_span(focus).map(|(x, w)| x + w / 2.0)
    }

    /// The key in `row` whose centre is nearest to `x` (leftmost wins a tie).
    pub fn nearest_in_row(&self, row: usize, x: f32) -> Option<Focus> {
        let keys = self.rows.get(row)?;
        let mut best: Option<(Focus, f32)> = None;
        for col in 0..keys.len() {
            let f = Focus::new(row, col);
            let Some(c) = self.key_center(f) else {
                continue;
            };
            let d = (c - x).abs();
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((f, d));
            }
        }
        best.map(|(f, _)| f)
    }

    /// The key under the point (`x`, `y`) in units, if any.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Focus> {
        if y < 0.0 || x < 0.0 {
            return None;
        }
        let row = y as usize;
        let keys = self.rows.get(row)?;
        let mut left = self.row_offset(row);
        for (col, key) in keys.iter().enumerate() {
            if x >= left && x < left + key.width {
                return Some(Focus::new(row, col));
            }
            left += key.width;
        }
        None
    }

    /// Clamps a focus onto this page (nearest valid row, then nearest column by centre).
    pub fn clamp(&self, focus: Focus) -> Focus {
        if self.key(focus).is_some() {
            return focus;
        }
        let row = focus.row.min(self.rows.len().saturating_sub(1));
        let col = focus
            .col
            .min(self.rows.get(row).map_or(0, |r| r.len().saturating_sub(1)));
        Focus::new(row, col)
    }

    /// Moves `focus` one step. Left/right wrap within the row; up/down go to the key in the
    /// adjacent row whose centre is nearest and stay put at the top and bottom edges.
    pub fn navigate(&self, focus: Focus, dir: Direction) -> Focus {
        let focus = self.clamp(focus);
        let Some(row) = self.rows.get(focus.row) else {
            return focus;
        };
        let len = row.len();
        match dir {
            Direction::Left => Focus::new(focus.row, (focus.col + len - 1) % len),
            Direction::Right => Focus::new(focus.row, (focus.col + 1) % len),
            Direction::Up | Direction::Down => {
                let target = match dir {
                    Direction::Up => focus.row.checked_sub(1),
                    _ => Some(focus.row + 1).filter(|r| *r < self.rows.len()),
                };
                let (Some(target), Some(x)) = (target, self.key_center(focus)) else {
                    return focus;
                };
                self.nearest_in_row(target, x).unwrap_or(focus)
            }
        }
    }
}

/// The bottom row shared by both pages (the Symbols key's label depends on the page).
/// The arrows sit left of Space so Space lands under the middle of the letter rows.
fn bottom_row() -> Vec<Key> {
    vec![
        Key::new(KeyAction::Symbols, 1.5),
        Key::new(KeyAction::Left, 1.0),
        Key::new(KeyAction::Right, 1.0),
        Key::new(KeyAction::Space, 4.0),
        Key::new(KeyAction::Backspace, 1.5),
        Key::new(KeyAction::Enter, 1.5),
        Key::new(KeyAction::Close, 1.0),
    ]
}

fn chars(s: &str) -> Vec<Key> {
    s.chars().map(Key::char).collect()
}

/// Letters page: number row, QWERTY, shift on the left of the bottom letter row.
pub fn letters_page() -> Page {
    let mut zrow = vec![Key::new(KeyAction::Shift, 1.5)];
    zrow.extend(chars("zxcvbnm,."));
    Page::new(vec![
        chars("1234567890"),
        chars("qwertyuiop"),
        chars("asdfghjkl"),
        zrow,
        bottom_row(),
    ])
}

/// Symbols page: number row plus common punctuation.
pub fn symbols_page() -> Page {
    Page::new(vec![
        chars("1234567890"),
        chars("@#$%&*()-_"),
        chars("=+[]{};:'\""),
        chars(",./?!~`<>\\"),
        bottom_row(),
    ])
}

/// The page for `kind`.
pub fn page(kind: PageKind) -> Page {
    match kind {
        PageKind::Letters => letters_page(),
        PageKind::Symbols => symbols_page(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_actions(p: &Page) -> Vec<KeyAction> {
        p.rows().iter().flatten().map(|k| k.action).collect()
    }

    fn find(p: &Page, action: KeyAction) -> Focus {
        for (r, row) in p.rows().iter().enumerate() {
            for (c, k) in row.iter().enumerate() {
                if k.action == action {
                    return Focus::new(r, c);
                }
            }
        }
        panic!("{action:?} not on page");
    }

    #[test]
    fn letters_has_number_row_then_qwerty() {
        let p = letters_page();
        let row0: String = p.rows()[0]
            .iter()
            .map(|k| match k.action {
                KeyAction::Char(c) => c,
                _ => '?',
            })
            .collect();
        assert_eq!(row0, "1234567890");
        assert_eq!(
            p.key(Focus::new(1, 0)).map(|k| k.action),
            Some(KeyAction::Char('q'))
        );
        for c in 'a'..='z' {
            assert!(all_actions(&p).contains(&KeyAction::Char(c)), "missing {c}");
        }
        assert!(all_actions(&p).contains(&KeyAction::Shift));
    }

    #[test]
    fn symbols_has_required_punctuation() {
        let p = symbols_page();
        for c in "@#$%&*()-_=+[]{};:'\",./?!~`".chars() {
            assert!(all_actions(&p).contains(&KeyAction::Char(c)), "missing {c}");
        }
    }

    #[test]
    fn bottom_row_has_controls_and_wide_space() {
        for p in [letters_page(), symbols_page()] {
            let bottom = p.rows().last().cloned().unwrap_or_default();
            let actions: Vec<_> = bottom.iter().map(|k| k.action).collect();
            assert_eq!(
                actions,
                vec![
                    KeyAction::Symbols,
                    KeyAction::Left,
                    KeyAction::Right,
                    KeyAction::Space,
                    KeyAction::Backspace,
                    KeyAction::Enter,
                    KeyAction::Close
                ]
            );
            let space = bottom.iter().find(|k| k.action == KeyAction::Space);
            assert!(space.is_some_and(|k| k.width >= 3.0));
            let centre = p.key_center(find(&p, KeyAction::Space)).unwrap_or_default();
            assert!(
                (centre - p.width() / 2.0).abs() <= 0.5,
                "space centre {centre}"
            );
        }
    }

    #[test]
    fn pages_share_shape_so_switching_keeps_size() {
        let (l, s) = (letters_page(), symbols_page());
        assert_eq!(l.rows().len(), s.rows().len());
        assert_eq!(l.width(), s.width());
    }

    #[test]
    fn left_right_wrap_within_row() {
        let p = letters_page();
        let q = Focus::new(1, 0);
        assert_eq!(p.navigate(q, Direction::Left), Focus::new(1, 9));
        assert_eq!(p.navigate(Focus::new(1, 9), Direction::Right), q);
        assert_eq!(p.navigate(q, Direction::Right), Focus::new(1, 1));
    }

    #[test]
    fn up_down_pick_nearest_centre() {
        // Row 0: four 1-wide keys (centres 0.5..3.5). Row 1: 1, 2, 1 (centres 0.5, 2.0, 3.5).
        let k = |w| Key::new(KeyAction::Space, w);
        let p = Page::new(vec![vec![k(1.0); 4], vec![k(1.0), k(2.0), k(1.0)]]);
        assert_eq!(
            p.navigate(Focus::new(0, 0), Direction::Down),
            Focus::new(1, 0)
        );
        assert_eq!(
            p.navigate(Focus::new(0, 1), Direction::Down),
            Focus::new(1, 1)
        );
        assert_eq!(
            p.navigate(Focus::new(0, 2), Direction::Down),
            Focus::new(1, 1)
        );
        assert_eq!(
            p.navigate(Focus::new(0, 3), Direction::Down),
            Focus::new(1, 2)
        );
        assert_eq!(
            p.navigate(Focus::new(1, 1), Direction::Up),
            Focus::new(0, 1)
        );
        assert_eq!(
            p.navigate(Focus::new(1, 2), Direction::Up),
            Focus::new(0, 3)
        );
    }

    #[test]
    fn up_down_respect_row_centering() {
        // Row 1 is two units narrower, so it is shifted right by one unit.
        let k = |w| Key::new(KeyAction::Space, w);
        let p = Page::new(vec![vec![k(1.0); 4], vec![k(1.0); 2]]);
        assert_eq!(p.row_offset(1), 1.0);
        assert_eq!(
            p.navigate(Focus::new(0, 0), Direction::Down),
            Focus::new(1, 0)
        );
        assert_eq!(
            p.navigate(Focus::new(0, 3), Direction::Down),
            Focus::new(1, 1)
        );
        assert_eq!(
            p.navigate(Focus::new(1, 0), Direction::Up),
            Focus::new(0, 1)
        );
    }

    #[test]
    fn up_down_stop_at_edges() {
        let p = letters_page();
        let one = Focus::new(0, 0);
        assert_eq!(p.navigate(one, Direction::Up), one);
        let close = find(&p, KeyAction::Close);
        assert_eq!(p.navigate(close, Direction::Down), close);
    }

    #[test]
    fn real_layout_vertical_moves() {
        let p = letters_page();
        assert_eq!(
            p.navigate(Focus::new(1, 0), Direction::Up),
            Focus::new(0, 0)
        );
        // From 'b' (middle of the z row) down lands on Space.
        let b = find(&p, KeyAction::Char('b'));
        let space = find(&p, KeyAction::Space);
        assert_eq!(p.navigate(b, Direction::Down), space);
        // From Space up lands back in the middle of the z row.
        let up = p.navigate(space, Direction::Up);
        assert_eq!(up.row, b.row);
        assert!(matches!(
            p.key(up).map(|k| k.action),
            Some(KeyAction::Char(_))
        ));
    }

    #[test]
    fn hit_test_finds_keys_and_misses_gaps() {
        let p = letters_page();
        assert_eq!(p.hit_test(0.75, 0.5), Some(Focus::new(0, 0)));
        let (x, w) = p.key_span(Focus::new(4, 1)).unwrap_or_default();
        assert_eq!(p.hit_test(x + w / 2.0, 4.5), Some(Focus::new(4, 1)));
        assert_eq!(p.hit_test(0.1, 0.5), None); // row 0 is centred, so the far left is empty
        assert_eq!(p.hit_test(1.0, 9.0), None);
        assert_eq!(p.hit_test(-1.0, 0.5), None);
    }

    #[test]
    fn clamp_pulls_focus_onto_page() {
        let p = letters_page();
        assert_eq!(p.clamp(Focus::new(2, 9)), Focus::new(2, 8));
        assert_eq!(p.clamp(Focus::new(99, 0)), Focus::new(4, 0));
    }
}
