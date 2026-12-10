//! Epic Games Launcher: installed games from `*.item` manifests.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::model::{About, Game, Launch, Source, epic_id};
use super::scan::{ScanError, StoreScan};

/// `%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests`, if `ProgramData` is set.
pub fn default_manifests_dir() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|pd| {
        PathBuf::from(pd)
            .join("Epic")
            .join("EpicGamesLauncher")
            .join("Data")
            .join("Manifests")
    })
}

/// `%ProgramData%\Epic\EpicGamesLauncher\Data\Catalog\catcache.bin`: the launcher's
/// cache of the account's library.
pub fn default_catalog_cache() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|pd| {
        PathBuf::from(pd)
            .join("Epic")
            .join("EpicGamesLauncher")
            .join("Data")
            .join("Catalog")
            .join("catcache.bin")
    })
}

/// Owned games from the catalog cache, all `installed = false` with an install launch.
/// Empty when it is missing or unreadable.
pub fn owned_games(cache: &Path) -> Vec<Game> {
    std::fs::read(cache)
        .ok()
        .and_then(|bytes| parse_catalog_cache(&bytes))
        .unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogItem {
    #[serde(default)]
    id: String,
    #[serde(default)]
    namespace: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    categories: Vec<Category>,
    #[serde(default)]
    main_game_item: Option<MainGame>,
    #[serde(default)]
    release_info: Vec<Release>,
    #[serde(default)]
    description: String,
    #[serde(default)]
    developer: String,
}

#[derive(Deserialize)]
struct Category {
    path: String,
}

#[derive(Deserialize)]
struct MainGame {
    #[serde(default)]
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    #[serde(default)]
    app_id: String,
}

/// `catcache.bin`: base64 of a JSON list of catalog items. Kept: games (categories `games`
/// and `applications`) that are not add-ons or extras of another game (`mainGameItem`)
/// and not test branches.
pub fn parse_catalog_cache(bytes: &[u8]) -> Option<Vec<Game>> {
    use base64::Engine;
    let json = base64::engine::general_purpose::STANDARD
        .decode(bytes.trim_ascii())
        .ok()?;
    let items: Vec<CatalogItem> = serde_json::from_slice(&json).ok()?;
    Some(
        items
            .into_iter()
            .filter_map(|item| {
                let has = |path: &str| item.categories.iter().any(|c| c.path == path);
                let extra = has("addons") || has("digitalextras");
                let of_other = item
                    .main_game_item
                    .as_ref()
                    .is_some_and(|m| !m.id.is_empty());
                let lower = item.title.to_lowercase();
                // ponytail: test branches are told apart by name only.
                let test = lower.contains("public test") || lower.contains("test branch");
                if !has("games") || !has("applications") || extra || of_other || test {
                    return None;
                }
                let app = &item.release_info.first()?.app_id;
                if app.is_empty() || item.title.is_empty() {
                    return None;
                }
                let uri = format!(
                    "com.epicgames.launcher://apps/{}%3A{}%3A{}?action=install",
                    item.namespace, item.id, app
                );
                Some(Game::new(
                    epic_id(app),
                    item.title,
                    Source::Epic,
                    Launch::Uri { uri },
                ))
            })
            .collect(),
    )
}

/// What Epic's catalog cache says about the game `app` (its `AppName`): its blurb and
/// developer. `None` when the cache does not have it or has no blurb (for most games it
/// keeps just the title there).
pub fn catalog_about(bytes: &[u8], app: &str) -> Option<About> {
    use base64::Engine;
    let json = base64::engine::general_purpose::STANDARD
        .decode(bytes.trim_ascii())
        .ok()?;
    let items: Vec<CatalogItem> = serde_json::from_slice(&json).ok()?;
    let item = items.into_iter().find(|i| {
        i.main_game_item.as_ref().is_none_or(|m| m.id.is_empty())
            && i.release_info.iter().any(|r| r.app_id == app)
    })?;
    let summary = item
        .description
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!summary.is_empty() && !summary.eq_ignore_ascii_case(item.title.trim())).then(|| About {
        summary,
        developer: item.developer,
        ..About::default()
    })
}

/// Parse every `*.item` in `dir`. A missing folder (Epic not installed) is not an error.
pub fn scan(dir: &Path) -> StoreScan {
    let mut out = StoreScan::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
        Err(e) => {
            out.errors.push(format!("{}: {e}", dir.display()));
            return out;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let is_item = path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("item"));
        if !is_item {
            continue;
        }
        let parsed = std::fs::read_to_string(&path)
            .map_err(|source| ScanError::Io {
                path: path.clone(),
                source,
            })
            .and_then(|text| parse_item(&text));
        match parsed {
            Ok(game) => out.games.extend(game),
            Err(e) => out.errors.push(format!("{}: {e}", path.display())),
        }
    }
    out
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Item {
    display_name: Option<String>,
    app_name: String,
    #[serde(default)]
    install_location: Option<String>,
    catalog_namespace: String,
    catalog_item_id: String,
    #[serde(default, rename = "bIsIncompleteInstall")]
    incomplete: bool,
    #[serde(default)]
    main_game_app_name: Option<String>,
    #[serde(default)]
    app_categories: Option<Vec<String>>,
}

/// Parse one `.item` manifest. `Ok(None)` for DLC (`MainGameAppName != AppName`) and for
/// non-game items (`AppCategories` present without `"games"`, e.g. Unreal Engine).
///
/// `installed = !bIsIncompleteInstall`; Epic exposes no update flag here. The launch goes
/// through the launcher URI (handles login/DRM), so `LaunchExecutable` is not used.
pub fn parse_item(text: &str) -> Result<Option<Game>, ScanError> {
    let item: Item = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    let is_dlc = item
        .main_game_app_name
        .as_deref()
        .is_some_and(|main| !main.is_empty() && main != item.app_name);
    let not_game = item
        .app_categories
        .as_ref()
        .is_some_and(|cats| !cats.iter().any(|c| c == "games"));
    if is_dlc || not_game {
        return Ok(None);
    }
    let uri = format!(
        "com.epicgames.launcher://apps/{}%3A{}%3A{}?action=launch&silent=true",
        item.catalog_namespace, item.catalog_item_id, item.app_name
    );
    let title = item
        .display_name
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| item.app_name.clone());
    let mut game = Game::new(
        epic_id(&item.app_name),
        title,
        Source::Epic,
        Launch::Uri { uri },
    );
    game.installed = !item.incomplete;
    game.install_dir = item
        .install_location
        .filter(|l| !l.is_empty())
        .map(PathBuf::from);
    Ok(Some(game))
}
