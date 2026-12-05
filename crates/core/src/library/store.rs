//! `library.json` and `ignored.json`: loading, durable saving and merging scan results.
//!
//! Which list does what:
//! - [`Game::hidden`] (in `library.json`): the user hid the tile in the launcher. The game
//!   stays in the library with all its user fields (favourite, playtime, art) and can be
//!   un-hidden; scans keep refreshing it.
//! - `ignored.json` ([`Ignored`]): ids that scans must never add (e.g. tools, redistributables
//!   or entries removed by older versions). Edited by hand; the launcher never adds to it.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::model::{Game, Source};
use crate::fsutil::{self, FileError, Origin};

/// Library file name inside [`crate::paths::data_dir`].
pub const LIBRARY_FILE: &str = "library.json";
/// Ignore-list file name inside [`crate::paths::data_dir`].
pub const IGNORED_FILE: &str = "ignored.json";

/// Errors loading or saving library files.
#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    #[error("library I/O: {0}")]
    Io(#[from] io::Error),
    #[error("library JSON: {0}")]
    Json(#[from] serde_json::Error),
}

impl From<FileError> for LibraryError {
    fn from(e: FileError) -> Self {
        match e {
            FileError::Io(e) => Self::Io(e),
            FileError::Json(e) => Self::Json(e),
        }
    }
}

/// All known games, in display-independent order (the shell sorts).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub games: Vec<Game>,
}

impl Library {
    /// Load from `path` (falling back to `library.json.bak`, see [`fsutil::read_json`]).
    /// Missing files are an empty library; a corrupt file without a good backup is an error.
    pub fn load(path: &Path) -> Result<Self, LibraryError> {
        Self::load_with_origin(path).map(|(lib, _)| lib)
    }

    /// [`Library::load`], also telling where the data came from.
    pub fn load_with_origin(path: &Path) -> Result<(Self, Origin), LibraryError> {
        Ok(fsutil::read_json(path)?)
    }

    /// Save durably (flushed temp file, previous good file kept as `.bak`, rename).
    pub fn save(&self, path: &Path) -> Result<(), LibraryError> {
        Ok(fsutil::save_json(path, self)?)
    }

    /// Game by id.
    pub fn get(&self, id: &str) -> Option<&Game> {
        self.games.iter().find(|g| g.id == id)
    }

    /// Mutable game by id.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Game> {
        self.games.iter_mut().find(|g| g.id == id)
    }

    /// Remove the game `id`; returns it if it was there.
    pub fn remove(&mut self, id: &str) -> Option<Game> {
        let index = self.games.iter().position(|g| g.id == id)?;
        Some(self.games.remove(index))
    }

    /// Merge a full scan of every store source ([`Source::STORES`]).
    ///
    /// Equivalent to [`Library::merge_scan_for`] with all stores; prefer that with
    /// [`super::ScanReport::complete`] so a store that failed to scan is not marked
    /// uninstalled.
    pub fn merge_scan(&mut self, scanned: Vec<Game>, ignored: &HashSet<String>) {
        self.merge_scan_for(scanned, ignored, &Source::STORES);
    }

    /// Merge scan results:
    /// - ignored ids are never added;
    /// - new games are appended;
    /// - existing games get their store fields refreshed (title, installed, install_dir,
    ///   launch, update_pending) and keep their user fields;
    /// - games from a store in `scanned_sources` that the scan did not report become
    ///   `installed = false` (Manual games are never touched).
    pub fn merge_scan_for(
        &mut self,
        scanned: Vec<Game>,
        ignored: &HashSet<String>,
        scanned_sources: &[Source],
    ) {
        let mut index: HashMap<String, usize> = self
            .games
            .iter()
            .enumerate()
            .map(|(i, g)| (g.id.clone(), i))
            .collect();
        let mut seen: HashSet<String> = HashSet::new();

        for game in scanned {
            if ignored.contains(&game.id) {
                continue;
            }
            seen.insert(game.id.clone());
            match index.get(&game.id) {
                Some(&i) => {
                    let existing = &mut self.games[i];
                    existing.title = game.title;
                    existing.installed = game.installed;
                    existing.install_dir = game.install_dir;
                    existing.launch = game.launch;
                    existing.update_pending = game.update_pending;
                    existing.uninstall = game.uninstall;
                    // A store's own count already includes sessions sofa started: take
                    // the higher one rather than adding.
                    existing.playtime_secs = existing.playtime_secs.max(game.playtime_secs);
                    existing.last_played = existing.last_played.max(game.last_played);
                }
                None => {
                    index.insert(game.id.clone(), self.games.len());
                    self.games.push(game);
                }
            }
        }

        for game in &mut self.games {
            let refreshed = game.source != Source::Manual && scanned_sources.contains(&game.source);
            if refreshed && !seen.contains(&game.id) {
                game.installed = false;
                game.update_pending = false;
                game.uninstall = false;
            }
        }
    }
}

/// Ids scans never add (see the module docs for how this differs from `hidden`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Ignored(pub HashSet<String>);

impl Ignored {
    /// Load from `path` (with `.bak` fallback). A missing file is an empty list.
    pub fn load(path: &Path) -> Result<Self, LibraryError> {
        Self::load_with_origin(path).map(|(ids, _)| ids)
    }

    /// [`Ignored::load`], also telling where the data came from.
    pub fn load_with_origin(path: &Path) -> Result<(Self, Origin), LibraryError> {
        Ok(fsutil::read_json(path)?)
    }

    /// Save durably, ids sorted so the file diffs cleanly.
    pub fn save(&self, path: &Path) -> Result<(), LibraryError> {
        let mut ids: Vec<&String> = self.0.iter().collect();
        ids.sort();
        Ok(fsutil::save_json(path, &ids)?)
    }
}
