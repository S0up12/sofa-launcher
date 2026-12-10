//! Steam: installed games from `libraryfolders.vdf` + `appmanifest_*.acf` (play stats from
//! `userdata\*\config\localconfig.vdf`), and owned games
//! from a Steam Web API `IPlayerService/GetOwnedGames` response.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use keyvalues_parser::{Obj, Value};
use serde::Deserialize;

use super::model::{Game, Launch, Source, steam_id};
use super::registry::{self, Hive};
use super::scan::{ScanError, StoreScan};

/// Default install location when the registry has no `SteamPath`.
pub const DEFAULT_ROOT: &str = r"C:\Program Files (x86)\Steam";

/// `StateFlags` bits (Steam client `EAppState`). Values agree across Lutris
/// `docs/steam.rst` ("AppState" table) and newer `k_EAppState*` headers; only the low,
/// stable bits are used here.
pub mod state {
    /// `StateUpdateRequired`: an update is queued.
    pub const UPDATE_REQUIRED: u32 = 0x2;
    /// `StateFullyInstalled`: the game can be played.
    pub const FULLY_INSTALLED: u32 = 0x4;
    /// `StateUpdateRunning`.
    pub const UPDATE_RUNNING: u32 = 0x100;
    /// `StateUpdatePaused`.
    pub const UPDATE_PAUSED: u32 = 0x200;
    /// `StateUpdateStarted`.
    pub const UPDATE_STARTED: u32 = 0x400;
    /// Any bit meaning "an update is queued or in progress".
    pub const ANY_UPDATE: u32 = UPDATE_REQUIRED | UPDATE_RUNNING | UPDATE_PAUSED | UPDATE_STARTED;
}

/// App ids that are tools/runtimes, not games.
const NOT_GAMES: &[u32] = &[
    228_980,   // Steamworks Common Redistributables
    250_820,   // SteamVR
    1_070_560, // Steam Linux Runtime 1.0 (scout)
    1_391_110, // Steam Linux Runtime 2.0 (soldier)
    1_628_350, // Steam Linux Runtime 3.0 (sniper)
    1_493_710, // Proton Experimental
    1_826_330, // Proton EasyAntiCheat Runtime
    1_161_040, // Proton BattlEye Runtime
    858_280,   // Proton 3.7
    930_400,   // Proton 3.16
    961_940,   // Proton 4.2
    1_054_830, // Proton 4.11
    1_113_280, // Proton 5.0
    1_245_040, // Proton 5.13
    1_420_170, // Proton 6.3
    1_580_130, // Proton 7.0
    2_348_590, // Proton 8.0
    2_805_730, // Proton 9.0
];

/// True for Steam tools/runtimes that should never be tiles.
pub fn is_not_game(appid: u32) -> bool {
    NOT_GAMES.contains(&appid)
}

/// Steam install folder: `HKCU\Software\Valve\Steam\SteamPath`, else [`DEFAULT_ROOT`].
/// `None` if neither exists.
pub fn find_root() -> Option<PathBuf> {
    registry::read_string(Hive::CurrentUser, r"Software\Valve\Steam", "SteamPath")
        // SteamPath uses forward slashes ("c:/program files (x86)/steam").
        .map(|p| PathBuf::from(p.replace('/', r"\")))
        .filter(|p| p.is_dir())
        .or_else(|| Some(PathBuf::from(DEFAULT_ROOT)).filter(|p| p.is_dir()))
}

/// Scan every library folder under `root`. Missing library folders (unplugged drives) are
/// skipped silently, so their games end up uninstalled after a merge.
pub fn scan(root: &Path) -> StoreScan {
    let mut out = StoreScan::default();
    let vdf_path = root.join("steamapps").join("libraryfolders.vdf");
    let mut libraries = match std::fs::read_to_string(&vdf_path) {
        Ok(text) => parse_library_folders(&text).unwrap_or_else(|e| {
            out.errors.push(format!("{}: {e}", vdf_path.display()));
            Vec::new()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            out.errors.push(format!("{}: {e}", vdf_path.display()));
            Vec::new()
        }
    };
    push_unique(&mut libraries, root.to_path_buf());
    let stats = local_stats(root);

    for library in &libraries {
        let steamapps = library.join("steamapps");
        let Ok(entries) = std::fs::read_dir(&steamapps) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                continue;
            }
            let parsed = std::fs::read_to_string(&path)
                .map_err(|source| ScanError::Io {
                    path: path.clone(),
                    source,
                })
                .and_then(|text| parse_app_manifest(&text));
            match parsed {
                Ok(manifest) => out.games.extend(manifest.to_game(library).map(|mut g| {
                    if let Some(&(minutes, last)) = stats.get(&manifest.appid) {
                        g.playtime_secs = minutes.saturating_mul(60);
                        g.last_played = (last > 0).then_some(last);
                    }
                    g
                })),
                Err(e) => out.errors.push(format!("{}: {e}", path.display())),
            }
        }
    }
    out
}

/// Steam's own play stats per app id, `(minutes, last played unix secs)`, from every
/// account's `userdata\<id>\config\localconfig.vdf` (the highest value per app wins).
/// Unreadable files are skipped: stats are a nicety, not worth failing the scan.
fn local_stats(root: &Path) -> HashMap<u32, (u64, u64)> {
    let mut stats: HashMap<u32, (u64, u64)> = HashMap::new();
    let Ok(users) = std::fs::read_dir(root.join("userdata")) else {
        return stats;
    };
    for user in users.flatten() {
        let path = user.path().join("config").join("localconfig.vdf");
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        for (appid, (minutes, last)) in parse_local_stats(&text).unwrap_or_default() {
            let e = stats.entry(appid).or_default();
            *e = (e.0.max(minutes), e.1.max(last));
        }
    }
    stats
}

/// The shortcut of Steam's overlay as Steam writes it (`Shift<tab>KEY_TAB`), from the account
/// used last. `None` if it was never changed.
pub fn overlay_shortcut(root: &Path) -> Option<String> {
    let path = std::fs::read_dir(root.join("userdata"))
        .ok()?
        .flatten()
        .map(|user| user.path().join("config").join("localconfig.vdf"))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .max()?
        .1;
    parse_overlay_shortcut(&std::fs::read_to_string(path).ok()?)
}

/// `UserLocalConfigStore > system > InGameOverlayShortcutKey` from a `localconfig.vdf`.
pub fn parse_overlay_shortcut(text: &str) -> Option<String> {
    parse_system_key(text, "InGameOverlayShortcutKey")
}

/// `UserLocalConfigStore > system > <key>` from a `localconfig.vdf`.
pub fn parse_system_key(text: &str, key: &str) -> Option<String> {
    let vdf = keyvalues_parser::parse(text).ok()?;
    let system = get_obj(vdf.value.get_obj()?, "system")?;
    get_str(system, key).map(str::to_owned)
}

/// `UserLocalConfigStore > Software > Valve > Steam > apps > <appid> > Playtime / LastPlayed`
/// from a `localconfig.vdf`. Apps without either value are left out.
pub fn parse_local_stats(text: &str) -> Result<HashMap<u32, (u64, u64)>, ScanError> {
    let vdf = keyvalues_parser::parse(text).map_err(|e| ScanError::Vdf(e.to_string()))?;
    let mut obj = vdf
        .value
        .get_obj()
        .ok_or(ScanError::Missing("UserLocalConfigStore"))?;
    for key in ["Software", "Valve", "Steam", "apps"] {
        obj = get_obj(obj, key).ok_or(ScanError::Missing("apps"))?;
    }
    let num = |o: &Obj<'_>, k| get_str(o, k).and_then(|s| s.parse::<u64>().ok());
    Ok(obj
        .iter()
        .filter_map(|(key, values)| {
            let appid = key.parse().ok()?;
            let app = values.iter().find_map(Value::get_obj)?;
            let (minutes, last) = (num(app, "Playtime"), num(app, "LastPlayed"));
            (minutes.is_some() || last.is_some())
                .then(|| (appid, (minutes.unwrap_or(0), last.unwrap_or(0))))
        })
        .collect())
}

/// Library folder paths from `libraryfolders.vdf` (current format with `"path"` objects,
/// and the old format with plain `"1" "D:\\SteamLibrary"` entries).
pub fn parse_library_folders(text: &str) -> Result<Vec<PathBuf>, ScanError> {
    let vdf = keyvalues_parser::parse(text).map_err(|e| ScanError::Vdf(e.to_string()))?;
    let obj = vdf
        .value
        .get_obj()
        .ok_or(ScanError::Missing("libraryfolders"))?;
    let mut paths = Vec::new();
    for (key, values) in obj.iter() {
        if !key.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        for value in values {
            let path = match value {
                Value::Str(s) => Some(s.as_ref()),
                Value::Obj(o) => get_str(o, "path"),
            };
            if let Some(path) = path.filter(|p| !p.is_empty()) {
                push_unique(&mut paths, PathBuf::from(path));
            }
        }
    }
    Ok(paths)
}

/// The fields sofa needs from an `appmanifest_<appid>.acf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppManifest {
    pub appid: u32,
    pub name: String,
    /// Folder name under `<library>\steamapps\common\`.
    pub installdir: String,
    pub state_flags: u32,
}

impl AppManifest {
    /// `StateFlags` has [`state::FULLY_INSTALLED`].
    pub fn is_installed(&self) -> bool {
        self.state_flags & state::FULLY_INSTALLED != 0
    }

    /// `StateFlags` has any of [`state::ANY_UPDATE`].
    pub fn is_update_pending(&self) -> bool {
        self.state_flags & state::ANY_UPDATE != 0
    }

    /// A library entry for this app in `library`, or `None` for tools/runtimes.
    pub fn to_game(&self, library: &Path) -> Option<Game> {
        if is_not_game(self.appid) {
            return None;
        }
        let mut game = Game::new(
            steam_id(self.appid),
            self.name.clone(),
            Source::Steam,
            Launch::Uri {
                uri: format!("steam://rungameid/{}", self.appid),
            },
        );
        game.installed = self.is_installed();
        game.update_pending = self.is_update_pending();
        if !self.installdir.is_empty() {
            game.install_dir = Some(
                library
                    .join("steamapps")
                    .join("common")
                    .join(&self.installdir),
            );
        }
        Some(game)
    }
}

/// Parse an `appmanifest_*.acf` (`"AppState" { "appid" ... }`). Keys match case-insensitively.
pub fn parse_app_manifest(text: &str) -> Result<AppManifest, ScanError> {
    let vdf = keyvalues_parser::parse(text).map_err(|e| ScanError::Vdf(e.to_string()))?;
    let obj = vdf.value.get_obj().ok_or(ScanError::Missing("AppState"))?;
    let appid_text = get_str(obj, "appid").ok_or(ScanError::Missing("appid"))?;
    let appid = appid_text.parse().map_err(|_| ScanError::Invalid {
        field: "appid",
        value: appid_text.to_owned(),
    })?;
    let state_flags = match get_str(obj, "StateFlags") {
        Some(s) => s.parse().map_err(|_| ScanError::Invalid {
            field: "StateFlags",
            value: s.to_owned(),
        })?,
        None => 0,
    };
    Ok(AppManifest {
        appid,
        name: get_str(obj, "name")
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Steam app {appid}")),
        installdir: get_str(obj, "installdir").unwrap_or_default().to_owned(),
        state_flags,
    })
}

#[derive(Deserialize)]
struct OwnedGamesResponse {
    #[serde(default)]
    response: OwnedGames,
}

#[derive(Deserialize, Default)]
struct OwnedGames {
    #[serde(default)]
    games: Vec<OwnedGame>,
}

#[derive(Deserialize)]
struct OwnedGame {
    appid: u32,
    /// Only present with `include_appinfo=1`.
    name: Option<String>,
    /// Minutes.
    #[serde(default)]
    playtime_forever: u64,
    /// Unix seconds, 0 = never.
    #[serde(default)]
    rtime_last_played: u64,
}

/// Games from a `GetOwnedGames` JSON response (request it with `include_appinfo=1` for
/// titles). All are `installed = false` with launch `steam://install/<appid>`; Steam's
/// playtime/last-played seed the user fields of new entries. No networking here.
pub fn parse_owned_games_json(json: &str) -> Result<Vec<Game>, ScanError> {
    let parsed: OwnedGamesResponse = serde_json::from_str(json)?;
    Ok(parsed
        .response
        .games
        .into_iter()
        .filter(|g| !is_not_game(g.appid))
        .map(|g| {
            let mut game = Game::new(
                steam_id(g.appid),
                g.name.unwrap_or_else(|| format!("Steam app {}", g.appid)),
                Source::Steam,
                Launch::Uri {
                    uri: format!("steam://install/{}", g.appid),
                },
            );
            game.playtime_secs = g.playtime_forever.saturating_mul(60);
            game.last_played = (g.rtime_last_played > 0).then_some(g.rtime_last_played);
            game
        })
        .collect())
}

/// First string value under `key` (ASCII case-insensitive).
fn get_str<'a>(obj: &'a Obj<'_>, key: &str) -> Option<&'a str> {
    obj.iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(key))
        .flat_map(|(_, values)| values.iter())
        .find_map(Value::get_str)
}

fn get_obj<'a>(obj: &'a Obj<'a>, key: &str) -> Option<&'a Obj<'a>> {
    obj.iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(key))
        .flat_map(|(_, values)| values.iter())
        .find_map(Value::get_obj)
}

/// Push `path` unless an equal path (ASCII case-insensitive, Windows semantics) is present.
fn push_unique(paths: &mut Vec<PathBuf>, path: PathBuf) {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .replace('/', r"\")
            .to_lowercase()
    };
    let key = norm(&path);
    if !paths.iter().any(|p| norm(p) == key) {
        paths.push(path);
    }
}
