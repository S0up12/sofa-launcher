//! sofa-setup: a small window in sofa's look that installs (or updates) sofa. The real work
//! is the NSIS installer embedded at build time, run silently and elevated; uninstalling
//! stays with Windows' Apps list (the NSIS uninstaller).
//!
//! `--update <pid> [nl|en]`: started by sofa's updater (sofa-agent with that pid, which quits). The
//! window waits for it to be gone, installs without asking and starts sofa again, in the
//! language sofa was set to. The window's texts and their Dutch are in ui/ (setup.js, nl.js).

// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

use tauri::Manager;
use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HWND, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsWindowVisible, SW_HIDE};
use windows::core::{HSTRING, PCWSTR, w};

/// Tauri's NSIS installer (perMachine), or nothing in a build without one.
const PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.exe"));

/// Where the installer puts sofa (Tauri's NSIS default for perMachine).
fn agent_exe() -> PathBuf {
    std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
        .join("sofa")
        .join("sofa-agent.exe")
}

#[derive(serde::Serialize)]
struct Info {
    version: &'static str,
    /// sofa is installed already: the button says Update.
    installed: bool,
    /// This build carries an installer.
    payload: bool,
    /// Started by sofa's updater: install right away, then start sofa.
    update: bool,
    /// The language sofa was set to ("nl" or "en"); without it the window follows Windows.
    lang: Option<String>,
}

/// The agent pid after `--update`.
fn updating() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    (args.next().as_deref() == Some("--update"))
        .then(|| args.next()?.parse().ok())
        .flatten()
}

/// Wait (up to 30 s) until the agent that started us has quit: the installer kills it with
/// its process tree, which still includes us while it runs. Whether it is gone.
fn wait_for_agent(pid: u32) -> bool {
    // SAFETY: plain process handle, closed here; a failed open means it is gone already.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return true;
        };
        let gone = WaitForSingleObject(h, 30_000) == WAIT_OBJECT_0;
        let _ = CloseHandle(h);
        gone
    }
}

#[tauri::command]
fn info() -> Info {
    Info {
        version: env!("CARGO_PKG_VERSION"),
        installed: agent_exe().is_file(),
        payload: !PAYLOAD.is_empty(),
        update: updating().is_some(),
        lang: updating().and_then(|_| std::env::args().nth(3)),
    }
}

/// How an install ended, for the front-end.
#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case", tag = "result", content = "detail")]
enum Outcome {
    Done,
    /// The user said no to Windows' permission prompt.
    Declined,
    /// What went wrong, in English (the front-end has the Dutch), and its {value}.
    Failed {
        text: &'static str,
        value: String,
    },
}

fn failed(text: &'static str, value: impl ToString) -> Outcome {
    let value = value.to_string();
    Outcome::Failed { text, value }
}

/// Windows' own words, which are in its language already.
const AS_IS: &str = "{value}";

#[tauri::command]
async fn install(window: tauri::WebviewWindow) -> Outcome {
    // A plain number: window handles are not Send.
    let owner = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(pid) = updating()
            && !wait_for_agent(pid)
        {
            return failed("sofa did not close for the update.", "");
        }
        run_payload(owner)
    })
    .await
    .unwrap_or_else(|e| failed(AS_IS, e))
}

fn run_payload(owner: isize) -> Outcome {
    if PAYLOAD.is_empty() {
        return failed("This build of the setup has no installer inside.", "");
    }
    // A folder of our own per run. shortcut: another program of this user could swap the
    // file before it starts elevated; a signed payload checked before running closes that.
    let dir = std::env::temp_dir().join(format!("sofa-setup-{}", std::process::id()));
    let exe = dir.join("sofa-installer.exe");
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&exe, PAYLOAD)) {
        return failed("Could not unpack the installer: {value}", e);
    }
    let result = run_elevated(&exe, "/S", owner);
    let _ = std::fs::remove_dir_all(&dir);
    match result {
        Ok(0) => Outcome::Done,
        Ok(code) => failed("The installer stopped (code {value}).", code),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Outcome::Declined,
        Err(e) => failed(AS_IS, e.message()),
    }
}

/// Start `exe` as administrator (Windows asks first) and wait for its exit code.
fn run_elevated(exe: &Path, args: &str, owner: isize) -> windows::core::Result<u32> {
    let file = HSTRING::from(exe.as_os_str());
    let params = HSTRING::from(args);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: HWND(owner as *mut _),
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call; the process handle is waited on and closed here.
    unsafe {
        ShellExecuteExW(&mut info)?;
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 0;
        let result = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        result.map(|()| code)
    }
}

/// Start the installed sofa (as this user, not elevated) and close the setup once the
/// launcher is on screen, so the desktop does not show in between.
#[tauri::command]
async fn start(app: tauri::AppHandle) -> Result<(), String> {
    std::process::Command::new(agent_exe())
        .arg("--open")
        .spawn()
        .map_err(|e| e.to_string())?;
    let _ = tauri::async_runtime::spawn_blocking(wait_for_launcher).await;
    app.exit(0);
    Ok(())
}

/// Until the launcher's window (title "sofa") shows, at most 10 s.
fn wait_for_launcher() {
    for _ in 0..100 {
        // SAFETY: plain window queries.
        let shown =
            unsafe { FindWindowW(None, w!("sofa")).is_ok_and(|h| IsWindowVisible(h).as_bool()) };
        if shown {
            // Its first frame.
            std::thread::sleep(std::time::Duration::from_millis(300));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[tauri::command]
fn close(app: tauri::AppHandle) {
    app.exit(0);
}

fn main() {
    tauri::Builder::default()
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                if updating().is_some() {
                    // Replaces the full-screen launcher on the TV: the same layout, zoomed.
                    let _ = window.set_fullscreen(true);
                    // After Windows' permission prompt the hidden installer has the
                    // foreground and this window went from view, leaving the desktop: stay
                    // on top (the launcher shows under it at the end) and come back if
                    // hidden or minimised.
                    let _ = window.set_always_on_top(true);
                    let keep = window.clone();
                    std::thread::spawn(move || {
                        loop {
                            std::thread::sleep(std::time::Duration::from_millis(250));
                            if keep.is_minimized().unwrap_or(false) {
                                let _ = keep.unminimize();
                            }
                            if !keep.is_visible().unwrap_or(true) {
                                let _ = keep.show();
                            }
                        }
                    });
                    if let Ok(Some(m)) = window.current_monitor() {
                        let size = m.size().to_logical::<f64>(m.scale_factor());
                        let _ = window.set_zoom((size.width / 900.0).min(size.height / 560.0));
                    }
                }
                let _ = window.set_focus();
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![info, install, start, close])
        .run(tauri::generate_context!())
        .expect("running the setup window");
}
