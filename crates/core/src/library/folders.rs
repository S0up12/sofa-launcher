//! Game folders: `<drive>:\Games` on each fixed drive plus the Xbox app's library
//! folders (listed in `<drive>:\.GamingRoot`). Each sub-folder is one game. This finds
//! games no store scanner knows (DRM-free installs, repacks); the Xbox scanner uses the
//! same folders for its packages.

use std::cmp::Reverse;
use std::path::{Path, PathBuf};

use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::core::HSTRING;

use super::model::{Game, Launch, Source, folder_id};
use super::scan::StoreScan;

/// `GetDriveTypeW` result for a fixed disk.
const DRIVE_FIXED: u32 = 3;

/// Folders whose sub-folders are games, on fixed drives only (a disconnected network
/// drive could hang the scan).
pub fn game_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for letter in 'C'..='Z' {
        let drive = format!("{letter}:\\");
        // SAFETY: NUL-terminated drive root.
        if unsafe { GetDriveTypeW(&HSTRING::from(&drive)) } != DRIVE_FIXED {
            continue;
        }
        let drive = PathBuf::from(drive);
        if let Ok(bytes) = std::fs::read(drive.join(".GamingRoot")) {
            roots.extend(parse_gaming_root(&bytes).into_iter().map(|r| drive.join(r)));
        }
        roots.push(drive.join("Games"));
    }
    let mut unique: Vec<PathBuf> = Vec::new();
    for root in roots {
        let seen = unique
            .iter()
            .any(|u| u.as_os_str().eq_ignore_ascii_case(root.as_os_str()));
        if !seen && root.is_dir() {
            unique.push(root);
        }
    }
    unique
}

/// `.GamingRoot`: `RGBX`, a u32 count, then that many NUL-terminated UTF-16LE folder
/// paths relative to the drive root.
pub fn parse_gaming_root(bytes: &[u8]) -> Vec<String> {
    let Some(rest) = bytes.strip_prefix(b"RGBX") else {
        return Vec::new();
    };
    let Some((count, rest)) = rest.split_first_chunk::<4>() else {
        return Vec::new();
    };
    let units: Vec<u16> = rest
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    units
        .split(|&u| u == 0)
        .filter(|s| !s.is_empty())
        .take(u32::from_le_bytes(*count) as usize)
        .map(String::from_utf16_lossy)
        .collect()
}

/// Whether `dir` is an Xbox/GDK package (handled by the Xbox scanner).
pub fn is_xbox_package(dir: &Path) -> bool {
    dir.join("Content").join("appxmanifest.xml").is_file()
}

/// Every game folder under `roots` that has a playable exe, except Xbox packages.
pub fn scan(roots: &[PathBuf]) -> StoreScan {
    let mut out = StoreScan::default();
    for root in roots {
        let entries = match std::fs::read_dir(root) {
            Ok(entries) => entries,
            Err(e) => {
                out.errors.push(format!("{}: {e}", root.display()));
                continue;
            }
        };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.is_dir() || is_xbox_package(&dir) {
                continue;
            }
            let Some(exe) = pick_exe(&dir) else {
                continue;
            };
            let title = entry.file_name().to_string_lossy().into_owned();
            let mut game = Game::new(
                folder_id(&dir),
                title,
                Source::Folder,
                Launch::Exe {
                    path: exe,
                    args: Vec::new(),
                    working_dir: None,
                },
            );
            game.installed = true;
            game.install_dir = Some(dir);
            out.games.push(game);
        }
    }
    out
}

/// How deep below the game folder to look for its exe.
const MAX_DEPTH: usize = 2;

/// The exe that starts the game in `dir`: the shallowest one, preferring a `Play*.exe`
/// wrapper, then one named like the folder, then the biggest. Installers, redistributables
/// and crash reporters (and folders holding them) are skipped.
pub fn pick_exe(dir: &Path) -> Option<PathBuf> {
    let folder = normalize(&dir.file_name()?.to_string_lossy());
    let mut found = Vec::new();
    collect_exes(dir, 0, &mut found);
    found
        .into_iter()
        .min_by_key(|(path, depth, size)| {
            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let named = normalize(&stem);
            let matches = !named.is_empty()
                && !folder.is_empty()
                && (named.contains(&folder) || folder.contains(&named));
            (*depth, !stem.starts_with("play"), !matches, Reverse(*size))
        })
        .map(|(path, ..)| path)
}

fn collect_exes(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, usize, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if kind.is_dir() {
            if depth < MAX_DEPTH && !skip_dir(&name) {
                collect_exes(&entry.path(), depth + 1, out);
            }
        } else if let Some(stem) = name.strip_suffix(".exe")
            && !skip_exe(stem)
        {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            out.push((entry.path(), depth, size));
        }
    }
}

fn skip_dir(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "_",
        ".",
        "redist",
        "commonredist",
        "prereq",
        "install",
        "directx",
        "dotnet",
        "vcredist",
        "support",
        "engine",
        "gamingservices",
        "easyanticheat",
        "battleye",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p))
}

fn skip_exe(stem: &str) -> bool {
    const PARTS: &[&str] = &[
        "unins",
        "setup",
        "redist",
        "install",
        "crash",
        "report",
        "quicksfv",
        "dxweb",
        "repair",
        "dotnet",
        "prereq",
        "easyanticheat",
        "battleye",
        "uninst",
    ];
    PARTS.iter().any(|p| stem.contains(p))
}

/// Lowercase letters and digits only, so `CONTROLResonant` matches `CONTROL Resonant`.
fn normalize(s: &str) -> String {
    s.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(root: &Path, rel: &str, size: usize) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0u8; size]).unwrap();
    }

    #[test]
    fn gaming_root_lists_relative_folders() {
        let mut bytes = b"RGBX\x01\x00\x00\x00".to_vec();
        for u in "Games".encode_utf16().chain([0]) {
            bytes.extend(u.to_le_bytes());
        }
        assert_eq!(parse_gaming_root(&bytes), ["Games"]);
        assert!(parse_gaming_root(b"nope").is_empty());
    }

    #[test]
    fn picks_the_game_exe() {
        let tmp = tempfile::tempdir().unwrap();
        // Root exe beats deeper ones; installers and redists never count.
        let control = tmp.path().join("CONTROL Resonant");
        touch(&control, "CONTROLResonant.exe", 10);
        touch(&control, "unins000.exe", 50);
        touch(&control, "_Redist/vc_redist.x64.exe", 90);
        touch(&control, "Bonus/Extra.exe", 99);
        assert_eq!(
            pick_exe(&control),
            Some(control.join("CONTROLResonant.exe"))
        );
        // No root exe: a Play wrapper beats the bigger exe next to it.
        let bb = tmp.path().join("Bloodborne");
        touch(&bb, "unins000.exe", 50);
        touch(&bb, "bbport-windows/Bloodborne.exe", 30);
        touch(&bb, "bbport-windows/Play Bloodborne.exe", 5);
        touch(&bb, "bbport-windows/bin/bb-probe.exe", 99);
        assert_eq!(
            pick_exe(&bb),
            Some(bb.join("bbport-windows").join("Play Bloodborne.exe"))
        );
        // Several root exes: the one named like the folder, then the biggest.
        let gta = tmp.path().join("Grand Theft Auto V");
        touch(&gta, "PlayGTAV.exe", 1);
        touch(&gta, "GTA5.exe", 90);
        assert_eq!(pick_exe(&gta), Some(gta.join("PlayGTAV.exe")));
        let hb = tmp.path().join("Hellblade2");
        touch(&hb, "Tool.exe", 90);
        touch(&hb, "Hellblade2.exe", 10);
        assert_eq!(pick_exe(&hb), Some(hb.join("Hellblade2.exe")));
        // Nothing playable.
        let empty = tmp.path().join("Empty");
        touch(&empty, "_Redist/dxwebsetup.exe", 1);
        assert_eq!(pick_exe(&empty), None);
    }

    #[test]
    fn scan_skips_xbox_packages_and_empty_folders() {
        let tmp = tempfile::tempdir().unwrap();
        touch(tmp.path(), "Game A/a.exe", 1);
        touch(tmp.path(), "Minecraft/Content/appxmanifest.xml", 1);
        touch(tmp.path(), "Minecraft/Content/Minecraft.Windows.exe", 1);
        touch(tmp.path(), "Docs/readme.txt", 1);
        let scan = scan(&[tmp.path().to_path_buf()]);
        assert!(scan.errors.is_empty());
        let titles: Vec<_> = scan.games.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Game A"]);
        assert_eq!(scan.games[0].source, Source::Folder);
        assert_eq!(
            scan.games[0].install_dir.as_deref(),
            Some(tmp.path().join("Game A").as_path())
        );
    }
}
