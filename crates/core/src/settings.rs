//! User settings, stored as `%APPDATA%\sofa\settings.json`.
//!
//! Every struct uses `#[serde(default)]`, so older or partial files load and missing
//! fields fall back to the defaults below. Secrets (passwords, API keys) never live here:
//! see `secret` (DPAPI) instead.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::fsutil::{self, FileError, Origin};

/// File name inside [`crate::paths::data_dir`].
pub const FILE_NAME: &str = "settings.json";

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("settings I/O: {0}")]
    Io(#[from] io::Error),
    #[error("settings JSON: {0}")]
    Json(#[from] serde_json::Error),
}

impl From<FileError> for SettingsError {
    fn from(e: FileError) -> Self {
        match e {
            FileError::Io(e) => Self::Io(e),
            FileError::Json(e) => Self::Json(e),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub input: InputSettings,
    pub shell: ShellSettings,
    pub startup: StartupSettings,
    /// `None` until the user sets up a TV.
    pub tv: Option<TvSettings>,
    /// Launcher look, changed from its Settings menu.
    pub ui: UiSettings,
}

/// Settings the launcher's menu may change ([`Settings::with_change`]), as JSON pointers.
/// Everything under `/ui/` is allowed too. Bindings, TV address and token stay out.
const SHELL_WRITABLE: &[&str] = &[
    "/input/enabled",
    "/input/mouse_stick",
    "/input/deadzone",
    "/input/mouse_speed",
    "/input/pointer_size",
    "/input/mouse_curve",
    "/input/scroll_speed",
    "/input/osk_pointer",
    "/startup/run_at_logon",
    "/startup/open_shell_at_logon",
    "/shell/console_selector",
    "/shell/keep_while_playing",
    "/shell/return_after_game",
    "/shell/overlays_off/steam",
    "/shell/overlays_off/ubisoft",
    "/shell/overlays_off/game_bar",
    "/tv/off_on_sleep",
    "/tv/on_on_wake",
];

impl Settings {
    /// Load from `path`. A missing file gives the defaults; a missing, empty or corrupt
    /// file falls back to `settings.json.bak` (the previous good save) if there is one.
    /// A corrupt file without a good backup is an error (the caller decides whether to
    /// back it up and fall back to defaults).
    pub fn load(path: &Path) -> Result<Self, SettingsError> {
        Self::load_with_origin(path).map(|(s, _)| s)
    }

    /// [`Settings::load`], also telling where the data came from.
    pub fn load_with_origin(path: &Path) -> Result<(Self, Origin), SettingsError> {
        Ok(fsutil::read_json(path)?)
    }

    /// Save durably: flushed temp file next to `path`, the previous good file kept as
    /// `settings.json.bak`, then rename over `path`.
    pub fn save(&self, path: &Path) -> Result<(), SettingsError> {
        Ok(fsutil::save_json(path, self)?)
    }

    /// A copy with the setting at JSON pointer `path` set to `value`, as the launcher's
    /// menu asks. Only [`SHELL_WRITABLE`] paths and `/ui/...`; the result must still
    /// deserialize, and numbers are clamped to sane ranges.
    pub fn with_change(&self, path: &str, value: serde_json::Value) -> Result<Self, String> {
        if !(path.starts_with("/ui/") || SHELL_WRITABLE.contains(&path)) {
            return Err(format!("{path} cannot be changed from the launcher"));
        }
        let mut json = serde_json::to_value(self).map_err(|e| e.to_string())?;
        *json
            .pointer_mut(path)
            .ok_or_else(|| format!("no setting {path}"))? = value;
        let mut s: Self = serde_json::from_value(json).map_err(|e| e.to_string())?;
        let i = &mut s.input;
        i.deadzone = i.deadzone.clamp(0.0, 0.9);
        i.mouse_speed = i.mouse_speed.clamp(100.0, 6000.0);
        i.pointer_size = i.pointer_size.clamp(50, 300);
        i.mouse_curve = i.mouse_curve.clamp(1.0, 4.0);
        i.scroll_speed = i.scroll_speed.clamp(1.0, 60.0);
        s.ui.logo_size = s.ui.logo_size.clamp(50, 150);
        s.ui.volume = s.ui.volume.min(100);
        s.ui.background_blur = s.ui.background_blur.min(100);
        s.ui.idle_dim = s.ui.idle_dim.min(60);
        let looks = &mut s.ui.layouts;
        for look in [
            &mut looks.coverflow,
            &mut looks.shelf,
            &mut looks.wall,
            &mut looks.spotlight,
            &mut looks.rows,
            &mut looks.desktop,
        ] {
            look.logo_size = look.logo_size.map(|v| v.clamp(50, 150));
        }
        Ok(s)
    }

    /// [`Settings::with_change`] for several changes at once; all or nothing.
    pub fn with_changes(&self, changes: Vec<(String, serde_json::Value)>) -> Result<Self, String> {
        changes
            .into_iter()
            .try_fold(self.clone(), |s, (path, value)| s.with_change(&path, value))
    }

    /// The launcher's Display and Controller settings (most of `/ui`, `/input/...` of
    /// [`SHELL_WRITABLE`]) back to their defaults. The rest stays: the `/ui` fields copied
    /// below, sign-in and TV settings, the TV pairing, button mapping.
    pub fn with_display_and_controller_defaults(&self) -> Self {
        let defaults = serde_json::to_value(Self::default()).unwrap_or_default();
        let mut s = self.clone();
        // Language and developer mode sit on the System page, keys on their own page: they stay.
        s.ui = UiSettings {
            language: self.ui.language,
            developer_mode: self.ui.developer_mode,
            showcase_mode: self.ui.showcase_mode,
            keys: self.ui.keys.clone(),
            setup_done: self.ui.setup_done,
            art_source: self.ui.art_source,
            show_uninstalled: self.ui.show_uninstalled,
            presets: self.ui.presets.clone(),
            window_rect: self.ui.window_rect,
            ..UiSettings::default()
        };
        for path in SHELL_WRITABLE.iter().filter(|p| p.starts_with("/input/")) {
            if let Some(value) = defaults.pointer(path)
                && let Ok(next) = s.with_change(path, value.clone())
            {
                s = next;
            }
        }
        s
    }

    /// What the launcher gets to see: everything but the TV pairing token, and whether the
    /// language comes down to Dutch (`dutch`), so it shows the same one as the agent.
    pub fn for_shell(&self) -> serde_json::Value {
        let mut s = self.clone();
        if let Some(tv) = s.tv.as_mut() {
            tv.token = None;
        }
        let mut json = serde_json::to_value(s).unwrap_or_default();
        json["dutch"] = self.ui.language.is_dutch().into();
        json
    }
}

/// Which button glyphs to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PadStyle {
    #[default]
    Xbox,
    Playstation,
    Nintendo,
    /// A, B, X, Y with L1/R1, L2/R2, L3/R3.
    SteamDeck,
}

impl PadStyle {
    /// By a pad's SDL name, so ✕ ○ △ □ or Nintendo's swapped A/B are drawn. Anything else is
    /// drawn as Xbox.
    // shortcut: name match covers SDL's usual names, switch to SDL_GetGamepadType if a pad is missed.
    pub fn from_name(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        let has = |keys: &[&str]| keys.iter().any(|k| name.contains(k));
        if has(&["dualsense", "dualshock", "ps3", "ps4", "ps5", "playstation"]) {
            Self::Playstation
        } else if has(&["nintendo", "switch", "joy-con", "joycon", "pro controller"]) {
            Self::Nintendo
        } else if has(&["steam deck"]) {
            Self::SteamDeck
        } else {
            Self::Xbox
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HintBar {
    Top,
    #[default]
    Bottom,
    Hidden,
}

/// The language of everything sofa shows (logs stay English).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// Windows' display language: Dutch if that is Dutch, else English.
    #[default]
    Auto,
    En,
    Nl,
}

/// How large the launcher's text is (the case art keeps its own).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextSize {
    #[default]
    Normal,
    Large,
    Larger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clock {
    Off,
    #[default]
    H24,
    H12,
}

/// The sofa logo top left: glyph and name, or one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wordmark {
    #[default]
    Both,
    Icon,
    Text,
}

/// The library's sort order (cycled with LB).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryView {
    Recent,
    #[default]
    Title,
    Played,
    Favorites,
}

/// How the cases are arranged (cycled with L3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseLayout {
    #[default]
    Coverflow,
    Shelf,
    Wall,
    /// One game large, the others in a strip of covers under it.
    Spotlight,
    /// A row each for the last played, the favourites and every store.
    Rows,
    /// A game list beside a flat wall, for keyboard and mouse.
    Desktop,
}

/// Colour of the cases' plastic (favourites are gold either way).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseColor {
    /// The platform's colour (Xbox green); black for PC stores.
    #[default]
    Platform,
    Black,
    Blue,
    Green,
    Red,
    /// Any colour, from the case editor: `[r, g, b]`.
    #[serde(untagged)]
    Rgb([u8; 3]),
}

/// Where a game's missing cover, background and logo come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtSource {
    /// SteamGridDB, the community art site (needs a free API key).
    #[default]
    #[serde(rename = "steamgriddb")]
    SteamGridDb,
    /// The Steam store's own art (no key; games not on Steam get none).
    SteamStore,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    /// Sort order the launcher opens with.
    pub default_view: LibraryView,
    /// Layout the launcher opens with.
    pub default_layout: CaseLayout,
    /// Layouts L3 skips. The start layout is always on, also when listed here.
    pub hidden_layouts: Vec<CaseLayout>,
    /// Where the button hints sit.
    pub hints: HintBar,
    pub language: Language,
    pub text_size: TextSize,
    /// Full-bright text, firmer lines and a thicker focus frame (Windows' "more contrast"
    /// turns it on as well).
    pub contrast: bool,
    pub clock: Clock,
    pub wordmark: Wordmark,
    /// "12 games" next to the title.
    pub game_count: bool,
    /// Button glyphs; `None` follows the connected controller.
    pub glyphs: Option<PadStyle>,
    /// Game logo size in percent of the layout's own.
    pub logo_size: u8,
    /// Blur of the game art behind the cases, 0 (sharp) to 100.
    pub background_blur: u8,
    /// Cover-coloured light behind the focused game.
    pub backlight: bool,
    /// Floor reflections under the cases.
    pub reflections: bool,
    /// The white band with the wordmark over the top of the covers.
    pub case_header: bool,
    pub case_color: CaseColor,
    // Motion, each on its own (Windows' "animation effects" off turns all of it off).
    /// Cases glide between places (off: they jump) and tilt with the right stick.
    pub case_motion: bool,
    /// At launch the lid opens and the disc slides out and spins (and back after).
    pub disc_animation: bool,
    /// The light sweeping across the focused case.
    pub glint: bool,
    /// Backgrounds and panels fade and slide; lists scroll smoothly.
    pub fades: bool,
    /// The store trailer plays behind a game's details.
    pub trailers: bool,
    /// The trailer behind the details plays its sound (the Rows banner stays silent).
    pub trailer_sound: bool,
    /// A row of the store's screenshots in a game's details (Y shows them either way).
    pub detail_screenshots: bool,
    /// The selected icon shows the pad button (or key) that does the same on its corner.
    pub shortcut_badges: bool,
    /// Soft tones when moving, choosing and going back with a pad or keyboard.
    pub sounds: bool,
    /// How loud sofa's sounds are, 0-100.
    pub volume: u8,
    /// Minutes without input before the launcher dims; 0 never.
    pub idle_dim: u16,
    /// The first-run setup was finished (or skipped); off shows it again.
    pub setup_done: bool,
    /// Where missing art comes from (the case editor offers the Steam store's either way).
    pub art_source: ArtSource,
    /// Games owned but not installed are in the library (Steam and Epic list them in
    /// their own caches); off shows installed games only.
    pub show_uninstalled: bool,
    /// Keyboard keys for the launcher (with no controller, or alongside one).
    pub keys: KeyMap,
    /// The launcher shows a demo library instead of the real one, to try every feature
    /// on a PC without games. The real library is left alone.
    pub developer_mode: bool,
    /// Like developer mode, but with real games and their Steam store art: for screenshots
    /// and videos. Wins over developer mode.
    pub showcase_mode: bool,
    /// Each layout's own look, over the settings above.
    pub layouts: LayoutLooks,
    /// Saved Display settings, applied from the menu.
    pub presets: Vec<DisplayPreset>,
    /// The Desktop layout in a window of its own instead of full screen.
    pub desktop_window: bool,
    /// Where that window was last; `None` until it was moved or sized.
    pub window_rect: Option<WindowRect>,
}

/// The look settings a layout can have its own value for; `None` follows the general one.
/// Kept as `null` in the file, so the launcher can set them by path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutLook {
    pub logo_size: Option<u8>,
    pub backlight: Option<bool>,
    pub reflections: Option<bool>,
    pub case_header: Option<bool>,
    pub case_color: Option<CaseColor>,
    pub glint: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutLooks {
    pub coverflow: LayoutLook,
    pub shelf: LayoutLook,
    pub wall: LayoutLook,
    pub spotlight: LayoutLook,
    pub rows: LayoutLook,
    pub desktop: LayoutLook,
}

/// A named set of Display settings: the `/ui` values the launcher's Display page shows
/// (and `layouts`), as JSON, applied by path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayPreset {
    pub name: String,
    pub ui: serde_json::Map<String, serde_json::Value>,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            default_view: LibraryView::Title,
            default_layout: CaseLayout::Coverflow,
            hidden_layouts: Vec::new(),
            hints: HintBar::Bottom,
            language: Language::Auto,
            text_size: TextSize::Normal,
            contrast: false,
            clock: Clock::H24,
            wordmark: Wordmark::Both,
            game_count: true,
            glyphs: None,
            logo_size: 100,
            background_blur: 0,
            backlight: true,
            reflections: true,
            case_header: true,
            case_color: CaseColor::Platform,
            case_motion: true,
            disc_animation: true,
            glint: true,
            fades: true,
            trailers: true,
            trailer_sound: false,
            detail_screenshots: false,
            shortcut_badges: true,
            sounds: true,
            volume: 60,
            idle_dim: 10,
            setup_done: false,
            art_source: ArtSource::SteamGridDb,
            show_uninstalled: false,
            keys: KeyMap::default(),
            developer_mode: false,
            showcase_mode: false,
            layouts: LayoutLooks::default(),
            presets: Vec::new(),
            desktop_window: false,
            window_rect: None,
        }
    }
}

/// Where the launcher's window was (physical pixels on the virtual screen).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

/// The launcher's keyboard keys: the four moves and one key per pad button (named as the
/// shell's glyphs: south = A/Cross, start = Menu, select = View, ...). Each is a browser
/// `KeyboardEvent.key`, single characters in lower case (" " is Space). Arrows, Enter,
/// Escape and Backspace work as well whatever is set here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeyMap {
    pub up: String,
    pub down: String,
    pub left: String,
    pub right: String,
    pub south: String,
    pub east: String,
    pub west: String,
    pub north: String,
    pub lb: String,
    pub rb: String,
    pub ls: String,
    pub rs: String,
    pub rt: String,
    pub lt: String,
    pub start: String,
    pub select: String,
}

impl Default for KeyMap {
    /// Left hand on WASD, right hand on the mouse.
    fn default() -> Self {
        let k = |s: &str| s.to_owned();
        Self {
            up: k("w"),
            down: k("s"),
            left: k("a"),
            right: k("d"),
            south: k(" "),
            east: k("Escape"),
            west: k("c"),
            north: k("Tab"),
            lb: k("q"),
            rb: k("e"),
            ls: k("v"),
            rs: k("r"),
            rt: k("t"),
            lt: k("g"),
            start: k("f"),
            select: k("x"),
        }
    }
}

/// Physical controller inputs, named after the Xbox layout (SDL3 "gamepad" naming).
/// PlayStation: South = Cross, East = Circle, West = Square, North = Triangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    South,
    East,
    West,
    North,
    Back,
    Guide,
    Start,
    LeftStick,
    RightStick,
    LeftShoulder,
    RightShoulder,
    LeftTrigger,
    RightTrigger,
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
    /// Share / Create / capture button.
    Misc1,
    Touchpad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stick {
    Left,
    #[default]
    Right,
}

/// What a button or combo does on the desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    LeftClick,
    RightClick,
    MiddleClick,
    /// Key chord such as `"Escape"`, `"Alt+Tab"` or `"Win+Alt+R"` (parsed by sofa-input).
    Keys {
        keys: String,
    },
    VolumeUp,
    VolumeDown,
    VolumeMute,
    ToggleKeyboard,
    OpenShell,
    None,
}

impl Action {
    fn keys(keys: &str) -> Self {
        Self::Keys {
            keys: keys.to_owned(),
        }
    }
}

/// Hold `hold`, then press `press`. Works on the desktop and in games.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Combo {
    pub hold: Button,
    pub press: Button,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputSettings {
    /// Master switch for the controller mouse/keyboard on the desktop.
    pub enabled: bool,
    /// Stick that moves the pointer; the other one scrolls.
    pub mouse_stick: Stick,
    /// Radial deadzone, 0..1 of full deflection.
    pub deadzone: f32,
    /// Pointer speed at full deflection, in pixels per second at 100% display scale.
    pub mouse_speed: f32,
    /// Size of the mouse pointer while the controller moves it, in percent of what fits the
    /// screen. Never smaller than Windows' own.
    pub pointer_size: u16,
    /// Response curve exponent: 1 = linear, higher = finer control near the centre.
    pub mouse_curve: f32,
    /// Scroll speed at full deflection, in wheel notches per second.
    pub scroll_speed: f32,
    /// sofa's on-screen keyboard is typed on with the controller's pointer (A clicks a key);
    /// off, the D-pad moves between keys.
    pub osk_pointer: bool,
    /// Desktop button bindings. Guide is reserved for the shell and ignored here.
    pub bindings: BTreeMap<Button, Action>,
    pub combos: Vec<Combo>,
}

impl Default for InputSettings {
    fn default() -> Self {
        use Button::*;
        let bindings = BTreeMap::from([
            (South, Action::LeftClick),
            (West, Action::RightClick),
            (East, Action::keys("Escape")),
            (North, Action::ToggleKeyboard),
            (Start, Action::keys("Win")),
            (Back, Action::keys("Alt+Tab")),
            (LeftShoulder, Action::keys("Ctrl+Shift+Tab")),
            (RightShoulder, Action::keys("Ctrl+Tab")),
            (RightTrigger, Action::LeftClick),
            (LeftTrigger, Action::RightClick),
            (DpadUp, Action::keys("Up")),
            (DpadDown, Action::keys("Down")),
            (DpadLeft, Action::keys("Left")),
            (DpadRight, Action::keys("Right")),
        ]);
        let combo = |press, action| Combo {
            hold: RightStick,
            press,
            action,
        };
        Self {
            enabled: true,
            mouse_stick: Stick::Right,
            deadzone: 0.15,
            mouse_speed: 1400.0,
            pointer_size: 100,
            mouse_curve: 2.0,
            scroll_speed: 12.0,
            osk_pointer: false,
            bindings,
            combos: vec![
                combo(DpadLeft, Action::VolumeDown),
                combo(DpadRight, Action::VolumeUp),
                combo(DpadDown, Action::keys("Alt+Tab")),
                combo(DpadUp, Action::keys("Win+Alt+R")),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellMode {
    /// Agent + full-screen launcher.
    #[default]
    Full,
    /// Agent only: Guide minimises the foreground game instead of opening the launcher.
    Stripped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellSettings {
    pub mode: ShellMode,
    /// Navigate the launcher tile by tile (D-pad/stick) instead of with the pointer.
    pub console_selector: bool,
    /// Path to sofa-shell.exe; `None` = next to sofa-agent.exe.
    pub exe: Option<String>,
    /// The launcher stays running behind a game (comes back faster); off, it closes to give
    /// the game its memory and starts again when the game ends or Guide is pressed.
    pub keep_while_playing: bool,
    /// The launcher comes back when a game ends; off, the desktop stays.
    pub return_after_game: bool,
    /// Other launchers' in-game overlays sofa turns off (and back on when switched off).
    pub overlays_off: OverlaysOff,
}

/// One switch per launcher whose overlay sofa can turn off; all off by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlaysOff {
    pub steam: bool,
    pub ubisoft: bool,
    /// The Xbox Game Bar opening on the Guide button.
    pub game_bar: bool,
}

impl Default for ShellSettings {
    fn default() -> Self {
        Self {
            mode: ShellMode::default(),
            console_selector: true,
            exe: None,
            keep_while_playing: false,
            return_after_game: true,
            overlays_off: OverlaysOff::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StartupSettings {
    pub run_at_logon: bool,
    /// Open the launcher right after logon (Full mode only).
    pub open_shell_at_logon: bool,
}

impl Default for StartupSettings {
    fn default() -> Self {
        Self {
            run_at_logon: true,
            open_shell_at_logon: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TvBrand {
    SamsungTizen,
    LgWebos,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TvSettings {
    pub brand: TvBrand,
    /// TV IPv4 address, e.g. `192.168.1.50`.
    pub ip: String,
    /// TV MAC address for Wake-on-LAN, e.g. `AA:BB:CC:DD:EE:FF`.
    pub mac: String,
    /// Pairing token the TV issued (Samsung port 8002 / LG client key). Not a secret worth DPAPI:
    /// it only controls the TV on the local network.
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default = "yes")]
    pub off_on_sleep: bool,
    #[serde(default = "yes")]
    pub on_on_wake: bool,
}

fn yes() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_style_follows_the_connected_controller() {
        assert_eq!(
            PadStyle::from_name("DualSense Wireless Controller"),
            PadStyle::Playstation
        );
        assert_eq!(PadStyle::from_name("PS4 Controller"), PadStyle::Playstation);
        assert_eq!(
            PadStyle::from_name("Nintendo Switch Pro Controller"),
            PadStyle::Nintendo
        );
        assert_eq!(
            PadStyle::from_name("Xbox Series X Controller"),
            PadStyle::Xbox
        );
        assert_eq!(PadStyle::from_name("8BitDo Pro 2"), PadStyle::Xbox);
        assert_eq!(
            PadStyle::from_name("Steam Deck Controller"),
            PadStyle::SteamDeck
        );
    }

    #[test]
    fn window_setting_and_place_are_set_from_a_file_without_them() {
        let old: Settings = serde_json::from_str(r#"{"ui": {"clock": "h24"}}"#).unwrap();
        let s = old
            .with_change("/ui/desktop_window", serde_json::json!(true))
            .unwrap()
            .with_change(
                "/ui/window_rect",
                serde_json::json!({"x": -1200, "y": 40, "width": 1440, "height": 900, "maximized": false}),
            )
            .unwrap();
        assert!(s.ui.desktop_window);
        assert_eq!(
            s.ui.window_rect.map(|r| (r.x, r.width)),
            Some((-1200, 1440))
        );
    }

    #[test]
    fn layout_looks_and_presets_are_set_by_path() {
        let s = Settings::default()
            .with_changes(vec![
                ("/ui/layouts/wall/logo_size".into(), serde_json::json!(200)),
                (
                    "/ui/layouts/shelf/backlight".into(),
                    serde_json::json!(false),
                ),
                (
                    "/ui/presets".into(),
                    serde_json::json!([{"name": "TV", "ui": {"logo_size": 120}}]),
                ),
            ])
            .unwrap();
        assert_eq!(s.ui.layouts.wall.logo_size, Some(150), "clamped");
        assert_eq!(s.ui.layouts.shelf.backlight, Some(false));
        assert_eq!(s.ui.layouts.coverflow, LayoutLook::default());
        assert_eq!(s.ui.presets[0].name, "TV");
        // All or nothing.
        let bad = s.with_changes(vec![
            ("/ui/backlight".into(), serde_json::json!(false)),
            ("/ui/layouts/wall/nope".into(), serde_json::json!(1)),
        ]);
        assert!(bad.is_err());
        assert!(
            !Settings::default().ui.show_uninstalled,
            "hidden by default"
        );
    }

    #[test]
    fn case_colors_are_names_or_rgb() {
        let json = r#"["red",[16,124,16]]"#;
        let colors: Vec<CaseColor> = serde_json::from_str(json).unwrap();
        assert_eq!(colors, [CaseColor::Red, CaseColor::Rgb([16, 124, 16])]);
        assert_eq!(serde_json::to_string(&colors).unwrap(), json);
        assert!(serde_json::from_str::<CaseColor>("[256,0,0]").is_err());
        assert!(serde_json::from_str::<CaseColor>(r#""purple""#).is_err());
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let s = Settings::load(&dir.path().join(FILE_NAME)).unwrap();
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join(FILE_NAME);
        let mut s = Settings::default();
        s.input.deadzone = 0.2;
        s.tv = Some(TvSettings {
            brand: TvBrand::SamsungTizen,
            ip: "192.168.1.50".into(),
            mac: "AA:BB:CC:DD:EE:FF".into(),
            token: None,
            off_on_sleep: true,
            on_on_wake: true,
        });
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), s);
    }

    #[test]
    fn save_keeps_backup_and_load_falls_back_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut s = Settings::default();
        s.input.deadzone = 0.25;
        s.save(&path).unwrap();
        s.input.deadzone = 0.3;
        s.save(&path).unwrap();
        std::fs::write(&path, "").unwrap();
        let (loaded, origin) = Settings::load_with_origin(&path).unwrap();
        assert_eq!(origin, Origin::Backup);
        assert_eq!(loaded.input.deadzone, 0.25);
    }

    #[test]
    fn partial_file_fills_defaults() {
        let s: Settings = serde_json::from_str(r#"{"input":{"deadzone":0.3}}"#).unwrap();
        assert_eq!(s.input.deadzone, 0.3);
        assert_eq!(s.input.mouse_stick, Stick::Right);
        assert!(s.startup.run_at_logon);
        // A file from before a setting existed.
        let s: Settings = serde_json::from_str(r#"{"ui":{"logo_size":120}}"#).unwrap();
        assert_eq!((s.ui.logo_size, s.ui.background_blur), (120, 0));
        let s = s.with_change("/ui/background_blur", 200.into()).unwrap();
        assert_eq!(s.ui.background_blur, 100, "clamped");
        assert!(s.ui.hidden_layouts.is_empty());
        let s = s
            .with_change("/ui/hidden_layouts", serde_json::json!(["shelf"]))
            .unwrap();
        assert_eq!(s.ui.hidden_layouts, [CaseLayout::Shelf]);
        // From before the Desktop layout.
        let s: Settings = serde_json::from_str(
            r#"{"ui":{"default_layout":"wall","layouts":{"wall":{"backlight":false}}}}"#,
        )
        .unwrap();
        assert_eq!(s.ui.layouts.wall.backlight, Some(false));
        assert_eq!(s.ui.layouts.desktop, LayoutLook::default());
        let s = s
            .with_changes(vec![
                ("/ui/default_layout".into(), "desktop".into()),
                ("/ui/layouts/desktop/logo_size".into(), 200.into()),
            ])
            .unwrap();
        assert_eq!(s.ui.default_layout, CaseLayout::Desktop);
        assert_eq!(s.ui.layouts.desktop.logo_size, Some(150), "clamped");
        let s = s
            .with_changes(vec![
                ("/ui/default_layout".into(), "spotlight".into()),
                ("/ui/layouts/spotlight/logo_size".into(), 200.into()),
            ])
            .unwrap();
        assert_eq!(s.ui.default_layout, CaseLayout::Spotlight);
        assert_eq!(s.ui.layouts.spotlight.logo_size, Some(150), "clamped");
    }

    #[test]
    fn with_change_sets_allowed_paths_only() {
        let s = Settings::default();
        let s = s.with_change("/ui/hints", "top".into()).unwrap();
        assert_eq!(s.ui.hints, HintBar::Top);
        let s = s.with_change("/input/deadzone", 5.0.into()).unwrap();
        assert_eq!(s.input.deadzone, 0.9);
        assert!(s.with_change("/ui/hints", "sideways".into()).is_err());
        assert!(s.with_change("/ui/nope", true.into()).is_err());
        assert!(
            s.with_change("/input/bindings", serde_json::json!({}))
                .is_err()
        );
        assert!(
            s.with_change("/tv/off_on_sleep", false.into()).is_err(),
            "no TV set up"
        );
        assert!(s.with_change("/tv/token", "x".into()).is_err());
    }

    #[test]
    fn keys_change_from_the_launcher() {
        let s = Settings::default();
        let one = s
            .with_change("/ui/keys/south", serde_json::json!("Enter"))
            .unwrap();
        assert_eq!(one.ui.keys.south, "Enter");
        let mut all = serde_json::to_value(&s.ui.keys).unwrap();
        all["up"] = serde_json::json!("i");
        let r = s.with_change("/ui/keys", all).unwrap();
        assert_eq!((r.ui.keys.up.as_str(), r.ui.keys.left.as_str()), ("i", "a"));
        assert!(s.with_change("/ui/keys/up", serde_json::json!(5)).is_err());
    }

    #[test]
    fn reset_keeps_sign_in_tv_and_mapping() {
        let mut s = Settings::default();
        s.ui.case_header = false;
        s.ui.developer_mode = true;
        s.ui.showcase_mode = true;
        s.ui.keys.south = "Enter".into();
        s.ui.setup_done = true;
        s.ui.language = Language::Nl;
        s.ui.art_source = ArtSource::SteamStore;
        s.input.deadzone = 0.5;
        s.startup.run_at_logon = !s.startup.run_at_logon;
        s.tv = Some(TvSettings {
            brand: TvBrand::SamsungTizen,
            ip: "192.168.1.50".into(),
            mac: "AA:BB:CC:DD:EE:FF".into(),
            token: Some("t".into()),
            off_on_sleep: false,
            on_on_wake: false,
        });
        let r = s.with_display_and_controller_defaults();
        assert_eq!(
            r.ui,
            UiSettings {
                language: Language::Nl,
                developer_mode: true,
                showcase_mode: true,
                keys: s.ui.keys.clone(),
                setup_done: true,
                art_source: ArtSource::SteamStore,
                ..UiSettings::default()
            }
        );
        assert_eq!(r.input.deadzone, Settings::default().input.deadzone);
        assert_eq!(r.startup, s.startup);
        assert_eq!(r.tv, s.tv);
        assert_eq!(r.input.bindings, s.input.bindings);
    }

    #[test]
    fn for_shell_leaves_out_the_tv_token() {
        let s = Settings {
            tv: Some(TvSettings {
                brand: TvBrand::SamsungTizen,
                ip: "192.168.1.50".into(),
                mac: "AA:BB:CC:DD:EE:FF".into(),
                token: Some("secret".into()),
                off_on_sleep: true,
                on_on_wake: true,
            }),
            ..Default::default()
        };
        assert!(!s.for_shell().to_string().contains("secret"));
    }

    #[test]
    fn for_shell_tells_the_language() {
        let mut s = Settings::default();
        s.ui.language = Language::Nl;
        assert_eq!(s.for_shell()["dutch"], true);
        s.ui.language = Language::En;
        assert_eq!(s.for_shell()["dutch"], false);
    }

    #[test]
    fn action_json_shape() {
        let json = serde_json::to_string(&Action::keys("Alt+Tab")).unwrap();
        assert_eq!(json, r#"{"do":"keys","keys":"Alt+Tab"}"#);
    }
}
