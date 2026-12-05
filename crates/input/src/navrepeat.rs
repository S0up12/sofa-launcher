//! D-pad / left stick -> navigation directions with keyboard-style auto-repeat.
//!
//! One direction is active at a time. The D-pad has priority over the stick. A new
//! direction fires at once, then repeats after [`INITIAL_DELAY`] every [`REPEAT_INTERVAL`].
//! The stick uses hysteresis: it engages above [`STICK_PRESS`] on the dominant axis and lets
//! go below [`STICK_RELEASE`].

use sofa_core::ipc::Nav;
use sofa_core::settings::Button;

use crate::buttons::ButtonSet;

/// Stick deflection that starts a direction.
pub const STICK_PRESS: f32 = 0.6;
/// Stick deflection below which an engaged direction ends.
pub const STICK_RELEASE: f32 = 0.4;
/// Delay before the first repeat, in seconds.
pub const INITIAL_DELAY: f32 = 0.400;
/// Interval between repeats, in seconds.
pub const REPEAT_INTERVAL: f32 = 0.110;

/// A navigation direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    const ALL: [Dir; 4] = [Dir::Up, Dir::Down, Dir::Left, Dir::Right];

    /// The matching [`Nav`] event.
    pub fn nav(self) -> Nav {
        match self {
            Dir::Up => Nav::Up,
            Dir::Down => Nav::Down,
            Dir::Left => Nav::Left,
            Dir::Right => Nav::Right,
        }
    }

    /// The matching D-pad button.
    pub fn button(self) -> Button {
        match self {
            Dir::Up => Button::DpadUp,
            Dir::Down => Button::DpadDown,
            Dir::Left => Button::DpadLeft,
            Dir::Right => Button::DpadRight,
        }
    }

    /// The direction of a D-pad button, if it is one.
    pub fn from_button(b: Button) -> Option<Dir> {
        Dir::ALL.into_iter().find(|d| d.button() == b)
    }

    /// Stick deflection along this direction (SDL: +y is down).
    fn component(self, (x, y): (f32, f32)) -> f32 {
        match self {
            Dir::Up => -y,
            Dir::Down => y,
            Dir::Left => -x,
            Dir::Right => x,
        }
    }
}

/// Auto-repeat state.
#[derive(Debug, Clone, Default)]
pub struct NavRepeat {
    active: Option<Dir>,
    stick: Option<Dir>,
    timer: f32,
    wait_for_neutral: bool,
}

impl NavRepeat {
    /// Advance by `dt` seconds. `dpad` holds the D-pad buttons allowed to navigate right now;
    /// `stick` is the raw left stick. Returns a direction to emit this tick, if any.
    pub fn step(&mut self, dpad: ButtonSet, stick: (f32, f32), dt: f32) -> Option<Dir> {
        self.stick = stick_dir(self.stick, stick);
        let dpad_dir = match self.active {
            Some(d) if dpad.contains(d.button()) => Some(d),
            _ => Dir::ALL.into_iter().find(|d| dpad.contains(d.button())),
        };
        let desired = dpad_dir.or(self.stick);

        if self.wait_for_neutral {
            if desired.is_none() {
                self.wait_for_neutral = false;
            }
            return None;
        }

        if desired != self.active {
            self.active = desired;
            self.timer = INITIAL_DELAY;
            return desired;
        }
        let d = self.active?;
        self.timer -= if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        if self.timer > 0.0 {
            return None;
        }
        self.timer += REPEAT_INTERVAL;
        if self.timer <= 0.0 {
            // Long stall: don't burst, just resume the normal cadence.
            self.timer = REPEAT_INTERVAL;
        }
        Some(d)
    }

    /// Forget the active direction and ignore input until everything is back to neutral
    /// (so a direction held across a mode switch does not fire).
    pub fn reset(&mut self) {
        *self = Self {
            wait_for_neutral: true,
            ..Self::default()
        };
    }
}

/// Stick direction with hysteresis, given the previously engaged one.
fn stick_dir(prev: Option<Dir>, stick: (f32, f32)) -> Option<Dir> {
    let (x, y) = stick;
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let dominant = Dir::ALL
        .into_iter()
        .max_by(|a, b| a.component(stick).total_cmp(&b.component(stick)))?;
    let dom_val = dominant.component(stick);
    if let Some(p) = prev {
        let held = p.component(stick);
        if held >= STICK_RELEASE {
            // Switch only if another direction clearly took over.
            if dominant != p && dom_val >= STICK_PRESS && dom_val > held {
                return Some(dominant);
            }
            return Some(p);
        }
    }
    (dom_val >= STICK_PRESS).then_some(dominant)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 0.004;

    fn set(buttons: &[Button]) -> ButtonSet {
        buttons.iter().copied().collect()
    }

    /// Run `ticks` steps with constant input, return the emitted directions with tick index.
    fn run(
        n: &mut NavRepeat,
        dpad: ButtonSet,
        stick: (f32, f32),
        ticks: usize,
    ) -> Vec<(usize, Dir)> {
        (0..ticks)
            .filter_map(|i| n.step(dpad, stick, DT).map(|d| (i, d)))
            .collect()
    }

    #[test]
    fn dpad_fires_immediately_then_repeats() {
        let mut n = NavRepeat::default();
        // 1 second held: 1 + floor((1.0 - 0.4) / 0.11) + 1 = about 6-7 events.
        let ev = run(&mut n, set(&[Button::DpadDown]), (0.0, 0.0), 250);
        assert_eq!(ev[0], (0, Dir::Down));
        assert!(ev.iter().all(|(_, d)| *d == Dir::Down));
        // First repeat after ~400 ms (100 ticks), next ~110 ms (27-28 ticks) later.
        assert!((99..=101).contains(&ev[1].0), "{ev:?}");
        assert!((26..=29).contains(&(ev[2].0 - ev[1].0)), "{ev:?}");
        assert!((6..=7).contains(&ev.len()), "{ev:?}");
    }

    #[test]
    fn release_stops_and_new_press_fires_again() {
        let mut n = NavRepeat::default();
        assert_eq!(
            n.step(set(&[Button::DpadLeft]), (0.0, 0.0), DT),
            Some(Dir::Left)
        );
        assert_eq!(n.step(ButtonSet::EMPTY, (0.0, 0.0), DT), None);
        assert_eq!(
            n.step(set(&[Button::DpadLeft]), (0.0, 0.0), DT),
            Some(Dir::Left)
        );
    }

    #[test]
    fn direction_change_fires_at_once() {
        let mut n = NavRepeat::default();
        n.step(set(&[Button::DpadLeft]), (0.0, 0.0), DT);
        assert_eq!(
            n.step(set(&[Button::DpadUp]), (0.0, 0.0), DT),
            Some(Dir::Up)
        );
    }

    #[test]
    fn held_dpad_direction_is_sticky_when_second_added() {
        let mut n = NavRepeat::default();
        n.step(set(&[Button::DpadRight]), (0.0, 0.0), DT);
        // Adding Up while Right is held keeps Right (no new event).
        assert_eq!(
            n.step(set(&[Button::DpadRight, Button::DpadUp]), (0.0, 0.0), DT),
            None
        );
    }

    #[test]
    fn stick_threshold_and_hysteresis() {
        let mut n = NavRepeat::default();
        assert_eq!(
            n.step(ButtonSet::EMPTY, (0.5, 0.0), DT),
            None,
            "below press"
        );
        assert_eq!(n.step(ButtonSet::EMPTY, (0.65, 0.0), DT), Some(Dir::Right));
        // Drops to 0.45: still engaged (no new event, no release).
        assert_eq!(n.step(ButtonSet::EMPTY, (0.45, 0.0), DT), None);
        assert_eq!(n.active, Some(Dir::Right));
        // Below release: disengaged.
        n.step(ButtonSet::EMPTY, (0.3, 0.0), DT);
        assert_eq!(n.active, None);
        // Back to 0.5: not enough to re-engage.
        assert_eq!(n.step(ButtonSet::EMPTY, (0.5, 0.0), DT), None);
    }

    #[test]
    fn stick_up_is_negative_y() {
        let mut n = NavRepeat::default();
        assert_eq!(n.step(ButtonSet::EMPTY, (0.0, -0.9), DT), Some(Dir::Up));
        let mut n = NavRepeat::default();
        assert_eq!(n.step(ButtonSet::EMPTY, (-0.9, 0.1), DT), Some(Dir::Left));
    }

    #[test]
    fn stick_switches_when_other_axis_takes_over() {
        let mut n = NavRepeat::default();
        n.step(ButtonSet::EMPTY, (0.7, 0.0), DT);
        assert_eq!(n.step(ButtonSet::EMPTY, (0.45, 0.8), DT), Some(Dir::Down));
    }

    #[test]
    fn dpad_beats_stick() {
        let mut n = NavRepeat::default();
        assert_eq!(
            n.step(set(&[Button::DpadUp]), (0.9, 0.0), DT),
            Some(Dir::Up)
        );
    }

    #[test]
    fn reset_waits_for_neutral() {
        let mut n = NavRepeat::default();
        n.step(ButtonSet::EMPTY, (0.9, 0.0), DT);
        n.reset();
        assert!(run(&mut n, ButtonSet::EMPTY, (0.9, 0.0), 200).is_empty());
        n.step(ButtonSet::EMPTY, (0.0, 0.0), DT);
        assert_eq!(n.step(ButtonSet::EMPTY, (0.9, 0.0), DT), Some(Dir::Right));
    }

    #[test]
    fn long_stall_does_not_burst() {
        let mut n = NavRepeat::default();
        n.step(set(&[Button::DpadUp]), (0.0, 0.0), DT);
        assert_eq!(
            n.step(set(&[Button::DpadUp]), (0.0, 0.0), 5.0),
            Some(Dir::Up)
        );
        assert_eq!(n.step(set(&[Button::DpadUp]), (0.0, 0.0), DT), None);
    }

    #[test]
    fn dir_conversions() {
        for d in Dir::ALL {
            assert_eq!(Dir::from_button(d.button()), Some(d));
        }
        assert_eq!(Dir::from_button(Button::South), None);
        assert_eq!(Dir::Left.nav(), Nav::Left);
    }
}
