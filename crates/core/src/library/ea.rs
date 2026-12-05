//! EA app: every installed program whose folder holds `__Installer\installerdata.xml`,
//! which the EA app writes for each game with its content ids. Started through the EA app
//! with `origin2://game/launch?offerIds=<content ids>` (Windows hands that to EALauncher).

use std::path::PathBuf;

use super::model::{Game, Launch, Source, clean_title, folder_title};
use super::registry::Program;
use super::scan::StoreScan;

/// Every EA game in Windows' installed programs whose folder still has its installer data.
pub fn scan(programs: &[Program]) -> StoreScan {
    let mut out = StoreScan::default();
    for program in programs {
        let Some(location) = program.get("InstallLocation") else {
            continue;
        };
        let dir = PathBuf::from(location.trim_matches('"').trim_end_matches('\\'));
        let xml = dir.join(r"__Installer\installerdata.xml");
        let Ok(bytes) = std::fs::read(&xml) else {
            continue;
        };
        let ids = content_ids(&String::from_utf8_lossy(&bytes));
        let Some(game) = game(&ids, program.get("DisplayName"), dir) else {
            out.errors.push(format!("{}: no content id", xml.display()));
            continue;
        };
        if !out.games.iter().any(|g| g.id == game.id) {
            out.games.push(game);
        }
    }
    out
}

/// The `<contentID>` values of an installerdata.xml, in order, without repeats.
pub fn content_ids(xml: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for part in xml.split("<contentID>").skip(1) {
        let Some((id, _)) = part.split_once("</contentID>") else {
            continue;
        };
        let id = id.trim();
        if !id.is_empty() && !ids.iter().any(|i| i == id) {
            ids.push(id.to_owned());
        }
    }
    ids
}

/// An installed game, `ea:<first content id>`. `None` without content ids.
pub fn game(ids: &[String], title: Option<&str>, dir: PathBuf) -> Option<Game> {
    let first = ids.first()?;
    let title = title.map_or_else(|| folder_title(&dir), clean_title);
    let launch = Launch::Uri {
        uri: format!("origin2://game/launch?offerIds={}", ids.join(",")),
    };
    let mut game = Game::new(format!("ea:{first}"), title, Source::Ea, launch);
    game.installed = true;
    game.install_dir = Some(dir);
    Some(game)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTALLER_DATA: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<DiPManifest version="4.0">
  <contentIDs>
    <contentID>1026023</contentID>
    <contentID> 1035052 </contentID>
    <contentID>1026023</contentID>
  </contentIDs>
  <gameTitles><gameTitle locale="en_US">Battlefield 1</gameTitle></gameTitles>
</DiPManifest>"#;

    #[test]
    fn reads_content_ids_once_each() {
        assert_eq!(content_ids(INSTALLER_DATA), ["1026023", "1035052"]);
        assert!(content_ids("<DiPManifest/>").is_empty());
    }

    #[test]
    fn game_launches_every_content_id_through_the_ea_app() {
        let ids = content_ids(INSTALLER_DATA);
        let g = game(
            &ids,
            Some("Battlefield™ 1"),
            PathBuf::from(r"C:\EA Games\Battlefield 1"),
        )
        .unwrap();
        assert_eq!(g.id, "ea:1026023");
        assert_eq!(g.title, "Battlefield 1");
        assert_eq!(g.source, Source::Ea);
        assert!(g.installed);
        assert_eq!(
            g.launch,
            Launch::Uri {
                uri: "origin2://game/launch?offerIds=1026023,1035052".into()
            }
        );
        let unnamed = game(&ids, None, PathBuf::from(r"C:\EA Games\Battlefield 1")).unwrap();
        assert_eq!(unnamed.title, "Battlefield 1");
        assert!(game(&[], None, PathBuf::from(r"C:\x")).is_none());
    }
}
