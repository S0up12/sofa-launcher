//! sofa-shell: full-screen launcher UI. Renders only; input and data come from sofa-agent
//! over the named pipe (`sofa_core::ipc::pipe_name()`). Never reads controllers itself.

// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent_link;
mod caption;
mod focus;
mod window;

use sofa_core::ipc::ToAgent;
use tauri::{Manager, WebviewWindow, WindowEvent};

use crate::agent_link::{
    AgentLink, LaunchersSnapshot, LibraryCache, LibrarySnapshot, MAIN_WINDOW, OverlaySnapshot,
    PadSnapshot, ScanningSnapshot, SettingsSnapshot,
};

/// Ask the agent to launch a game (front-end: `invoke("launch", { gameId })`).
#[tauri::command]
fn launch(game_id: String, link: tauri::State<'_, AgentLink>) {
    link.send(ToAgent::Launch { game_id });
}

/// The last library the agent sent (the front-end asks once on start, after it started
/// listening; later updates arrive as the `library` event, newest `seq` wins).
#[tauri::command]
fn library(cache: tauri::State<'_, LibraryCache>) -> LibrarySnapshot {
    cache.library()
}

/// Whether the agent is scanning the stores (same pattern as [`library`]).
#[tauri::command]
fn scanning(cache: tauri::State<'_, LibraryCache>) -> ScanningSnapshot {
    cache.scanning()
}

/// The store clients on this PC (same pattern as [`library`]).
#[tauri::command]
fn launchers(cache: tauri::State<'_, LibraryCache>) -> LaunchersSnapshot {
    cache.launchers()
}

/// Which button labels to show (same pattern as [`library`]).
#[tauri::command]
fn pad(cache: tauri::State<'_, LibraryCache>) -> PadSnapshot {
    cache.pad()
}

/// The agent's settings (same pattern as [`library`]).
#[tauri::command]
fn settings(cache: tauri::State<'_, LibraryCache>) -> SettingsSnapshot {
    cache.settings()
}

/// The last Guide menu state (a shell started for Guide gets it before it listens).
#[tauri::command]
fn overlay(cache: tauri::State<'_, LibraryCache>) -> OverlaySnapshot {
    cache.overlay()
}

/// Ask the agent to scan the stores again.
#[tauri::command]
fn rescan(link: tauri::State<'_, AgentLink>) {
    link.send(ToAgent::Rescan);
}

#[tauri::command]
fn set_favorite(game_id: String, favorite: bool, link: tauri::State<'_, AgentLink>) {
    link.send(ToAgent::SetFavorite { game_id, favorite });
}

/// Real controller (true) or sofa's virtual Xbox pad for a game.
#[tauri::command]
fn set_direct_pad(game_id: String, direct_pad: bool, link: tauri::State<'_, AgentLink>) {
    link.send(ToAgent::SetDirectPad {
        game_id,
        direct_pad,
    });
}

/// Hide a game from the launcher (it stays in the library and can be un-hidden).
#[tauri::command]
fn hide_game(game_id: String, link: tauri::State<'_, AgentLink>) {
    link.send(ToAgent::Hide { game_id });
}

/// Show a hidden game again.
#[tauri::command]
fn unhide_game(game_id: String, link: tauri::State<'_, AgentLink>) {
    link.send(ToAgent::Unhide { game_id });
}

/// The front-end's other messages to the agent, passed on as they are.
#[tauri::command]
fn to_agent(msg: ToAgent, link: tauri::State<'_, AgentLink>) {
    link.send(msg);
}

/// The front-end wants the launcher in a window (Desktop layout, Window chosen) or not.
#[tauri::command]
fn set_windowed(on: bool, app: tauri::AppHandle) {
    window::set_wanted(&app, on);
}

/// The launcher is in a window now (else full screen).
#[tauri::command]
fn windowed() -> bool {
    window::is_windowed()
}

/// The front-end drew the Guide menu; a waiting show may go ahead.
#[tauri::command]
fn overlay_painted(app: tauri::AppHandle) {
    agent_link::menu_painted(&app);
}

/// Hide the launcher window (Back). The agent brings it back on Guide.
#[tauri::command]
fn hide_window(window: WebviewWindow, link: tauri::State<'_, AgentLink>) {
    hide(&window, &link);
}

/// "Close game": the agent gives the game the front (it may ask to confirm) with the launcher
/// behind it.
#[tauri::command]
fn close_game(window: WebviewWindow, link: tauri::State<'_, AgentLink>) {
    if let Ok(hwnd) = window.hwnd() {
        focus::set_topmost(hwnd, false);
    }
    link.send(ToAgent::CloseGame);
}

fn hide(window: &WebviewWindow, link: &AgentLink) {
    if link.is_connected() {
        if let Ok(hwnd) = window.hwnd() {
            focus::restore_previous(hwnd);
        }
        let _ = window.hide();
        agent_link::memory_target(window, true);
        link.send(ToAgent::Hidden);
    } else {
        // Nobody could show a hidden window again: only minimise.
        let _ = window.minimize();
    }
}

/// Started from a shortcut or the installer, not by the agent: the agent owns the launcher,
/// so start it with `--open` (a running one just opens the launcher) and step aside. Dev
/// builds (`tauri dev`) run on their own.
fn hand_off_to_agent() -> bool {
    if cfg!(debug_assertions) || std::env::var_os(sofa_core::ipc::FROM_AGENT_ENV).is_some() {
        return false;
    }
    let Some(agent) = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("sofa-agent.exe")))
        .filter(|agent| agent.is_file())
    else {
        // No agent beside us: run on our own rather than not at all.
        return false;
    };
    match std::process::Command::new(&agent).arg("--open").spawn() {
        Ok(_) => true,
        Err(e) => {
            eprintln!("sofa-shell: starting {}: {e}", agent.display());
            false
        }
    }
}

fn main() -> anyhow::Result<()> {
    if hand_off_to_agent() {
        return Ok(());
    }
    tauri::Builder::default()
        .setup(|app| {
            app.manage(LibraryCache::default());
            let link = agent_link::start(app.handle().clone());
            app.manage(link);
            // Created hidden: tao shows a window before making it full screen, and that
            // first activation painted a title bar into it, which showed through the
            // see-through Guide menu. Shown now, it is already full screen.
            if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
                if let Ok(hwnd) = window.hwnd() {
                    caption::install(hwnd);
                }
                if std::env::var_os(sofa_core::ipc::START_HIDDEN_ENV).is_none() {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != MAIN_WINDOW {
                return;
            }
            if matches!(event, WindowEvent::Moved(_) | WindowEvent::Resized(_))
                && let Some(window) = window.app_handle().get_webview_window(MAIN_WINDOW)
            {
                window::moved(&window);
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let link = window.state::<AgentLink>();
                // With the agent around, closing only hides: the agent brings it back on
                // Guide. Without it, let the window close and the app exit.
                if link.is_connected() {
                    api.prevent_close();
                    if let Ok(hwnd) = window.hwnd() {
                        focus::restore_previous(hwnd);
                    }
                    let _ = window.hide();
                    link.send(ToAgent::Hidden);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            launch,
            library,
            scanning,
            launchers,
            pad,
            settings,
            overlay,
            rescan,
            set_favorite,
            set_direct_pad,
            hide_game,
            unhide_game,
            hide_window,
            close_game,
            overlay_painted,
            set_windowed,
            windowed,
            to_agent
        ])
        .run(tauri::generate_context!())?;
    Ok(())
}
