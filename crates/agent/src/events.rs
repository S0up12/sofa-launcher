//! Everything the dispatcher reacts to, funnelled through one unbounded channel.
//!
//! Producers (window thread, pipe server, and later input/osk/tv) hold an [`EventSender`];
//! `UnboundedSender::send` never blocks, so it is safe from plain OS threads and from
//! inside a window procedure.

use std::sync::mpsc;
use std::time::Duration;

use sofa_core::ipc::ToAgent;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

/// One event for the dispatcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentEvent {
    Power(PowerEvent),
    Tray(TrayCommand),
    Shell(ShellEvent),
    /// From the input engine thread.
    Input(sofa_input::InputEvent),
    /// The on-screen keyboard was shown (`true`) or hidden (`false`), from its UI thread.
    OskVisible(bool),
    /// The controller clicked a text field, from its `top` to its `bottom` on the screen
    /// ([`crate::textfield`]).
    TextFieldClicked {
        top: i32,
        bottom: i32,
    },
    /// The TV reported a pairing token after a command; persist it if it changed.
    TvToken(Secret),
    /// A store installed or removed something (see [`crate::watch`]): rescan.
    StoresChanged,
    /// A store scan finished (from a blocking thread, see [`crate::library::scan`]).
    LibraryScanned(crate::library::Scanned),
    /// Controller support looked up for new games ((id, native DualSense support)), see
    /// [`crate::padinfo`].
    PadsLookedUp(Vec<(String, bool)>),
    /// Store blurbs looked up for new games, see [`crate::about`].
    AboutLookedUp(Vec<(String, sofa_core::library::About)>),
    /// Art files downloaded for a game, see [`crate::steamgriddb`].
    ArtFetched {
        game_id: String,
        files: Vec<(sofa_core::ipc::ArtKind, std::path::PathBuf)>,
    },
    /// A picked image is downloaded ([`crate::steamgriddb::pick`]): choice `id`'s file.
    ArtPicked {
        game_id: String,
        kind: sofa_core::ipc::ArtKind,
        id: u64,
        file: std::path::PathBuf,
    },
    /// [`crate::steamgriddb::fill`] is done.
    ArtFillDone,
    /// List icons of games asked ((id, file; `None`: there is none)), see [`crate::icons`].
    IconsFetched(Vec<(String, Option<std::path::PathBuf>)>),
    /// [`crate::icons::fill`] is done.
    IconFillDone,
    /// Setup work finished (see [`crate::setup`]).
    Setup(crate::setup::SetupDone),
    /// An update check finished ([`crate::update::check`]): a newer release, if any; `Err`:
    /// the check failed.
    UpdateFound(Result<Option<crate::update::Release>, ()>),
    /// The update's setup is downloaded and checked ([`crate::update::download`]), or why not.
    UpdateReady(Result<crate::update::Ready, String>),
    /// [`crate::diagnostics::export`] is done: the zip, or `None` if it failed.
    DiagnosticsSaved(Option<std::path::PathBuf>),
    /// Art choices for the picker (empty with a `problem` when SteamGridDB failed).
    ArtChoices {
        game_id: String,
        kind: sofa_core::ipc::ArtKind,
        choices: Vec<crate::steamgriddb::Choice>,
        search: Option<String>,
        game: Option<String>,
        problem: Option<String>,
    },
}

/// A secret carried by an event: its `Debug` (the debug event log) shows no content.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// System power, session and display changes (from the hidden window).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    /// The PC is about to sleep (`PBT_APMSUSPEND`).
    Suspending,
    /// The PC woke up with a user present (`PBT_APMRESUMESUSPEND`).
    Resumed,
    /// The PC woke up on its own (`PBT_APMRESUMEAUTOMATIC` only: wake timer, maintenance,
    /// Wake-on-LAN). Nobody is watching, so the TV stays off.
    ResumedUnattended,
    /// A confirmed shutdown or restart (`WM_ENDSESSION`; never logoff or Restart Manager).
    /// The window waits briefly for a [`ShutdownAck`] so the dispatcher can get a TV-off
    /// command out. `restart` = this agent started a restart, so the TV stays on.
    ShuttingDown { restart: bool },
    /// Session locked.
    Locked,
    /// Session unlocked.
    Unlocked,
    /// Console display turned off.
    DisplayOff,
    /// Console display turned on again.
    DisplayOn,
}

/// Tray menu items (and the left-click action, [`TrayCommand::OpenShell`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    OpenShell,
    ToggleStripped,
    ToggleRunAtLogon,
    Sleep,
    Restart,
    ShutDown,
    Quit,
}

/// Shell connection state and messages (from the pipe server).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEvent {
    Connected,
    Disconnected,
    Message(ToAgent),
}

/// Sending half of the event channel. Cheap to clone.
pub type EventSender = UnboundedSender<AgentEvent>;
/// Receiving half of the event channel (owned by the dispatcher).
pub type EventReceiver = UnboundedReceiver<AgentEvent>;

/// Create the agent's event channel.
pub fn channel() -> (EventSender, EventReceiver) {
    tokio::sync::mpsc::unbounded_channel()
}

/// Dispatcher side of the shutdown/suspend hand-shake: call [`ShutdownAck::ack`] once
/// [`PowerEvent::ShuttingDown`] or [`PowerEvent::Suspending`] has been handled.
#[derive(Debug, Clone)]
pub struct ShutdownAck(mpsc::Sender<()>);

impl ShutdownAck {
    /// Tell the window thread it may let the session end.
    pub fn ack(&self) {
        // The window may have given up waiting already; that is fine.
        let _ = self.0.send(());
    }
}

/// Window side of the shutdown hand-shake.
#[derive(Debug)]
pub struct ShutdownWait(mpsc::Receiver<()>);

impl ShutdownWait {
    /// Drop acks left over from an earlier (cancelled) shutdown.
    pub fn clear(&self) {
        while self.0.try_recv().is_ok() {}
    }

    /// Block until the dispatcher acks or `timeout` passes. Returns `true` if acked.
    pub fn wait(&self, timeout: Duration) -> bool {
        self.0.recv_timeout(timeout).is_ok()
    }
}

/// Create the shutdown hand-shake pair.
pub fn shutdown_channel() -> (ShutdownAck, ShutdownWait) {
    let (tx, rx) = mpsc::channel();
    (ShutdownAck(tx), ShutdownWait(rx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_ack_round_trip() {
        let (ack, wait) = shutdown_channel();
        ack.ack();
        ack.ack();
        wait.clear();
        assert!(!wait.wait(Duration::from_millis(10)));
        let ack2 = ack.clone();
        std::thread::spawn(move || ack2.ack());
        assert!(wait.wait(Duration::from_secs(2)));
    }

    #[test]
    fn send_works_from_plain_thread() {
        let (tx, mut rx) = channel();
        let sent = std::thread::spawn(move || tx.send(AgentEvent::Tray(TrayCommand::Quit)).is_ok());
        assert!(sent.join().unwrap());
        assert_eq!(rx.try_recv().unwrap(), AgentEvent::Tray(TrayCommand::Quit));
    }
}
