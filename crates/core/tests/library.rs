//! Library model: serde shape, load/save, ignore list and merge_scan.

use std::collections::HashSet;
use std::path::PathBuf;

use sofa_core::library::{
    Art, Game, IGNORED_FILE, Ignored, LIBRARY_FILE, Launch, Library, Source, add_owned, exe_id,
    steam_id,
};

fn steam(appid: u32, title: &str, installed: bool) -> Game {
    let mut g = Game::new(
        steam_id(appid),
        title.into(),
        Source::Steam,
        Launch::Uri {
            uri: format!("steam://rungameid/{appid}"),
        },
    );
    g.installed = installed;
    g
}

fn epic(name: &str) -> Game {
    let mut g = Game::new(
        format!("epic:{name}"),
        name.into(),
        Source::Epic,
        Launch::Uri {
            uri: format!("com.epicgames.launcher://apps/x%3Ay%3A{name}"),
        },
    );
    g.installed = true;
    g
}

#[test]
fn missing_files_are_empty() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        Library::load(&dir.path().join(LIBRARY_FILE)).unwrap(),
        Library::default()
    );
    assert_eq!(
        Ignored::load(&dir.path().join(IGNORED_FILE)).unwrap(),
        Ignored::default()
    );
}

#[test]
fn save_load_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested").join(LIBRARY_FILE);
    let mut lib = Library::default();
    let mut g = steam(620, "Portal 2", true);
    g.favorite = true;
    g.art.grid = Some(PathBuf::from(r"C:\art\620_grid.png"));
    lib.games.push(g);
    lib.games.push(Game::manual(
        "Doom".into(),
        PathBuf::from(r"E:\Games\Doom\doom.exe"),
    ));
    lib.save(&path).unwrap();
    assert!(!path.with_extension("json.tmp").exists());
    assert_eq!(Library::load(&path).unwrap(), lib);

    let ignored_path = dir.path().join(IGNORED_FILE);
    let ignored = Ignored(HashSet::from(["steam:2".to_owned(), "steam:1".to_owned()]));
    ignored.save(&ignored_path).unwrap();
    let text = std::fs::read_to_string(&ignored_path).unwrap();
    assert_eq!(
        text.split_whitespace().collect::<String>(),
        r#"["steam:1","steam:2"]"#
    );
    assert_eq!(Ignored::load(&ignored_path).unwrap(), ignored);
}

#[test]
fn corrupt_file_is_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(LIBRARY_FILE);
    std::fs::write(&path, "{ nope").unwrap();
    assert!(Library::load(&path).is_err());
}

#[test]
fn json_shape_and_defaults() {
    let json = r#"{"games":[{"id":"steam:620","title":"Portal 2","source":"steam","installed":true,
        "launch":{"kind":"uri","uri":"steam://rungameid/620"}},
        {"id":"exe:1","title":"X","source":"manual","installed":true,
        "launch":{"kind":"exe","path":"C:\\x.exe"}}]}"#;
    let lib: Library = serde_json::from_str(json).unwrap();
    assert_eq!(lib.games[0].art, Art::default());
    assert_eq!(lib.games[0].playtime_secs, 0);
    assert_eq!(
        lib.games[1].launch,
        Launch::Exe {
            path: PathBuf::from(r"C:\x.exe"),
            args: vec![],
            working_dir: None
        }
    );
    let out = serde_json::to_value(&lib.games[0]).unwrap();
    assert_eq!(out["source"], "steam");
    assert_eq!(out["launch"]["kind"], "uri");
}

#[test]
fn exe_id_is_stable_and_case_insensitive() {
    let a = exe_id(&PathBuf::from(r"E:\Games\Doom\DOOM.exe"));
    assert_eq!(a, exe_id(&PathBuf::from(r"e:\games\doom\doom.exe")));
    assert_ne!(a, exe_id(&PathBuf::from(r"e:\games\doom2\doom.exe")));
    // FNV-1a 64 test vector for "a"; pinned so a hashing change (which would orphan user
    // data) fails loudly.
    assert_eq!(exe_id(&PathBuf::from("A")), "exe:af63dc4c8601ec8c");
}

#[test]
fn merge_adds_refreshes_and_preserves_user_fields() {
    let mut lib = Library::default();
    let mut old = steam(620, "Portal 2 (old name)", true);
    old.favorite = true;
    old.hidden = true;
    old.last_played = Some(1_700_000_000);
    old.playtime_secs = 3600;
    old.art.hero = Some(PathBuf::from(r"C:\art\hero.png"));
    lib.games.push(old);

    let mut fresh = steam(620, "Portal 2", true);
    fresh.update_pending = true;
    fresh.install_dir = Some(PathBuf::from(r"D:\Steam\steamapps\common\Portal 2"));
    lib.merge_scan(vec![fresh, steam(400, "Portal", true)], &HashSet::new());

    assert_eq!(lib.games.len(), 2);
    let p2 = lib.get("steam:620").unwrap();
    assert_eq!(p2.title, "Portal 2");
    assert!(p2.update_pending);
    assert_eq!(
        p2.install_dir,
        Some(PathBuf::from(r"D:\Steam\steamapps\common\Portal 2"))
    );
    assert!(p2.favorite && p2.hidden);
    assert_eq!(p2.last_played, Some(1_700_000_000));
    assert_eq!(p2.playtime_secs, 3600);
    assert_eq!(p2.art.hero, Some(PathBuf::from(r"C:\art\hero.png")));
    assert!(lib.get("steam:400").unwrap().installed);

    // The store's own stats win when higher.
    let mut played = steam(620, "Portal 2", true);
    played.playtime_secs = 7200;
    played.last_played = Some(1_800_000_000);
    lib.merge_scan(vec![played], &HashSet::new());
    let p2 = lib.get("steam:620").unwrap();
    assert_eq!(
        (p2.playtime_secs, p2.last_played),
        (7200, Some(1_800_000_000))
    );
}

#[test]
fn merge_marks_missing_store_games_uninstalled_but_not_manual() {
    let mut lib = Library::default();
    let mut gone = steam(620, "Portal 2", true);
    gone.update_pending = true;
    gone.favorite = true;
    lib.games.push(gone);
    lib.games.push(epic("Fortnite"));
    let manual = Game::manual("Doom".into(), PathBuf::from(r"E:\Doom\doom.exe"));
    let manual_id = manual.id.clone();
    lib.games.push(manual);

    lib.merge_scan(vec![epic("Fortnite")], &HashSet::new());

    let p2 = lib.get("steam:620").unwrap();
    assert!(!p2.installed && !p2.update_pending && p2.favorite);
    assert!(lib.get("epic:Fortnite").unwrap().installed);
    assert!(lib.get(&manual_id).unwrap().installed);
    assert_eq!(lib.games.len(), 3);
}

#[test]
fn merge_for_only_touches_complete_sources() {
    let mut lib = Library::default();
    lib.games.push(steam(620, "Portal 2", true));
    lib.games.push(epic("Fortnite"));
    // Epic scan failed: only Steam is complete, so Fortnite keeps installed = true.
    lib.merge_scan_for(vec![], &HashSet::new(), &[Source::Steam]);
    assert!(!lib.get("steam:620").unwrap().installed);
    assert!(lib.get("epic:Fortnite").unwrap().installed);
}

#[test]
fn merge_respects_ignore_list() {
    let mut lib = Library::default();
    let ignored = HashSet::from(["steam:228980".to_owned()]);
    lib.merge_scan(
        vec![steam(228980, "Redist", true), steam(620, "Portal 2", true)],
        &ignored,
    );
    assert!(lib.get("steam:228980").is_none());
    assert!(lib.get("steam:620").is_some());
}

#[test]
fn merge_deduplicates_scanned_ids() {
    let mut lib = Library::default();
    lib.merge_scan(
        vec![steam(620, "A", false), steam(620, "B", true)],
        &HashSet::new(),
    );
    assert_eq!(lib.games.len(), 1);
    assert_eq!(lib.games[0].title, "B");
    assert!(lib.games[0].installed);
}

#[test]
fn add_owned_skips_installed_ids() {
    let mut games = vec![steam(620, "Portal 2", true)];
    let mut owned = steam(620, "Portal 2", false);
    owned.launch = Launch::Uri {
        uri: "steam://install/620".into(),
    };
    add_owned(&mut games, vec![owned, steam(400, "Portal", false)]);
    assert_eq!(games.len(), 2);
    assert!(games[0].installed);
    assert_eq!(games[1].id, "steam:400");
}
