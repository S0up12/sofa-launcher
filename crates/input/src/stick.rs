//! Stick maths: radial deadzone, response curve, pointer and scroll accumulators.
//!
//! All functions sanitise their inputs (NaN, out-of-range settings) so a bad settings file
//! can never make the pointer fly off or the thread panic.

/// One wheel notch, as Windows defines it (`WHEEL_DELTA`).
pub const WHEEL_DELTA: i32 = 120;

/// Smallest wheel delta we send, in wheel units. Windows accepts partial (high-resolution)
/// deltas below [`WHEEL_DELTA`]; a quarter notch keeps scrolling smooth without flooding apps
/// that treat every wheel message as a full notch.
pub const SCROLL_QUANTUM: i32 = 30;

/// Longest frame we integrate over; a stalled thread must not produce a pointer jump.
pub const MAX_DT: f32 = 0.1;

/// Scroll axes whose share of the stick direction is below this are ignored, so scrolling
/// "mostly down" does not also drift sideways (about 20 degrees off-axis).
pub const SCROLL_AXIS_SNAP: f32 = 0.35;

/// Apply a radial deadzone and rescale so output magnitude goes 0..1 from the deadzone edge
/// to full deflection. Input magnitude is clamped to 1.
pub fn radial_deadzone(x: f32, y: f32, deadzone: f32) -> (f32, f32) {
    let (x, y) = (finite(x), finite(y));
    let dz = finite(deadzone).clamp(0.0, 0.95);
    let mag = x.hypot(y);
    if mag <= dz || mag == 0.0 {
        return (0.0, 0.0);
    }
    let scaled = (mag.min(1.0) - dz) / (1.0 - dz);
    (x / mag * scaled, y / mag * scaled)
}

/// Response curve: `magnitude ^ exponent`. Exponent 1 is linear, higher gives finer control
/// near the centre. Exponent is clamped to 0.2..=5.
pub fn response_curve(magnitude: f32, exponent: f32) -> f32 {
    let e = if exponent.is_finite() {
        exponent.clamp(0.2, 5.0)
    } else {
        1.0
    };
    finite(magnitude).clamp(0.0, 1.0).powf(e)
}

/// Direction (unit vector) and curved magnitude of a stick after deadzone, or `None` at rest.
fn shaped(stick: (f32, f32), deadzone: f32, exponent: f32) -> Option<((f32, f32), f32)> {
    let (x, y) = radial_deadzone(stick.0, stick.1, deadzone);
    let mag = x.hypot(y);
    if mag <= 0.0 {
        return None;
    }
    Some(((x / mag, y / mag), response_curve(mag, exponent)))
}

fn finite(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}

fn clamp_dt(dt: f32) -> f32 {
    finite(dt).clamp(0.0, MAX_DT)
}

/// Turns stick deflection into whole-pixel relative moves, keeping the sub-pixel remainder
/// so slow movement still moves.
#[derive(Debug, Clone, Default)]
pub struct PointerMotion {
    rem_x: f32,
    rem_y: f32,
}

impl PointerMotion {
    /// Advance by `dt` seconds. `speed` is pixels per second at full deflection.
    /// Returns the whole pixels to move now (+x right, +y down).
    pub fn step(
        &mut self,
        stick: (f32, f32),
        deadzone: f32,
        speed: f32,
        exponent: f32,
        dt: f32,
    ) -> (i32, i32) {
        let Some(((ux, uy), curved)) = shaped(stick, deadzone, exponent) else {
            self.reset();
            return (0, 0);
        };
        let v = finite(speed).max(0.0) * curved;
        let dt = clamp_dt(dt);
        self.rem_x += ux * v * dt;
        self.rem_y += uy * v * dt;
        (
            take_whole(&mut self.rem_x, 1),
            take_whole(&mut self.rem_y, 1),
        )
    }

    /// Drop any sub-pixel remainder.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Turns stick deflection into wheel deltas (vertical and horizontal), in multiples of
/// [`SCROLL_QUANTUM`] wheel units.
#[derive(Debug, Clone, Default)]
pub struct ScrollMotion {
    rem_v: f32,
    rem_h: f32,
}

impl ScrollMotion {
    /// Advance by `dt` seconds. `notches_per_sec` is the scroll speed at full deflection.
    /// Returns `(vertical, horizontal)` wheel deltas: vertical > 0 scrolls up (stick up),
    /// horizontal > 0 scrolls right (stick right), matching `MOUSEEVENTF_WHEEL`/`HWHEEL`.
    pub fn step(
        &mut self,
        stick: (f32, f32),
        deadzone: f32,
        notches_per_sec: f32,
        exponent: f32,
        dt: f32,
    ) -> (i32, i32) {
        let Some(((ux, uy), curved)) = shaped(stick, deadzone, exponent) else {
            self.reset();
            return (0, 0);
        };
        let units = finite(notches_per_sec).max(0.0) * WHEEL_DELTA as f32 * curved * clamp_dt(dt);
        if uy.abs() >= SCROLL_AXIS_SNAP {
            self.rem_v += -uy * units;
        } else {
            self.rem_v = 0.0;
        }
        if ux.abs() >= SCROLL_AXIS_SNAP {
            self.rem_h += ux * units;
        } else {
            self.rem_h = 0.0;
        }
        (
            take_whole(&mut self.rem_v, SCROLL_QUANTUM),
            take_whole(&mut self.rem_h, SCROLL_QUANTUM),
        )
    }

    /// Drop any partial delta.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Take the largest multiple of `quantum` (toward zero) out of `rem`.
fn take_whole(rem: &mut f32, quantum: i32) -> i32 {
    let q = quantum as f32;
    let whole = (*rem / q).trunc() * q;
    *rem -= whole;
    whole as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 1e-4;

    #[test]
    fn deadzone_zeroes_small_input() {
        assert_eq!(radial_deadzone(0.1, 0.1, 0.15), (0.0, 0.0));
        assert_eq!(radial_deadzone(0.0, 0.0, 0.0), (0.0, 0.0));
    }

    #[test]
    fn deadzone_rescales_to_full_range() {
        let (x, y) = radial_deadzone(1.0, 0.0, 0.2);
        assert!((x - 1.0).abs() < EPS && y == 0.0);
        let (x, _) = radial_deadzone(0.6, 0.0, 0.2);
        assert!(
            (x - 0.5).abs() < EPS,
            "halfway between deadzone and edge: {x}"
        );
    }

    #[test]
    fn deadzone_is_radial_and_keeps_direction() {
        let (x, y) = radial_deadzone(0.5, -0.5, 0.1);
        assert!((x + y).abs() < EPS, "direction kept");
        assert!(x > 0.0 && y < 0.0);
    }

    #[test]
    fn deadzone_clamps_over_deflection_and_garbage() {
        let (x, y) = radial_deadzone(1.0, 1.0, 0.1);
        assert!((x.hypot(y) - 1.0).abs() < EPS);
        assert_eq!(radial_deadzone(f32::NAN, 0.0, 0.1), (0.0, 0.0));
        // Deadzone of 1 is clamped, so full deflection still moves.
        assert!(radial_deadzone(1.0, 0.0, 1.0).0 > 0.0);
    }

    #[test]
    fn curve_shapes() {
        assert!((response_curve(0.5, 1.0) - 0.5).abs() < EPS);
        assert!((response_curve(0.5, 2.0) - 0.25).abs() < EPS);
        assert!((response_curve(1.0, 3.0) - 1.0).abs() < EPS);
        assert_eq!(response_curve(0.0, 2.0), 0.0);
        assert!((response_curve(0.5, f32::NAN) - 0.5).abs() < EPS);
        assert!((response_curve(2.0, 1.0) - 1.0).abs() < EPS);
    }

    #[test]
    fn pointer_full_deflection_speed() {
        let mut p = PointerMotion::default();
        let mut total = 0;
        for _ in 0..250 {
            total += p.step((1.0, 0.0), 0.15, 1000.0, 2.0, 0.004).0;
        }
        assert!((999..=1000).contains(&total), "{total}");
    }

    #[test]
    fn pointer_slow_movement_accumulates_subpixels() {
        let mut p = PointerMotion::default();
        // Small deflection: well under one pixel per tick.
        let mut moved = 0;
        let mut ticks_with_motion = 0;
        for _ in 0..250 {
            let (dx, _) = p.step((0.0, 0.0), 0.0, 0.0, 1.0, 0.004);
            assert_eq!(dx, 0);
        }
        for _ in 0..250 {
            let (_, dy) = p.step((0.0, 0.3), 0.15, 100.0, 1.0, 0.004);
            assert!(dy <= 1);
            moved += dy;
            ticks_with_motion += i32::from(dy != 0);
        }
        // 100 px/s * ((0.3-0.15)/0.85) ~= 17.6 px over one second.
        assert!((16..=18).contains(&moved), "{moved}");
        assert!(ticks_with_motion > 10);
    }

    #[test]
    fn pointer_resets_remainder_at_rest() {
        let mut p = PointerMotion::default();
        p.step((0.5, 0.0), 0.0, 100.0, 1.0, 0.004); // 0.2 px pending
        p.step((0.0, 0.0), 0.0, 100.0, 1.0, 0.004);
        assert_eq!(p.rem_x, 0.0);
    }

    #[test]
    fn pointer_negative_directions_and_dt_clamp() {
        let mut p = PointerMotion::default();
        let (dx, dy) = p.step((-1.0, -1.0), 0.0, 1000.0, 1.0, 5.0);
        // dt clamped to 0.1 s: 100 px along the diagonal.
        assert!(dx < 0 && dy < 0);
        assert!(((dx * dx + dy * dy) as f32).sqrt() <= 101.0);
    }

    #[test]
    fn scroll_up_is_positive_and_quantised() {
        let mut s = ScrollMotion::default();
        let mut total = 0;
        for _ in 0..250 {
            let (v, h) = s.step((0.0, -1.0), 0.15, 10.0, 1.0, 0.004);
            assert_eq!(v % SCROLL_QUANTUM, 0);
            assert_eq!(h, 0);
            total += v;
        }
        // 10 notches/s for one second = 1200 units (minus at most one quantum left over).
        assert!((1200 - SCROLL_QUANTUM..=1200).contains(&total), "{total}");
    }

    #[test]
    fn scroll_horizontal_right_is_positive() {
        let mut s = ScrollMotion::default();
        let mut total = 0;
        for _ in 0..100 {
            total += s.step((1.0, 0.0), 0.0, 10.0, 1.0, 0.004).1;
        }
        assert!(total > 0);
    }

    #[test]
    fn scroll_snaps_off_axis_drift() {
        let mut s = ScrollMotion::default();
        let mut h_total = 0;
        for _ in 0..250 {
            // Mostly down, slightly right (about 11 degrees).
            h_total += s.step((0.2, 1.0), 0.0, 10.0, 1.0, 0.004).1;
        }
        assert_eq!(h_total, 0);
    }

    #[test]
    fn scroll_slow_still_scrolls() {
        let mut s = ScrollMotion::default();
        let mut total = 0;
        for _ in 0..500 {
            total += s.step((0.0, 0.3), 0.15, 12.0, 2.0, 0.004).0;
        }
        assert!(total < 0, "stick down scrolls down: {total}");
    }
}
