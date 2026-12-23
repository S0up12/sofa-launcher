//! The launcher's look (`crates/shell/src/theme.css`) for native windows.

/// 0xRRGGBB and an opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color(pub u32, pub f32);

pub const STAGE: Color = Color(0x0b0d12, 1.0);
pub const SPOTLIGHT: Color = Color(0x1a2232, 1.0);
pub const INK: Color = Color(0xe8eaf0, 1.0);
pub const INK_MUTED: Color = Color(0xb9bdc8, 1.0);
pub const FOCUS: Color = Color(0xf5f7ff, 1.0);
pub const LINE: Color = Color(0xffffff, 0.12);
/// A key at rest, and the quieter one beside letters and digits.
pub const KEY: Color = Color(0xffffff, 0.08);
pub const KEY_QUIET: Color = Color(0xffffff, 0.035);
pub const KEY_HOVER: Color = Color(0xffffff, 0.15);
