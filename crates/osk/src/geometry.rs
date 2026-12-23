//! Pure pixel geometry: window size from the monitor, key rectangles, hit testing, placement.

use crate::layout::{Focus, Page};

/// Fraction of the monitor work-area width the keyboard takes.
const WIDTH_FRACTION: f32 = 0.6;
/// Key height relative to one width unit (keys are a little wider than tall).
const KEY_ASPECT: f32 = 0.8;
/// Upper bound for one key row relative to the work-area height.
const MAX_ROW_FRACTION: f32 = 0.09;

/// A rectangle in pixels (right/bottom exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PxRect {
    /// Width in pixels.
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    /// Height in pixels.
    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }
}

/// Pixel metrics of the keyboard for one monitor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Window width.
    pub width: i32,
    /// Window height.
    pub height: i32,
    /// Padding between the window edge and the key grid.
    pub pad: i32,
    /// Gap between neighbouring keys.
    pub gap: i32,
    /// Corner radius (keys use this, the window twice this).
    pub radius: i32,
    /// Distance from the bottom of the work area.
    pub margin: i32,
    /// Pixels per width unit.
    pub cell_w: f32,
    /// Pixels per row.
    pub cell_h: i32,
    /// Grid width in units.
    pub units_w: f32,
}

impl Metrics {
    /// Metrics for a work area of `work_w` x `work_h` pixels at `dpi`, for a grid
    /// `units_w` wide with `rows` rows.
    pub fn new(work_w: i32, work_h: i32, dpi: u32, units_w: f32, rows: usize) -> Self {
        let scale = dpi.max(48) as f32 / 96.0;
        let px = |v: f32| (v * scale).round() as i32;
        let pad = px(12.0);
        let units_w = units_w.max(1.0);
        let rows = rows.max(1) as i32;
        let width = ((work_w as f32 * WIDTH_FRACTION).round() as i32).max(2 * pad + 1);
        let cell_w = (width - 2 * pad) as f32 / units_w;
        let cell_h = (cell_w * KEY_ASPECT)
            .min(work_h as f32 * MAX_ROW_FRACTION)
            .max(28.0 * scale)
            .round() as i32;
        Self {
            width,
            height: 2 * pad + rows * cell_h,
            pad,
            gap: px(6.0).max(1),
            radius: px(10.0),
            margin: px(24.0),
            cell_w,
            cell_h,
            units_w,
        }
    }

    /// Extra left offset (in units) when a page is narrower than the grid.
    fn page_offset(&self, page: &Page) -> f32 {
        ((self.units_w - page.width()) / 2.0).max(0.0)
    }

    /// The cell of a key (before the gap is applied), or `None` if it does not exist.
    pub fn cell_rect(&self, page: &Page, focus: Focus) -> Option<PxRect> {
        let (x, w) = page.key_span(focus)?;
        let x = x + self.page_offset(page);
        let left = self.pad + (x * self.cell_w).round() as i32;
        let right = self.pad + ((x + w) * self.cell_w).round() as i32;
        let top = self.pad + focus.row as i32 * self.cell_h;
        Some(PxRect {
            left,
            top,
            right,
            bottom: top + self.cell_h,
        })
    }

    /// The visible key rectangle (cell inset by half the gap on each side).
    pub fn key_rect(&self, page: &Page, focus: Focus) -> Option<PxRect> {
        let c = self.cell_rect(page, focus)?;
        let h = self.gap / 2;
        Some(PxRect {
            left: c.left + h,
            top: c.top + h,
            right: c.right - (self.gap - h),
            bottom: c.bottom - (self.gap - h),
        })
    }

    /// The key under the client point (`x`, `y`). Gaps count as part of the nearest cell.
    pub fn hit_test(&self, page: &Page, x: i32, y: i32) -> Option<Focus> {
        if self.cell_w <= 0.0 || self.cell_h <= 0 {
            return None;
        }
        let ux = (x - self.pad) as f32 / self.cell_w - self.page_offset(page);
        let uy = (y - self.pad) as f32 / self.cell_h as f32;
        page.hit_test(ux, uy)
    }

    /// Font height in pixels for key labels.
    pub fn font_px(&self) -> i32 {
        ((self.cell_h - self.gap) as f32 * 0.45).round().max(8.0) as i32
    }

    /// Window rectangle: bottom centre of `work`, `margin` above its bottom edge. At the top
    /// instead if it would cover `field` (top, bottom) there and not here.
    pub fn place(&self, work: PxRect, field: Option<(i32, i32)>) -> PxRect {
        let left = work.left + (work.width() - self.width) / 2;
        let mut bottom = work.bottom - self.margin;
        let at_top = work.top + self.margin + self.height;
        if let Some((top, end)) = field
            && end > bottom - self.height
            && top < bottom
            && top >= at_top
        {
            bottom = at_top;
        }
        PxRect {
            left,
            top: bottom - self.height,
            right: left + self.width,
            bottom,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::letters_page;

    fn metrics_1080p(dpi: u32) -> Metrics {
        let p = letters_page();
        Metrics::new(1920, 1040, dpi, p.width(), p.rows().len())
    }

    #[test]
    fn width_is_sixty_percent_and_height_fits_rows() {
        let m = metrics_1080p(96);
        assert_eq!(m.width, 1152);
        assert_eq!(m.height, 2 * m.pad + 5 * m.cell_h);
        assert!(m.height < 1040 / 2);
    }

    #[test]
    fn dpi_scales_chrome_not_width() {
        let (a, b) = (metrics_1080p(96), metrics_1080p(192));
        assert_eq!(a.width, b.width);
        assert_eq!(b.pad, 2 * a.pad);
        assert_eq!(b.gap, 2 * a.gap);
    }

    #[test]
    fn row_height_is_capped_on_tall_keys() {
        let m = Metrics::new(3840, 400, 96, 11.0, 5);
        assert!(m.cell_h <= 36);
    }

    #[test]
    fn placement_is_bottom_centre_of_work_area() {
        let m = metrics_1080p(96);
        let work = PxRect {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1040,
        };
        let r = m.place(work, None);
        assert_eq!(r.width(), m.width);
        assert_eq!(r.height(), m.height);
        assert_eq!(r.left - work.left, work.right - r.right);
        assert_eq!(r.bottom, 1040 - m.margin);

        // A chat box at the bottom stays in view; a field above, one on the taskbar and one
        // that fills the screen change nothing.
        assert_eq!(m.place(work, Some((960, 1000))).top, m.margin);
        for field in [(100, 140), (1045, 1075), (50, 1000)] {
            assert_eq!(m.place(work, Some(field)), r);
        }
    }

    #[test]
    fn hit_test_round_trips_key_centres() {
        let p = letters_page();
        let m = metrics_1080p(144);
        for (r, row) in p.rows().iter().enumerate() {
            for c in 0..row.len() {
                let f = Focus::new(r, c);
                let k = m.key_rect(&p, f).unwrap_or_default();
                let (cx, cy) = ((k.left + k.right) / 2, (k.top + k.bottom) / 2);
                assert_eq!(m.hit_test(&p, cx, cy), Some(f), "key {f:?}");
            }
        }
        assert_eq!(m.hit_test(&p, 0, 0), None);
        assert_eq!(m.hit_test(&p, m.width / 2, m.height + 50), None);
    }

    #[test]
    fn keys_stay_inside_window() {
        let p = letters_page();
        let m = metrics_1080p(120);
        for (r, row) in p.rows().iter().enumerate() {
            for c in 0..row.len() {
                let k = m.key_rect(&p, Focus::new(r, c)).unwrap_or_default();
                assert!(k.left >= m.pad && k.right <= m.width - m.pad + 1, "{k:?}");
                assert!(k.top >= m.pad && k.bottom <= m.height - m.pad, "{k:?}");
            }
        }
    }
}
