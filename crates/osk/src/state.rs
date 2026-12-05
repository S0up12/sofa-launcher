//! Pure keyboard state: current page, focused key, shift/caps, and what each input types.

use crate::OskInput;
use crate::layout::{Direction, Focus, Key, KeyAction, Page, PageKind, letters_page, symbols_page};

/// Virtual-key code for Backspace (`VK_BACK`).
pub const VK_BACK: u16 = 0x08;
/// Virtual-key code for Enter (`VK_RETURN`).
pub const VK_RETURN: u16 = 0x0D;
/// Virtual-key code for Left arrow (`VK_LEFT`).
pub const VK_LEFT: u16 = 0x25;
/// Virtual-key code for Right arrow (`VK_RIGHT`).
pub const VK_RIGHT: u16 = 0x27;

/// What the keyboard wants done after an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOut {
    /// Type this character (sent as a Unicode keystroke).
    Text(char),
    /// Tap this virtual key (Backspace, Enter, Left, Right).
    Vk(u16),
    /// Hide the keyboard.
    Close,
}

/// Shift state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shift {
    #[default]
    Off,
    /// The next letter is uppercase, then shift turns off.
    OneShot,
    /// Every letter is uppercase until shift is pressed again.
    Caps,
}

impl Shift {
    /// State after pressing Shift: off -> one-shot -> caps lock -> off. A quick double press
    /// lands on caps lock because the second press happens while one-shot is still on.
    pub fn pressed(self) -> Self {
        match self {
            Self::Off => Self::OneShot,
            Self::OneShot => Self::Caps,
            Self::Caps => Self::Off,
        }
    }

    /// Whether letters are currently uppercase.
    pub fn is_on(self) -> bool {
        self != Self::Off
    }
}

/// A key's display label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    pub text: String,
    /// Draw with a symbol font (arrows, return, backspace glyphs).
    pub symbol: bool,
}

impl Label {
    fn text(s: impl Into<String>) -> Self {
        Self {
            text: s.into(),
            symbol: false,
        }
    }

    fn symbol(s: &str) -> Self {
        Self {
            text: s.into(),
            symbol: true,
        }
    }
}

/// Keyboard model: two pages, a focused key, and the shift state.
#[derive(Debug, Clone)]
pub struct OskState {
    letters: Page,
    symbols: Page,
    kind: PageKind,
    focus: Focus,
    shift: Shift,
}

impl Default for OskState {
    fn default() -> Self {
        Self::new()
    }
}

impl OskState {
    /// Letters page, focus on `q`, shift off.
    pub fn new() -> Self {
        Self {
            letters: letters_page(),
            symbols: symbols_page(),
            kind: PageKind::Letters,
            focus: Focus::new(1, 0),
            shift: Shift::Off,
        }
    }

    /// The page currently shown.
    pub fn page(&self) -> &Page {
        match self.kind {
            PageKind::Letters => &self.letters,
            PageKind::Symbols => &self.symbols,
        }
    }

    /// Which page is shown.
    pub fn page_kind(&self) -> PageKind {
        self.kind
    }

    /// The focused (gamepad-highlighted) key.
    pub fn focus(&self) -> Focus {
        self.focus
    }

    /// Current shift state.
    pub fn shift(&self) -> Shift {
        self.shift
    }

    /// Width in units shared by both pages (the window size does not change between pages).
    pub fn width_units(&self) -> f32 {
        self.letters.width().max(self.symbols.width())
    }

    /// Number of rows shared by both pages.
    pub fn row_count(&self) -> usize {
        self.letters.rows().len().max(self.symbols.rows().len())
    }

    /// Applies a controller input and returns what to type.
    pub fn apply(&mut self, input: OskInput) -> Vec<KeyOut> {
        match input {
            OskInput::Up => self.move_focus(Direction::Up),
            OskInput::Down => self.move_focus(Direction::Down),
            OskInput::Left => self.move_focus(Direction::Left),
            OskInput::Right => self.move_focus(Direction::Right),
            OskInput::Press => {
                if let Some(key) = self.page().key(self.focus).copied() {
                    return self.activate(key.action);
                }
            }
            OskInput::Backspace => return self.activate(KeyAction::Backspace),
            OskInput::Space => return self.activate(KeyAction::Space),
            OskInput::Shift => return self.activate(KeyAction::Shift),
            OskInput::Enter => return self.activate(KeyAction::Enter),
            OskInput::Symbols => return self.activate(KeyAction::Symbols),
            OskInput::Close => return self.activate(KeyAction::Close),
        }
        Vec::new()
    }

    /// Activates the key at `focus` (pointer click) and moves the focus there.
    pub fn press_at(&mut self, focus: Focus) -> Vec<KeyOut> {
        let Some(key) = self.page().key(focus).copied() else {
            return Vec::new();
        };
        self.focus = focus;
        self.activate(key.action)
    }

    /// Label for `key` given the current page and shift state.
    pub fn label(&self, key: &Key) -> Label {
        match key.action {
            KeyAction::Char(c) if self.shift.is_on() => {
                Label::text(c.to_uppercase().collect::<String>())
            }
            KeyAction::Char(c) => Label::text(c),
            KeyAction::Shift if self.shift == Shift::Caps => Label::symbol("\u{21EA}"),
            KeyAction::Shift => Label::symbol("\u{21E7}"),
            KeyAction::Symbols => Label::text(match self.kind {
                PageKind::Letters => "&123",
                PageKind::Symbols => "ABC",
            }),
            KeyAction::Space => Label::text("space"),
            KeyAction::Backspace => Label::symbol("\u{232B}"),
            KeyAction::Enter => Label::symbol("\u{21B5}"),
            KeyAction::Left => Label::symbol("\u{2190}"),
            KeyAction::Right => Label::symbol("\u{2192}"),
            KeyAction::Close => Label::symbol("\u{2715}"),
        }
    }

    fn move_focus(&mut self, dir: Direction) {
        self.focus = self.page().navigate(self.focus, dir);
    }

    fn activate(&mut self, action: KeyAction) -> Vec<KeyOut> {
        match action {
            KeyAction::Char(c) => self.type_char(c),
            KeyAction::Shift => {
                self.shift = self.shift.pressed();
                Vec::new()
            }
            KeyAction::Symbols => {
                self.switch_page();
                Vec::new()
            }
            KeyAction::Space => vec![KeyOut::Text(' ')],
            KeyAction::Backspace => vec![KeyOut::Vk(VK_BACK)],
            KeyAction::Enter => vec![KeyOut::Vk(VK_RETURN)],
            KeyAction::Left => vec![KeyOut::Vk(VK_LEFT)],
            KeyAction::Right => vec![KeyOut::Vk(VK_RIGHT)],
            KeyAction::Close => vec![KeyOut::Close],
        }
    }

    /// Types `c`; letters follow shift, and a one-shot shift is consumed by the next letter.
    fn type_char(&mut self, c: char) -> Vec<KeyOut> {
        if !c.is_alphabetic() || !self.shift.is_on() {
            return vec![KeyOut::Text(c)];
        }
        if self.shift == Shift::OneShot {
            self.shift = Shift::Off;
        }
        c.to_uppercase().map(KeyOut::Text).collect()
    }

    /// Switches page, keeping the row and moving to the key with the nearest centre.
    fn switch_page(&mut self) {
        let x = self.page().key_center(self.focus);
        self.kind = self.kind.toggled();
        let page = self.page();
        let row = page.clamp(self.focus).row;
        self.focus = x
            .and_then(|x| page.nearest_in_row(row, x))
            .unwrap_or_else(|| page.clamp(self.focus));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn focus_on(s: &mut OskState, action: KeyAction) {
        for (r, row) in s.page().rows().iter().enumerate() {
            for (c, k) in row.iter().enumerate() {
                if k.action == action {
                    s.focus = Focus::new(r, c);
                    return;
                }
            }
        }
        panic!("{action:?} not on page");
    }

    fn press(s: &mut OskState, action: KeyAction) -> Vec<KeyOut> {
        focus_on(s, action);
        s.apply(OskInput::Press)
    }

    #[test]
    fn press_types_focused_letter() {
        let mut s = OskState::new();
        assert_eq!(s.apply(OskInput::Press), vec![KeyOut::Text('q')]);
        s.apply(OskInput::Right);
        assert_eq!(s.apply(OskInput::Press), vec![KeyOut::Text('w')]);
    }

    #[test]
    fn one_shot_shift_uppercases_next_letter_only() {
        let mut s = OskState::new();
        assert!(s.apply(OskInput::Shift).is_empty());
        assert_eq!(s.shift(), Shift::OneShot);
        assert_eq!(press(&mut s, KeyAction::Char('h')), vec![KeyOut::Text('H')]);
        assert_eq!(s.shift(), Shift::Off);
        assert_eq!(press(&mut s, KeyAction::Char('i')), vec![KeyOut::Text('i')]);
    }

    #[test]
    fn one_shot_survives_non_letters() {
        let mut s = OskState::new();
        s.apply(OskInput::Shift);
        assert_eq!(press(&mut s, KeyAction::Char('1')), vec![KeyOut::Text('1')]);
        assert_eq!(s.apply(OskInput::Space), vec![KeyOut::Text(' ')]);
        assert_eq!(press(&mut s, KeyAction::Char('a')), vec![KeyOut::Text('A')]);
        assert_eq!(s.shift(), Shift::Off);
    }

    #[test]
    fn double_shift_is_caps_lock_until_pressed_again() {
        let mut s = OskState::new();
        s.apply(OskInput::Shift);
        press(&mut s, KeyAction::Shift); // second press via the on-screen key
        assert_eq!(s.shift(), Shift::Caps);
        assert_eq!(press(&mut s, KeyAction::Char('a')), vec![KeyOut::Text('A')]);
        assert_eq!(press(&mut s, KeyAction::Char('b')), vec![KeyOut::Text('B')]);
        s.apply(OskInput::Shift);
        assert_eq!(s.shift(), Shift::Off);
        assert_eq!(press(&mut s, KeyAction::Char('c')), vec![KeyOut::Text('c')]);
    }

    #[test]
    fn symbols_toggle_switches_pages() {
        let mut s = OskState::new();
        assert_eq!(s.page_kind(), PageKind::Letters);
        s.apply(OskInput::Symbols);
        assert_eq!(s.page_kind(), PageKind::Symbols);
        assert_eq!(press(&mut s, KeyAction::Char('@')), vec![KeyOut::Text('@')]);
        press(&mut s, KeyAction::Symbols);
        assert_eq!(s.page_kind(), PageKind::Letters);
    }

    #[test]
    fn page_switch_keeps_focus_valid_and_in_row() {
        let mut s = OskState::new();
        focus_on(&mut s, KeyAction::Char('l')); // last key of a 9-key row
        let row = s.focus().row;
        s.apply(OskInput::Symbols);
        assert_eq!(s.focus().row, row);
        assert!(s.page().key(s.focus()).is_some());
    }

    #[test]
    fn control_keys_emit_vks_and_close() {
        let mut s = OskState::new();
        assert_eq!(s.apply(OskInput::Backspace), vec![KeyOut::Vk(VK_BACK)]);
        assert_eq!(s.apply(OskInput::Enter), vec![KeyOut::Vk(VK_RETURN)]);
        assert_eq!(press(&mut s, KeyAction::Left), vec![KeyOut::Vk(VK_LEFT)]);
        assert_eq!(press(&mut s, KeyAction::Right), vec![KeyOut::Vk(VK_RIGHT)]);
        assert_eq!(press(&mut s, KeyAction::Space), vec![KeyOut::Text(' ')]);
        assert_eq!(s.apply(OskInput::Close), vec![KeyOut::Close]);
        assert_eq!(press(&mut s, KeyAction::Close), vec![KeyOut::Close]);
    }

    #[test]
    fn navigation_emits_nothing() {
        let mut s = OskState::new();
        for i in [
            OskInput::Up,
            OskInput::Down,
            OskInput::Left,
            OskInput::Right,
        ] {
            assert!(s.apply(i).is_empty());
        }
    }

    #[test]
    fn press_at_moves_focus_and_ignores_misses() {
        let mut s = OskState::new();
        assert_eq!(s.press_at(Focus::new(0, 4)), vec![KeyOut::Text('5')]);
        assert_eq!(s.focus(), Focus::new(0, 4));
        assert!(s.press_at(Focus::new(9, 9)).is_empty());
        assert_eq!(s.focus(), Focus::new(0, 4));
    }

    #[test]
    fn labels_follow_shift_and_page() {
        let mut s = OskState::new();
        let q = Key::char('q');
        assert_eq!(s.label(&q).text, "q");
        s.apply(OskInput::Shift);
        assert_eq!(s.label(&q).text, "Q");
        let sym = Key::new(KeyAction::Symbols, 1.5);
        assert_eq!(s.label(&sym).text, "&123");
        s.apply(OskInput::Symbols);
        assert_eq!(s.label(&sym).text, "ABC");
        assert!(s.label(&Key::new(KeyAction::Enter, 1.0)).symbol);
    }

    #[test]
    fn vk_constants_match_win32() {
        use windows::Win32::UI::Input::KeyboardAndMouse as km;
        assert_eq!(VK_BACK, km::VK_BACK.0);
        assert_eq!(VK_RETURN, km::VK_RETURN.0);
        assert_eq!(VK_LEFT, km::VK_LEFT.0);
        assert_eq!(VK_RIGHT, km::VK_RIGHT.0);
    }
}
