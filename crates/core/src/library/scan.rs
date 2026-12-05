//! Run every store scanner and collect the results without failing as a whole.

use std::path::{Path, PathBuf};

use super::model::{Game, Source};
use super::registry::{Program, installed_programs, uninstall_command};
use super::{battlenet, ea, epic, folders, gog, rockstar, steam, steam_cache, ubisoft, xbox};

/// A problem while scanning one store or one file.
#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("VDF parse: {0}")]
    Vdf(String),
    #[error("JSON parse: {0}")]
    Json(#[from] serde_json::Error),
    #[error("missing field {0:?}")]
    Missing(&'static str),
    #[error("invalid {field}: {value:?}")]
    Invalid { field: &'static str, value: String },
}

/// Result of scanning one store: what was found plus non-fatal problems.
#[derive(Debug, Default)]
pub struct StoreScan {
    pub games: Vec<Game>,
    /// One message per file or step that failed.
    pub errors: Vec<String>,
}

/// Result of [`scan_all`].
#[derive(Debug, Default)]
pub struct ScanReport {
    pub games: Vec<Game>,
    /// Human-readable problems, prefixed with the store name.
    pub errors: Vec<String>,
    /// Stores that scanned without any error. Pass to
    /// [`super::Library::merge_scan_for`] so a failed store does not get every game marked
    /// uninstalled.
    pub complete: Vec<Source>,
}

impl ScanReport {
    fn add(&mut self, source: Source, label: &str, scan: StoreScan) {
        if scan.errors.is_empty() {
            self.complete.push(source);
        }
        self.errors
            .extend(scan.errors.into_iter().map(|e| format!("{label}: {e}")));
        self.games.extend(scan.games);
    }
}

/// Scan every store on this machine. A store that is not installed contributes nothing
/// and counts as complete.
pub fn scan_all() -> ScanReport {
    let mut report = ScanReport::default();
    // Owned games come from the stores' own caches; a cache that cannot be read adds
    // nothing and is no scan error (the installed games are what must be right).
    let steam = match steam::find_root() {
        Some(root) => {
            let mut scan = steam::scan(&root);
            add_owned(&mut scan.games, steam_cache::owned_games(&root));
            scan
        }
        None => StoreScan::default(),
    };
    report.add(Source::Steam, "Steam", steam);
    let mut epic = match epic::default_manifests_dir() {
        Some(dir) => epic::scan(&dir),
        None => StoreScan::default(),
    };
    if let Some(cache) = epic::default_catalog_cache() {
        add_owned(&mut epic.games, epic::owned_games(&cache));
    }
    report.add(Source::Epic, "Epic", epic);
    report.add(Source::Gog, "GOG", gog::scan());
    report.add(Source::Rockstar, "Rockstar", rockstar::scan());
    let programs = installed_programs();
    report.add(Source::Ea, "EA", ea::scan(&programs));
    report.add(Source::Ubisoft, "Ubisoft", ubisoft::scan(&programs));
    let db = battlenet::product_db();
    report.add(
        Source::Battlenet,
        "Battle.net",
        battlenet::scan(&programs, &db),
    );
    let roots = folders::game_roots();
    report.add(Source::Xbox, "Xbox", xbox::scan(&roots));
    let mut folder = folders::scan(&roots);
    drop_store_overlaps(&mut folder.games, &report.games);
    report.add(Source::Folder, "Game folders", folder);
    mark_uninstallable(&mut report.games, &programs);
    report
}

/// Which installed games can be uninstalled from sofa: Steam's through Steam, the rest
/// when Windows lists an uninstaller for their folder. Epic and Xbox games have none.
fn mark_uninstallable(games: &mut [Game], programs: &[Program]) {
    for game in games.iter_mut().filter(|g| g.installed) {
        game.uninstall = match game.source {
            Source::Steam => true,
            Source::Epic | Source::Xbox | Source::Manual => false,
            _ => game
                .install_dir
                .as_deref()
                .is_some_and(|dir| uninstall_command(programs, dir).is_some()),
        };
    }
}

/// Drop folder games that are (inside or around) a store game's install folder, so a
/// store library or a store game in `D:\Games` does not show up twice.
fn drop_store_overlaps(folder_games: &mut Vec<Game>, store_games: &[Game]) {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    let store_dirs: Vec<PathBuf> = store_games
        .iter()
        .filter_map(|g| g.install_dir.as_deref().map(lower))
        .collect();
    folder_games.retain(|g| {
        let Some(dir) = g.install_dir.as_deref().map(lower) else {
            return true;
        };
        !store_dirs
            .iter()
            .any(|s| s.starts_with(&dir) || dir.starts_with(s))
    });
}

/// Append owned-but-not-installed games (e.g. from [`steam::parse_owned_games_json`])
/// whose id is not already in `games`.
pub fn add_owned(games: &mut Vec<Game>, owned: Vec<Game>) {
    for game in owned {
        if !games.iter().any(|g| g.id == game.id) {
            games.push(game);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::model::Launch;

    fn game(id: &str, dir: &str) -> Game {
        let launch = Launch::Uri { uri: String::new() };
        let mut g = Game::new(id.into(), id.into(), Source::Folder, launch);
        g.install_dir = Some(PathBuf::from(dir));
        g
    }

    #[test]
    fn folder_games_overlapping_a_store_game_are_dropped() {
        let store = [
            game("steam:1", r"D:\Games\SteamLibrary\steamapps\common\Portal"),
            game("rockstar:GTA", r"D:\Games\GTA V"),
        ];
        let mut folder = vec![
            game("a", r"D:\Games\SteamLibrary"),
            game("b", r"D:\games\gta v"),
            game("c", r"D:\Games\GTA"),
            game("d", r"D:\Games\Bloodborne"),
        ];
        drop_store_overlaps(&mut folder, &store);
        let ids: Vec<_> = folder.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, ["c", "d"]);
    }
}
