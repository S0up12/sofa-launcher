//! `SendInput` injection of mouse and keyboard [`Output`]s.
//!
//! [`build_inputs`] turns an output into `INPUT` records (pure apart from a scan-code
//! lookup, so it is unit-tested); [`SendInputBackend`] is the only place that injects.

use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::keys::is_extended;
use crate::output::{MouseButton, Output};

/// Value placed in `dwExtraInfo` of every event sofa injects, so another program's hook can
/// tell them from real input. Nothing in sofa reads it.
pub const INJECTED_SIGNATURE: usize = 0x50FA_50FA;

/// Injection failed (typically UIPI: the foreground window belongs to an elevated process).
#[derive(Debug, thiserror::Error)]
#[error("SendInput injected {sent} of {total} events: {source}")]
pub struct InjectError {
    pub sent: u32,
    pub total: usize,
    #[source]
    pub source: windows::core::Error,
}

/// Where `INPUT` records go. Tests use a recording fake.
pub trait InputBackend {
    fn send(&mut self, inputs: &[INPUT]) -> Result<(), InjectError>;
}

/// The real backend: `SendInput`.
#[derive(Debug, Default)]
pub struct SendInputBackend;

impl InputBackend for SendInputBackend {
    fn send(&mut self, inputs: &[INPUT]) -> Result<(), InjectError> {
        if inputs.is_empty() {
            return Ok(());
        }
        // SAFETY: `inputs` is a valid slice of fully initialised INPUT records and the size
        // argument matches the record type.
        let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent as usize == inputs.len() {
            Ok(())
        } else {
            Err(InjectError {
                sent,
                total: inputs.len(),
                source: windows::core::Error::from_thread(),
            })
        }
    }
}

/// Press `vks` together for a moment, for programs that miss an instant press. Blocks.
pub fn hold_keys(vks: &[u16]) -> Result<(), InjectError> {
    let down: Vec<INPUT> = (vks.iter())
        .flat_map(|&vk| build_inputs(&Output::KeyDown(vk)))
        .collect();
    let up: Vec<INPUT> = (vks.iter().rev())
        .flat_map(|&vk| build_inputs(&Output::KeyUp(vk)))
        .collect();
    let pressed = SendInputBackend.send(&down);
    std::thread::sleep(std::time::Duration::from_millis(50));
    // Also after a failed press: part of it may have gone through.
    SendInputBackend.send(&up).and(pressed)
}

/// `INPUT` records for a mouse/keyboard output; empty for other outputs.
pub fn build_inputs(output: &Output) -> Vec<INPUT> {
    match output {
        Output::MoveMouse { dx, dy } => vec![mouse(*dx, *dy, 0, MOUSEEVENTF_MOVE)],
        Output::Wheel { v, h } => {
            let mut out = Vec::new();
            if *v != 0 {
                // mouseData is a DWORD holding a signed delta.
                out.push(mouse(0, 0, *v as u32, MOUSEEVENTF_WHEEL));
            }
            if *h != 0 {
                out.push(mouse(0, 0, *h as u32, MOUSEEVENTF_HWHEEL));
            }
            out
        }
        Output::MouseButton { button, down } => {
            let flags = match (button, down) {
                (MouseButton::Left, true) => MOUSEEVENTF_LEFTDOWN,
                (MouseButton::Left, false) => MOUSEEVENTF_LEFTUP,
                (MouseButton::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                (MouseButton::Right, false) => MOUSEEVENTF_RIGHTUP,
                (MouseButton::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
                (MouseButton::Middle, false) => MOUSEEVENTF_MIDDLEUP,
            };
            vec![mouse(0, 0, 0, flags)]
        }
        Output::KeyDown(vk) => vec![key(*vk, false)],
        Output::KeyUp(vk) => vec![key(*vk, true)],
        Output::KeyChord { vks } => vks
            .iter()
            .map(|vk| key(*vk, false))
            .chain(vks.iter().rev().map(|vk| key(*vk, true)))
            .collect(),
        Output::Volume(_) | Output::Emit(_) => Vec::new(),
    }
}

fn mouse(dx: i32, dy: i32, data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECTED_SIGNATURE,
            },
        },
    }
}

fn key(vk: u16, up: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if is_extended(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    // SAFETY: MapVirtualKeyW is a pure table lookup with no preconditions.
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                // Games that read scan codes need this; wVk still decides the key.
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECTED_SIGNATURE,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (vk, flags) of keyboard records.
    fn keys(inputs: &[INPUT]) -> Vec<(u16, u32)> {
        inputs
            .iter()
            .map(|i| {
                assert_eq!(i.r#type, INPUT_KEYBOARD);
                // SAFETY: type checked above.
                let ki = unsafe { i.Anonymous.ki };
                (ki.wVk.0, ki.dwFlags.0)
            })
            .collect()
    }

    fn mice(inputs: &[INPUT]) -> Vec<MOUSEINPUT> {
        inputs
            .iter()
            .map(|i| {
                assert_eq!(i.r#type, INPUT_MOUSE);
                // SAFETY: type checked above.
                unsafe { i.Anonymous.mi }
            })
            .collect()
    }

    const UP: u32 = KEYEVENTF_KEYUP.0;
    const EXT: u32 = KEYEVENTF_EXTENDEDKEY.0;

    #[test]
    fn chord_presses_in_order_releases_in_reverse() {
        let out = build_inputs(&Output::KeyChord {
            vks: vec![VK_LWIN.0, VK_MENU.0, u16::from(b'R')],
        });
        assert_eq!(
            keys(&out),
            [
                (VK_LWIN.0, EXT),
                (VK_MENU.0, 0),
                (u16::from(b'R'), 0),
                (u16::from(b'R'), UP),
                (VK_MENU.0, UP),
                (VK_LWIN.0, EXT | UP),
            ]
        );
    }

    #[test]
    fn arrows_are_extended() {
        assert_eq!(
            keys(&build_inputs(&Output::KeyDown(VK_UP.0))),
            [(VK_UP.0, EXT)]
        );
        assert_eq!(
            keys(&build_inputs(&Output::KeyUp(VK_ESCAPE.0))),
            [(VK_ESCAPE.0, UP)]
        );
    }

    #[test]
    fn scan_code_is_filled() {
        let out = build_inputs(&Output::KeyDown(VK_ESCAPE.0));
        // SAFETY: keyboard record.
        let ki = unsafe { out[0].Anonymous.ki };
        assert_eq!(ki.wScan, 1, "Escape is scan code 1");
        assert_eq!(ki.dwExtraInfo, INJECTED_SIGNATURE);
    }

    #[test]
    fn mouse_move_and_buttons() {
        let m = mice(&build_inputs(&Output::MoveMouse { dx: -3, dy: 7 }));
        assert_eq!((m[0].dx, m[0].dy, m[0].dwFlags), (-3, 7, MOUSEEVENTF_MOVE));
        let m = mice(&build_inputs(&Output::MouseButton {
            button: MouseButton::Right,
            down: false,
        }));
        assert_eq!(m[0].dwFlags, MOUSEEVENTF_RIGHTUP);
    }

    #[test]
    fn wheel_signed_deltas() {
        let m = mice(&build_inputs(&Output::Wheel { v: -60, h: 30 }));
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].dwFlags, MOUSEEVENTF_WHEEL);
        assert_eq!(m[0].mouseData as i32, -60);
        assert_eq!(m[1].dwFlags, MOUSEEVENTF_HWHEEL);
        assert_eq!(m[1].mouseData as i32, 30);
        assert_eq!(build_inputs(&Output::Wheel { v: 0, h: 0 }).len(), 0);
    }

    #[test]
    fn non_input_outputs_are_empty() {
        assert!(build_inputs(&Output::Volume(crate::output::VolumeOp::Up)).is_empty());
        assert!(build_inputs(&Output::Emit(crate::InputEvent::Guide)).is_empty());
    }
}
