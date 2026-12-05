//! GOG: installed games from `HKLM\SOFTWARE\WOW6432Node\GOG.com\Games\<gameId>`.

use std::collections::HashMap;
use std::path::PathBuf;

use super::model::{Game, Launch, Source, gog_id};
use super::registry::{self, Hive};
use super::scan::StoreScan;

/// Registry key whose sub-keys are GOG game ids (written by the GOG installers/Galaxy).
pub const GAMES_KEY: &str = r"SOFTWARE\WOW6432Node\GOG.com\Games";

/// Read every game sub-key from the registry. A missing key (GOG never used) is not an
/// error. Games whose executable no longer exists are reported as not installed.
pub fn scan() -> StoreScan {
    let mut out = StoreScan::default();
    let Some(ids) = registry::subkeys(Hive::LocalMachine, GAMES_KEY) else {
        return out;
    };
    for id in ids {
        let subkey = format!(r"{GAMES_KEY}\{id}");
        let Some(values) = registry::string_values(Hive::LocalMachine, &subkey) else {
            out.errors.push(format!("cannot read HKLM\\{subkey}"));
            continue;
        };
        if let Some(mut game) = game_from_values(&id, &values) {
            if let Launch::Exe { path, .. } = &game.launch {
                game.installed = path.is_file();
            }
            out.games.push(game);
        }
    }
    out
}

/// Build a game from one registry key's string values (names match case-insensitively):
/// `gameID` (else `key_name`), `gameName`, `path`, `exe`, optional `workingDir` and
/// `launchParam`. `None` for DLC (non-empty `dependsOn`) or when `gameName`/`exe` is missing.
/// A relative `exe` is resolved against `path`. Returns `installed = true`.
pub fn game_from_values(key_name: &str, values: &HashMap<String, String>) -> Option<Game> {
    let get = |name: &str| {
        values
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
            .filter(|v| !v.is_empty())
    };
    if get("dependsOn").is_some() {
        return None;
    }
    let id = get("gameID").unwrap_or(key_name);
    let title = get("gameName")?;
    let dir = get("path").map(PathBuf::from);
    let exe = PathBuf::from(get("exe")?);
    let exe = match &dir {
        Some(dir) if exe.is_relative() => dir.join(exe),
        _ => exe,
    };
    let mut game = Game::new(
        gog_id(id),
        title.to_owned(),
        Source::Gog,
        Launch::Exe {
            path: exe,
            args: get("launchParam").map(split_args).unwrap_or_default(),
            working_dir: get("workingDir").map(PathBuf::from),
        },
    );
    game.installed = true;
    game.install_dir = dir;
    Some(game)
}

/// Split a command-line fragment on whitespace, keeping `"quoted parts"` together.
fn split_args(line: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut in_arg = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                in_arg = true;
            }
            c if c.is_whitespace() && !quoted => {
                if in_arg {
                    args.push(std::mem::take(&mut current));
                    in_arg = false;
                }
            }
            c => {
                current.push(c);
                in_arg = true;
            }
        }
    }
    if in_arg {
        args.push(current);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::split_args;

    #[test]
    fn splits_quoted_args() {
        assert_eq!(
            split_args(r#"-skipintro  "C:\My Saves" x"#),
            vec!["-skipintro", r"C:\My Saves", "x"]
        );
        assert!(split_args("   ").is_empty());
        assert_eq!(split_args(r#""""#), vec![""]);
    }
}
