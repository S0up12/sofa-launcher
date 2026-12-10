//! Other launchers' in-game overlays, turned off by their switch in sofa's settings. sofa
//! remembers which ones it turned off itself (`overlays_off.json` in its data folder) and
//! turns only those back on when the switch goes off. Steam and Ubisoft Connect write their
//! settings when they exit, so their files are only changed while they are closed: a switch
//! flipped with one running takes effect before the next game starts.

use std::path::{Path, PathBuf};

use sofa_core::library::Source;
use sofa_core::library::registry::{self, Hive};
use sofa_core::settings::OverlaysOff;

const STATE_FILE: &str = "overlays_off.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Launcher {
    Steam,
    Ubisoft,
    GameBar,
}

impl Launcher {
    const ALL: [Launcher; 3] = [Launcher::Steam, Launcher::Ubisoft, Launcher::GameBar];

    /// Its name in the state file.
    fn name(self) -> &'static str {
        match self {
            Launcher::Steam => "steam",
            Launcher::Ubisoft => "ubisoft",
            Launcher::GameBar => "game_bar",
        }
    }

    fn wanted(self, off: &OverlaysOff) -> bool {
        match self {
            Launcher::Steam => off.steam,
            Launcher::Ubisoft => off.ubisoft,
            Launcher::GameBar => off.game_bar,
        }
    }

    /// Its settings may be written now (its client, if it saves on exit, is closed).
    fn writable(self, closed: &[Source]) -> bool {
        match self {
            Launcher::Steam => closed.contains(&Source::Steam),
            Launcher::Ubisoft => closed.contains(&Source::Ubisoft),
            Launcher::GameBar => true,
        }
    }

    /// Whether its overlay is on; `None` when it is not installed.
    fn enabled(self) -> Option<bool> {
        match self {
            Launcher::Steam => {
                let files = steam_configs();
                (!files.is_empty()).then(|| {
                    files
                        .iter()
                        .any(|f| std::fs::read_to_string(f).is_ok_and(|t| steam_overlay_on(&t)))
                })
            }
            Launcher::Ubisoft => {
                let text = std::fs::read_to_string(ubisoft_settings()?).ok()?;
                ubisoft_overlay_on(&text)
            }
            Launcher::GameBar => {
                Some(registry::read_u32(Hive::CurrentUser, GAME_BAR_KEY, GAME_BAR_VALUE) != Some(0))
            }
        }
    }

    fn set(self, on: bool) -> anyhow::Result<()> {
        match self {
            Launcher::Steam => {
                for file in steam_configs() {
                    let text = std::fs::read_to_string(&file)?;
                    let kept =
                        std::fs::read_to_string(sofa_core::fsutil::with_suffix(&file, "sofa-bak"))
                            .ok();
                    if !steam_account_changes(on, &text, kept.as_deref()) {
                        continue;
                    }
                    let value = if on { "1" } else { "0" };
                    let new = set_steam_system_key(&text, "EnableGameOverlay", value)
                        .ok_or_else(|| anyhow::anyhow!("no system section in {file:?}"))?;
                    write_kept(&file, &new)?;
                }
                Ok(())
            }
            Launcher::Ubisoft => {
                let file = ubisoft_settings().ok_or_else(|| anyhow::anyhow!("not installed"))?;
                let text = std::fs::read_to_string(&file)?;
                let new = set_ubisoft_overlay(&text, on)
                    .ok_or_else(|| anyhow::anyhow!("no overlay setting in {file:?}"))?;
                write_kept(&file, &new)?;
                Ok(())
            }
            Launcher::GameBar => write_hkcu_u32(GAME_BAR_KEY, GAME_BAR_VALUE, on.into()),
        }
    }
}

/// Bring the overlays in line with the switches, as far as `closed` allows (the store
/// clients not running now). Quick file and registry work. True when a change waits for a
/// launcher to close.
pub fn apply(off: &OverlaysOff, closed: &[Source], data_dir: &Path) -> bool {
    let state = data_dir.join(STATE_FILE);
    let names: Vec<String> = sofa_core::fsutil::read_json(&state)
        .map(|(names, _)| names)
        .unwrap_or_default();
    let mut ours: Vec<Launcher> = (Launcher::ALL.into_iter())
        .filter(|l| names.iter().any(|n| n == l.name()))
        .collect();
    let before = ours.clone();
    let mut waiting = false;
    for launcher in Launcher::ALL {
        let wanted = launcher.wanted(off);
        let turned_off = ours.contains(&launcher);
        if wanted == turned_off {
            continue;
        }
        if !launcher.writable(closed) {
            waiting = true;
            continue;
        }
        if wanted {
            // One the user turned off themselves stays theirs: never turned back on.
            if launcher.enabled() != Some(true) {
                continue;
            }
            match launcher.set(false) {
                Ok(()) => ours.push(launcher),
                Err(e) => tracing::warn!(?launcher, "turning its overlay off: {e:#}"),
            }
        } else {
            match launcher.set(true) {
                Ok(()) => ours.retain(|&l| l != launcher),
                Err(e) => tracing::warn!(?launcher, "turning its overlay back on: {e:#}"),
            }
        }
        tracing::info!(?launcher, off = wanted, "launcher overlay");
    }
    if ours != before
        && let Err(e) =
            sofa_core::fsutil::save_json(&state, &ours.iter().map(|l| l.name()).collect::<Vec<_>>())
    {
        tracing::warn!("saving {STATE_FILE}: {e:#}");
    }
    waiting
}

/// Settings > Gaming > Game Bar: "Allow your controller to open Game Bar".
const GAME_BAR_KEY: &str = r"Software\Microsoft\GameBar";
const GAME_BAR_VALUE: &str = "UseNexusForGameBarEnabled";

/// Write another program's file, the first time keeping its original as `<name>.sofa-bak`.
fn write_kept(file: &Path, text: &str) -> std::io::Result<()> {
    let kept = sofa_core::fsutil::with_suffix(file, "sofa-bak");
    if !kept.exists() {
        std::fs::copy(file, &kept)?;
    }
    sofa_core::fsutil::write_durable(file, text.as_bytes())
}

fn steam_configs() -> Vec<PathBuf> {
    let Some(root) = sofa_core::library::steam::find_root() else {
        return Vec::new();
    };
    std::fs::read_dir(root.join("userdata"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|user| user.path().join("config").join("localconfig.vdf"))
        .filter(|p| p.is_file())
        .collect()
}

/// Whether an account's overlay is switched to `on`: off only where it is on, back on only
/// where sofa turned it off (its kept original, see [`write_kept`], had it on). An account
/// with it off of its own stays off.
fn steam_account_changes(on: bool, text: &str, kept: Option<&str>) -> bool {
    steam_overlay_on(text) != on && (!on || kept.is_some_and(steam_overlay_on))
}

/// `UserLocalConfigStore > system > EnableGameOverlay`, on when missing.
fn steam_overlay_on(text: &str) -> bool {
    sofa_core::library::steam::parse_system_key(text, "EnableGameOverlay").as_deref() != Some("0")
}

/// `text` (a `localconfig.vdf`) with `key` in its top-level `system` section set to
/// `value`, the rest untouched. `None` without that section. Steam writes braces on lines
/// of their own, which this relies on.
fn set_steam_system_key(text: &str, key: &str, value: &str) -> Option<String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut depth = 0;
    let mut open = None; // the `{` line of the system section
    for (i, line) in lines.iter().enumerate() {
        match line.trim() {
            "{" => {
                depth += 1;
                if depth == 2 && i > 0 && lines[i - 1].trim() == "\"system\"" {
                    open = Some(i);
                }
            }
            "}" => {
                if depth == 2 && open.is_some() {
                    break;
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    let open = open?;
    let indent: String = lines[open]
        .chars()
        .take_while(|c| c.is_whitespace() && *c != '\n')
        .collect();
    let newline = if lines[open].ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let entry = format!("{indent}\t\"{key}\"\t\t\"{value}\"{newline}");
    let quoted = format!("\"{key}\"");
    let mut out = lines.clone();
    let mut depth = 0;
    let mut found = None;
    for (i, line) in lines.iter().enumerate().skip(open + 1) {
        match line.trim() {
            "{" => depth += 1,
            "}" if depth == 0 => break,
            "}" => depth -= 1,
            t if depth == 0 && t.starts_with(&quoted) => {
                found = Some(i);
                break;
            }
            _ => {}
        }
    }
    match found {
        Some(i) => out[i] = &entry,
        None => out.insert(open + 1, &entry),
    }
    Some(out.concat())
}

fn ubisoft_settings() -> Option<PathBuf> {
    let file = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("Ubisoft Game Launcher")
        .join("settings.yaml");
    file.is_file().then_some(file)
}

/// The line index of `enabled:` under the top-level `overlay:` of Ubisoft's settings.yaml.
fn ubisoft_overlay_line(lines: &[&str]) -> Option<usize> {
    let start = lines.iter().position(|l| l.trim_end() == "overlay:")?;
    (start + 1..lines.len())
        .take_while(|&i| lines[i].starts_with(' '))
        .find(|&i| lines[i].trim_start().starts_with("enabled:"))
}

fn ubisoft_overlay_on(text: &str) -> Option<bool> {
    let lines: Vec<&str> = text.lines().collect();
    let line = lines[ubisoft_overlay_line(&lines)?];
    Some(line.trim_start().trim_start_matches("enabled:").trim() == "true")
}

fn set_ubisoft_overlay(text: &str, on: bool) -> Option<String> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let i = ubisoft_overlay_line(&lines)?;
    let indent: String = lines[i].chars().take_while(|&c| c == ' ').collect();
    let newline = if lines[i].ends_with("\r\n") {
        "\r\n"
    } else if lines[i].ends_with('\n') {
        "\n"
    } else {
        ""
    };
    let entry = format!("{indent}enabled: {on}{newline}");
    let mut out = lines.clone();
    out[i] = &entry;
    Some(out.concat())
}

fn write_hkcu_u32(subkey: &str, name: &str, value: u32) -> anyhow::Result<()> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, RegCloseKey,
        RegCreateKeyExW, RegSetValueExW,
    };
    use windows::core::{HSTRING, PCWSTR};

    let mut key = HKEY::default();
    // SAFETY: valid strings and out-pointer; the key is closed below.
    unsafe {
        let code = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(subkey),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        );
        anyhow::ensure!(code == ERROR_SUCCESS, "opening {subkey}: {code:?}");
        let code = RegSetValueExW(
            key,
            &HSTRING::from(name),
            None,
            REG_DWORD,
            Some(&value.to_le_bytes()),
        );
        let _ = RegCloseKey(key);
        anyhow::ensure!(code == ERROR_SUCCESS, "writing {name}: {code:?}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const VDF: &str = "\"UserLocalConfigStore\"\n{\n\t\"friends\"\n\t{\n\t\t\"x\"\t\t\"{not a brace}\"\n\t}\n\t\"system\"\n\t{\n\t\t\"OverlayLogCleanupDone\"\t\t\"1\"\n\t\t\"sub\"\n\t\t{\n\t\t\t\"EnableGameOverlay\"\t\t\"1\"\n\t\t}\n\t}\n}\n";

    #[test]
    fn steam_system_key_is_added_then_changed() {
        assert!(steam_overlay_on(VDF), "missing means on");
        let off = set_steam_system_key(VDF, "EnableGameOverlay", "0").unwrap();
        assert!(off.contains(
            "\t\"system\"\n\t{\n\t\t\"EnableGameOverlay\"\t\t\"0\"\n\t\t\"OverlayLogCleanupDone\""
        ));
        assert!(!steam_overlay_on(&off));
        // The nested one with the same name is left alone.
        assert!(off.contains("\t\t\t\"EnableGameOverlay\"\t\t\"1\"\n"));
        let on = set_steam_system_key(&off, "EnableGameOverlay", "1").unwrap();
        assert_eq!(
            on.matches("\"EnableGameOverlay\"").count(),
            2,
            "replaced, not added"
        );
        assert!(steam_overlay_on(&on));
        let crlf = VDF.replace('\n', "\r\n");
        let off = set_steam_system_key(&crlf, "EnableGameOverlay", "0").unwrap();
        assert!(off.contains("\t\t\"EnableGameOverlay\"\t\t\"0\"\r\n"));
        assert_eq!(set_steam_system_key("\"a\"\n{\n}\n", "k", "v"), None);
    }

    #[test]
    fn steam_accounts_keep_their_own_choice() {
        let on = VDF;
        let off = set_steam_system_key(VDF, "EnableGameOverlay", "0").unwrap();
        let off = off.as_str();
        // Turning off: only accounts with it on.
        assert!(steam_account_changes(false, on, None));
        assert!(!steam_account_changes(false, off, None));
        // Back on: only where sofa turned it off (its kept original had it on).
        assert!(steam_account_changes(true, off, Some(on)));
        assert!(
            !steam_account_changes(true, off, Some(off)),
            "off before sofa"
        );
        assert!(
            !steam_account_changes(true, off, None),
            "never touched by sofa"
        );
        assert!(!steam_account_changes(true, on, Some(on)), "already on");
    }

    #[test]
    fn ubisoft_overlay_switch() {
        let yaml = "language: en\noverlay:\n  enabled: true\n  fps_enabled: false\nother:\n  enabled: true\n";
        assert_eq!(ubisoft_overlay_on(yaml), Some(true));
        let off = set_ubisoft_overlay(yaml, false).unwrap();
        assert_eq!(
            off,
            yaml.replacen("  enabled: true\n  fps", "  enabled: false\n  fps", 1)
        );
        assert_eq!(ubisoft_overlay_on(&off), Some(false));
        assert_eq!(ubisoft_overlay_on("overlay:\nenabled: true\n"), None);
    }
}
