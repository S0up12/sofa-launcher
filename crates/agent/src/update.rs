//! Updates from sofa's GitHub releases. Each release carries `latest.json` (version, setup
//! file name, the setup's SHA-256), `latest.json.sig` (an ECDSA P-256 signature over the
//! exact `latest.json` bytes, hex) and the setup itself. The signature is checked against
//! [`PUBLIC_KEY`] before anything in the manifest is read, and the setup against the signed
//! hash, so neither a GitHub account nor a host on the way can hand out another setup.
//! Signing: `crates/shell/release-sign.ps1`; the private key never enters the repo.
//!
//! Nothing installs without the user asking (Settings > System). The setup is then started
//! with `--update <agent pid>` and the agent quits: the installer kills every sofa-agent and
//! its process tree, which would include an installer the agent started and waited on.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::Security::Cryptography::{
    BCRYPT_ECCKEY_BLOB, BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE,
    BCRYPT_ECDSA_PUBLIC_P256_MAGIC, BCRYPT_FLAGS, BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALG_HANDLE,
    BCryptDestroyKey, BCryptHash, BCryptImportKeyPair, BCryptVerifySignature,
};

use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::w;

use crate::events::{AgentEvent, EventSender};

/// The release signing key's public half: X then Y of the P-256 point, hex. Empty: this
/// build looks for no updates.
const PUBLIC_KEY: &str = "de9e84bbc5938cc1d8acdb0cf6da70e1d8ccfabf289c565c7412c451c717efe2fc83d2d9df23bac63f4cb28b7481e5664d2e771c9c2469f8240db4dd51cca190";
/// Where the newest release's files are (GitHub redirects to the release's assets).
const HOST: &str = "github.com";
const LATEST: &str = "/S0up12/sofa-launcher/releases/latest/download/";
/// Read the release from this folder instead (the same three files): for testing.
pub const FROM_ENV: &str = "SOFA_UPDATE_FROM";
const MANIFEST: &str = "latest.json";
const TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT: Duration = Duration::from_secs(5);
/// Longest one download may take in all.
const DEADLINE: Duration = Duration::from_secs(600);
const MAX_MANIFEST: u64 = 64 * 1024;
// ponytail: the whole setup is held in memory to hash it (tens of MB); stream it if it
// ever grows past this.
const MAX_SETUP: u64 = 512 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;

/// A newer release, read from a manifest whose signature checked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// The setup's file name in the release.
    setup: String,
    sha256: [u8; 32],
}

/// Whether updates can be looked for at all (a key is built in).
pub fn enabled() -> bool {
    !PUBLIC_KEY.is_empty()
}

/// Look for a newer release on a blocking thread; answers with [`AgentEvent::UpdateFound`]:
/// a newer release or `None`, or `Err` when the check failed (logged). Must be called inside
/// a tokio runtime.
pub fn check(events: EventSender) {
    tokio::task::spawn_blocking(move || {
        let found = latest()
            .inspect_err(|e| tracing::warn!("update check failed: {e:#}"))
            .map(|r| newer(env!("CARGO_PKG_VERSION"), &r.version).then_some(r))
            .map_err(|_| ());
        match &found {
            Ok(Some(r)) => tracing::info!(version = r.version, "update available"),
            Ok(None) => tracing::info!("no update"),
            Err(()) => {}
        }
        let _ = events.send(AgentEvent::UpdateFound(found));
    });
}

/// Download and check `release`'s setup on a blocking thread; answers with
/// [`AgentEvent::UpdateReady`]: the setup's path, or why not.
pub fn download(release: Release, events: EventSender) {
    tokio::task::spawn_blocking(move || {
        let ready = fetch_setup(&release)
            .inspect_err(|e| tracing::warn!("update download failed: {e:#}"))
            .map_err(|e| format!("{e:#}"));
        let _ = events.send(AgentEvent::UpdateReady(ready));
    });
}

/// A downloaded setup whose bytes matched the signed hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    path: PathBuf,
    sha256: [u8; 32],
}

/// Start the downloaded setup in update mode. The file may have waited a while (for a game
/// to end), so it is hashed again while opened without write or delete sharing, and stays
/// so until the process runs. The caller quits once the setup's window is up
/// ([`setup_shown`]), or stays if the setup dies first.
pub fn hand_off(ready: &Ready) -> Result<std::process::Child> {
    use std::os::windows::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&ready.path)
        .with_context(|| format!("opening {}", ready.path.display()))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    ensure!(
        sha256(&bytes)? == ready.sha256,
        "{} changed since the download",
        ready.path.display()
    );
    let child = std::process::Command::new(&ready.path)
        .arg("--update")
        .arg(std::process::id().to_string())
        // The sofa it starts afterwards must look on GitHub, not in a test folder.
        .env_remove(FROM_ENV)
        .spawn()
        .with_context(|| format!("starting {}", ready.path.display()))?;
    drop(file);
    tracing::info!("update setup started: {}", ready.path.display());
    Ok(child)
}

/// A window of the setup process `pid` is on screen (its title, crates/setup/tauri.conf.json).
pub fn setup_shown(pid: u32) -> bool {
    // SAFETY: plain window queries; walks every top-level window with that title.
    unsafe {
        let mut after = None;
        while let Ok(h) = FindWindowExW(None, after, None, w!("sofa setup")) {
            let mut owner = 0;
            GetWindowThreadProcessId(h, Some(&mut owner));
            if owner == pid && IsWindowVisible(h).as_bool() {
                return true;
            }
            after = Some(h);
        }
        false
    }
}

/// The folder downloaded setups go to. Emptied at start (a finished update leaves its setup).
fn folder() -> PathBuf {
    std::env::temp_dir().join("sofa-update")
}

pub fn clean_up() {
    let _ = std::fs::remove_dir_all(folder());
}

fn latest() -> Result<Release> {
    let manifest = get(MANIFEST, MAX_MANIFEST)?;
    let sig = get(&format!("{MANIFEST}.sig"), 1024)?;
    read_manifest(&manifest, &sig, PUBLIC_KEY)
}

fn fetch_setup(release: &Release) -> Result<Ready> {
    let bytes = get(&release.setup, MAX_SETUP)?;
    ensure!(
        sha256(&bytes)? == release.sha256,
        "{} does not match the signed hash",
        release.setup
    );
    let dir = folder();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(&release.setup);
    std::fs::write(&path, &bytes).with_context(|| format!("writing {}", path.display()))?;
    Ok(Ready {
        path,
        sha256: release.sha256,
    })
}

/// One release file, from GitHub or the [`FROM_ENV`] folder.
fn get(name: &str, max: u64) -> Result<Vec<u8>> {
    if let Some(dir) = std::env::var_os(FROM_ENV) {
        let path = Path::new(&dir).join(name);
        let bytes = std::fs::read(&path).with_context(|| format!("{}", path.display()))?;
        ensure!(bytes.len() as u64 <= max, "{name} is too large");
        return Ok(bytes);
    }
    let mut host = HOST.to_owned();
    let mut path = format!("{LATEST}{name}");
    for _ in 0..=MAX_REDIRECTS {
        match https_get(&host, &path, max)? {
            Answer::Body(body) => return Ok(body),
            Answer::Redirect(to) => (host, path) = allowed(&to)?,
        }
    }
    bail!("{name}: too many redirects")
}

/// Only GitHub and its asset hosts, only https.
fn allowed(url: &str) -> Result<(String, String)> {
    let rest = url
        .strip_prefix("https://")
        .with_context(|| format!("redirect to {url}"))?;
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let ok_host = (host == HOST || host.ends_with(".githubusercontent.com"))
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    ensure!(
        ok_host && path.starts_with('/') && path.bytes().all(|b| b.is_ascii_graphic()),
        "redirect to {host} refused"
    );
    Ok((host.to_owned(), path.to_owned()))
}

enum Answer {
    Body(Vec<u8>),
    Redirect(String),
}

/// The first address that answers: a dead one costs [`CONNECT`], not Windows' own 21 s.
fn connect(addrs: impl Iterator<Item = SocketAddr>) -> std::io::Result<TcpStream> {
    let mut last = std::io::Error::other("no address for the host");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, CONNECT) {
            Ok(tcp) => return Ok(tcp),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn https_get(host: &str, path: &str, max: u64) -> Result<Answer> {
    let tcp = connect((host, 443).to_socket_addrs()?)?;
    tcp.set_read_timeout(Some(TIMEOUT))?;
    tcp.set_write_timeout(Some(TIMEOUT))?;
    let mut tls = native_tls::TlsConnector::new()?.connect(host, tcp)?;
    write!(
        tls,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: sofa-launcher/{}\r\n\
         Connection: close\r\n\r\n",
        env!("CARGO_PKG_VERSION")
    )?;
    let mut raw = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let deadline = std::time::Instant::now() + DEADLINE;
    // The headers come on top of the body.
    let mut tls = tls.take(max + 64 * 1024);
    loop {
        match tls.read(&mut chunk)? {
            0 => break,
            n => raw.extend_from_slice(&chunk[..n]),
        }
        ensure!(std::time::Instant::now() < deadline, "{host}: too slow");
    }
    answer(&raw)
}

fn answer(raw: &[u8]) -> Result<Answer> {
    let head_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .context("no response header")?;
    let head = String::from_utf8_lossy(&raw[..head_end]);
    let status = head.split_whitespace().nth(1).unwrap_or_default();
    if matches!(status, "301" | "302" | "303" | "307" | "308") {
        let location = head
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(name, _)| name.trim().eq_ignore_ascii_case("location"))
            .map(|(_, v)| v.trim().to_owned())
            .context("redirect without a location")?;
        return Ok(Answer::Redirect(location));
    }
    match sofa_tv::http::parse_response_bytes(raw) {
        Ok(body) => Ok(Answer::Body(body)),
        Err(e) => bail!("{e}"),
    }
}

/// Check `sig` over `manifest` with `key` (both hex), then read it.
fn read_manifest(manifest: &[u8], sig: &[u8], key: &str) -> Result<Release> {
    let key = hex(key)?;
    let sig = hex(std::str::from_utf8(sig)?.trim())?;
    ensure!(
        verify(&key, manifest, &sig)?,
        "{MANIFEST}: signature does not match"
    );
    let json: serde_json::Value = serde_json::from_slice(manifest)?;
    let field = |name: &str| {
        json[name]
            .as_str()
            .map(str::to_owned)
            .with_context(|| format!("{MANIFEST}: no {name}"))
    };
    let (version, setup) = (field("version")?, field("setup")?);
    ensure!(
        !setup.is_empty()
            && setup
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
        "{MANIFEST}: bad setup name"
    );
    let sha256 = hex(&field("sha256")?)?
        .try_into()
        .ok()
        .context("sha256 is not 32 bytes")?;
    Ok(Release {
        version,
        setup,
        sha256,
    })
}

/// Whether `offered` (major.minor.patch) is above `current`. Anything else is not newer.
fn newer(current: &str, offered: &str) -> bool {
    let parse = |v: &str| -> Option<[u64; 3]> {
        let mut parts = v.trim().trim_start_matches('v').split('.');
        let n = [parts.next()?, parts.next()?, parts.next()?].map(|p| p.parse::<u64>().ok());
        parts.next().is_none().then_some(())?;
        Some([n[0]?, n[1]?, n[2]?])
    };
    matches!((parse(current), parse(offered)), (Some(c), Some(o)) if o > c)
}

fn hex(s: &str) -> Result<Vec<u8>> {
    ensure!(s.len().is_multiple_of(2), "odd hex length");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2).context("not hex")?, 16).context("not hex"))
        .collect()
}

fn sha256(data: &[u8]) -> Result<[u8; 32]> {
    let mut out = [0u8; 32];
    // SAFETY: the pseudo-handle needs no opening; both buffers are valid slices.
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) }.ok()?;
    Ok(out)
}

/// ECDSA P-256 over SHA-256: `key` is X||Y (64 bytes), `sig` r||s (64 bytes, as .NET's
/// `ECDsa.SignData` gives it).
fn verify(key: &[u8], message: &[u8], sig: &[u8]) -> Result<bool> {
    ensure!(
        key.len() == 64 && sig.len() == 64,
        "bad key or signature length"
    );
    let header = BCRYPT_ECCKEY_BLOB {
        dwMagic: BCRYPT_ECDSA_PUBLIC_P256_MAGIC,
        cbKey: 32,
    };
    let mut blob = Vec::with_capacity(8 + 64);
    blob.extend_from_slice(&header.dwMagic.to_le_bytes());
    blob.extend_from_slice(&header.cbKey.to_le_bytes());
    blob.extend_from_slice(key);
    let hash = sha256(message)?;
    let mut handle = BCRYPT_KEY_HANDLE::default();
    // SAFETY: the blob is a full ECCPUBLICBLOB; the key handle is destroyed below.
    unsafe {
        BCryptImportKeyPair(
            BCRYPT_ECDSA_P256_ALG_HANDLE,
            None,
            BCRYPT_ECCPUBLIC_BLOB,
            &mut handle,
            &blob,
            0,
        )
        .ok()?;
        let ok = BCryptVerifySignature(handle, None, &hash, sig, BCRYPT_FLAGS(0)).is_ok();
        let _ = BCryptDestroyKey(handle);
        Ok(ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway key, made with .NET's ECDsa (as release-sign.ps1 does), and its signature
    /// over [`MESSAGE`].
    const TEST_KEY: &str = "546bd15ad6a1a2ac665c4ae1092c5b76d5b346e739e04163f11ac06624709850ec6bb065d1ac3082f1fc0e400ea5e6e9f196c4a3de9c8cc63d85decec5d2a0de";
    const MESSAGE: &[u8] = br#"{"version":"9.9.9"}"#;
    const SIG: &str = "629aae9af6689685d0bf66a932b4a6274ec1ee77628187a4de5c9f7e2063b8dbb6bec6ab26b90a393bb90155e2ef93ce428f162cc9d231fb7f6893067dcc8bb2";

    #[test]
    fn signatures_from_dotnet_verify() {
        let (key, sig) = (hex(TEST_KEY).unwrap(), hex(SIG).unwrap());
        assert!(verify(&key, MESSAGE, &sig).unwrap());
        assert!(!verify(&key, br#"{"version":"9.9.8"}"#, &sig).unwrap());
        let mut bad = sig.clone();
        bad[10] ^= 1;
        assert!(!verify(&key, MESSAGE, &bad).unwrap());
    }

    #[test]
    fn unsigned_manifests_are_refused_before_reading() {
        let err = read_manifest(MESSAGE, b"00", TEST_KEY).unwrap_err();
        assert!(err.to_string().contains("length"), "{err}");
        let other = br#"{"version":"9.9.9","setup":"x.exe","sha256":"00"}"#;
        assert!(read_manifest(other, SIG.as_bytes(), TEST_KEY).is_err());
        // Signed, but no setup in it.
        let err = read_manifest(MESSAGE, SIG.as_bytes(), TEST_KEY).unwrap_err();
        assert!(err.to_string().contains("no setup"), "{err}");
    }

    #[test]
    fn built_in_key_is_a_valid_point() {
        // Import fails (Err) for a key not on the curve; a wrong signature is just false.
        assert!(!verify(&hex(PUBLIC_KEY).unwrap(), MESSAGE, &hex(SIG).unwrap()).unwrap());
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("1.0.0", "1.0.1"));
        assert!(newer("1.9.0", "1.10.0"));
        assert!(newer("1.0.0", "v2.0.0"));
        assert!(!newer("1.0.1", "1.0.1"));
        assert!(!newer("1.2.0", "1.1.9"));
        assert!(!newer("1.0.0", "1.0"));
        assert!(!newer("1.0.0", "1.0.1-beta"));
        assert!(!newer("1.0.0", "1.0.1.2"));
    }

    #[test]
    fn sha256_matches_the_known_digest() {
        assert_eq!(
            sha256(b"abc").unwrap()[..4],
            [0xba, 0x78, 0x16, 0xbf],
            "FIPS 180-2 example"
        );
    }

    #[test]
    fn redirects_stay_on_github() {
        assert_eq!(
            allowed("https://release-assets.githubusercontent.com/a/b?x=1").unwrap(),
            (
                "release-assets.githubusercontent.com".into(),
                "/a/b?x=1".into()
            )
        );
        assert!(allowed("https://github.com/S0up12/x").is_ok());
        for bad in [
            "http://github.com/x",
            "https://evil.com/x",
            "https://githubusercontent.com.evil.com/x",
            "https://github.com.evil.com/x",
            "/relative",
            "https://github.com",
        ] {
            assert!(allowed(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn connect_skips_a_dead_address() {
        let live = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let live = live.local_addr().map(|a| (a, live)).unwrap();
        // Port 1 on localhost: nothing listens.
        let dead: SocketAddr = "127.0.0.1:1".parse().unwrap();
        assert!(connect([dead, live.0].into_iter()).is_ok());
        assert!(connect([dead].into_iter()).is_err());
        assert!(connect(std::iter::empty()).is_err());
    }

    #[test]
    fn answers_are_bodies_or_redirects() {
        let r =
            answer(b"HTTP/1.1 302 Found\r\nLocation: https://x.githubusercontent.com/a\r\n\r\n")
                .unwrap();
        assert!(matches!(r, Answer::Redirect(l) if l == "https://x.githubusercontent.com/a"));
        let r = answer(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi").unwrap();
        assert!(matches!(r, Answer::Body(b) if b == b"hi"));
        assert!(answer(b"HTTP/1.1 404 Not Found\r\n\r\n").is_err());
    }

    /// Follows a real GitHub "latest/download" redirect:
    /// `cargo test -p sofa-agent update -- --ignored`.
    #[test]
    #[ignore = "network"]
    fn live_github_redirect() {
        let mut host = HOST.to_owned();
        let mut path =
            "/nefarius/ViGEmBus/releases/latest/download/ViGEmBus_1.22.0_x64_x86_arm64.exe"
                .to_owned();
        for _ in 0..=MAX_REDIRECTS {
            match https_get(&host, &path, MAX_SETUP).unwrap() {
                Answer::Body(body) => {
                    assert!(body.len() > 100_000, "{} bytes", body.len());
                    return;
                }
                Answer::Redirect(to) => (host, path) = allowed(&to).unwrap(),
            }
        }
        panic!("too many redirects");
    }
}
