//! Turns pad actions into the exact keystroke sequence sent to LogonUI.
//!
//! The PIN is never stored: each action is converted and forgotten. Before the first keystroke
//! (and again after the pad was re-opened or input was idle long enough for the lock-screen
//! curtain to come back) one `VK_CONTROL` tap is sent to dismiss the curtain, followed by a
//! short pause so the PIN box exists before the first digit arrives.

/// A pad action that produces keyboard output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Type one digit 0-9.
    Digit(u8),
    /// Delete the last character.
    Backspace,
    /// Submit (Enter).
    Submit,
}

/// Virtual-key codes used by the pad.
pub mod vk {
    /// `VK_BACK`.
    pub const BACK: u16 = 0x08;
    /// `VK_RETURN`.
    pub const RETURN: u16 = 0x0D;
    /// `VK_CONTROL`.
    pub const CONTROL: u16 = 0x11;
    /// `'0'`; digits are `ZERO + d`.
    pub const ZERO: u16 = 0x30;
}

/// One step of keyboard output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Press and release this virtual key.
    Tap(u16),
    /// Wait this many milliseconds.
    Delay(u32),
}

/// Pause after the curtain-dismiss tap.
pub const CURTAIN_DELAY_MS: u32 = 300;
/// After this much keyboard silence the curtain may be back, so dismiss it again.
pub const CURTAIN_IDLE_MS: u64 = 30_000;

/// Plans keystrokes; tracks only whether the curtain must be dismissed (never digits).
#[derive(Debug, Clone, Default)]
pub struct Planner {
    dismissed: bool,
    last_ms: Option<u64>,
}

impl Planner {
    /// Force a curtain dismiss before the next keystroke (call when the pad is shown).
    pub fn rearm(&mut self) {
        self.dismissed = false;
    }

    /// Keystrokes that lift the lock-screen curtain now (sent when the pad is shown). Counts
    /// as the dismiss for the next digit; call [`Planner::rearm`] if it could not be sent.
    pub fn curtain(&mut self) -> Vec<Output> {
        self.dismissed = true;
        vec![Output::Tap(vk::CONTROL)]
    }

    /// Keystrokes for `action` at monotonic time `now_ms`.
    pub fn plan(&mut self, action: Action, now_ms: u64) -> Vec<Output> {
        let idle = self
            .last_ms
            .is_some_and(|last| now_ms.saturating_sub(last) >= CURTAIN_IDLE_MS);
        let mut out = Vec::with_capacity(3);
        if !self.dismissed || idle {
            out.push(Output::Tap(vk::CONTROL));
            out.push(Output::Delay(CURTAIN_DELAY_MS));
            self.dismissed = true;
        }
        out.push(Output::Tap(match action {
            Action::Digit(d) => vk::ZERO + u16::from(d.min(9)),
            Action::Backspace => vk::BACK,
            Action::Submit => vk::RETURN,
        }));
        self.last_ms = Some(now_ms);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISMISS: [Output; 2] = [Output::Tap(vk::CONTROL), Output::Delay(CURTAIN_DELAY_MS)];

    #[test]
    fn first_key_dismisses_curtain_once() {
        let mut p = Planner::default();
        let mut all = Vec::new();
        for (t, a) in [
            (0, Action::Digit(1)),
            (100, Action::Digit(9)),
            (200, Action::Backspace),
            (300, Action::Digit(0)),
            (400, Action::Submit),
        ] {
            all.extend(p.plan(a, t));
        }
        let mut want = DISMISS.to_vec();
        want.extend([
            Output::Tap(0x31),
            Output::Tap(0x39),
            Output::Tap(vk::BACK),
            Output::Tap(0x30),
            Output::Tap(vk::RETURN),
        ]);
        assert_eq!(all, want);
    }

    #[test]
    fn idle_rearms_dismiss() {
        let mut p = Planner::default();
        p.plan(Action::Digit(1), 0);
        let out = p.plan(Action::Digit(2), CURTAIN_IDLE_MS);
        assert_eq!(&out[..2], &DISMISS);
        assert_eq!(out[2], Output::Tap(0x32));
        assert_eq!(
            p.plan(Action::Digit(3), CURTAIN_IDLE_MS + 1),
            vec![Output::Tap(0x33)]
        );
    }

    #[test]
    fn explicit_rearm() {
        let mut p = Planner::default();
        p.plan(Action::Submit, 0);
        p.rearm();
        assert_eq!(&p.plan(Action::Backspace, 10)[..2], &DISMISS);
    }
}
