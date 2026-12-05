//! Where sofa keeps its data.

use std::path::PathBuf;

/// Folder name under `%APPDATA%`.
pub const APP_DIR: &str = "sofa";

/// `%APPDATA%\sofa`, or `None` if `APPDATA` is not set.
pub fn data_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|appdata| PathBuf::from(appdata).join(APP_DIR))
}
