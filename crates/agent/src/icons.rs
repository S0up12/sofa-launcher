//! The small square icons of the Desktop layout's game list. A Steam game gets the one the
//! Steam client uses: `appinfo.vdf` names it, Steam's CDN serves it. Other games get
//! SteamGridDB's, when that is the art source and there is a key. Without either, a game
//! started from its own executable gets that file's icon.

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

/// Fetch the icons of `games` ((id, title, exe), at least one) on a blocking thread, in batches
/// of [`AgentEvent::IconsFetched`]. A game whose lookup failed, or that has no source to
/// ask, is left out and asked again at the next scan. Must be called inside a tokio runtime.
pub fn fill(
    data_dir: PathBuf,
    games: Vec<(String, String, Option<PathBuf>)>,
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
            for (id, title, exe) in batch {
                let file = match (steam.get(id), &key) {
                    (Some(urls), _) => fetch(&data_dir, id, urls),
                    (None, Some(key)) => steamgriddb::icon_urls(key, id, title)
                        .and_then(|urls| fetch(&data_dir, id, &urls)),
                    (None, None) => Ok(None),
                };
                let from_exe = || {
                    let exe = exe.as_deref()?;
                    exe_icon(exe)
                        .and_then(|icon| save(&data_dir, id, icon.into()))
                        .inspect_err(|e| tracing::debug!(id, "exe icon: {e:#}"))
                        .ok()
                };
                // Without any source to ask, nothing is stored: a key added later asks.
                let asked = steam.contains_key(id) || key.is_some();
                match file.map(|file| file.or_else(from_exe)) {
                    Ok(Some(file)) => found.push((id.clone(), Some(file))),
                    Ok(None) if asked => found.push((id.clone(), None)),
                    Ok(None) => {}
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
        let image =
            steamgriddb::download(url).and_then(|bytes| Ok(image::load_from_memory(&bytes)?));
        match image.and_then(|image| save(data_dir, id, image)) {
            Ok(file) => return Ok(Some(file)),
            Err(e) => failed = Some(e),
        }
    }
    failed.map_or(Ok(None), Err)
}

/// Write an image (the largest of an `.ico`) as `<data>\art\<safe id>_icon.png`.
fn save(data_dir: &Path, id: &str, mut icon: image::DynamicImage) -> Result<PathBuf> {
    if icon.width().max(icon.height()) > SIDE {
        icon = icon.resize(SIDE, SIDE, image::imageops::FilterType::Lanczos3);
    }
    let dir = data_dir.join("art");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{}_icon.png", steamgriddb::safe_name(id)));
    icon.to_rgba8().save(&file)?;
    Ok(file)
}

/// The icon of an executable at [`SIDE`] px (Windows scales the nearest size it holds).
fn exe_icon(exe: &Path) -> Result<image::RgbaImage> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, PrivateExtractIconsW};

    let wide: Vec<u16> = exe.as_os_str().encode_wide().collect();
    let mut name = [0u16; 260];
    anyhow::ensure!(wide.len() < name.len(), "path too long");
    name[..wide.len()].copy_from_slice(&wide);
    let mut icon = [HICON::default()];
    let side = SIDE as i32;
    // SAFETY: `name` is NUL-terminated, `icon` has room for the one icon asked for.
    let n = unsafe { PrivateExtractIconsW(&name, 0, side, side, Some(&mut icon), None, 0) };
    anyhow::ensure!(n != 0 && n != u32::MAX && !icon[0].is_invalid(), "no icon");
    let pixels = icon_pixels(icon[0]);
    // SAFETY: the icon came from PrivateExtractIconsW and is not used after this.
    let _ = unsafe { DestroyIcon(icon[0]) };
    pixels
}

/// RGBA pixels of an icon; one without alpha takes it from its mask.
fn icon_pixels(icon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Result<image::RgbaImage> {
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, GetDIBits, GetObjectW, HBITMAP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetIconInfo, ICONINFO};

    /// Top-down 32-bit BGRA rows of a bitmap `w` x `h`.
    fn bits(bitmap: HBITMAP, w: i32, h: i32) -> Result<Vec<u8>> {
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut out = vec![0u8; (w * h * 4) as usize];
        // SAFETY: `out` holds h rows of w 32-bit pixels, as `info` asks for.
        let lines = unsafe {
            let dc = CreateCompatibleDC(None);
            let lines = GetDIBits(
                dc,
                bitmap,
                0,
                h as u32,
                Some(out.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            );
            let _ = DeleteDC(dc);
            lines
        };
        anyhow::ensure!(lines == h, "GetDIBits read {lines} of {h} lines");
        Ok(out)
    }

    let mut info = ICONINFO::default();
    // SAFETY: a valid icon; the two bitmaps it hands out are deleted below.
    unsafe { GetIconInfo(icon, &mut info)? };
    let read = || -> Result<image::RgbaImage> {
        anyhow::ensure!(!info.hbmColor.is_invalid(), "black and white icon");
        let mut bitmap = BITMAP::default();
        // SAFETY: `bitmap` is a BITMAP of the size given.
        let got = unsafe {
            GetObjectW(
                info.hbmColor.into(),
                size_of::<BITMAP>() as i32,
                Some((&raw mut bitmap).cast()),
            )
        };
        anyhow::ensure!(got != 0, "GetObjectW failed");
        let (w, h) = (bitmap.bmWidth, bitmap.bmHeight);
        let mut px = bits(info.hbmColor, w, h)?;
        if px.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            // An old icon: its mask is black where it shows.
            let mask = bits(info.hbmMask, w, h)?;
            for (p, m) in px
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(mask.as_chunks::<4>().0)
            {
                p[3] = if m[0] == 0 { 255 } else { 0 };
            }
        }
        for p in px.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        image::RgbaImage::from_raw(w as u32, h as u32, px)
            .ok_or_else(|| anyhow::anyhow!("bad size"))
    };
    let pixels = read();
    // SAFETY: GetIconInfo made these copies for the caller to delete.
    unsafe {
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ico_is_saved_as_a_small_png() {
        let dir = tempfile::tempdir().unwrap();
        let ico = include_bytes!("../../shell/src-tauri/icons/icon.ico");
        let file = save(
            dir.path(),
            "steam:620",
            image::load_from_memory(ico).unwrap(),
        )
        .unwrap();
        assert!(file.ends_with(r"art\steam_3a620_icon.png"));
        assert_eq!(image::image_dimensions(&file).unwrap(), (SIDE, SIDE));
        assert_eq!(fetch(dir.path(), "epic:x", &[]).unwrap(), None);
    }

    #[test]
    fn an_exe_gives_its_icon() {
        let icon = exe_icon(Path::new(r"C:\Windows\explorer.exe")).unwrap();
        assert_eq!(icon.dimensions(), (SIDE, SIDE));
        assert!(icon.pixels().any(|p| p[3] == 255), "some of it shows");
        assert!(icon.pixels().any(|p| p[3] == 0), "the corners do not");
        // A test binary carries no icon.
        assert!(exe_icon(&std::env::current_exe().unwrap()).is_err());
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
