//! The Desktop layout in a window of its own (Settings: Desktop layout > Window). The
//! front-end says when it wants one ([`set_wanted`]); while a game runs the launcher stays
//! full screen, for the Guide menu over it and the backdrop behind a starting game. Where the
//! window was is kept in the settings (`/ui/window_rect`).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use sofa_core::ipc::ToAgent;
use sofa_core::settings::WindowRect;
use tauri::{
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, PhysicalSize, WebviewWindow,
};

use crate::agent_link::{AgentLink, LibraryCache, MAIN_WINDOW};

/// Front-end event: the launcher is in a window (`true`) or full screen.
pub const WINDOWED_EVENT: &str = "windowed";

/// The front-end wants the window (Desktop layout with Window chosen).
static WANTED: AtomicBool = AtomicBool::new(false);
/// The window is in a window now.
static WINDOWED: AtomicBool = AtomicBool::new(false);
/// Bumped per move or resize: a drag is saved once it stops.
static MOVES: AtomicU64 = AtomicU64::new(0);
/// A thread waits for the drag to stop.
static SAVING: AtomicBool = AtomicBool::new(false);

/// Smallest window (logical px): the Desktop layout sizes everything to the height, so a
/// window much narrower than tall has no room for its header.
const MIN: LogicalSize<f64> = LogicalSize::new(960.0, 640.0);
/// A first window, before any was saved.
const FIRST: LogicalSize<f64> = LogicalSize::new(1440.0, 900.0);
/// A drag or resize is saved this long after it stops.
const SAVE_AFTER: Duration = Duration::from_millis(800);

pub fn set_wanted(app: &AppHandle, on: bool) {
    WANTED.store(on, Ordering::SeqCst);
    apply(app);
}

pub fn is_windowed() -> bool {
    WINDOWED.load(Ordering::SeqCst)
}

/// Window or full screen, as wanted and allowed (no game running). Call when either changes
/// and before the launcher is shown.
pub fn apply(app: &AppHandle) {
    let game = app.state::<LibraryCache>().overlay().game.is_some();
    let windowed = WANTED.load(Ordering::SeqCst) && !game;
    if WINDOWED.swap(windowed, Ordering::SeqCst) == windowed {
        return;
    }
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    if windowed {
        let _ = window.set_fullscreen(false);
        let _ = window.set_resizable(true);
        let _ = window.set_min_size(Some(MIN));
        let _ = window.set_shadow(true);
        match saved(app).filter(|r| on_a_monitor(&window, r)) {
            Some(r) => {
                let _ = window.set_size(PhysicalSize::new(r.width, r.height));
                let _ = window.set_position(PhysicalPosition::new(r.x, r.y));
                if r.maximized {
                    let _ = window.maximize();
                }
            }
            None => {
                let _ = window.set_size(FIRST);
                let _ = window.center();
            }
        }
    } else {
        let _ = window.unmaximize();
        let _ = window.set_min_size(None::<LogicalSize<f64>>);
        let _ = window.set_fullscreen(true);
    }
    app.state::<AgentLink>()
        .send(ToAgent::Windowed { on: windowed });
    if let Err(e) = app.emit(WINDOWED_EVENT, windowed) {
        eprintln!("sofa-shell: emit windowed: {e}");
    }
}

/// The window moved or changed size: save where it is once that stops.
pub fn moved(window: &WebviewWindow) {
    if !is_windowed() {
        return;
    }
    MOVES.fetch_add(1, Ordering::SeqCst);
    if SAVING.swap(true, Ordering::SeqCst) {
        return;
    }
    let window = window.clone();
    std::thread::spawn(move || {
        loop {
            let seen = MOVES.load(Ordering::SeqCst);
            std::thread::sleep(SAVE_AFTER);
            if MOVES.load(Ordering::SeqCst) == seen {
                break;
            }
        }
        SAVING.store(false, Ordering::SeqCst);
        if is_windowed() {
            save(&window);
        }
    });
}

fn save(window: &WebviewWindow) {
    if window.is_minimized().unwrap_or(true) || window.is_fullscreen().unwrap_or(true) {
        return;
    }
    let app = window.app_handle();
    let maximized = window.is_maximized().unwrap_or(false);
    // Maximised, the size before it is kept: un-maximising goes back to that.
    let rect = match (maximized, saved(app)) {
        (true, Some(before)) => WindowRect {
            maximized,
            ..before
        },
        _ => {
            let (Ok(at), Ok(size)) = (window.outer_position(), window.outer_size()) else {
                return;
            };
            WindowRect {
                x: at.x,
                y: at.y,
                width: size.width,
                height: size.height,
                maximized,
            }
        }
    };
    if saved(app) == Some(rect) {
        return;
    }
    app.state::<AgentLink>().send(ToAgent::SetSetting {
        path: "/ui/window_rect".into(),
        value: serde_json::json!(rect),
    });
}

fn saved(app: &AppHandle) -> Option<WindowRect> {
    let settings = app.state::<LibraryCache>().settings().settings;
    serde_json::from_value(settings.pointer("/ui/window_rect")?.clone()).ok()
}

/// The middle of `r` is on one of the screens (one may have been unplugged since).
fn on_a_monitor(window: &WebviewWindow, r: &WindowRect) -> bool {
    let (x, y) = (r.x + (r.width / 2) as i32, r.y + (r.height / 2) as i32);
    window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .any(|m| {
            let (at, size) = (m.position(), m.size());
            (at.x..at.x + size.width as i32).contains(&x)
                && (at.y..at.y + size.height as i32).contains(&y)
        })
}
