//! One-time lookup of a game's controller support on the Steam store, so a game that reads
//! a DualSense itself gets the real controller without the user picking it.
//!
//! Only games never looked up are asked for (new, non-Steam games); the answer is stored in
//! the library (`Game::native_pad`). Only the title (to find the Steam app) and the app id
//! are sent. The answer is the developer's own "DualSense Controller Support" category.
//! ponytail: games not on Steam get `false` (virtual Xbox pad); the user's Square choice
//! overrides it. An own list for those when it matters.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::about::{HOST, steam_appid};
use crate::events::{AgentEvent, EventSender};

const TIMEOUT: Duration = Duration::from_secs(10);
/// Largest answer read; a store page answer is well under this.
const MAX_RESPONSE: u64 = 4 * 1024 * 1024;
/// Steam store categories "DualSense Controller Support" (USB and Bluetooth).
const DUALSENSE: [u64; 2] = [57, 58];

/// Look up `games` ((id, title)) on a blocking thread and send one
/// [`AgentEvent::PadsLookedUp`] with the answers. Games whose lookup failed (offline) are
/// left out, so the next scan asks again. Must be called inside a tokio runtime.
pub fn spawn(games: Vec<(String, String)>, events: EventSender) {
    tokio::task::spawn_blocking(move || {
        let mut found = Vec::new();
        for (id, title) in games {
            match lookup(&id, &title) {
                Ok(native) => found.push((id, native)),
                Err(e) => tracing::warn!(title, "controller lookup failed: {e:#}"),
            }
        }
        let _ = events.send(AgentEvent::PadsLookedUp(found));
    });
}

/// Whether the game supports the DualSense itself. Not on Steam = `false`.
fn lookup(id: &str, title: &str) -> Result<bool> {
    let Some(appid) = steam_appid(id, title)? else {
        return Ok(false);
    };
    let body = https_get(
        HOST,
        &format!("/api/appdetails?appids={appid}&filters=categories"),
    )?;
    Ok(supports_dualsense(
        &appid,
        &serde_json::from_str(&body).context("bad JSON")?,
    ))
}

/// The app's store categories include DualSense support.
fn supports_dualsense(appid: &str, answer: &serde_json::Value) -> bool {
    answer[appid]["data"]["categories"]
        .as_array()
        .is_some_and(|c| {
            c.iter()
                .any(|c| c["id"].as_u64().is_some_and(|id| DUALSENSE.contains(&id)))
        })
}

/// Lowercase alphanumeric words, sorted: "Senua's Saga - Hellblade II" equals
/// "Hellblade II: Senua's Saga".
pub(crate) fn words(s: &str) -> Vec<String> {
    let mut w: Vec<String> = s
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    w.sort();
    w
}

/// Percent-encode a query value.
pub(crate) fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// GET `path` from `host` over HTTPS: the body of a 200 answer.
pub(crate) fn https_get(host: &str, path: &str) -> Result<String> {
    let tcp = TcpStream::connect((host, 443))?;
    tcp.set_read_timeout(Some(TIMEOUT))?;
    tcp.set_write_timeout(Some(TIMEOUT))?;
    let mut tls = native_tls::TlsConnector::new()?.connect(host, tcp)?;
    write!(
        tls,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: sofa-launcher/0.1\r\n\
         Accept: application/json\r\nConnection: close\r\n\r\n"
    )?;
    let mut raw = Vec::new();
    tls.take(MAX_RESPONSE).read_to_end(&mut raw)?;
    match sofa_tv::http::parse_response(&raw) {
        Ok(body) => Ok(body),
        Err(e) => bail!("{e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dualsense_from_the_store_categories() {
        let cats = |ids: &[u64]| {
            json!({"1": {"success": true, "data": {"categories":
                ids.iter().map(|id| json!({"id": id, "description": "x"})).collect::<Vec<_>>()
            }}})
        };
        assert!(supports_dualsense("1", &cats(&[28, 55, 57])));
        assert!(supports_dualsense("1", &cats(&[58])), "Bluetooth only");
        assert!(
            !supports_dualsense("1", &cats(&[28, 55])),
            "DualShock 4 only"
        );
        assert!(!supports_dualsense("1", &json!({"1": {"success": false}})));
        assert!(!supports_dualsense("2", &cats(&[57])), "other app");
    }

    #[test]
    fn query_values_are_encoded() {
        assert_eq!(encode("Senua's Saga: II"), "Senua%27s%20Saga%3A%20II");
    }

    /// Asks the real store: `cargo test -p sofa-agent padinfo -- --ignored`.
    #[test]
    #[ignore = "network"]
    fn live_lookup() {
        assert!(lookup("epic:x", "FINAL FANTASY VII REBIRTH").unwrap());
        assert!(!lookup("rockstar:x", "Grand Theft Auto V Legacy").unwrap());
        assert!(!lookup("folder:x", "No Such Game Zzqx").unwrap());
    }
}
