//! sofa-agent: always-on background process in the user session.
//! Owns controller input, power/TV events and the game library; starts and hides the shell.
//! Never links Tauri/WebView2.
//!
//! Threads: the main thread runs the hidden window + message loop ([`win`]); a tokio
//! runtime runs the pipe server ([`pipe`]), TV commands ([`tv`]) and the [`dispatcher`];
//! sofa-input and sofa-osk each run their own thread. Every producer sends
//! [`events::AgentEvent`]s into one unbounded channel that the dispatcher drains.

// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod autostart;
mod cleanup;
mod client;
mod config;
mod cover;
mod diagnostics;
mod dispatcher;
mod events;
mod foreground;
mod ico;
mod icons;
mod launch;
mod library;
mod logging;
mod net;
mod overlay;
mod overlays;
mod padinfo;
mod pipe;
mod power_actions;
mod power_state;
mod setup;
mod shell_proc;
mod single_instance;
mod sleep_timer;
mod steamgriddb;
mod textfield;
mod tray;
mod tv;
mod update;
mod watch;
mod win;

use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context;
use sofa_core::{i18n, paths, settings};

use crate::dispatcher::{Dispatcher, Engines};
use crate::events::{AgentEvent, EventSender};
use crate::pipe::PipeServer;
use crate::shell_proc::ShellProc;
use crate::win::AgentWindow;

fn main() -> ExitCode {
    let data_dir = paths::data_dir();
    let _log = logging::init(data_dir.as_ref().map(|d| d.join("logs")).as_deref());
    if std::env::args().nth(1).as_deref() == Some("--steamgriddb-key") {
        return set_steamgriddb_key(data_dir);
    }
    match run(data_dir) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("sofa-agent failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// `sofa-agent --steamgriddb-key`: store the SteamGridDB API key read from one stdin line
/// (never argv, so it stays out of shell history and process lists) with DPAPI; an empty
/// line removes it. The key is never printed or logged.
fn set_steamgriddb_key(data_dir: Option<std::path::PathBuf>) -> ExitCode {
    let mut line = String::new();
    let result = data_dir.context("no data folder").and_then(|dir| {
        std::io::stdin().read_line(&mut line)?;
        let key = line.trim();
        if key.is_empty() {
            sofa_core::secret::remove(&dir, steamgriddb::SECRET)?;
            Ok("removed")
        } else {
            sofa_core::secret::store(&dir, steamgriddb::SECRET, key)?;
            Ok("saved")
        }
    });
    match result {
        Ok(what) => {
            println!("SteamGridDB key {what}");
            tracing::info!("SteamGridDB key {what}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("SteamGridDB key not saved: {e:#}");
            tracing::error!("SteamGridDB key not saved: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(data_dir: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    // `--open`: started from a shortcut (through the shell), so show the launcher.
    let open = std::env::args().any(|a| a == "--open");
    let Some(_instance) = single_instance::acquire().context("single-instance mutex")? else {
        if open && single_instance::signal_open() {
            tracing::info!("sofa-agent already running; asked it to open the launcher");
        } else {
            tracing::info!("another sofa-agent is already running; exiting");
        }
        return Ok(());
    };
    tracing::info!(
        "sofa-agent {} starting (pipe {})",
        env!("CARGO_PKG_VERSION"),
        sofa_core::ipc::pipe_name()
    );

    let settings_path = data_dir.as_ref().map(|d| d.join(settings::FILE_NAME));
    let settings = match &settings_path {
        Some(path) => config::load_or_default(path),
        None => {
            tracing::warn!("APPDATA is not set; using default settings");
            settings::Settings::default()
        }
    };

    i18n::set_dutch(settings.ui.language.is_dutch());

    if let Err(e) = autostart::sync(settings.startup.run_at_logon) {
        tracing::warn!("start at sign-in not updated: {e:#}");
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("sofa-agent-rt")
        .build()
        .context("tokio runtime")?;
    let (events_tx, events_rx) = events::channel();
    let (shutdown_ack, shutdown_wait) = events::shutdown_channel();

    let window = AgentWindow::create(
        events_tx.clone(),
        shutdown_wait,
        Dispatcher::initial_menu_state(&settings),
    )
    .context("agent window")?;

    let pipe = {
        let _enter = runtime.enter();
        PipeServer::spawn(events_tx.clone())
    };

    let engines = start_engines(&settings, &events_tx, &runtime);
    watch::spawn(events_tx.clone());

    update::clean_up();
    let shell = ShellProc::from_settings(settings.shell.exe.as_deref())?;
    // Quick file reads; the store scan itself runs on a blocking thread once the
    // dispatcher is up.
    if let Some(dir) = data_dir.clone() {
        std::thread::spawn(move || steamgriddb::shrink_all(&dir));
    }
    let library = library::LibraryStore::load(data_dir);
    let open_tx = events_tx.clone();
    if let Err(e) = single_instance::listen_open(move || {
        let _ = open_tx.send(AgentEvent::Tray(events::TrayCommand::OpenShell));
    }) {
        tracing::warn!("open requests from shortcuts disabled: {e}");
    }
    if open {
        let _ = events_tx.send(AgentEvent::Tray(events::TrayCommand::OpenShell));
    }
    let dispatcher = Dispatcher::new(
        settings,
        settings_path,
        library,
        shell,
        pipe,
        window.handle(),
        shutdown_ack,
        events_tx,
        engines,
    );
    let dispatcher = runtime.spawn(dispatcher.run(events_rx));
    // A dead dispatcher would leave a zombie agent (tray up, Quit dead, every suspend
    // waiting out its grace): log the panic and close the window so the agent exits.
    let window_handle = window.handle();
    runtime.spawn(async move {
        if let Err(e) = dispatcher.await {
            match e.try_into_panic() {
                Ok(panic) => tracing::error!(
                    "dispatcher panicked: {}; exiting",
                    panic_message(panic.as_ref())
                ),
                Err(e) => tracing::error!("dispatcher task failed: {e}; exiting"),
            }
            window_handle.quit();
        }
    });

    window.run()?;
    tracing::info!("sofa-agent exiting");
    runtime.shutdown_timeout(Duration::from_secs(2));
    Ok(())
}

/// The text of a panic payload (`panic!` gives `&str` or `String`).
fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("non-string panic payload")
}

/// Start input, on-screen keyboard and TV control. A failing engine is logged and left out;
/// the agent (tray, power, shell) keeps working without it.
fn start_engines(
    settings: &settings::Settings,
    events_tx: &EventSender,
    runtime: &tokio::runtime::Runtime,
) -> Engines {
    let tx = events_tx.clone();
    let input = sofa_input::spawn(settings.input.clone(), move |event| {
        let _ = tx.send(AgentEvent::Input(event));
    })
    .inspect_err(|e| tracing::error!("controller input unavailable: {e}"))
    .ok();

    let tx = events_tx.clone();
    let osk = sofa_osk::spawn(move |visible| {
        let _ = tx.send(AgentEvent::OskVisible(visible));
    })
    .inspect_err(|e| tracing::error!("on-screen keyboard unavailable: {e}"))
    .ok();
    if let Some(osk) = &osk {
        runtime.spawn(osk.clone().serve_helper());
    }

    let tv = settings.tv.as_ref().and_then(|tv| {
        // TvControl spawns tokio tasks later; building it needs no runtime, but keep the
        // runtime entered in case that changes.
        let _enter = runtime.enter();
        tv::TvControl::from_settings(tv)
            .inspect_err(|e| tracing::error!("TV control disabled: {e:#}"))
            .ok()
    });

    Engines { input, osk, tv }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_message_reads_str_and_string() {
        let payload = std::panic::catch_unwind(|| panic!("boom")).unwrap_err();
        assert_eq!(panic_message(payload.as_ref()), "boom");
        let n = 7;
        let payload = std::panic::catch_unwind(move || panic!("boom {n}")).unwrap_err();
        assert_eq!(panic_message(payload.as_ref()), "boom 7");
        let payload: Box<dyn std::any::Any + Send> = Box::new(5u8);
        assert_eq!(panic_message(payload.as_ref()), "non-string panic payload");
    }
}
