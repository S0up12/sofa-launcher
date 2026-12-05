//! Service <-> `tv-on` child protocol. Pure data handling, no network, no Win32.
//!
//! - Request: the service writes one JSON object (at most [`MAX_REQUEST_BYTES`]) to the
//!   child's stdin pipe and closes it: `{"v":1,"parent_pid":..,"brand":..,"ip":..,"mac":..,
//!   "token":..}`. Never on the command line (other processes can read command lines).
//! - Result: the child prints one line to stdout (stderr goes to the same pipe) and exits with
//!   one of the [`exit`] codes. The service keeps at most [`MAX_OUTPUT_BYTES`] of it and logs
//!   it only after [`sanitise_output`] (printable ASCII, bounded, token redacted).

use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Map, Value, json};
use sofa_core::settings::{TvBrand, TvSettings};

use crate::tv_config;

/// Protocol version in the request.
const VERSION: u64 = 1;
/// Upper bound for the request (a real one is ~200 bytes). Smaller than the stdin pipe
/// buffer, so the service's write never blocks.
pub const MAX_REQUEST_BYTES: usize = 4096;
/// The service keeps at most this much of the child's output.
pub const MAX_OUTPUT_BYTES: usize = 4096;
/// Lines of child output copied into the service log.
pub const MAX_LINES: usize = 3;
/// Characters per copied line.
pub const MAX_LINE_CHARS: usize = 200;

/// The child's own bound for one power-on (WOL + waiting for the TV to report On).
pub const CHILD_ON_LIMIT: Duration = Duration::from_secs(25);
/// The service terminates the child's job after this long, whatever the child does.
pub const CHILD_KILL_AFTER: Duration = Duration::from_secs(30);
const _: () = assert!(CHILD_ON_LIMIT.as_secs() < CHILD_KILL_AFTER.as_secs());

/// Exit codes of `sofa-logon tv-on`.
pub mod exit {
    /// The TV was switched on.
    pub const DONE: u8 = 0;
    /// The TV client reported an error.
    pub const FAILED: u8 = 1;
    /// Not started by the service (not SYSTEM, stdin not a pipe, wrong parent).
    pub const REFUSED: u8 = 2;
    /// The request was unreadable or invalid.
    pub const BAD_REQUEST: u8 = 3;
    /// [`super::CHILD_ON_LIMIT`] elapsed.
    pub const GAVE_UP: u8 = 4;
    /// The TV was already on.
    pub const ALREADY_ON: u8 = 5;
    /// Exit code the service gives `TerminateJobObject`.
    pub const KILLED: u32 = 0x5EFA;
    /// Rust's exit code after a panic.
    pub const PANICKED: u32 = 101;
}

/// What the child needs: who must be its parent, and the TV.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub parent_pid: u32,
    pub cfg: TvSettings,
}

/// Serialise the minimal config (brand, ip, mac, token) for the child.
pub fn encode(cfg: &TvSettings, parent_pid: u32) -> Result<Vec<u8>> {
    let v = json!({
        "v": VERSION,
        "parent_pid": parent_pid,
        "brand": cfg.brand,
        "ip": cfg.ip,
        "mac": cfg.mac,
        "token": cfg.token,
    });
    let bytes = serde_json::to_vec(&v)?;
    ensure!(
        bytes.len() <= MAX_REQUEST_BYTES,
        "TV request too large ({} bytes)",
        bytes.len()
    );
    Ok(bytes)
}

/// Parse and validate a request (strict: exact key set, version, valid IP/MAC).
pub fn decode(bytes: &[u8]) -> Result<Request> {
    ensure!(bytes.len() <= MAX_REQUEST_BYTES, "request too large");
    let v: Value = serde_json::from_slice(bytes).context("request is not JSON")?;
    let Value::Object(mut m) = v else {
        bail!("request is not an object");
    };
    let version = take(&mut m, "v")?.as_u64();
    ensure!(version == Some(VERSION), "unsupported request version");
    let parent_pid = take(&mut m, "parent_pid")?
        .as_u64()
        .and_then(|p| u32::try_from(p).ok())
        .context("parent_pid is not a u32")?;
    let brand: TvBrand = serde_json::from_value(take(&mut m, "brand")?).context("brand")?;
    let ip = string(take(&mut m, "ip")?).context("ip")?;
    let mac = string(take(&mut m, "mac")?).context("mac")?;
    let token = match take(&mut m, "token")? {
        Value::Null => None,
        t => Some(string(t).context("token")?),
    };
    if let Some(k) = m.keys().next() {
        bail!("unexpected key {k:?}");
    }
    let cfg = TvSettings {
        brand,
        ip,
        mac,
        token,
        // Not used by the child (it only switches on).
        off_on_sleep: false,
        on_on_wake: true,
    };
    tv_config::validate(&cfg)?;
    Ok(Request { parent_pid, cfg })
}

fn take(m: &mut Map<String, Value>, key: &str) -> Result<Value> {
    m.remove(key).with_context(|| format!("missing {key}"))
}

fn string(v: Value) -> Result<String> {
    match v {
        Value::String(s) => Ok(s),
        _ => bail!("not a string"),
    }
}

/// Human-readable meaning of the child's exit code (as seen by the service).
pub fn describe_exit(code: u32) -> &'static str {
    match code {
        c if c == u32::from(exit::DONE) => "done",
        c if c == u32::from(exit::ALREADY_ON) => "already on",
        c if c == u32::from(exit::FAILED) => "failed",
        c if c == u32::from(exit::GAVE_UP) => "gave up (TV did not report on in time)",
        c if c == u32::from(exit::REFUSED) => "child refused to run",
        c if c == u32::from(exit::BAD_REQUEST) => "child rejected the request",
        exit::KILLED => "killed by the service",
        exit::PANICKED => "child panicked",
        _ => "child ended unexpectedly",
    }
}

/// Redact `secret` (if non-empty) from `s`.
fn redact(s: &str, secret: Option<&str>) -> String {
    match secret {
        Some(t) if !t.is_empty() => s.replace(t, "<token>"),
        _ => s.to_owned(),
    }
}

/// One line made safe for the log: token redacted, printable ASCII only (others become `?`),
/// at most [`MAX_LINE_CHARS`] characters.
pub fn sanitise_line(line: &str, secret: Option<&str>) -> String {
    let cleaned: String = redact(line, secret)
        .chars()
        .map(|c| match c {
            '\t' => ' ',
            ' '..='~' => c,
            _ => '?',
        })
        .collect();
    // Redact again after normalisation (defence in depth).
    let cleaned = redact(cleaned.trim(), secret);
    if cleaned.chars().count() > MAX_LINE_CHARS {
        let mut cut: String = cleaned.chars().take(MAX_LINE_CHARS).collect();
        cut.push_str("...");
        cut
    } else {
        cleaned
    }
}

/// The child's raw output as at most [`MAX_LINES`] sanitised, non-empty lines (plus a note if
/// more were dropped).
pub fn sanitise_output(raw: &[u8], secret: Option<&str>) -> Vec<String> {
    let text = String::from_utf8_lossy(&raw[..raw.len().min(MAX_OUTPUT_BYTES)]);
    let lines: Vec<String> = text
        .split(['\n', '\r'])
        .map(|l| sanitise_line(l, secret))
        .filter(|l| !l.is_empty())
        .collect();
    let extra = lines.len().saturating_sub(MAX_LINES);
    let mut out: Vec<String> = lines.into_iter().take(MAX_LINES).collect();
    if extra > 0 {
        out.push(format!("({extra} more lines dropped)"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(token: Option<&str>) -> TvSettings {
        tv_config::new_settings(
            "192.168.1.50",
            "aa-bb-cc-dd-ee-ff",
            TvBrand::SamsungTizen,
            token.map(String::from),
        )
        .unwrap()
    }

    #[test]
    fn request_round_trips_minimal_fields() {
        let c = cfg(Some("12345678"));
        let bytes = encode(&c, 4242).unwrap();
        let text = std::str::from_utf8(&bytes).unwrap();
        assert!(!text.contains("on_on_wake") && !text.contains("off_on_sleep"));
        assert!(!text.contains('\n'), "one line");
        let r = decode(&bytes).unwrap();
        assert_eq!(r.parent_pid, 4242);
        assert_eq!(r.cfg.brand, c.brand);
        assert_eq!(r.cfg.ip, c.ip);
        assert_eq!(r.cfg.mac, c.mac);
        assert_eq!(r.cfg.token.as_deref(), Some("12345678"));

        let lg = TvSettings {
            brand: TvBrand::LgWebos,
            ..cfg(None)
        };
        let r = decode(&encode(&lg, 1).unwrap()).unwrap();
        assert_eq!(r.cfg.brand, TvBrand::LgWebos);
        assert_eq!(r.cfg.token, None);
    }

    #[test]
    fn decode_is_strict() {
        let ok = br#"{"v":1,"parent_pid":7,"brand":"samsung_tizen","ip":"10.0.0.2","mac":"AA:BB:CC:DD:EE:FF","token":null}"#;
        assert!(decode(ok).is_ok());
        let bad: &[&[u8]] = &[
            b"",
            b"[]",
            b"not json",
            br#"{"v":2,"parent_pid":7,"brand":"samsung_tizen","ip":"10.0.0.2","mac":"AA:BB:CC:DD:EE:FF","token":null}"#,
            br#"{"v":1,"parent_pid":-1,"brand":"samsung_tizen","ip":"10.0.0.2","mac":"AA:BB:CC:DD:EE:FF","token":null}"#,
            br#"{"v":1,"parent_pid":4294967296,"brand":"samsung_tizen","ip":"10.0.0.2","mac":"AA:BB:CC:DD:EE:FF","token":null}"#,
            br#"{"v":1,"parent_pid":7,"brand":"sony","ip":"10.0.0.2","mac":"AA:BB:CC:DD:EE:FF","token":null}"#,
            br#"{"v":1,"parent_pid":7,"brand":"samsung_tizen","ip":"tv.local","mac":"AA:BB:CC:DD:EE:FF","token":null}"#,
            br#"{"v":1,"parent_pid":7,"brand":"samsung_tizen","ip":"10.0.0.2","mac":"AA:BB","token":null}"#,
            br#"{"v":1,"parent_pid":7,"brand":"samsung_tizen","ip":"10.0.0.2","mac":"AA:BB:CC:DD:EE:FF","token":5}"#,
            br#"{"v":1,"parent_pid":7,"brand":"samsung_tizen","ip":"10.0.0.2","mac":"AA:BB:CC:DD:EE:FF"}"#,
            br#"{"v":1,"parent_pid":7,"brand":"samsung_tizen","ip":"10.0.0.2","mac":"AA:BB:CC:DD:EE:FF","token":null,"x":1}"#,
        ];
        for b in bad {
            assert!(decode(b).is_err(), "{}", String::from_utf8_lossy(b));
        }
        let mut huge = ok.to_vec();
        huge.resize(MAX_REQUEST_BYTES + 1, b' ');
        assert!(decode(&huge).is_err(), "size cap");
    }

    #[test]
    fn oversized_token_is_not_encoded() {
        let mut c = cfg(None);
        c.token = Some("t".repeat(MAX_REQUEST_BYTES));
        assert!(encode(&c, 1).is_err());
    }

    #[test]
    fn output_is_sanitised() {
        let raw = "failed: ws://10.0.0.2:8002/api?token=SECRET1 \x1b[31mboom\x07\r\nsecond\tline\n\n\u{e9}third\nfourth\n";
        let lines = sanitise_output(raw.as_bytes(), Some("SECRET1"));
        assert_eq!(
            lines,
            vec![
                "failed: ws://10.0.0.2:8002/api?token=<token> ?[31mboom?".to_string(),
                "second line".to_string(),
                "?third".to_string(),
                "(1 more lines dropped)".to_string(),
            ]
        );
        assert!(lines.iter().all(|l| !l.contains("SECRET1")));
        assert!(
            lines
                .iter()
                .all(|l| l.chars().all(|c| (' '..='~').contains(&c)))
        );
    }

    #[test]
    fn long_lines_and_huge_output_are_bounded() {
        let long = "x".repeat(MAX_LINE_CHARS * 3);
        let l = sanitise_line(&long, None);
        assert_eq!(l.chars().count(), MAX_LINE_CHARS + 3);
        let huge = vec![b'a'; MAX_OUTPUT_BYTES * 4];
        let out = sanitise_output(&huge, None);
        assert_eq!(out.len(), 1);
        assert!(out[0].len() <= MAX_LINE_CHARS + 3);
        assert!(sanitise_output(b"", Some("")).is_empty());
        assert_eq!(
            sanitise_line("a b", Some("")),
            "a b",
            "empty secret ignored"
        );
    }

    #[test]
    fn exit_codes_are_described() {
        assert_eq!(describe_exit(0), "done");
        assert_eq!(describe_exit(5), "already on");
        assert_eq!(describe_exit(exit::KILLED), "killed by the service");
        assert_eq!(describe_exit(101), "child panicked");
        assert_eq!(describe_exit(77), "child ended unexpectedly");
    }
}
