//! GOG registry value map -> Game.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use sofa_core::library::{Launch, Source, gog};

fn fixture() -> HashMap<String, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/gog/witcher3.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn witcher3() {
    let game = gog::game_from_values("1495134320", &fixture()).unwrap();
    assert_eq!(game.id, "gog:1495134320");
    assert_eq!(
        game.title,
        "The Witcher 3: Wild Hunt - Game of the Year Edition"
    );
    assert_eq!(game.source, Source::Gog);
    assert!(game.installed);
    assert_eq!(
        game.install_dir,
        Some(PathBuf::from(r"C:\GOG Games\The Witcher 3 Wild Hunt GOTY"))
    );
    assert_eq!(
        game.launch,
        Launch::Exe {
            path: PathBuf::from(r"C:\GOG Games\The Witcher 3 Wild Hunt GOTY\bin\x64\witcher3.exe"),
            args: vec!["-skipintro".into(), "-net".into(), "some arg".into()],
            working_dir: Some(PathBuf::from(
                r"C:\GOG Games\The Witcher 3 Wild Hunt GOTY\bin\x64"
            )),
        }
    );
}

#[test]
fn minimal_values_and_relative_exe() {
    let values = HashMap::from([
        ("GAMENAME".to_owned(), "Tiny".to_owned()),
        ("path".to_owned(), r"C:\GOG Games\Tiny".to_owned()),
        ("exe".to_owned(), "tiny.exe".to_owned()),
    ]);
    let game = gog::game_from_values("42", &values).unwrap();
    assert_eq!(game.id, "gog:42");
    assert_eq!(
        game.launch,
        Launch::Exe {
            path: PathBuf::from(r"C:\GOG Games\Tiny\tiny.exe"),
            args: vec![],
            working_dir: None,
        }
    );
}

#[test]
fn dlc_and_incomplete_are_skipped() {
    let mut dlc = fixture();
    dlc.insert("dependsOn".into(), "1495134320".into());
    assert!(gog::game_from_values("1", &dlc).is_none());
    let mut no_exe = fixture();
    no_exe.remove("exe");
    assert!(gog::game_from_values("1", &no_exe).is_none());
}
