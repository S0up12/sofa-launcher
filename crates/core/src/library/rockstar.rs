//! Rockstar Games Launcher: installed games from the registry
//! (`HKLM\SOFTWARE\WOW6432Node\Rockstar Games\<title>\InstallFolder`).

use std::path::PathBuf;

use super::folders::pick_exe;
use super::model::{Game, Launch, Source};
use super::registry::{Hive, read_string, subkeys};
use super::scan::StoreScan;

const KEY: &str = r"SOFTWARE\WOW6432Node\Rockstar Games";

/// Sub-keys that are the launcher itself, not games.
const NOT_GAMES: &[&str] = &["Launcher", "Rockstar Games Social Club"];

/// Every Rockstar game whose install folder still exists. Launched through its own exe
/// (e.g. `PlayGTAV.exe`), which starts the Rockstar launcher when needed.
pub fn scan() -> StoreScan {
    let mut out = StoreScan::default();
    let Some(keys) = subkeys(Hive::LocalMachine, KEY) else {
        return out;
    };
    for key in keys {
        if NOT_GAMES.iter().any(|n| n.eq_ignore_ascii_case(&key)) {
            continue;
        }
        let Some(folder) = read_string(
            Hive::LocalMachine,
            &format!(r"{KEY}\{key}"),
            "InstallFolder",
        ) else {
            continue;
        };
        let dir = PathBuf::from(folder.trim_end_matches('\\'));
        let Some(exe) = pick_exe(&dir) else {
            continue;
        };
        let mut game = Game::new(
            format!("rockstar:{key}"),
            key,
            Source::Rockstar,
            Launch::Exe {
                path: exe,
                args: Vec::new(),
                working_dir: None,
            },
        );
        game.installed = true;
        game.install_dir = Some(dir);
        out.games.push(game);
    }
    out
}
