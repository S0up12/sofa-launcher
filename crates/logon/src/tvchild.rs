//! `sofa-logon tv-on` (hidden): the short-lived, sandboxed child that switches the TV on.
//!
//! This is the ONLY place in sofa-logon that drives sofa-tv network code (WOL, HTTP, JSON,
//! WebSocket, TLS replies from the LAN). It is reachable only through [`run`], which `main`
//! calls for the hidden `tv-on` subcommand. The service itself never parses network data
//! (CLAUDE.md hard rule 2); it starts this child from `service::tvspawn` with a
//! privilege-less SYSTEM token at Low integrity, in a one-process job it kills after
//! [`tv_wire::CHILD_KILL_AFTER`].
//!
//! The child:
//! - refuses to run unless it is LocalSystem, its stdin is a pipe and its parent process is the
//!   pid the service declared in the request ([`check_launch`], [`check_parent`]);
//! - reads the request ([`tv_wire::decode`]) from stdin, never from the command line;
//! - writes no files and keeps no state; prints exactly one sanitised line and exits with a
//!   [`tv_wire::exit`] code.

use std::io::{Read, Write};
use std::net::Ipv4Addr;
use std::process::ExitCode;
use std::time::Duration;

use sofa_core::settings::{TvBrand, TvSettings};
use sofa_tv::{LgTv, SamsungTv, Tv};
use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
use windows::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
use windows::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE};
use windows::Win32::System::Threading::{GetCurrentProcess, PROCESS_BASIC_INFORMATION};

use crate::tv_wire::{self, exit};
use crate::{tv_config, win};

/// Entry point of `sofa-logon tv-on`.
pub fn run() -> ExitCode {
    let (code, msg, token) = main_inner();
    let line = tv_wire::sanitise_line(&msg, token.as_deref());
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
    ExitCode::from(code)
}

/// Returns (exit code, message, token to redact).
fn main_inner() -> (u8, String, Option<String>) {
    let is_system = win::is_local_system().unwrap_or(false);
    if let Err(why) = check_launch(is_system, stdin_is_pipe()) {
        return (exit::REFUSED, format!("refused: {why}"), None);
    }
    let mut buf = Vec::new();
    let limit = tv_wire::MAX_REQUEST_BYTES as u64 + 1;
    if let Err(e) = std::io::stdin().lock().take(limit).read_to_end(&mut buf) {
        return (exit::BAD_REQUEST, format!("cannot read request: {e}"), None);
    }
    let req = match tv_wire::decode(&buf) {
        Ok(r) => r,
        Err(e) => return (exit::BAD_REQUEST, format!("bad request: {e:#}"), None),
    };
    let token = req.cfg.token.clone();
    if let Err(why) = check_parent(req.parent_pid, parent_pid(), std::process::id()) {
        return (exit::REFUSED, format!("refused: {why}"), token);
    }
    let (code, msg) = power_on(&req.cfg);
    (code, msg, token)
}

/// First gate, before reading anything: only SYSTEM with a piped stdin (the service) passes.
/// A user who runs `sofa-logon tv-on` gets a refusal (and would only have their own rights).
fn check_launch(is_system: bool, stdin_is_pipe: bool) -> Result<(), &'static str> {
    if !is_system {
        return Err("not started by the sofa-logon service (not LocalSystem)");
    }
    if !stdin_is_pipe {
        return Err("not started by the sofa-logon service (stdin is not a pipe)");
    }
    Ok(())
}

/// Second gate: the parent process must be the pid the service wrote into the request.
fn check_parent(declared: u32, actual: Option<u32>, own: u32) -> Result<(), &'static str> {
    if declared == 0 || declared == own {
        return Err("invalid parent pid in request");
    }
    match actual {
        None => Err("parent process unknown"),
        Some(p) if p != declared => Err("parent process is not the sofa-logon service"),
        Some(_) => Ok(()),
    }
}

fn stdin_is_pipe() -> bool {
    // SAFETY: no preconditions; the handle is borrowed, never closed.
    match unsafe { GetStdHandle(STD_INPUT_HANDLE) } {
        Ok(h) if !h.is_invalid() => {
            // SAFETY: valid handle, borrowed.
            let kind = unsafe { GetFileType(h) };
            kind == FILE_TYPE_PIPE
        }
        _ => false,
    }
}

/// Parent pid of this process (`InheritedFromUniqueProcessId`); works at any integrity level.
fn parent_pid() -> Option<u32> {
    let mut pbi = PROCESS_BASIC_INFORMATION::default();
    let mut len = 0u32;
    // SAFETY: own pseudo handle; out buffer of the size passed.
    let status = unsafe {
        NtQueryInformationProcess(
            GetCurrentProcess(),
            ProcessBasicInformation,
            (&mut pbi as *mut PROCESS_BASIC_INFORMATION).cast(),
            size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            &mut len,
        )
    };
    if status.is_err() {
        return None;
    }
    u32::try_from(pbi.InheritedFromUniqueProcessId).ok()
}

/// TV client for `cfg`, plus its IP (for Wake-on-LAN targets).
fn to_tv(cfg: &TvSettings) -> anyhow::Result<(Tv, Ipv4Addr)> {
    let (ip, mac) = tv_config::validate(cfg)?;
    let tv = match cfg.brand {
        TvBrand::SamsungTizen => Tv::Samsung(SamsungTv::new(ip, mac).with_token(cfg.token.clone())),
        TvBrand::LgWebos => Tv::Lg(LgTv::new(ip, mac)),
    };
    Ok((tv, ip))
}

/// Switch on with the bounded timeout; returns (exit code, one-line message).
fn power_on(cfg: &TvSettings) -> (u8, String) {
    let (mut tv, ip) = match to_tv(cfg) {
        Ok(t) => t,
        Err(e) => return (exit::BAD_REQUEST, format!("bad request: {e:#}")),
    };
    let result = run_limited(async {
        wait_for_lan(ip).await;
        // Adapters may have changed (resume, DHCP): look now.
        let targets = sofa_tv::wol::targets_for(ip);
        tv.power_on(&targets).await
    });
    let result = match result {
        Ok(r) => r,
        Err(e) => return (exit::FAILED, format!("cannot start runtime: {e}")),
    };
    let (code, mut msg) = match result {
        Err(_) => (
            exit::GAVE_UP,
            format!("gave up after {:?}", tv_wire::CHILD_ON_LIMIT),
        ),
        Ok(Ok(true)) => (exit::DONE, "switched on".to_owned()),
        Ok(Ok(false)) => (exit::ALREADY_ON, "already on".to_owned()),
        Ok(Err(e)) => (exit::FAILED, format!("failed: {e}")),
    };
    if tv.token() != cfg.token.as_deref() {
        // Never print the token itself; the service never writes config.
        msg.push_str(
            "; the TV issued a new pairing token, not saved (pair in the agent, then run \
             `sofa-logon tv-config import`)",
        );
    }
    (code, msg)
}

/// Runs `fut` on a fresh runtime, cut off after [`tv_wire::CHILD_ON_LIMIT`].
fn run_limited<T>(
    fut: impl std::future::Future<Output = T>,
) -> std::io::Result<Result<T, tokio::time::error::Elapsed>> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    // The timeout needs the runtime's timer, so it is created inside block_on.
    Ok(rt.block_on(async { tokio::time::timeout(tv_wire::CHILD_ON_LIMIT, fut).await }))
}

/// Longest wait for a local adapter on the TV's subnet.
const LAN_WAIT: Duration = Duration::from_secs(15);

/// Right after boot the service starts seconds before the network adapters have an
/// address. A magic packet sent then goes to a guessed broadcast and is lost, so wait (up
/// to [`LAN_WAIT`]) until an adapter on the TV's subnet is up.
async fn wait_for_lan(tv_ip: Ipv4Addr) {
    let deadline = tokio::time::Instant::now() + LAN_WAIT;
    while sofa_tv::wol::subnet_broadcast_for(tv_ip).is_none()
        && tokio::time::Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limited_run_completes() {
        assert_eq!(run_limited(async { 7 }).unwrap().unwrap(), 7);
    }

    #[test]
    fn launch_gate_needs_system_and_pipe() {
        assert!(check_launch(true, true).is_ok());
        assert!(check_launch(false, true).is_err());
        assert!(check_launch(true, false).is_err());
        assert!(check_launch(false, false).is_err());
    }

    #[test]
    fn parent_gate() {
        assert!(check_parent(100, Some(100), 200).is_ok());
        assert!(check_parent(100, Some(101), 200).is_err(), "wrong parent");
        assert!(check_parent(100, None, 200).is_err(), "unknown parent");
        assert!(check_parent(0, Some(0), 200).is_err(), "pid 0");
        assert!(check_parent(200, Some(200), 200).is_err(), "own pid");
    }

    #[test]
    fn test_process_has_a_parent_and_is_refused() {
        // The test runner is our parent; this test process is neither SYSTEM nor piped by
        // the service, so the real gate refuses.
        let p = parent_pid().unwrap();
        assert_ne!(p, std::process::id());
        assert!(check_launch(win::is_local_system().unwrap(), stdin_is_pipe()).is_err());
    }

    #[test]
    fn builds_the_client_for_each_brand() {
        let mut cfg = tv_config::new_settings(
            "192.168.1.50",
            "AA:BB:CC:DD:EE:FF",
            TvBrand::SamsungTizen,
            Some("tok".into()),
        )
        .unwrap();
        let (tv, ip) = to_tv(&cfg).unwrap();
        assert!(matches!(tv, Tv::Samsung(_)));
        assert_eq!(tv.token(), Some("tok"));
        assert_eq!(ip, Ipv4Addr::new(192, 168, 1, 50));
        cfg.brand = TvBrand::LgWebos;
        assert!(matches!(to_tv(&cfg).unwrap().0, Tv::Lg(_)));
    }
}
