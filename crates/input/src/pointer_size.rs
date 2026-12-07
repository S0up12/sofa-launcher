//! A larger mouse pointer while the controller moves it: read from the sofa, not from a desk.
//!
//! Replaces the system's pointers for this session only (`SetSystemCursor`); the user's own
//! pointer settings are never written, and Windows puts them back with `SPI_SETCURSORS`.

use std::time::{Duration, Instant};

use sofa_core::library::registry::{Hive, read_string, read_u32};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::UI::WindowsAndMessaging::{
    CopyImage, DestroyCursor, HCURSOR, IMAGE_CURSOR, LR_COPYFROMRESOURCE, LR_LOADFROMFILE,
    LoadCursorW, LoadImageW, SPI_SETCURSORS, SYSTEM_CURSOR_ID, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SetSystemCursor, SystemParametersInfoW,
};
use windows::core::{HSTRING, PCWSTR};

use crate::foreground::{PerMonitorDpi, cursor_at, cursor_display_height, cursor_display_scale};

/// The user's pointer scheme: a file per pointer.
const SCHEME: &str = r"Control Panel\Cursors";
/// Scheme value and system id (`OCR_*`) of each pointer.
const POINTERS: [(&str, u16); 13] = [
    ("Arrow", 32512),
    ("IBeam", 32513),
    ("Wait", 32514),
    ("Crosshair", 32515),
    ("UpArrow", 32516),
    ("SizeNWSE", 32642),
    ("SizeNESW", 32643),
    ("SizeWE", 32644),
    ("SizeNS", 32645),
    ("SizeAll", 32646),
    ("No", 32648),
    ("Hand", 32649),
    ("AppStarting", 32650),
];
/// Pointer image at 100% on a 1080-line desk monitor, as in Windows.
const BASE: f32 = 32.0;
/// Screens up to this high (inches, a 27" monitor) are at a desk; from [`TV`] on (a 40" TV)
/// they are watched from a sofa, where it takes twice the size to look the same.
const DESK: f32 = 13.5;
const TV: f32 = 20.0;
/// No real screen is lower: a TV or projector that does not tell its size.
const NO_SIZE: f32 = 6.0;
/// Largest pointer image in the pointer files that still looks right.
const LARGEST: i32 = 256;
/// How often the screen, and whether the real mouse moved, is looked at.
const CHECK: Duration = Duration::from_millis(250);

/// Pointer size in pixels for a screen `lines` high (`inches` if known), never under
/// Windows' own size `windows`.
fn fitting(lines: i32, inches: Option<f32>, percent: u16, windows: i32) -> i32 {
    let far = inches
        .filter(|i| *i >= NO_SIZE)
        .map_or(1.0, |i| ((i - DESK) / (TV - DESK)).clamp(0.0, 1.0));
    let px = BASE * lines as f32 / 1080.0 * (1.0 + far) * f32::from(percent) / 100.0;
    (px.round() as i32).min(LARGEST).max(windows)
}

/// The pointer's size now. Dropping it puts Windows' own pointers back.
pub(crate) struct PointerSize {
    /// Size set, if not Windows' own.
    set: Option<i32>,
    /// The controller moves the pointer (and not the mouse).
    active: bool,
    checked: Option<Instant>,
    moved: Instant,
    /// Where the controller left the pointer.
    left_at: Option<(i32, i32)>,
}

impl PointerSize {
    pub(crate) fn new() -> Self {
        // A crashed run may have left its pointers.
        reset();
        Self {
            set: None,
            active: false,
            checked: None,
            moved: Instant::now(),
            left_at: None,
        }
    }

    /// Each input tick. `allowed`: the controller is the mouse now; `moved`: it just moved it.
    pub(crate) fn update(&mut self, allowed: bool, moved: bool, percent: u16, now: Instant) {
        if !allowed {
            return self.stop();
        }
        if moved {
            if !self.active {
                self.checked = None; // at once
            }
            self.active = true;
            self.moved = now;
            self.left_at = None;
        }
        if !self.active || self.checked.is_some_and(|t| now - t < CHECK) {
            return;
        }
        self.checked = Some(now);
        if now - self.moved >= CHECK {
            let at = cursor_at();
            if self.left_at.is_some() && at.is_some() && at != self.left_at {
                return self.stop(); // the real mouse
            }
            self.left_at = at;
        }
        let Some((lines, inches)) = cursor_display_height() else {
            return;
        };
        let base = read_u32(Hive::CurrentUser, SCHEME, "CursorBaseSize").unwrap_or(BASE as u32);
        let windows = (base as f32 * cursor_display_scale()).round() as i32;
        let px = fitting(lines, inches, percent, windows);
        self.show((px > windows).then_some(px));
    }

    fn stop(&mut self) {
        self.active = false;
        self.left_at = None;
        self.show(None);
    }

    fn show(&mut self, px: Option<i32>) {
        if self.set == px {
            return;
        }
        // Back to Windows' own first: pointers without a file are copied from those.
        reset();
        if let Some(px) = px {
            tracing::debug!("mouse pointer {px} px");
            enlarge(px);
        }
        self.set = px;
    }
}

impl Drop for PointerSize {
    fn drop(&mut self) {
        self.stop();
    }
}

fn reset() {
    // SAFETY: reloads the user's pointers; no pointers passed.
    let done = unsafe {
        SystemParametersInfoW(
            SPI_SETCURSORS,
            0,
            None,
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if let Err(e) = done {
        tracing::warn!("mouse pointers not put back: {e}");
    }
}

fn enlarge(px: i32) {
    let _dpi = PerMonitorDpi::enter();
    for (name, id) in POINTERS {
        let Some(cursor) = load(name, id, px) else {
            tracing::debug!("mouse pointer {name} not enlarged");
            continue;
        };
        // SAFETY: a pointer this process made; the system owns it once set.
        unsafe {
            if let Err(e) = SetSystemCursor(cursor, SYSTEM_CURSOR_ID(u32::from(id))) {
                tracing::debug!("mouse pointer {name}: {e}");
                let _ = DestroyCursor(cursor);
            }
        }
    }
}

/// A pointer `px` large, from the scheme's file (sharp at any size), or else stretched from
/// the system's own.
fn load(name: &str, id: u16, px: i32) -> Option<HCURSOR> {
    let file = read_string(Hive::CurrentUser, SCHEME, name).filter(|f| !f.is_empty());
    let from_file = file.and_then(|f| {
        // SAFETY: NUL-terminated path; gives a pointer of our own.
        unsafe {
            LoadImageW(
                None,
                &HSTRING::from(f),
                IMAGE_CURSOR,
                px,
                px,
                LR_LOADFROMFILE,
            )
        }
        .ok()
    });
    let handle = from_file.or_else(|| {
        // SAFETY: a system id as resource name; the shared pointer is only copied.
        unsafe {
            let own = LoadCursorW(None, PCWSTR(usize::from(id) as *const u16)).ok()?;
            CopyImage(HANDLE(own.0), IMAGE_CURSOR, px, px, LR_COPYFROMRESOURCE).ok()
        }
    })?;
    Some(HCURSOR(handle.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_the_screen() {
        // Desk monitors: as Windows at 1080 lines (also an ultrawide), more with more lines.
        assert_eq!(fitting(1080, Some(11.8), 100, 32), 32);
        assert_eq!(fitting(1080, Some(13.2), 100, 32), 32);
        assert_eq!(fitting(1440, Some(13.2), 100, 32), 43);
        // TVs, also one that does not tell its size or a made-up one (16x9 cm).
        assert_eq!(fitting(1080, Some(27.0), 100, 32), 64);
        assert_eq!(fitting(2160, Some(27.0), 100, 96), 128);
        assert_eq!(fitting(1080, None, 100, 32), 64);
        assert_eq!(fitting(1080, Some(3.5), 100, 32), 64);
    }

    #[test]
    fn follows_the_setting_within_bounds() {
        assert_eq!(fitting(1080, Some(27.0), 150, 32), 96);
        assert_eq!(fitting(2160, Some(27.0), 300, 32), 256);
        assert_eq!(fitting(1080, Some(11.8), 50, 32), 32);
        assert_eq!(fitting(1080, Some(11.8), 100, 300), 300);
    }

    /// Loads only: the desktop's pointers are left alone.
    #[test]
    fn loads_every_pointer() {
        for (name, id) in POINTERS {
            let cursor = load(name, id, 96).unwrap_or_else(|| panic!("{name}"));
            // SAFETY: our own, unused pointer.
            unsafe { DestroyCursor(cursor) }.unwrap();
        }
    }
}
