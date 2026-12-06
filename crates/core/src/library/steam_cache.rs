//! Steam's local app caches, read without the network or a key: which apps the account
//! owns (`appcache\packageinfo.vdf`, the packages of its licences) and what each app is
//! (`appcache\appinfo.vdf`, its type, name and icons). The Steam client keeps both current while
//! it runs.

use std::collections::HashSet;
use std::path::Path;

use super::model::{Game, Launch, Source, steam_id};
use super::steam::is_not_game;

/// Owned Steam games that are games (not DLC, tools or soundtracks), all `installed =
/// false` with launch `steam://install/<appid>`. Empty when the caches are missing or in a
/// format this does not know.
pub fn owned_games(root: &Path) -> Vec<Game> {
    let read = |name: &str| std::fs::read(root.join("appcache").join(name)).ok();
    let (Some(packages), Some(apps)) = (read("packageinfo.vdf"), read("appinfo.vdf")) else {
        return vec![];
    };
    let (Some(owned), Some(apps)) = (package_apps(&packages), app_info(&apps)) else {
        return vec![];
    };
    apps.into_iter()
        .filter(|a| owned.contains(&a.id) && a.kind.eq_ignore_ascii_case("game"))
        .filter(|a| !is_not_game(a.id) && !a.name.is_empty())
        .map(|a| {
            let uri = format!("steam://install/{}", a.id);
            Game::new(steam_id(a.id), a.name, Source::Steam, Launch::Uri { uri })
        })
        .collect()
}

/// One app of `appinfo.vdf`.
#[derive(Debug, PartialEq, Eq)]
pub struct AppInfo {
    pub id: u32,
    /// `game`, `dlc`, `tool`, `music`, ... (as Steam writes it).
    pub kind: String,
    pub name: String,
    /// Hash naming the client's 32 px list icon (jpg); empty: none.
    pub icon: String,
    /// Hash naming the desktop shortcut's `.ico`; empty: none.
    pub client_icon: String,
}

/// Every app id in the packages of `packageinfo.vdf` (versions 27 and 28).
pub fn package_apps(bytes: &[u8]) -> Option<HashSet<u32>> {
    let mut r = Reader::new(bytes);
    let token = match r.u32()? {
        0x0656_5527 => false,
        0x0656_5528 => true,
        _ => return None,
    };
    r.u32()?; // universe
    let mut apps = HashSet::new();
    loop {
        if r.u32()? == u32::MAX {
            return Some(apps);
        }
        r.take(20 + 4)?; // sha1, change number
        if token {
            r.take(8)?;
        }
        // { "<package id>": { "appids": { "0": <app id>, ... }, ... } }
        for (_, package) in r.object(0)? {
            if let Some(Kv::Object(ids)) = package.get("appids") {
                apps.extend(ids.iter().filter_map(|(_, v)| match v {
                    Kv::Int(id) => u32::try_from(*id).ok(),
                    _ => None,
                }));
            }
        }
    }
}

/// Type, name and icons of every app in `appinfo.vdf` (versions 28 and 29). An app whose data
/// does not parse is skipped.
pub fn app_info(bytes: &[u8]) -> Option<Vec<AppInfo>> {
    let mut r = Reader::new(bytes);
    let magic = r.u32()?;
    r.u32()?; // universe
    match magic {
        0x0756_4428 => {}
        0x0756_4429 => {
            // Keys are indexes into a string table at the end.
            let at = usize::try_from(r.u64()?).ok()?;
            let mut t = Reader::new(bytes.get(at..)?);
            let count = t.u32()?;
            r.strings = Some((0..count).map(|_| t.cstr()).collect::<Option<_>>()?);
        }
        _ => return None,
    }
    let mut apps = Vec::new();
    loop {
        let id = r.u32()?;
        if id == 0 {
            return Some(apps);
        }
        let size = usize::try_from(r.u32()?).ok()?;
        let end = r.at.checked_add(size)?;
        // info state, last updated, PICS token, sha1, change number, binary sha1
        if r.take(4 + 4 + 8 + 20 + 4 + 20).is_some()
            && let Some(kv) = r.object(0)
            && let Some(common) = kv
                .iter()
                .find(|(k, _)| k == "appinfo")
                .and_then(|(_, v)| v.get("common"))
        {
            let text = |key: &str| match common.get(key) {
                Some(Kv::Str(s)) => s.clone(),
                _ => String::new(),
            };
            apps.push(AppInfo {
                id,
                kind: text("type"),
                name: text("name"),
                icon: text("icon"),
                client_icon: text("clienticon"),
            });
        }
        r.at = end;
    }
}

/// A binary KeyValues value (only what is read here keeps its data).
#[derive(Debug)]
enum Kv {
    Object(Vec<(String, Kv)>),
    Str(String),
    Int(u64),
    Other,
}

impl Kv {
    fn get(&self, key: &str) -> Option<&Kv> {
        match self {
            Kv::Object(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// Deeper than any real cache: a corrupt file cannot recurse without end.
const MAX_DEPTH: usize = 32;

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    /// appinfo 29's key table; keys are inline strings without it.
    strings: Option<Vec<String>>,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            at: 0,
            strings: None,
        }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let out = self.bytes.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(out)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn cstr(&mut self) -> Option<String> {
        let len = self.bytes.get(self.at..)?.iter().position(|&b| b == 0)?;
        let s = String::from_utf8_lossy(self.take(len)?).into_owned();
        self.at += 1;
        Some(s)
    }

    fn key(&mut self) -> Option<String> {
        if self.strings.is_some() {
            let i = usize::try_from(self.u32()?).ok()?;
            return self.strings.as_ref()?.get(i).cloned();
        }
        self.cstr()
    }

    /// Nodes up to the end marker.
    fn object(&mut self, depth: usize) -> Option<Vec<(String, Kv)>> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut items = Vec::new();
        loop {
            let kind = self.take(1)?[0];
            if kind == 8 || kind == 11 {
                return Some(items);
            }
            let key = self.key()?;
            let value = match kind {
                0 => Kv::Object(self.object(depth + 1)?),
                1 => Kv::Str(self.cstr()?),
                2 | 4 | 6 => Kv::Int(u64::from(self.u32()?)),
                3 => {
                    self.take(4)?;
                    Kv::Other
                }
                5 => {
                    // UTF-16, two zero bytes at the end.
                    while self.take(2)? != [0, 0] {}
                    Kv::Other
                }
                7 | 10 => Kv::Int(self.u64()?),
                _ => return None,
            };
            items.push((key, value));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Binary KeyValues with inline keys: `(type, key, value bytes)` nodes, then the end.
    fn kv(nodes: &[(u8, &str, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (kind, key, value) in nodes {
            out.push(*kind);
            out.extend(key.as_bytes());
            out.push(0);
            out.extend(value);
        }
        out.push(8);
        out
    }

    fn cstr(s: &str) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        v.push(0);
        v
    }

    #[test]
    fn reads_the_apps_of_owned_packages() {
        let appids = kv(&[
            (2, "0", 620u32.to_le_bytes().to_vec()),
            (2, "1", 621u32.to_le_bytes().to_vec()),
        ]);
        let package = kv(&[(0, "appids", appids), (1, "name", cstr("Portal 2"))]);
        let mut file = Vec::new();
        file.extend(0x0656_5528u32.to_le_bytes());
        file.extend(1u32.to_le_bytes());
        file.extend(7u32.to_le_bytes());
        file.extend([0; 20 + 4 + 8]);
        file.extend(kv(&[(0, "7", package)]));
        file.extend(u32::MAX.to_le_bytes());
        assert_eq!(package_apps(&file), Some(HashSet::from([620, 621])));
        assert_eq!(package_apps(&file[..file.len() - 4]), None);
        assert_eq!(package_apps(b"not a cache"), None);
    }

    #[test]
    fn reads_app_types_and_names() {
        let app = |id: u32, kind: &str, name: &str| {
            let common = kv(&[
                (1, "type", cstr(kind)),
                (1, "name", cstr(name)),
                (1, "clienticon", cstr("c1")),
                (1, "icon", cstr("1c")),
            ]);
            let data = kv(&[(0, "appinfo", kv(&[(0, "common", common)]))]);
            let mut entry = id.to_le_bytes().to_vec();
            let body = [vec![0; 4 + 4 + 8 + 20 + 4 + 20], data].concat();
            entry.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
            entry.extend(body);
            entry
        };
        let mut file = Vec::new();
        file.extend(0x0756_4428u32.to_le_bytes());
        file.extend(1u32.to_le_bytes());
        file.extend(app(620, "Game", "Portal 2"));
        file.extend(app(621, "DLC", "Portal 2 Soundtrack"));
        file.extend(0u32.to_le_bytes());
        let apps = app_info(&file).unwrap();
        assert_eq!(
            apps[0],
            AppInfo {
                id: 620,
                kind: "Game".into(),
                name: "Portal 2".into(),
                icon: "1c".into(),
                client_icon: "c1".into(),
            }
        );
        assert_eq!(apps[1].kind, "DLC");
    }

    /// Reads this PC's Steam caches: `cargo test -p sofa-core steam_cache -- --ignored`.
    #[test]
    #[ignore = "needs Steam"]
    fn live_owned_games() {
        let root = super::super::steam::find_root().expect("Steam not installed");
        let games = owned_games(&root);
        println!("{} owned games", games.len());
        assert!(!games.is_empty());
    }
}
