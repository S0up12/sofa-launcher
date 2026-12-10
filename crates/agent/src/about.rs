//! One-time lookup of what a game is about (summary, developer, release date, genres) on
//! the Steam store, for the details view. Steam games by app id, other stores by an exact
//! title match in the store search. Only the app id or the title is sent. A game Steam
//! knows nothing about is asked of its own store by its own id: Epic's catalog cache on
//! this PC, GOG's and Microsoft's product pages.
//!
//! ponytail: the store allows ~200 requests per 5 minutes; past that a lookup fails and the
//! game is asked for again after the next scan.

use anyhow::{Context, Result};
use sofa_core::library::About;

use crate::events::{AgentEvent, EventSender};
use crate::padinfo::{encode, https_get, words};

pub(crate) const HOST: &str = "store.steampowered.com";
/// Longest summary kept (the store's own are about 300 characters).
const SUMMARY_MAX: usize = 600;

/// Look up `games` ((id, title)) on a blocking thread and send one
/// [`AgentEvent::AboutLookedUp`]. Failed lookups (offline) are left out, so the next scan
/// asks again. Must be called inside a tokio runtime.
pub fn spawn(games: Vec<(String, String)>, events: EventSender) {
    tokio::task::spawn_blocking(move || {
        let mut found = Vec::new();
        for (id, title) in games {
            match lookup(&id, &title) {
                Ok(about) => found.push((id, about)),
                Err(e) => tracing::warn!(title, "store lookup failed: {e:#}"),
            }
        }
        let _ = events.send(AgentEvent::AboutLookedUp(found));
    });
}

/// Nothing found is an empty [`About`], not an error.
fn lookup(id: &str, title: &str) -> Result<About> {
    let steam = match steam_appid(id, title)? {
        Some(appid) => {
            let body = https_get(HOST, &format!("/api/appdetails?appids={appid}&l=english"))?;
            about(&appid, &serde_json::from_str(&body).context("bad JSON")?)
        }
        None => About::default(),
    };
    if !steam.summary.is_empty() {
        return Ok(steam);
    }
    Ok(own_store(id)?.unwrap_or(steam))
}

/// The game's own store, by its own id. `None`: a store without one (folders, Rockstar,
/// Battle.net) or nothing there.
fn own_store(id: &str) -> Result<Option<About>> {
    if let Some(app) = id.strip_prefix("epic:") {
        let bytes =
            sofa_core::library::epic::default_catalog_cache().and_then(|p| std::fs::read(p).ok());
        return Ok(bytes.and_then(|b| sofa_core::library::epic::catalog_about(&b, app)));
    }
    if let Some(product) = id.strip_prefix("gog:") {
        let path = format!(
            "/products/{}?expand=description,screenshots&locale=en-US",
            encode(product)
        );
        let body = https_get("api.gog.com", &path)?;
        return Ok(gog(&serde_json::from_str(&body).context("bad JSON")?));
    }
    if let Some(family) = id.strip_prefix("xbox:") {
        let path = format!(
            "/v7.0/products/lookup?alternateId=PackageFamilyName&value={}&market=US&languages=en-US&fieldsTemplate=details",
            encode(family)
        );
        let body = https_get("displaycatalog.mp.microsoft.com", &path)?;
        return Ok(xbox(&serde_json::from_str(&body).context("bad JSON")?));
    }
    Ok(None)
}

/// GOG's product page (`api.gog.com/products/<id>`).
fn gog(d: &serde_json::Value) -> Option<About> {
    let text = |key: &str| plain(d["description"][key].as_str().unwrap_or(""));
    let summary = Some(text("lead"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| text("full"));
    (!summary.is_empty()).then(|| About {
        summary: cut(summary),
        released: d["release_date"].as_str().unwrap_or("").to_owned(),
        screenshots: d["screenshots"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s["formatter_template_url"].as_str())
            .map(|t| t.replace("{formatter}", "ggvgl_2x"))
            .take(SCREENSHOTS_MAX)
            .collect(),
        ..About::default()
    })
}

/// Microsoft's store catalog, looked up by the app's package family name.
fn xbox(d: &serde_json::Value) -> Option<About> {
    let product = &d["Products"][0];
    let p = &product["LocalizedProperties"][0];
    let text = |key: &str| plain(p[key].as_str().unwrap_or(""));
    let summary = Some(text("ShortDescription"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| text("ProductDescription"));
    (!summary.is_empty()).then(|| About {
        summary: cut(summary),
        developer: p["DeveloperName"].as_str().unwrap_or("").to_owned(),
        released: product["MarketProperties"][0]["OriginalReleaseDate"]
            .as_str()
            .unwrap_or("")
            .to_owned(),
        genres: product["Properties"]["Categories"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|g| g.as_str().map(str::to_owned))
            .collect(),
        screenshots: p["Images"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|i| i["ImagePurpose"] == "Screenshot")
            .filter_map(|i| i["Uri"].as_str())
            .map(|u| format!("https:{u}"))
            .take(SCREENSHOTS_MAX)
            .collect(),
        ..About::default()
    })
}

/// At most [`SUMMARY_MAX`] characters, cut with an ellipsis.
fn cut(summary: String) -> String {
    match summary.char_indices().nth(SUMMARY_MAX) {
        Some((at, _)) => format!("{}…", summary[..at].trim_end()),
        None => summary,
    }
}

/// The game's Steam app id: its own for a Steam game, else the store search hit with the
/// same title. `None` = not on Steam (or not found).
pub(crate) fn steam_appid(id: &str, title: &str) -> Result<Option<String>> {
    if let Some(appid) = id.strip_prefix("steam:") {
        return Ok(Some(appid.to_owned()));
    }
    // Words only: the store finds nothing for "Senua's Saga - Hellblade II".
    let term: String = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let path = format!("/api/storesearch/?term={}&l=english&cc=US", encode(&term));
    let body = https_get(HOST, &path)?;
    Ok(search_hit(
        title,
        &serde_json::from_str(&body).context("bad JSON")?,
    ))
}

/// Words a store adds after the title for an edition ("Grand Theft Auto V Legacy").
const EDITION: &[&str] = &[
    "legacy",
    "enhanced",
    "edition",
    "definitive",
    "remastered",
    "complete",
    "goty",
    "deluxe",
    "ultimate",
    "standard",
];

/// The app id of the search hit with the same words as `title`; failing that, one that only
/// adds edition words at the end.
fn search_hit(title: &str, answer: &serde_json::Value) -> Option<String> {
    let want = words(title);
    let apps: Vec<(&str, u64)> = answer["items"]
        .as_array()?
        .iter()
        .filter(|i| i["type"] == "app")
        .filter_map(|i| Some((i["name"].as_str()?, i["id"].as_u64()?)))
        .collect();
    let exact = apps.iter().find(|(name, _)| words(name) == want);
    let edition = || {
        apps.iter().find(|(name, _)| {
            let mut w: Vec<String> = name
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_lowercase)
                .collect();
            while w.last().is_some_and(|l| EDITION.contains(&l.as_str())) {
                w.pop();
            }
            words(&w.join(" ")) == want
        })
    };
    exact.or_else(edition).map(|(_, id)| id.to_string())
}

/// Most screenshots kept per game.
const SCREENSHOTS_MAX: usize = 12;

fn about(appid: &str, answer: &serde_json::Value) -> About {
    let Some(d) = answer
        .get(appid)
        .filter(|a| a["success"] == true)
        .map(|a| &a["data"])
    else {
        return About::default();
    };
    let strings = |v: &serde_json::Value, key: Option<&str>| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| key.map_or(x, |k| &x[k]).as_str().map(str::to_owned))
            .collect()
    };
    let summary = plain(d["short_description"].as_str().unwrap_or(""));
    About {
        summary: cut(summary),
        developer: strings(&d["developers"], None).join(", "),
        released: d["release_date"]["date"].as_str().unwrap_or("").to_owned(),
        genres: strings(&d["genres"], Some("description")),
        trailer: trailer(&d["movies"]),
        screenshots: strings(&d["screenshots"], Some("path_full"))
            .into_iter()
            .take(SCREENSHOTS_MAX)
            .collect(),
    }
}

/// The H.264 stream of the store's highlighted trailer (else its first).
fn trailer(movies: &serde_json::Value) -> String {
    let movies = movies.as_array().map(Vec::as_slice).unwrap_or_default();
    movies
        .iter()
        .find(|m| m["highlight"] == true)
        .or(movies.first())
        .and_then(|m| m["dash_h264"].as_str())
        .unwrap_or("")
        .to_owned()
}

/// Store text as plain text: tags dropped, the usual entities decoded, spaces collapsed.
fn plain(html: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                text.push(' ');
            }
            _ if !in_tag => text.push(c),
            _ => {}
        }
    }
    let text = [
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&nbsp;", " "),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(text, |t, (from, to)| t.replace(from, to));
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn own_stores_fill_in_for_steam() {
        let page = json!({
            "release_date": "2011-05-09T23:00:00+0200",
            "description": {"lead": "", "full": "<p>The Witcher &amp; more.</p>"},
            "screenshots": [{"formatter_template_url": "https://images-2.gog-statics.com/a_{formatter}.png"}],
        });
        let about = gog(&page).unwrap();
        assert_eq!(about.summary, "The Witcher & more.");
        assert_eq!(
            about.screenshots,
            ["https://images-2.gog-statics.com/a_ggvgl_2x.png"]
        );
        assert!(gog(&json!({"description": {}})).is_none());

        let catalog = json!({"Products": [{
            "LocalizedProperties": [{"ShortDescription": "Blocks.", "DeveloperName": "Mojang",
                "Images": [{"ImagePurpose": "Logo", "Uri": "//x/logo"},
                           {"ImagePurpose": "Screenshot", "Uri": "//store-images.s-microsoft.com/image/s1"}]}],
            "MarketProperties": [{"OriginalReleaseDate": "2021-11-02T16:00:00Z"}],
            "Properties": {"Categories": ["Action & adventure"]},
        }]});
        let about = xbox(&catalog).unwrap();
        assert_eq!(
            (about.summary.as_str(), about.developer.as_str()),
            ("Blocks.", "Mojang")
        );
        assert_eq!(
            about.screenshots,
            ["https://store-images.s-microsoft.com/image/s1"]
        );
        assert_eq!(about.genres, ["Action & adventure"]);
        assert!(xbox(&json!({"Products": []})).is_none());
    }

    #[test]
    fn search_takes_only_the_same_game() {
        let answer = json!({"items": [
            {"type": "app", "name": "Hidden Folks 2", "id": 2},
            {"type": "app", "name": "Hidden Folks™", "id": 1},
        ]});
        assert_eq!(search_hit("Hidden Folks", &answer).as_deref(), Some("1"));
        assert_eq!(search_hit("Hidden", &answer), None);
        let gta = json!({"items": [
            {"type": "app", "name": "Grand Theft Auto V Enhanced", "id": 3},
            {"type": "app", "name": "Grand Theft Auto V Legacy", "id": 4},
        ]});
        assert_eq!(search_hit("Grand Theft Auto V", &gta).as_deref(), Some("3"));
        assert_eq!(search_hit("Grand Theft Auto", &gta), None);
        assert_eq!(search_hit("x", &json!({"total": 0})), None);
    }

    #[test]
    fn details_become_about() {
        let answer = json!({"435400": {"success": true, "data": {
            "short_description": "Find <b>hidden</b> folks &amp; poke crocodiles!",
            "developers": ["Adriaan de Jongh", "Sylvain Tegroeg"],
            "release_date": {"date": "15 Feb, 2017"},
            "genres": [{"description": "Adventure"}, {"description": "Casual"}],
            "movies": [
                {"dash_h264": "https://v/teaser.mpd", "highlight": false},
                {"dash_h264": "https://v/main.mpd", "highlight": true},
            ],
            "screenshots": [
                {"id": 0, "path_thumbnail": "https://s/0.600x338.jpg", "path_full": "https://s/0.1920x1080.jpg"},
                {"id": 1, "path_full": "https://s/1.1920x1080.jpg"},
            ],
        }}});
        let a = about("435400", &answer);
        assert_eq!(a.summary, "Find hidden folks & poke crocodiles!");
        assert_eq!(a.developer, "Adriaan de Jongh, Sylvain Tegroeg");
        assert_eq!(a.released, "15 Feb, 2017");
        assert_eq!(a.genres, ["Adventure", "Casual"]);
        assert_eq!(a.trailer, "https://v/main.mpd");
        assert_eq!(
            a.screenshots,
            ["https://s/0.1920x1080.jpg", "https://s/1.1920x1080.jpg"]
        );
        assert_eq!(
            about("1", &json!({"1": {"success": false}})),
            About::default()
        );
    }

    #[test]
    fn long_summaries_are_cut() {
        let long = "word ".repeat(200);
        let answer = json!({"1": {"success": true, "data": {"short_description": long}}});
        let s = about("1", &answer).summary;
        assert!(s.ends_with('…') && s.chars().count() <= SUMMARY_MAX + 1);
    }

    /// Asks the real store: `cargo test -p sofa-agent about -- --ignored`.
    #[test]
    #[ignore = "network"]
    fn live_lookup() {
        assert!(
            lookup("epic:x", "Hidden Folks")
                .unwrap()
                .summary
                .contains("hidden folks")
        );
        let folks = lookup("steam:435400", "").unwrap();
        assert!(!folks.genres.is_empty());
        assert!(folks.trailer.ends_with(".mpd") || folks.trailer.contains(".mpd?"));
        assert!(folks.screenshots.iter().all(|s| s.starts_with("https://")));
        assert!(!folks.screenshots.is_empty());
        println!("{:?}", folks.screenshots);
        let hellblade = lookup("folder:x", "Senua's Saga - Hellblade II").unwrap();
        assert!(!hellblade.summary.is_empty());
    }
}
