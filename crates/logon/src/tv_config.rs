//! Admin-only TV config for the service: `%ProgramFiles%\sofa\tv.json`.
//!
//! Same JSON shape as `sofa_core::settings::TvSettings` (the `tv` object of the user's
//! settings.json). The service (SYSTEM) reads it to switch the TV on at the logon screen;
//! the elevated `tv-config` subcommands write or remove it.
//!
//! The file lives in the protected `sofa` folder (verified owner/DACL, see [`secure_fs`]),
//! gets its own protected DACL (SYSTEM + Administrators only, [`ADMIN_FILE_SDDL`]), and is
//! opened without following reparse points; the reader re-checks folder, file handle (single
//! link, direct child) and the file's owner/DACL before trusting a byte of it.
//!
//! Pure local parsing only: nothing here talks to the network. The TV client is built and
//! driven only in the sandboxed `tv-on` child (`crate::tvchild`).

use std::fs::File;
use std::io::{Read, Write};
use std::net::Ipv4Addr;
use std::os::windows::io::FromRawHandle;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sofa_core::settings::{Settings, TvBrand, TvSettings};
use sofa_tv::MacAddr;
use windows::Win32::Foundation::{GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FILE_GENERIC_READ, FILE_READ_ATTRIBUTES, OPEN_ALWAYS, OPEN_EXISTING, READ_CONTROL, SYNCHRONIZE,
};

use crate::secure_fs::{self, ADMIN_FILE_SDDL, Sd};

pub const FILE_NAME: &str = "tv.json";
/// A real config is a few hundred bytes; refuse anything absurd.
const MAX_BYTES: u64 = 64 * 1024;
/// `WRITE_DAC` access right.
const WRITE_DAC: u32 = 0x0004_0000;

/// Parse and validate the JSON (IP and MAC must be usable).
pub fn parse(bytes: &[u8]) -> Result<TvSettings> {
    let cfg: TvSettings = serde_json::from_slice(bytes).context("tv.json is not valid")?;
    validate(&cfg)?;
    Ok(cfg)
}

/// Check that IP and MAC are usable; returns them parsed. Pure string parsing.
pub fn validate(cfg: &TvSettings) -> Result<(Ipv4Addr, MacAddr)> {
    let ip: Ipv4Addr = cfg
        .ip
        .trim()
        .parse()
        .with_context(|| format!("invalid TV IPv4 address {:?}", cfg.ip))?;
    let mac: MacAddr = cfg.mac.parse()?;
    Ok((ip, mac))
}

/// `samsung` / `lg` (and the settings.json spellings).
pub fn parse_brand(s: &str) -> Option<TvBrand> {
    match s.to_ascii_lowercase().as_str() {
        "samsung" | "samsung_tizen" | "tizen" => Some(TvBrand::SamsungTizen),
        "lg" | "lg_webos" | "webos" => Some(TvBrand::LgWebos),
        _ => None,
    }
}

/// Settings for `tv-config set`, validated.
pub fn new_settings(
    ip: &str,
    mac: &str,
    brand: TvBrand,
    token: Option<String>,
) -> Result<TvSettings> {
    let mac: MacAddr = mac.parse()?;
    let cfg = TvSettings {
        brand,
        ip: ip.trim().to_owned(),
        // Normalised AA:BB:CC:DD:EE:FF.
        mac: mac.to_string(),
        token: token.filter(|t| !t.is_empty()),
        off_on_sleep: true,
        on_on_wake: true,
    };
    validate(&cfg)?;
    Ok(cfg)
}

/// Service side: read the config if present. `Ok(None)` if there is no file (or no folder).
pub fn load() -> Result<Option<TvSettings>> {
    let dir = secure_fs::sofa_dir()?;
    let dir_final = match secure_fs::verify_dir(&dir) {
        Ok(f) => f,
        Err(e) if secure_fs::is_not_found(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    read_checked(
        &dir.join(FILE_NAME),
        &dir_final,
        secure_fs::verify_handle_security,
    )
}

/// Open without following links, validate the handle with `check_security`, read and parse.
fn read_checked(
    path: &Path,
    dir_final: &str,
    check_security: impl Fn(HANDLE) -> Result<()>,
) -> Result<Option<TvSettings>> {
    let h = match secure_fs::open_file_no_follow(
        path,
        FILE_GENERIC_READ.0 | READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0,
        OPEN_EXISTING,
        None,
    ) {
        Ok(h) => h,
        Err(e) if secure_fs::is_not_found(&e) => return Ok(None),
        Err(e) => return Err(e),
    };
    let info = secure_fs::check_file(*h, path, dir_final)?;
    check_security(*h).with_context(|| format!("unsafe owner/ACL on {}", path.display()))?;
    let size = secure_fs::size_of_info(&info);
    if size > MAX_BYTES {
        bail!("{} is too large ({size} bytes)", path.display());
    }
    // SAFETY: we own the handle; ownership moves into the File.
    let file = unsafe { File::from_raw_handle(h.0.cast()) };
    std::mem::forget(h);
    let mut buf = Vec::with_capacity(size as usize);
    file.take(MAX_BYTES + 1).read_to_end(&mut buf)?;
    parse(&buf).map(Some)
}

/// Elevated side: write the config with a protected admin-only DACL.
pub fn save(cfg: &TvSettings) -> Result<PathBuf> {
    let dir = secure_fs::sofa_dir()?;
    secure_fs::ensure_dir(&dir)?;
    let dir_final = secure_fs::verify_dir(&dir)?;
    let path = dir.join(FILE_NAME);
    let h = write_checked(&path, &dir_final, cfg, ADMIN_FILE_SDDL)?;
    secure_fs::verify_handle_security(*h)
        .with_context(|| format!("unexpected owner/ACL on {}", path.display()))?;
    Ok(path)
}

/// Create or open `path` without following links, force the admin-only DACL, replace content.
fn write_checked(
    path: &Path,
    dir_final: &str,
    cfg: &TvSettings,
    sddl: &str,
) -> Result<windows::core::Owned<HANDLE>> {
    let json = serde_json::to_vec_pretty(cfg)?;
    let sd = Sd::from_sddl(sddl)?;
    let sa = sd.attributes();
    let h = secure_fs::open_file_no_follow(
        path,
        GENERIC_WRITE.0 | READ_CONTROL.0 | WRITE_DAC | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0,
        OPEN_ALWAYS,
        Some(&sa),
    )?;
    secure_fs::check_file(*h, path, dir_final)?;
    // An existing file keeps its old DACL on open: set ours explicitly.
    secure_fs::set_protected_dacl(*h, &sd)?;
    // SAFETY: the handle stays owned by `h`; the borrowed File is never dropped (no close).
    let mut file = std::mem::ManuallyDrop::new(unsafe { File::from_raw_handle(h.0.cast()) });
    file.set_len(0)?;
    file.write_all(&json)?;
    file.sync_all()?;
    Ok(h)
}

/// Remove the config. `Ok(false)` if there was none.
pub fn clear() -> Result<bool> {
    let dir = secure_fs::sofa_dir()?;
    match secure_fs::verify_dir(&dir) {
        Ok(_) => {}
        Err(e) if secure_fs::is_not_found(&e) => return Ok(false),
        Err(e) => return Err(e),
    }
    // DeleteFileW removes a link itself, never its target.
    match std::fs::remove_file(dir.join(FILE_NAME)) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e).context("remove tv.json"),
    }
}

/// The TV section of the current user's `%APPDATA%\sofa\settings.json`.
pub fn from_user_settings() -> Result<TvSettings> {
    let file = sofa_core::paths::data_dir()
        .context("APPDATA is not set")?
        .join(sofa_core::settings::FILE_NAME);
    let settings = Settings::load(&file).with_context(|| format!("read {}", file.display()))?;
    let cfg = settings
        .tv
        .with_context(|| format!("no TV configured in {}", file.display()))?;
    validate(&cfg)?;
    Ok(cfg)
}

/// One-line description without the token.
pub fn describe(cfg: &TvSettings) -> String {
    let brand = match cfg.brand {
        TvBrand::SamsungTizen => "samsung",
        TvBrand::LgWebos => "lg",
    };
    format!(
        "{brand} TV at {} (MAC {}), pairing token: {}, switch on at logon screen: {}",
        cfg.ip,
        cfg.mac,
        if cfg.token.is_some() { "saved" } else { "none" },
        if cfg.on_on_wake {
            "yes"
        } else {
            "no (on_on_wake = false)"
        }
    )
}

/// `tv-config` subcommands (elevated).
#[derive(Debug, PartialEq, Eq)]
pub enum Cli {
    Set {
        ip: String,
        mac: String,
        brand: TvBrand,
        token: Option<String>,
    },
    Import,
    Show,
    Clear,
}

/// Parse everything after `tv-config`.
pub fn parse_cli(args: &[&str]) -> Result<Cli, String> {
    match args {
        ["set", ip, mac, rest @ ..] => {
            let mut brand = None;
            let mut token = None;
            let mut it = rest.iter();
            while let Some(&a) = it.next() {
                if a == "--token" {
                    let t = it.next().ok_or("--token needs a value")?;
                    if token.replace((*t).to_owned()).is_some() {
                        return Err("--token given twice".into());
                    }
                } else if let Some(b) = parse_brand(a).filter(|_| brand.is_none()) {
                    brand = Some(b);
                } else {
                    return Err(format!("unexpected tv-config argument: {a}"));
                }
            }
            Ok(Cli::Set {
                ip: (*ip).to_owned(),
                mac: (*mac).to_owned(),
                brand: brand.unwrap_or(TvBrand::SamsungTizen),
                token,
            })
        }
        ["import"] => Ok(Cli::Import),
        ["show"] => Ok(Cli::Show),
        ["clear"] => Ok(Cli::Clear),
        _ => Err(
            "usage: tv-config set <ip> <mac> [samsung|lg] [--token <t>] | import | show | clear"
                .into(),
        ),
    }
}

pub fn run_cli(cmd: Cli) -> Result<()> {
    crate::win::require_elevation()?;
    let note = "The sofa-logon service switches this TV on at the logon screen (after boot or \
                resume); it never switches it off.";
    match cmd {
        Cli::Set {
            ip,
            mac,
            brand,
            token,
        } => {
            let cfg = new_settings(&ip, &mac, brand, token)?;
            let path = save(&cfg)?;
            println!("wrote {} (SYSTEM + Administrators only)", path.display());
            println!("{}", describe(&cfg));
            println!("{note}");
        }
        Cli::Import => {
            let cfg = from_user_settings()?;
            let path = save(&cfg)?;
            println!(
                "copied the TV settings of this user into {} (SYSTEM + Administrators only)",
                path.display()
            );
            println!("{}", describe(&cfg));
            println!("{note}");
        }
        Cli::Show => match load()? {
            Some(cfg) => println!("{}", describe(&cfg)),
            None => println!("no TV configured for the logon screen ({FILE_NAME} not present)"),
        },
        Cli::Clear => {
            if clear()? {
                println!("removed {FILE_NAME}; the service no longer touches the TV");
            } else {
                println!("no {FILE_NAME} to remove");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secure_fs::tests::{dir_final, scratch};

    /// Like [`ADMIN_FILE_SDDL`] plus OWNER RIGHTS, so the unelevated test can read it back.
    const TEST_SDDL: &str = "D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FA;;;OW)";

    fn sample() -> TvSettings {
        new_settings(
            "192.168.1.50",
            "aa-bb-cc-dd-ee-ff",
            TvBrand::SamsungTizen,
            None,
        )
        .unwrap()
    }

    #[test]
    fn new_settings_validates_and_normalises() {
        let s = sample();
        assert_eq!(s.mac, "AA:BB:CC:DD:EE:FF");
        assert!(s.on_on_wake && s.off_on_sleep && s.token.is_none());
        assert!(new_settings("192.168.1", "AA:BB:CC:DD:EE:FF", TvBrand::LgWebos, None).is_err());
        assert!(new_settings("tv.local", "AA:BB:CC:DD:EE:FF", TvBrand::LgWebos, None).is_err());
        assert!(new_settings("10.0.0.2", "AA:BB:CC", TvBrand::LgWebos, None).is_err());
        let t = new_settings(
            "10.0.0.2",
            "AABBCCDDEEFF",
            TvBrand::LgWebos,
            Some(String::new()),
        );
        assert!(t.unwrap().token.is_none(), "empty token counts as none");
    }

    #[test]
    fn cli_parsing() {
        assert_eq!(
            parse_cli(&["set", "10.0.0.9", "AA:BB:CC:DD:EE:FF"]),
            Ok(Cli::Set {
                ip: "10.0.0.9".into(),
                mac: "AA:BB:CC:DD:EE:FF".into(),
                brand: TvBrand::SamsungTizen,
                token: None
            })
        );
        assert_eq!(
            parse_cli(&["set", "10.0.0.9", "m", "lg", "--token", "t"]),
            Ok(Cli::Set {
                ip: "10.0.0.9".into(),
                mac: "m".into(),
                brand: TvBrand::LgWebos,
                token: Some("t".into())
            })
        );
        assert!(parse_cli(&["set", "10.0.0.9", "m", "lg", "samsung"]).is_err());
        assert!(parse_cli(&["set", "10.0.0.9", "m", "--token"]).is_err());
        assert!(parse_cli(&["set", "10.0.0.9"]).is_err());
        assert_eq!(parse_cli(&["clear"]), Ok(Cli::Clear));
        assert_eq!(parse_cli(&["import"]), Ok(Cli::Import));
        assert_eq!(parse_cli(&["show"]), Ok(Cli::Show));
        assert!(parse_cli(&[]).is_err());
        assert!(parse_cli(&["clear", "x"]).is_err());
    }

    #[test]
    fn brands() {
        assert_eq!(parse_brand("Samsung"), Some(TvBrand::SamsungTizen));
        assert_eq!(parse_brand("samsung_tizen"), Some(TvBrand::SamsungTizen));
        assert_eq!(parse_brand("lg"), Some(TvBrand::LgWebos));
        assert_eq!(parse_brand("sony"), None);
    }

    #[test]
    fn parses_settings_json_shape() {
        let json = br#"{"brand":"samsung_tizen","ip":"192.168.1.50","mac":"AA:BB:CC:DD:EE:FF","token":"123"}"#;
        let cfg = parse(json).unwrap();
        assert_eq!(cfg.token.as_deref(), Some("123"));
        assert!(cfg.on_on_wake, "default");
        assert_eq!(cfg.brand, TvBrand::SamsungTizen);
        assert_eq!(validate(&cfg).unwrap().0, Ipv4Addr::new(192, 168, 1, 50));
        assert!(parse(br#"{"brand":"samsung_tizen","ip":"x","mac":"AA:BB:CC:DD:EE:FF"}"#).is_err());
        assert!(parse(b"not json").is_err());
    }

    #[test]
    fn describe_hides_token() {
        let mut s = sample();
        s.token = Some("secret-token".into());
        let d = describe(&s);
        assert!(!d.contains("secret-token"));
        assert!(d.contains("saved") && d.contains("192.168.1.50"));
    }

    #[test]
    fn write_then_read_round_trips_with_protected_dacl() {
        let dir = scratch();
        let fin = dir_final(&dir);
        let path = dir.join(FILE_NAME);
        let ok = |_: HANDLE| Ok(());
        assert_eq!(read_checked(&path, &fin, ok).unwrap(), None, "missing file");

        // Pre-existing longer content is replaced, not partially overwritten.
        std::fs::write(&path, vec![b' '; 4096]).unwrap();
        let cfg = sample();
        drop(write_checked(&path, &fin, &cfg, TEST_SDDL).unwrap());
        assert_eq!(read_checked(&path, &fin, ok).unwrap(), Some(cfg.clone()));

        // The strict check refuses it: the scratch file is owned by the test user.
        assert!(read_checked(&path, &fin, secure_fs::verify_handle_security).is_err());

        // A hard link to the config is refused (reader and writer).
        let link = dir.join("link.json");
        std::fs::hard_link(&path, &link).unwrap();
        assert!(read_checked(&link, &fin, ok).is_err());
        assert!(write_checked(&link, &fin, &cfg, TEST_SDDL).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn oversized_or_invalid_file_is_rejected() {
        let dir = scratch();
        let fin = dir_final(&dir);
        let path = dir.join(FILE_NAME);
        std::fs::write(&path, vec![b' '; (MAX_BYTES + 1) as usize]).unwrap();
        assert!(read_checked(&path, &fin, |_| Ok(())).is_err());
        std::fs::write(&path, b"{}").unwrap();
        assert!(read_checked(&path, &fin, |_| Ok(())).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
