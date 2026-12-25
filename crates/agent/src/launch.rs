//! Start a library game: store URIs through the Windows shell, executables
//! directly (detached, no console). Nothing here waits for the game.
//!
//! An executable whose manifest asks for administrator rights cannot be started with
//! `CreateProcess` (`ERROR_ELEVATION_REQUIRED`); those go through `ShellExecuteExW`, which
//! shows the UAC prompt, on a short-lived thread.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use sofa_core::library::Launch;
use windows::Win32::Foundation::{CloseHandle, ERROR_ELEVATION_REQUIRED};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, GetProcessId};
use windows::Win32::UI::Shell::{
    SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, w};

use crate::foreground;

/// URI schemes the store scanners produce. Anything else in `library.json` is refused, so
/// an edited file cannot make the agent open arbitrary `file:`/`http:` targets.
const ALLOWED_SCHEMES: &[&str] = &[
    "steam",
    "com.epicgames.launcher",
    "goggalaxy",
    "origin2",
    "uplay",
];

/// A second Launch of the same game within this long is a duplicate (key repeat,
/// double click, a shell that sent twice) and is ignored.
pub const LAUNCH_DEBOUNCE: Duration = Duration::from_secs(5);

/// Prefix of Xbox/GDK game URIs, `shell:AppsFolder\<PackageFamilyName>!<AppId>`: can
/// only start an installed app.
const APPS_FOLDER: &str = r"shell:AppsFolder\";

/// Whether `uri` uses one of [`ALLOWED_SCHEMES`] (`scheme://...`, case-insensitive) or
/// names an installed app ([`APPS_FOLDER`]).
pub fn is_allowed_uri(uri: &str) -> bool {
    if let Some(prefix) = uri.get(..APPS_FOLDER.len())
        && prefix.eq_ignore_ascii_case(APPS_FOLDER)
    {
        let app = &uri[APPS_FOLDER.len()..];
        return !app.contains(['\\', '/', ':'])
            && app
                .split_once('!')
                .is_some_and(|(family, id)| !family.is_empty() && !id.is_empty());
    }
    uri.split_once("://").is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && ALLOWED_SCHEMES
                .iter()
                .any(|s| s.eq_ignore_ascii_case(scheme))
    })
}

/// Remembers the last launch so a repeated request for the same game is dropped.
#[derive(Debug, Default)]
pub struct LaunchGuard {
    last: Option<(String, Instant)>,
}

impl LaunchGuard {
    /// Whether launching `id` at `now` should go ahead; records it if so. Another game
    /// is always allowed.
    pub fn allow(&mut self, id: &str, now: Instant) -> bool {
        if let Some((last_id, at)) = &self.last
            && last_id == id
            && now.saturating_duration_since(*at) < LAUNCH_DEBOUNCE
        {
            return false;
        }
        self.last = Some((id.to_owned(), now));
        true
    }
}

/// Quote one argument the way `CommandLineToArgvW` / the MSVC runtime parse it back.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
        return arg.to_owned();
    }
    let mut out = String::from('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // Backslashes before a quote are doubled, plus one to escape the quote.
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    // Trailing backslashes are doubled so they do not escape the closing quote.
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// The parameter string for `ShellExecuteExW`: every argument quoted, space-separated.
pub fn command_line(args: &[String]) -> String {
    args.iter()
        .map(|a| quote_arg(a))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The working directory for an executable launch: the configured one, else the
/// executable's folder.
pub fn working_dir<'a>(exe: &'a Path, configured: Option<&'a Path>) -> Option<&'a Path> {
    configured.or_else(|| exe.parent().filter(|p| !p.as_os_str().is_empty()))
}

/// `CreateProcess` refused because the executable's manifest requires elevation.
pub fn needs_elevation(e: &std::io::Error) -> bool {
    e.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED.0 as i32)
}

/// Start `launch`. Steam URIs go to `steam.exe -silent`; other URIs are handed to a short-lived thread (ShellExecute can block while
/// the store client starts); executables are spawned right away (or, if they need
/// elevation, handed to a thread that shows the UAC prompt).
pub fn start(launch: &Launch) -> anyhow::Result<()> {
    if let Launch::Uri { uri } = launch
        && !is_allowed_uri(uri)
    {
        bail!("refusing to open {uri:?}: unknown URI scheme");
    }
    // The game (or its store client) starts in the background; let it take the
    // foreground (best effort, see foreground::allow_set_foreground).
    foreground::allow_set_foreground(ASFW_ANY);
    match launch {
        Launch::Uri { uri } if let Some(steam) = steam_exe_for(uri) => {
            // `-silent` keeps a Steam that is not running yet in the tray instead of
            // opening its library window over the launcher; a running Steam just gets
            // the URI forwarded.
            Command::new(&steam)
                .args(["-silent", uri])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(DETACHED_PROCESS.0 | CREATE_NEW_PROCESS_GROUP.0)
                .spawn()
                .with_context(|| format!("starting {}", steam.display()))?;
            tracing::info!(uri, "game launch handed to Steam (silent)");
            Ok(())
        }
        Launch::Uri { uri } => {
            let uri = uri.clone();
            std::thread::Builder::new()
                .name("sofa-launch".into())
                .spawn(move || {
                    if let Err(e) = shell_open(&uri) {
                        tracing::error!("opening {uri}: {e:#}");
                    }
                })
                .context("launch thread")?;
            Ok(())
        }
        Launch::Exe {
            path,
            args,
            working_dir: dir,
        } => {
            let mut cmd = Command::new(path);
            cmd.args(args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(DETACHED_PROCESS.0 | CREATE_NEW_PROCESS_GROUP.0);
            let dir = working_dir(path, dir.as_deref());
            if let Some(dir) = dir {
                cmd.current_dir(dir);
            }
            // Dropping the Child only closes our handles; the game keeps running.
            match cmd.spawn() {
                Ok(child) => {
                    tracing::info!(pid = child.id(), exe = %path.display(), "game started");
                    Ok(())
                }
                // Windows can add elevation to an asInvoker game from outside (a
                // compatibility record set on an earlier run): override that, so only games
                // that ask for admin themselves get the UAC prompt.
                Err(e) if needs_elevation(&e) && !manifest_wants_admin(path) => {
                    let child = cmd
                        .env("__COMPAT_LAYER", "RunAsInvoker")
                        .spawn()
                        .with_context(|| format!("starting {} as invoker", path.display()))?;
                    tracing::info!(pid = child.id(), exe = %path.display(), "game started (compat elevation overridden)");
                    Ok(())
                }
                Err(e) if needs_elevation(&e) => {
                    if args.iter().any(|a| a.contains('\0')) {
                        bail!("{}: argument contains a NUL character", path.display());
                    }
                    tracing::info!(exe = %path.display(), "game needs elevation; asking UAC");
                    let exe = path.clone();
                    let params = command_line(args);
                    let dir = dir.map(Path::to_path_buf);
                    std::thread::Builder::new()
                        .name("sofa-launch".into())
                        .spawn(move || {
                            if let Err(e) = shell_execute_exe(&exe, &params, dir.as_deref()) {
                                tracing::error!("starting {} elevated: {e:#}", exe.display());
                            }
                        })
                        .context("launch thread")?;
                    Ok(())
                }
                Err(e) => Err(e).with_context(|| format!("starting {}", path.display())),
            }
        }
    }
}

/// The executable's embedded manifest asks for administrator rights. Unreadable counts as
/// yes (keep the UAC prompt).
fn manifest_wants_admin(exe: &Path) -> bool {
    std::fs::read(exe).map_or(true, |b| wants_admin(&b))
}

fn wants_admin(bytes: &[u8]) -> bool {
    [&b"requireAdministrator"[..], b"highestAvailable"]
        .iter()
        .any(|pat| bytes.windows(pat.len()).any(|w| w == *pat))
}

/// Whether `uri` is a Steam URI (`steam://...`, case-insensitive).
pub fn is_steam_uri(uri: &str) -> bool {
    uri.split_once("://")
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("steam"))
}

/// `steam.exe` to hand a Steam URI to, if `uri` is one and Steam is installed.
fn steam_exe_for(uri: &str) -> Option<PathBuf> {
    if !is_steam_uri(uri) {
        return None;
    }
    sofa_core::library::steam::find_root()
        .map(|root| root.join("steam.exe"))
        .filter(|exe| exe.is_file())
}

/// `ShellExecuteW("open", uri)` with COM initialised as the docs require.
pub(crate) fn shell_open(uri: &str) -> anyhow::Result<()> {
    // SAFETY: COM init/uninit are paired on this thread; ShellExecuteW gets valid,
    // NUL-terminated strings that outlive the call.
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let result = ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(uri),
            None,
            None,
            SW_SHOWNORMAL,
        );
        if com.is_ok() {
            CoUninitialize();
        }
        // > 32 means success (documented HINSTANCE quirk).
        let code = result.0 as isize;
        if code <= 32 {
            bail!("ShellExecuteW failed with code {code}");
        }
    }
    tracing::info!(uri, "game launch handed to the store client");
    Ok(())
}

/// Run a command line Windows lists as a program's uninstaller, through ShellExecute (an
/// uninstaller may ask for administrator rights) on a short-lived thread.
pub fn run_command(command: &str) -> anyhow::Result<()> {
    let (exe, params) = sofa_core::library::split_command(command);
    if exe.is_empty() {
        bail!("empty command");
    }
    foreground::allow_set_foreground(ASFW_ANY);
    std::thread::Builder::new()
        .name("sofa-uninstall".into())
        .spawn(move || {
            if let Err(e) = shell_execute_exe(Path::new(&exe), &params, None) {
                tracing::error!(exe, "uninstaller: {e:#}");
            }
        })?;
    Ok(())
}

/// `ShellExecuteExW("open", exe, params, dir)`: shows the UAC prompt for an executable
/// whose manifest requires administrator rights. Blocks until the prompt is answered, so
/// call it on its own thread.
fn shell_execute_exe(exe: &Path, params: &str, dir: Option<&Path>) -> anyhow::Result<()> {
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(params);
    let dir = dir.map(|d| HSTRING::from(d.as_os_str()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("open"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: COM init/uninit are paired on this thread; every string outlives the call;
    // the process handle (if any) is closed here.
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let result = ShellExecuteExW(&mut info);
        if com.is_ok() {
            CoUninitialize();
        }
        result.context("ShellExecuteExW")?;
        if !info.hProcess.is_invalid() {
            let pid = GetProcessId(info.hProcess);
            let _ = CloseHandle(info.hProcess);
            tracing::info!(pid, exe = %exe.display(), "game started elevated");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_store_schemes_are_allowed() {
        assert!(is_allowed_uri("steam://rungameid/620"));
        assert!(is_allowed_uri("STEAM://install/620"));
        assert!(is_allowed_uri(
            "com.epicgames.launcher://apps/a%3Ab%3Ac?action=launch&silent=true"
        ));
        assert!(is_allowed_uri("goggalaxy://openGameView/1207664663"));
        assert!(!is_allowed_uri("steam://"));
        assert!(!is_allowed_uri("file:///C:/Windows/System32/cmd.exe"));
        assert!(!is_allowed_uri("https://example.com"));
        assert!(!is_allowed_uri("C:\\Windows\\notepad.exe"));
        assert!(!is_allowed_uri("notsteam://x"));
        assert!(!is_allowed_uri(""));
        assert!(is_allowed_uri(
            r"shell:AppsFolder\Microsoft.MinecraftUWP_8wekyb3d8bbwe!Game"
        ));
        assert!(!is_allowed_uri(r"shell:AppsFolder\NoAppId"));
        assert!(!is_allowed_uri(r"shell:AppsFolder\..\System32!x"));
        assert!(!is_allowed_uri("shell:Startup"));
    }

    /// Asks the scanners themselves, so their links and the list above cannot drift apart.
    #[test]
    fn ea_and_ubisoft_games_can_be_opened() {
        use sofa_core::library::{ea, ubisoft};
        let dir = PathBuf::from(r"D:\Games\x");
        let games = [
            ea::game(&["1026023".into(), "1035052".into()], None, dir.clone()).unwrap(),
            ubisoft::game("635", None, dir),
        ];
        for game in games {
            let Launch::Uri { uri } = &game.launch else {
                panic!("{} does not start with a link", game.id);
            };
            assert!(is_allowed_uri(uri), "{uri}");
        }
    }

    #[test]
    fn steam_uris_are_recognised() {
        assert!(is_steam_uri("steam://rungameid/620"));
        assert!(is_steam_uri("STEAM://rungameid/620"));
        assert!(!is_steam_uri("goggalaxy://openGameView/1"));
        assert!(!is_steam_uri("steamx://y"));
    }

    #[test]
    fn args_are_quoted_for_command_line_to_argv() {
        assert_eq!(quote_arg("plain"), "plain");
        assert_eq!(quote_arg(""), r#""""#);
        assert_eq!(quote_arg("two words"), r#""two words""#);
        assert_eq!(quote_arg(r"C:\Program Files\x"), r#""C:\Program Files\x""#);
        assert_eq!(quote_arg(r"C:\dir with space\"), r#""C:\dir with space\\""#);
        assert_eq!(quote_arg(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote_arg(r#"a\"b"#), r#""a\\\"b""#);
        assert_eq!(quote_arg(r"a\b"), r"a\b", "lone backslashes stay");
        assert_eq!(
            command_line(&["-windowed".into(), "my save".into()]),
            r#"-windowed "my save""#
        );
    }

    #[test]
    fn elevation_error_is_recognised() {
        assert!(needs_elevation(&std::io::Error::from_raw_os_error(740)));
        assert!(!needs_elevation(&std::io::Error::from_raw_os_error(2)));
        assert!(!needs_elevation(&std::io::ErrorKind::Other.into()));
    }

    #[test]
    fn repeated_launch_is_debounced() {
        let mut guard = LaunchGuard::default();
        let t0 = Instant::now();
        assert!(guard.allow("steam:1", t0));
        assert!(!guard.allow("steam:1", t0 + Duration::from_millis(30)));
        assert!(!guard.allow("steam:1", t0 + Duration::from_millis(4900)));
        assert!(
            guard.allow("steam:2", t0 + Duration::from_secs(1)),
            "other game"
        );
        assert!(
            guard.allow("steam:1", t0 + Duration::from_secs(2)),
            "after another"
        );
        assert!(guard.allow("steam:1", t0 + Duration::from_secs(8)));
    }

    #[test]
    fn working_dir_defaults_to_exe_folder() {
        let exe = Path::new(r"C:\Games\Doom\doom.exe");
        assert_eq!(working_dir(exe, None), Some(Path::new(r"C:\Games\Doom")));
        let custom = Path::new(r"D:\data");
        assert_eq!(working_dir(exe, Some(custom)), Some(custom));
        assert_eq!(working_dir(Path::new("doom.exe"), None), None);
    }

    #[test]
    fn detects_admin_manifests() {
        assert!(wants_admin(
            br#"<requestedExecutionLevel level="requireAdministrator"/>"#
        ));
        assert!(wants_admin(br#"level="highestAvailable""#));
        assert!(!wants_admin(
            br#"<requestedExecutionLevel level="asInvoker"/>"#
        ));
        assert!(manifest_wants_admin(Path::new(r"C:\no\such.exe")));
    }

    #[test]
    fn bad_uri_is_refused_without_side_effects() {
        let err = start(&Launch::Uri {
            uri: "file:///C:/x.exe".into(),
        })
        .unwrap_err();
        assert!(err.to_string().contains("unknown URI scheme"), "{err}");
    }

    #[test]
    fn missing_exe_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let err = start(&Launch::Exe {
            path: tmp.path().join("does-not-exist.exe"),
            args: vec![],
            working_dir: None,
        })
        .unwrap_err();
        assert!(format!("{err:#}").contains("does-not-exist.exe"), "{err:#}");
    }
}
