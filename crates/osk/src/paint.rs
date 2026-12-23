//! Draws the keyboard in the launcher's look, plus the pure rules for a key's colours.

use sofa_core::settings::PadStyle;
use sofa_draw::icons::{self, PadButton};
use sofa_draw::theme::{self, Color};
use sofa_draw::{Align, Frame, MEDIUM, Painter, Rect};

use crate::geometry::{Metrics, PxRect};
use crate::layout::{Focus, KeyAction};
use crate::state::{Label, OskState, Shift};

/// Colours of one key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyStyle {
    pub fill: Color,
    pub ink: Color,
    /// Drawn with the launcher's focus line.
    pub ring: bool,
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
    let (mut fill, mut ink) = match action {
        KeyAction::Char(_) => (theme::KEY, theme::INK),
        KeyAction::Shift if shift != Shift::Off => (theme::KEY_HOVER, theme::FOCUS),
        _ => (theme::KEY_QUIET, theme::INK_MUTED),
    };
    if f.hovered {
        fill = theme::KEY_HOVER;
    }
    if f.focused {
        (fill, ink) = (theme::SPOTLIGHT, theme::FOCUS);
    }
    if f.pressed {
        (fill, ink) = (theme::FOCUS, theme::STAGE);
    }
    KeyStyle {
        fill,
        ink,
        ring: f.focused,
    }
}

/// The controller button that does the same as a key from anywhere on the keyboard.
fn shortcut(action: KeyAction) -> Option<PadButton> {
    Some(match action {
        KeyAction::Shift => PadButton::LeftStick,
        KeyAction::Symbols => PadButton::Select,
        KeyAction::Space => PadButton::North,
        KeyAction::Backspace => PadButton::West,
        KeyAction::Enter => PadButton::Start,
        KeyAction::Close => PadButton::East,
        _ => return None,
    })
}

/// Everything the painter needs for one frame.
pub struct View<'a> {
    pub state: &'a OskState,
    pub metrics: &'a Metrics,
    pub hover: Option<Focus>,
    pub pressed: Option<Focus>,
    /// The controller in use: draw the focus and its buttons. `None`: the mouse is.
    pub pad: Option<PadStyle>,
}

fn rect(r: PxRect) -> Rect {
    Rect::new(
        r.left as f32,
        r.top as f32,
        r.width() as f32,
        r.height() as f32,
    )
}

pub fn frame(painter: &Painter, view: &View) -> windows::core::Result<Frame> {
    let (m, state) = (view.metrics, view.state);
    let (radius, size) = (m.radius as f32, m.font_px() as f32);
    let line = (radius / 10.0).max(1.0);
    painter.frame(m.width, m.height, |c| {
        let all = Rect::new(0.0, 0.0, m.width as f32, m.height as f32);
        c.panel(all, 2.0 * radius, line)?;
        let page = state.page();
        for (r, row) in page.rows().iter().enumerate() {
            for (col, key) in row.iter().enumerate() {
                let at = Focus::new(r, col);
                let Some(k) = m.key_rect(page, at).map(rect) else {
                    continue;
                };
                let flags = KeyFlags {
                    focused: view.pad.is_some() && state.focus() == at,
                    hovered: view.hover == Some(at),
                    pressed: view.pressed == Some(at),
                };
                let style = key_style(key.action, state.shift(), flags);
                c.fill(k, radius, style.fill);
                if style.ring {
                    c.outline(k, radius, 2.5 * line, theme::FOCUS);
                }
                match state.label(key) {
                    Label::Icon(icon) => c.icon(icon, k.centre(size * 1.15), style.ink)?,
                    Label::Text(text) => {
                        // Words sit quieter than the letters to type.
                        let size = if text.chars().count() > 1 {
                            size * 0.8
                        } else {
                            size
                        };
                        c.text(&text, k, size, MEDIUM, style.ink, Align::Centre)?;
                    }
                }
                if let (Some(pad), Some(button)) = (view.pad, shortcut(key.action)) {
                    let (side, gap) = (k.h * 0.42, k.h * 0.05);
                    let corner = Rect::new(k.x + k.w - side - gap, k.y + gap, side, side);
                    c.icon(icons::pad(pad, button), corner, style.ink)?;
                }
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OskInput;

    #[test]
    fn focus_beats_hover_and_press_beats_focus() {
        let style = |f| key_style(KeyAction::Char('a'), Shift::Off, f);
        let hovered = KeyFlags {
            hovered: true,
            ..Default::default()
        };
        assert_eq!(style(hovered).fill, theme::KEY_HOVER);
        let focused = KeyFlags {
            focused: true,
            ..hovered
        };
        assert_eq!(style(focused).fill, theme::SPOTLIGHT);
        assert!(style(focused).ring);
        let pressed = KeyFlags {
            pressed: true,
            ..focused
        };
        assert_eq!(style(pressed).fill, theme::FOCUS);
        assert_ne!(style(pressed).ink, style(focused).ink);
    }

    #[test]
    fn only_the_shift_key_shows_shift() {
        let style = |a, s| key_style(a, s, KeyFlags::default());
        assert_ne!(
            style(KeyAction::Shift, Shift::Off),
            style(KeyAction::Shift, Shift::Caps)
        );
        let a = KeyAction::Char('a');
        assert_eq!(style(a, Shift::Caps), style(a, Shift::Off));
    }

    /// `cargo test -p sofa-osk -- --ignored`: writes osk-*.bmp to %TEMP%, to look at.
    #[test]
    #[ignore = "writes pictures"]
    fn pictures() {
        let painter = Painter::new().unwrap();
        for (name, pad, dpi, inputs) in [
            (
                "letters",
                Some(PadStyle::Playstation),
                96,
                &[OskInput::Down][..],
            ),
            (
                "caps",
                Some(PadStyle::Xbox),
                144,
                &[OskInput::Shift, OskInput::Shift],
            ),
            ("symbols", None, 96, &[OskInput::Symbols]),
        ] {
            let mut state = OskState::new();
            for input in inputs {
                state.apply(*input);
            }
            let (w, h) = (1920 * dpi / 96, 1080 * dpi / 96);
            let metrics = Metrics::new(w, h, dpi as u32, state.width_units(), state.row_count());
            let view = View {
                state: &state,
                metrics: &metrics,
                hover: pad.is_none().then(|| Focus::new(2, 3)),
                pressed: None,
                pad,
            };
            let file = std::env::temp_dir().join(format!("osk-{name}.bmp"));
            let start = std::time::Instant::now();
            let picture = frame(&painter, &view).unwrap();
            println!("{name}: {:?}", start.elapsed());
            picture.save_bmp(&file).unwrap();
        }
    }
}
