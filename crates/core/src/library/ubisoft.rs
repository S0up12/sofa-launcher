//! Ubisoft Connect: installed games from
//! `HKLM\SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs\<id>\InstallDir`, named by their
//! `Uplay Install <id>` entry in Windows' installed programs (else the folder). Started
//! through Ubisoft Connect with `uplay://launch/<id>`.

use std::path::PathBuf;

use super::model::{Game, Launch, Source, clean_title, folder_title};
use super::registry::{Hive, Program, read_string, subkeys};
use super::scan::StoreScan;

/// The client writes the 32-bit view; the 64-bit one is a fallback.
const INSTALLS: [&str; 2] = [
    r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs",
    r"SOFTWARE\Ubisoft\Launcher\Installs",
];

/// Every Ubisoft game whose install folder still exists.
pub fn scan(programs: &[Program]) -> StoreScan {
    let mut out = StoreScan::default();
    for root in INSTALLS {
        for id in subkeys(Hive::LocalMachine, root).unwrap_or_default() {
            if out.games.iter().any(|g| g.id == ubisoft_id(&id)) {
                continue;
            }
            let Some(raw) = read_string(Hive::LocalMachine, &format!(r"{root}\{id}"), "InstallDir")
            else {
                continue;
            };
            let dir = install_dir(&raw);
            if !dir.is_dir() {
                continue;
            }
            let entry = format!("Uplay Install {id}");
            let title = programs
                .iter()
                .find(|p| p.key.eq_ignore_ascii_case(&entry))
                .and_then(|p| p.get("DisplayName"))
                .map(str::to_owned);
            out.games.push(game(&id, title, dir));
        }
    }
    out
}

/// `ubisoft:<id>`
pub fn ubisoft_id(id: &str) -> String {
    format!("ubisoft:{id}")
}

/// `InstallDir` as a path: the client writes forward slashes and a trailing one.
pub fn install_dir(raw: &str) -> PathBuf {
    PathBuf::from(raw.trim().replace('/', "\\").trim_end_matches('\\'))
}

/// An installed game; without a title it is named after its folder.
pub fn game(id: &str, title: Option<String>, dir: PathBuf) -> Game {
    let title = title.map_or_else(|| folder_title(&dir), |t| clean_title(&t));
    let launch = Launch::Uri {
        uri: format!("uplay://launch/{id}"),
    };
    let mut game = Game::new(ubisoft_id(id), title, Source::Ubisoft, launch);
    game.installed = true;
    game.install_dir = Some(dir);
    game
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_dir_uses_backslashes_without_a_trailing_one() {
        let dir =
            install_dir("C:/Program Files (x86)/Ubisoft/Ubisoft Game Launcher/games/Far Cry 5/");
        assert_eq!(
            dir,
            PathBuf::from(r"C:\Program Files (x86)\Ubisoft\Ubisoft Game Launcher\games\Far Cry 5")
        );
    }

    #[test]
    fn game_launches_through_ubisoft_connect() {
        let g = game("635", None, PathBuf::from(r"D:\Games\Far Cry 5"));
        assert_eq!(g.id, "ubisoft:635");
        assert_eq!(g.title, "Far Cry 5");
        assert_eq!(g.source, Source::Ubisoft);
        assert!(g.installed);
        assert_eq!(
            g.launch,
            Launch::Uri {
                uri: "uplay://launch/635".into()
            }
        );
        let named = game("635", Some("Far Cry® 5".into()), PathBuf::from(r"D:\x"));
        assert_eq!(named.title, "Far Cry 5");
    }
}
