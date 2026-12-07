//! Key chord parsing: `"Alt+Tab"`, `"Win+Alt+R"`, `"Ctrl+Shift+Tab"`, `"F15"` -> virtual-key codes.
//!
//! Names are case-insensitive and separated by `+` (spaces around names are ignored). The
//! result lists modifiers first (in the order written), then the other keys in the order
//! written. Use `Plus` for the `+` key itself.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

/// Why a chord string could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyParseError {
    #[error("empty key chord")]
    Empty,
    #[error("key chord {chord:?} has an empty key name (use \"Plus\" for the + key)")]
    EmptyName { chord: String },
    #[error(
        "unknown key {name:?} in chord {chord:?}; use names like Ctrl, Shift, Alt, Win, Escape, \
         Tab, Enter, Space, Backspace, Delete, Home, End, PageUp, PageDown, Up, Down, Left, Right, \
         F1..F24, A..Z, 0..9, Numpad0..Numpad9, VolumeUp, MediaPlayPause"
    )]
    Unknown { name: String, chord: String },
    #[error("key {name:?} appears twice in chord {chord:?}")]
    Duplicate { name: String, chord: String },
}

/// Parse a chord into virtual-key codes, modifiers first.
pub fn parse_chord(chord: &str) -> Result<Vec<u16>, KeyParseError> {
    if chord.trim().is_empty() {
        return Err(KeyParseError::Empty);
    }
    let mut modifiers = Vec::new();
    let mut keys = Vec::new();
    for part in chord.split('+') {
        let name = part.trim();
        if name.is_empty() {
            return Err(KeyParseError::EmptyName {
                chord: chord.to_owned(),
            });
        }
        let vk = key_from_name(name).ok_or_else(|| KeyParseError::Unknown {
            name: name.to_owned(),
            chord: chord.to_owned(),
        })?;
        if modifiers.contains(&vk) || keys.contains(&vk) {
            return Err(KeyParseError::Duplicate {
                name: name.to_owned(),
                chord: chord.to_owned(),
            });
        }
        if is_modifier(vk) {
            modifiers.push(vk);
        } else {
            keys.push(vk);
        }
    }
    modifiers.extend(keys);
    Ok(modifiers)
}

/// Virtual-key code for one key name (case-insensitive), or `None`.
pub fn key_from_name(name: &str) -> Option<u16> {
    let lower = name.trim().to_ascii_lowercase();
    let bytes = lower.as_bytes();

    // Single letter or digit.
    if bytes.len() == 1 {
        let c = bytes[0];
        if c.is_ascii_lowercase() {
            return Some(u16::from(c.to_ascii_uppercase()));
        }
        if c.is_ascii_digit() {
            return Some(u16::from(c));
        }
    }
    // F1..F24.
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u16>().ok())
        && (1..=24).contains(&n)
    {
        return Some(VK_F1.0 + n - 1);
    }
    // Numpad0..Numpad9 / Num0..Num9.
    if let Some(n) = lower
        .strip_prefix("numpad")
        .or_else(|| lower.strip_prefix("num"))
        .and_then(|n| n.parse::<u16>().ok())
        && n <= 9
    {
        return Some(VK_NUMPAD0.0 + n);
    }

    let vk = match lower.as_str() {
        "ctrl" | "control" | "lctrl" => VK_CONTROL,
        "rctrl" => VK_RCONTROL,
        "shift" | "lshift" => VK_SHIFT,
        "rshift" => VK_RSHIFT,
        "alt" | "lalt" | "menu" => VK_MENU,
        "ralt" | "altgr" => VK_RMENU,
        "win" | "windows" | "lwin" | "super" | "meta" => VK_LWIN,
        "rwin" => VK_RWIN,
        "esc" | "escape" => VK_ESCAPE,
        "tab" => VK_TAB,
        "enter" | "return" => VK_RETURN,
        "space" | "spacebar" => VK_SPACE,
        "backspace" | "back" => VK_BACK,
        "delete" | "del" => VK_DELETE,
        "insert" | "ins" => VK_INSERT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" | "pgup" => VK_PRIOR,
        "pagedown" | "pgdn" => VK_NEXT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "capslock" => VK_CAPITAL,
        "numlock" => VK_NUMLOCK,
        "scrolllock" => VK_SCROLL,
        "printscreen" | "prtsc" | "print" => VK_SNAPSHOT,
        "pause" | "break" => VK_PAUSE,
        "apps" | "contextmenu" => VK_APPS,
        "volumeup" | "volup" => VK_VOLUME_UP,
        "volumedown" | "voldown" => VK_VOLUME_DOWN,
        "volumemute" | "mute" => VK_VOLUME_MUTE,
        "mediaplaypause" | "playpause" => VK_MEDIA_PLAY_PAUSE,
        "medianext" | "nexttrack" => VK_MEDIA_NEXT_TRACK,
        "mediaprev" | "mediaprevious" | "prevtrack" => VK_MEDIA_PREV_TRACK,
        "mediastop" => VK_MEDIA_STOP,
        "browserback" => VK_BROWSER_BACK,
        "browserforward" => VK_BROWSER_FORWARD,
        "browserhome" => VK_BROWSER_HOME,
        "plus" => VK_OEM_PLUS,
        "minus" => VK_OEM_MINUS,
        "equal" => VK_OEM_PLUS,
        "semicolon" => VK_OEM_1,
        "slash" => VK_OEM_2,
        "backquote" => VK_OEM_3,
        "lbracket" => VK_OEM_4,
        "backslash" => VK_OEM_5,
        "rbracket" => VK_OEM_6,
        "apostrophe" => VK_OEM_7,
        "comma" => VK_OEM_COMMA,
        "period" => VK_OEM_PERIOD,
        _ => return None,
    };
    Some(vk.0)
}

/// Ctrl, Shift, Alt or Win (either side).
pub fn is_modifier(vk: u16) -> bool {
    [
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_SHIFT,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
        VK_LWIN,
        VK_RWIN,
    ]
    .iter()
    .any(|m| m.0 == vk)
}

/// Keys that need `KEYEVENTF_EXTENDEDKEY` when injected (their scan code has the E0 prefix),
/// otherwise e.g. arrows arrive as numpad keys.
pub fn is_extended(vk: u16) -> bool {
    [
        VK_UP,
        VK_DOWN,
        VK_LEFT,
        VK_RIGHT,
        VK_INSERT,
        VK_DELETE,
        VK_HOME,
        VK_END,
        VK_PRIOR,
        VK_NEXT,
        VK_LWIN,
        VK_RWIN,
        VK_APPS,
        VK_RCONTROL,
        VK_RMENU,
        VK_NUMLOCK,
        VK_DIVIDE,
        VK_SNAPSHOT,
        VK_CANCEL,
        VK_VOLUME_UP,
        VK_VOLUME_DOWN,
        VK_VOLUME_MUTE,
        VK_MEDIA_PLAY_PAUSE,
        VK_MEDIA_NEXT_TRACK,
        VK_MEDIA_PREV_TRACK,
        VK_MEDIA_STOP,
        VK_BROWSER_BACK,
        VK_BROWSER_FORWARD,
        VK_BROWSER_HOME,
    ]
    .iter()
    .any(|k| k.0 == vk)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_keys() {
        assert_eq!(parse_chord("Escape").unwrap(), [VK_ESCAPE.0]);
        assert_eq!(parse_chord("Up").unwrap(), [VK_UP.0]);
        assert_eq!(parse_chord("F15").unwrap(), [VK_F15.0]);
        assert_eq!(parse_chord("F1").unwrap(), [VK_F1.0]);
        assert_eq!(parse_chord("F24").unwrap(), [VK_F24.0]);
        assert_eq!(parse_chord("Win").unwrap(), [VK_LWIN.0]);
        assert_eq!(parse_chord("a").unwrap(), [u16::from(b'A')]);
        assert_eq!(parse_chord("7").unwrap(), [u16::from(b'7')]);
        assert_eq!(parse_chord("Numpad3").unwrap(), [VK_NUMPAD3.0]);
    }

    #[test]
    fn chords_put_modifiers_first() {
        assert_eq!(parse_chord("Alt+Tab").unwrap(), [VK_MENU.0, VK_TAB.0]);
        assert_eq!(
            parse_chord("Win+Alt+R").unwrap(),
            [VK_LWIN.0, VK_MENU.0, u16::from(b'R')]
        );
        assert_eq!(
            parse_chord("Ctrl+Shift+Tab").unwrap(),
            [VK_CONTROL.0, VK_SHIFT.0, VK_TAB.0]
        );
        assert_eq!(parse_chord("Tab+Alt").unwrap(), [VK_MENU.0, VK_TAB.0]);
    }

    #[test]
    fn case_and_spaces_ignored() {
        assert_eq!(parse_chord(" alt + TAB ").unwrap(), [VK_MENU.0, VK_TAB.0]);
        assert_eq!(parse_chord("ESC").unwrap(), [VK_ESCAPE.0]);
        assert_eq!(
            parse_chord("ctrl+plus").unwrap(),
            [VK_CONTROL.0, VK_OEM_PLUS.0]
        );
    }

    #[test]
    fn errors() {
        assert_eq!(parse_chord(""), Err(KeyParseError::Empty));
        assert_eq!(parse_chord("   "), Err(KeyParseError::Empty));
        assert!(matches!(
            parse_chord("Alt+"),
            Err(KeyParseError::EmptyName { .. })
        ));
        let err = parse_chord("Ctrl+Banana").unwrap_err();
        assert!(matches!(&err, KeyParseError::Unknown { name, .. } if name == "Banana"));
        assert!(err.to_string().contains("Banana"));
        assert!(matches!(
            parse_chord("Alt+alt"),
            Err(KeyParseError::Duplicate { .. })
        ));
        assert!(parse_chord("F0").is_err());
        assert!(parse_chord("F25").is_err());
        assert!(parse_chord("Numpad10").is_err());
    }

    #[test]
    fn modifier_and_extended_flags() {
        assert!(is_modifier(VK_LWIN.0));
        assert!(is_modifier(VK_SHIFT.0));
        assert!(!is_modifier(VK_TAB.0));
        assert!(is_extended(VK_UP.0));
        assert!(is_extended(VK_LWIN.0));
        assert!(is_extended(VK_DELETE.0));
        assert!(!is_extended(VK_ESCAPE.0));
        assert!(!is_extended(u16::from(b'A')));
    }
}
