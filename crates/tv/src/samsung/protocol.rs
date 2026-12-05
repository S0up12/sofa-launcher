//! Wire format of the Samsung Tizen (2016+) remote-control websocket.
//!
//! Sources: xchwarze/samsung-tv-ws-api (`samsungtvws`: `connection.py`,
//! `remote.py`, `event.py`, `helper.py`) and Home Assistant's `samsungtv`
//! integration (`const.py`, `bridge.py`).
//!
//! * Endpoint: `/api/v2/channels/samsung.remote.control?name=<base64(app name)>`.
//!   * Port 8002 is `wss://` with a self-signed certificate. When the TV
//!     supports token auth (`device.TokenAuthSupport == "true"`, 2018+ and some
//!     later 2017 firmware) the first connection shows an Allow/Deny prompt and
//!     `ms.channel.connect` carries `data.token`; later connects append
//!     `&token=<token>` to skip the prompt. `samsungtvws` only sends the token
//!     on the SSL port.
//!   * Port 8001 is plain `ws://`. 2016–2017 (K/M series) sets usually work
//!     here, showing the prompt once per app name and never issuing a token.
//!     Newer firmware may refuse remote control on 8001 entirely.
//!   * Home Assistant tries 8002 first, then 8001 (`WEBSOCKET_PORTS`).
//! * After the handshake the TV sends events until `ms.channel.connect`
//!   (success) or `ms.channel.unauthorized` (denied); `ed.edenTV.update`,
//!   `ms.voiceApp.hide` and `ms.remote.touchEnable/Disable` may come first and
//!   are ignored. `ms.channel.timeOut` is sent when nobody answers the prompt
//!   (seen in the wild, not in `samsungtvws`' constants: uncertain).
//! * Keys: `{"method":"ms.remote.control","params":{"Cmd":"Click",
//!   "DataOfCmd":"KEY_POWER","Option":"false","TypeOfRemote":"SendRemoteKey"}}`.
//!   `KEY_POWER` *toggles* power, so callers must know the current state.

use base64::Engine;
use serde_json::{Value, json};

/// Plain websocket port (2016–2017 K/M series; also REST `/api/v2/`).
pub const WS_PORT: u16 = 8001;
/// TLS websocket port (2018+, token auth).
pub const WSS_PORT: u16 = 8002;
/// Channel name of the remote control.
pub const REMOTE_CHANNEL: &str = "samsung.remote.control";

/// Event names the TV sends.
pub mod event {
    /// Connection accepted; may carry `data.token`.
    pub const CONNECT: &str = "ms.channel.connect";
    /// The user pressed Deny, or the app name is blocked.
    pub const UNAUTHORIZED: &str = "ms.channel.unauthorized";
    /// Nobody answered the Allow prompt (uncertain, see module docs).
    pub const TIMEOUT: &str = "ms.channel.timeOut";
    /// Generic error.
    pub const ERROR: &str = "ms.error";
}

/// Builds the remote-control websocket URL.
///
/// The token is only appended for `wss` (like `samsungtvws`); the base64 name
/// is percent-encoded because it may contain `+`, `/` and `=`.
pub fn remote_url(
    host: &str,
    port: u16,
    secure: bool,
    app_name: &str,
    token: Option<&str>,
) -> String {
    let scheme = if secure { "wss" } else { "ws" };
    let name = base64::engine::general_purpose::STANDARD.encode(app_name);
    let mut url = format!(
        "{scheme}://{host}:{port}/api/v2/channels/{REMOTE_CHANNEL}?name={}",
        percent_encode(&name)
    );
    if secure && let Some(token) = token.filter(|t| !t.is_empty()) {
        url.push_str("&token=");
        url.push_str(&percent_encode(token));
    }
    url
}

/// JSON text for one remote key click, e.g. `KEY_POWER`.
pub fn key_message(key: &str) -> String {
    json!({
        "method": "ms.remote.control",
        "params": {
            "Cmd": "Click",
            "DataOfCmd": key,
            "Option": "false",
            "TypeOfRemote": "SendRemoteKey",
        }
    })
    .to_string()
}

/// A decoded event from the TV.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// The `event` field (empty when missing).
    pub name: String,
    /// `data.token`, when present (number tokens are stringified).
    pub token: Option<String>,
}

/// Parses one text frame from the TV. Returns `None` for non-JSON frames.
pub fn parse_event(text: &str) -> Option<Event> {
    let value: Value = serde_json::from_str(text).ok()?;
    let name = value
        .get("event")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let token = match value.get("data").and_then(|d| d.get("token")) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    };
    Some(Event { name, token })
}

/// Percent-encodes everything outside RFC 3986 "unreserved".
fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wss_url_has_base64_name_and_token() {
        let url = remote_url("192.168.1.50", WSS_PORT, true, "sofa", Some("12345678"));
        assert_eq!(
            url,
            "wss://192.168.1.50:8002/api/v2/channels/samsung.remote.control?name=c29mYQ%3D%3D&token=12345678"
        );
    }

    #[test]
    fn ws_url_never_has_token() {
        let url = remote_url("192.168.1.50", WS_PORT, false, "sofa", Some("12345678"));
        assert_eq!(
            url,
            "ws://192.168.1.50:8001/api/v2/channels/samsung.remote.control?name=c29mYQ%3D%3D"
        );
    }

    #[test]
    fn wss_url_without_token() {
        let url = remote_url("10.0.0.2", WSS_PORT, true, "sofa", None);
        assert!(url.ends_with("?name=c29mYQ%3D%3D"));
        let url = remote_url("10.0.0.2", WSS_PORT, true, "sofa", Some(""));
        assert!(!url.contains("token"));
    }

    #[test]
    fn key_json_shape() {
        let v: Value = serde_json::from_str(&key_message("KEY_POWER")).unwrap();
        assert_eq!(
            v,
            json!({
                "method": "ms.remote.control",
                "params": {
                    "Cmd": "Click",
                    "DataOfCmd": "KEY_POWER",
                    "Option": "false",
                    "TypeOfRemote": "SendRemoteKey"
                }
            })
        );
    }

    #[test]
    fn token_from_connect_event() {
        // Shape as sent by a 2018+ TV on port 8002 after the user pressed Allow.
        let sample = r#"{"data":{"clients":[{"attributes":{"name":"c29mYQ=="},
            "connectTime":1700000000000,"deviceName":"c29mYQ==","id":"abc","isHost":false}],
            "id":"abc","token":"18512937"},"event":"ms.channel.connect"}"#;
        let ev = parse_event(sample).unwrap();
        assert_eq!(ev.name, event::CONNECT);
        assert_eq!(ev.token.as_deref(), Some("18512937"));
    }

    #[test]
    fn connect_event_without_token() {
        // 2016–2017 sets on port 8001 omit the token.
        let ev = parse_event(r#"{"data":{"clients":[],"id":"x"},"event":"ms.channel.connect"}"#)
            .unwrap();
        assert_eq!(ev.token, None);
        let ev = parse_event(r#"{"data":{"token":12345},"event":"ms.channel.connect"}"#).unwrap();
        assert_eq!(ev.token.as_deref(), Some("12345"));
    }

    #[test]
    fn unauthorized_and_garbage() {
        let ev = parse_event(r#"{"event":"ms.channel.unauthorized"}"#).unwrap();
        assert_eq!(ev.name, event::UNAUTHORIZED);
        assert_eq!(parse_event("not json"), None);
    }
}
