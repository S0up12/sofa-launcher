//! `wake-setup`: thin wrapper around `powercfg` for controller/adapter wake.
//!
//! Turns hibernation off (unless `--keep-hibernate`), shows the supported sleep states and the
//! wake-capable / wake-armed devices, and optionally arms or disarms one device. powercfg's
//! output is only reformatted for display; powercfg itself decides everything.

use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result, bail};
use windows::Win32::Globalization::{GetOEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
use windows::Win32::System::Console::GetConsoleOutputCP;
use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

use crate::win::{from_wide, require_elevation};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub keep_hibernate: bool,
    pub arm: Option<String>,
    pub disarm: Option<String>,
}

/// Parse `wake-setup` flags (everything after the subcommand).
pub fn parse_options(args: &[&str]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(&a) = it.next() {
        match a {
            "--keep-hibernate" if !o.keep_hibernate => o.keep_hibernate = true,
            "--arm" | "--disarm" => {
                let name = it
                    .next()
                    .filter(|n| !n.trim().is_empty() && !n.starts_with("--"))
                    .ok_or_else(|| format!("{a} needs a device name (in quotes)"))?;
                let slot = if a == "--arm" {
                    &mut o.arm
                } else {
                    &mut o.disarm
                };
                if slot.replace((*name).to_owned()).is_some() {
                    return Err(format!("{a} given twice"));
                }
            }
            other => return Err(format!("unknown wake-setup option: {other}")),
        }
    }
    Ok(o)
}

pub const BIOS_HINTS: &str = "\
BIOS/UEFI (names vary by board):
  - ErP / EuP Ready / Deep Sleep: OFF (otherwise USB ports lose power in sleep/off)
  - \"Wake from USB\" / \"USB wake from S3\" / \"Resume by USB device\": ON
  - Wake from shutdown (S5) over USB works only on some boards; sleep (S3) is the reliable case.
  - Wake-on-LAN fallback: \"Resume by PCI-E device\" / \"Power On by PCI-E\": ON.";

pub fn run(opts: &Options) -> Result<()> {
    require_elevation()?;
    let pc = powercfg_path()?;

    println!("== Hibernation");
    if opts.keep_hibernate {
        println!("left as is (--keep-hibernate)");
    } else {
        // Also disables Fast Startup, so "shut down" is a real S5 and sleep never turns into
        // hibernate (S4), from which USB wake does not work.
        let (ok, out) = powercfg(&pc, &["/hibernate", "off"])?;
        println!(
            "powercfg /hibernate off: {}{}",
            if ok { "done" } else { "FAILED" },
            indent_nonempty(&out)
        );
    }

    if let Some(name) = &opts.arm {
        let (ok, out) = powercfg(&pc, &["/deviceenablewake", name])?;
        println!(
            "\n== Arm \"{name}\": {}{}",
            if ok { "done" } else { "FAILED" },
            indent_nonempty(&out)
        );
    }
    if let Some(name) = &opts.disarm {
        let (ok, out) = powercfg(&pc, &["/devicedisablewake", name])?;
        println!(
            "\n== Disarm \"{name}\": {}{}",
            if ok { "done" } else { "FAILED" },
            indent_nonempty(&out)
        );
    }

    println!("\n== Sleep states (powercfg /a)");
    let (_, out) = powercfg(&pc, &["/a"])?;
    println!("{}", out.trim_end());

    let (_, programmable) = powercfg(&pc, &["/devicequery", "wake_programmable"])?;
    let (_, armed) = powercfg(&pc, &["/devicequery", "wake_armed"])?;
    println!("\n== Devices that can wake the PC ([x] = armed)");
    for line in device_table(&parse_devices(&programmable), &parse_devices(&armed)) {
        println!("{line}");
    }
    println!(
        "\nArm the adapter/receiver with: sofa-logon wake-setup --keep-hibernate --arm \"<name>\""
    );
    println!("\n{BIOS_HINTS}");
    Ok(())
}

/// Device names from `powercfg /devicequery` output (one per line, `NONE` = empty).
pub fn parse_devices(out: &str) -> Vec<String> {
    out.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("NONE"))
        .map(str::to_owned)
        .collect()
}

/// `[x] name` for armed devices, `[ ] name` otherwise; armed devices that are not in the
/// programmable list (powercfg lists some only there) are appended.
pub fn device_table(programmable: &[String], armed: &[String]) -> Vec<String> {
    let mut out: Vec<String> = programmable
        .iter()
        .map(|d| format!("  [{}] {d}", if armed.contains(d) { 'x' } else { ' ' }))
        .collect();
    out.extend(
        armed
            .iter()
            .filter(|a| !programmable.contains(a))
            .map(|a| format!("  [x] {a}")),
    );
    if out.is_empty() {
        out.push("  (none reported)".into());
    }
    out
}

fn indent_nonempty(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        String::new()
    } else {
        format!("\n  {}", t.replace('\n', "\n  "))
    }
}

/// `%SystemRoot%\System32\powercfg.exe` from the API (never a PATH lookup).
fn powercfg_path() -> Result<PathBuf> {
    let mut buf = [0u16; 260];
    // SAFETY: buffer length passed via the slice.
    let n = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() {
        bail!("GetSystemDirectoryW failed");
    }
    Ok(PathBuf::from(from_wide(&buf[..n])).join("powercfg.exe"))
}

/// Run powercfg; returns (success, combined stdout+stderr decoded from the console code page).
fn powercfg(exe: &PathBuf, args: &[&str]) -> Result<(bool, String)> {
    let out = Command::new(exe)
        .args(args)
        .output()
        .with_context(|| format!("run powercfg {}", args.join(" ")))?;
    let mut text = decode(&out.stdout);
    let err = decode(&out.stderr);
    if !err.trim().is_empty() {
        text.push_str(&err);
    }
    Ok((out.status.success(), text))
}

/// powercfg writes in the console's code page (OEM by default, e.g. 850 on German Windows).
fn decode(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    // SAFETY: no preconditions.
    let cp = match unsafe { GetConsoleOutputCP() } {
        0 => unsafe { GetOEMCP() }, // no console
        cp => cp,
    };
    if cp == 65001 {
        return String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    }
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    // SAFETY: valid input slice; first call sizes the output.
    let n = unsafe { MultiByteToWideChar(cp, flags, bytes, None) };
    if n <= 0 {
        return String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    }
    let mut w = vec![0u16; n as usize];
    // SAFETY: `w` has room for `n` units.
    let n = unsafe { MultiByteToWideChar(cp, flags, bytes, Some(&mut w)) };
    String::from_utf16_lossy(&w[..n.max(0) as usize]).replace("\r\n", "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options() {
        assert_eq!(parse_options(&[]), Ok(Options::default()));
        assert_eq!(
            parse_options(&["--keep-hibernate", "--arm", "HID Keyboard Device"]),
            Ok(Options {
                keep_hibernate: true,
                arm: Some("HID Keyboard Device".into()),
                disarm: None
            })
        );
        assert_eq!(
            parse_options(&["--disarm", "X"]).unwrap().disarm.as_deref(),
            Some("X")
        );
        assert!(parse_options(&["--arm"]).is_err());
        assert!(parse_options(&["--arm", "--keep-hibernate"]).is_err());
        assert!(parse_options(&["--arm", " "]).is_err());
        assert!(parse_options(&["--arm", "a", "--arm", "b"]).is_err());
        assert!(parse_options(&["--keep-hibernate", "--keep-hibernate"]).is_err());
        assert!(parse_options(&["/hibernate"]).is_err());
    }

    #[test]
    fn devices_and_table() {
        let prog = parse_devices("HID Keyboard Device\r\nIntel(R) Ethernet\r\n\r\n");
        assert_eq!(prog, ["HID Keyboard Device", "Intel(R) Ethernet"]);
        assert!(parse_devices("NONE\r\n").is_empty());
        let armed = parse_devices("Intel(R) Ethernet\nHID-konforme Maus\n");
        assert_eq!(
            device_table(&prog, &armed),
            [
                "  [ ] HID Keyboard Device",
                "  [x] Intel(R) Ethernet",
                "  [x] HID-konforme Maus"
            ]
        );
        assert_eq!(device_table(&[], &[]), ["  (none reported)"]);
    }

    #[test]
    fn decoding() {
        assert_eq!(decode(b""), "");
        assert_eq!(decode(b"Standby (S3)\r\n"), "Standby (S3)\n");
        assert_eq!(indent_nonempty("  \n"), "");
        assert_eq!(indent_nonempty("a\nb"), "\n  a\n  b");
    }

    #[test]
    fn powercfg_is_in_system32() {
        let p = powercfg_path().unwrap();
        assert!(p.ends_with(r"System32\powercfg.exe") || p.ends_with(r"system32\powercfg.exe"));
        assert!(p.is_absolute());
    }
}
