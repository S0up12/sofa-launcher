//! Game library: the `library.json` model, the ignore list, and store scanners
//! (Steam, Epic, GOG, Rockstar, EA, Ubisoft, Battle.net, Xbox, game folders). Parsing is pure and unit-tested; file and registry access is kept
//! in each scanner's `scan` function and the private `registry` helper.
//!
//! Typical agent flow:
//! ```no_run
//! # use sofa_core::library::{self, Ignored, Library};
//! # let dir = sofa_core::paths::data_dir().unwrap();
//! let mut lib = Library::load(&dir.join(library::LIBRARY_FILE))?;
//! let ignored = Ignored::load(&dir.join(library::IGNORED_FILE))?;
//! let report = library::scan_all();
//! lib.merge_scan_for(report.games, &ignored.0, &report.complete);
//! lib.save(&dir.join(library::LIBRARY_FILE))?;
//! # Ok::<(), library::LibraryError>(())
//! ```

pub mod battlenet;
pub mod clients;
pub mod ea;
pub mod epic;
pub mod folders;
pub mod gog;
pub mod model;
pub mod registry;
pub mod rockstar;
pub mod scan;
pub mod steam;
pub mod steam_cache;
pub mod store;
pub mod tile;
pub mod ubisoft;
pub mod xbox;

pub use model::{
    About, Achievement, Art, ArtFit, Game, Launch, Source, epic_id, exe_id, folder_id, gog_id,
    steam_id,
};
pub use registry::{Program, installed_programs, split_command, uninstall_command};
pub use scan::{ScanError, ScanReport, StoreScan, add_owned, scan_all};
pub use store::{IGNORED_FILE, Ignored, LIBRARY_FILE, Library, LibraryError};
pub use tile::GameTile;
