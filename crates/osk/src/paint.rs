//! Double-buffered GDI drawing of the keyboard, plus the pure colour rules it uses.

use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap, CreateCompatibleDC,
    CreateFontW, DC_BRUSH, DC_PEN, DEFAULT_CHARSET, DT_CENTER, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, FW_NORMAL, FW_SEMIBOLD, FillRect,
    GetStockObject, HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS, RoundRect, SRCCOPY, SelectObject,
    SetBkMode, SetDCBrushColor, SetDCPenColor, SetTextColor, TRANSPARENT,
};
use windows::core::{PCWSTR, w};

use crate::geometry::{Metrics, PxRect};
use crate::layout::{Focus, KeyAction};
use crate::state::{OskState, Shift};

/// A colour as 0xRRGGBB.
pub type Rgb = u32;

const BACKGROUND: Rgb = 0x161616;
const KEY: Rgb = 0x2C2C2C;
const KEY_SPECIAL: Rgb = 0x3A3A3A;
const KEY_HOVER: Rgb = 0x4C4C4C;
const KEY_PRESSED: Rgb = 0x7A7A7A;
const ACCENT: Rgb = 0x0067C0;
const ACCENT_LIGHT: Rgb = 0x60CDFF;
const CAPS_FILL: Rgb = 0x1B3A57;
const TEXT: Rgb = 0xF2F2F2;
const TEXT_DIM: Rgb = 0xC8C8C8;

/// Colours of one key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyStyle {
    pub fill: Rgb,
    pub text: Rgb,
    /// Focus ring colour, drawn as a border.
    pub ring: Option<Rgb>,
}

/// Per-key visual flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct KeyFlags {
    pub focused: bool,
    pub hovered: bool,
    pub pressed: bool,
}

/// Colours for a key given its action, the shift state and its flags.
/// Priority: pressed > focused > hovered > shift indicator > base.
pub fn key_style(action: KeyAction, shift: Shift, f: KeyFlags) -> KeyStyle {
    let special = !matches!(action, KeyAction::Char(_));
    let mut style = KeyStyle {
        fill: if special { KEY_SPECIAL } else { KEY },
        text: if special { TEXT_DIM } else { TEXT },
        ring: None,
    };
    if action == KeyAction::Shift {
        match shift {
            Shift::Off => {}
            Shift::OneShot => style.text = ACCENT_LIGHT,
            Shift::Caps => {
                style.fill = CAPS_FILL;
                style.text = ACCENT_LIGHT;
            }
        }
    }
    if f.hovered {
        style.fill = KEY_HOVER;
    }
    if f.focused {
        style.fill = ACCENT;
        style.text = TEXT;
        style.ring = Some(ACCENT_LIGHT);
    }
    if f.pressed {
        style.fill = KEY_PRESSED;
        style.text = TEXT;
    }
    style
}

/// Everything the painter needs for one frame.
pub struct View<'a> {
    pub state: &'a OskState,
    pub metrics: &'a Metrics,
    pub hover: Option<Focus>,
    pub pressed: Option<Focus>,
    /// Draw the gamepad focus highlight.
    pub show_focus: bool,
}

fn color(rgb: Rgb) -> COLORREF {
    // COLORREF is 0x00BBGGRR.
    COLORREF(((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF))
}

fn rect(r: PxRect) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// GDI fonts for one frame, deleted on drop.
struct Fonts {
    text: HFONT,
    symbol: HFONT,
}

impl Fonts {
    fn new(px: i32) -> Self {
        let make = |face: PCWSTR, weight: u32| {
            // SAFETY: plain font creation; a null HFONT just falls back to the DC's font.
            unsafe {
                CreateFontW(
                    -px,
                    0,
                    0,
                    0,
                    weight as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    face,
                )
            }
        };
        Self {
            text: make(w!("Segoe UI"), FW_NORMAL.0),
            symbol: make(w!("Segoe UI Symbol"), FW_SEMIBOLD.0),
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        // SAFETY: the fonts are ours and no longer selected into any DC when this runs.
        unsafe {
            let _ = DeleteObject(self.text.into());
            let _ = DeleteObject(self.symbol.into());
        }
    }
}

/// Draws a frame into `hdc` through an off-screen bitmap (no flicker).
pub fn draw(hdc: HDC, view: &View) {
    let (w, h) = (view.metrics.width, view.metrics.height);
    // SAFETY: every GDI object created here is selected out and deleted before returning.
    unsafe {
        let mem = CreateCompatibleDC(Some(hdc));
        if mem.is_invalid() {
            return;
        }
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        if bmp.is_invalid() {
            let _ = DeleteDC(mem);
            return;
        }
        let old_bmp = SelectObject(mem, bmp.into());
        draw_keys(mem, view);
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
    }
}

/// Background plus every key of the current page.
///
/// # Safety
/// `dc` must be a valid memory DC with a bitmap of the metrics' size selected.
unsafe fn draw_keys(dc: HDC, view: &View) {
    let m = view.metrics;
    let state = view.state;
    let fonts = Fonts::new(m.font_px());
    // SAFETY: caller guarantees `dc`; stock objects need no cleanup; fonts are restored below.
    unsafe {
        let dc_brush = GetStockObject(DC_BRUSH);
        SetDCBrushColor(dc, color(BACKGROUND));
        let full = RECT {
            left: 0,
            top: 0,
            right: m.width,
            bottom: m.height,
        };
        FillRect(dc, &full, HBRUSH(dc_brush.0));

        let old_brush = SelectObject(dc, dc_brush);
        let old_pen = SelectObject(dc, GetStockObject(DC_PEN));
        let old_font = SelectObject(dc, fonts.text.into());
        SetBkMode(dc, TRANSPARENT);

        let page = state.page();
        let ring_w = (m.gap / 2).max(2);
        let diameter = 2 * m.radius;
        for (r, row) in page.rows().iter().enumerate() {
            for (c, key) in row.iter().enumerate() {
                let f = Focus::new(r, c);
                let Some(k) = m.key_rect(page, f) else {
                    continue;
                };
                let flags = KeyFlags {
                    focused: view.show_focus && state.focus() == f,
                    hovered: view.hover == Some(f),
                    pressed: view.pressed == Some(f),
                };
                let style = key_style(key.action, state.shift(), flags);
                let mut inner = k;
                if let Some(ring) = style.ring {
                    SetDCBrushColor(dc, color(ring));
                    SetDCPenColor(dc, color(ring));
                    let _ = RoundRect(dc, k.left, k.top, k.right, k.bottom, diameter, diameter);
                    inner = PxRect {
                        left: k.left + ring_w,
                        top: k.top + ring_w,
                        right: k.right - ring_w,
                        bottom: k.bottom - ring_w,
                    };
                }
                SetDCBrushColor(dc, color(style.fill));
                SetDCPenColor(dc, color(style.fill));
                let d = (diameter - 2 * (inner.left - k.left)).max(2);
                let _ = RoundRect(dc, inner.left, inner.top, inner.right, inner.bottom, d, d);

                if key.action == KeyAction::Shift && state.shift() == Shift::Caps {
                    // Caps-lock bar under the glyph.
                    let bw = k.width() / 4;
                    let bar = RECT {
                        left: k.left + (k.width() - bw) / 2,
                        top: k.bottom - m.gap - ring_w,
                        right: k.left + (k.width() + bw) / 2,
                        bottom: k.bottom - m.gap,
                    };
                    SetDCBrushColor(dc, color(ACCENT_LIGHT));
                    FillRect(dc, &bar, HBRUSH(dc_brush.0));
                }

                let label = state.label(key);
                SelectObject(
                    dc,
                    if label.symbol {
                        fonts.symbol
                    } else {
                        fonts.text
                    }
                    .into(),
                );
                SetTextColor(dc, color(style.text));
                let mut text: Vec<u16> = label.text.encode_utf16().collect();
                let mut rc = rect(k);
                DrawTextW(
                    dc,
                    &mut text,
                    &mut rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
        }

        SelectObject(dc, old_font);
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
    }
    drop(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colorref_is_bgr() {
        assert_eq!(color(0x112233).0, 0x332211);
    }

    #[test]
    fn focus_beats_hover_and_press_beats_focus() {
        let a = KeyAction::Char('a');
        let hover = key_style(
            a,
            Shift::Off,
            KeyFlags {
                hovered: true,
                ..Default::default()
            },
        );
        assert_eq!(hover.fill, KEY_HOVER);
        let both = KeyFlags {
            hovered: true,
            focused: true,
            pressed: false,
        };
        let focus = key_style(a, Shift::Off, both);
        assert_eq!(focus.fill, ACCENT);
        assert!(focus.ring.is_some());
        let pressed = key_style(
            a,
            Shift::Off,
            KeyFlags {
                pressed: true,
                ..both
            },
        );
        assert_eq!(pressed.fill, KEY_PRESSED);
    }

    #[test]
    fn shift_key_shows_shift_and_caps() {
        let off = key_style(KeyAction::Shift, Shift::Off, KeyFlags::default());
        let one = key_style(KeyAction::Shift, Shift::OneShot, KeyFlags::default());
        let caps = key_style(KeyAction::Shift, Shift::Caps, KeyFlags::default());
        assert_ne!(off.text, one.text);
        assert_eq!(one.fill, off.fill);
        assert_ne!(caps.fill, off.fill);
        // Other keys ignore the shift state.
        let a = KeyAction::Char('a');
        assert_eq!(
            key_style(a, Shift::Caps, KeyFlags::default()),
            key_style(a, Shift::Off, KeyFlags::default())
        );
    }
}
