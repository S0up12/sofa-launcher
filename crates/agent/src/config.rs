//! Loading and saving `settings.json` with a safe fallback for corrupt files.

use std::path::{Path, PathBuf};

use sofa_core::fsutil::Origin;
use sofa_core::settings::{Settings, SettingsError};

/// Load settings from `path`. A missing/empty/corrupt file falls back to the previous good
/// save (`settings.json.bak`); without one, a corrupt file is moved to `settings.json.bad`
/// (replacing an older one) and defaults are used; an unreadable file also gives
/// defaults. Never fails.
pub fn load_or_default(path: &Path) -> Settings {
    match Settings::load_with_origin(path) {
        Ok((settings, Origin::Backup)) => {
            tracing::warn!(
                "{} is missing, empty or corrupt; using the previous good copy (.bak)",
                path.display()
            );
            settings
        }
        Ok((settings, _)) => settings,
        Err(SettingsError::Json(e)) => {
            let backup = backup_path(path);
            match std::fs::rename(path, &backup) {
                Ok(()) => tracing::warn!(
                    "settings file is corrupt ({e}); moved to {} and using defaults",
                    backup.display()
                ),
                Err(io) => tracing::warn!(
                    "settings file is corrupt ({e}); backup to {} failed ({io}); using defaults",
                    backup.display()
                ),
            }
            Settings::default()
        }
        Err(e) => {
            tracing::warn!("cannot read {}: {e}; using defaults", path.display());
            Settings::default()
        }
    }
}

/// `settings.json` -> `settings.json.bad`.
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".bad");
    path.with_file_name(name)
}

/// Save, logging instead of failing (settings changes must not take the agent down).
pub fn save(settings: &Settings, path: Option<&Path>) {
    match path {
        Some(path) => match settings.save(path) {
            Ok(()) => tracing::debug!("settings saved"),
            Err(e) => tracing::error!("saving {}: {e}", path.display()),
        },
        None => tracing::warn!("no data folder (APPDATA unset); settings not saved"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sofa_core::settings::{FILE_NAME, ShellMode};

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            load_or_default(&dir.path().join(FILE_NAME)),
            Settings::default()
        );
    }

    #[test]
    fn corrupt_file_is_backed_up_and_defaults_used() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "{ not json").unwrap();
        std::fs::write(backup_path(&path), "older backup").unwrap();

        assert_eq!(load_or_default(&path), Settings::default());
        assert!(!path.exists());
        let bad = dir.path().join("settings.json.bad");
        assert_eq!(std::fs::read_to_string(bad).unwrap(), "{ not json");
    }

    #[test]
    fn valid_file_loads_and_save_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut settings = Settings::default();
        settings.shell.mode = ShellMode::Stripped;
        save(&settings, Some(&path));
        assert_eq!(load_or_default(&path), settings);
    }

    #[test]
    fn corrupt_file_with_backup_uses_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut settings = Settings::default();
        settings.shell.mode = ShellMode::Stripped;
        save(&settings, Some(&path));
        save(&Settings::default(), Some(&path));
        std::fs::write(&path, "{ torn write").unwrap();
        assert_eq!(load_or_default(&path), settings);
    }
}
