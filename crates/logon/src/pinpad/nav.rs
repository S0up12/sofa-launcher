//! Navigation input: left stick to direction (with hysteresis) and hold-to-repeat.

use super::grid::Dir;

/// Stick deflection that counts as a press (about 60 %).
pub const STICK_PRESS: i32 = 19_660;
/// Deflection below which a held stick direction is released (about 35 %).
pub const STICK_RELEASE: i32 = 11_468;
/// Delay before a held direction starts repeating.
pub const REPEAT_DELAY_MS: u64 = 400;
/// Interval between repeats.
pub const REPEAT_INTERVAL_MS: u64 = 130;

/// Converts raw left-stick axes into a single held direction.
#[derive(Debug, Clone, Copy, Default)]
pub struct Stick {
    x: i32,
    y: i32,
    held: Option<Dir>,
}

impl Stick {
    /// Feed one axis update (`horizontal` = X axis; SDL Y grows downwards).
    /// Returns `Some(new_held)` when the held direction changed.
    pub fn update(&mut self, horizontal: bool, value: i16) -> Option<Option<Dir>> {
        if horizontal {
            self.x = i32::from(value);
        } else {
            self.y = i32::from(value);
        }
        let new = self.classify();
        (new != self.held).then(|| {
            self.held = new;
            new
        })
    }

    /// The direction currently held by the stick.
    pub fn held(&self) -> Option<Dir> {
        self.held
    }

    fn classify(&self) -> Option<Dir> {
        let (ax, ay) = (self.x.abs(), self.y.abs());
        if let Some(d) = self.held {
            // Keep the current direction until its own axis falls below the release level.
            let along = match d {
                Dir::Left | Dir::Right => ax,
                Dir::Up | Dir::Down => ay,
            };
            if along >= STICK_RELEASE && Some(d) == Self::dominant(self.x, self.y) {
                return Some(d);
            }
        }
        if ax.max(ay) < STICK_PRESS {
            return None;
        }
        Self::dominant(self.x, self.y)
    }

    fn dominant(x: i32, y: i32) -> Option<Dir> {
        if x == 0 && y == 0 {
            None
        } else if x.abs() >= y.abs() {
            Some(if x < 0 { Dir::Left } else { Dir::Right })
        } else {
            Some(if y < 0 { Dir::Up } else { Dir::Down })
        }
    }
}

/// Hold-to-repeat for one direction source at a time (last press wins). The source is a
/// (pad, direction) pair: only that pad releasing that direction, or that pad disconnecting,
/// stops it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Repeat {
    held: Option<(u32, Dir, u64)>,
}

impl Repeat {
    /// `dir` was pressed on `pad`: it fires now and repeats while held.
    pub fn press(&mut self, pad: u32, dir: Dir, now_ms: u64) -> Dir {
        self.held = Some((pad, dir, now_ms + REPEAT_DELAY_MS));
        dir
    }

    /// `dir` was released on `pad`; stops repeating if it is the active source.
    pub fn release(&mut self, pad: u32, dir: Dir) {
        if self.held.is_some_and(|(p, d, _)| p == pad && d == dir) {
            self.held = None;
        }
    }

    /// `pad` went away: stop repeating anything it was holding.
    pub fn clear_pad(&mut self, pad: u32) {
        if self.held.is_some_and(|(p, _, _)| p == pad) {
            self.held = None;
        }
    }

    /// Stop all repeating.
    pub fn clear(&mut self) {
        self.held = None;
    }

    /// Returns a repeat step if one is due.
    pub fn tick(&mut self, now_ms: u64) -> Option<Dir> {
        let (pad, dir, next) = self.held?;
        if now_ms < next {
            return None;
        }
        self.held = Some((pad, dir, now_ms + REPEAT_INTERVAL_MS));
        Some(dir)
    }

    /// Milliseconds until the next repeat, if any is pending.
    pub fn due_in(&self, now_ms: u64) -> Option<u64> {
        self.held.map(|(_, _, next)| next.saturating_sub(now_ms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stick_press_and_hysteresis() {
        let mut s = Stick::default();
        assert_eq!(s.update(true, 15_000), None);
        assert_eq!(s.update(true, 25_000), Some(Some(Dir::Right)));
        // Drops below press level but above release: still held.
        assert_eq!(s.update(true, 15_000), None);
        assert_eq!(s.update(true, 5_000), Some(None));
    }

    #[test]
    fn stick_vertical_up_is_negative() {
        let mut s = Stick::default();
        assert_eq!(s.update(false, -30_000), Some(Some(Dir::Up)));
        assert_eq!(s.update(true, -32_000), Some(Some(Dir::Left)));
    }

    #[test]
    fn repeat_timing() {
        let mut r = Repeat::default();
        assert_eq!(r.press(1, Dir::Down, 1000), Dir::Down);
        assert_eq!(r.tick(1000 + REPEAT_DELAY_MS - 1), None);
        assert_eq!(r.tick(1000 + REPEAT_DELAY_MS), Some(Dir::Down));
        assert_eq!(r.tick(1000 + REPEAT_DELAY_MS + 1), None);
        assert_eq!(
            r.tick(1000 + REPEAT_DELAY_MS + REPEAT_INTERVAL_MS),
            Some(Dir::Down)
        );
        r.release(1, Dir::Up);
        assert!(r.due_in(0).is_some());
        r.release(1, Dir::Down);
        assert_eq!(r.tick(u64::MAX), None);
    }

    #[test]
    fn repeat_is_per_pad() {
        let mut r = Repeat::default();
        r.press(1, Dir::Down, 0);
        // Another pad releasing the same direction does not stop pad 1.
        r.release(2, Dir::Down);
        assert!(r.due_in(0).is_some());
        r.clear_pad(2);
        assert!(r.due_in(0).is_some());
        // Pad 1 disconnecting while holding Down stops the repeat.
        r.clear_pad(1);
        assert_eq!(r.tick(u64::MAX), None);
    }
}
