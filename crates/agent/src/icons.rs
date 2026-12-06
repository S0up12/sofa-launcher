//! The small square icons of the Desktop layout's game list. A Steam game gets the one the
//! Steam client uses: `appinfo.vdf` names it, Steam's CDN serves it. Other games get
//! SteamGridDB's, when that is the art source and there is a key.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use sofa_core::library::{steam, steam_cache};
use sofa_core::settings::ArtSource;

use crate::events::{AgentEvent, EventSender};
use crate::steamgriddb;

/// Saved size (px): the list shows them at 3.2vh, 69 px on a 4K screen.
const SIDE: u32 = 128;
/// Games per [`AgentEvent::IconsFetched`], each a library save and a message to the shell.
const BATCH: usize = 20;

/// Fetch the icons of `games` ((id, title), at least one) on a blocking thread, in batches
/// of [`AgentEvent::IconsFetched`]. A game whose lookup failed, or that has no source to
/// ask, is left out and asked again at the next scan. Must be called inside a tokio runtime.
pub fn fill(
    data_dir: PathBuf,
    games: Vec<(String, String)>,
    source: ArtSource,
    events: EventSender,
) {
    tokio::task::spawn_blocking(move || {
        let steam = steam_urls();
        let key = match source {
            ArtSource::SteamGridDb => steamgriddb::key(&data_dir),
            ArtSource::SteamStore => None,
        };
        for batch in games.chunks(BATCH) {
            let mut found = Vec::new();
            for (id, title) in batch {
                let urls = match (steam.get(id), &key) {
                    (Some(urls), _) => Ok(urls.clone()),
                    (None, Some(key)) => steamgriddb::icon_urls(key, id, title),
                    (None, None) => continue,
                };
                match urls.and_then(|urls| fetch(&data_dir, id, &urls)) {
                    Ok(file) => found.push((id.clone(), file)),
                    Err(e) => tracing::warn!(id, "icon: {e:#}"),
                }
            }
            let _ = events.send(AgentEvent::IconsFetched(found));
        }
        let _ = events.send(AgentEvent::IconFillDone);
    });
}

/// Icon URLs per game id for the apps Steam knows on this PC, sharpest first.
fn steam_urls() -> HashMap<String, Vec<String>> {
    steam::find_root()
        .and_then(|root| std::fs::read(root.join("appcache").join("appinfo.vdf")).ok())
        .and_then(|bytes| steam_cache::app_info(&bytes))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|app| {
            // The shortcut's `.ico` (up to 256 px), then the client's own 32 px list icon.
            let urls: Vec<String> = [(&app.client_icon, "ico"), (&app.icon, "jpg")]
                .into_iter()
                .filter(|(hash, _)| !hash.is_empty())
                .map(|(hash, ext)| steamgriddb::steam_icon_url(app.id, hash, ext))
                .collect();
            (!urls.is_empty()).then(|| (format!("steam:{}", app.id), urls))
        })
        .collect()
}

/// Save the first of `urls` that works as the game's icon; `None` without any URL.
fn fetch(data_dir: &Path, id: &str, urls: &[String]) -> Result<Option<PathBuf>> {
    let mut failed = None;
    for url in urls {
        match steamgriddb::download(url).and_then(|bytes| save(data_dir, id, &bytes)) {
            Ok(file) => return Ok(Some(file)),
            Err(e) => failed = Some(e),
        }
    }
    failed.map_or(Ok(None), Err)
}

/// Write an image (the largest of an `.ico`) as `<data>\art\<safe id>_icon.png`.
fn save(data_dir: &Path, id: &str, bytes: &[u8]) -> Result<PathBuf> {
    let mut icon = image::load_from_memory(bytes)?;
    if icon.width().max(icon.height()) > SIDE {
        icon = icon.resize(SIDE, SIDE, image::imageops::FilterType::Lanczos3);
    }
    let dir = data_dir.join("art");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{}_icon.png", steamgriddb::safe_name(id)));
    icon.to_rgba8().save(&file)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ico_is_saved_as_a_small_png() {
        let dir = tempfile::tempdir().unwrap();
        let ico = include_bytes!("../../shell/src-tauri/icons/icon.ico");
        let file = save(dir.path(), "steam:620", ico).unwrap();
        assert!(file.ends_with(r"art\steam_3a620_icon.png"));
        assert_eq!(image::image_dimensions(&file).unwrap(), (SIDE, SIDE));
        assert!(save(dir.path(), "steam:620", b"<html>").is_err());
        assert_eq!(fetch(dir.path(), "epic:x", &[]).unwrap(), None);
    }

    /// Fetches this PC's Steam icons and one of SteamGridDB's into `%TEMP%\sofa-icons`:
    /// `cargo test -p sofa-agent live_icons -- --ignored --nocapture`.
    #[test]
    #[ignore = "network"]
    fn live_icons() {
        let dir = std::env::temp_dir().join("sofa-icons");
        let mut sizes = std::collections::BTreeMap::<u32, u32>::new();
        for (id, urls) in steam_urls() {
            match fetch(&dir, &id, &urls) {
                Ok(Some(file)) => {
                    *sizes
                        .entry(image::image_dimensions(file).unwrap().0)
                        .or_default() += 1
                }
                other => println!("{id}: {other:?}"),
            }
        }
        println!("Steam icons per width: {sizes:?}");
        assert!(!sizes.is_empty());
        if let Some(key) = steamgriddb::key(&sofa_core::paths::data_dir().unwrap()) {
            let urls = steamgriddb::icon_urls(&key, "epic:x", "Hades").unwrap();
            println!("{urls:?}");
            assert!(fetch(&dir, "epic:x", &urls).unwrap().is_some());
        }
    }
}
