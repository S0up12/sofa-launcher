//! Turning [`KeyOut`]s into `SendInput` keystrokes for the foreground app.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MapVirtualKeyW, SendInput, VIRTUAL_KEY,
};

use crate::state::{KeyOut, VK_LEFT, VK_RIGHT};

/// One keyboard event, before conversion to a Win32 `INPUT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    /// A UTF-16 code unit sent with `KEYEVENTF_UNICODE`.
    Unicode { unit: u16, up: bool },
    /// A virtual key; `extended` for keys like the arrows that live on the extended block.
    Vk { vk: u16, extended: bool, up: bool },
}

/// Keyboard events for a list of outputs. `Close` produces none.
///
/// A character outside the BMP becomes a surrogate pair: both units go down, then both up,
/// so the target receives the high and low surrogate as consecutive `WM_CHAR`s.
pub fn events(outs: &[KeyOut]) -> Vec<KeyEvent> {
    let mut ev = Vec::new();
    for out in outs {
        match *out {
            KeyOut::Text(c) => {
                let mut buf = [0u16; 2];
                let units = c.encode_utf16(&mut buf);
                ev.extend(
                    units
                        .iter()
                        .map(|&unit| KeyEvent::Unicode { unit, up: false }),
                );
                ev.extend(
                    units
                        .iter()
                        .map(|&unit| KeyEvent::Unicode { unit, up: true }),
                );
            }
            KeyOut::Vk(vk) => {
                let extended = matches!(vk, VK_LEFT | VK_RIGHT);
                ev.push(KeyEvent::Vk {
                    vk,
                    extended,
                    up: false,
                });
                ev.push(KeyEvent::Vk {
                    vk,
                    extended,
                    up: true,
                });
            }
            KeyOut::Close => {}
        }
    }
    ev
}

fn to_input(e: KeyEvent) -> INPUT {
    let ki = match e {
        KeyEvent::Unicode { unit, up } => KEYBDINPUT {
            wVk: VIRTUAL_KEY(0),
            wScan: unit,
            dwFlags: KEYEVENTF_UNICODE
                | if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
            time: 0,
            dwExtraInfo: 0,
        },
        KeyEvent::Vk { vk, extended, up } => {
            let mut flags = KEYBD_EVENT_FLAGS(0);
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            if up {
                flags |= KEYEVENTF_KEYUP;
            }
            // SAFETY: MapVirtualKeyW has no preconditions; it only reads the keyboard layout.
            let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) };
            KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: u16::try_from(scan).unwrap_or(0),
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            }
        }
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    }
}

/// Injects `outs` into the foreground window in one `SendInput` call.
///
/// Returns the number of events injected; fewer than requested usually means UIPI blocked
/// the input (the foreground app runs elevated) or the desktop is locked.
pub fn send(outs: &[KeyOut]) -> usize {
    let inputs: Vec<INPUT> = events(outs).into_iter().map(to_input).collect();
    if inputs.is_empty() {
        return 0;
    }
    let size = i32::try_from(size_of::<INPUT>()).unwrap_or(i32::MAX);
    // SAFETY: `inputs` is a valid slice of initialised keyboard INPUTs and `size` is its stride.
    let sent = unsafe { SendInput(&inputs, size) } as usize;
    if sent < inputs.len() {
        tracing::warn!(sent, wanted = inputs.len(), "SendInput was partly blocked");
    }
    sent
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{VK_BACK, VK_RETURN};

    #[test]
    fn bmp_char_is_down_then_up() {
        assert_eq!(
            events(&[KeyOut::Text('é')]),
            vec![
                KeyEvent::Unicode {
                    unit: 0xE9,
                    up: false
                },
                KeyEvent::Unicode {
                    unit: 0xE9,
                    up: true
                },
            ]
        );
    }

    #[test]
    fn astral_char_is_a_surrogate_pair() {
        // U+1F600 = D83D DE00
        assert_eq!(
            events(&[KeyOut::Text('\u{1F600}')]),
            vec![
                KeyEvent::Unicode {
                    unit: 0xD83D,
                    up: false
                },
                KeyEvent::Unicode {
                    unit: 0xDE00,
                    up: false
                },
                KeyEvent::Unicode {
                    unit: 0xD83D,
                    up: true
                },
                KeyEvent::Unicode {
                    unit: 0xDE00,
                    up: true
                },
            ]
        );
    }

    #[test]
    fn vks_tap_and_arrows_are_extended() {
        let ev = events(&[KeyOut::Vk(VK_BACK), KeyOut::Vk(VK_LEFT), KeyOut::Close]);
        assert_eq!(
            ev,
            vec![
                KeyEvent::Vk {
                    vk: VK_BACK,
                    extended: false,
                    up: false
                },
                KeyEvent::Vk {
                    vk: VK_BACK,
                    extended: false,
                    up: true
                },
                KeyEvent::Vk {
                    vk: VK_LEFT,
                    extended: true,
                    up: false
                },
                KeyEvent::Vk {
                    vk: VK_LEFT,
                    extended: true,
                    up: true
                },
            ]
        );
        assert!(events(&[KeyOut::Vk(VK_RETURN)]).iter().all(|e| matches!(
            e,
            KeyEvent::Vk {
                extended: false,
                ..
            }
        )));
    }

    #[test]
    fn inputs_carry_unicode_and_keyup_flags() {
        let i = to_input(KeyEvent::Unicode {
            unit: 0x41,
            up: true,
        });
        assert_eq!(i.r#type, INPUT_KEYBOARD);
        // SAFETY: built as a keyboard input above.
        let ki = unsafe { i.Anonymous.ki };
        assert_eq!(ki.wScan, 0x41);
        assert_eq!(ki.wVk, VIRTUAL_KEY(0));
        assert_eq!(ki.dwFlags, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
    }
}
