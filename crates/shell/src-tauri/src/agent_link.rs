//! Pipe client to sofa-agent: newline-delimited JSON over `sofa_core::ipc::pipe_name()`.
//!
//! Keeps reconnecting (every [`RETRY`]) while the agent is not up. Incoming
//! [`ToShell`] messages drive the window and the front-end; outgoing [`ToAgent`] messages
//! are queued through [`AgentLink`] and dropped while disconnected.
//!
//! The server end is trusted only if its process runs as the same user as the shell
//! (`GetNamedPipeServerProcessId` + token user SID); otherwise the connection is dropped.
//!
//! Library and scanning updates get a sequence number ([`LibraryCache`]) so the front-end
//! can combine the cached state it asks for on start with the events it listens to and
//! always keep the newest.

use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use sofa_core::ipc::{self, Launcher, LineSplitter, ToAgent, ToShell};
use sofa_core::library::GameTile;
use sofa_core::settings::PadStyle;
use sofa_core::winsec;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::sync::mpsc;
use windows::Win32::Foundation::{HANDLE, HWND};

use crate::focus;

/// Delay between connection attempts.
const RETRY: Duration = Duration::from_secs(1);
/// A write the agent does not take within this long means it is hung.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// Read buffer size; lines are capped at `ipc::MAX_LINE`.
const READ_CHUNK: usize = 8 * 1024;
/// Label of the launcher window in `tauri.conf.json`.
pub const MAIN_WINDOW: &str = "main";
/// Front-end event carrying a `Nav` (`"up"`, `"accept"`, ...).
pub const NAV_EVENT: &str = "nav";
pub const TILT_EVENT: &str = "tilt";
/// Front-end event carrying a [`LibrarySnapshot`].
pub const LIBRARY_EVENT: &str = "library";
/// Front-end event carrying a [`ScanningSnapshot`].
pub const SCANNING_EVENT: &str = "scanning";
/// Front-end event carrying a [`LaunchersSnapshot`].
pub const LAUNCHERS_EVENT: &str = "launchers";
/// Front-end event carrying a [`PadSnapshot`].
pub const PAD_EVENT: &str = "pad";
/// Front-end event carrying a [`SettingsSnapshot`].
pub const SETTINGS_EVENT: &str = "settings";
/// Front-end event carrying the Guide overlay: `{ game, power_mode }`.
pub const OVERLAY_EVENT: &str = "overlay";
/// Front-end event carrying the art picker's choices: `{ game_id, kind, choices, problem }`.
pub const ART_EVENT: &str = "art";
/// Front-end event carrying art picked for a showcase game: `{ game_id, kind, file }`.
pub const SHOWCASE_ART_EVENT: &str = "showcase_art";
/// Setup answers (status, TVs found, pairing, SteamGridDB key), as the whole message.
pub const SETUP_EVENT: &str = "setup";
/// Where an exported diagnostics zip went (`null`: it failed).
pub const DIAGNOSTICS_EVENT: &str = "diagnostics";
pub const ACHIEVEMENTS_EVENT: &str = "achievements";
/// The update state, as the whole message.
pub const UPDATE_EVENT: &str = "update";

/// The library as the front-end sees it. `seq` grows with every update (0 = the agent
/// has not sent a library yet).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LibrarySnapshot {
    pub seq: u64,
    pub games: Vec<GameTile>,
}

/// Whether a store scan is running; `seq` shares the counter with [`LibrarySnapshot`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ScanningSnapshot {
    pub seq: u64,
    pub active: bool,
}

/// The store clients on this PC; `seq` shares the counter with [`LibrarySnapshot`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LaunchersSnapshot {
    pub seq: u64,
    pub launchers: Vec<Launcher>,
}

/// Which button labels to show; `seq` shares the counter with [`LibrarySnapshot`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct PadSnapshot {
    pub seq: u64,
    pub style: PadStyle,
    pub vigem_missing: bool,
    /// A controller is connected.
    pub connected: bool,
}

/// The agent's settings (no secrets); `seq` shares the counter with [`LibrarySnapshot`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SettingsSnapshot {
    pub seq: u64,
    pub settings: serde_json::Value,
}

/// The Guide menu (`game: None` = none); `seq` shares the counter with [`LibrarySnapshot`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct OverlaySnapshot {
    pub seq: u64,
    pub game: Option<String>,
    pub power_mode: serde_json::Value,
    pub disc: Option<String>,
    pub minimized: bool,
    pub sleep_in: Option<u32>,
}

#[derive(Default)]
struct Cached {
    seq: u64,
    library: LibrarySnapshot,
    scanning: ScanningSnapshot,
    launchers: LaunchersSnapshot,
    pad: PadSnapshot,
    settings: SettingsSnapshot,
    overlay: OverlaySnapshot,
}

/// The last library and scanning state the agent sent, for a front-end that loads after
/// they arrived. Stored as Tauri managed state.
#[derive(Default)]
pub struct LibraryCache(Mutex<Cached>);

impl LibraryCache {
    pub fn library(&self) -> LibrarySnapshot {
        self.0.lock().map(|c| c.library.clone()).unwrap_or_default()
    }

    pub fn scanning(&self) -> ScanningSnapshot {
        self.0.lock().map(|c| c.scanning).unwrap_or_default()
    }

    pub fn launchers(&self) -> LaunchersSnapshot {
        self.0
            .lock()
            .map(|c| c.launchers.clone())
            .unwrap_or_default()
    }

    /// Store the store clients under the next sequence number.
    fn set_launchers(&self, launchers: Vec<Launcher>) -> LaunchersSnapshot {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        c.seq += 1;
        c.launchers = LaunchersSnapshot {
            seq: c.seq,
            launchers,
        };
        c.launchers.clone()
    }

    pub fn pad(&self) -> PadSnapshot {
        self.0.lock().map(|c| c.pad).unwrap_or_default()
    }

    pub fn settings(&self) -> SettingsSnapshot {
        self.0
            .lock()
            .map(|c| c.settings.clone())
            .unwrap_or_default()
    }

    pub fn overlay(&self) -> OverlaySnapshot {
        self.0.lock().map(|c| c.overlay.clone()).unwrap_or_default()
    }

    fn set_overlay(
        &self,
        game: Option<String>,
        power_mode: serde_json::Value,
        disc: Option<String>,
        minimized: bool,
        sleep_in: Option<u32>,
    ) -> OverlaySnapshot {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        c.seq += 1;
        c.overlay = OverlaySnapshot {
            seq: c.seq,
            game,
            power_mode,
            disc,
            minimized,
            sleep_in,
        };
        c.overlay.clone()
    }

    /// Store the pad style under the next sequence number.
    fn set_pad(&self, style: PadStyle, vigem_missing: bool, connected: bool) -> PadSnapshot {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        c.seq += 1;
        c.pad = PadSnapshot {
            seq: c.seq,
            style,
            vigem_missing,
            connected,
        };
        c.pad
    }

    /// Store the settings under the next sequence number.
    fn set_settings(&self, settings: serde_json::Value) -> SettingsSnapshot {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        c.seq += 1;
        c.settings = SettingsSnapshot {
            seq: c.seq,
            settings,
        };
        c.settings.clone()
    }

    /// Store a new library under the next sequence number.
    fn set_library(&self, games: Vec<GameTile>) -> LibrarySnapshot {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        c.seq += 1;
        c.library = LibrarySnapshot { seq: c.seq, games };
        c.library.clone()
    }

    /// Store the scanning state under the next sequence number.
    fn set_scanning(&self, active: bool) -> ScanningSnapshot {
        let mut c = self.0.lock().unwrap_or_else(|e| e.into_inner());
        c.seq += 1;
        c.scanning = ScanningSnapshot { seq: c.seq, active };
        c.scanning
    }
}

/// Handle for sending to the agent; stored as Tauri managed state.
#[derive(Clone)]
pub struct AgentLink {
    tx: mpsc::UnboundedSender<ToAgent>,
    connected: Arc<AtomicBool>,
}

impl AgentLink {
    /// Queue `msg` for the agent (dropped if the agent is not connected).
    pub fn send(&self, msg: ToAgent) {
        if !self.is_connected() {
            eprintln!("sofa-shell: agent not connected; dropped {msg:?}");
            return;
        }
        let _ = self.tx.send(msg);
    }

    /// Whether the pipe to the agent is up.
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }
}

/// Start the connection task on Tauri's async runtime and return the link.
pub fn start(app: AppHandle) -> AgentLink {
    let (tx, rx) = mpsc::unbounded_channel();
    let connected = Arc::new(AtomicBool::new(false));
    tauri::async_runtime::spawn(run(app, rx, connected.clone()));
    AgentLink { tx, connected }
}

async fn run(app: AppHandle, mut rx: mpsc::UnboundedReceiver<ToAgent>, connected: Arc<AtomicBool>) {
    let name = ipc::pipe_name();
    loop {
        // An error means the agent is not up (or busy with another client): retry.
        if let Ok(client) = ClientOptions::new().open(&name)
            && trusted_server(&client)
        {
            // Drop anything queued while we were disconnected.
            while rx.try_recv().is_ok() {}
            connected.store(true, Ordering::Relaxed);
            eprintln!("sofa-shell: connected to agent");
            let stop = serve(&app, client, &mut rx).await;
            connected.store(false, Ordering::Relaxed);
            eprintln!("sofa-shell: disconnected from agent");
            // A scan the agent was running is no longer ours to show.
            emit_scanning(&app, false);
            if stop {
                return;
            }
        }
        tokio::time::sleep(RETRY).await;
    }
}

/// Whether the pipe's server process runs as the same user as the shell. Anything else
/// (another user's process squatting the name, a failed query) is refused.
fn trusted_server(client: &NamedPipeClient) -> bool {
    let check = winsec::pipe_server_pid(HANDLE(client.as_raw_handle()))
        .and_then(|pid| winsec::is_same_user(pid).map(|same| (pid, same)));
    match check {
        Ok((_, true)) => true,
        Ok((pid, false)) => {
            eprintln!("sofa-shell: pipe server (pid {pid}) runs as another user; refusing it");
            false
        }
        Err(e) => {
            eprintln!("sofa-shell: cannot verify the pipe server: {e}; refusing it");
            false
        }
    }
}

/// Serve one connection. Returns `true` if the link was dropped (app exiting).
async fn serve(
    app: &AppHandle,
    client: NamedPipeClient,
    rx: &mut mpsc::UnboundedReceiver<ToAgent>,
) -> bool {
    let (mut reader, mut writer) = tokio::io::split(client);
    let mut splitter = LineSplitter::default();
    let mut chunk = vec![0u8; READ_CHUNK];
    let hello = ToAgent::Hello {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        pid: std::process::id(),
    };
    if write(&mut writer, &hello).await.is_err() {
        return false;
    }
    // An agent started again must know the launcher is in a window.
    if crate::window::is_windowed()
        && write(&mut writer, &ToAgent::Windowed { on: true })
            .await
            .is_err()
    {
        return false;
    }
    loop {
        tokio::select! {
            // `read` is cancel-safe: nothing is lost when the other branch wins.
            read = reader.read(&mut chunk) => {
                let n = match read {
                    Ok(0) | Err(_) => return false,
                    Ok(n) => n,
                };
                let lines = match splitter.push(&chunk[..n]) {
                    Ok(lines) => lines,
                    Err(e) => {
                        eprintln!("sofa-shell: dropping agent connection: {e}");
                        return false;
                    }
                };
                for line in lines.iter().filter(|l| !l.trim().is_empty()) {
                    match ipc::decode::<ToShell>(line) {
                        Ok(msg) => handle(app, msg),
                        Err(e) => eprintln!("sofa-shell: bad message from agent ({e}): {line}"),
                    }
                }
            },
            msg = rx.recv() => match msg {
                Some(msg) => {
                    if write(&mut writer, &msg).await.is_err() {
                        return false;
                    }
                }
                None => return true,
            },
        }
    }
}

/// Send one message; an agent that does not take it within [`WRITE_TIMEOUT`] counts as
/// gone (the caller drops the connection and reconnects).
async fn write(
    writer: &mut tokio::io::WriteHalf<NamedPipeClient>,
    msg: &ToAgent,
) -> std::io::Result<()> {
    let line = ipc::encode(msg).map_err(std::io::Error::other)?;
    match tokio::time::timeout(WRITE_TIMEOUT, writer.write_all(line.as_bytes())).await {
        Ok(result) => result,
        Err(_) => {
            eprintln!("sofa-shell: agent not reading for {WRITE_TIMEOUT:?}; reconnecting");
            Err(std::io::ErrorKind::TimedOut.into())
        }
    }
}

fn handle(app: &AppHandle, msg: ToShell) {
    match msg {
        ToShell::Nav { nav } => {
            if let Err(e) = app.emit(NAV_EVENT, nav) {
                eprintln!("sofa-shell: emit nav: {e}");
            }
        }
        ToShell::Tilt { x, y } => {
            if let Err(e) = app.emit(TILT_EVENT, (x, y)) {
                eprintln!("sofa-shell: emit tilt: {e}");
            }
        }
        ToShell::Library { games } => {
            let snapshot = app.state::<LibraryCache>().set_library(games);
            if let Err(e) = app.emit(LIBRARY_EVENT, snapshot) {
                eprintln!("sofa-shell: emit library: {e}");
            }
        }
        ToShell::Scanning { active } => emit_scanning(app, active),
        ToShell::Launchers { launchers } => {
            let snapshot = app.state::<LibraryCache>().set_launchers(launchers);
            if let Err(e) = app.emit(LAUNCHERS_EVENT, snapshot) {
                eprintln!("sofa-shell: emit launchers: {e}");
            }
        }
        ToShell::Pad {
            style,
            vigem_missing,
            connected,
        } => {
            let snapshot = app
                .state::<LibraryCache>()
                .set_pad(style, vigem_missing, connected);
            if let Err(e) = app.emit(PAD_EVENT, snapshot) {
                eprintln!("sofa-shell: emit pad: {e}");
            }
        }
        ToShell::Settings { settings } => {
            let snapshot = app.state::<LibraryCache>().set_settings(settings);
            if let Err(e) = app.emit(SETTINGS_EVENT, snapshot) {
                eprintln!("sofa-shell: emit settings: {e}");
            }
        }
        ToShell::Overlay {
            game,
            power_mode,
            disc,
            minimized,
            sleep_in,
        } => {
            if game.is_some() {
                MENU_UNPAINTED.store(true, Ordering::SeqCst);
            }
            let payload = app.state::<LibraryCache>().set_overlay(
                game,
                serde_json::json!(power_mode),
                disc,
                minimized,
                sleep_in,
            );
            if let Err(e) = app.emit(OVERLAY_EVENT, payload) {
                eprintln!("sofa-shell: emit overlay: {e}");
            }
            // A game: full screen for the Guide menu; none: back in a window if wanted.
            crate::window::apply(app);
        }
        ToShell::Achievements { game_id, list } => {
            let payload = serde_json::json!({ "game_id": game_id, "list": list });
            if let Err(e) = app.emit(ACHIEVEMENTS_EVENT, payload) {
                eprintln!("sofa-shell: emit achievements: {e}");
            }
        }
        ToShell::Diagnostics { file } => {
            if let Err(e) = app.emit(DIAGNOSTICS_EVENT, file) {
                eprintln!("sofa-shell: emit diagnostics: {e}");
            }
        }
        msg @ ToShell::Update { .. } => {
            if let Err(e) = app.emit(UPDATE_EVENT, msg) {
                eprintln!("sofa-shell: emit update: {e}");
            }
        }
        msg @ (ToShell::SetupStatus { .. }
        | ToShell::Tvs { .. }
        | ToShell::TvPaired { .. }
        | ToShell::ArtKeySaved { .. }) => {
            if let Err(e) = app.emit(SETUP_EVENT, msg) {
                eprintln!("sofa-shell: emit setup: {e}");
            }
        }
        msg @ ToShell::ArtChoices { .. } => {
            if let Err(e) = app.emit(ART_EVENT, msg) {
                eprintln!("sofa-shell: emit art: {e}");
            }
        }
        msg @ ToShell::ShowcaseArt { .. } => {
            if let Err(e) = app.emit(SHOWCASE_ART_EVENT, msg) {
                eprintln!("sofa-shell: emit showcase art: {e}");
            }
        }
        ToShell::Show if MENU_UNPAINTED.load(Ordering::SeqCst) => {
            // Shown before the menu is drawn, the library behind the game flashes by:
            // wait for the front-end (`menu_painted`), at most PAINT_WAIT.
            SHOW_WAITING.store(true, Ordering::SeqCst);
            // A shell started for this menu still has to load its page.
            let wait = match app.get_webview_window(MAIN_WINDOW) {
                Some(w) if !SHOWN.load(Ordering::SeqCst) && !w.is_visible().unwrap_or(true) => {
                    COLD_PAINT_WAIT
                }
                _ => PAINT_WAIT,
            };
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(wait);
                menu_painted(&app);
            });
        }
        ToShell::Show => show(app),
        ToShell::Backdrop => backdrop(app),
        ToShell::Hide => {
            if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
                let _ = window.hide();
                memory_target(&window, true);
            }
        }
    }
}

fn emit_scanning(app: &AppHandle, active: bool) {
    let snapshot = app.state::<LibraryCache>().set_scanning(active);
    if let Err(e) = app.emit(SCANNING_EVENT, snapshot) {
        eprintln!("sofa-shell: emit scanning: {e}");
    }
}

/// The Guide menu was sent but the front-end has not drawn it yet.
static MENU_UNPAINTED: AtomicBool = AtomicBool::new(false);
/// How long the Guide menu stays above everything (the agent's `SHOW_GUARD`).
const MENU_ON_TOP: std::time::Duration = std::time::Duration::from_secs(2);
/// A show waits for the menu to be drawn.
static SHOW_WAITING: AtomicBool = AtomicBool::new(false);
/// Longest wait for the menu's first frame.
const PAINT_WAIT: Duration = Duration::from_millis(150);
/// The same for a shell that has not been shown yet.
const COLD_PAINT_WAIT: Duration = Duration::from_secs(5);
/// The window has been shown through [`show`].
static SHOWN: AtomicBool = AtomicBool::new(false);

/// The front-end drew the Guide menu (or the wait ran out): do the show that waited for it.
pub fn menu_painted(app: &AppHandle) {
    MENU_UNPAINTED.store(false, Ordering::SeqCst);
    if SHOW_WAITING.swap(false, Ordering::SeqCst) {
        show(app);
    }
}

/// Show, restore and focus the launcher window, taking the foreground from whatever is
/// in front (see [`focus`]).
pub fn show(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    SHOWN.store(true, Ordering::SeqCst);
    crate::window::apply(app);
    focus::remember_foreground(hwnd);
    memory_target(&window, false);
    let _ = window.show();
    // Only a minimised window needs restoring.
    if window.is_minimized().unwrap_or(false) {
        let _ = window.unminimize();
    }
    let _ = window.set_focus();
    // Raw pointers are not Send; the handle is only an id. Runs after the queued show.
    let raw = hwnd.0 as isize;
    // Steam answers the same Guide press and puts its own window in front: for a moment the
    // menu stays above that.
    if app.state::<LibraryCache>().overlay().game.is_some() {
        focus::set_topmost(hwnd, true);
        std::thread::spawn(move || {
            std::thread::sleep(MENU_ON_TOP);
            focus::set_topmost(HWND(raw as *mut std::ffi::c_void), false);
        });
    }
    let result = app.run_on_main_thread(move || {
        if !focus::force_foreground(HWND(raw as *mut std::ffi::c_void)) {
            eprintln!("sofa-shell: could not take the foreground");
        }
    });
    if let Err(e) = result {
        eprintln!("sofa-shell: focus: {e}");
    }
}

/// While hidden (a game or the desktop in front) the WebView2 keeps little memory: `low`
/// asks it to give back what it can; back to normal before it is shown.
pub fn memory_target(window: &tauri::WebviewWindow, low: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
        ICoreWebView2_19,
    };
    use windows::core::Interface;
    let level = if low {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
    } else {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
    };
    let result = window.with_webview(move |webview| {
        // SAFETY: COM calls on the WebView2 thread (with_webview runs there); an older
        // runtime without ICoreWebView2_19 just keeps its memory.
        let set = unsafe {
            webview
                .controller()
                .CoreWebView2()
                .and_then(|core| core.cast::<ICoreWebView2_19>())
                .and_then(|core| core.SetMemoryUsageTargetLevel(level))
        };
        if let Err(e) = set {
            eprintln!("sofa-shell: memory target: {e}");
        }
    });
    if let Err(e) = result {
        eprintln!("sofa-shell: memory target: {e}");
    }
}

/// Show the launcher behind the foreground window without taking focus (see [`focus`]).
fn backdrop(app: &AppHandle) {
    crate::window::apply(app);
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let raw = hwnd.0 as isize;
    if let Err(e) = app.run_on_main_thread(move || {
        focus::place_behind_foreground(HWND(raw as *mut std::ffi::c_void));
    }) {
        eprintln!("sofa-shell: backdrop: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sofa_core::library::Source;

    fn tile(id: &str) -> GameTile {
        GameTile {
            id: id.into(),
            title: id.into(),
            source: Source::Steam,
            installed: true,
            update_pending: false,
            uninstall: false,
            favorite: false,
            hidden: false,
            direct_pad: false,
            pad_manual: false,
            last_played: None,
            playtime_secs: 0,
            case_color: None,
            art_fit: None,
            art_search: None,
            about: None,
            grid: None,
            hero: None,
            logo: None,
            disc: None,
            disc_fit: None,
            icon: None,
        }
    }

    #[test]
    fn cache_numbers_every_update() {
        let cache = LibraryCache::default();
        assert_eq!(cache.library(), LibrarySnapshot::default());
        assert_eq!(cache.scanning(), ScanningSnapshot::default());
        let a = cache.set_library(vec![tile("a")]);
        let s = cache.set_scanning(true);
        let b = cache.set_library(vec![tile("b")]);
        assert!(a.seq < s.seq && s.seq < b.seq);
        assert_eq!(cache.library(), b);
        assert_eq!(cache.scanning(), s);
        assert!(s.active);
        let p = cache.set_pad(PadStyle::Playstation, false, true);
        assert!(b.seq < p.seq && cache.pad().style == PadStyle::Playstation);
        let t = cache.set_settings(serde_json::json!({ "ui": {} }));
        assert!(p.seq < t.seq && cache.settings() == t);
    }

    #[test]
    fn snapshots_serialize_for_the_front_end() {
        let json = serde_json::to_string(&ScanningSnapshot {
            seq: 3,
            active: true,
        })
        .unwrap();
        assert_eq!(json, r#"{"seq":3,"active":true}"#);
        let json = serde_json::to_string(&LibrarySnapshot {
            seq: 1,
            games: vec![],
        })
        .unwrap();
        assert_eq!(json, r#"{"seq":1,"games":[]}"#);
    }
}
