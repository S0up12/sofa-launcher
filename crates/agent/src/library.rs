//! The game library as the agent owns it: `library.json` + `ignored.json` in the data
//! folder, store scans merged in, user changes from the shell (favourite, hide, played),
//! and the install folders used to recognise a running library game.
//!
//! Everything here is plain data + file I/O; scanning runs on a blocking thread
//! ([`scan`]) and comes back to the dispatcher as an [`AgentEvent::LibraryScanned`].
//!
//! Which list does what: `hidden` on a game = the user hid the tile (kept with all its
//! user data, can be un-hidden from the launcher); `ignored.json` = ids scans never add
//! (edited by hand; the launcher never writes to it).
//!
//! Loading never risks user data: a file that exists but cannot be read (locked by an
//! antivirus or OneDrive at logon) is retried a few times and then the session runs
//! read-only (nothing is saved); a corrupt file is copied to a timestamped
//! `<name>.corrupt-<unix secs>` first and only then replaced by an empty one.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use sofa_core::fsutil::{self, Origin};
use sofa_core::ipc::{self, ArtKind, ToShell};
use sofa_core::library::{
    self, About, ArtFit, Game, GameTile, IGNORED_FILE, Ignored, LIBRARY_FILE, Launch, Library,
    LibraryError, ScanReport, Source,
};
use sofa_core::settings::CaseColor;

use crate::events::{AgentEvent, EventSender};

/// Library entries that are launchers, not games: their windows keep the controller mouse
/// (no Game mode, no virtual pad).
// shortcut: hand-kept ids; replace with the per-game controller setting once that exists.
const LAUNCHER_APPS: &[&str] = &[
    // Minecraft Launcher (Xbox app). Java Edition then runs from outside its folder.
    "xbox:Microsoft.4297127D64EC6_8wekyb3d8bbwe",
];

fn is_game(g: &Game) -> bool {
    !LAUNCHER_APPS.contains(&g.id.as_str())
}

/// Games outside Steam get sofa's virtual Xbox pad (Steam Input gives Steam games one),
/// unless the game gets the real controller ([`Game::uses_direct_pad`]).
fn wants_virtual_pad(g: &Game) -> bool {
    has_pad_choice(g) && !g.uses_direct_pad()
}

/// Games whose controller sofa picks (Steam Input handles Steam games).
fn has_pad_choice(g: &Game) -> bool {
    is_game(g) && g.source != Source::Steam
}

/// Result of one store scan, as sent back to the dispatcher.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scanned {
    pub games: Vec<Game>,
    /// Stores that scanned cleanly (see `ScanReport::complete`).
    pub complete: Vec<Source>,
    pub errors: Vec<String>,
    /// Match paths of the scanned games (see [`match_path`]) whose canonical form differs
    /// (junctions, symlinks), resolved on the scan thread so the dispatcher never touches
    /// the disk for this.
    pub resolved: Vec<(PathBuf, PathBuf)>,
}

/// Run every store scanner on a blocking thread and send the result as an event.
/// Always sends exactly one [`AgentEvent::LibraryScanned`], even if a scanner panics, so
/// the dispatcher's "scanning" flag is always reset. Must be called inside a tokio
/// runtime.
pub fn scan(events: EventSender) {
    tokio::task::spawn_blocking(move || {
        let scanned = run_scan(library::scan_all);
        let _ = events.send(AgentEvent::LibraryScanned(scanned));
    });
}

/// Run `scanner` and turn its report into a [`Scanned`]; a panic becomes an empty scan
/// with no complete store (so nothing gets marked uninstalled) and an error.
fn run_scan(scanner: impl FnOnce() -> ScanReport) -> Scanned {
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let report = scanner();
        let resolved = resolve_paths(report.games.iter().filter_map(match_path));
        Scanned {
            games: report.games,
            complete: report.complete,
            errors: report.errors,
            resolved,
        }
    }));
    result.unwrap_or_else(|panic| {
        let msg = crate::panic_message(panic.as_ref());
        tracing::error!("library scan panicked: {msg}");
        Scanned {
            errors: vec![format!("scan panicked: {msg}")],
            ..Scanned::default()
        }
    })
}

/// How hard to try when a file exists but cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Retry {
    pub attempts: u32,
    /// Delay after the first failure; doubles after each further one.
    pub first_delay: Duration,
}

impl Retry {
    /// About 1.5 s in total (100 + 200 + 400 + 800 ms): enough for a scanner's lock at
    /// logon, short enough not to hold up start-up.
    pub const STARTUP: Retry = Retry {
        attempts: 5,
        first_delay: Duration::from_millis(100),
    };
}

/// Library + ignore list, saved to the data folder after every change (memory only when
/// there is no data folder or the session is read-only).
#[derive(Debug, Default)]
pub struct LibraryStore {
    dir: Option<PathBuf>,
    library: Library,
    ignored: Ignored,
    /// A file could not be read (or a corrupt one not backed up): never save this session.
    read_only: bool,
    /// Canonical forms of match paths that differ from the stored path.
    resolved: HashMap<PathBuf, PathBuf>,
}

impl LibraryStore {
    /// Load both files from `dir` (see the module docs for the error policy).
    pub fn load(dir: Option<PathBuf>) -> Self {
        Self::load_with(dir, Retry::STARTUP)
    }

    fn load_with(dir: Option<PathBuf>, retry: Retry) -> Self {
        let Some(dir) = dir else {
            tracing::warn!("no data folder; the library is kept in memory only");
            return Self::default();
        };
        let (library, library_ok) =
            load_file(&dir.join(LIBRARY_FILE), retry, Library::load_with_origin);
        let (ignored, ignored_ok) =
            load_file(&dir.join(IGNORED_FILE), retry, Ignored::load_with_origin);
        let read_only = !(library_ok && ignored_ok);
        if read_only {
            tracing::error!(
                "library files could not be loaded safely: this session is READ-ONLY and \
                 no library change (favourites, hides, play times, scans) will be saved"
            );
        }
        let resolved = resolve_paths(
            library
                .games
                .iter()
                .filter(|g| g.installed)
                .filter_map(match_path),
        )
        .into_iter()
        .collect();
        tracing::info!(
            games = library.games.len(),
            ignored = ignored.0.len(),
            read_only,
            "library loaded"
        );
        Self {
            dir: Some(dir),
            library,
            ignored,
            read_only,
            resolved,
        }
    }

    #[cfg(test)]
    pub fn games(&self) -> &[Game] {
        &self.library.games
    }

    /// Merge a scan (only stores that scanned cleanly are refreshed) and save.
    pub fn apply_scan(&mut self, scanned: Scanned) {
        for error in &scanned.errors {
            tracing::warn!("library scan: {error}");
        }
        let found = scanned.games.len();
        self.resolved.extend(scanned.resolved);
        self.library
            .merge_scan_for(scanned.games, &self.ignored.0, &scanned.complete);
        tracing::info!(
            found,
            total = self.library.games.len(),
            complete = ?scanned.complete,
            "library scan merged"
        );
        self.save_library();
    }

    /// Set the favourite flag. Returns whether anything changed.
    pub fn set_favorite(&mut self, id: &str, favorite: bool) -> bool {
        match self.library.get_mut(id) {
            Some(game) if game.favorite != favorite => {
                game.favorite = favorite;
                self.save_library();
                true
            }
            Some(_) => false,
            None => {
                tracing::warn!(id, "set favourite: unknown game");
                false
            }
        }
    }

    /// Set the game's case colour (`None`: follow the setting). Returns whether anything
    /// changed.
    pub fn set_case_color(&mut self, id: &str, color: Option<CaseColor>) -> bool {
        match self.library.get_mut(id) {
            Some(game) if game.case_color != color => {
                game.case_color = color;
                self.save_library();
                true
            }
            Some(_) => false,
            None => {
                tracing::warn!(id, "set case colour: unknown game");
                false
            }
        }
    }

    /// Remember the art picker's search for a game (`None`: back to the automatic match).
    pub fn set_art_search(&mut self, id: &str, search: Option<&str>) -> bool {
        let search = search.unwrap_or_default();
        match self.library.get_mut(id) {
            Some(game) if game.art.search != search => {
                game.art.search = search.to_owned();
                self.save_library();
                true
            }
            _ => false,
        }
    }

    /// Place a game's cover, or with `disc` the print on its disc (`None`: filling it).
    /// Returns whether anything changed.
    pub fn set_art_fit(&mut self, id: &str, fit: Option<ArtFit>, disc: bool) -> bool {
        let Some(game) = self.library.get_mut(id) else {
            tracing::warn!(id, "set art fit: unknown game");
            return false;
        };
        let slot = if disc {
            &mut game.art.disc_fit
        } else {
            &mut game.art_fit
        };
        if *slot == fit {
            return false;
        }
        *slot = fit;
        self.save_library();
        true
    }

    /// Give the game the real controller (`true`) or the virtual Xbox pad. Picking what
    /// the automatic choice gives clears the user's choice, so it stays automatic.
    /// Returns whether anything changed.
    pub fn set_direct_pad(&mut self, id: &str, direct_pad: bool) -> bool {
        match self.library.get_mut(id) {
            Some(game) if game.uses_direct_pad() != direct_pad => {
                let auto = game.native_pad.unwrap_or(false);
                game.direct_pad = (direct_pad != auto).then_some(direct_pad);
                tracing::info!(
                    id,
                    direct_pad,
                    manual = game.direct_pad.is_some(),
                    "game controller choice changed"
                );
                self.save_library();
                true
            }
            Some(_) => false,
            None => {
                tracing::warn!(id, "set direct pad: unknown game");
                false
            }
        }
    }

    /// (id, title) of the games whose controller support was never looked up.
    pub fn pad_lookups(&self) -> Vec<(String, String)> {
        self.library
            .games
            .iter()
            // Only matters at launch: a game installed later is looked up then.
            .filter(|g| g.installed && has_pad_choice(g) && g.native_pad.is_none())
            .map(|g| (g.id.clone(), g.title.clone()))
            .collect()
    }

    /// (id, title) of the visible games whose store blurb was never looked up; with
    /// `retry`, also those where nothing was found (the matching or the store may have
    /// changed since).
    pub fn about_lookups(&self, retry: bool) -> Vec<(String, String)> {
        self.library
            .games
            .iter()
            // ponytail: installed games only; a library of owned games would ask the
            // store hundreds of times at once (it limits that). Look up on opening the
            // details if not-installed games need their blurb.
            .filter(|g| !g.hidden && g.installed)
            // ponytail: games the store has no trailer or screenshots for are asked again
            // once per run (a few requests), which also fills in what blurbs from before
            // they were kept lack.
            .filter(|g| match &g.about {
                None => true,
                Some(a) => {
                    retry
                        && (a.summary.is_empty()
                            || a.trailer.is_empty()
                            || a.screenshots.is_empty())
                }
            })
            .map(|g| (g.id.clone(), g.title.clone()))
            .collect()
    }

    /// Store looked-up blurbs (an empty one = nothing found) and save.
    pub fn set_about(&mut self, found: Vec<(String, About)>) {
        for (id, about) in found {
            if let Some(game) = self.library.get_mut(&id) {
                tracing::info!(
                    id,
                    found = !about.summary.is_empty(),
                    "store blurb looked up"
                );
                game.about = Some(about);
            }
        }
        self.save_library();
    }

    /// Store looked-up controller support (`(id, native_pad)`) and save.
    pub fn set_native_pads(&mut self, found: Vec<(String, bool)>) {
        for (id, native) in found {
            if let Some(game) = self.library.get_mut(&id) {
                tracing::info!(id, native, "controller support looked up");
                game.native_pad = Some(native);
            }
        }
        self.save_library();
    }

    /// (id, title, missing kinds) of the visible games without full art that SteamGridDB
    /// was never asked about. A game not installed gets its cover only (a library of owned
    /// games would download gigabytes); `uninstalled`: those are shown at all.
    pub fn art_lookups(&self, uninstalled: bool) -> Vec<(String, String, Vec<ArtKind>)> {
        self.library
            .games
            .iter()
            .filter(|g| !g.hidden && !g.art.searched && (g.installed || uninstalled))
            .filter_map(|g| {
                let kinds = if g.installed { 3 } else { 1 };
                let missing: Vec<ArtKind> = [
                    (ArtKind::Grid, &g.art.grid),
                    (ArtKind::Hero, &g.art.hero),
                    (ArtKind::Logo, &g.art.logo),
                ]
                .into_iter()
                .take(kinds)
                .filter(|(_, path)| path.is_none())
                .map(|(kind, _)| kind)
                .collect();
                (!missing.is_empty()).then(|| (g.id.clone(), g.title.clone(), missing))
            })
            .collect()
    }

    /// (id, title, the game's own executable) of the visible games whose list icon was
    /// never looked up; `uninstalled`: games not installed are shown at all.
    pub fn icon_lookups(&self, uninstalled: bool) -> Vec<(String, String, Option<PathBuf>)> {
        self.library
            .games
            .iter()
            .filter(|g| !g.hidden && !g.art.icon_searched && (g.installed || uninstalled))
            .map(|g| {
                // Battle.net games start through the client: its exe is not theirs.
                let exe = match &g.launch {
                    Launch::Exe { path, .. } if g.installed && g.source != Source::Battlenet => {
                        Some(path.clone())
                    }
                    _ => None,
                };
                (g.id.clone(), g.title.clone(), exe)
            })
            .collect()
    }

    /// Store fetched list icons (`None`: the game has none, never ask again) and save.
    /// False when there was nothing to store.
    pub fn set_icons(&mut self, found: Vec<(String, Option<PathBuf>)>) -> bool {
        let mut changed = false;
        for (id, file) in found {
            if let Some(game) = self.library.get_mut(&id) {
                game.art.icon = file;
                game.art.icon_searched = true;
                changed = true;
            }
        }
        if changed {
            self.save_library();
        }
        changed
    }

    /// Store downloaded art files of a known game (none: SteamGridDB had nothing) and
    /// save. False for an unknown id.
    pub fn add_art(&mut self, id: &str, files: Vec<(ArtKind, PathBuf)>) -> bool {
        let Some(game) = self.library.get_mut(id) else {
            return false;
        };
        // A game not installed got its cover only: the rest follows once it is installed.
        // A disc says nothing about the rest.
        if files.iter().all(|(kind, _)| *kind != ArtKind::Disc) {
            game.art.searched = game.installed || files.is_empty();
        }
        if files.is_empty() {
            self.save_library();
        }
        for (kind, file) in files {
            self.set_art(id, kind, Some(file));
        }
        true
    }

    /// Set (or with `None` clear) one art file of a known game and save. The file it
    /// replaces is deleted when it is in sofa's art folder. False for an unknown id.
    pub fn set_art(&mut self, id: &str, kind: ArtKind, file: Option<PathBuf>) -> bool {
        let art_dir = self.dir.as_ref().map(|d| d.join("art"));
        let Some(game) = self.library.get_mut(id) else {
            return false;
        };
        if kind != ArtKind::Disc {
            game.art.searched = true;
        }
        // A placement made for the old picture would not fit the new one. Without a print
        // of its own the disc shows the cover.
        if kind == ArtKind::Grid {
            game.art_fit = None;
        }
        if kind == ArtKind::Disc || (kind == ArtKind::Grid && game.art.disc.is_none()) {
            game.art.disc_fit = None;
        }
        let slot = match kind {
            ArtKind::Grid => &mut game.art.grid,
            ArtKind::Hero => &mut game.art.hero,
            ArtKind::Logo => &mut game.art.logo,
            ArtKind::Disc => &mut game.art.disc,
        };
        let old = std::mem::replace(slot, file);
        if let Some(old) = old
            && Some(&old) != slot.as_ref()
            && old.parent() == art_dir.as_deref()
        {
            let _ = std::fs::remove_file(old);
        }
        self.save_library();
        true
    }

    /// The data folder (`None`: memory-only session).
    pub fn data_dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Set the `hidden` flag of a known game (user data is kept; unknown ids are ignored
    /// so a peer cannot grow any file). Returns whether anything changed.
    pub fn set_hidden(&mut self, id: &str, hidden: bool) -> bool {
        match self.library.get_mut(id) {
            Some(game) if game.hidden != hidden => {
                game.hidden = hidden;
                tracing::info!(id, hidden, "game visibility changed");
                self.save_library();
                true
            }
            Some(_) => false,
            None => {
                tracing::warn!(id, hidden, "hide/unhide: unknown game");
                false
            }
        }
    }

    /// Record a launch at `now` (unix seconds) and save.
    pub fn mark_played(&mut self, id: &str, now: u64) {
        if let Some(game) = self.library.get_mut(id) {
            game.last_played = Some(now);
            self.save_library();
        }
    }

    /// Add a session's play time (seconds) and save.
    pub fn add_playtime(&mut self, id: &str, secs: u64) {
        if secs == 0 {
            return;
        }
        if let Some(game) = self.library.get_mut(id) {
            game.playtime_secs = game.playtime_secs.saturating_add(secs);
            self.save_library();
        }
    }

    /// How to start `id`, if it is a known game.
    pub fn game(&self, id: &str) -> Option<&Game> {
        self.library.get(id)
    }

    pub fn launch_of(&self, id: &str) -> Option<Launch> {
        self.library.get(id).map(|g| g.launch.clone())
    }

    pub fn title_of(&self, id: &str) -> Option<String> {
        self.library.get(id).map(|g| g.title.clone())
    }

    pub fn source_of(&self, id: &str) -> Option<Source> {
        self.library.get(id).map(|g| g.source)
    }

    pub fn wants_virtual_pad(&self, id: &str) -> bool {
        self.library.get(id).is_some_and(wants_virtual_pad)
    }

    /// The message telling the shell about the current library (hidden games flagged).
    pub fn message(&self) -> ToShell {
        library_message(GameTile::all(&self.library.games))
    }

    /// Match paths of installed games (plus their canonical forms), for running-game
    /// detection. No disk access: canonical forms were resolved at load / scan time.
    pub fn game_dirs(&self) -> GameDirs {
        self.dirs_of(is_game)
    }

    /// [`Self::game_dirs`] of games that get sofa's virtual pad.
    pub fn virtual_pad_dirs(&self) -> GameDirs {
        self.dirs_of(wants_virtual_pad)
    }

    fn dirs_of(&self, keep: impl Fn(&Game) -> bool) -> GameDirs {
        let mut entries = Vec::new();
        for game in self.library.games.iter().filter(|g| g.installed && keep(g)) {
            let Some(path) = match_path(game) else {
                continue;
            };
            let entry = |p: &Path| {
                if game.source == Source::Manual {
                    MatchPath::Exe(p.to_path_buf())
                } else {
                    MatchPath::Dir(p.to_path_buf())
                }
            };
            entries.push(entry(path));
            if let Some(canonical) = self.resolved.get(path) {
                entries.push(entry(canonical));
            }
        }
        GameDirs::build(entries, BroadDirs::system())
    }

    fn save_library(&self) {
        self.save(LIBRARY_FILE, |path| self.library.save(path));
    }

    fn save(&self, file: &str, save: impl FnOnce(&Path) -> Result<(), LibraryError>) {
        let Some(dir) = &self.dir else {
            return;
        };
        if self.read_only {
            tracing::warn!("read-only session: not saving {file}");
            return;
        }
        if let Err(e) = save(&dir.join(file)) {
            tracing::error!("saving {file}: {e}");
        }
    }
}

/// Load one file with the policy from the module docs. Returns the value and whether it
/// is safe to save over the file this session.
fn load_file<T: Default>(
    path: &Path,
    retry: Retry,
    load: impl Fn(&Path) -> Result<(T, Origin), LibraryError>,
) -> (T, bool) {
    let mut delay = retry.first_delay;
    let mut attempt = 1;
    loop {
        match load(path) {
            Ok((value, Origin::Main | Origin::Missing)) => return (value, true),
            Ok((value, Origin::Backup)) => {
                tracing::error!(
                    "{} is missing, empty or corrupt; using its backup {}",
                    path.display(),
                    fsutil::backup_path(path).display()
                );
                if path.exists() {
                    match preserve_corrupt(path) {
                        Ok(copy) => tracing::warn!("kept the bad file as {}", copy.display()),
                        Err(e) => tracing::warn!("could not keep a copy of the bad file: {e}"),
                    }
                }
                return (value, true);
            }
            Err(LibraryError::Io(e)) if attempt < retry.attempts => {
                tracing::warn!(
                    attempt,
                    "cannot read {}: {e}; retrying in {delay:?}",
                    path.display()
                );
                std::thread::sleep(delay);
                delay *= 2;
                attempt += 1;
            }
            Err(LibraryError::Io(e)) => {
                tracing::error!(
                    "cannot read {} after {attempt} attempts: {e}; not overwriting it",
                    path.display()
                );
                return (T::default(), false);
            }
            Err(LibraryError::Json(e)) => {
                return match preserve_corrupt(path) {
                    Ok(copy) => {
                        tracing::error!(
                            "{} is corrupt ({e}) and has no usable backup; kept as {} and \
                             starting empty",
                            path.display(),
                            copy.display()
                        );
                        (T::default(), true)
                    }
                    Err(copy_error) => {
                        tracing::error!(
                            "{} is corrupt ({e}) and could not be backed up ({copy_error}); \
                             not overwriting it",
                            path.display()
                        );
                        (T::default(), false)
                    }
                };
            }
        }
    }
}

/// Copy `path` to `<name>.corrupt-<unix secs>[-n]`, never overwriting an older copy.
fn preserve_corrupt(path: &Path) -> std::io::Result<PathBuf> {
    let stamp = unix_now();
    let mut source = File::open(path)?;
    for n in 0..100 {
        let suffix = if n == 0 {
            format!("corrupt-{stamp}")
        } else {
            format!("corrupt-{stamp}-{n}")
        };
        let target = fsutil::with_suffix(path, &suffix);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(mut out) => {
                std::io::copy(&mut source, &mut out)?;
                out.sync_all()?;
                return Ok(target);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("too many corrupt copies"))
}

/// The path that identifies a running game: a Manual game's exact executable, a store
/// game's install folder.
fn match_path(game: &Game) -> Option<&Path> {
    match (&game.source, &game.launch) {
        (Source::Manual, Launch::Exe { path, .. }) => Some(path),
        (Source::Manual, Launch::Uri { .. }) => None,
        _ => game.install_dir.as_deref(),
    }
}

/// Canonical forms (junctions/symlinks resolved, `\\?\` stripped by [`normalize`] later)
/// of `paths` that differ from the path itself. Touches the disk: call on a scan thread
/// or at load, never on the mode tick.
fn resolve_paths<'a>(paths: impl Iterator<Item = &'a Path>) -> Vec<(PathBuf, PathBuf)> {
    paths
        .filter_map(|p| {
            let canonical = std::fs::canonicalize(p).ok()?;
            (normalize(&canonical.to_string_lossy()) != normalize(&p.to_string_lossy()))
                .then(|| (p.to_path_buf(), canonical))
        })
        .collect()
}

/// Display priority for trimming: visible before hidden, installed first, then most
/// recently played, then title (case-insensitive), then id. Mirrors the shell's sort.
fn tile_priority(a: &GameTile, b: &GameTile) -> Ordering {
    a.hidden
        .cmp(&b.hidden)
        .then(b.installed.cmp(&a.installed))
        .then(b.last_played.unwrap_or(0).cmp(&a.last_played.unwrap_or(0)))
        .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
        .then_with(|| a.id.cmp(&b.id))
}

/// [`ToShell::Library`] for `tiles`, shrunk if needed so it fits one pipe line
/// ([`ipc::MAX_LINE`]; the shell would drop the connection on an oversized line).
pub fn library_message(tiles: Vec<GameTile>) -> ToShell {
    library_message_capped(tiles, ipc::MAX_LINE)
}

/// Shrinking order: sort by [`tile_priority`]; drop art from uninstalled and hidden
/// tiles; then from the rest, lowest priority first; then drop tiles from the end.
fn library_message_capped(mut tiles: Vec<GameTile>, max: usize) -> ToShell {
    let encoded = |games: &[GameTile]| -> usize {
        ipc::encode(&ToShell::Library {
            games: games.to_vec(),
        })
        .map_or(usize::MAX, |line| line.len() - 1)
    };
    if encoded(&tiles) <= max {
        return ToShell::Library { games: tiles };
    }
    tracing::warn!(
        games = tiles.len(),
        "library too large for one message; dropping art and tiles"
    );
    tiles.sort_by(tile_priority);
    // `{"type":"library","games":[]}` plus each tile plus a comma between tiles.
    let item = |t: &GameTile| serde_json::to_string(t).map_or(usize::MAX / 4, |s| s.len());
    let mut lens: Vec<usize> = tiles.iter().map(item).collect();
    let mut total = encoded(&[]) + lens.iter().sum::<usize>() + lens.len().saturating_sub(1);
    let mut strip = |i: usize, tiles: &mut Vec<GameTile>, total: &mut usize| {
        if tiles[i].grid.is_some() || tiles[i].hero.is_some() || tiles[i].icon.is_some() {
            tiles[i] = tiles[i].clone().without_art();
            let len = item(&tiles[i]);
            *total -= lens[i] - len;
            lens[i] = len;
        }
    };
    for i in 0..tiles.len() {
        if !tiles[i].installed || tiles[i].hidden {
            strip(i, &mut tiles, &mut total);
        }
    }
    for i in (0..tiles.len()).rev() {
        if total <= max {
            break;
        }
        strip(i, &mut tiles, &mut total);
    }
    while total > max && !tiles.is_empty() {
        tiles.pop();
        let len = lens.pop().unwrap_or(0);
        total -= len + usize::from(!tiles.is_empty());
    }
    ToShell::Library { games: tiles }
}

/// One path that identifies a running library game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatchPath {
    /// A store game's install folder: anything running from inside it.
    Dir(PathBuf),
    /// A manually added game: exactly this executable.
    Exe(PathBuf),
}

/// Folders too broad to mean "this game": a store game whose install folder is one of
/// these (or above one, or inside Windows) is never matched by folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BroadDirs {
    dirs: Vec<String>,
    windows: Option<String>,
}

impl BroadDirs {
    pub fn new(dirs: impl IntoIterator<Item = PathBuf>, windows: Option<PathBuf>) -> Self {
        let norm = |p: &Path| normalize(&p.to_string_lossy());
        let windows = windows.map(|w| norm(&w)).filter(|w| !w.is_empty());
        let mut dirs: Vec<String> = dirs
            .into_iter()
            .map(|d| norm(&d))
            .filter(|d| !d.is_empty())
            .collect();
        dirs.extend(windows.clone());
        dirs.sort();
        dirs.dedup();
        Self { dirs, windows }
    }

    /// This machine's: Windows, Program Files (all three), ProgramData, the user profile
    /// and its parent, AppData, Public, Desktop, Downloads, Documents. Computed once.
    pub fn system() -> &'static BroadDirs {
        static DIRS: OnceLock<BroadDirs> = OnceLock::new();
        DIRS.get_or_init(|| {
            let env = |name: &str| std::env::var_os(name).map(PathBuf::from);
            let windows = env("SystemRoot").or_else(|| env("windir"));
            let mut dirs: Vec<PathBuf> = [
                "ProgramFiles",
                "ProgramFiles(x86)",
                "ProgramW6432",
                "ProgramData",
                "USERPROFILE",
                "APPDATA",
                "LOCALAPPDATA",
                "PUBLIC",
            ]
            .into_iter()
            .filter_map(env)
            .collect();
            if let Some(users) = env("USERPROFILE").and_then(|p| p.parent().map(Path::to_path_buf))
            {
                dirs.push(users);
            }
            dirs.extend(user_folders());
            BroadDirs::new(dirs, windows)
        })
    }

    /// Whether the (normalised) folder `dir` is too broad to stand for one game.
    fn refuses(&self, dir: &str) -> bool {
        is_root(dir)
            || self.windows.as_deref().is_some_and(|w| is_inside(dir, w))
            || self.dirs.iter().any(|b| b == dir || is_inside(b, dir))
    }
}

/// Desktop, Downloads and Documents as the shell reports them (they may be redirected,
/// e.g. to OneDrive).
fn user_folders() -> Vec<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads};
    [FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Documents]
        .iter()
        .filter_map(known_folder)
        .collect()
}

/// A known folder (`FOLDERID_*`) where the shell has it.
pub(crate) fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: the returned string is copied and then freed as documented.
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const std::ffi::c_void));
        text.map(PathBuf::from)
    }
}

/// Match paths of library games, normalised once so the per-tick check is cheap.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GameDirs {
    dirs: Vec<String>,
    exes: Vec<String>,
}

impl GameDirs {
    /// Folders `broad` refuses (and roots) are left out, so a bad `install_dir` cannot
    /// turn every program into a game; executables are matched exactly.
    pub fn build(entries: impl IntoIterator<Item = MatchPath>, broad: &BroadDirs) -> Self {
        let mut out = Self::default();
        for entry in entries {
            match entry {
                MatchPath::Dir(d) => {
                    let d = normalize(&d.to_string_lossy());
                    if !broad.refuses(&d) {
                        out.dirs.push(d);
                    }
                }
                MatchPath::Exe(e) => {
                    let e = normalize(&e.to_string_lossy());
                    if !is_root(&e) {
                        out.exes.push(e);
                    }
                }
            }
        }
        for list in [&mut out.dirs, &mut out.exes] {
            list.sort();
            list.dedup();
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.dirs.is_empty() && self.exes.is_empty()
    }

    /// Whether `exe` is one of the executables or lies inside one of the folders
    /// (case-insensitive, `/` = `\`, never a mere name prefix: `C:\Games\Foo` does not
    /// contain `C:\Games\Foobar\x.exe`).
    pub fn contains(&self, exe: &Path) -> bool {
        let exe = normalize(&exe.to_string_lossy());
        self.exes.contains(&exe) || self.dirs.iter().any(|dir| is_inside(&exe, dir))
    }
}

/// `path` lies strictly inside `dir`; both already [`normalize`]d.
pub(crate) fn is_inside(path: &str, dir: &str) -> bool {
    path.len() > dir.len() && path.starts_with(dir) && path.as_bytes()[dir.len()] == b'\\'
}

/// Lowercase, `\` separators, no `\\?\` prefix, no empty or `.` components, no trailing
/// separator. UNC paths keep their leading `\\`.
pub(crate) fn normalize(path: &str) -> String {
    let path = path.replace('/', "\\");
    let path = if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        path
    };
    let unc = path.starts_with(r"\\");
    let joined = path
        .split('\\')
        .filter(|c| !c.is_empty() && *c != ".")
        .collect::<Vec<_>>()
        .join("\\");
    let joined = joined.to_lowercase();
    if unc { format!(r"\\{joined}") } else { joined }
}

/// A drive root (`c:`), share root (`\\server\share`) or empty path.
fn is_root(normalized: &str) -> bool {
    let (body, min) = match normalized.strip_prefix(r"\\") {
        Some(body) => (body, 3),
        None => (normalized, 2),
    };
    body.split('\\').count() < min || body.is_empty()
}

/// Current time in unix seconds.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use sofa_core::library::steam_id;

    const NO_WAIT: Retry = Retry {
        attempts: 3,
        first_delay: Duration::ZERO,
    };

    fn dirs(list: &[&str]) -> GameDirs {
        dirs_with(list, &BroadDirs::default())
    }

    fn dirs_with(list: &[&str], broad: &BroadDirs) -> GameDirs {
        GameDirs::build(list.iter().map(|d| MatchPath::Dir(PathBuf::from(d))), broad)
    }

    #[test]
    fn exe_inside_install_dir_matches() {
        let d = dirs(&[r"C:\Games\Foo"]);
        assert!(d.contains(Path::new(r"C:\Games\Foo\foo.exe")));
        assert!(d.contains(Path::new(r"C:\Games\Foo\bin\x64\foo.exe")));
        assert!(!d.contains(Path::new(r"C:\Games\Bar\bar.exe")));
    }

    #[test]
    fn no_false_prefix_match() {
        let d = dirs(&[r"C:\Games\Foo"]);
        assert!(!d.contains(Path::new(r"C:\Games\Foobar\foobar.exe")));
        assert!(!d.contains(Path::new(r"C:\Games\Foo")), "the folder itself");
        assert!(!d.contains(Path::new(r"C:\Games\Fo")));
    }

    #[test]
    fn case_and_separators_are_normalised() {
        let d = dirs(&["c:/program files (x86)/steam/steamapps/common/Portal 2/"]);
        assert!(d.contains(Path::new(
            r"C:\Program Files (x86)\Steam\steamapps\common\portal 2\portal2.exe"
        )));
        let d = dirs(&[r"D:\SteamLibrary\\steamapps\common\.\Elden Ring\"]);
        assert!(d.contains(Path::new(
            r"\\?\D:\STEAMLIBRARY\steamapps\common\ELDEN RING\Game\eldenring.exe"
        )));
    }

    #[test]
    fn unc_paths() {
        let d = dirs(&[r"\\nas\games\Doom"]);
        assert!(d.contains(Path::new(r"\\NAS\Games\Doom\doom.exe")));
        assert!(d.contains(Path::new(r"\\?\UNC\nas\games\doom\doom.exe")));
        assert!(!d.contains(Path::new(r"\\nas\games\Doom2\doom.exe")));
        assert!(!d.contains(Path::new(r"C:\nas\games\Doom\doom.exe")));
    }

    #[test]
    fn roots_are_ignored() {
        let d = dirs(&[r"C:\", "C:", "", r"\\nas\games", "/"]);
        assert!(d.is_empty(), "{d:?}");
        assert!(!d.contains(Path::new(r"C:\Windows\explorer.exe")));
        assert!(!dirs(&[r"C:\Games"]).is_empty());
    }

    #[test]
    fn non_ascii_case_folding() {
        let d = dirs(&[r"C:\Spiele\ÜBER"]);
        assert!(d.contains(Path::new(r"c:\spiele\über\game.exe")));
    }

    fn broad() -> BroadDirs {
        BroadDirs::new(
            [
                r"C:\Program Files",
                r"C:\Program Files (x86)",
                r"C:\Users\me",
                r"C:\Users",
                r"C:\Users\me\Desktop",
                r"D:\OneDrive\Downloads",
                r"C:\Users\me\Documents",
            ]
            .map(PathBuf::from),
            Some(PathBuf::from(r"C:\Windows")),
        )
    }

    #[test]
    fn broad_store_dirs_are_refused() {
        let b = broad();
        for bad in [
            r"C:\Windows",
            r"C:\Windows\System32",
            r"C:\Program Files",
            r"c:\program files (x86)\",
            r"C:\Users\me",
            r"C:\Users",
            r"C:\Users\me\Desktop",
            r"D:\OneDrive\Downloads",
            r"D:\OneDrive",
            r"C:\Users\me\Documents",
        ] {
            assert!(dirs_with(&[bad], &b).is_empty(), "{bad} accepted");
        }
        let d = dirs_with(
            &[
                r"C:\Program Files\Some Game",
                r"C:\Users\me\Documents\My Games\Foo",
            ],
            &b,
        );
        assert!(d.contains(Path::new(r"C:\Program Files\Some Game\game.exe")));
        assert!(d.contains(Path::new(r"C:\Users\me\Documents\My Games\Foo\x.exe")));
        assert!(!d.contains(Path::new(r"C:\Program Files\Other\x.exe")));
    }

    #[test]
    fn manual_games_match_only_their_exe() {
        let d = GameDirs::build(
            [
                MatchPath::Exe(PathBuf::from(r"C:\Windows\System32\notepad.exe")),
                MatchPath::Exe(PathBuf::from(r"C:\Users\me\Desktop\game.exe")),
            ],
            &broad(),
        );
        assert!(d.contains(Path::new(r"c:\windows\system32\NOTEPAD.EXE")));
        assert!(d.contains(Path::new(r"C:\Users\me\Desktop\game.exe")));
        assert!(!d.contains(Path::new(r"C:\Windows\explorer.exe")));
        assert!(!d.contains(Path::new(r"C:\Users\me\Desktop\other.exe")));
        assert!(!d.contains(Path::new(r"C:\Windows\System32\notepad.exe\x")));
    }

    #[test]
    fn system_broad_dirs_cover_windows_and_profile() {
        let b = BroadDirs::system();
        let windows = std::env::var("SystemRoot").unwrap();
        assert!(b.refuses(&normalize(&windows)));
        assert!(b.refuses(&normalize(&std::env::var("USERPROFILE").unwrap())));
        assert!(b.refuses(&normalize(&std::env::var("ProgramFiles").unwrap())));
    }

    fn game(appid: u32, installed: bool, dir: Option<&str>) -> Game {
        let mut g = Game::new(
            steam_id(appid),
            format!("Game {appid}"),
            Source::Steam,
            Launch::Uri {
                uri: format!("steam://rungameid/{appid}"),
            },
        );
        g.installed = installed;
        g.install_dir = dir.map(PathBuf::from);
        g
    }

    fn store_in(dir: &Path) -> LibraryStore {
        LibraryStore::load_with(Some(dir.to_path_buf()), NO_WAIT)
    }

    fn full_scan(games: Vec<Game>) -> Scanned {
        Scanned {
            games,
            complete: Source::STORES.to_vec(),
            ..Scanned::default()
        }
    }

    #[test]
    fn scan_merge_save_and_reload() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = store_in(tmp.path());
        assert!(store.games().is_empty());
        assert!(!store.read_only);
        store.apply_scan(full_scan(vec![
            game(1, true, Some(r"C:\G\one")),
            game(2, true, None),
        ]));
        assert_eq!(store.games().len(), 2);
        assert!(store.set_favorite("steam:1", true));
        assert!(!store.set_favorite("steam:1", true), "unchanged");
        assert!(!store.set_favorite("steam:9", true), "unknown");
        store.mark_played("steam:2", 1234);

        let reloaded = store_in(tmp.path());
        assert!(reloaded.games()[0].favorite);
        assert_eq!(reloaded.games()[1].last_played, Some(1234));
    }

    #[test]
    fn art_is_looked_up_once_and_replaced_files_are_deleted() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = store_in(tmp.path());
        store.apply_scan(full_scan(vec![game(1, true, None), game(2, true, None)]));
        let ids = |s: &LibraryStore| -> Vec<String> {
            s.art_lookups(true).into_iter().map(|(id, ..)| id).collect()
        };
        assert_eq!(ids(&store), ["steam:1", "steam:2"]);
        assert!(store.add_art("steam:1", vec![]), "nothing found");
        assert!(!store.add_art("steam:9", vec![]), "unknown");
        assert_eq!(ids(&store), ["steam:2"]);

        let art = tmp.path().join("art");
        std::fs::create_dir_all(&art).unwrap();
        let (a, b) = (art.join("a.png"), art.join("b.png"));
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        assert!(store.add_art("steam:2", vec![(ArtKind::Grid, a.clone())]));
        assert!(store.set_art("steam:2", ArtKind::Grid, Some(b.clone())));
        assert!(!a.exists() && b.exists(), "replaced file deleted");
        assert!(store.set_art("steam:2", ArtKind::Grid, None));
        assert!(!b.exists(), "generated cover chosen");

        // Rescans keep the choice and never ask again.
        store.apply_scan(full_scan(vec![game(1, true, None), game(2, true, None)]));
        let reloaded = store_in(tmp.path());
        assert!(ids(&reloaded).is_empty());
        assert_eq!(reloaded.games()[1].art.grid, None);
    }

    #[test]
    fn icons_are_looked_up_once_also_with_art_searched() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = store_in(tmp.path());
        store.apply_scan(full_scan(vec![game(1, true, None), game(2, true, None)]));
        store.add_art("steam:1", vec![]);
        assert_eq!(store.icon_lookups(false).len(), 2);
        let file = tmp.path().join("i.png");
        assert!(store.set_icons(vec![("steam:1".into(), Some(file.clone()))]));
        assert!(store.set_icons(vec![("steam:2".into(), None)]));
        assert!(!store.set_icons(vec![("steam:9".into(), None)]), "unknown");
        let reloaded = store_in(tmp.path());
        assert!(reloaded.icon_lookups(true).is_empty());
        assert_eq!(reloaded.games()[0].art.icon, Some(file));
    }

    #[test]
    fn case_color_is_saved() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = store_in(tmp.path());
        store.apply_scan(full_scan(vec![game(1, true, None)]));
        assert!(store.set_case_color("steam:1", Some(CaseColor::Red)));
        assert!(
            !store.set_case_color("steam:1", Some(CaseColor::Red)),
            "unchanged"
        );
        assert!(!store.set_case_color("steam:9", None), "unknown");
        let saved = store_in(tmp.path());
        let g = saved.games().iter().find(|g| g.id == "steam:1").unwrap();
        assert_eq!(g.case_color, Some(CaseColor::Red));
    }

    #[test]
    fn art_fit_is_saved_and_cleared_by_a_new_cover() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = store_in(tmp.path());
        store.apply_scan(full_scan(vec![game(1, true, None)]));
        let fit = ArtFit {
            zoom: 110,
            x: 20,
            y: -40,
        };
        assert!(store.set_art_fit("steam:1", Some(fit), false));
        assert!(!store.set_art_fit("steam:1", Some(fit), false), "unchanged");
        assert!(!store.set_art_fit("steam:9", None, false), "unknown");
        let mut saved = store_in(tmp.path());
        let g = saved.games().iter().find(|g| g.id == "steam:1").unwrap();
        assert_eq!(g.art_fit, Some(fit));
        assert!(saved.set_art("steam:1", ArtKind::Hero, None));
        assert_eq!(saved.games()[0].art_fit, Some(fit), "other art keeps it");
        assert!(saved.set_art("steam:1", ArtKind::Grid, None));
        assert_eq!(saved.games()[0].art_fit, None);
    }

    #[test]
    fn a_disc_has_its_own_print_and_placement() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = store_in(tmp.path());
        store.apply_scan(full_scan(vec![game(1, true, None)]));
        let fit = Some(ArtFit {
            zoom: 150,
            x: 0,
            y: 100,
        });
        // Printed with the cover: a new cover drops the placement.
        assert!(store.set_art_fit("steam:1", fit, true));
        assert_eq!(store.games()[0].art_fit, None, "the cover's stays");
        assert!(store.set_art("steam:1", ArtKind::Grid, None));
        assert_eq!(store.games()[0].art.disc_fit, None);
        // Its own print: only a new print does.
        let file = tmp.path().join("d.png");
        assert!(store.add_art("steam:1", vec![(ArtKind::Disc, file.clone())]));
        assert!(store.set_art_fit("steam:1", fit, true));
        assert!(store.set_art("steam:1", ArtKind::Grid, None));
        store.apply_scan(full_scan(vec![game(1, true, None)]));
        let mut saved = store_in(tmp.path());
        assert_eq!(saved.games()[0].art.disc, Some(file));
        assert_eq!(saved.games()[0].art.disc_fit, fit);
        assert!(saved.set_art("steam:1", ArtKind::Disc, None));
        assert_eq!(saved.games()[0].art.disc_fit, None);
    }

    #[test]
    fn picking_a_disc_does_not_stop_the_art_lookup() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = store_in(tmp.path());
        store.apply_scan(full_scan(vec![game(1, true, None)]));
        let disc = (ArtKind::Disc, tmp.path().join("d.png"));
        assert!(store.add_art("steam:1", vec![disc]));
        assert!(store.set_art("steam:1", ArtKind::Disc, None));
        assert_eq!(store.art_lookups(true).len(), 1);
    }

    #[test]
    fn direct_pad_turns_the_virtual_pad_off() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = store_in(tmp.path());
        let mut epic = game(1, true, Some(r"C:\G\one"));
        epic.id = "epic:1".into();
        epic.source = Source::Epic;
        store.apply_scan(full_scan(vec![epic, game(2, true, None)]));
        assert!(store.wants_virtual_pad("epic:1"));
        assert!(!store.wants_virtual_pad("steam:2"), "Steam Input");
        assert!(store.set_direct_pad("epic:1", true));
        assert!(!store.set_direct_pad("epic:1", true), "unchanged");
        assert!(!store.wants_virtual_pad("epic:1"));
        assert!(!store_in(tmp.path()).wants_virtual_pad("epic:1"), "saved");
    }

    #[test]
    fn looked_up_support_is_automatic_and_overridable() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = store_in(tmp.path());
        let mut epic = game(1, true, Some(r"C:\G\one"));
        epic.id = "epic:1".into();
        epic.source = Source::Epic;
        store.apply_scan(full_scan(vec![epic, game(2, true, None)]));
        assert_eq!(
            store.pad_lookups(),
            vec![("epic:1".into(), "Game 1".into())]
        );
        store.set_native_pads(vec![("epic:1".into(), true)]);
        assert!(store.pad_lookups().is_empty(), "looked up once");
        assert!(!store.wants_virtual_pad("epic:1"), "automatic: native pad");
        assert!(store.set_direct_pad("epic:1", false));
        assert!(store.wants_virtual_pad("epic:1"), "user override");
        assert!(store.set_direct_pad("epic:1", true));
        let game = store.games().iter().find(|g| g.id == "epic:1").unwrap();
        assert_eq!(game.direct_pad, None, "back to automatic");
    }

    #[test]
    fn failed_store_keeps_games_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = store_in(tmp.path());
        store.apply_scan(full_scan(vec![game(1, true, None)]));
        // Steam failed this time: nothing reported, but it must stay installed.
        store.apply_scan(Scanned {
            complete: vec![Source::Epic, Source::Gog],
            errors: vec!["Steam: boom".into()],
            ..Scanned::default()
        });
        assert!(store.games()[0].installed);
    }

    #[test]
    fn hide_keeps_user_data_and_can_be_undone() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = store_in(tmp.path());
        let scan = || full_scan(vec![game(1, true, None), game(2, true, None)]);
        store.apply_scan(scan());
        store.set_favorite("steam:1", true);
        assert!(store.set_hidden("steam:1", true));
        assert!(!store.set_hidden("steam:1", true), "already hidden");
        assert!(!store.set_hidden("steam:999", true), "unknown id");
        store.apply_scan(scan());
        assert_eq!(store.games().len(), 2, "scans keep the hidden game");

        let mut reloaded = store_in(tmp.path());
        let g1 = &reloaded.games()[0];
        assert!(g1.hidden && g1.favorite, "{g1:?}");
        assert!(
            reloaded.ignored.0.is_empty(),
            "hide never writes ignored.json"
        );
        assert!(!tmp.path().join(IGNORED_FILE).exists());
        let ToShell::Library { games } = reloaded.message() else {
            panic!("not a library message");
        };
        assert!(games.iter().any(|t| t.id == "steam:1" && t.hidden));
        assert!(reloaded.set_hidden("steam:1", false));
        assert!(!store_in(tmp.path()).games()[0].hidden);
    }

    #[test]
    fn ignored_ids_are_never_added_by_scans() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join(IGNORED_FILE), r#"["steam:1"]"#).unwrap();
        let mut store = store_in(tmp.path());
        store.apply_scan(full_scan(vec![game(1, true, None), game(2, true, None)]));
        let ids: Vec<&str> = store.games().iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, ["steam:2"]);
    }

    #[test]
    fn game_dirs_only_from_installed_games() {
        let mut store = LibraryStore::default();
        store.library.games = vec![
            game(1, true, Some(r"C:\G\one")),
            game(2, false, Some(r"C:\G\two")),
            game(3, true, None),
        ];
        let d = store.game_dirs();
        assert!(d.contains(Path::new(r"C:\G\one\a.exe")));
        assert!(!d.contains(Path::new(r"C:\G\two\a.exe")));
    }

    #[test]
    fn manual_game_in_broad_folder_matches_only_its_exe() {
        let mut store = LibraryStore::default();
        store.library.games = vec![Game::manual(
            "Tool".into(),
            PathBuf::from(r"C:\Windows\System32\tool.exe"),
        )];
        let d = store.game_dirs();
        assert!(d.contains(Path::new(r"C:\Windows\System32\tool.exe")));
        assert!(!d.contains(Path::new(r"C:\Windows\System32\cmd.exe")));
    }

    #[test]
    fn resolved_paths_also_match() {
        let mut store = LibraryStore::default();
        store.library.games = vec![game(1, true, Some(r"C:\Games\Link"))];
        store.resolved.insert(
            PathBuf::from(r"C:\Games\Link"),
            PathBuf::from(r"\\?\E:\Real\Game"),
        );
        let d = store.game_dirs();
        assert!(d.contains(Path::new(r"C:\Games\Link\g.exe")));
        assert!(d.contains(Path::new(r"E:\Real\Game\bin\g.exe")));
    }

    #[test]
    fn junction_is_resolved_at_load() {
        let tmp = tempfile::tempdir().unwrap();
        // Long form: CI's TEMP is an 8.3 short path, but resolving the junction yields the long one.
        let canonical = std::fs::canonicalize(tmp.path()).unwrap();
        let base = PathBuf::from(canonical.to_string_lossy().trim_start_matches(r"\\?\"));
        let real = base.join("real");
        std::fs::create_dir(&real).unwrap();
        let link = base.join("link");
        // Directory junctions need no privilege (symlinks do).
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let mut lib = Library::default();
        lib.games.push(game(1, true, Some(&link.to_string_lossy())));
        lib.save(&tmp.path().join(LIBRARY_FILE)).unwrap();

        let store = store_in(tmp.path());
        let d = store.game_dirs();
        assert!(d.contains(&link.join("g.exe")));
        assert!(d.contains(&real.join("g.exe")), "{d:?}");
    }

    #[test]
    fn corrupt_library_without_backup_is_kept_and_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(LIBRARY_FILE);
        std::fs::write(&path, "{not json").unwrap();
        // An older corrupt copy with the same stamp must not be overwritten.
        let older = fsutil::with_suffix(&path, &format!("corrupt-{}", unix_now()));
        std::fs::write(&older, "older").unwrap();
        let store = store_in(tmp.path());
        assert!(store.games().is_empty());
        assert!(!store.read_only, "backed up, so saving is safe");
        assert_eq!(std::fs::read_to_string(&older).unwrap(), "older");
        let copies: Vec<String> = std::fs::read_dir(tmp.path())
            .unwrap()
            .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap_or_default())
            .filter(|t| t == "{not json")
            .collect();
        assert_eq!(copies.len(), 2, "original + timestamped copy");
    }

    #[test]
    fn corrupt_library_falls_back_to_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(LIBRARY_FILE);
        let mut store = store_in(tmp.path());
        store.apply_scan(full_scan(vec![game(1, true, None)]));
        store.set_favorite("steam:1", true);
        std::fs::write(&path, "").unwrap();
        let store = store_in(tmp.path());
        assert_eq!(store.games().len(), 1, "restored from library.json.bak");
        assert!(!store.read_only);
    }

    #[test]
    fn unreadable_library_makes_the_session_read_only() {
        let tmp = tempfile::tempdir().unwrap();
        // A directory where the file should be: every read fails with access denied.
        std::fs::create_dir(tmp.path().join(LIBRARY_FILE)).unwrap();
        let mut store = store_in(tmp.path());
        assert!(store.read_only);
        store.apply_scan(full_scan(vec![game(1, true, None)]));
        assert_eq!(store.games().len(), 1, "still works in memory");
        assert!(tmp.path().join(LIBRARY_FILE).is_dir(), "nothing written");
        assert!(!fsutil::backup_path(&tmp.path().join(LIBRARY_FILE)).exists());
    }

    #[test]
    fn unreadable_ignore_list_also_blocks_saving() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join(IGNORED_FILE)).unwrap();
        let mut store = store_in(tmp.path());
        assert!(store.read_only);
        store.apply_scan(full_scan(vec![game(1, true, None)]));
        assert!(!tmp.path().join(LIBRARY_FILE).exists());
    }

    #[test]
    fn transient_read_errors_are_retried() {
        let calls = Cell::new(0);
        let (value, writable) = load_file(Path::new("x"), NO_WAIT, |_| {
            calls.set(calls.get() + 1);
            if calls.get() < 3 {
                Err(LibraryError::Io(
                    std::io::ErrorKind::PermissionDenied.into(),
                ))
            } else {
                Ok((7u32, Origin::Main))
            }
        });
        assert_eq!((value, writable, calls.get()), (7, true, 3));

        calls.set(0);
        let (value, writable) = load_file(Path::new("x"), NO_WAIT, |_| {
            calls.set(calls.get() + 1);
            Err::<(u32, Origin), _>(LibraryError::Io(
                std::io::ErrorKind::PermissionDenied.into(),
            ))
        });
        assert_eq!((value, writable, calls.get()), (0, false, NO_WAIT.attempts));
    }

    #[test]
    fn corrupt_file_that_cannot_be_copied_is_read_only() {
        let tmp = tempfile::tempdir().unwrap();
        // Corrupt JSON reported for a file that does not exist: the copy fails.
        let (_, writable) = load_file(&tmp.path().join("gone.json"), NO_WAIT, |_| {
            Err::<(u32, Origin), _>(LibraryError::Json(
                serde_json::from_str::<u32>("x").unwrap_err(),
            ))
        });
        assert!(!writable);
    }

    #[test]
    fn panicking_scan_still_reports() {
        let scanned = run_scan(|| panic!("scanner exploded"));
        assert!(scanned.games.is_empty() && scanned.complete.is_empty());
        assert_eq!(scanned.errors, ["scan panicked: scanner exploded"]);
    }

    #[test]
    fn scan_report_is_passed_through() {
        let scanned = run_scan(|| ScanReport {
            games: vec![game(1, true, Some(r"Z:\definitely\not\there"))],
            errors: vec![],
            complete: vec![Source::Steam],
        });
        assert_eq!(scanned.games.len(), 1);
        assert_eq!(scanned.complete, [Source::Steam]);
        assert!(
            scanned.resolved.is_empty(),
            "missing folders do not resolve"
        );
    }

    #[test]
    fn launch_of_known_game() {
        let mut store = LibraryStore::default();
        store.library.games = vec![game(620, true, None)];
        assert_eq!(
            store.launch_of("steam:620"),
            Some(Launch::Uri {
                uri: "steam://rungameid/620".into()
            })
        );
        assert_eq!(store.launch_of("steam:1"), None);
    }

    fn tile(i: usize, art: bool) -> GameTile {
        let mut g = game(i as u32, true, None);
        if art {
            g.art.grid = Some(PathBuf::from(format!(
                r"C:\art\{i}_grid_with_a_long_name.png"
            )));
        }
        GameTile::from(&g)
    }

    fn line_len(games: &[GameTile]) -> usize {
        ipc::encode(&ToShell::Library {
            games: games.to_vec(),
        })
        .unwrap()
        .len()
            - 1
    }

    #[test]
    fn small_library_is_sent_whole() {
        let tiles: Vec<GameTile> = (0..3).map(|i| tile(i, true)).collect();
        assert_eq!(
            library_message_capped(tiles.clone(), ipc::MAX_LINE),
            ToShell::Library { games: tiles }
        );
    }

    #[test]
    fn oversized_library_drops_art_then_games() {
        let tiles: Vec<GameTile> = (0..50).map(|i| tile(i, true)).collect();
        let mut bare: Vec<GameTile> = tiles.iter().cloned().map(GameTile::without_art).collect();
        bare.sort_by(tile_priority);
        let bare_len = line_len(&bare);
        // Fits without art.
        assert_eq!(
            library_message_capped(tiles.clone(), bare_len),
            ToShell::Library { games: bare }
        );
        // Does not fit even without art: truncated, but still under the cap.
        let cap = bare_len / 2;
        let ToShell::Library { games } = library_message_capped(tiles.clone(), cap) else {
            panic!("not a library message");
        };
        assert!(!games.is_empty() && games.len() < 50);
        assert!(games.iter().all(|t| t.grid.is_none()));
        assert!(line_len(&games) <= cap);
        // Absurd cap: empty list rather than an oversized line.
        assert_eq!(
            library_message_capped(tiles, 5),
            ToShell::Library { games: vec![] }
        );
    }

    /// ~5000 tiles with long titles and both art paths: well over MAX_LINE.
    fn big_library() -> Vec<GameTile> {
        (0..5000)
            .map(|i| {
                let mut g = game(1_000_000 + i, i % 3 != 0, None);
                g.title = format!("A Rather Long Game Title: The Definitive Edition, Part {i}");
                g.last_played = (i % 2 == 0).then_some(1_700_000_000 + u64::from(i));
                g.hidden = i % 50 == 7;
                let art = |kind: &str| {
                    Some(PathBuf::from(format!(
                        r"C:\Users\SomeLongUserName\AppData\Roaming\sofa\art\steam_{i:07}_{kind}.png"
                    )))
                };
                g.art.grid = art("grid");
                g.art.hero = art("hero");
                g.art.logo = art("logo");
                GameTile::from(&g)
            })
            .collect()
    }

    #[test]
    fn five_thousand_tiles_keep_art_for_the_top_tiles() {
        let tiles = big_library();
        assert!(line_len(&tiles) > ipc::MAX_LINE);
        let ToShell::Library { games } = library_message(tiles) else {
            panic!("not a library message");
        };
        assert!(line_len(&games) <= ipc::MAX_LINE);
        assert_eq!(games.len(), 5000, "dropping art is enough");
        // Shell order, hidden last.
        assert!(
            games
                .windows(2)
                .all(|w| tile_priority(&w[0], &w[1]).is_le())
        );
        // Uninstalled and hidden tiles lost their art first.
        assert!(
            games
                .iter()
                .filter(|t| !t.installed || t.hidden)
                .all(|t| t.grid.is_none() && t.hero.is_none())
        );
        // The most recently played installed tiles keep theirs; art is a prefix.
        assert!(games[0].grid.is_some(), "{:?}", games[0]);
        let with_art = games.iter().take_while(|t| t.grid.is_some()).count();
        assert!(games[with_art..].iter().all(|t| t.grid.is_none()));
    }

    #[test]
    fn five_thousand_tiles_trimmed_from_the_end() {
        let tiles = big_library();
        let cap = ipc::MAX_LINE / 4;
        let ToShell::Library { games } = library_message_capped(tiles, cap) else {
            panic!("not a library message");
        };
        assert!(line_len(&games) <= cap);
        assert!(games.len() > 1000 && games.len() < 5000, "{}", games.len());
        // What is left is the head of the shell order: installed, recently played.
        assert!(games.iter().all(|t| t.installed && !t.hidden));
        assert!(games.iter().all(|t| t.grid.is_none()));
        // Exactly at the boundary: one more tile would not fit.
        let mut all = big_library();
        all.sort_by(tile_priority);
        let next = all[games.len()].clone().without_art();
        let mut more = games.clone();
        more.push(next);
        assert!(line_len(&more) > cap);
    }
}
