//! Virtual Xbox 360 pad (ViGEmBus) for games that only read XInput (e.g. non-Steam GTA V):
//! while one runs, the real pad's state is mirrored onto it. Steam games do not need it
//! (Steam Input does the same). The driver unplugs the pad itself if sofa dies.

use sofa_core::settings::Button;
use vigem_client::{Client, TargetId, XButtons, XGamepad, Xbox360Wired};

use crate::state::PadSnapshot;

/// SDL vendor/product of the virtual pad (also a real wired Xbox 360 pad).
pub const VIRTUAL_IDS: (u16, u16) = (0x045E, 0x028E);

/// Buttons mirrored onto the pad. Guide is left out: sofa owns it (and on an Xbox pad it
/// would also open Game Bar). Share and the touchpad have no Xbox 360 counterpart.
const BUTTONS: [(Button, u16); 14] = [
    (Button::South, XButtons::A),
    (Button::East, XButtons::B),
    (Button::West, XButtons::X),
    (Button::North, XButtons::Y),
    (Button::Back, XButtons::BACK),
    (Button::Start, XButtons::START),
    (Button::LeftStick, XButtons::LTHUMB),
    (Button::RightStick, XButtons::RTHUMB),
    (Button::LeftShoulder, XButtons::LB),
    (Button::RightShoulder, XButtons::RB),
    (Button::DpadUp, XButtons::UP),
    (Button::DpadDown, XButtons::DOWN),
    (Button::DpadLeft, XButtons::LEFT),
    (Button::DpadRight, XButtons::RIGHT),
];

/// ViGEmBus is installed and running (the virtual pad can be plugged in).
pub fn driver_installed() -> bool {
    Client::connect()
        .inspect_err(|e| tracing::info!("ViGEmBus not available: {e}"))
        .is_ok()
}

/// A plugged-in virtual pad; dropping it unplugs it.
pub struct VirtualPad {
    target: Xbox360Wired<Client>,
    last: Option<XGamepad>,
    failed: bool,
}

impl VirtualPad {
    /// Connect to ViGEmBus and plug in an Xbox 360 pad.
    pub fn plug() -> Result<Self, vigem_client::Error> {
        let mut target = Xbox360Wired::new(Client::connect()?, TargetId::XBOX360_WIRED);
        target.plugin()?;
        target.wait_ready()?;
        Ok(Self {
            target,
            last: None,
            failed: false,
        })
    }

    /// Send `s` to the pad if it changed.
    pub fn submit(&mut self, s: &PadSnapshot) {
        let r = report(s);
        if self.last == Some(r) {
            return;
        }
        match self.target.update(&r) {
            Ok(()) => self.failed = false,
            Err(e) if !self.failed => {
                tracing::warn!("virtual pad update failed: {e}");
                self.failed = true;
            }
            Err(_) => {}
        }
        self.last = Some(r);
    }
}

/// XInput report for a snapshot. SDL sticks are +y down, XInput +y up.
pub fn report(s: &PadSnapshot) -> XGamepad {
    let raw = BUTTONS
        .iter()
        .filter(|(b, _)| s.buttons.contains(*b))
        .fold(0, |acc, (_, x)| acc | x);
    XGamepad {
        buttons: XButtons(raw),
        left_trigger: trigger(s.left_trigger),
        right_trigger: trigger(s.right_trigger),
        thumb_lx: thumb(s.left.0),
        thumb_ly: thumb(-s.left.1),
        thumb_rx: thumb(s.right.0),
        thumb_ry: thumb(-s.right.1),
    }
}

fn thumb(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

fn trigger(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_maps_buttons_sticks_and_triggers() {
        let mut s = PadSnapshot::default();
        s.buttons.insert(Button::South);
        s.buttons.insert(Button::DpadLeft);
        s.buttons.insert(Button::Guide);
        s.left = (1.0, -1.0);
        s.right = (-0.5, 0.5);
        s.left_trigger = 1.0;
        let r = report(&s);
        assert_eq!(r.buttons.raw, XButtons::A | XButtons::LEFT, "no Guide");
        assert_eq!((r.thumb_lx, r.thumb_ly), (32767, 32767), "up is +y");
        assert_eq!((r.thumb_rx, r.thumb_ry), (-16384, -16384));
        assert_eq!((r.left_trigger, r.right_trigger), (255, 0));
        assert_eq!(report(&PadSnapshot::default()), XGamepad::default());
    }
}
