//! Steam parsing against fixtures, plus a scan over a fake library tree in a temp dir.

use std::path::{Path, PathBuf};

use sofa_core::library::steam::{self, AppManifest};
use sofa_core::library::{Launch, Source};

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/steam")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn library_folders_current_format() {
    let paths = steam::parse_library_folders(&fixture("libraryfolders.vdf")).unwrap();
    assert_eq!(
        paths,
        vec![
            PathBuf::from(r"C:\Program Files (x86)\Steam"),
            PathBuf::from(r"D:\SteamLibrary")
        ]
    );
}

#[test]
fn library_folders_old_format() {
    let text = r#""LibraryFolders"
{
	"TimeNextStatsReport"		"1700000000"
	"ContentStatsID"		"-123"
	"1"		"D:\\SteamLibrary"
	"2"		"E:\\Games\\Steam"
}"#;
    let paths = steam::parse_library_folders(text).unwrap();
    assert_eq!(
        paths,
        vec![
            PathBuf::from(r"D:\SteamLibrary"),
            PathBuf::from(r"E:\Games\Steam")
        ]
    );
}

#[test]
fn library_folders_garbage_is_error() {
    assert!(steam::parse_library_folders("\"x\" {").is_err());
}

#[test]
fn installed_manifest() {
    let m = steam::parse_app_manifest(&fixture("appmanifest_620.acf")).unwrap();
    assert_eq!(
        m,
        AppManifest {
            appid: 620,
            name: "Portal 2".into(),
            installdir: "Portal 2".into(),
            state_flags: 4
        }
    );
    let game = m.to_game(Path::new(r"C:\Steam")).unwrap();
    assert_eq!(game.id, "steam:620");
    assert_eq!(game.source, Source::Steam);
    assert!(game.installed);
    assert!(!game.update_pending);
    assert_eq!(
        game.install_dir,
        Some(PathBuf::from(r"C:\Steam\steamapps\common\Portal 2"))
    );
    assert_eq!(
        game.launch,
        Launch::Uri {
            uri: "steam://rungameid/620".into()
        }
    );
}

#[test]
fn update_pending_manifest() {
    let m = steam::parse_app_manifest(&fixture("appmanifest_1086940.acf")).unwrap();
    assert_eq!(m.state_flags, 6);
    let game = m.to_game(Path::new(r"D:\SteamLibrary")).unwrap();
    assert!(game.installed);
    assert!(game.update_pending);
    assert_eq!(game.title, "Baldur's Gate 3");
}

#[test]
fn state_flag_combinations() {
    let m = |state_flags| AppManifest {
        appid: 1,
        name: String::new(),
        installdir: String::new(),
        state_flags,
    };
    // 1026 = UpdateRequired | UpdateStarted: first download in progress.
    assert!(!m(1026).is_installed() && m(1026).is_update_pending());
    // 1028 = FullyInstalled | UpdateStarted.
    assert!(m(1028).is_installed() && m(1028).is_update_pending());
    assert!(!m(1).is_installed() && !m(1).is_update_pending());
}

#[test]
fn redistributables_are_skipped() {
    let m = steam::parse_app_manifest(&fixture("appmanifest_228980.acf")).unwrap();
    assert!(m.to_game(Path::new(r"C:\Steam")).is_none());
}

#[test]
fn manifest_without_appid_is_error() {
    assert!(steam::parse_app_manifest(r#""AppState" { "name" "x" }"#).is_err());
    assert!(steam::parse_app_manifest(r#""AppState" { "appid" "abc" }"#).is_err());
}

#[test]
fn owned_games() {
    let games = steam::parse_owned_games_json(&fixture("owned_games.json")).unwrap();
    let ids: Vec<&str> = games.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(ids, ["steam:620", "steam:1145360", "steam:400"]);
    assert!(games.iter().all(|g| !g.installed));
    assert_eq!(
        games[0].launch,
        Launch::Uri {
            uri: "steam://install/620".into()
        }
    );
    assert_eq!(games[0].playtime_secs, 1234 * 60);
    assert_eq!(games[0].last_played, Some(1_700_000_000));
    assert_eq!(games[1].last_played, None);
    assert_eq!(games[2].title, "Steam app 400");
    assert!(
        steam::parse_owned_games_json("{\"response\":{}}")
            .unwrap()
            .is_empty()
    );
    assert!(steam::parse_owned_games_json("<html>").is_err());
}

/// Escape a path for a VDF string.
fn vdf_path(p: &Path) -> String {
    p.display().to_string().replace('\\', r"\\")
}

#[test]
fn scan_fake_tree() {
    let root = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let missing = second.path().join("unplugged");
    for dir in [root.path(), second.path()] {
        std::fs::create_dir_all(dir.join("steamapps")).unwrap();
    }
    let vdf = format!(
        "\"libraryfolders\"\n{{\n\"0\" {{ \"path\" \"{}\" }}\n\"1\" {{ \"path\" \"{}\" }}\n\"2\" {{ \"path\" \"{}\" }}\n}}\n",
        vdf_path(root.path()),
        vdf_path(second.path()),
        vdf_path(&missing)
    );
    let steamapps = root.path().join("steamapps");
    std::fs::write(steamapps.join("libraryfolders.vdf"), vdf).unwrap();
    for name in ["appmanifest_620.acf", "appmanifest_228980.acf"] {
        std::fs::write(steamapps.join(name), fixture(name)).unwrap();
    }
    std::fs::write(steamapps.join("appmanifest_999.acf"), "not vdf {").unwrap();
    std::fs::write(steamapps.join("other.txt"), "ignored").unwrap();
    std::fs::write(
        second
            .path()
            .join("steamapps")
            .join("appmanifest_1086940.acf"),
        fixture("appmanifest_1086940.acf"),
    )
    .unwrap();

    let mut scan = steam::scan(root.path());
    scan.games.sort_by(|a, b| a.id.cmp(&b.id));
    let ids: Vec<&str> = scan.games.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(ids, ["steam:1086940", "steam:620"]);
    assert_eq!(
        scan.games[0].install_dir,
        Some(second.path().join(r"steamapps\common\Baldurs Gate 3"))
    );
    assert_eq!(scan.errors.len(), 1, "{:?}", scan.errors);
    assert!(scan.errors[0].contains("appmanifest_999.acf"));
}

#[test]
fn local_play_stats() {
    let text = r#""UserLocalConfigStore"
{
    "Software"
    {
        "valve"
        {
            "Steam"
            {
                "apps"
                {
                    "1245620" { "LastPlayed" "1795860509" "Playtime" "10244" }
                    "620" { "Playtime" "15" }
                    "400" { "cloud" { "quota" "1" } }
                    "1245620_eula_0" "2"
                }
            }
        }
    }
}"#;
    let stats = steam::parse_local_stats(text).unwrap();
    assert_eq!(stats.len(), 2);
    assert_eq!(stats[&1_245_620], (10_244, 1_795_860_509));
    assert_eq!(stats[&620], (15, 0));
}

#[test]
fn overlay_shortcut_from_localconfig() {
    let text = |system: &str| format!("\"UserLocalConfigStore\" {{ \"system\" {{ {system} }} }}");
    let parse = |s: &str| steam::parse_overlay_shortcut(&text(s));
    let set = Some("CTRL	KEY_F10".to_owned());
    assert_eq!(parse("\"InGameOverlayShortcutKey\" \"CTRL	KEY_F10\""), set);
    assert_eq!(
        parse(r#""InGameOverlayShortcutKey" "CTRL	KEY_F10""#),
        set,
        "escaped"
    );
    assert_eq!(parse("\"EnableGameOverlay\" \"1\""), None, "never changed");
}
