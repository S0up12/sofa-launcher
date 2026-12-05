//! DPI-scaled geometry of the pad window (pure, so it can be unit-tested).

use super::grid::{COLS, ROWS};

/// Rectangle in window client pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Sizes in pixels for one DPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    pub cell: i32,
    pub gap: i32,
    pub pad: i32,
    pub header: i32,
    pub footer: i32,
    pub dot: i32,
    pub radius: i32,
    pub key_font: i32,
    pub hint_font: i32,
}

impl Layout {
    /// Layout for `dpi` (96 = 100 %).
    pub fn new(dpi: u32) -> Self {
        let dpi = if dpi == 0 { 96 } else { dpi };
        let s = |px: i32| (px as i64 * dpi as i64 / 96) as i32;
        Self {
            cell: s(88),
            gap: s(12),
            pad: s(24),
            header: s(56),
            footer: s(32),
            dot: s(14),
            radius: s(14),
            key_font: s(34),
            hint_font: s(14),
        }
    }

    /// Window size `(width, height)`.
    pub fn size(&self) -> (i32, i32) {
        let grid_w = COLS as i32 * self.cell + (COLS as i32 - 1) * self.gap;
        let grid_h = ROWS as i32 * self.cell + (ROWS as i32 - 1) * self.gap;
        (
            2 * self.pad + grid_w,
            2 * self.pad + self.header + grid_h + self.footer,
        )
    }

    /// Rectangle of the key at `(row, col)`.
    pub fn cell_rect(&self, row: usize, col: usize) -> Rect {
        let left = self.pad + col as i32 * (self.cell + self.gap);
        let top = self.pad + self.header + row as i32 * (self.cell + self.gap);
        Rect {
            left,
            top,
            right: left + self.cell,
            bottom: top + self.cell,
        }
    }

    /// Area of the dots row.
    pub fn header_rect(&self) -> Rect {
        let (w, _) = self.size();
        Rect {
            left: self.pad,
            top: self.pad,
            right: w - self.pad,
            bottom: self.pad + self.header - self.gap,
        }
    }

    /// Area of the hint line at the bottom.
    pub fn footer_rect(&self) -> Rect {
        let (w, h) = self.size();
        Rect {
            left: self.pad,
            top: h - self.pad - self.footer + self.gap / 2,
            right: w - self.pad,
            bottom: h - self.pad / 2,
        }
    }

    /// Top-left position that centres a window of this size on `monitor`.
    pub fn centred_on(&self, monitor: Rect) -> (i32, i32) {
        let (w, h) = self.size();
        (
            monitor.left + (monitor.right - monitor.left - w) / 2,
            monitor.top + (monitor.bottom - monitor.top - h) / 2,
        )
    }
}

/// Number of dots drawn for `digits` typed (capped so they fit the header).
pub fn dots_shown(digits: usize) -> usize {
    digits.min(12)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_with_dpi() {
        let a = Layout::new(96);
        let b = Layout::new(192);
        assert_eq!(b.size().0, a.size().0 * 2);
        assert_eq!(b.size().1, a.size().1 * 2);
        assert_eq!(Layout::new(0), a);
    }

    #[test]
    fn cells_do_not_overlap_and_fit() {
        let l = Layout::new(144);
        let (w, h) = l.size();
        let a = l.cell_rect(0, 0);
        let b = l.cell_rect(0, 1);
        assert!(a.right < b.left);
        let last = l.cell_rect(3, 2);
        assert!(last.right <= w && last.bottom <= l.footer_rect().top && last.bottom < h);
        assert!(l.header_rect().bottom <= a.top);
    }

    #[test]
    fn centred() {
        let l = Layout::new(96);
        let (w, h) = l.size();
        let mon = Rect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        assert_eq!(l.centred_on(mon), ((1920 - w) / 2, (1080 - h) / 2));
    }

    #[test]
    fn dots_cap() {
        assert_eq!(dots_shown(4), 4);
        assert_eq!(dots_shown(40), 12);
    }
}
