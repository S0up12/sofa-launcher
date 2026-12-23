//! Private window messages the handle posts to the UI thread, and the `OskInput` wire code.

use sofa_core::settings::PadStyle;
use windows::Win32::UI::WindowsAndMessaging::WM_APP;

use crate::OskInput;

/// Show the keyboard; `wParam` is the text field to stay clear of ([`encode_field`]) or 0.
pub const WM_OSK_SHOW: u32 = WM_APP + 1;
/// Hide the keyboard.
pub const WM_OSK_HIDE: u32 = WM_APP + 2;
/// Toggle visibility.
pub const WM_OSK_TOGGLE: u32 = WM_APP + 3;
/// Gamepad input; `wParam` is [`encode`]d.
pub const WM_OSK_INPUT: u32 = WM_APP + 4;
/// Which controller buttons to draw; `wParam` is the `PadStyle`'s place in [`PADS`].
pub const WM_OSK_PAD: u32 = WM_APP + 5;

pub const PADS: [PadStyle; 4] = [
    PadStyle::Xbox,
    PadStyle::Playstation,
    PadStyle::Nintendo,
    PadStyle::SteamDeck,
];

/// A field's top and bottom in one `wParam`.
pub fn encode_field(top: i32, bottom: i32) -> usize {
    ((u64::from(top as u32) << 32) | u64::from(bottom as u32)) as usize
}

/// The top and bottom of [`encode_field`]; `None` for 0.
pub fn decode_field(wparam: usize) -> Option<(i32, i32)> {
    let field = wparam as u64;
    (field != 0).then_some(((field >> 32) as i32, field as i32))
}

const ORDER: [OskInput; 11] = [
    OskInput::Up,
    OskInput::Down,
    OskInput::Left,
    OskInput::Right,
    OskInput::Press,
    OskInput::Backspace,
    OskInput::Space,
    OskInput::Shift,
    OskInput::Enter,
    OskInput::Symbols,
    OskInput::Close,
];

/// `OskInput` -> `wParam` (an exhaustive match, so a new variant fails to compile here).
pub fn encode(input: OskInput) -> usize {
    match input {
        OskInput::Up => 0,
        OskInput::Down => 1,
        OskInput::Left => 2,
        OskInput::Right => 3,
        OskInput::Press => 4,
        OskInput::Backspace => 5,
        OskInput::Space => 6,
        OskInput::Shift => 7,
        OskInput::Enter => 8,
        OskInput::Symbols => 9,
        OskInput::Close => 10,
    }
}

/// `wParam` -> `OskInput`, `None` for unknown codes.
pub fn decode(code: usize) -> Option<OskInput> {
    ORDER.get(code).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_input_round_trips() {
        for i in ORDER {
            assert_eq!(decode(encode(i)), Some(i));
        }
        assert_eq!(decode(ORDER.len()), None);
    }

    #[test]
    fn codes_are_distinct() {
        let mut codes: Vec<_> = ORDER.iter().map(|i| encode(*i)).collect();
        codes.dedup();
        assert_eq!(codes.len(), ORDER.len());
    }
}
