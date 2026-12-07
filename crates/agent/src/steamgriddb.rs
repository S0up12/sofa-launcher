//! Game art: fills in missing grid / hero / logo of library games from SteamGridDB or the
//! Steam store ([`ArtSource`]) and lists choices for the launcher's art picker (SteamGridDB's,
//! after the Steam store's own). Files are cached under `<data>\art`.
//!
//! Only a game's Steam app id or its title is sent. The API key comes from the DPAPI
//! secret store (`sofa-agent --steamgriddb-key`) on each use and only ever goes into the
//! `Authorization` header: never logged, never in an error.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use sofa_core::ipc::ArtKind;
use sofa_core::secret;
use sofa_core::settings::ArtSource;

use crate::events::{AgentEvent, EventSender};

const API_HOST: &str = "www.steamgriddb.com";
/// The Steam store's image host; its library art sits at a fixed path per app id.
const STEAM_CDN: &str = "shared.akamai.steamstatic.com";
/// Choice id of the Steam store's image (SteamGridDB's ids start at 1).
const STEAM_CHOICE: u64 = 0;
/// Name of the key in the secret store.
pub const SECRET: &str = "steamgriddb";
const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_JSON: u64 = 4 * 1024 * 1024;
const MAX_IMAGE: u64 = 16 * 1024 * 1024;
/// Most choices the picker shows (each is a thumbnail download).
const MAX_CHOICES: usize = 16;

/// One image SteamGridDB offers for a game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: u64,
    pub url: String,
    /// Thumbnail: its URL from [`list`], the downloaded file (`<data>\art\pick\`) after.
    pub thumb: String,
}

/// The stored API key, if any. A broken secret file counts as none (logged).
pub fn key(data_dir: &Path) -> Option<String> {
    secret::load(data_dir, SECRET)
        .inspect_err(|e| tracing::warn!("SteamGridDB key unreadable: {e}"))
        .ok()
        .flatten()
        .filter(|k| !k.is_empty())
}

/// Fetch the missing art of `games` ((id, title, missing kinds)) from `source` on a
/// blocking thread, one [`AgentEvent::ArtFetched`] per game asked (no files: the source has
/// none), then [`AgentEvent::ArtFillDone`]. A failed game is logged and asked again at the
/// next scan. SteamGridDB without a key asks nothing. Must be called inside a tokio runtime.
// ponytail: one game after another and one library save per game; batch if a first run
// over thousands of games is too slow.
pub fn fill(
    data_dir: PathBuf,
    games: Vec<(String, String, Vec<ArtKind>)>,
    source: ArtSource,
    events: EventSender,
) {
    tokio::task::spawn_blocking(move || {
        let key = match source {
            ArtSource::SteamStore => None,
            ArtSource::SteamGridDb => match key(&data_dir) {
                Some(key) => Some(key),
                None => {
                    let _ = events.send(AgentEvent::ArtFillDone);
                    return;
                }
            },
        };
        for (id, title, kinds) in games {
            let mut files = Vec::new();
            let result = (|| -> Result<()> {
                let mut firsts = Vec::new();
                match &key {
                    Some(key) => {
                        let Some((game, _)) = game_id(key, &id, &title, None)? else {
                            return Ok(());
                        };
                        for kind in kinds {
                            if let Some(first) = list(key, game, kind)?.into_iter().next() {
                                firsts.push((kind, first));
                            }
                        }
                    }
                    None => {
                        if let Some(appid) = crate::about::steam_appid(&id, &title)? {
                            firsts.extend(kinds.into_iter().map(|k| (k, steam_choice(&appid, k))));
                        }
                    }
                }
                for (kind, choice) in firsts {
                    match download_art(&data_dir, &id, kind, &choice) {
                        Ok(file) => files.push((kind, file)),
                        // Not every app has every kind (older ones lack a logo).
                        Err(e) if key.is_none() => {
                            tracing::debug!(id, ?kind, "no Steam store art: {e:#}");
                        }
                        Err(e) => return Err(e),
                    }
                }
                Ok(())
            })();
            // ponytail: a game that failed halfway keeps what it got and is not asked again.
            match result {
                Err(e) if files.is_empty() => tracing::warn!(id, ?source, "art: {e:#}"),
                _ => {
                    let _ = events.send(AgentEvent::ArtFetched { game_id: id, files });
                }
            }
        }
        let _ = events.send(AgentEvent::ArtFillDone);
    });
}

/// List the choices for one game and kind (thumbnails downloaded) on a blocking thread and
/// answer with [`AgentEvent::ArtChoices`]. `search`: look the game up under this name
/// instead of its Steam app id or title. Must be called inside a tokio runtime.
pub fn find(
    data_dir: PathBuf,
    game_id: String,
    title: String,
    kind: ArtKind,
    search: Option<String>,
    events: EventSender,
) {
    tokio::task::spawn_blocking(move || {
        // A showcase game is looked up as the store game its id names.
        let lookup = game_id
            .strip_prefix(sofa_core::ipc::SHOWCASE_PREFIX)
            .unwrap_or(&game_id);
        // The Steam store's image alongside SteamGridDB's (no key needed); a typed search
        // is SteamGridDB's only.
        let ((mut choices, game, problem), steam) = std::thread::scope(|s| {
            let steam = s.spawn(|| {
                search
                    .is_none()
                    .then(|| steam_offer(&data_dir, lookup, &title, kind))
                    .flatten()
            });
            let found = match key(&data_dir) {
                None => (vec![], None, Some("No SteamGridDB key set".to_owned())),
                Some(key) => {
                    match choices(&data_dir, &key, lookup, &title, kind, search.as_deref()) {
                        Ok((choices, game)) => (choices, game, None),
                        Err(e) => {
                            tracing::warn!(game_id, "SteamGridDB choices: {e:#}");
                            (vec![], None, Some("SteamGridDB not reachable".to_owned()))
                        }
                    }
                }
            };
            (found, steam.join().ok().flatten())
        });
        if let Some(steam) = steam {
            choices.insert(0, steam);
        }
        let _ = events.send(AgentEvent::ArtChoices {
            game_id,
            kind,
            choices,
            search,
            game,
            problem,
        });
    });
}

/// Download a picked image on a blocking thread; answers with [`AgentEvent::ArtPicked`].
pub fn pick(
    data_dir: PathBuf,
    game_id: String,
    kind: ArtKind,
    choice: Choice,
    events: EventSender,
) {
    tokio::task::spawn_blocking(
        move || match download_art(&data_dir, &game_id, kind, &choice) {
            Ok(file) => {
                let _ = events.send(AgentEvent::ArtPicked {
                    game_id,
                    kind,
                    id: choice.id,
                    file,
                });
            }
            Err(e) => tracing::warn!(game_id, "SteamGridDB download: {e:#}"),
        },
    );
}

fn choices(
    data_dir: &Path,
    key: &str,
    id: &str,
    title: &str,
    kind: ArtKind,
    search: Option<&str>,
) -> Result<(Vec<Choice>, Option<String>)> {
    let Some((game, name)) = game_id(key, id, title, search)? else {
        return Ok((vec![], None));
    };
    // One folder per kind: the picker asks for its kinds at once, on parallel threads.
    let pick_dir = data_dir.join("art").join("pick").join(kind_name(kind));
    // Thumbnails of the previous picker; fine if missing.
    let _ = std::fs::remove_dir_all(&pick_dir);
    std::fs::create_dir_all(&pick_dir)?;
    // All at once (at most MAX_CHOICES): one after another took seconds, a TLS
    // connection each.
    let out = std::thread::scope(|s| {
        let jobs: Vec<_> = list(key, game, kind)?
            .into_iter()
            .map(|mut choice| {
                let pick_dir = &pick_dir;
                s.spawn(move || {
                    let file = pick_dir.join(format!("{}.{}", choice.id, ext(&choice.thumb)));
                    match download(&choice.thumb).and_then(|b| Ok(std::fs::write(&file, b)?)) {
                        Ok(()) => {
                            choice.thumb = file.to_string_lossy().into_owned();
                            Some(choice)
                        }
                        Err(e) => {
                            tracing::debug!(id = choice.id, "thumbnail skipped: {e:#}");
                            None
                        }
                    }
                })
            })
            .collect();
        anyhow::Ok(
            jobs.into_iter()
                .filter_map(|j| j.join().ok().flatten())
                .collect::<Vec<_>>(),
        )
    })?;
    Ok((out, Some(name)))
}

/// The Steam store's library image of `kind` for `appid` (it may not exist: a 404 on
/// download). The thumbnail is the small cover for a grid, else the image itself.
fn steam_choice(appid: &str, kind: ArtKind) -> Choice {
    let url =
        |file: &str| format!("https://{STEAM_CDN}/store_item_assets/steam/apps/{appid}/{file}");
    let (full, thumb) = match kind {
        ArtKind::Grid | ArtKind::Disc => ("library_600x900_2x.jpg", "library_600x900.jpg"),
        ArtKind::Hero => ("library_hero.jpg", "library_hero.jpg"),
        ArtKind::Logo => ("logo.png", "logo.png"),
    };
    Choice {
        id: STEAM_CHOICE,
        url: url(full),
        thumb: url(thumb),
    }
}

/// The Steam store's image for the picker, its thumbnail downloaded; `None` when the game
/// is not on Steam, has no such image, or the store is unreachable.
fn steam_offer(data_dir: &Path, game_id: &str, title: &str, kind: ArtKind) -> Option<Choice> {
    let appid = crate::about::steam_appid(game_id, title)
        .inspect_err(|e| tracing::debug!(game_id, "Steam app lookup: {e:#}"))
        .ok()??;
    let mut choice = steam_choice(&appid, kind);
    let dir = data_dir.join("art").join("pick").join(kind_name(kind));
    // Named per app: the WebView would show a cached thumbnail of another game.
    let file = dir.join(format!("steam_{appid}.{}", ext(&choice.thumb)));
    let saved = std::fs::create_dir_all(&dir)
        .map_err(anyhow::Error::from)
        .and_then(|()| download(&choice.thumb))
        .and_then(|bytes| Ok(std::fs::write(&file, bytes)?));
    if let Err(e) = saved {
        tracing::debug!(game_id, ?kind, "no Steam store art: {e:#}");
        return None;
    }
    choice.thumb = file.to_string_lossy().into_owned();
    Some(choice)
}

/// Where Steam serves an app's icon; `hash` and `ext` as `appinfo.vdf` has them (`icon` is
/// a jpg, `clienticon` an ico).
pub fn steam_icon_url(appid: u32, hash: &str, ext: &str) -> String {
    format!("https://{STEAM_CDN}/community_assets/images/apps/{appid}/{hash}.{ext}")
}

/// SteamGridDB's best square icon for a game; empty when it has none.
pub fn icon_urls(key: &str, id: &str, title: &str) -> Result<Vec<String>> {
    let Some((game, _)) = game_id(key, id, title, None)? else {
        return Ok(vec![]);
    };
    let json = api(
        key,
        &format!("/api/v2/icons/game/{game}?types=static&nsfw=false&humor=false"),
    )?;
    Ok(parse_list(&json)
        .into_iter()
        .take(1)
        .flat_map(|c| [c.url, c.thumb])
        .collect())
}

/// SteamGridDB's game id and name: by Steam app id for Steam games (falling back to the
/// title), otherwise the best title search hit; with `search`, the best hit for that name.
/// `None`: SteamGridDB does not know the game.
fn game_id(
    key: &str,
    id: &str,
    title: &str,
    search: Option<&str>,
) -> Result<Option<(u64, String)>> {
    if search.is_none()
        && let Some(appid) = id.strip_prefix("steam:")
        && appid.bytes().all(|b| b.is_ascii_digit())
        && let Ok(json) = api(key, &format!("/api/v2/games/steam/{appid}"))
        && let Some(game) = json.pointer("/data/id").and_then(|v| v.as_u64())
    {
        let name = json.pointer("/data/name").and_then(|v| v.as_str());
        return Ok(Some((game, name.unwrap_or(title).to_owned())));
    }
    let term = match search {
        Some(search) => search.to_owned(),
        None => game_name(title),
    };
    let json = api(
        key,
        &format!("/api/v2/search/autocomplete/{}", encode(&term)),
    )?;
    Ok(best_hit(&term, &json))
}

/// Words some stores add to a game's name ("Minecraft Launcher", "Minecraft for Windows").
const STORE_WORDS: &[&str] = &["launcher", "windows", "win10", "pc"];

/// `title` without the store's words (and a "for" they leave dangling); the title itself
/// if nothing else is left.
fn game_name(title: &str) -> String {
    let mut kept: Vec<&str> = title
        .split_whitespace()
        .filter(|w| {
            !STORE_WORDS.contains(
                &w.to_lowercase()
                    .trim_matches(|c: char| !c.is_alphanumeric()),
            )
        })
        .collect();
    if kept.last().is_some_and(|w| w.eq_ignore_ascii_case("for")) {
        kept.pop();
    }
    if kept.is_empty() {
        title.to_owned()
    } else {
        kept.join(" ")
    }
}

/// The hit with the same words as `title`, else the longest whose words are all in
/// `title` ("Minecraft" for "Minecraft Bedrock"), else the first one: its id and name.
fn best_hit(title: &str, json: &serde_json::Value) -> Option<(u64, String)> {
    let hits = json["data"].as_array()?;
    let want = words(title);
    let name = |h: &serde_json::Value| words(h["name"].as_str().unwrap_or_default());
    let hit = hits
        .iter()
        .find(|h| name(h) == want)
        .or_else(|| {
            hits.iter()
                .filter(|h| {
                    let n = name(h);
                    !n.is_empty() && n.iter().all(|w| want.contains(w))
                })
                .max_by_key(|h| name(h).len())
        })
        .or(hits.first())?;
    Some((
        hit["id"].as_u64()?,
        hit["name"].as_str().unwrap_or_default().to_owned(),
    ))
}

/// Static, safe-for-work images of `kind` for SteamGridDB game `game`, best first. It has no
/// discs: the square covers (nothing much is cut off), then the portrait ones.
fn list(key: &str, game: u64, kind: ArtKind) -> Result<Vec<Choice>> {
    let (path, extra) = match kind {
        ArtKind::Grid => ("grids", "&dimensions=600x900,342x482,660x930"),
        ArtKind::Hero => ("heroes", ""),
        ArtKind::Logo => ("logos", ""),
        ArtKind::Disc => ("grids", "&dimensions=1024x1024,512x512"),
    };
    let json = api(
        key,
        &format!("/api/v2/{path}/game/{game}?types=static&nsfw=false&humor=false{extra}"),
    )?;
    let mut found = parse_list(&json);
    if kind == ArtKind::Disc && found.len() < MAX_CHOICES {
        found.extend(list(key, game, ArtKind::Grid)?);
        found.truncate(MAX_CHOICES);
    }
    Ok(found)
}

fn parse_list(json: &serde_json::Value) -> Vec<Choice> {
    let Some(items) = json["data"].as_array() else {
        return vec![];
    };
    items
        .iter()
        .filter_map(|i| {
            let url = i["url"].as_str()?;
            Some(Choice {
                id: i["id"].as_u64()?,
                url: url.to_owned(),
                thumb: i["thumb"].as_str().unwrap_or(url).to_owned(),
            })
        })
        .take(MAX_CHOICES)
        .collect()
}

/// Save `choice` as the game's art: `<data>\art\<safe id>_<kind>_<choice id>.<ext>`. The
/// name changes with the choice, so the WebView never shows a cached old image.
fn download_art(data_dir: &Path, game_id: &str, kind: ArtKind, choice: &Choice) -> Result<PathBuf> {
    let dir = data_dir.join("art");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!(
        "{}_{}_{}.{}",
        safe_name(game_id),
        kind_name(kind),
        choice.id,
        ext(&choice.url)
    ));
    std::fs::write(&file, download(&choice.url)?)?;
    if let Err(e) = shrink(&file, kind == ArtKind::Logo) {
        tracing::warn!(?file, "art not scaled down: {e:#}");
    }
    Ok(file)
}

/// Longest side kept (px). Larger art made the WebView stall for a moment each time it
/// showed (one logo was 11972 px wide, ~190 MB decoded); a logo never shows near 2048.
const MAX_SIDE: u32 = 3840;
const MAX_LOGO_SIDE: u32 = 2048;

/// Scale an art file down in place when its long side is over the cap; true if it was.
pub fn shrink(file: &Path, logo: bool) -> Result<bool> {
    let max = if logo { MAX_LOGO_SIDE } else { MAX_SIDE };
    let (w, h) = image::image_dimensions(file)?;
    if w.max(h) <= max {
        return Ok(false);
    }
    let format = image::ImageFormat::from_path(file)?;
    let small = image::open(file)?.resize(max, max, image::imageops::FilterType::Lanczos3);
    // Written next to it, then over it: a failed write leaves the original.
    let tmp = file.with_extension("shrinking");
    small.save_with_format(&tmp, format)?;
    std::fs::rename(&tmp, file)?;
    Ok(true)
}

/// Scale down art saved before [`shrink`] (or added by hand). After the first run this
/// only reads each file's header.
pub fn shrink_all(data_dir: &Path) {
    let Ok(dir) = std::fs::read_dir(data_dir.join("art")) else {
        return;
    };
    for path in dir.flatten().map(|e| e.path()) {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        match shrink(&path, name.contains("_logo_")) {
            Ok(true) => tracing::info!(?path, "art scaled down"),
            Ok(false) => {}
            // Not an image (or one it cannot read): left as it is.
            Err(e) => tracing::debug!(?path, "art size: {e:#}"),
        }
    }
}

fn kind_name(kind: ArtKind) -> &'static str {
    match kind {
        ArtKind::Grid => "grid",
        ArtKind::Hero => "hero",
        ArtKind::Logo => "logo",
        ArtKind::Disc => "disc",
    }
}

/// `id` as a file name: alphanumerics kept, anything else `_` + hex (`steam:620` ->
/// `steam_3a620`), so distinct ids never collide.
pub fn safe_name(id: &str) -> String {
    id.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("_{b:02x}")
            }
        })
        .collect()
}

/// Image extension from a URL (png when unknown).
fn ext(url: &str) -> &'static str {
    let lower = url.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    ["png", "jpg", "jpeg", "webp"]
        .into_iter()
        .find(|e| *e == lower)
        .unwrap_or("png")
}

/// One cheap request with `key`: fails when SteamGridDB refuses it (or is unreachable).
pub fn check_key(key: &str) -> Result<()> {
    api(key, "/api/v2/search/autocomplete/portal").map(drop)
}

fn api(key: &str, path: &str) -> Result<serde_json::Value> {
    let body = https_get(API_HOST, path, Some(key), MAX_JSON)?;
    serde_json::from_slice(&body).context("bad JSON")
}

/// GET an image from SteamGridDB's CDN or the Steam store's. URLs come from the API or
/// [`steam_choice`] and [`steam_icon_url`]; anything that is not plain `https://<host>.steamgriddb.com/<path>` or
/// on [`STEAM_CDN`] is refused.
pub fn download(url: &str) -> Result<Vec<u8>> {
    let Some((host, path)) = cdn_url(url) else {
        bail!("not an art image URL");
    };
    https_get(host, path, None, MAX_IMAGE)
}

fn cdn_url(url: &str) -> Option<(&str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let slash = rest.find('/')?;
    let (host, path) = rest.split_at(slash);
    let host_ok = (host.ends_with(".steamgriddb.com") || host == STEAM_CDN)
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    let path_ok = path.bytes().all(|b| b.is_ascii_graphic());
    (host_ok && path_ok).then_some((host, path))
}

fn https_get(host: &str, path: &str, key: Option<&str>, max: u64) -> Result<Vec<u8>> {
    let tcp = TcpStream::connect((host, 443))?;
    tcp.set_read_timeout(Some(TIMEOUT))?;
    tcp.set_write_timeout(Some(TIMEOUT))?;
    let mut tls = native_tls::TlsConnector::new()?.connect(host, tcp)?;
    let auth = key.map_or(String::new(), |k| format!("Authorization: Bearer {k}\r\n"));
    write!(
        tls,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: sofa-launcher/0.1\r\n\
         {auth}Connection: close\r\n\r\n"
    )?;
    let mut raw = Vec::new();
    tls.take(max).read_to_end(&mut raw)?;
    match sofa_tv::http::parse_response_bytes(&raw) {
        Ok(body) => Ok(body),
        Err(e) => bail!("{host}: {e}"),
    }
}

/// Lowercase alphanumeric words, sorted.
fn words(s: &str) -> Vec<String> {
    let mut w: Vec<String> = s
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    w.sort();
    w
}

/// Percent-encode a path segment.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn oversized_art_is_scaled_down_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let logo = dir.path().join("x_logo_1.png");
        image::RgbaImage::new(4000, 1000).save(&logo).unwrap();
        assert!(shrink(&logo, true).unwrap());
        assert_eq!(image::image_dimensions(&logo).unwrap(), (2048, 512));
        assert!(!shrink(&logo, true).unwrap());
        let hero = dir.path().join("x_hero_1.png");
        image::RgbaImage::new(3840, 1240).save(&hero).unwrap();
        assert!(!shrink(&hero, false).unwrap());
    }

    use super::*;

    #[test]
    fn only_art_cdn_https_urls_are_downloaded() {
        assert_eq!(
            cdn_url("https://cdn2.steamgriddb.com/grid/abc.png"),
            Some(("cdn2.steamgriddb.com", "/grid/abc.png"))
        );
        let steam = steam_choice("620", ArtKind::Grid);
        assert_eq!(
            cdn_url(&steam.url),
            Some((
                STEAM_CDN,
                "/store_item_assets/steam/apps/620/library_600x900_2x.jpg"
            ))
        );
        assert_eq!(cdn_url("https://evil.akamai.steamstatic.com/a.png"), None);
        assert_eq!(cdn_url("http://cdn2.steamgriddb.com/grid/abc.png"), None);
        assert_eq!(cdn_url("https://evil.com/x.steamgriddb.com/a.png"), None);
        assert_eq!(cdn_url("https://steamgriddb.com.evil.com/a.png"), None);
        assert_eq!(
            cdn_url("https://cdn2.steamgriddb.com/a.png\r\nX-Injected: 1"),
            None
        );
        assert_eq!(cdn_url("https://cdn2.steamgriddb.com"), None);
    }

    #[test]
    fn file_names_are_safe_and_distinct() {
        assert_eq!(safe_name("steam:620"), "steam_3a620");
        assert_ne!(safe_name("exe:a_b"), safe_name("exe:a:b"));
        assert_eq!(safe_name(r"..\x"), "_2e_2e_5cx");
        assert_eq!(ext("https://x/a.JPG"), "jpg");
        assert_eq!(ext("https://x/a.webp"), "webp");
        assert_eq!(ext("https://x/a.exe"), "png");
    }

    #[test]
    fn search_prefers_the_same_title() {
        let json = serde_json::json!({"data": [
            {"id": 1, "name": "Portal 2"},
            {"id": 2, "name": "Portal"},
        ]});
        assert_eq!(best_hit("PORTAL", &json), Some((2, "Portal".into())));
        assert_eq!(
            best_hit("Portal: Revolution", &json),
            Some((2, "Portal".into()))
        );
        assert_eq!(
            best_hit("Half-Life", &json),
            Some((1, "Portal 2".into())),
            "first hit"
        );
        assert_eq!(best_hit("x", &serde_json::json!({"data": []})), None);
        // No same name: the one the title contains, before a first hit that only shares words.
        let json = serde_json::json!({"data": [
            {"id": 7, "name": "ModFoundry - Mod Maker for Minecraft"},
            {"id": 8, "name": "Minecraft"},
            {"id": 9, "name": "Minecraft: Story Mode"},
        ]});
        assert_eq!(
            best_hit("Minecraft Bedrock", &json),
            Some((8, "Minecraft".into()))
        );
    }

    /// Asks the real store: `cargo test -p sofa-agent steam_store -- --ignored`.
    #[test]
    #[ignore = "network"]
    fn steam_store_art_downloads() {
        let dir = std::env::temp_dir().join("sofa-steam-art-test");
        let _ = std::fs::remove_dir_all(&dir);
        for kind in [ArtKind::Grid, ArtKind::Hero, ArtKind::Logo] {
            let offer = steam_offer(&dir, "epic:x", "Portal 2", kind).expect("offered");
            assert!(std::path::Path::new(&offer.thumb).is_file());
            assert!(
                download_art(&dir, "epic:x", kind, &offer)
                    .unwrap()
                    .is_file()
            );
        }
        assert!(steam_offer(&dir, "folder:x", "No Such Game Zzqx", ArtKind::Grid).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_words_are_left_out() {
        assert_eq!(game_name("Minecraft Launcher"), "Minecraft");
        assert_eq!(game_name("Minecraft for Windows"), "Minecraft");
        assert_eq!(game_name("Grand Theft Auto V"), "Grand Theft Auto V");
        assert_eq!(game_name("Launcher"), "Launcher");
    }

    #[test]
    fn list_reads_ids_urls_and_thumbs() {
        let json = serde_json::json!({"success": true, "data": [
            {"id": 5, "url": "https://cdn2.steamgriddb.com/grid/a.png",
             "thumb": "https://cdn2.steamgriddb.com/thumb/a.jpg"},
            {"id": 6},
        ]});
        assert_eq!(
            parse_list(&json),
            vec![Choice {
                id: 5,
                url: "https://cdn2.steamgriddb.com/grid/a.png".into(),
                thumb: "https://cdn2.steamgriddb.com/thumb/a.jpg".into(),
            }]
        );
    }

    /// Downloads one game's grid thumbnails with the stored key (prints how long it took).
    #[test]
    #[ignore = "network"]
    fn live_choices() {
        let key = key(&sofa_core::paths::data_dir().unwrap()).expect("no SteamGridDB key");
        let dir = tempfile::tempdir().unwrap();
        let start = std::time::Instant::now();
        let (choices, _) = choices(
            dir.path(),
            &key,
            "steam:620",
            "Portal 2",
            ArtKind::Grid,
            None,
        )
        .unwrap();
        println!("{} thumbnails in {:?}", choices.len(), start.elapsed());
        assert!(choices.len() > 1);
        assert!(choices.iter().all(|c| Path::new(&c.thumb).is_file()));
    }

    /// Asks the real API with the stored key:
    /// `cargo test -p sofa-agent steamgriddb -- --ignored`.
    #[test]
    #[ignore = "network"]
    fn live_lookup() {
        let data = sofa_core::paths::data_dir().unwrap();
        let key = key(&data).expect("no SteamGridDB key stored");
        let (game, name) = game_id(&key, "steam:620", "Portal 2", None)
            .unwrap()
            .unwrap();
        assert_eq!(name, "Portal 2");
        let covers = list(&key, game, ArtKind::Grid).unwrap();
        assert!(!covers.is_empty());
        let discs = list(&key, game, ArtKind::Disc).unwrap();
        assert!(!covers.contains(&discs[0]), "square ones first");
        assert!(game_id(&key, "epic:x", "Hades", None).unwrap().is_some());
        let (_, name) = game_id(&key, "steam:620", "Portal 2", Some("half-life 2"))
            .unwrap()
            .unwrap();
        assert_eq!(name, "Half-Life 2");
        for title in ["Minecraft Launcher", "Minecraft for Windows"] {
            let (_, name) = game_id(&key, "xbox:x", title, None).unwrap().unwrap();
            assert_eq!(name, "Minecraft", "{title}");
        }
    }
}
