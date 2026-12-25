//! sofa-logon: controller PIN pad for the Windows lock/logon screen, plus the few machine-wide
//! setup steps that need an administrator.
//!
//! Subcommands:
//! - `install [--allow-unsafe-path]` / `uninstall`: register / remove the `sofa-logon`
//!   service (auto start, LocalSystem). Needs an elevated terminal.
//! - `service`: SCM entry point. Watches session changes and keeps exactly one pinpad helper
//!   on `winsta0\winlogon` of the console session while it shows the lock or logon screen,
//!   and one keyboard helper on the desktop of a signed-in, unlocked user.
//!   Optionally switches the TV on at the logon screen (service start, user-present resume)
//!   from `%ProgramFiles%\sofa\tv.json`; never switches it off. The network part runs in the
//!   `tv-on` child, never in the service process.
//! - `pinpad`: the helper (SYSTEM, secure desktop, spawned only by the service).
//! - `pinpad --preview`: same UI on the current desktop; prints instead of typing.
//! - `keyboard` (hidden, not in USAGE): the window of the agent's on-screen keyboard, as the
//!   signed-in user with UIAccess, so it is above the Start menu. Draws only; the agent types.
//! - `tv-on` (hidden, not in USAGE): sandboxed child the service starts to switch the TV on
//!   (restricted SYSTEM token at Low integrity, one-process job, config over a stdin pipe).
//!   Refuses to run unless started by the service. See [`tvchild`].
//! - `autologon enable [--yes] | disable | status` (elevated): automatic sign-in with the
//!   password as the LSA secret `DefaultPassword` (like Sysinternals Autologon).
//! - `wake-setup [--keep-hibernate] [--arm "<device>"] [--disarm "<device>"]` (elevated):
//!   hibernation off, wake-capable devices, arm a device, `powercfg /a`, BIOS hints.
//! - `tv-config set <ip> <mac> [samsung|lg] [--token <t>] | import | show | clear`
//!   (elevated): the admin-only TV config the service reads.
//!
//! Keep the service path minimal (CLAUDE.md hard rule 2): it runs as SYSTEM. The admin
//! subcommands run in the caller's elevated terminal, never in the service.

mod autologon;
mod console;
mod install;
mod log;
mod pinpad;
mod secure_fs;
mod service;
mod tv_config;
mod tv_wire;
/// Network-facing TV code: reachable only from the hidden `tv-on` subcommand.
mod tvchild;
mod wake;
mod win;

use std::process::ExitCode;

/// Parsed command line.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Install {
        allow_unsafe_path: bool,
    },
    Uninstall,
    Service,
    Pinpad {
        preview: bool,
    },
    /// Hidden: the on-screen keyboard's window (started by the service only).
    Keyboard,
    /// Hidden: sandboxed TV-on child (started by the service only).
    TvOn,
    Autologon(autologon::Action),
    WakeSetup(wake::Options),
    TvConfig(tv_config::Cli),
    Help,
}

fn parse(args: &[String]) -> Result<Command, String> {
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    match rest.as_slice() {
        ["install"] => Ok(Command::Install {
            allow_unsafe_path: false,
        }),
        ["install", "--allow-unsafe-path"] => Ok(Command::Install {
            allow_unsafe_path: true,
        }),
        ["uninstall"] => Ok(Command::Uninstall),
        ["service"] => Ok(Command::Service),
        ["pinpad"] => Ok(Command::Pinpad { preview: false }),
        ["pinpad", "--preview"] => Ok(Command::Pinpad { preview: true }),
        ["tv-on"] => Ok(Command::TvOn),
        ["keyboard"] => Ok(Command::Keyboard),
        ["autologon", "enable"] => Ok(Command::Autologon(autologon::Action::Enable { yes: false })),
        ["autologon", "enable", "--yes"] => {
            Ok(Command::Autologon(autologon::Action::Enable { yes: true }))
        }
        ["autologon", "disable"] => Ok(Command::Autologon(autologon::Action::Disable)),
        ["autologon", "status"] => Ok(Command::Autologon(autologon::Action::Status)),
        ["wake-setup", opts @ ..] => wake::parse_options(opts).map(Command::WakeSetup),
        ["tv-config", args @ ..] => tv_config::parse_cli(args).map(Command::TvConfig),
        [] | ["help" | "--help" | "-h"] => Ok(Command::Help),
        other => Err(format!("unknown arguments: {}", other.join(" "))),
    }
}

const USAGE: &str = "\
usage: sofa-logon <command>
  install [--allow-unsafe-path]  register the service (elevated; exe should be in Program Files)
  uninstall                      stop and remove the service (elevated)
  service                        service entry point (started by the SCM)
  pinpad --preview               try the PIN pad UI on this desktop; prints instead of typing

  autologon enable [--yes]       sign in automatically at boot (elevated). Asks for user name
                                 and password; the password is stored as the LSA secret
                                 DefaultPassword, never as registry text. Security trade-off:
                                 anyone who switches the PC on is signed in. Needs Settings >
                                 Accounts > Sign-in options > \"only allow Windows Hello
                                 sign-in for Microsoft accounts\" OFF.
  autologon disable              remove the secret, AutoAdminLogon = 0 (elevated)
  autologon status               show the autologon state, never the password (elevated)

  wake-setup [--keep-hibernate] [--arm \"<device>\"] [--disarm \"<device>\"]
                                 hibernation off (skip with --keep-hibernate), list wake-capable
                                 and armed devices, arm/disarm one, powercfg /a, BIOS hints
                                 (elevated)

  tv-config set <ip> <mac> [samsung|lg] [--token <token>]
                                 TV the service switches on at the logon screen after boot or
                                 resume (writes %ProgramFiles%\\sofa\\tv.json, admin-only; elevated)
  tv-config import               copy the TV from this user's %APPDATA%\\sofa\\settings.json
  tv-config show | clear         show (token hidden) / remove that file (elevated)

PIN pad: Guide/Back/Start show it. D-pad/left stick move, A = press key,
B = backspace (hides the pad when it is empty), Start = submit, Back/Guide = hide. Shortcuts: hold LB + A/B/X/Y = 1/2/3/4,
RB + A/B/X/Y = 5/6/7/8, LT + A = 9, RT + A = 0.";

/// Restrict runtime `LoadLibrary` searches to System32 (SDL loads `hid.dll`, `xinput1_4.dll`,
/// ... by bare name; the exe folder must never be searched). Must run before SDL init.
fn harden_dll_search() {
    use windows::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
    };
    // SAFETY: no preconditions; process-wide setting.
    if let Err(e) = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } {
        eprintln!("SetDefaultDllDirectories failed: {e}");
    }
}

fn main() -> ExitCode {
    harden_dll_search();
    let args: Vec<String> = std::env::args().collect();
    let cmd = match parse(&args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let result = match cmd {
        Command::Install { allow_unsafe_path } => install::install(allow_unsafe_path),
        Command::Uninstall => install::uninstall(),
        Command::Service => service::run(),
        Command::Pinpad { preview } => pinpad::run(preview),
        Command::Keyboard => sofa_osk::run_helper().map_err(Into::into),
        // Own exit codes and output protocol (tv_wire); never logs to a file.
        Command::TvOn => return tvchild::run(),
        Command::Autologon(action) => autologon::run(action),
        Command::WakeSetup(opts) => wake::run(&opts),
        Command::TvConfig(cmd) => tv_config::run_cli(cmd),
        Command::Help => {
            println!("sofa-logon {}\n\n{USAGE}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            logln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Command, String> {
        let v: Vec<String> = std::iter::once("sofa-logon")
            .chain(args.iter().copied())
            .map(String::from)
            .collect();
        parse(&v)
    }

    #[test]
    fn parses_subcommands() {
        assert_eq!(
            p(&["install"]),
            Ok(Command::Install {
                allow_unsafe_path: false
            })
        );
        assert_eq!(p(&["uninstall"]), Ok(Command::Uninstall));
        assert_eq!(p(&["service"]), Ok(Command::Service));
        assert_eq!(p(&["pinpad"]), Ok(Command::Pinpad { preview: false }));
        assert_eq!(
            p(&["pinpad", "--preview"]),
            Ok(Command::Pinpad { preview: true })
        );
        assert_eq!(p(&["tv-on"]), Ok(Command::TvOn));
        assert_eq!(p(&["keyboard"]), Ok(Command::Keyboard));
        assert!(!USAGE.contains("  keyboard"), "hidden subcommand");
        assert!(p(&["tv-on", "x"]).is_err());
        assert!(!USAGE.contains("tv-on"), "hidden subcommand");
        assert_eq!(p(&[]), Ok(Command::Help));
        assert!(p(&["pinpad", "--evil"]).is_err());
        assert!(p(&["--pinpad"]).is_err());
    }

    #[test]
    fn parses_admin_subcommands() {
        use autologon::Action;
        assert_eq!(
            p(&["autologon", "enable"]),
            Ok(Command::Autologon(Action::Enable { yes: false }))
        );
        assert_eq!(
            p(&["autologon", "enable", "--yes"]),
            Ok(Command::Autologon(Action::Enable { yes: true }))
        );
        assert_eq!(
            p(&["autologon", "disable"]),
            Ok(Command::Autologon(Action::Disable))
        );
        assert_eq!(
            p(&["autologon", "status"]),
            Ok(Command::Autologon(Action::Status))
        );
        assert!(p(&["autologon"]).is_err());
        assert!(p(&["autologon", "enable", "--yes", "x"]).is_err());
        assert_eq!(
            p(&["wake-setup"]),
            Ok(Command::WakeSetup(wake::Options::default()))
        );
        assert!(p(&["wake-setup", "--arm"]).is_err());
        assert_eq!(
            p(&["tv-config", "clear"]),
            Ok(Command::TvConfig(tv_config::Cli::Clear))
        );
        assert!(p(&["tv-config"]).is_err());
    }
}
