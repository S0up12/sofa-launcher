//! The pad window: top-most, non-activating, layered popup drawn with GDI.
//!
//! Never takes focus (`WS_EX_NOACTIVATE`, `SW_SHOWNOACTIVATE`, `MA_NOACTIVATE`) so LogonUI's
//! PIN box keeps keyboard focus and receives the injected keys. Per-monitor DPI aware; centred
//! on the primary monitor each time it is shown.

use std::cell::Cell;

use anyhow::{Context, Result};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap,
    CreateCompatibleDC, CreateFontW, CreateRoundRectRgn, CreateSolidBrush, DEFAULT_CHARSET,
    DT_CENTER, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint,
    FW_NORMAL, FW_SEMIBOLD, FillRect, GetMonitorInfoW, GetStockObject, HDC, HGDIOBJ,
    InvalidateRect, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, NULL_PEN,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, RoundRect, SRCCOPY, SelectObject, SetBkMode, SetTextColor,
    SetWindowRgn, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, HWND_TOPMOST, LWA_ALPHA, MA_NOACTIVATE, MSG,
    PM_REMOVE, PeekMessageW, PostQuitMessage, RegisterClassExW, SW_HIDE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, ShowWindow,
    TranslateMessage, WM_DESTROY, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_PAINT, WM_QUIT, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use super::grid::{Key, LAYOUT};
use super::layout::{Layout, Rect, dots_shown};
use super::state::View;
use crate::win::wide;

const BG: COLORREF = rgb(0x1c, 0x1c, 0x1e);
const KEY_BG: COLORREF = rgb(0x32, 0x32, 0x36);
const FOCUS_BG: COLORREF = rgb(0x00, 0x78, 0xd4);
const TEXT: COLORREF = rgb(0xf2, 0xf2, 0xf2);
const DIM: COLORREF = rgb(0x9a, 0x9a, 0xa0);
const ALPHA: u8 = 242;
const HINT: &str = "A select    B delete    Start OK    Back hide";

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

thread_local! {
    // Read by the window procedure; the window lives on this (the only UI) thread.
    static PAINT: Cell<(Layout, View)> = Cell::new((Layout::new(96), View::default()));
}

/// The pad window.
pub struct PadWindow {
    hwnd: HWND,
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
            SetLayeredWindowAttributes(hwnd, COLORREF(0), ALPHA, LWA_ALPHA)
                .context("SetLayeredWindowAttributes")?;
            Ok(Self { hwnd })
        }
    }

    /// Size for the primary monitor's DPI, centre on it and show without activating.
    pub fn show(&self, view: View) {
        let (layout, monitor) = primary_monitor();
        PAINT.with(|p| p.set((layout, view)));
        let (w, h) = layout.size();
        let (x, y) = layout.centred_on(monitor);
        // SAFETY: valid window handle owned by this thread.
        unsafe {
            let region =
                CreateRoundRectRgn(0, 0, w + 1, h + 1, layout.radius * 2, layout.radius * 2);
            // The system owns the region after SetWindowRgn.
            SetWindowRgn(self.hwnd, Some(region), false);
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(Some(self.hwnd), None, false);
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
        PAINT.with(|p| {
            let (layout, _) = p.get();
            p.set((layout, view));
        });
        // SAFETY: valid window handle.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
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
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let (layout, view) = PAINT.with(Cell::get);
            // SAFETY: called on the window's thread during WM_PAINT.
            unsafe { paint(hwnd, layout, view) };
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: no preconditions.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn rect(r: Rect) -> RECT {
    RECT {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// Double-buffered paint of the whole pad.
unsafe fn paint(hwnd: HWND, l: Layout, view: View) {
    let (w, h) = l.size();
    let mut ps = PAINTSTRUCT::default();
    // SAFETY (whole block): GDI objects are created, selected, and deleted in pairs on this
    // thread; the window DC is released by EndPaint.
    unsafe {
        let hdc = BeginPaint(hwnd, &mut ps);
        let mem = CreateCompatibleDC(Some(hdc));
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem, bmp.into());
        draw(mem, l, view, w, h);
        let _ = BitBlt(hdc, 0, 0, w, h, Some(mem), 0, 0, SRCCOPY);
        SelectObject(mem, old_bmp);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe fn fill_round(hdc: HDC, r: Rect, radius: i32, color: COLORREF) {
    // SAFETY: see `paint`.
    unsafe {
        let brush = CreateSolidBrush(color);
        let old_brush = SelectObject(hdc, brush.into());
        let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
        let _ = RoundRect(
            hdc,
            r.left,
            r.top,
            r.right + 1,
            r.bottom + 1,
            radius,
            radius,
        );
        SelectObject(hdc, old_pen);
        SelectObject(hdc, old_brush);
        let _ = DeleteObject(brush.into());
    }
}

unsafe fn text(hdc: HDC, s: &str, r: Rect, font: HGDIOBJ, color: COLORREF) {
    // SAFETY: see `paint`.
    unsafe {
        let old = SelectObject(hdc, font);
        SetTextColor(hdc, color);
        let mut buf: Vec<u16> = s.encode_utf16().collect();
        let mut rc = rect(r);
        DrawTextW(
            hdc,
            &mut buf,
            &mut rc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        SelectObject(hdc, old);
    }
}

unsafe fn font(px: i32, weight: u32) -> HGDIOBJ {
    let face = wide("Segoe UI Symbol");
    // SAFETY: valid NUL-terminated face name.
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
            PCWSTR(face.as_ptr()),
        )
        .into()
    }
}

unsafe fn draw(hdc: HDC, l: Layout, view: View, w: i32, h: i32) {
    // SAFETY: see `paint`.
    unsafe {
        let bg = CreateSolidBrush(BG);
        FillRect(
            hdc,
            &RECT {
                left: 0,
                top: 0,
                right: w,
                bottom: h,
            },
            bg,
        );
        let _ = DeleteObject(bg.into());
        SetBkMode(hdc, TRANSPARENT);

        let key_font = font(l.key_font, FW_SEMIBOLD.0);
        let hint_font = font(l.hint_font, FW_NORMAL.0);

        // Dots: one per digit typed since the pad opened (never the digits).
        let header = l.header_rect();
        let n = dots_shown(view.digits) as i32;
        if n == 0 {
            text(hdc, "PIN", header, hint_font, DIM);
        } else {
            let step = l.dot * 2;
            let total = n * step - l.dot;
            let mut x = (header.left + header.right - total) / 2;
            let cy = (header.top + header.bottom) / 2;
            let brush = CreateSolidBrush(TEXT);
            let old_brush = SelectObject(hdc, brush.into());
            let old_pen = SelectObject(hdc, GetStockObject(NULL_PEN));
            for _ in 0..n {
                let _ = Ellipse(hdc, x, cy - l.dot / 2, x + l.dot, cy + l.dot / 2);
                x += step;
            }
            SelectObject(hdc, old_pen);
            SelectObject(hdc, old_brush);
            let _ = DeleteObject(brush.into());
        }

        for (row, keys) in LAYOUT.iter().enumerate() {
            for (col, key) in keys.iter().enumerate() {
                let r = l.cell_rect(row, col);
                let focused = view.focus == (row, col);
                fill_round(hdc, r, l.radius, if focused { FOCUS_BG } else { KEY_BG });
                let label = match *key {
                    Key::Digit(d) => char::from(b'0' + d).to_string(),
                    Key::Backspace => "\u{232B}".to_string(),
                    Key::Submit => "\u{2713}".to_string(),
                };
                text(hdc, &label, r, key_font, TEXT);
            }
        }
        text(hdc, HINT, l.footer_rect(), hint_font, DIM);

        let _ = DeleteObject(key_font);
        let _ = DeleteObject(hint_font);
    }
}
