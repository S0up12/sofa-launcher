//! Icons (Lucide, as in the launcher) and the launcher's own controller buttons.

use sofa_core::settings::PadStyle;

/// An SVG drawn in white on a `size` square; it is painted in any colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Icon {
    pub(crate) svg: &'static str,
    pub(crate) size: u16,
}

macro_rules! lucide {
    ($($name:ident = $file:literal),* $(,)?) => {
        $(pub const $name: Icon = Icon {
            svg: include_str!(concat!("../icons/", $file, ".svg")),
            size: 24,
        };)*
        #[cfg(test)]
        pub(crate) const ALL: &[Icon] = &[$($name),*];
    };
}

lucide! {
    DELETE = "delete",
    ENTER = "corner-down-left",
    LEFT = "arrow-left",
    RIGHT = "arrow-right",
    SHIFT = "arrow-big-up",
    CAPS = "arrow-big-up-dash",
    CHECK = "check",
    HIDE = "chevron-down",
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadButton {
    South,
    East,
    West,
    North,
    LeftStick,
    Start,
    Select,
}

macro_rules! glyph {
    ($set:literal, $name:literal) => {
        include_str!(concat!("../../shell/src/glyphs/", $set, "/", $name, ".svg"))
    };
}

macro_rules! set {
    ($button:expr, $set:literal) => {
        match $button {
            PadButton::South => glyph!($set, "south"),
            PadButton::East => glyph!($set, "east"),
            PadButton::West => glyph!($set, "west"),
            PadButton::North => glyph!($set, "north"),
            PadButton::LeftStick => glyph!($set, "ls"),
            PadButton::Start => glyph!($set, "start"),
            PadButton::Select => glyph!($set, "select"),
        }
    };
}

/// The button as printed on the connected pad.
pub fn pad(style: PadStyle, button: PadButton) -> Icon {
    let svg = match style {
        PadStyle::Playstation => set!(button, "playstation"),
        PadStyle::Nintendo => set!(button, "nintendo"),
        // As in the launcher: Xbox's buttons with PlayStation's L3.
        PadStyle::SteamDeck if button == PadButton::LeftStick => glyph!("playstation", "ls"),
        PadStyle::Xbox | PadStyle::SteamDeck => set!(button, "xbox"),
    };
    Icon { svg, size: 64 }
}
