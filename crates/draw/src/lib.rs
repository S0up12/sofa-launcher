//! The launcher's look for sofa's native windows: the on-screen keyboard and the PIN pad.
//!
//! Direct2D draws in software into a bitmap with real transparency, which
//! `UpdateLayeredWindow` puts on screen: smooth corners and text, no GPU device to lose, and
//! it works on the lock screen's desktop.

pub mod icons;
pub mod theme;

use std::cell::Cell;
use std::ffi::c_void;

use windows::Win32::Foundation::{COLORREF, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_GAMMA_2_2,
    D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1DCRenderTarget,
    ID2D1DeviceContext5, ID2D1Factory, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_ISOLATED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory5, IDWriteFontCollection1,
    IDWriteInMemoryFontFileLoader, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use icons::Icon;
use theme::Color;

/// The launcher's font (OFL), a variable one.
const MANROPE: &[u8] = include_bytes!("../../setup/ui/fonts/manrope.woff2");
/// What the file calls itself, for all its weights.
const FAMILY: PCWSTR = w!("Manrope ExtraLight");

pub const REGULAR: i32 = 400;
pub const MEDIUM: i32 = 500;
pub const SEMIBOLD: i32 = 600;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn inset(self, by: f32) -> Self {
        Self::new(
            self.x + by,
            self.y + by,
            self.w - 2.0 * by,
            self.h - 2.0 * by,
        )
    }

    /// A square of `size` in the middle.
    pub fn centre(self, size: f32) -> Self {
        Self::new(
            self.x + (self.w - size) / 2.0,
            self.y + (self.h - size) / 2.0,
            size,
            size,
        )
    }

    fn d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Centre,
}

/// The private font collection, and its loader (unregistered on drop).
struct Font {
    dwrite: IDWriteFactory5,
    loader: IDWriteInMemoryFontFileLoader,
    collection: IDWriteFontCollection1,
}

impl Font {
    fn load() -> Result<Self> {
        // SAFETY: DirectWrite calls with valid arguments; the loader copies nothing, but
        // both the packed data and (`owner`) the unpacked stream outlive their references.
        unsafe {
            let dwrite: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_ISOLATED)?;
            let stream = dwrite.UnpackFontFile(
                windows::Win32::Graphics::DirectWrite::DWRITE_CONTAINER_TYPE_WOFF2,
                MANROPE.as_ptr().cast::<c_void>(),
                MANROPE.len() as u32,
            )?;
            let size = stream.GetFileSize()?;
            let mut data = std::ptr::null_mut();
            let mut context = std::ptr::null_mut();
            stream.ReadFileFragment(&mut data, 0, size, &mut context)?;
            let loader = dwrite.CreateInMemoryFontFileLoader()?;
            dwrite.RegisterFontFileLoader(&loader)?;
            let file = loader.CreateInMemoryFontFileReference(
                &dwrite,
                data.cast_const(),
                size as u32,
                &stream,
            );
            let collection = file.and_then(|file| {
                let builder = dwrite.CreateFontSetBuilder()?;
                builder.AddFontFile(&file)?;
                dwrite.CreateFontCollectionFromFontSet(&builder.CreateFontSet()?)
            });
            stream.ReleaseFileFragment(context);
            match collection {
                Ok(collection) => Ok(Self {
                    dwrite,
                    loader,
                    collection,
                }),
                Err(e) => {
                    let _ = dwrite.UnregisterFontFileLoader(&loader);
                    Err(e)
                }
            }
        }
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        // SAFETY: registered in `load`.
        unsafe {
            let _ = self.dwrite.UnregisterFontFileLoader(&self.loader);
        }
    }
}

/// Draws frames. One per UI thread.
pub struct Painter {
    target: ID2D1DCRenderTarget,
    context: ID2D1DeviceContext5,
    font: Font,
}

impl Painter {
    pub fn new() -> Result<Self> {
        // SAFETY: plain factory calls with valid arguments.
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                // Pixels are pixels: callers scale.
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            })?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            Ok(Self {
                context: target.cast()?,
                target,
                font: Font::load()?,
            })
        }
    }

    /// A `width` x `height` frame, transparent where `draw` leaves it.
    pub fn frame(
        &self,
        width: i32,
        height: i32,
        draw: impl FnOnce(&Canvas) -> Result<()>,
    ) -> Result<Frame> {
        let frame = Frame::new(width, height)?;
        let all = RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        };
        // SAFETY: the DC has the frame's bitmap selected; BeginDraw and EndDraw pair up.
        unsafe {
            self.target.BindDC(frame.dc, &all)?;
            self.target.BeginDraw();
            self.target.Clear(None);
            let drawn = draw(&Canvas {
                painter: self,
                brush: self.target.CreateSolidColorBrush(&d2d(theme::INK), None)?,
            });
            self.target.EndDraw(None, None)?;
            drawn?;
        }
        Ok(frame)
    }
}

pub struct Canvas<'a> {
    painter: &'a Painter,
    brush: ID2D1SolidColorBrush,
}

fn d2d(Color(rgb, a): Color) -> D2D1_COLOR_F {
    let part = |shift: u32| ((rgb >> shift) & 0xff) as f32 / 255.0;
    D2D1_COLOR_F {
        r: part(16),
        g: part(8),
        b: part(0),
        a,
    }
}

fn rounded(rect: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: rect.d2d(),
        radiusX: radius,
        radiusY: radius,
    }
}

impl Canvas<'_> {
    fn paint(&self, color: Color) -> &ID2D1SolidColorBrush {
        // SAFETY: plain setter.
        unsafe { self.brush.SetColor(&d2d(color)) };
        &self.brush
    }

    pub fn fill(&self, rect: Rect, radius: f32, color: Color) {
        // SAFETY: between BeginDraw and EndDraw, as everything on a canvas.
        unsafe {
            (self.painter.target).FillRoundedRectangle(&rounded(rect, radius), self.paint(color));
        }
    }

    /// A line of `width` along the inside of `rect`.
    pub fn outline(&self, rect: Rect, radius: f32, width: f32, color: Color) {
        let shape = rounded(rect.inset(width / 2.0), radius - width / 2.0);
        // SAFETY: see `fill`.
        unsafe {
            (self.painter.target).DrawRoundedRectangle(&shape, self.paint(color), width, None);
        }
    }

    pub fn dot(&self, x: f32, y: f32, radius: f32, color: Color) {
        let shape = D2D1_ELLIPSE {
            point: Vector2 { X: x, Y: y },
            radiusX: radius,
            radiusY: radius,
        };
        // SAFETY: see `fill`.
        unsafe { self.painter.target.FillEllipse(&shape, self.paint(color)) };
    }

    /// The launcher's stage as a panel: near-black, lit from above, with a hairline edge.
    pub fn panel(&self, rect: Rect, radius: f32, line: f32) -> Result<()> {
        self.fill(rect, radius, theme::STAGE);
        let target = &self.painter.target;
        let light = |position, a| D2D1_GRADIENT_STOP {
            position,
            color: d2d(Color(theme::SPOTLIGHT.0, a)),
        };
        // SAFETY: see `fill`; the stops are copied.
        unsafe {
            let stops = target.CreateGradientStopCollection(
                &[light(0.0, 0.9), light(1.0, 0.0)],
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            let brush = target.CreateRadialGradientBrush(
                &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center: Vector2 {
                        X: rect.x + rect.w / 2.0,
                        Y: rect.y,
                    },
                    gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 },
                    radiusX: rect.w * 0.6,
                    radiusY: rect.h * 0.7,
                },
                None,
                &stops,
            )?;
            target.FillRoundedRectangle(&rounded(rect, radius), &brush);
        }
        self.outline(rect, radius, line, theme::LINE);
        Ok(())
    }

    fn format(&self, size: f32, weight: i32, align: Align) -> Result<IDWriteTextFormat> {
        let font = &self.painter.font;
        // SAFETY: plain creation and setters.
        unsafe {
            let format = font.dwrite.CreateTextFormat(
                FAMILY,
                &font.collection,
                DWRITE_FONT_WEIGHT(weight),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            format.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Centre => DWRITE_TEXT_ALIGNMENT_CENTER,
            })?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            Ok(format)
        }
    }

    /// One line of text, in the middle of `rect`'s height.
    pub fn text(
        &self,
        text: &str,
        rect: Rect,
        size: f32,
        weight: i32,
        color: Color,
        align: Align,
    ) -> Result<()> {
        let format = self.format(size, weight, align)?;
        // SAFETY: see `fill`.
        unsafe {
            self.painter.target.DrawText(
                &HSTRING::from(text),
                &format,
                &rect.d2d(),
                self.paint(color),
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        Ok(())
    }

    pub fn text_width(&self, text: &str, size: f32, weight: i32) -> Result<f32> {
        let format = self.format(size, weight, Align::Left)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        // SAFETY: valid out-pointer.
        unsafe {
            (self.painter.font.dwrite)
                .CreateTextLayout(&HSTRING::from(text), &format, f32::MAX, f32::MAX)?
                .GetMetrics(&mut metrics)?;
        }
        Ok(metrics.width)
    }

    pub fn icon(&self, icon: Icon, rect: Rect, color: Color) -> Result<()> {
        let svg = (icon.svg).replace("#FFFFFF", &format!("#{:06X}", color.0));
        let size = f32::from(icon.size);
        let context = &self.painter.context;
        // SAFETY: see `fill`; the stream copies `svg`.
        unsafe {
            let stream = SHCreateMemStream(Some(svg.as_bytes()));
            let picture = context.CreateSvgDocument(
                stream.as_ref(),
                D2D_SIZE_F {
                    width: size,
                    height: size,
                },
            )?;
            context.SetTransform(&Matrix3x2 {
                M11: rect.w / size,
                M12: 0.0,
                M21: 0.0,
                M22: rect.h / size,
                M31: rect.x,
                M32: rect.y,
            });
            context.DrawSvgDocument(&picture);
            context.SetTransform(&Matrix3x2::identity());
        }
        Ok(())
    }
}

/// A finished picture with transparency.
pub struct Frame {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    bits: Cell<*mut c_void>,
    size: SIZE,
}

impl Frame {
    fn new(width: i32, height: i32) -> Result<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Top row first.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: valid header and out-pointer; both objects are freed in `drop`.
        unsafe {
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let dc = CreateCompatibleDC(None);
            let before = SelectObject(dc, bitmap.into());
            Ok(Self {
                dc,
                bitmap,
                before,
                bits: Cell::new(bits),
                size: SIZE {
                    cx: width,
                    cy: height,
                },
            })
        }
    }

    /// Put the frame on a `WS_EX_LAYERED` window, which takes its size, at `x`, `y`
    /// (`None`: where it is).
    pub fn present(&self, hwnd: HWND, at: Option<(i32, i32)>) -> Result<()> {
        let at = at.map(|(x, y)| POINT { x, y });
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        // SAFETY: valid structs that live through the call; the DC holds the bitmap.
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                None,
                at.as_ref().map(std::ptr::from_ref),
                Some(&self.size),
                Some(self.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        }
    }

    /// The pixels as BGRA, premultiplied, top row first.
    pub fn pixels(&self) -> &[u8] {
        let len = self.size.cx as usize * self.size.cy as usize * 4;
        // SAFETY: the bitmap's own memory, alive as long as `self`, and no drawing left.
        unsafe { std::slice::from_raw_parts(self.bits.get().cast::<u8>(), len) }
    }

    /// Save as a `.bmp`, for looking at a window without opening it (ignored tests).
    pub fn save_bmp(&self, path: &std::path::Path) -> std::io::Result<()> {
        let (pixels, header) = (self.pixels(), 54u32);
        let mut file = Vec::with_capacity(pixels.len() + header as usize);
        file.extend(b"BM");
        for v in [header + pixels.len() as u32, 0, header, 40] {
            file.extend(v.to_le_bytes());
        }
        file.extend(self.size.cx.to_le_bytes());
        file.extend((-self.size.cy).to_le_bytes());
        file.extend([1, 0, 32, 0]);
        file.extend([0; 24]);
        file.extend(pixels);
        std::fs::write(path, file)
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: created in `new`, deselected before deletion.
        unsafe {
            SelectObject(self.dc, self.before);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use icons::PadButton;
    use sofa_core::settings::PadStyle;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WS_EX_LAYERED, WS_POPUP,
    };

    fn alpha(frame: &Frame) -> u64 {
        frame.pixels().chunks(4).map(|p| u64::from(p[3])).sum()
    }

    #[test]
    fn every_icon_draws_something() {
        let painter = Painter::new().unwrap();
        let mut all = icons::ALL.to_vec();
        for style in [
            PadStyle::Xbox,
            PadStyle::Playstation,
            PadStyle::Nintendo,
            PadStyle::SteamDeck,
        ] {
            all.extend(
                [
                    PadButton::South,
                    PadButton::East,
                    PadButton::West,
                    PadButton::North,
                    PadButton::LeftStick,
                    PadButton::Start,
                    PadButton::Select,
                ]
                .map(|b| icons::pad(style, b)),
            );
        }
        for icon in all {
            let frame = painter
                .frame(32, 32, |c| {
                    c.icon(icon, Rect::new(0.0, 0.0, 32.0, 32.0), theme::INK)
                })
                .unwrap();
            assert!(alpha(&frame) > 5_000, "{}", icon.svg);
        }
    }

    /// The bundled font, not a fallback: bolder is wider in it.
    #[test]
    fn text_uses_the_bundled_font_and_its_weights() {
        let painter = Painter::new().unwrap();
        let (mut index, mut found) = (0, Default::default());
        // SAFETY: plain query.
        unsafe {
            (painter.font.collection)
                .FindFamilyName(FAMILY, &mut index, &mut found)
                .unwrap();
        }
        assert!(found.as_bool());
        painter
            .frame(10, 10, |c| {
                let regular = c.text_width("Enter your PIN", 20.0, REGULAR)?;
                let bold = c.text_width("Enter your PIN", 20.0, SEMIBOLD)?;
                assert!(regular > 50.0 && bold > regular, "{regular} {bold}");
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn a_frame_goes_on_a_layered_window() {
        let frame = Painter::new()
            .unwrap()
            .frame(20, 10, |c| {
                c.panel(Rect::new(0.0, 0.0, 20.0, 10.0), 4.0, 1.0)
            })
            .unwrap();
        // Transparent outside the round corner, solid in the middle.
        assert_eq!(frame.pixels()[3], 0);
        assert!(frame.pixels()[(5 * 20 + 10) * 4 + 3] > 240);
        // SAFETY: a hidden window of our own, destroyed below.
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED,
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let shown = frame.present(hwnd, Some((5, 5)));
            let _ = DestroyWindow(hwnd);
            shown.unwrap();
        }
    }
}
