//! The pad window: top-most, non-activating, layered popup in the launcher's look.
//!
//! Never takes focus (`WS_EX_NOACTIVATE`, `SW_SHOWNOACTIVATE`, `MA_NOACTIVATE`) so LogonUI's
//! PIN box keeps keyboard focus and receives the injected keys. Per-monitor DPI aware; centred
//! on the primary monitor each time it is shown.

use std::cell::Cell;

use anyhow::{Context, Result};
use sofa_core::i18n::tr;
use sofa_core::settings::PadStyle;
use sofa_draw::icons::{self, PadButton};
use sofa_draw::{self as draw, Align, MEDIUM, Painter, SEMIBOLD, theme};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, HWND_TOPMOST, MA_NOACTIVATE, MSG, PM_REMOVE,
    PeekMessageW, PostQuitMessage, RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, TranslateMessage, WM_DESTROY,
    WM_MOUSEACTIVATE, WM_QUIT, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w;

use super::grid::{Key, LAYOUT};
use super::layout::{Layout, Rect, dots_shown};
use super::state::View;
use crate::logln;

/// The pad window.
pub struct PadWindow {
    hwnd: HWND,
    painter: Painter,
    shown: Cell<(Layout, View, PadStyle)>,
}

impl PadWindow {
    /// Create the (hidden) window on the calling thread's desktop.
    pub fn create() -> Result<Self> {
        // SAFETY: process-wide setting, called before any window exists. Failure (already
        // set) is harmless.
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        // SAFETY: plain Win32 calls with valid arguments.
        unsafe {
            let instance = GetModuleHandleW(None).context("GetModuleHandleW")?;
            let class = w!("SofaPinpad");
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 {
                anyhow::bail!("RegisterClassExW: {}", windows::core::Error::from_thread());
            }
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class,
                w!("sofa PIN pad"),
                WS_POPUP,
                0,
                0,
                100,
                100,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .context("CreateWindowExW")?;
            Ok(Self {
                hwnd,
                painter: Painter::new().context("Direct2D")?,
                shown: Cell::new((Layout::new(96), View::default(), PadStyle::default())),
            })
        }
    }

    /// Size for the primary monitor's DPI, centre on it and show without activating.
    pub fn show(&self, view: View) {
        let (layout, monitor) = primary_monitor();
        self.shown.set((layout, view, self.shown.get().2));
        self.draw(Some(layout.centred_on(monitor)));
        // SAFETY: valid window handle owned by this thread.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    /// The controller whose buttons are drawn.
    pub fn set_pad(&self, pad: PadStyle) {
        let (layout, view, _) = self.shown.get();
        self.shown.set((layout, view, pad));
        self.draw(None);
    }

    fn draw(&self, at: Option<(i32, i32)>) {
        let (layout, view, pad) = self.shown.get();
        let drawn = frame(&self.painter, &layout, view, pad).and_then(|f| f.present(self.hwnd, at));
        if let Err(e) = drawn {
            logln!("drawing the pad failed: {e}");
        }
    }

    /// Hide the window.
    pub fn hide(&self) {
        // SAFETY: valid window handle.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    /// Update focus / dots and repaint.
    pub fn update(&self, view: View) {
        let (layout, _, pad) = self.shown.get();
        self.shown.set((layout, view, pad));
        self.draw(None);
    }

    /// Re-assert top-most z-order (LogonUI may raise itself).
    pub fn keep_on_top(&self) {
        // SAFETY: valid window handle.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    /// Dispatch pending window messages. Returns `false` once `WM_QUIT` was seen.
    pub fn pump(&self) -> bool {
        let mut msg = MSG::default();
        // SAFETY: standard message loop on the window's thread.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return false;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        true
    }
}

/// Layout for the primary monitor and its full rectangle.
fn primary_monitor() -> (Layout, Rect) {
    // SAFETY: plain queries with valid out pointers.
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let rc = if GetMonitorInfoW(mon, &mut info).as_bool() {
            info.rcMonitor
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_err() {
            dx = 96;
        }
        (
            Layout::new(dx),
            Rect {
                left: rc.left,
                top: rc.top,
                right: rc.right,
                bottom: rc.bottom,
            },
        )
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_DESTROY => {
            // SAFETY: no preconditions.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn rect(r: Rect) -> draw::Rect {
    draw::Rect::new(
        r.left as f32,
        r.top as f32,
        (r.right - r.left) as f32,
        (r.bottom - r.top) as f32,
    )
}

fn frame(
    painter: &Painter,
    l: &Layout,
    view: View,
    pad: PadStyle,
) -> windows::core::Result<draw::Frame> {
    let (w, h) = l.size();
    let (radius, hint) = (l.radius as f32, l.hint_font as f32);
    let line = (radius / 14.0).max(1.0);
    painter.frame(w, h, |c| {
        c.panel(
            draw::Rect::new(0.0, 0.0, w as f32, h as f32),
            1.6 * radius,
            line,
        )?;

        // Dots: one per digit typed since the pad opened (never the digits).
        let header = rect(l.header_rect());
        let n = dots_shown(view.digits);
        if n == 0 {
            c.text(
                tr("Enter your PIN"),
                header,
                hint * 1.25,
                SEMIBOLD,
                theme::INK,
                Align::Centre,
            )?;
        } else {
            let dot = l.dot as f32;
            let first = header.x + header.w / 2.0 - (n - 1) as f32 * dot;
            for i in 0..n {
                let x = first + 2.0 * dot * i as f32;
                c.dot(x, header.y + header.h / 2.0, dot / 2.0, theme::FOCUS);
            }
        }

        for (row, keys) in LAYOUT.iter().enumerate() {
            for (col, key) in keys.iter().enumerate() {
                let r = rect(l.cell_rect(row, col));
                let focused = view.focus == (row, col);
                let digit = matches!(key, Key::Digit(_));
                let (fill, ink) = match (focused, digit) {
                    (true, _) => (theme::SPOTLIGHT, theme::FOCUS),
                    (false, true) => (theme::KEY, theme::INK),
                    (false, false) => (theme::KEY_QUIET, theme::INK_MUTED),
                };
                c.fill(r, radius, fill);
                if focused {
                    c.outline(r, radius, 3.0 * line, theme::FOCUS);
                }
                let size = l.key_font as f32;
                let (icon, button) = match *key {
                    Key::Digit(d) => {
                        c.text(&d.to_string(), r, size, MEDIUM, ink, Align::Centre)?;
                        continue;
                    }
                    Key::Backspace => (icons::DELETE, PadButton::East),
                    Key::Submit => (icons::CHECK, PadButton::Start),
                };
                c.icon(icon, r.centre(size), ink)?;
                // The button that does this from anywhere on the pad.
                let (side, gap) = (r.h * 0.36, r.h * 0.05);
                let corner = draw::Rect::new(r.x + r.w - side - gap, r.y + gap, side, side);
                c.icon(icons::pad(pad, button), corner, ink)?;
            }
        }

        let footer = rect(l.footer_rect());
        let hints = [
            (PadButton::South, tr("Select")),
            (PadButton::Select, tr("Hide")),
        ];
        let (glyph, gap) = (hint * 1.6, hint * 1.6);
        let width = |text| Ok(glyph + hint * 0.3 + c.text_width(text, hint, MEDIUM)?);
        let widths = hints
            .iter()
            .map(|(_, text)| width(text))
            .collect::<windows::core::Result<Vec<f32>>>()?;
        let mut x = footer.x + (footer.w - widths.iter().sum::<f32>() - gap) / 2.0;
        for ((button, text), width) in hints.into_iter().zip(widths) {
            let y = footer.y + (footer.h - glyph) / 2.0;
            let at = draw::Rect::new(x, y, glyph, glyph);
            c.icon(icons::pad(pad, button), at, theme::INK_MUTED)?;
            let label = draw::Rect::new(x + glyph + hint * 0.3, footer.y, width, footer.h);
            c.text(text, label, hint, MEDIUM, theme::INK_MUTED, Align::Left)?;
            x += width + gap;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test -p sofa-logon pictures -- --ignored`: writes pin-*.bmp to %TEMP%.
    #[test]
    #[ignore = "writes pictures"]
    fn pictures() {
        let painter = Painter::new().unwrap();
        for (name, dpi, pad, digits, focus) in [
            ("empty", 96, PadStyle::Playstation, 0, (1, 1)),
            ("typed", 144, PadStyle::Xbox, 4, (3, 2)),
        ] {
            let file = std::env::temp_dir().join(format!("pin-{name}.bmp"));
            frame(&painter, &Layout::new(dpi), View { focus, digits }, pad)
                .unwrap()
                .save_bmp(&file)
                .unwrap();
        }
    }
}
