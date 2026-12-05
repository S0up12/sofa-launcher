//! "Export diagnostics" (Settings): the logs, the settings and the game list zipped to the
//! user's Desktop, to send along with a bug report. Nothing leaves the PC.
//!
//! Left out on purpose: the secret store (`secrets\`), the TV pairing token (the settings
//! go in as the shell sees them) and the art cache.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::events::{AgentEvent, EventSender};

/// Agent logs taken, newest first.
const LOG_DAYS: usize = 7;

/// Zip on a blocking thread; answers with [`AgentEvent::DiagnosticsSaved`]. Must be called
/// inside a tokio runtime.
pub fn export(data_dir: PathBuf, settings: serde_json::Value, events: EventSender) {
    tokio::task::spawn_blocking(move || {
        let desktop = crate::library::known_folder(&windows::Win32::UI::Shell::FOLDERID_Desktop);
        let saved = match desktop
            .context("no Desktop folder")
            .and_then(|d| zip(&data_dir, &settings, &d))
        {
            Ok(file) => {
                tracing::info!(file = %file.display(), "diagnostics exported");
                Some(file)
            }
            Err(e) => {
                tracing::warn!("diagnostics export: {e:#}");
                None
            }
        };
        let _ = events.send(AgentEvent::DiagnosticsSaved(saved));
    });
}

/// Write `sofa-diagnostics-<local time>.zip` into `dest`.
fn zip(data_dir: &Path, settings: &serde_json::Value, dest: &Path) -> Result<PathBuf> {
    let name = format!("sofa-diagnostics-{}", stamp());
    let staging = std::env::temp_dir().join(&name);
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging)?;
    let result = (|| {
        gather(data_dir, settings, &staging)?;
        // The installed service's own logs, where they can be read.
        if let Some(program_files) = std::env::var_os("ProgramFiles") {
            let service = PathBuf::from(program_files).join(r"sofa\logs");
            for log in newest_logs(&service) {
                if let Some(name) = log.file_name() {
                    let to = staging
                        .join("logs")
                        .join(format!("service-{}", name.to_string_lossy()));
                    let _ = std::fs::copy(&log, to);
                }
            }
        }
        let file = dest.join(format!("{name}.zip"));
        // Windows' own bsdtar writes zip files (-a picks the format from the name).
        let status = std::process::Command::new("tar.exe")
            .args(["-a", "-c", "-f"])
            .arg(&file)
            .arg("-C")
            .arg(&staging)
            .arg(".")
            .status()
            .context("tar.exe")?;
        if !status.success() {
            bail!("tar.exe: {status}");
        }
        Ok(file)
    })();
    let _ = std::fs::remove_dir_all(&staging);
    result
}

/// Copy what goes in the zip to `out`. Missing files are skipped.
fn gather(data_dir: &Path, settings: &serde_json::Value, out: &Path) -> Result<()> {
    let logs = out.join("logs");
    std::fs::create_dir_all(&logs)?;
    for log in newest_logs(&data_dir.join("logs")) {
        if let (Some(name), Ok(text)) = (log.file_name(), std::fs::read(&log)) {
            std::fs::write(logs.join(name), redact(&String::from_utf8_lossy(&text)))?;
        }
    }
    let _ = std::fs::copy(data_dir.join("library.json"), out.join("library.json"));
    std::fs::write(
        out.join("settings.json"),
        serde_json::to_vec_pretty(settings)?,
    )?;
    std::fs::write(out.join("system.txt"), system())?;
    Ok(())
}

/// Logs written before the token was kept out of them carry `TvToken("<token>")`.
fn redact(log: &str) -> String {
    const START: &str = "TvToken(\"";
    let mut out = String::with_capacity(log.len());
    let mut rest = log;
    while let Some(at) = rest.find(START) {
        out.push_str(&rest[..at]);
        out.push_str("TvToken(<redacted>");
        let after = &rest[at + START.len()..];
        // Up to the closing quote; a line cut short ends the token at the line's end.
        let end = after.find(['"', '\n']).unwrap_or(after.len());
        rest = after[end..].strip_prefix('"').unwrap_or(&after[end..]);
    }
    out.push_str(rest);
    out
}

/// The newest [`LOG_DAYS`] `*.log` files of `dir`.
fn newest_logs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut logs: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("log")))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .collect();
    logs.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    logs.into_iter().take(LOG_DAYS).map(|(_, p)| p).collect()
}

fn system() -> String {
    let windows = std::process::Command::new("cmd.exe")
        .args(["/d", "/c", "ver"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    format!("sofa {}\n{windows}\n", env!("CARGO_PKG_VERSION"))
}

/// Local date and time for the file name: `2026-12-03-1405`.
fn stamp() -> String {
    // SAFETY: fills a plain struct.
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02}-{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gathers_logs_settings_and_library_but_no_secrets() {
        let data = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(data.path().join("logs")).unwrap();
        std::fs::create_dir_all(data.path().join("secrets")).unwrap();
        std::fs::write(data.path().join("logs/agent.2026-12-03.log"), "hello").unwrap();
        std::fs::write(data.path().join("logs/notes.txt"), "x").unwrap();
        std::fs::write(data.path().join("secrets/steamgriddb"), "key").unwrap();
        std::fs::write(data.path().join("library.json"), "{}").unwrap();
        gather(data.path(), &serde_json::json!({"ui": {}}), out.path()).unwrap();

        let mut names: Vec<String> = walk(out.path());
        names.sort();
        assert_eq!(
            names,
            [
                "library.json",
                "logs/agent.2026-12-03.log",
                "settings.json",
                "system.txt"
            ]
        );
    }

    /// Zips the real data folder into a temp folder and lists it:
    /// `cargo test -p sofa-agent diagnostics -- --ignored --nocapture`.
    #[test]
    #[ignore = "reads the real data folder"]
    fn zips_the_real_data_folder() {
        let data = sofa_core::paths::data_dir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let file = zip(&data, &serde_json::json!({}), dest.path()).unwrap();
        let list = std::process::Command::new("tar.exe")
            .arg("-tf")
            .arg(&file)
            .output()
            .unwrap();
        let list = String::from_utf8_lossy(&list.stdout);
        println!(
            "{}
{list}",
            file.display()
        );
        assert!(list.contains("library.json") && list.contains("logs/agent."));
        assert!(!list.contains("secrets"));
        let out = tempfile::tempdir().unwrap();
        gather(&data, &serde_json::json!({}), out.path()).unwrap();
        for log in std::fs::read_dir(out.path().join("logs"))
            .unwrap()
            .flatten()
        {
            let text = std::fs::read_to_string(log.path()).unwrap();
            assert!(!text.contains("TvToken(\""), "{}", log.path().display());
        }
    }

    #[test]
    fn tv_tokens_are_redacted() {
        assert_eq!(
            redact("a event=TvToken(\"135\")\nb TvToken(\"9\nc"),
            "a event=TvToken(<redacted>)\nb TvToken(<redacted>\nc"
        );
        assert_eq!(redact("plain"), "plain");
    }

    fn walk(dir: &Path) -> Vec<String> {
        let mut out = vec![];
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if p.is_dir() {
                out.extend(walk(&p).into_iter().map(|n| format!("{name}/{n}")));
            } else {
                out.push(name);
            }
        }
        out
    }
}
