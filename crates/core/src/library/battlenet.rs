//! Battle.net: installed games from the client's `product.db`
//! (`%ProgramData%\Battle.net\Agent`), a protobuf list of installs: uid, product code and
//! install folder. Named by their entry in Windows' installed programs (whose uninstall
//! command has `--uid=<uid>`), else the folder. Started through the client:
//! `Battle.net.exe --exec="launch <product code>"`.

use std::path::{Path, PathBuf};

use super::model::{Game, Launch, Source, clean_title, folder_title};
use super::registry::Program;
use super::scan::StoreScan;

/// Installs in product.db that are the client itself, not games (by uid).
const NOT_GAMES: &[&str] = &["agent", "battle.net", "bna"];

/// One install in product.db.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    /// e.g. `prometheus`.
    pub uid: String,
    /// e.g. `Pro`: what `--exec="launch …"` takes.
    pub code: String,
    pub path: String,
}

/// `%ProgramData%\Battle.net\Agent\product.db`.
pub fn product_db() -> PathBuf {
    let data = std::env::var_os("ProgramData")
        .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
    data.join(r"Battle.net\Agent\product.db")
}

/// Every game in `db` whose install folder still exists. No product.db (Battle.net never
/// installed) is not an error.
pub fn scan(programs: &[Program], db: &Path) -> StoreScan {
    let mut out = StoreScan::default();
    let bytes = match std::fs::read(db) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
        Err(e) => {
            out.errors.push(format!("{}: {e}", db.display()));
            return out;
        }
    };
    let Some(installs) = parse_product_db(&bytes) else {
        out.errors
            .push(format!("{}: not a product database", db.display()));
        return out;
    };
    let games: Vec<_> = installs
        .into_iter()
        .filter(|i| !NOT_GAMES.iter().any(|n| n.eq_ignore_ascii_case(&i.uid)))
        .collect();
    if games.is_empty() {
        return out;
    }
    let Some(client) = client_exe(programs) else {
        out.errors.push("Battle.net.exe not found".into());
        return out;
    };
    for install in games {
        let dir = PathBuf::from(install.path.replace('/', "\\").trim_end_matches('\\'));
        if install.code.is_empty() || !dir.is_dir() {
            continue;
        }
        let title = programs
            .iter()
            .find(|p| {
                p.get("UninstallString")
                    .is_some_and(|u| uninstalls(u, &install.uid))
            })
            .and_then(|p| p.get("DisplayName"));
        let game = game(&install.code, title, dir, &client);
        if !out.games.iter().any(|g| g.id == game.id) {
            out.games.push(game);
        }
    }
    out
}

/// An installed game, `battlenet:<product code>`.
pub fn game(code: &str, title: Option<&str>, dir: PathBuf, client: &Path) -> Game {
    let title = title.map_or_else(|| folder_title(&dir), clean_title);
    let launch = Launch::Exe {
        path: client.to_path_buf(),
        args: vec![format!("--exec=launch {code}")],
        working_dir: None,
    };
    let mut game = Game::new(
        format!("battlenet:{code}"),
        title,
        Source::Battlenet,
        launch,
    );
    game.installed = true;
    game.install_dir = Some(dir);
    game
}

/// The uninstall command is Battle.net's for `uid` (`... --uid=<uid> ...`).
pub fn uninstalls(command: &str, uid: &str) -> bool {
    let lower = command.to_lowercase();
    lower.contains("battle.net")
        && lower
            .split(|c: char| c.is_whitespace() || c == '"')
            .any(|arg| arg.strip_prefix("--uid=") == Some(&uid.to_lowercase()))
}

/// The client: its installed-programs entry, else the default folder.
pub(super) fn client_exe(programs: &[Program]) -> Option<PathBuf> {
    programs
        .iter()
        .filter(|p| p.get("DisplayName") == Some("Battle.net"))
        .filter_map(|p| p.get("InstallLocation"))
        .map(|dir| Path::new(dir.trim_matches('"')).join("Battle.net.exe"))
        .chain([PathBuf::from(
            r"C:\Program Files (x86)\Battle.net\Battle.net.exe",
        )])
        .find(|exe| exe.is_file())
}

/// The installs in product.db: top-level field 1, each with uid (1), product code (2) and
/// settings (3) holding the install path (1). `None` if it is not protobuf.
pub fn parse_product_db(bytes: &[u8]) -> Option<Vec<Install>> {
    let mut installs = Vec::new();
    for (field, install) in fields(bytes)? {
        if field != 1 {
            continue;
        }
        let mut entry = Install {
            uid: String::new(),
            code: String::new(),
            path: String::new(),
        };
        for (field, value) in fields(install)? {
            match field {
                1 => entry.uid = text(value),
                2 => entry.code = text(value),
                3 => {
                    if let Some((_, path)) = fields(value)?.into_iter().find(|(f, _)| *f == 1) {
                        entry.path = text(path);
                    }
                }
                _ => {}
            }
        }
        installs.push(entry);
    }
    Some(installs)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The length-delimited fields of one protobuf message, in order; other wire types are
/// skipped. `None` if the bytes are not a well-formed message.
fn fields(mut b: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    let mut out = Vec::new();
    while !b.is_empty() {
        let key = varint(&mut b)?;
        match key & 7 {
            0 => {
                varint(&mut b)?;
            }
            1 => b = b.get(8..)?,
            2 => {
                let len = usize::try_from(varint(&mut b)?).ok()?;
                let (value, rest) = (b.get(..len)?, b.get(len..)?);
                out.push((key >> 3, value));
                b = rest;
            }
            5 => b = b.get(4..)?,
            _ => return None,
        }
    }
    Some(out)
}

fn varint(b: &mut &[u8]) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = b.split_first()?;
        *b = rest;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A length-delimited protobuf field.
    fn field(number: u8, value: &[u8]) -> Vec<u8> {
        let mut out = vec![number << 3 | 2];
        let mut len = value.len();
        loop {
            let byte = (len & 0x7f) as u8;
            len >>= 7;
            out.push(if len > 0 { byte | 0x80 } else { byte });
            if len == 0 {
                break;
            }
        }
        out.extend_from_slice(value);
        out
    }

    fn install(uid: &str, code: &str, path: &str) -> Vec<u8> {
        let settings = [field(1, path.as_bytes()), vec![0x10, 0x01]].concat(); // + a varint field
        let body = [
            field(1, uid.as_bytes()),
            field(2, code.as_bytes()),
            field(3, &settings),
        ]
        .concat();
        field(1, &body)
    }

    #[test]
    fn reads_installs_from_product_db() {
        let long_path = format!("C:/Games/{}", "x".repeat(200)); // a two-byte length
        let db = [
            install("prometheus", "Pro", "C:/Program Files (x86)/Overwatch"),
            install("agent", "agent", "C:/ProgramData/Battle.net/Agent"),
            install("fenris", "Fen", &long_path),
            field(2, b"other top-level field"),
        ]
        .concat();
        let installs = parse_product_db(&db).unwrap();
        assert_eq!(installs.len(), 3);
        assert_eq!(
            installs[0],
            Install {
                uid: "prometheus".into(),
                code: "Pro".into(),
                path: "C:/Program Files (x86)/Overwatch".into()
            }
        );
        assert_eq!(installs[2].path, long_path);
    }

    #[test]
    fn rejects_bytes_that_are_not_protobuf() {
        assert!(parse_product_db(&[0x0a, 0x05, b'a']).is_none()); // length past the end
        assert!(parse_product_db(&[0x0f]).is_none()); // wire type 7
        assert_eq!(parse_product_db(&[]), Some(Vec::new()));
    }

    #[test]
    fn matches_the_uninstall_command_by_uid() {
        let cmd = r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --lang=enUS --uid=prometheus --displayname="Overwatch""#;
        assert!(uninstalls(cmd, "prometheus"));
        assert!(!uninstalls(cmd, "prometheus_test"));
        assert!(!uninstalls(
            r"C:\Other\uninstall.exe --uid=prometheus",
            "prometheus"
        ));
    }

    #[test]
    fn game_launches_through_the_client() {
        let client = PathBuf::from(r"C:\Program Files (x86)\Battle.net\Battle.net.exe");
        let g = game(
            "Pro",
            Some("Overwatch®"),
            PathBuf::from(r"C:\Games\Overwatch"),
            &client,
        );
        assert_eq!(g.id, "battlenet:Pro");
        assert_eq!(g.title, "Overwatch");
        assert_eq!(g.source, Source::Battlenet);
        assert_eq!(
            g.launch,
            Launch::Exe {
                path: client,
                args: vec!["--exec=launch Pro".into()],
                working_dir: None
            }
        );
    }
}
