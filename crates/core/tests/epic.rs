//! Epic `.item` parsing against fixtures and a scan over a temp manifests folder.

use std::path::{Path, PathBuf};

use sofa_core::library::{Launch, Source, epic};

fn fixture(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/epic")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn game_item() {
    let game = epic::parse_item(&fixture("game.item")).unwrap().unwrap();
    assert_eq!(game.id, "epic:Fortnite");
    assert_eq!(game.title, "Fortnite");
    assert_eq!(game.source, Source::Epic);
    assert!(game.installed);
    assert_eq!(
        game.install_dir,
        Some(PathBuf::from(r"C:\Program Files\Epic Games\Fortnite"))
    );
    assert_eq!(
        game.launch,
        Launch::Uri {
            uri: "com.epicgames.launcher://apps/fn%3A4fe75bbc5a674f4f9b356b5c90567da5%3AFortnite?action=launch&silent=true".into()
        }
    );
}

#[test]
fn dlc_item_is_skipped() {
    assert!(epic::parse_item(&fixture("dlc.item")).unwrap().is_none());
}

#[test]
fn incomplete_install_and_bom() {
    let text = format!(
        "\u{feff}{}",
        fixture("game.item").replace(
            "\"bIsIncompleteInstall\": false",
            "\"bIsIncompleteInstall\": true"
        )
    );
    let game = epic::parse_item(&text).unwrap().unwrap();
    assert!(!game.installed);
}

#[test]
fn non_game_category_is_skipped() {
    let text =
        fixture("game.item").replace(r#"["public", "games", "applications"]"#, r#"["engines"]"#);
    assert!(epic::parse_item(&text).unwrap().is_none());
}

#[test]
fn scan_folder() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("A.item"), fixture("game.item")).unwrap();
    std::fs::write(dir.path().join("B.item"), fixture("dlc.item")).unwrap();
    std::fs::write(dir.path().join("C.item"), "{ broken").unwrap();
    std::fs::create_dir(dir.path().join("Pending")).unwrap();
    let scan = epic::scan(dir.path());
    assert_eq!(scan.games.len(), 1);
    assert_eq!(scan.errors.len(), 1, "{:?}", scan.errors);
    assert!(epic::scan(&dir.path().join("nope")).errors.is_empty());
}

#[test]
fn catalog_cache_lists_owned_base_games() {
    use base64::Engine;
    let game = |title: &str, app: &str, cats: &[&str], main: &str| {
        serde_json::json!({
            "id": format!("id-{app}"), "namespace": "ns", "title": title,
            "categories": cats.iter().map(|c| serde_json::json!({"path": c})).collect::<Vec<_>>(),
            "mainGameItem": {"namespace": "", "id": main},
            "releaseInfo": [{"appId": app}],
        })
    };
    let items = serde_json::json!([
        game("Control", "Calluna", &["applications", "games"], ""),
        game("A Soundtrack", "ost", &["applications", "games"], "other"),
        game(
            "Extras",
            "x",
            &["applications", "digitalextras", "games"],
            ""
        ),
        game(
            "Chivalry 2 - Public Testing",
            "c2t",
            &["applications", "games"],
            ""
        ),
        game("Unreal Engine", "ue", &["applications", "engines"], ""),
    ]);
    let bin = base64::engine::general_purpose::STANDARD.encode(items.to_string());
    let games = epic::parse_catalog_cache(bin.as_bytes()).unwrap();
    assert_eq!(games.len(), 1);
    assert_eq!(games[0].id, "epic:Calluna");
    assert_eq!(games[0].title, "Control");
    assert!(!games[0].installed);
    assert_eq!(
        games[0].launch,
        Launch::Uri {
            uri: "com.epicgames.launcher://apps/ns%3Aid-Calluna%3ACalluna?action=install".into()
        }
    );
    assert!(epic::parse_catalog_cache(b"not base64!").is_none());
}

/// Reads this PC's Epic catalog cache: `cargo test -p sofa-core --test epic -- --ignored`.
#[test]
#[ignore = "needs the Epic launcher"]
fn live_catalog_cache() {
    let games = epic::owned_games(&epic::default_catalog_cache().unwrap());
    println!("{} owned Epic games", games.len());
    assert!(!games.is_empty());
}

#[test]
fn catalog_cache_tells_about_a_base_game() {
    use base64::Engine;
    let items = serde_json::json!([
        {"title": "Control OST", "description": "Music", "mainGameItem": {"id": "base"},
         "releaseInfo": [{"appId": "Calluna"}]},
        {"title": "Control", "description": "A  supernatural\n3rd person game.", "developer": "Remedy",
         "mainGameItem": {"namespace": "", "id": ""}, "releaseInfo": [{"appId": "Calluna"}]},
    ]);
    let bin = base64::engine::general_purpose::STANDARD.encode(items.to_string());
    let about = epic::catalog_about(bin.as_bytes(), "Calluna").unwrap();
    assert_eq!(about.summary, "A supernatural 3rd person game.");
    assert_eq!(about.developer, "Remedy");
    assert!(epic::catalog_about(bin.as_bytes(), "Other").is_none());
    // Most entries repeat the title as their description: nothing to show.
    let bare = serde_json::json!([{"title": "RAGE 2", "description": "RAGE 2", "releaseInfo": [{"appId": "r2"}]}]);
    let bin = base64::engine::general_purpose::STANDARD.encode(bare.to_string());
    assert!(epic::catalog_about(bin.as_bytes(), "r2").is_none());
}
