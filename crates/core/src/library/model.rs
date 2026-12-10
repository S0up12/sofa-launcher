//! Game entries as stored in `library.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::settings::CaseColor;

/// Where a game came from. Store sources are refreshed by scans; `Manual` entries are
/// only changed by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Steam,
    Epic,
    Gog,
    /// Rockstar Games Launcher (registry).
    Rockstar,
    /// EA app (installer data in the game folder).
    Ea,
    /// Ubisoft Connect (registry).
    Ubisoft,
    /// Battle.net (the client's product.db).
    Battlenet,
    /// Xbox app / GDK package in an Xbox games folder.
    Xbox,
    /// A game folder with no store we know (e.g. `D:\Games\<game>`).
    Folder,
    Manual,
}

impl Source {
    /// The store sources a full scan covers (everything except `Manual`).
    pub const STORES: [Source; 9] = [
        Source::Steam,
        Source::Epic,
        Source::Gog,
        Source::Rockstar,
        Source::Ea,
        Source::Ubisoft,
        Source::Battlenet,
        Source::Xbox,
        Source::Folder,
    ];
}

/// How to start a game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Launch {
    /// Open a URI with the shell (e.g. `steam://rungameid/620`).
    Uri { uri: String },
    /// Start an executable directly.
    Exe {
        path: PathBuf,
        #[serde(default)]
        args: Vec<String>,
        /// `None` = the executable's folder.
        #[serde(default)]
        working_dir: Option<PathBuf>,
    },
}

/// Cached artwork files (normally under `%APPDATA%\sofa\art\`). All user-owned.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Art {
    /// Portrait tile (SteamGridDB "grid").
    pub grid: Option<PathBuf>,
    /// Wide background.
    pub hero: Option<PathBuf>,
    /// Transparent title logo.
    pub logo: Option<PathBuf>,
    /// The user's print for the disc; `None` prints the cover.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disc: Option<PathBuf>,
    /// The user's placement of the disc's print; `None` fills the disc. Cleared when what
    /// is printed changes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disc_fit: Option<ArtFit>,
    /// Square icon.
    pub icon: Option<PathBuf>,
    /// The icon was looked up (apart from `searched`: libraries from before icons have that
    /// set).
    pub icon_searched: bool,
    /// SteamGridDB was asked (or the user picked art): never fill in automatically again,
    /// so "use the generated cover" sticks.
    pub searched: bool,
    /// The name the user last searched SteamGridDB under in the art picker (empty: the
    /// automatic match); the picker starts with it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub search: String,
}

/// How the user placed the cover art in the case's window. Integers so the IPC messages
/// stay `Eq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtFit {
    /// Size in percent of the image just filling the window.
    pub zoom: u16,
    /// The image centre's offset from the window centre, per mille of its width / height.
    pub x: i16,
    pub y: i16,
}

/// One launcher tile.
///
/// Store fields (`title`, `installed`, `install_dir`, `launch`, `update_pending`,
/// `uninstall`) are
/// refreshed by every scan; user fields (`favorite`, `hidden`, `direct_pad`,
/// `last_played`, `playtime_secs`, `art`, `case_color`, `art_fit`) are only changed by the user or the play tracker;
/// `native_pad` and `about` are looked up once per game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    /// Stable id: `steam:<appid>`, `epic:<AppName>`, `gog:<gameId>`, `rockstar:<key>`,
    /// `ea:<contentID>`, `ubisoft:<id>`, `battlenet:<product code>`,
    /// `xbox:<PackageFamilyName>`, `folder:<hash>` or `exe:<hash>`.
    pub id: String,
    pub title: String,
    pub source: Source,
    pub installed: bool,
    #[serde(default)]
    pub install_dir: Option<PathBuf>,
    pub launch: Launch,
    /// Store reports an update queued or in progress (Steam only for now).
    #[serde(default)]
    pub update_pending: bool,
    /// The store or Windows can uninstall it (Steam, or an entry in Windows' installed
    /// programs for its folder); the command is looked up again when asked.
    #[serde(default)]
    pub uninstall: bool,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub hidden: bool,
    /// The user's controller choice: `Some(true)` = the game reads the real controller
    /// itself (no virtual Xbox pad), `Some(false)` = virtual Xbox pad. `None` = automatic
    /// ([`Game::native_pad`]).
    #[serde(default)]
    pub direct_pad: Option<bool>,
    /// The game supports the DualSense itself (looked up once, Steam store categories).
    /// `None` = not looked up yet.
    #[serde(default)]
    pub native_pad: Option<bool>,
    /// Unix seconds of the last launch.
    #[serde(default)]
    pub last_played: Option<u64>,
    #[serde(default)]
    pub playtime_secs: u64,
    #[serde(default)]
    pub art: Art,
    /// The user's case colour for this game; `None` follows the setting.
    #[serde(default)]
    pub case_color: Option<CaseColor>,
    /// The user's placement of the cover art; `None` fills the window. Cleared when
    /// the cover changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art_fit: Option<ArtFit>,
    /// What the game is about (looked up once, Steam store). `None` = not looked up yet;
    /// an empty one = nothing found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<About>,
}

/// One Steam achievement, as the Steam client caches it on this PC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Achievement {
    pub name: String,
    /// Empty for a hidden one not yet earned.
    pub description: String,
    /// Its icon (the grey one while locked); empty: none.
    pub icon: String,
    /// When it was earned (Unix seconds; 0 if Steam kept no time); `None`: locked.
    pub unlocked: Option<u64>,
    /// Steam hides it until it is earned.
    pub hidden: bool,
}

/// A game's store blurb and facts, for the details view.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub developer: String,
    /// As the store writes it ("15 Feb, 2017").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub released: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    /// The store's main trailer: a DASH manifest of H.264 chunks (the store serves no
    /// plain video files).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub trailer: String,
    /// The store's screenshots (full size, in its order).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screenshots: Vec<String>,
}

impl Game {
    /// A game with the given store fields, not installed, and empty user fields.
    pub fn new(id: String, title: String, source: Source, launch: Launch) -> Self {
        Self {
            id,
            title,
            source,
            installed: false,
            install_dir: None,
            launch,
            update_pending: false,
            uninstall: false,
            favorite: false,
            hidden: false,
            direct_pad: None,
            native_pad: None,
            last_played: None,
            playtime_secs: 0,
            art: Art::default(),
            case_color: None,
            art_fit: None,
            about: None,
        }
    }

    /// Whether the game gets the real controller: the user's choice, else the lookup.
    pub fn uses_direct_pad(&self) -> bool {
        self.direct_pad.or(self.native_pad).unwrap_or(false)
    }

    /// A manually added executable (installed, launched directly from its folder).
    pub fn manual(title: String, exe: PathBuf) -> Self {
        let mut game = Self::new(
            exe_id(&exe),
            title,
            Source::Manual,
            Launch::Exe {
                path: exe.clone(),
                args: Vec::new(),
                working_dir: None,
            },
        );
        game.installed = true;
        game.install_dir = exe.parent().map(Path::to_path_buf);
        game
    }
}

/// `steam:<appid>`
pub fn steam_id(appid: u32) -> String {
    format!("steam:{appid}")
}

/// `epic:<AppName>`
pub fn epic_id(app_name: &str) -> String {
    format!("epic:{app_name}")
}

/// `gog:<gameId>`
pub fn gog_id(game_id: &str) -> String {
    format!("gog:{game_id}")
}

/// A store's display name without trademark signs (`Far Cry® 5` -> `Far Cry 5`), so art
/// lookups match.
pub fn clean_title(name: &str) -> String {
    name.replace(['™', '®', '©'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A game folder's name, as the title when the store gives none.
pub fn folder_title(dir: &Path) -> String {
    dir.file_name().map_or_else(
        || dir.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// `exe:<16 hex digits>`: FNV-1a 64 of the lowercased path. Stable across runs and Rust
/// versions (unlike `DefaultHasher`), so the id survives restarts.
pub fn exe_id(path: &Path) -> String {
    format!("exe:{:016x}", path_hash(path))
}

/// `folder:<16 hex digits>`: like [`exe_id`], for a game folder.
pub fn folder_id(dir: &Path) -> String {
    format!("folder:{:016x}", path_hash(dir))
}

fn path_hash(path: &Path) -> u64 {
    let lowered = path.to_string_lossy().to_lowercase();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in lowered.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}
