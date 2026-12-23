//! The Guide menu's sleep timer: the PC sleeps after a while, with a warning first.

use std::time::{Duration, Instant};

/// How long before sleeping the Guide menu comes up to say so.
const WARNING: Duration = Duration::from_secs(60);

#[derive(Debug, Default)]
pub struct SleepTimer {
    at: Option<Instant>,
    warned: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Wait,
    Warn,
    Sleep,
}

impl SleepTimer {
    pub fn start(&mut self, minutes: u8, now: Instant) {
        self.at = Some(now + Duration::from_secs(u64::from(minutes) * 60));
        self.warned = false;
    }

    /// Whether it was running.
    pub fn stop(&mut self) -> bool {
        self.warned = false;
        self.at.take().is_some()
    }

    /// The warning is up and nobody answered yet.
    pub fn warned(&self) -> bool {
        self.warned
    }

    pub fn left(&self, now: Instant) -> Option<Duration> {
        self.at.map(|at| at.saturating_duration_since(now))
    }

    pub fn tick(&mut self, now: Instant) -> Step {
        match self.left(now) {
            Some(left) if !self.warned && left <= WARNING => {
                // Never without the full warning, also when ticks were missed (PC asleep).
                self.at = Some(now + WARNING);
                self.warned = true;
                Step::Warn
            }
            Some(Duration::ZERO) => {
                self.stop();
                Step::Sleep
            }
            _ => Step::Wait,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_a_minute_ahead_then_sleeps_once() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut t = SleepTimer::default();
        assert_eq!(t.tick(t0), Step::Wait);
        t.start(30, t0);
        assert_eq!(t.tick(at(1739)), Step::Wait);
        assert_eq!(t.tick(at(1740)), Step::Warn);
        assert_eq!(t.tick(at(1799)), Step::Wait);
        assert_eq!(t.tick(at(1800)), Step::Sleep);
        assert_eq!(t.tick(at(1801)), Step::Wait);
    }

    #[test]
    fn a_missed_deadline_still_warns_first() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut t = SleepTimer::default();
        t.start(30, t0);
        assert_eq!(t.tick(at(9000)), Step::Warn);
        assert_eq!(t.tick(at(9059)), Step::Wait);
        assert_eq!(t.tick(at(9060)), Step::Sleep);
    }

    #[test]
    fn stopping_or_starting_again_drops_the_warning() {
        let t0 = Instant::now();
        let mut t = SleepTimer::default();
        t.start(1, t0);
        assert_eq!(t.tick(t0), Step::Warn);
        t.start(30, t0);
        assert!(!t.warned());
        assert_eq!(t.tick(t0 + Duration::from_secs(60)), Step::Wait);
        assert!(t.stop());
        assert!(!t.stop());
        assert_eq!(t.tick(t0 + Duration::from_secs(9000)), Step::Wait);
    }
}
