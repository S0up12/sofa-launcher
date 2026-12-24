//! Routes every [`AgentEvent`] to an action.
//!
//! [`decide`] is pure (event + snapshot of state -> actions) and unit-tested;
//! [`Dispatcher`] owns the state and performs the side effects. Every [`MODE_TICK`] (and
//! after each event) it also picks the input engine's [`Mode`] from what is in front:
//! a library game's process in front means [`Mode::Game`] (see [`desired_input_mode`]).

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sofa_core::i18n::{self, tr};
pub use sofa_core::ipc::PowerAction;
use sofa_core::ipc::{
    ArtChoice, ArtKind, Launcher, Nav, PowerMode, SHOWCASE_PREFIX, ToAgent, ToShell,
};
use sofa_core::library::{ArtFit, Launch, Source};
use sofa_core::settings::{CaseColor, PadStyle, Settings, ShellMode};
use sofa_input::{InputEvent, InputHandle, Mode};
use sofa_osk::{OskHandle, OskInput};

use crate::events::{
    AgentEvent, EventReceiver, EventSender, PowerEvent, ShellEvent, ShutdownAck, TrayCommand,
};
use crate::launch::LaunchGuard;
use crate::library::{GameDirs, LibraryStore, Scanned};
use crate::pipe::PipeHandle;
use crate::setup;
use crate::shell_proc::ShellProc;
use crate::sleep_timer::SleepTimer;
use crate::tray::MenuState;
use crate::tv::{self, TvControl};
use crate::win::WindowHandle;
use crate::{
    about, autostart, cleanup, client, config, diagnostics, foreground, icons, launch, library,
    overlay, overlays, padinfo, power_actions, sleep_timer, steamgriddb, update,
};

/// How often the input mode is re-evaluated from the foreground window.
pub const MODE_TICK: Duration = Duration::from_millis(400);
/// How often a launcher overlay switch checks whether its launcher has closed.
const OVERLAYS_RETRY: Duration = Duration::from_secs(10);

/// Longest the launcher waits, in front, for a launched game's window before getting out
/// of the way.
pub const LAUNCH_WAIT: Duration = Duration::from_secs(45);

/// Longest a launch is watched for its game window at all (store updates, slow launchers).
pub const GAME_START_LIMIT: Duration = Duration::from_secs(180);

/// How long a launched game must have no window left before the launcher comes back.
/// Bridges a game swapping windows (splash to main, launcher to game).
pub const GAME_GONE: Duration = Duration::from_secs(5);

/// Right after the launcher is shown, other apps reacting to the same Guide/PS press (Steam
/// focusing itself) can take the foreground; within this window the launcher takes it
/// back, at most [`SHOW_RETRIES`] times so it never fights the user for long.
pub const SHOW_GUARD: Duration = Duration::from_secs(2);
pub const SHOW_RETRIES: u8 = 3;
/// After Resume or Close game the pad must have been released this long before the game gets
/// the front, or the press counts there too; a button kept down longer than the limit does.
const RELEASED: Duration = Duration::from_millis(50);
const RELEASE_LIMIT: Duration = Duration::from_secs(3);
/// How long after a game the store clients it started are closed: they upload its saves
/// first, and the next game may need them again.
const CLIENTS_LINGER: Duration = Duration::from_secs(60);
/// First update check after start (the network may not be up at sign-in), then how often.
const UPDATE_FIRST: Duration = Duration::from_secs(120);
const UPDATE_EVERY: Duration = Duration::from_secs(24 * 3600);
/// After a failed check (offline at sign-in).
const UPDATE_RETRY: Duration = Duration::from_secs(3600);
/// Longest the agent waits for the running update setup's window (WebView2 starting cold)
/// before quitting anyway.
const UPDATE_LEAVE_LIMIT: Duration = Duration::from_secs(20);

/// Longest art search name passed on to SteamGridDB, in characters.
const SEARCH_MAX: usize = 100;

/// A side effect chosen by [`decide`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Start the shell process (it shows itself).
    StartShell,
    /// Send a message to the connected shell.
    ToShell(ToShell),
    StopShell,
    /// Stripped-mode Guide.
    MinimizeForeground,
    ToggleStripped,
    ToggleRunAtLogon,
    Power(PowerAction),
    /// Let the window thread finish suspending / shutting down.
    AckShutdown,
    /// Switch the TV off; with `ack`, release the window's suspend/shutdown wait afterwards.
    TvOff {
        ack: bool,
    },
    TvOn,
    ToggleOsk,
    /// Open the on-screen keyboard if the click that just happened was in a text field.
    CheckTextField,
    /// Open it, clear of the field between these screen heights.
    ShowOsk {
        top: i32,
        bottom: i32,
    },
    /// Feed the visible on-screen keyboard.
    Osk(OskInput),
    /// Send the library and the scanning state to the shell.
    SendLibrary,
    /// Send the controller's button style and whether the Xbox pad driver is there.
    SendPad,
    /// Start a store scan on a blocking thread.
    Rescan,
    /// Merge a finished scan, save, re-send.
    ApplyScan(Scanned),
    /// Store looked-up controller support (from [`crate::padinfo`]).
    SetNativePads(Vec<(String, bool)>),
    /// Store looked-up store blurbs (from [`crate::about`]).
    SetAbout(Vec<(String, sofa_core::library::About)>),
    /// Store fetched list icons (from [`crate::icons`]).
    SetIcons(Vec<(String, Option<std::path::PathBuf>)>),
    /// Start a game, record it as played and hide the shell; a game not installed goes
    /// to its store's install dialog instead.
    Launch {
        game_id: String,
    },
    /// Open a store client's own window.
    OpenLauncher(Launcher),
    /// Hand a game to its uninstaller.
    Uninstall {
        game_id: String,
    },
    SetFavorite {
        game_id: String,
        favorite: bool,
    },
    /// Real controller (true) or virtual Xbox pad for a library game.
    SetDirectPad {
        game_id: String,
        direct_pad: bool,
    },
    SetCaseColor {
        game_id: String,
        color: Option<CaseColor>,
    },
    SetArtFit {
        game_id: String,
        fit: Option<ArtFit>,
        disc: bool,
    },
    /// Hide or un-hide a library game.
    SetHidden {
        game_id: String,
        hidden: bool,
    },
    /// Zip the diagnostics to the Desktop.
    ExportDiagnostics,
    /// Send a Steam game's achievements to the shell.
    SendAchievements(String),
    /// Display and Controller settings back to their defaults.
    ResetSettings,
    /// Tell the shell where the diagnostics went (`None`: failed).
    DiagnosticsSaved(Option<String>),
    /// List SteamGridDB choices for the art picker (`search`: under another name; `title`:
    /// the shell's, for a game not in the library).
    FindArt {
        game_id: String,
        kind: ArtKind,
        search: Option<String>,
        title: Option<String>,
    },
    /// Change one setting from the launcher's menu, apply it, save, re-send.
    SetSetting {
        path: String,
        value: serde_json::Value,
    },
    /// Several at once (a Display preset): all or none.
    SetSettings(Vec<(String, serde_json::Value)>),
    /// Use an offered choice (`None`: back to the generated cover).
    SetArt {
        game_id: String,
        kind: ArtKind,
        id: Option<u64>,
    },
    /// Remember the picker's choices and send them to the shell.
    OfferArt {
        game_id: String,
        kind: ArtKind,
        choices: Vec<crate::steamgriddb::Choice>,
        search: Option<String>,
        game: Option<String>,
        problem: Option<String>,
    },
    /// Store downloaded art files of a game.
    StoreArt {
        game_id: String,
        files: Vec<(ArtKind, PathBuf)>,
    },
    /// Store a picked image, if it is still the latest pick for its game and kind.
    StorePick {
        game_id: String,
        kind: ArtKind,
        id: u64,
        file: PathBuf,
    },
    /// Bring up the launcher with the Guide overlay over the running game.
    ShowOverlay,
    /// Ask the running game to close.
    /// Back to the running game.
    Resume,
    CloseGame,
    /// Tell the shell the update state.
    SendUpdate,
    /// Download the available update and hand over to its setup.
    InstallUpdate,
    UpdateFound(Result<Option<update::Release>, ()>),
    UpdateReady(Result<update::Ready, String>),
    SetPowerMode(PowerMode),
    SetSleepTimer(Option<u8>),
    SwapDisplay,
    /// A setup request from the launcher (see [`crate::setup`]).
    Setup(ToAgent),
    /// Setup work finished: tell the launcher, save what it set up.
    SetupDone(crate::setup::SetupDone),
    /// Remove the tray icon and exit.
    Quit,
}

/// The state [`decide`] needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    pub mode: ShellMode,
    /// The shell process we started is alive.
    pub shell_running: bool,
    /// A shell is connected over the pipe (may have been started by someone else).
    pub shell_connected: bool,
    pub osk_visible: bool,
    /// A TV is configured with `off_on_sleep`.
    pub tv_off_on_sleep: bool,
    /// A TV is configured with `on_on_wake`.
    pub tv_on_on_wake: bool,
    /// The session is locked: the controller belongs to the PIN pad on the lock screen.
    pub locked: bool,
    /// A game launched from the launcher is running.
    pub playing: bool,
    /// The launcher is shown and in front.
    pub shell_front: bool,
}

/// Bring the launcher up: show it if it is around, otherwise start it.
fn open_shell(s: Snapshot) -> Vec<Action> {
    if s.shell_connected {
        vec![Action::ToShell(ToShell::Show)]
    } else if s.shell_running {
        // Started but not connected yet: it shows itself once up.
        vec![]
    } else {
        vec![Action::StartShell]
    }
}

/// Suspend/shutdown: the window is waiting for an ack, so every path must end in one.
/// `restart` (agent-started) keeps the TV on: the PC is back in a minute.
fn before_power_down(s: Snapshot, restart: bool) -> Vec<Action> {
    if s.tv_off_on_sleep && !restart {
        vec![Action::TvOff { ack: true }]
    } else {
        vec![Action::AckShutdown]
    }
}

/// Decide what to do about `event`. Connection bookkeeping happens in the dispatcher.
pub fn decide(event: &AgentEvent, s: Snapshot) -> Vec<Action> {
    match event {
        AgentEvent::Tray(cmd) => match cmd {
            TrayCommand::OpenShell => open_shell(s),
            TrayCommand::ToggleStripped => vec![Action::ToggleStripped],
            TrayCommand::ToggleRunAtLogon => vec![Action::ToggleRunAtLogon],
            TrayCommand::Sleep => vec![Action::Power(PowerAction::Sleep)],
            TrayCommand::Restart => vec![Action::Power(PowerAction::Restart)],
            TrayCommand::ShutDown => vec![Action::Power(PowerAction::ShutDown)],
            TrayCommand::Quit => vec![Action::StopShell, Action::Quit],
        },
        AgentEvent::Input(input) => decide_input(input, s),
        AgentEvent::Power(PowerEvent::Suspending) => before_power_down(s, false),
        AgentEvent::Power(PowerEvent::ShuttingDown { restart }) => before_power_down(s, *restart),
        // DisplayOn also covers Modern Standby wake-ups that send no resume broadcast;
        // power_on checks the TV state first, so the duplicate is harmless.
        // ResumedUnattended (wake timer, maintenance, WOL) never turns the TV on.
        AgentEvent::Power(PowerEvent::Resumed | PowerEvent::DisplayOn) if s.tv_on_on_wake => {
            vec![Action::TvOn]
        }
        AgentEvent::Shell(ShellEvent::Message(msg)) => decide_shell(msg),
        AgentEvent::StoresChanged => vec![Action::Rescan],
        AgentEvent::LibraryScanned(scanned) => vec![Action::ApplyScan(scanned.clone())],
        AgentEvent::PadsLookedUp(found) => vec![Action::SetNativePads(found.clone())],
        AgentEvent::AboutLookedUp(found) => vec![Action::SetAbout(found.clone())],
        AgentEvent::IconsFetched(found) => vec![Action::SetIcons(found.clone())],
        AgentEvent::ArtFetched { game_id, files } => vec![Action::StoreArt {
            game_id: game_id.clone(),
            files: files.clone(),
        }],
        AgentEvent::ArtPicked {
            game_id,
            kind,
            id,
            file,
        } => vec![Action::StorePick {
            game_id: game_id.clone(),
            kind: *kind,
            id: *id,
            file: file.clone(),
        }],
        AgentEvent::ArtChoices {
            game_id,
            kind,
            choices,
            search,
            game,
            problem,
        } => vec![Action::OfferArt {
            game_id: game_id.clone(),
            kind: *kind,
            choices: choices.clone(),
            search: search.clone(),
            game: game.clone(),
            problem: problem.clone(),
        }],
        AgentEvent::Setup(done) => vec![Action::SetupDone(done.clone())],
        AgentEvent::UpdateFound(found) => vec![Action::UpdateFound(found.clone())],
        AgentEvent::UpdateReady(ready) => vec![Action::UpdateReady(ready.clone())],
        AgentEvent::DiagnosticsSaved(file) => vec![Action::DiagnosticsSaved(
            file.as_ref().map(|f| f.to_string_lossy().into_owned()),
        )],
        AgentEvent::Power(_)
        | AgentEvent::ArtFillDone
        | AgentEvent::IconFillDone
        | AgentEvent::Shell(_)
        | AgentEvent::OskVisible(_)
        | AgentEvent::TvToken(_) => vec![],
        AgentEvent::TextFieldClicked { .. } if s.locked || s.osk_visible => vec![],
        AgentEvent::TextFieldClicked { top, bottom } => vec![Action::ShowOsk {
            top: *top,
            bottom: *bottom,
        }],
    }
}

/// Commands from the shell.
fn decide_shell(msg: &ToAgent) -> Vec<Action> {
    match msg {
        // Every (re)connected shell starts without data.
        ToAgent::Hello { .. } => vec![Action::SendLibrary],
        ToAgent::Launch { game_id } => vec![Action::Launch {
            game_id: game_id.clone(),
        }],
        ToAgent::Rescan => vec![Action::Rescan],
        ToAgent::ExportDiagnostics => vec![Action::ExportDiagnostics],
        ToAgent::Achievements { game_id } => vec![Action::SendAchievements(game_id.clone())],
        ToAgent::UpdateStatus => vec![Action::SendUpdate],
        ToAgent::InstallUpdate => vec![Action::InstallUpdate],
        ToAgent::ResetSettings => vec![Action::ResetSettings],
        ToAgent::SetFavorite { game_id, favorite } => vec![Action::SetFavorite {
            game_id: game_id.clone(),
            favorite: *favorite,
        }],
        ToAgent::SetDirectPad {
            game_id,
            direct_pad,
        } => vec![Action::SetDirectPad {
            game_id: game_id.clone(),
            direct_pad: *direct_pad,
        }],
        ToAgent::SetCaseColor { game_id, color } => vec![Action::SetCaseColor {
            game_id: game_id.clone(),
            color: *color,
        }],
        ToAgent::SetArtFit { game_id, fit, disc } => vec![Action::SetArtFit {
            game_id: game_id.clone(),
            fit: *fit,
            disc: *disc,
        }],
        ToAgent::Hide { game_id } => vec![Action::SetHidden {
            game_id: game_id.clone(),
            hidden: true,
        }],
        ToAgent::Unhide { game_id } => vec![Action::SetHidden {
            game_id: game_id.clone(),
            hidden: false,
        }],
        ToAgent::Uninstall { game_id } => vec![Action::Uninstall {
            game_id: game_id.clone(),
        }],
        ToAgent::OpenLauncher { launcher } => vec![Action::OpenLauncher(*launcher)],
        ToAgent::Hidden | ToAgent::Ready | ToAgent::Windowed { .. } => vec![],
        ToAgent::Resume => vec![Action::Resume],
        ToAgent::CloseGame => vec![Action::CloseGame],
        ToAgent::Power { action } => vec![Action::Power(*action)],
        ToAgent::SetPowerMode { mode } => vec![Action::SetPowerMode(*mode)],
        ToAgent::SetSleepTimer { minutes } => vec![Action::SetSleepTimer(*minutes)],
        ToAgent::SwapDisplay => vec![Action::SwapDisplay],
        ToAgent::FindArt {
            game_id,
            kind,
            search,
            title,
        } => vec![Action::FindArt {
            game_id: game_id.clone(),
            kind: *kind,
            // A name typed on the letter board: trimmed, capped, blank is none.
            search: search
                .as_deref()
                .map(|s| s.trim().chars().take(SEARCH_MAX).collect::<String>())
                .filter(|s| !s.is_empty()),
            title: title.clone(),
        }],
        ToAgent::SetArt { game_id, kind, id } => vec![Action::SetArt {
            game_id: game_id.clone(),
            kind: *kind,
            id: *id,
        }],
        ToAgent::SetupStatus
        | ToAgent::FindTvs
        | ToAgent::PairTv { .. }
        | ToAgent::SetArtKey { .. }
        | ToAgent::OpenWindowsSettings { .. } => vec![Action::Setup(msg.clone())],
        ToAgent::SetSetting { path, value } => vec![Action::SetSetting {
            path: path.clone(),
            value: value.clone(),
        }],
        ToAgent::SetSettings { changes } => vec![Action::SetSettings(changes.clone())],
    }
}

fn decide_input(input: &InputEvent, s: Snapshot) -> Vec<Action> {
    match input {
        // Nothing may open behind the lock screen (it would be waiting after unlock).
        InputEvent::Nav(_)
        | InputEvent::Button(_)
        | InputEvent::Tilt { .. }
        | InputEvent::Guide
        | InputEvent::OpenShell
        | InputEvent::ToggleKeyboard
        | InputEvent::Clicked
            if s.locked =>
        {
            vec![]
        }
        InputEvent::Guide => match s.mode {
            // Mid-game: Guide opens the overlay, and closes it again (back to the game).
            ShellMode::Full if s.playing && s.shell_front => {
                vec![Action::ToShell(ToShell::Hide)]
            }
            // Without a connected shell (closed while gaming) it is started for the menu.
            ShellMode::Full if s.playing => vec![Action::ShowOverlay],
            ShellMode::Full => open_shell(s),
            ShellMode::Stripped => vec![Action::MinimizeForeground],
        },
        // An explicit binding/combo: honour it in either mode.
        InputEvent::OpenShell => open_shell(s),
        InputEvent::ToggleKeyboard => vec![Action::ToggleOsk],
        InputEvent::Clicked if s.osk_visible => vec![],
        InputEvent::Clicked => vec![Action::CheckTextField],
        // While the keyboard is up, navigation and its buttons drive it.
        other if s.osk_visible => osk_input(other).map(Action::Osk).into_iter().collect(),
        InputEvent::Nav(nav) if s.shell_connected => {
            vec![Action::ToShell(ToShell::Nav { nav: *nav })]
        }
        // Buttons only arrive in Navigate mode, i.e. with the launcher in front: Y opens
        // settings; View, RB, X, L3 and R3 act on the focused tile / the view, which only the
        // shell knows, so they are forwarded as Nav (the shell shows the hints).
        InputEvent::Button(sofa_core::settings::Button::North) if s.shell_connected => {
            vec![Action::ToShell(ToShell::Nav { nav: Nav::Settings })]
        }
        InputEvent::Button(sofa_core::settings::Button::Back) if s.shell_connected => {
            vec![Action::ToShell(ToShell::Nav { nav: Nav::View })]
        }
        InputEvent::Button(sofa_core::settings::Button::RightShoulder) if s.shell_connected => {
            vec![Action::ToShell(ToShell::Nav {
                nav: Nav::RightShoulder,
            })]
        }
        InputEvent::Button(sofa_core::settings::Button::LeftShoulder) if s.shell_connected => {
            vec![Action::ToShell(ToShell::Nav {
                nav: Nav::LeftShoulder,
            })]
        }
        InputEvent::Button(sofa_core::settings::Button::West) if s.shell_connected => {
            vec![Action::ToShell(ToShell::Nav { nav: Nav::West })]
        }
        InputEvent::Button(sofa_core::settings::Button::LeftStick) if s.shell_connected => {
            vec![Action::ToShell(ToShell::Nav { nav: Nav::Layout })]
        }
        InputEvent::Button(sofa_core::settings::Button::RightStick) if s.shell_connected => {
            vec![Action::ToShell(ToShell::Nav { nav: Nav::Art })]
        }
        InputEvent::Button(sofa_core::settings::Button::RightTrigger) if s.shell_connected => {
            vec![Action::ToShell(ToShell::Nav { nav: Nav::Search })]
        }
        InputEvent::Button(sofa_core::settings::Button::LeftTrigger) if s.shell_connected => {
            vec![Action::ToShell(ToShell::Nav {
                nav: Nav::Installed,
            })]
        }
        InputEvent::Tilt { x, y } if s.shell_connected => {
            vec![Action::ToShell(ToShell::Tilt { x: *x, y: *y })]
        }
        InputEvent::ControllerConnected { .. } | InputEvent::ControllerDisconnected { .. }
            if s.shell_connected =>
        {
            vec![Action::SendPad]
        }
        InputEvent::Nav(_)
        | InputEvent::Button(_)
        | InputEvent::Tilt { .. }
        | InputEvent::ControllerConnected { .. }
        | InputEvent::ControllerDisconnected { .. } => vec![],
    }
}

/// Actions to run once at start-up (the agent starts at logon via the Run key). The
/// library is always rescanned so it is fresh when the shell opens.
pub fn startup_actions(settings: &Settings) -> Vec<Action> {
    let mut actions = vec![Action::Rescan];
    if settings.startup.open_shell_at_logon && settings.shell.mode == ShellMode::Full {
        actions.push(Action::StartShell);
    }
    actions
}

/// Flip Full <-> Stripped; returns the new mode.
pub fn toggle_mode(settings: &mut Settings) -> ShellMode {
    settings.shell.mode = match settings.shell.mode {
        ShellMode::Full => ShellMode::Stripped,
        ShellMode::Stripped => ShellMode::Full,
    };
    settings.shell.mode
}

/// What is in front, as far as the input mode is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Focus {
    pub osk_visible: bool,
    /// The sofa shell owns the foreground window.
    pub shell_focused: bool,
    /// The foreground process runs from an installed library game's folder (primary
    /// signal; works for windowed and borderless games).
    pub library_game: bool,
    /// Some other full-screen window is in front (fallback heuristic for games outside
    /// the library; browsers and system UI excluded).
    pub fullscreen_app: bool,
    /// Steam's overlay is open over that game: it is used with the controller mouse.
    pub steam_overlay: bool,
}

/// Input engine mode for the current focus.
pub fn desired_input_mode(f: Focus, console_selector: bool) -> Mode {
    if f.osk_visible || (f.shell_focused && console_selector) {
        Mode::Navigate
    } else if f.shell_focused {
        Mode::Desktop
    } else if (f.library_game || f.fullscreen_app) && !f.steam_overlay {
        Mode::Game
    } else {
        Mode::Desktop
    }
}

/// Mapping from input events to keyboard commands while the OSK is up:
/// A types, B closes, X backspace, Y space, LS shift, Start enter, Back symbols.
pub fn osk_input(event: &InputEvent) -> Option<OskInput> {
    use sofa_core::settings::Button;
    Some(match event {
        InputEvent::Nav(Nav::Up) => OskInput::Up,
        InputEvent::Nav(Nav::Down) => OskInput::Down,
        InputEvent::Nav(Nav::Left) => OskInput::Left,
        InputEvent::Nav(Nav::Right) => OskInput::Right,
        InputEvent::Nav(Nav::Accept) => OskInput::Press,
        InputEvent::Nav(Nav::Back) => OskInput::Close,
        InputEvent::Nav(Nav::Menu) => OskInput::Enter,
        InputEvent::Button(Button::West) => OskInput::Backspace,
        InputEvent::Button(Button::North) => OskInput::Space,
        InputEvent::Button(Button::LeftStick) => OskInput::Shift,
        InputEvent::Button(Button::Back) => OskInput::Symbols,
        _ => return None,
    })
}

/// A game launched from the launcher, from the launch until its last window is gone: the
/// one owner of "the launcher is behind the game". However the launcher got hidden (by the
/// session, by the user, by the game taking the foreground) and whatever happened in between
/// (Guide to the launcher and back), it comes back in front when the session ends.
#[derive(Debug, Clone, Copy)]
struct GameSession {
    /// When the game was launched (the [`GAME_START_LIMIT`] clock).
    started: Instant,
    /// Since when the launcher has waited in front uninterrupted (the [`LAUNCH_WAIT`] clock).
    waiting_since: Instant,
    /// A game window has been up: the game is running, no longer starting.
    running: bool,
    /// When the first game window came up (the playtime clock).
    running_since: Option<Instant>,
    /// Since when the running game has had no window (the [`GAME_GONE`] clock).
    gone_since: Option<Instant>,
}

/// What a tick sees, for [`GameSession::tick`].
#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    /// A library game's window is up (once running, minimised ones count too).
    game_window: bool,
    /// A process from the game folders still runs (only looked at while no game window is).
    game_process: bool,
    shell_shown: bool,
    /// Shown and in front.
    shell_focused: bool,
    /// Another window lies over the focused launcher (a game's own launcher, a store dialog).
    window_over_shell: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionStep {
    Wait,
    /// The game window is up while the launcher is in front: put the game in front, the
    /// launcher stays behind it as the backdrop.
    Front,
    /// Hide the launcher: it waited too long for a game window.
    Hide,
    /// Give the window over the launcher the foreground, so the pad drives it.
    Raise,
    /// The game is gone: bring the launcher back.
    End,
    /// No game window within [`GAME_START_LIMIT`]: stop waiting.
    GiveUp,
}

impl GameSession {
    /// Time played: from the first game window until it went (the [`GAME_GONE`] wait
    /// excluded). Zero if no game window came up.
    fn played(&self, now: Instant) -> Duration {
        let Some(since) = self.running_since else {
            return Duration::ZERO;
        };
        let until = self.gone_since.unwrap_or(now);
        until.saturating_duration_since(since)
    }

    fn new(now: Instant) -> Self {
        Self {
            started: now,
            waiting_since: now,
            running: false,
            running_since: None,
            gone_since: None,
        }
    }

    fn tick(&mut self, now: Instant, seen: Seen) -> SessionStep {
        if self.running {
            if seen.game_window {
                self.gone_since = None;
                return SessionStep::Wait;
            }
            let gone = *self.gone_since.get_or_insert(now);
            // The bridge is for window swaps, which keep a game process running. With none
            // left the game is gone: no wait, so the disc stops as the game does.
            // ponytail: a game that restarts itself through its store client (old process
            // gone before the new one starts) ends the session early.
            if seen.game_process && now.duration_since(gone) < GAME_GONE {
                return SessionStep::Wait;
            }
            tracing::info!("game exited; showing the launcher");
            return SessionStep::End;
        }
        if seen.game_window {
            self.running = true;
            self.running_since = Some(now);
            if !seen.shell_shown {
                tracing::info!("game window is up");
                return SessionStep::Wait;
            }
            tracing::info!("game window is up; the launcher steps behind it");
            return SessionStep::Front;
        }
        if now.duration_since(self.started) >= GAME_START_LIMIT {
            tracing::info!("no game window after {GAME_START_LIMIT:?}; session over");
            return SessionStep::GiveUp;
        }
        // While another window is in front, the user sees it already: the clock restarts.
        if !seen.shell_focused || seen.window_over_shell {
            self.waiting_since = now;
            return if seen.window_over_shell {
                SessionStep::Raise
            } else {
                SessionStep::Wait
            };
        }
        if now.duration_since(self.waiting_since) < LAUNCH_WAIT {
            return SessionStep::Wait;
        }
        // A store dialog (login, update) behind the launcher must not stay out of sight.
        tracing::info!("no game window after {LAUNCH_WAIT:?}; hiding the launcher");
        self.waiting_since = now;
        SessionStep::Hide
    }
}

/// Engines started in `main`. Each is optional: the agent keeps running without them.
pub struct Engines {
    pub input: Option<InputHandle>,
    pub osk: Option<OskHandle>,
    pub tv: Option<TvControl>,
}

/// Owns agent state and performs actions. Runs as one task on the tokio runtime.
pub struct Dispatcher {
    settings: Settings,
    settings_path: Option<PathBuf>,
    library: LibraryStore,
    /// Install folders of installed library games; refreshed on every library change.
    game_dirs: GameDirs,
    /// The subset of `game_dirs` whose games get the virtual Xbox pad.
    virtual_pad_dirs: GameDirs,
    /// The virtual Xbox pad was asked for (a game from `virtual_pad_dirs` is running).
    virtual_pad: bool,
    /// Steam's overlay over the game in front: the controller mouse works in it.
    steam_overlay: overlay::SteamOverlay,
    /// When to apply a launcher overlay switch that waits for its launcher to close.
    overlays_retry: Option<Instant>,
    /// A store scan is running (one at a time); mirrored to the shell as
    /// `ToShell::Scanning`.
    scanning: bool,
    /// A controller-support lookup is running (one at a time).
    pad_lookup: bool,
    /// A store-blurb lookup is running (one at a time).
    about_lookup: bool,
    /// Games without a blurb were asked for again (once per agent run).
    about_retried: bool,
    /// A SteamGridDB art fill is running (one at a time).
    art_fill: bool,
    /// A list-icon fill is running (one at a time).
    icon_fill: bool,
    /// The art picker's latest choices per kind, for one game (game, kind, choices): a
    /// `SetArt` may only pick these, so the shell never names a download URL. Per kind,
    /// because answers for the picker's kinds can arrive in any order.
    art_offer: Vec<(String, ArtKind, Vec<crate::steamgriddb::Choice>)>,
    /// The latest `SetArt` per game and kind (`None`: cleared). Picks download side by
    /// side, so an earlier, slower one must not land over a later choice.
    art_wanted: HashMap<(String, ArtKind), Option<u64>>,
    /// Drops a repeated Launch of the same game (key repeat, double click).
    launch_guard: LaunchGuard,
    /// The game launched from the launcher, until it is gone.
    session: Option<GameSession>,
    /// The store client the user was sent to from the launcher, until they are done there.
    client: Option<client::ClientSession>,
    /// Title of the game `session` follows (shown in the overlay).
    /// The library id of the game the current session launched.
    session_game: Option<String>,
    /// Store clients that were not running before the launch: if they run after the game,
    /// it started them, and they are closed.
    close_after_game: Vec<sofa_core::library::Source>,
    /// When to close them ([`CLIENTS_LINGER`] after the game).
    close_clients_at: Option<Instant>,
    /// Since when the launcher was shown, and re-shows left ([`SHOW_GUARD`]).
    show_guard: Option<(Instant, u8)>,
    shell: ShellProc,
    shell_connected: bool,
    /// The shell was closed to free memory for this game session (once per session: a shell
    /// started again by Guide stays until the game ends).
    shell_freed: bool,
    /// The menu's choice (close the game, or back to it) that waits for the pad's buttons.
    leaving: Option<Leaving>,
    /// This session's game minimises when the Guide menu takes the front.
    minimizes: bool,
    /// Show the shell once it says hello; `true`: with the Guide overlay.
    reveal: Option<bool>,
    /// A game that ended with no shell connected: the next one puts its disc back.
    returned: Option<String>,
    /// Dark screen while the launcher starts again after a game.
    cover: Option<crate::cover::Cover>,
    /// The same while the Guide menu's shell starts, if the game minimises meanwhile.
    menu_cover: Option<crate::cover::Cover>,
    sleep_timer: SleepTimer,
    /// The game window `cover` waits for.
    covered: isize,
    /// A newer release found by the last update check.
    update: Option<update::Release>,
    /// Its setup is being downloaded.
    update_busy: bool,
    /// Why the last download failed.
    update_problem: Option<String>,
    /// When to look for updates next.
    update_next: Instant,
    /// A downloaded setup waiting for the game to end.
    update_setup: Option<update::Ready>,
    /// The update setup started then: the agent quits once its window shows.
    update_leaving: Option<(Instant, std::process::Child)>,
    /// Pid the connected shell reported in its Hello (may differ from `shell`'s child,
    /// e.g. a dev shell); cleared on disconnect.
    connected_shell_pid: Option<u32>,
    /// The launcher was last asked to show (and has not reported or been told to hide since).
    /// Guards against a hidden launcher window that Windows still reports as foreground.
    shell_shown: bool,
    /// The launcher is in a window: other windows can be in front beside it.
    shell_windowed: bool,
    osk_visible: bool,
    /// Session locked (WTS lock/unlock): the agent leaves the controller alone.
    locked: bool,
    /// Button glyphs of the last connected pad.
    pad_style: PadStyle,
    /// Controllers connected now.
    pads: u32,
    pipe: PipeHandle,
    window: WindowHandle,
    shutdown_ack: ShutdownAck,
    events: EventSender,
    engines: Engines,
}

impl Dispatcher {
    #[allow(clippy::too_many_arguments, reason = "plain wiring from main")]
    pub fn new(
        settings: Settings,
        settings_path: Option<PathBuf>,
        library: LibraryStore,
        shell: ShellProc,
        pipe: PipeHandle,
        window: WindowHandle,
        shutdown_ack: ShutdownAck,
        events: EventSender,
        engines: Engines,
    ) -> Self {
        Self {
            settings,
            settings_path,
            game_dirs: library.game_dirs(),
            virtual_pad_dirs: library.virtual_pad_dirs(),
            virtual_pad: false,
            steam_overlay: overlay::SteamOverlay::default(),
            overlays_retry: None,
            library,
            scanning: false,
            pad_lookup: false,
            about_lookup: false,
            about_retried: false,
            art_fill: false,
            icon_fill: false,
            art_offer: Vec::new(),
            art_wanted: HashMap::new(),
            launch_guard: LaunchGuard::default(),
            session: None,
            client: None,
            session_game: None,
            close_after_game: Vec::new(),
            close_clients_at: None,
            show_guard: None,
            shell,
            shell_connected: false,
            shell_freed: false,
            leaving: None,
            minimizes: false,
            reveal: None,
            returned: None,
            cover: None,
            menu_cover: None,
            sleep_timer: SleepTimer::default(),
            covered: 0,
            update: None,
            update_busy: false,
            update_problem: None,
            update_setup: None,
            update_leaving: None,
            update_next: Instant::now()
                + if std::env::var_os(update::FROM_ENV).is_some() {
                    Duration::ZERO
                } else {
                    UPDATE_FIRST
                },
            connected_shell_pid: None,
            shell_shown: false,
            shell_windowed: false,
            osk_visible: false,
            locked: false,
            pad_style: PadStyle::Xbox,
            pads: 0,
            pipe,
            window,
            shutdown_ack,
            events,
            engines,
        }
    }

    /// Handle events until Quit or until every sender is gone; then close the window.
    pub async fn run(mut self, mut events: EventReceiver) {
        // A previous run may have died while the taskbar was hidden.
        foreground::set_taskbar_hidden(false);
        for action in startup_actions(&self.settings) {
            let _ = self.perform(action);
        }
        self.keep_tv_warm();
        self.apply_overlays(&cleanup::not_running());
        // Booted or signed in just now: no resume event will switch the TV on.
        if self.snapshot().tv_on_on_wake && crate::tv::just_signed_in() {
            tracing::info!("just signed in: switching the TV on");
            let _ = self.perform(Action::TvOn);
        }
        let mut tick = tokio::time::interval(MODE_TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                event = events.recv() => {
                    let Some(event) = event else { break };
                    if self.handle(event).is_break() {
                        break;
                    }
                    self.check_leaving();
                    self.refresh_input_mode();
                }
                _ = tokio::time::sleep(Duration::from_millis(10)), if self.leaving.is_some() => {
                    self.check_leaving();
                }
                _ = tick.tick() => {
                    if self.check_update().is_break() {
                        break;
                    }
                    self.check_show_guard();
                    self.check_session();
                    self.check_client();
                    self.check_leftover_clients();
                    self.check_overlays();
                    self.check_sleep_timer();
                    self.refresh_input_mode();
                }
            }
        }
        // Exit must not hang on a stuck input thread or shell: the joins run on a blocking
        // thread (which main's `shutdown_timeout` bounds) and the window quits right away.
        // Spawned before the quit so the runtime is not shutting down yet.
        let mut shell = self.shell;
        let input = self.engines.input.take();
        tokio::task::spawn_blocking(move || {
            shell.stop();
            if let Some(input) = input {
                input.shutdown();
            }
        });
        foreground::set_taskbar_hidden(false);
        foreground::unpark_cursor();
        self.window.quit();
    }

    fn snapshot(&mut self) -> Snapshot {
        let tv = self
            .settings
            .tv
            .as_ref()
            .filter(|_| self.engines.tv.is_some());
        Snapshot {
            mode: self.settings.shell.mode,
            shell_running: self.shell.is_running(),
            shell_connected: self.shell_connected,
            // In pointer mode the keyboard takes clicks, not the pad's buttons.
            osk_visible: self.osk_visible && !self.settings.input.osk_pointer,
            tv_off_on_sleep: tv.is_some_and(|t| t.off_on_sleep),
            tv_on_on_wake: tv.is_some_and(|t| t.on_on_wake),
            locked: self.locked,
            playing: self.session.is_some_and(|s| s.running),
            shell_front: self.shell_focused(),
        }
    }

    fn handle(&mut self, event: AgentEvent) -> ControlFlow<()> {
        tracing::debug!(?event, "event");
        self.observe(&event);
        let actions = decide(&event, self.snapshot());
        for action in actions {
            self.perform(action)?;
        }
        ControlFlow::Continue(())
    }

    /// Bookkeeping and logging that is not an action.
    fn observe(&mut self, event: &AgentEvent) {
        // Asleep already, or back to the game from the warning: somebody is there.
        let answered = matches!(
            event,
            AgentEvent::Input(InputEvent::Guide)
                | AgentEvent::Shell(ShellEvent::Message(ToAgent::Resume))
        ) && self.sleep_timer.warned();
        if (answered || matches!(event, AgentEvent::Power(PowerEvent::Suspending)))
            && self.sleep_timer.stop()
        {
            tracing::info!("sleep timer stopped");
        }
        match event {
            AgentEvent::Shell(ShellEvent::Connected) => self.shell_connected = true,
            AgentEvent::Shell(ShellEvent::Disconnected) => {
                self.shell_connected = false;
                self.shell_windowed = false;
                self.connected_shell_pid = None;
                self.shell_shown = false;
            }
            AgentEvent::Shell(ShellEvent::Message(msg)) => match msg {
                ToAgent::Hello { version, pid } => {
                    tracing::info!(pid, "shell {version} says hello");
                    self.connected_shell_pid = (*pid != 0).then_some(*pid);
                }
                ToAgent::Launch { game_id } => tracing::info!(game_id, "launch requested"),
                ToAgent::Hidden => {
                    tracing::info!("shell hidden");
                    self.shell_shown = false;
                    if self.session.is_some_and(|s| s.running) {
                        self.front_game();
                    } else {
                        foreground::unpark_cursor();
                    }
                }
                ToAgent::Windowed { on } => {
                    tracing::info!(on, "launcher windowed");
                    self.shell_windowed = *on;
                }
                ToAgent::Ready => {
                    tracing::info!("launcher drawn");
                    self.cover = None;
                }
                ToAgent::Rescan => tracing::info!("rescan requested"),
                ToAgent::ExportDiagnostics => tracing::info!("diagnostics export requested"),
                ToAgent::Achievements { .. } => {}
                ToAgent::UpdateStatus => {}
                ToAgent::InstallUpdate => tracing::info!("update install requested"),
                ToAgent::ResetSettings => tracing::info!("settings reset requested"),
                ToAgent::SetFavorite { game_id, favorite } => {
                    tracing::info!(game_id, favorite, "favourite changed");
                }
                ToAgent::SetDirectPad {
                    game_id,
                    direct_pad,
                } => tracing::info!(game_id, direct_pad, "controller choice requested"),
                ToAgent::SetCaseColor { game_id, color } => {
                    tracing::info!(game_id, ?color, "case colour requested");
                }
                ToAgent::SetArtFit { game_id, fit, disc } => {
                    tracing::info!(game_id, ?fit, disc, "art fit requested");
                }
                ToAgent::Hide { game_id } => tracing::info!(game_id, "hide requested"),
                ToAgent::Unhide { game_id } => tracing::info!(game_id, "unhide requested"),
                ToAgent::Uninstall { game_id } => tracing::info!(game_id, "uninstall requested"),
                ToAgent::OpenLauncher { launcher } => {
                    tracing::info!(?launcher, "launcher requested");
                }
                ToAgent::Resume => tracing::info!("back to the game requested"),
                ToAgent::CloseGame => tracing::info!("close game requested"),
                ToAgent::Power { action } => tracing::info!(?action, "power requested"),
                ToAgent::SetSleepTimer { .. } => {}
                ToAgent::SetPowerMode { mode } => tracing::info!(?mode, "power mode requested"),
                ToAgent::SwapDisplay => tracing::info!("display swap requested"),
                ToAgent::FindArt {
                    game_id,
                    kind,
                    search,
                    ..
                } => {
                    tracing::info!(game_id, ?kind, search, "art choices requested");
                }
                ToAgent::SetArt { game_id, kind, id } => {
                    tracing::info!(game_id, ?kind, id, "art picked");
                }
                ToAgent::SetSetting { path, value } => {
                    tracing::info!(path, %value, "setting changed");
                }
                ToAgent::SetSettings { changes } => {
                    tracing::info!(count = changes.len(), "settings changed");
                }
                // The key in SetArtKey is a redacting Secret.
                setup @ (ToAgent::SetupStatus
                | ToAgent::FindTvs
                | ToAgent::PairTv { .. }
                | ToAgent::SetArtKey { .. }
                | ToAgent::OpenWindowsSettings { .. }) => tracing::info!(?setup, "setup"),
            },
            AgentEvent::LibraryScanned(_) => self.scanning = false,
            AgentEvent::ArtFillDone => self.art_fill = false,
            AgentEvent::IconFillDone => self.icon_fill = false,
            AgentEvent::Setup(_) => {}
            AgentEvent::PadsLookedUp(_)
            | AgentEvent::AboutLookedUp(_)
            | AgentEvent::StoresChanged
            | AgentEvent::ArtFetched { .. }
            | AgentEvent::IconsFetched(_)
            | AgentEvent::ArtPicked { .. }
            | AgentEvent::DiagnosticsSaved(_)
            | AgentEvent::UpdateFound(_)
            | AgentEvent::UpdateReady(_)
            | AgentEvent::TextFieldClicked { .. }
            | AgentEvent::ArtChoices { .. } => {}
            AgentEvent::Power(power) => {
                tracing::info!(?power, "power event");
                match power {
                    PowerEvent::Locked => self.locked = true,
                    PowerEvent::Unlocked => self.locked = false,
                    _ => {}
                }
                self.refresh_input_mode();
            }
            AgentEvent::OskVisible(visible) => self.osk_visible = *visible,
            AgentEvent::TvToken(token) => self.remember_tv_token(&token.0),
            AgentEvent::Input(InputEvent::ControllerConnected { name }) => {
                tracing::info!(name, "controller connected");
                self.pad_style = PadStyle::from_name(name);
                self.pads += 1;
            }
            AgentEvent::Input(InputEvent::ControllerDisconnected { name }) => {
                tracing::info!(name, "controller disconnected");
                self.pads = self.pads.saturating_sub(1);
            }
            AgentEvent::Input(_) | AgentEvent::Tray(_) => {}
        }
    }

    /// Missing art is filled in once per game, from the chosen art source (SteamGridDB
    /// needs a key).
    fn fill_art(&mut self) {
        let missing = self.library.art_lookups(self.settings.ui.show_uninstalled);
        if let Some(dir) = self.library.data_dir()
            && !self.art_fill
            && !missing.is_empty()
        {
            self.art_fill = true;
            steamgriddb::fill(
                dir.to_path_buf(),
                missing,
                self.settings.ui.art_source,
                self.events.clone(),
            );
        }
        let missing = self.library.icon_lookups(self.settings.ui.show_uninstalled);
        if let Some(dir) = self.library.data_dir()
            && !self.icon_fill
            && !missing.is_empty()
        {
            self.icon_fill = true;
            icons::fill(
                dir.to_path_buf(),
                missing,
                self.settings.ui.art_source,
                self.events.clone(),
            );
        }
    }

    fn send_setup_status(&self) {
        let art_key = self
            .library
            .data_dir()
            .is_some_and(|dir| steamgriddb::key(dir).is_some());
        self.pipe.send(ToShell::SetupStatus {
            art_key,
            logon_service: setup::logon_service_installed(),
        });
    }

    fn setup(&mut self, msg: ToAgent) {
        match msg {
            ToAgent::SetupStatus => self.send_setup_status(),
            ToAgent::FindTvs => setup::find_tvs(self.events.clone()),
            ToAgent::PairTv { ip, mac } => setup::pair_tv(ip, mac, self.events.clone()),
            ToAgent::SetArtKey { key } => setup::save_art_key(
                self.library.data_dir().map(Path::to_path_buf),
                key,
                self.events.clone(),
            ),
            ToAgent::OpenWindowsSettings { page } => setup::open_windows_settings(page),
            _ => {}
        }
    }

    /// Only for a TV that is switched off with the PC.
    fn keep_tv_warm(&mut self) {
        if self.snapshot().tv_off_on_sleep
            && let Some(tv) = &self.engines.tv
        {
            tv.keep_warm(self.events.clone());
        }
    }

    fn setup_done(&mut self, done: setup::SetupDone) {
        match done {
            setup::SetupDone::Tvs(tvs) => self.pipe.send(ToShell::Tvs { tvs }),
            setup::SetupDone::TvPaired(Ok(tv)) => {
                tracing::info!(ip = tv.ip, "TV paired");
                self.engines.tv = tv::TvControl::from_settings(&tv)
                    .inspect_err(|e| tracing::error!("TV control disabled: {e:#}"))
                    .ok();
                self.settings.tv = Some(tv);
                self.keep_tv_warm();
                config::save(&self.settings, self.settings_path.as_deref());
                self.send_settings();
                self.pipe.send(ToShell::TvPaired { problem: None });
            }
            setup::SetupDone::TvPaired(Err(problem)) => {
                self.pipe.send(ToShell::TvPaired {
                    problem: Some(problem),
                });
            }
            setup::SetupDone::ArtKey(result) => {
                let saved = result.is_ok();
                self.pipe.send(ToShell::ArtKeySaved {
                    problem: result.err(),
                });
                if saved {
                    self.send_setup_status();
                    self.fill_art();
                }
            }
        }
    }

    /// Persist a new TV pairing token (Samsung 2018+ issues one on the first Allow).
    fn remember_tv_token(&mut self, token: &str) {
        if let Some(tv) = self.settings.tv.as_mut()
            && tv.token.as_deref() != Some(token)
        {
            tv.token = Some(token.to_owned());
            tracing::info!("saved new TV pairing token");
            config::save(&self.settings, self.settings_path.as_deref());
        }
    }

    /// Point the input engine at whatever is in front now (cheap; called often).
    fn refresh_input_mode(&mut self) {
        let Some(input) = &self.engines.input else {
            return;
        };
        // Shown with nothing over it counts too: something can hold the foreground without a
        // window on top (a crashed game's leftovers), and pad navigation reaches the launcher
        // over the pipe without needing focus. Not with a store client up: that may be on
        // another display, and needs the controller mouse there.
        let client_up = self.client.as_ref().is_some_and(|c| c.is_up());
        let shell_focused = self.shell_focused()
            || (self.shell_shown
                && !self.shell_windowed
                && self.shell_connected
                && !client_up
                && self.window_over_shell().is_none());
        let front_exe = (!shell_focused && !self.game_dirs.is_empty())
            .then(sofa_input::foreground_exe_path)
            .flatten();
        let library_game = front_exe
            .as_ref()
            .is_some_and(|exe| self.game_dirs.contains(exe));
        // Plugged in when such a game comes to the front, kept until its last window closes
        // (Guide to the launcher must not unplug the game's controller).
        let virtual_pad = front_exe
            .as_ref()
            .is_some_and(|exe| self.virtual_pad_dirs.contains(exe))
            || (self.virtual_pad
                && (self.session.is_some_and(|s| !s.running)
                    || sofa_input::visible_window_exe_paths(true)
                        .iter()
                        .any(|exe| self.virtual_pad_dirs.contains(exe))));
        if virtual_pad != self.virtual_pad {
            tracing::info!(virtual_pad, "virtual Xbox pad");
            self.virtual_pad = virtual_pad;
            input.set_virtual_pad(virtual_pad);
        }
        let fullscreen_app =
            !shell_focused && !library_game && sofa_input::foreground_is_fullscreen();
        let focus = Focus {
            osk_visible: self.osk_visible,
            shell_focused,
            library_game,
            fullscreen_app,
            // Only read with a game in front.
            steam_overlay: (library_game || fullscreen_app) && self.steam_overlay.is_open(),
        };
        let mode = if self.locked {
            Mode::Paused
        } else if self.osk_visible && self.settings.input.osk_pointer {
            // The keyboard is typed on with the pointer, over a game too.
            Mode::Desktop
        } else {
            desired_input_mode(focus, self.settings.shell.console_selector)
        };
        if input.mode() != mode {
            tracing::debug!(?mode, ?focus, "input mode");
            input.set_mode(mode);
        }
    }

    fn send_overlay(&self) {
        self.pipe.send(ToShell::Overlay {
            game: self
                .session_game
                .as_deref()
                .and_then(|id| self.library.title_of(id)),
            power_mode: overlay::power_mode(),
            disc: self.session_game.clone(),
            minimized: self.minimizes,
            sleep_in: (self.sleep_timer.left(Instant::now()))
                .map(|left| left.as_secs_f32().ceil() as u32),
        });
    }

    /// The launcher is shown and in front.
    fn shell_focused(&self) -> bool {
        self.shell_shown
            && foreground::is_shell_pid(
                foreground::foreground_pid(),
                self.shell.pid(),
                self.connected_shell_pid,
            )
    }

    fn window_over_shell(&self) -> Option<windows::Win32::Foundation::HWND> {
        let shell: Vec<u32> = [self.shell.pid(), self.connected_shell_pid]
            .into_iter()
            .flatten()
            .collect();
        foreground::window_over_shell(&shell, &[std::process::id()])
    }

    /// Whether any window (minimised ones too with `include_minimized`) belongs to an
    /// installed library game.
    fn game_window_up(&self, include_minimized: bool) -> bool {
        !self.game_dirs.is_empty()
            && sofa_input::visible_window_exe_paths(include_minimized)
                .iter()
                .any(|exe| self.game_dirs.contains(exe))
    }

    /// A process runs from a library game's folder. Only while a game window is missing: it
    /// lists every process.
    fn game_process_up(&self) -> bool {
        crate::cleanup::processes()
            .iter()
            .any(|(_, exe)| self.game_dirs.contains(Path::new(exe)))
    }

    fn menu_state(&self) -> MenuState {
        Self::initial_menu_state(&self.settings)
    }

    /// The library changed: refresh the install-folder cache and tell the shell.
    fn library_changed(&mut self) {
        self.game_dirs = self.library.game_dirs();
        self.virtual_pad_dirs = self.library.virtual_pad_dirs();
        self.send_library();
    }

    fn send_update(&self) {
        if self.shell_connected {
            self.pipe.send(ToShell::Update {
                current: env!("CARGO_PKG_VERSION").into(),
                available: self.update.as_ref().map(|r| r.version.clone()),
                busy: self.update_busy,
                problem: self.update_problem.clone(),
            });
        }
    }

    /// Start the update setup; the agent quits once its window is up ([`Self::check_update`]).
    fn start_update_setup(&mut self, ready: &update::Ready) {
        match update::hand_off(ready) {
            Ok(child) => {
                foreground::allow_set_foreground(child.id());
                self.update_leaving = Some((Instant::now(), child));
            }
            Err(e) => {
                tracing::warn!("update setup did not start: {e:#}");
                self.update_failed(tr("The setup did not start"));
            }
        }
    }

    fn update_failed(&mut self, problem: &str) {
        self.update_busy = false;
        self.update_problem = Some(problem.into());
        self.send_update();
    }

    /// Per tick: quit for a started update setup, start one that waited for a game, and look
    /// for updates when it is time and no game runs.
    fn check_update(&mut self) -> ControlFlow<()> {
        if let Some((since, child)) = &mut self.update_leaving {
            // A setup that died must not take sofa with it.
            if !matches!(child.try_wait(), Ok(None)) {
                tracing::warn!("update setup ended before its window showed");
                self.update_leaving = None;
                self.update_failed(tr("The setup closed early, see the log"));
                return ControlFlow::Continue(());
            }
            // The installer stops every sofa-agent with its process tree: be gone before
            // that, so the setup is no longer in our tree. Waiting for its window keeps the
            // desktop from showing between the launcher and the setup.
            if update::setup_shown(child.id()) || since.elapsed() > UPDATE_LEAVE_LIMIT {
                tracing::info!("quitting for the update");
                let _ = self.perform(Action::StopShell);
                return ControlFlow::Break(());
            }
            return ControlFlow::Continue(());
        }
        let playing = self.snapshot().playing;
        if !playing && let Some(setup) = self.update_setup.take() {
            self.start_update_setup(&setup);
            return ControlFlow::Continue(());
        }
        let now = Instant::now();
        if now >= self.update_next && update::enabled() && !playing {
            // Pushed to a day once the check succeeds.
            self.update_next = now + UPDATE_RETRY;
            update::check(self.events.clone());
        }
        ControlFlow::Continue(())
    }

    fn send_pad(&self) {
        self.pipe.send(ToShell::Pad {
            style: self.pad_style,
            vigem_missing: !sofa_input::driver_installed(),
            connected: self.pads > 0,
        });
    }

    fn send_settings(&self) {
        if self.shell_connected {
            self.pipe.send(ToShell::Settings {
                settings: self.settings.for_shell(),
            });
        }
    }

    /// Take `new` settings from the launcher's menu: apply what changed, save.
    /// Console selector and TV switches are read live, so they need nothing here.
    fn apply_settings(&mut self, new: Settings) {
        let old = std::mem::replace(&mut self.settings, new);
        i18n::set_dutch(self.settings.ui.language.is_dutch());
        if old.input != self.settings.input
            && let Some(input) = &self.engines.input
        {
            input.update_settings(self.settings.input.clone());
        }
        let logon = self.settings.startup.run_at_logon;
        if logon != old.startup.run_at_logon {
            let result = if logon {
                autostart::enable()
            } else {
                autostart::disable()
            };
            if let Err(e) = result {
                tracing::error!("changing run at logon: {e:#}");
                self.settings.startup.run_at_logon = !logon;
            }
        }
        if old.shell.overlays_off != self.settings.shell.overlays_off {
            self.apply_overlays(&cleanup::not_running());
        }
        config::save(&self.settings, self.settings_path.as_deref());
        self.window.set_menu_state(self.menu_state());
    }

    /// Other launchers' overlays as their switches say, as far as `closed` (the store
    /// clients not running) allows.
    fn apply_overlays(&mut self, closed: &[Source]) {
        if let Some(dir) = self.library.data_dir() {
            let waiting = overlays::apply(&self.settings.shell.overlays_off, closed, dir);
            self.overlays_retry = waiting.then(|| Instant::now() + OVERLAYS_RETRY);
        }
    }

    /// A launcher overlay switch waits for its launcher to close: try again now and then.
    fn check_overlays(&mut self) {
        if self.overlays_retry.is_some_and(|at| Instant::now() >= at) {
            self.apply_overlays(&cleanup::not_running());
        }
    }

    /// The sleep timer runs with the game: without one there is no Guide menu to warn in.
    fn check_sleep_timer(&mut self) {
        if !self.session.is_some_and(|s| s.running) {
            if self.sleep_timer.stop() {
                tracing::info!("sleep timer stopped: no game");
            }
            return;
        }
        match self.sleep_timer.tick(Instant::now()) {
            sleep_timer::Step::Wait => {}
            sleep_timer::Step::Warn => {
                tracing::info!("sleep timer: asleep in a minute");
                let _ = self.perform(Action::ShowOverlay);
            }
            sleep_timer::Step::Sleep => {
                let _ = self.perform(Action::Power(PowerAction::Sleep));
            }
        }
    }

    fn send_library(&self) {
        if self.shell_connected {
            self.pipe.send(self.library.message());
        }
    }

    fn send_launchers(&self) {
        if self.shell_connected {
            self.pipe.send(ToShell::Launchers {
                launchers: sofa_core::library::clients::installed(),
            });
        }
    }

    fn send_scanning(&self) {
        if self.shell_connected {
            self.pipe.send(ToShell::Scanning {
                active: self.scanning,
            });
        }
    }

    fn launch_game(&mut self, game_id: &str) {
        let Some(launch) = self.library.launch_of(game_id) else {
            tracing::warn!(game_id, "launch: unknown game");
            return;
        };
        if !self.launch_guard.allow(game_id, Instant::now()) {
            tracing::info!(game_id, "launch: repeated request ignored");
            return;
        }
        if let Some(game) = self.library.game(game_id)
            && !game.installed
        {
            let dialog = steam_dialog(game.source);
            let result = match install_launch(game) {
                Some(install) => launch::start(&install),
                None => Err(anyhow::anyhow!("its store cannot be asked to install it")),
            };
            self.hand_off(game_id, "install", result, dialog);
            return;
        }
        // Checked before the launch, while the store clients are not up yet. One still there
        // from the previous game stays ours to close (this game may need it too).
        let closed = cleanup::not_running();
        // A store client that saves its settings on exit is closed now: its overlay switch
        // can be applied before the game starts it.
        self.apply_overlays(&closed);
        for source in closed {
            if !self.close_after_game.contains(&source) {
                self.close_after_game.push(source);
            }
        }
        self.close_clients_at = None;
        // Plugged in (and the real pad hidden) before the game starts: HidHide only blocks
        // opens made after it, and the game opens its controllers early.
        if self.library.wants_virtual_pad(game_id)
            && !self.virtual_pad
            && let Some(input) = &self.engines.input
        {
            tracing::info!(virtual_pad = true, "virtual Xbox pad (launch)");
            self.virtual_pad = true;
            input.set_virtual_pad(true);
        }
        if let Err(e) = launch::start(&launch) {
            tracing::error!(game_id, "launch failed: {e:#}");
            return;
        }
        tracing::info!(game_id, "game launched");
        self.library.mark_played(game_id, library::unix_now());
        self.library_changed();
        // The launcher stays up through store clients and game launchers starting;
        // `check_session` hides it once the game shows a window. The taskbar would show
        // over it whenever a launcher window is in front.
        self.session = Some(GameSession::new(Instant::now()));
        self.client = None;
        self.shell_freed = false;
        self.minimizes = false;
        self.leaving = None;
        self.returned = None;
        self.session_game = Some(game_id.to_owned());
        self.show_guard = None;
        foreground::set_taskbar_hidden(true);
    }

    /// Hand an installed game to its uninstaller: Steam's, else the one Windows lists for
    /// its folder (looked up again now, never taken from `library.json`).
    fn uninstall_game(&mut self, game_id: &str) {
        let Some(game) = self
            .library
            .game(game_id)
            .filter(|g| g.installed && g.uninstall)
        else {
            tracing::warn!(game_id, "uninstall: not offered for this game");
            return;
        };
        let dialog = steam_dialog(game.source);
        let result = match (game.source, game.id.strip_prefix("steam:")) {
            (Source::Steam, Some(appid)) => launch::start(&Launch::Uri {
                uri: format!("steam://uninstall/{appid}"),
            }),
            _ => match game.install_dir.as_deref().and_then(|dir| {
                sofa_core::library::uninstall_command(
                    &sofa_core::library::installed_programs(),
                    dir,
                )
            }) {
                Some(command) => launch::run_command(&command),
                None => Err(anyhow::anyhow!(
                    "Windows lists no uninstaller for its folder"
                )),
            },
        };
        self.hand_off(game_id, "uninstall", result, dialog);
    }

    /// After handing a game to a store or an uninstaller: step aside so its window is in
    /// front (Guide brings the launcher back, and so does closing the `dialog`, if it can be
    /// followed). The next scan picks up the change.
    fn hand_off(
        &mut self,
        game_id: &str,
        what: &str,
        result: anyhow::Result<()>,
        dialog: Option<client::ClientSession>,
    ) {
        match result {
            Ok(()) => {
                self.client = dialog.filter(|_| self.session.is_none());
                // It may have a download to do now.
                self.close_after_game.clear();
                tracing::info!(game_id, what, "handed to the store");
                foreground::unpark_cursor();
                let _ = self.perform(Action::ToShell(ToShell::Hide));
            }
            Err(e) => tracing::warn!(game_id, what, "{e:#}"),
        }
    }

    /// Open a store client over the launcher, which stays behind it: closing the client lands
    /// in sofa, not on the desktop.
    fn open_launcher(&mut self, launcher: Launcher) {
        if self.session.is_some() {
            tracing::info!(?launcher, "not opened: a game is running");
            return;
        }
        let now = Instant::now();
        if !self.launch_guard.allow(&format!("{launcher:?}"), now) {
            tracing::info!(?launcher, "repeated request ignored");
            return;
        }
        match client::open(launcher, now) {
            Ok(session) => {
                self.client = Some(session);
                self.show_guard = None;
                // Opened by the user now (maybe to download): not sofa's to close anymore.
                self.close_after_game.clear();
            }
            Err(e) => tracing::error!(?launcher, "not opened: {e:#}"),
        }
    }

    /// Follow the store client the user was sent to: put it in front once its window is up,
    /// bring the launcher back when it is closed.
    fn check_client(&mut self) {
        let Some(mut client) = self.client.take() else {
            return;
        };
        let windows = client.windows();
        let front = foreground::foreground_window();
        let seen = client::Seen {
            window: !windows.is_empty(),
            shell_focused: self.shell_focused(),
            game: !windows.contains(&front)
                && sofa_input::foreground_exe_path().is_some_and(|e| self.game_dirs.contains(&e)),
        };
        let step = client.tick(Instant::now(), seen);
        if step != client::Step::Wait {
            tracing::info!(?step, "store client");
        }
        match step {
            client::Step::Wait => self.client = Some(client),
            client::Step::Front => {
                self.client = Some(client);
                foreground::unpark_cursor();
                let fronted = windows.contains(&front)
                    || windows
                        .first()
                        .is_some_and(|&w| foreground::activate_raw(w));
                if !fronted && self.shell_shown {
                    let _ = self.perform(Action::ToShell(ToShell::Hide));
                }
            }
            client::Step::Return | client::Step::Back => {
                // A full-screen window is the launcher itself, or a game sofa does not know
                // yet (just installed): neither needs the launcher on top.
                if step == client::Step::Return
                    && self.settings.shell.mode == ShellMode::Full
                    && !sofa_input::foreground_is_fullscreen()
                {
                    for action in open_shell(self.snapshot()) {
                        let _ = self.perform(action);
                    }
                }
                let _ = self.perform(Action::Rescan);
            }
            client::Step::Drop => {}
        }
    }

    /// Take the foreground back if something grabbed it right after the launcher showed.
    fn check_show_guard(&mut self) {
        let Some((since, left)) = self.show_guard else {
            return;
        };
        if !self.shell_shown || since.elapsed() >= SHOW_GUARD || left == 0 {
            self.show_guard = None;
        } else if self.shell_connected
            // In a window, clicking another one is the user's choice.
            && !self.shell_windowed
            // Give the shell's own focus grab a moment first.
            && since.elapsed() >= Duration::from_millis(250)
            && !self.shell_focused()
        {
            tracing::info!("launcher lost the foreground right after showing; taking it back");
            let _ = self.perform(Action::ToShell(ToShell::Show));
            self.show_guard = Some((since, left - 1));
        }
    }

    /// Drive the game session: hide the launcher for the game, bring it back when it ends.
    fn check_session(&mut self) {
        let Some(mut session) = self.session else {
            return;
        };
        let shell_focused = self.shell_focused();
        let game_window = self.game_window_up(session.running);
        let seen = Seen {
            game_window,
            game_process: session.running && !game_window && self.game_process_up(),
            shell_shown: self.shell_shown,
            shell_focused,
            window_over_shell: !session.running
                && shell_focused
                && self.window_over_shell().is_some(),
        };
        let was_running = session.running;
        let step = session.tick(Instant::now(), seen);
        // The game's window shows the arrow until the game takes the mouse over.
        if !was_running && session.running {
            foreground::park_cursor();
            // Clients that start later are the user's own.
            let idle = cleanup::not_running();
            self.close_after_game.retain(|s| !idle.contains(s));
            cleanup::minimize_clients(&self.close_after_game);
        }
        self.session = Some(session);
        match step {
            SessionStep::Wait => {}
            SessionStep::Front => {
                let game = sofa_input::top_window_where(|exe| self.game_dirs.contains(exe));
                let fronted = game.is_some_and(foreground::activate);
                tracing::info!(fronted, "game window to the front");
                if !fronted {
                    let _ = self.perform(Action::ToShell(ToShell::Hide));
                }
            }
            SessionStep::Hide => {
                let _ = self.perform(Action::ToShell(ToShell::Hide));
            }
            SessionStep::Raise => {
                if let Some(hwnd) = self.window_over_shell() {
                    let raised = foreground::activate(hwnd);
                    tracing::info!(raised, "window over the launcher; giving it the foreground");
                }
            }
            SessionStep::End | SessionStep::GiveUp => {
                self.session = None;
                if let Some(id) = self.session_game.take() {
                    let played = session.played(Instant::now());
                    tracing::info!(id, minutes = played.as_secs() / 60, "session over");
                    self.library.add_playtime(&id, played.as_secs());
                    self.returned =
                        (step == SessionStep::End && !self.shell_connected).then(|| id.clone());
                    self.send_library();
                    // A game that read the DualSense itself may have left its light colour.
                    if step == SessionStep::End
                        && !self.library.wants_virtual_pad(&id)
                        && let Some(input) = &self.engines.input
                    {
                        input.reset_light();
                    }
                }
                if self.shell_connected {
                    self.pipe.send(ToShell::Overlay {
                        game: None,
                        power_mode: None,
                        disc: None,
                        minimized: false,
                        sleep_in: None,
                    });
                }
                self.menu_cover = None;
                if step == SessionStep::End {
                    self.close_clients_at = Some(Instant::now() + CLIENTS_LINGER);
                }
                // Without a game window seen: a game running from outside its folder may be
                // in front; leave it be.
                // Off: a game that ended leaves the desktop (a launch that gave up still
                // brings the launcher back).
                let back = self.settings.shell.return_after_game || step == SessionStep::GiveUp;
                let show = back
                    && (step == SessionStep::End
                        || (!self.shell_shown && !sofa_input::foreground_is_fullscreen()));
                // Staying on the desktop: the launcher left behind the game goes too.
                if !back && step == SessionStep::End && self.shell_shown {
                    let _ = self.perform(Action::ToShell(ToShell::Hide));
                }
                // A shell still starting for Guide shows the library instead of the menu.
                if self.reveal.is_some() {
                    self.reveal = show.then_some(false);
                }
                if show && self.settings.shell.mode == ShellMode::Full {
                    if step == SessionStep::End && !self.shell_connected {
                        // Usually up already, since the game's window went.
                        if !self.cover.as_ref().is_some_and(|c| c.is_up()) {
                            self.cover = Some(crate::cover::Cover::show());
                        }
                    } else {
                        self.cover = None;
                    }
                    for action in open_shell(self.snapshot()) {
                        let _ = self.perform(action);
                    }
                }
            }
        }
        // The game has the front: close the shell we started, to give its memory back. Guide
        // and the game's exit start it again.
        if self.session.is_some_and(|s| s.running)
            && !self.settings.shell.keep_while_playing
            && !self.shell_freed
            && self.shell_connected
            && self.shell.pid().is_some()
            && sofa_input::foreground_exe_path().is_some_and(|exe| self.game_dirs.contains(&exe))
        {
            tracing::info!("game in front; closing the launcher");
            self.shell_freed = true;
            self.shell.stop();
            // Now, not at the pipe's Disconnected: a Guide in between must start a new one.
            self.shell_connected = false;
            self.connected_shell_pid = None;
            self.shell_shown = false;
        }
        // With the launcher closed, the cover waits for the game's window to go, so the
        // desktop never shows. A new window in front (the game swapping windows, or back
        // after all) replaces it.
        if self.session.is_some_and(|s| s.running)
            && self.settings.shell.mode == ShellMode::Full
            && self.settings.shell.return_after_game
        {
            if self.shell.is_running() || self.shell_connected {
                self.cover = None;
            } else if sofa_input::foreground_exe_path()
                .is_some_and(|exe| self.game_dirs.contains(&exe))
            {
                let window = foreground::foreground_window();
                if window != self.covered || self.cover.as_ref().is_none_or(|c| c.is_up()) {
                    self.covered = window;
                    self.cover = Some(crate::cover::Cover::watch(window));
                }
            }
        }
        // A running game with the launcher hidden (Back to the game, or hidden before the
        // game window came up): show it again behind the game, so its exit lands in sofa.
        if self.session.is_some_and(|s| s.running)
            && self.settings.shell.return_after_game
            && !self.shell_shown
            && self.shell_connected
            && sofa_input::foreground_exe_path().is_some_and(|exe| self.game_dirs.contains(&exe))
        {
            tracing::info!("launcher back behind the game");
            let _ = self.perform(Action::ToShell(ToShell::Backdrop));
        }
        // Right after the Guide menu came up: an exclusive full-screen game is minimised now, so
        // the menu covers the desktop (from the start, the next time).
        if self.session.is_some_and(|s| s.running)
            && !self.minimizes
            && self.show_guard.is_some()
            && shell_focused
            && !self.game_window_up(false)
            && self.game_window_up(true)
        {
            tracing::info!("the game minimised behind the menu");
            self.minimizes = true;
            self.send_overlay();
        }
        if shell_focused {
            self.menu_cover = None;
        }
        let starting = self.session.is_some_and(|s| !s.running);
        foreground::set_taskbar_hidden(starting && self.shell_shown);
    }

    /// Wait for the pad's buttons, then leave the Guide menu for the game.
    fn leave_menu(&mut self, close: bool) {
        self.leaving = Some(Leaving {
            close,
            since: Instant::now(),
            released: None,
        });
    }

    fn check_leaving(&mut self) {
        let held = (self.engines.input.as_ref()).is_some_and(|input| input.button_held());
        let Some(leaving) = &mut self.leaving else {
            return;
        };
        if !leaving.ready(Instant::now(), held) {
            return;
        }
        let close = leaving.close;
        self.leaving = None;
        if !close {
            let _ = self.perform(Action::ToShell(ToShell::Hide));
            return;
        }
        // Some ask to confirm in their own window: not while minimised. The launcher stays
        // shown behind the game, so the desktop never shows while it goes away.
        self.front_game();
        if self.shell_focused() {
            self.shell_shown = false;
            self.pipe.send(ToShell::Hide);
        }
        let game = sofa_input::top_window_where(|exe| self.game_dirs.contains(exe));
        let asked = game.is_some_and(overlay::close_window);
        tracing::info!(asked, "asked the game to close");
    }

    /// Close what the last game's launch started, once it had time to finish.
    fn check_leftover_clients(&mut self) {
        if self.close_clients_at.is_none_or(|at| Instant::now() < at) {
            return;
        }
        self.close_clients_at = None;
        let sources = std::mem::take(&mut self.close_after_game);
        tokio::task::spawn_blocking(move || cleanup::close_clients(&sources));
    }

    /// Back to the running game after the launcher hid (Guide menu closed): the shell hands
    /// it the foreground itself, but when that fails the desktop or taskbar ends up in
    /// front, the pad turns into a mouse and the game gets no input.
    fn front_game(&mut self) {
        self.menu_cover = None;
        let front = sofa_input::foreground_exe_path();
        if front.is_some_and(|exe| self.game_dirs.contains(&exe)) {
            // Already there.
        } else if let Some(game) = sofa_input::top_window_where(|exe| self.game_dirs.contains(exe))
        {
            let fronted = foreground::activate(game);
            tracing::info!(fronted, "game back to the front after the launcher hid");
        }
        let steam = (self.session_game.as_deref())
            .is_some_and(|id| self.library.source_of(id) == Some(Source::Steam));
        if steam {
            overlay::close_steam_overlay(foreground::foreground_window());
        }
    }

    /// Hide a shell we did not start (dev), kill the one we did.
    fn stop_shell(&mut self) {
        foreground::unpark_cursor();
        self.shell_shown = false;
        if self.shell_connected {
            self.pipe.send(ToShell::Hide);
        }
        self.shell.stop();
    }

    fn perform(&mut self, action: Action) -> ControlFlow<()> {
        tracing::debug!(?action, "action");
        match action {
            Action::StartShell => {
                // The new process is in the background; let it take the foreground (best
                // effort, see foreground::allow_set_foreground).
                foreground::allow_set_foreground(foreground::shell_grant(None, None));
                self.reveal = None;
                match self.shell.start(false) {
                    Ok(()) => self.shell_shown = true,
                    Err(e) => tracing::error!("cannot start shell: {e:#}"),
                }
            }
            Action::ToShell(ToShell::Show) => {
                foreground::allow_set_foreground(foreground::shell_grant(
                    self.connected_shell_pid,
                    self.shell.pid(),
                ));
                self.shell_shown = true;
                self.show_guard = Some((Instant::now(), SHOW_RETRIES));
                self.pipe.send(ToShell::Show);
            }
            Action::ToShell(ToShell::Hide) => {
                let menu = self.shell_shown && self.session.is_some_and(|s| s.running);
                self.shell_shown = false;
                self.pipe.send(ToShell::Hide);
                // The menu was closed: the shell only hides, the game may be minimised.
                if menu {
                    self.front_game();
                }
            }
            Action::ToShell(ToShell::Backdrop) => {
                self.shell_shown = true;
                self.pipe.send(ToShell::Backdrop);
            }
            Action::ToShell(msg) => self.pipe.send(msg),
            Action::StopShell => self.stop_shell(),
            Action::ShowOverlay if !self.shell_connected => {
                // Steam answers Guide too and takes the front: the game may minimise long
                // before the menu is up.
                self.menu_cover = sofa_input::top_window_where(|exe| self.game_dirs.contains(exe))
                    .map(|w| crate::cover::Cover::watch_minimize(w.0 as isize));
                // Started hidden, or the library would flash over the game.
                match self.shell.start(true) {
                    Ok(()) => self.reveal = Some(true),
                    Err(e) => tracing::error!("cannot start shell: {e:#}"),
                }
            }
            Action::ShowOverlay => {
                self.send_overlay();
                return self.perform(Action::ToShell(ToShell::Show));
            }
            Action::OpenLauncher(launcher) => self.open_launcher(launcher),
            Action::Resume => self.leave_menu(false),
            Action::CloseGame => self.leave_menu(true),
            Action::SetPowerMode(mode) => {
                match overlay::set_power_mode(mode) {
                    Ok(()) => tracing::info!(?mode, "power mode set"),
                    Err(e) => tracing::error!("setting the power mode: {e:#}"),
                }
                self.send_overlay();
            }
            Action::SetSleepTimer(minutes) => {
                tracing::info!(?minutes, "sleep timer");
                match minutes {
                    Some(minutes) => self.sleep_timer.start(minutes, Instant::now()),
                    None => {
                        self.sleep_timer.stop();
                    }
                }
                self.send_overlay();
            }
            Action::SwapDisplay => {
                // A mode switch takes a second or two.
                tokio::task::spawn_blocking(|| match overlay::swap_display() {
                    Ok(()) => tracing::info!("display swapped"),
                    Err(e) => tracing::error!("swapping the display: {e:#}"),
                });
            }
            Action::MinimizeForeground => {
                // The OSK runs in-process, so the agent's pid covers it.
                let skip: Vec<u32> = [
                    Some(std::process::id()),
                    self.shell.pid(),
                    self.connected_shell_pid,
                ]
                .into_iter()
                .flatten()
                .collect();
                if !foreground::minimize_foreground(&skip) {
                    tracing::debug!("nothing to minimise");
                }
            }
            Action::ToggleStripped => {
                let mode = toggle_mode(&mut self.settings);
                tracing::info!(?mode, "shell mode changed");
                config::save(&self.settings, self.settings_path.as_deref());
                if mode == ShellMode::Stripped {
                    self.stop_shell();
                }
                self.window.set_menu_state(self.menu_state());
            }
            Action::ToggleRunAtLogon => {
                let enable = !autostart::is_enabled();
                let result = if enable {
                    autostart::enable()
                } else {
                    autostart::disable()
                };
                match result {
                    Ok(()) => {
                        tracing::info!(enable, "run at logon changed");
                        self.settings.startup.run_at_logon = enable;
                        config::save(&self.settings, self.settings_path.as_deref());
                    }
                    Err(e) => tracing::error!("changing run at logon: {e:#}"),
                }
                self.window.set_menu_state(self.menu_state());
            }
            Action::Power(power) => {
                tracing::info!(?power, "power action");
                // The TV goes off first, while the network is surely up: by Suspending it
                // may be going down already. Restart keeps the TV on.
                let tv_off = (power != PowerAction::Restart && self.snapshot().tv_off_on_sleep)
                    .then(|| self.engines.tv.clone())
                    .flatten()
                    .map(|tv| tv.off(self.events.clone(), tv::OFF_BEFORE_POWER_LIMIT));
                // Not awaited: SetSuspendState only returns after wake-up, and the
                // dispatcher must keep handling Suspending/ShuttingDown meanwhile.
                tokio::spawn(async move {
                    if let Some(off) = tv_off {
                        off.await;
                    }
                    let _ = tokio::task::spawn_blocking(move || {
                        let result = match power {
                            PowerAction::Sleep => power_actions::sleep(),
                            PowerAction::Restart => power_actions::restart(),
                            PowerAction::ShutDown => power_actions::shut_down(),
                        };
                        if let Err(e) = result {
                            tracing::error!("{power:?} failed: {e:#}");
                        }
                    })
                    .await;
                });
            }
            Action::AckShutdown => self.shutdown_ack.ack(),
            Action::TvOff { ack } => {
                let ack = ack.then(|| self.shutdown_ack.clone());
                match &self.engines.tv {
                    Some(tv) => tv.power_off(self.events.clone(), ack),
                    None => {
                        if let Some(ack) = ack {
                            ack.ack();
                        }
                    }
                }
            }
            Action::TvOn => {
                if let Some(tv) = &self.engines.tv {
                    tv.power_on(self.events.clone());
                }
            }
            Action::ToggleOsk => match &self.engines.osk {
                Some(osk) => {
                    osk.set_pointer(self.settings.input.osk_pointer);
                    osk.set_pad(self.settings.ui.glyphs.unwrap_or(self.pad_style));
                    osk.set_dutch(i18n::dutch());
                    osk.toggle();
                }
                None => tracing::warn!("on-screen keyboard is not available"),
            },
            Action::CheckTextField => {
                let events = self.events.clone();
                crate::textfield::after_click(move |top, bottom| {
                    let _ = events.send(AgentEvent::TextFieldClicked { top, bottom });
                });
            }
            Action::ShowOsk { top, bottom } => {
                if let Some(osk) = &self.engines.osk {
                    osk.set_pointer(self.settings.input.osk_pointer);
                    osk.set_pad(self.settings.ui.glyphs.unwrap_or(self.pad_style));
                    osk.set_dutch(i18n::dutch());
                    osk.show_clear_of(top, bottom);
                }
            }
            Action::Osk(input) => {
                if let Some(osk) = &self.engines.osk {
                    osk.input(input);
                }
            }
            Action::SendLibrary => {
                self.send_library();
                self.send_scanning();
                self.send_launchers();
                self.send_pad();
                self.send_settings();
                if let Some(id) = self.returned.take() {
                    self.pipe.send(ToShell::Overlay {
                        game: None,
                        power_mode: None,
                        disc: Some(id),
                        minimized: false,
                        sleep_in: None,
                    });
                }
                if let Some(overlay) = self.reveal.take() {
                    return self.perform(if overlay {
                        Action::ShowOverlay
                    } else {
                        Action::ToShell(ToShell::Show)
                    });
                }
            }
            Action::SetSetting { path, value } => {
                match self.settings.with_change(&path, value) {
                    Ok(new) => self.apply_settings(new),
                    Err(e) => tracing::warn!("setting not changed: {e}"),
                }
                // Games still without art get it from the new source now.
                if path == "/ui/art_source" {
                    self.fill_art();
                }
                // Also after a refusal, so the menu shows the real value again.
                self.send_settings();
            }
            Action::SetSettings(changes) => {
                match self.settings.with_changes(changes) {
                    Ok(new) => self.apply_settings(new),
                    Err(e) => tracing::warn!("settings not changed: {e}"),
                }
                self.send_settings();
            }
            Action::SendPad => self.send_pad(),
            Action::Rescan => {
                if self.scanning {
                    tracing::info!("library scan already running");
                } else {
                    self.scanning = true;
                    library::scan(self.events.clone());
                }
                self.send_scanning();
            }
            Action::ApplyScan(scanned) => {
                // `observe` already cleared `scanning`.
                self.library.apply_scan(scanned);
                self.library_changed();
                self.send_scanning();
                self.send_launchers();
                // New games get their controller support looked up once, before anyone
                // launches them.
                let new = self.library.pad_lookups();
                if !self.pad_lookup && !new.is_empty() {
                    self.pad_lookup = true;
                    padinfo::spawn(new, self.events.clone());
                }
                // ...and their store blurb for the details view.
                let new = self.library.about_lookups(!self.about_retried);
                if !self.about_lookup && !new.is_empty() {
                    self.about_lookup = true;
                    self.about_retried = true;
                    about::spawn(new, self.events.clone());
                }
                self.fill_art();
            }
            Action::SetNativePads(found) => {
                self.pad_lookup = false;
                self.library.set_native_pads(found);
                self.library_changed();
            }
            Action::SetAbout(found) => {
                self.about_lookup = false;
                self.library.set_about(found);
                self.library_changed();
            }
            Action::SetIcons(found) => {
                if self.library.set_icons(found) {
                    self.library_changed();
                }
            }
            Action::Launch { game_id } => self.launch_game(&game_id),
            Action::Uninstall { game_id } => self.uninstall_game(&game_id),
            Action::SetFavorite { game_id, favorite } => {
                if self.library.set_favorite(&game_id, favorite) {
                    self.library_changed();
                }
            }
            Action::SetDirectPad {
                game_id,
                direct_pad,
            } => {
                // `library_changed` refreshes `virtual_pad_dirs`; a running game follows
                // at the next foreground check.
                if self.library.set_direct_pad(&game_id, direct_pad) {
                    self.library_changed();
                }
            }
            Action::SetCaseColor { game_id, color } => {
                if self.library.set_case_color(&game_id, color) {
                    self.library_changed();
                }
            }
            Action::SetArtFit { game_id, fit, disc } => {
                if self.library.set_art_fit(&game_id, fit, disc) {
                    self.library_changed();
                }
            }
            Action::SetHidden { game_id, hidden } => {
                if self.library.set_hidden(&game_id, hidden) {
                    self.library_changed();
                }
            }
            Action::FindArt {
                game_id,
                kind,
                search,
                title,
            } => {
                // The picker always asks with the game's saved search, or the one just typed.
                if self.library.set_art_search(&game_id, search.as_deref()) {
                    self.library_changed();
                }
                // The shell's title only for a game the library does not know (showcase).
                if let (Some(dir), Some(title)) = (
                    self.library.data_dir(),
                    self.library.title_of(&game_id).or(title),
                ) {
                    steamgriddb::find(
                        dir.to_path_buf(),
                        game_id,
                        title,
                        kind,
                        search,
                        self.events.clone(),
                    );
                }
            }
            Action::ExportDiagnostics => match self.library.data_dir() {
                Some(dir) => {
                    diagnostics::export(
                        dir.to_path_buf(),
                        self.settings.for_shell(),
                        self.events.clone(),
                    );
                }
                None => self.pipe.send(ToShell::Diagnostics { file: None }),
            },
            Action::DiagnosticsSaved(file) => self.pipe.send(ToShell::Diagnostics { file }),
            Action::SendAchievements(game_id) => {
                // Two small local files: read here, not on a thread.
                let list = game_id
                    .strip_prefix("steam:")
                    .and_then(|a| a.parse().ok())
                    .zip(sofa_core::library::steam::find_root())
                    .map(|(appid, root)| {
                        sofa_core::library::steam_cache::achievements(&root, appid)
                    })
                    .unwrap_or_default();
                self.pipe.send(ToShell::Achievements { game_id, list });
            }
            Action::ResetSettings => {
                self.apply_settings(self.settings.with_display_and_controller_defaults());
                self.send_settings();
            }
            Action::OfferArt {
                game_id,
                kind,
                choices,
                search,
                game,
                problem,
            } => {
                let shown = choices
                    .iter()
                    .map(|c| ArtChoice {
                        id: c.id,
                        thumb: c.thumb.clone(),
                    })
                    .collect();
                self.pipe.send(ToShell::ArtChoices {
                    game_id: game_id.clone(),
                    kind,
                    choices: shown,
                    search,
                    game,
                    problem,
                });
                // Kept with the earlier offers for this game and kind: the automatic lookup
                // and a search may answer in either order, and the shell shows the one it
                // asked for last.
                self.art_offer.retain(|(g, _, _)| *g == game_id);
                match self.art_offer.iter_mut().find(|(_, k, _)| *k == kind) {
                    Some((_, _, offered)) => offered.extend(choices),
                    None => self.art_offer.push((game_id, kind, choices)),
                }
            }
            Action::SetArt {
                game_id,
                kind,
                id: None,
            } => {
                self.art_wanted.insert((game_id.clone(), kind), None);
                if self.library.set_art(&game_id, kind, None) {
                    self.library_changed();
                }
            }
            Action::SetArt {
                game_id,
                kind,
                id: Some(id),
            } => {
                self.art_wanted.insert((game_id.clone(), kind), Some(id));
                // Only a choice we offered for this game and kind: the shell never names a URL.
                let choice = self
                    .art_offer
                    .iter()
                    .find(|(g, k, _)| *g == game_id && *k == kind)
                    .and_then(|(_, _, choices)| choices.iter().find(|c| c.id == id).cloned());
                match (choice, self.library.data_dir()) {
                    (Some(choice), Some(dir)) => steamgriddb::pick(
                        dir.to_path_buf(),
                        game_id,
                        kind,
                        choice,
                        self.events.clone(),
                    ),
                    _ => tracing::warn!(game_id, id, "art pick is not an offered choice"),
                }
            }
            Action::StorePick {
                game_id,
                kind,
                id,
                file,
            } => {
                let key = (game_id, kind);
                if self.art_wanted.get(&key) != Some(&Some(id)) {
                    // ponytail: the file stays (it may be the game's current art, same name);
                    // a stray picture per overtaken pick, until the art folder gets a sweep.
                    tracing::info!(
                        game_id = key.0,
                        id,
                        ?file,
                        "art pick overtaken by a later one"
                    );
                    return ControlFlow::Continue(());
                }
                self.art_wanted.remove(&key);
                return self.perform(Action::StoreArt {
                    game_id: key.0,
                    files: vec![(kind, file)],
                });
            }
            Action::StoreArt { game_id, files } if game_id.starts_with(SHOWCASE_PREFIX) => {
                for (kind, file) in files {
                    self.pipe.send(ToShell::ShowcaseArt {
                        game_id: game_id.clone(),
                        kind,
                        file: file.to_string_lossy().into_owned(),
                    });
                }
            }
            Action::StoreArt { game_id, files } => {
                if self.library.add_art(&game_id, files) {
                    self.library_changed();
                }
            }
            Action::Setup(msg) => self.setup(msg),
            Action::SetupDone(done) => self.setup_done(done),
            Action::SendUpdate => self.send_update(),
            Action::InstallUpdate => match self.update.clone() {
                Some(release) if !self.update_busy => {
                    tracing::info!(version = release.version, "update requested");
                    self.update_busy = true;
                    self.update_problem = None;
                    update::download(release, self.events.clone());
                    self.send_update();
                }
                _ => self.send_update(),
            },
            Action::UpdateFound(found) => {
                // A failed check keeps what an earlier one found and tries again sooner.
                if let Ok(found) = found {
                    self.update_next = Instant::now() + UPDATE_EVERY;
                    // A pulled release is no longer offered.
                    if !self.update_busy && found != self.update {
                        self.update = found;
                        self.send_update();
                    }
                }
            }
            Action::UpdateReady(Ok(ready)) => {
                if self.snapshot().playing {
                    tracing::info!("update ready; waiting for the game to end");
                    self.update_setup = Some(ready);
                } else {
                    self.start_update_setup(&ready);
                }
            }
            Action::UpdateReady(Err(e)) => {
                self.update_busy = false;
                self.update_problem = Some(e);
                self.send_update();
            }
            Action::Quit => {
                tracing::info!("quit requested");
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    /// Current menu state, for the window's initial check marks.
    pub fn initial_menu_state(settings: &Settings) -> MenuState {
        MenuState {
            stripped: settings.shell.mode == ShellMode::Stripped,
            run_at_logon: autostart::is_enabled(),
        }
    }
}

/// See [`Dispatcher::leave_menu`].
#[derive(Debug)]
struct Leaving {
    close: bool,
    since: Instant,
    released: Option<Instant>,
}

impl Leaving {
    fn ready(&mut self, now: Instant, held: bool) -> bool {
        if held {
            self.released = None;
        } else {
            self.released.get_or_insert(now);
        }
        self.released.is_some_and(|r| now - r >= RELEASED) || now - self.since >= RELEASE_LIMIT
    }
}

/// Follow the dialog Steam is about to show for a game of `source`; call before asking for it.
fn steam_dialog(source: Source) -> Option<client::ClientSession> {
    (source == Source::Steam)
        .then(|| client::expect_dialog(Launcher::Steam, Instant::now()))
        .flatten()
}

/// How to have a game's store install it: Steam's install dialog, or the Epic
/// launcher's. Other stores are not asked.
fn install_launch(game: &sofa_core::library::Game) -> Option<Launch> {
    let uri = match (game.source, &game.launch) {
        (Source::Steam, _) => format!("steam://install/{}", game.id.strip_prefix("steam:")?),
        (Source::Epic, Launch::Uri { uri }) => {
            format!(
                "{}?action=install",
                uri.split_once('?').map_or(uri.as_str(), |(base, _)| base)
            )
        }
        _ => return None,
    };
    Some(Launch::Uri { uri })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sofa_core::settings::Button;

    fn snap(mode: ShellMode, running: bool, connected: bool) -> Snapshot {
        Snapshot {
            mode,
            shell_running: running,
            shell_connected: connected,
            ..FULL_IDLE
        }
    }

    const FULL_IDLE: Snapshot = Snapshot {
        mode: ShellMode::Full,
        shell_running: false,
        shell_connected: false,
        osk_visible: false,
        tv_off_on_sleep: false,
        tv_on_on_wake: false,
        locked: false,
        playing: false,
        shell_front: false,
    };

    const WITH_TV: Snapshot = Snapshot {
        tv_off_on_sleep: true,
        tv_on_on_wake: true,
        ..FULL_IDLE
    };

    const OSK_UP: Snapshot = Snapshot {
        shell_connected: true,
        osk_visible: true,
        ..FULL_IDLE
    };

    #[test]
    fn locked_ignores_the_controller() {
        let locked = Snapshot {
            locked: true,
            ..OSK_UP
        };
        for input in [
            InputEvent::Guide,
            InputEvent::OpenShell,
            InputEvent::ToggleKeyboard,
            InputEvent::Nav(Nav::Accept),
        ] {
            assert_eq!(decide(&AgentEvent::Input(input), locked), vec![]);
        }
    }

    #[test]
    fn open_shell_starts_or_shows() {
        let open = AgentEvent::Tray(TrayCommand::OpenShell);
        assert_eq!(decide(&open, FULL_IDLE), vec![Action::StartShell]);
        assert_eq!(decide(&open, snap(ShellMode::Full, true, false)), vec![]);
        assert_eq!(
            decide(&open, snap(ShellMode::Full, true, true)),
            vec![Action::ToShell(ToShell::Show)]
        );
        // A shell started elsewhere (dev) that is connected is shown, not restarted.
        assert_eq!(
            decide(&open, snap(ShellMode::Full, false, true)),
            vec![Action::ToShell(ToShell::Show)]
        );
    }

    #[test]
    fn leaving_the_menu_waits_for_the_buttons() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let leaving = || Leaving {
            close: false,
            since: start,
            released: None,
        };
        let mut l = leaving();
        assert!(!l.ready(at(0), true));
        assert!(!l.ready(at(200), false), "just released");
        assert!(!l.ready(at(210), true), "pressed again");
        assert!(!l.ready(at(300), false));
        assert!(l.ready(at(350), false));
        let mut l = leaving();
        assert!(!l.ready(at(2900), true));
        assert!(l.ready(at(3000), true), "a stuck button");
    }

    #[test]
    fn guide_depends_on_mode() {
        let guide = AgentEvent::Input(InputEvent::Guide);
        assert_eq!(decide(&guide, FULL_IDLE), vec![Action::StartShell]);
        assert_eq!(
            decide(&guide, snap(ShellMode::Full, true, true)),
            vec![Action::ToShell(ToShell::Show)]
        );
        assert_eq!(
            decide(&guide, snap(ShellMode::Stripped, false, false)),
            vec![Action::MinimizeForeground]
        );
    }

    #[test]
    fn guide_mid_game_toggles_the_overlay() {
        let guide = AgentEvent::Input(InputEvent::Guide);
        let playing = Snapshot {
            playing: true,
            ..snap(ShellMode::Full, true, true)
        };
        assert_eq!(decide(&guide, playing), vec![Action::ShowOverlay]);
        let overlay_up = Snapshot {
            shell_front: true,
            ..playing
        };
        assert_eq!(
            decide(&guide, overlay_up),
            vec![Action::ToShell(ToShell::Hide)]
        );
        // Shell closed while gaming: still the overlay (perform starts it first).
        let gone = Snapshot {
            playing: true,
            ..FULL_IDLE
        };
        assert_eq!(decide(&guide, gone), vec![Action::ShowOverlay]);
    }

    #[test]
    fn overlay_commands() {
        let cases = [
            (ToAgent::Resume, Action::Resume),
            (ToAgent::CloseGame, Action::CloseGame),
            (
                ToAgent::Power {
                    action: PowerAction::Sleep,
                },
                Action::Power(PowerAction::Sleep),
            ),
            (
                ToAgent::SetSleepTimer { minutes: Some(30) },
                Action::SetSleepTimer(Some(30)),
            ),
            (
                ToAgent::SetPowerMode {
                    mode: PowerMode::Efficiency,
                },
                Action::SetPowerMode(PowerMode::Efficiency),
            ),
            (ToAgent::SwapDisplay, Action::SwapDisplay),
            (
                ToAgent::FindArt {
                    game_id: "epic:x".into(),
                    kind: ArtKind::Hero,
                    search: None,
                    title: None,
                },
                Action::FindArt {
                    game_id: "epic:x".into(),
                    kind: ArtKind::Hero,
                    search: None,
                    title: None,
                },
            ),
            (
                ToAgent::FindArt {
                    game_id: "epic:x".into(),
                    kind: ArtKind::Hero,
                    search: Some("  ".into()),
                    title: None,
                },
                Action::FindArt {
                    game_id: "epic:x".into(),
                    kind: ArtKind::Hero,
                    search: None,
                    title: None,
                },
            ),
            (
                ToAgent::FindArt {
                    game_id: "epic:x".into(),
                    kind: ArtKind::Hero,
                    search: Some(" hades ".into()),
                    title: Some("Hades".into()),
                },
                Action::FindArt {
                    game_id: "epic:x".into(),
                    kind: ArtKind::Hero,
                    search: Some("hades".into()),
                    title: Some("Hades".into()),
                },
            ),
            (
                ToAgent::SetArt {
                    game_id: "epic:x".into(),
                    kind: ArtKind::Logo,
                    id: None,
                },
                Action::SetArt {
                    game_id: "epic:x".into(),
                    kind: ArtKind::Logo,
                    id: None,
                },
            ),
        ];
        for (msg, action) in cases {
            assert_eq!(from_shell(msg), vec![action]);
        }
    }

    #[test]
    fn nav_forwarded_only_when_connected() {
        let nav = AgentEvent::Input(InputEvent::Nav(Nav::Left));
        assert_eq!(decide(&nav, FULL_IDLE), vec![]);
        assert_eq!(
            decide(&nav, snap(ShellMode::Full, true, true)),
            vec![Action::ToShell(ToShell::Nav { nav: Nav::Left })]
        );
    }

    #[test]
    fn osk_takes_nav_and_buttons_while_visible() {
        let d = |e| decide(&AgentEvent::Input(e), OSK_UP);
        assert_eq!(
            d(InputEvent::Nav(Nav::Left)),
            vec![Action::Osk(OskInput::Left)]
        );
        assert_eq!(
            d(InputEvent::Button(Button::West)),
            vec![Action::Osk(OskInput::Backspace)]
        );
        assert_eq!(d(InputEvent::Button(Button::RightShoulder)), vec![]);
        // Guide still opens the launcher; the toggle still toggles.
        assert_eq!(d(InputEvent::Guide), vec![Action::ToShell(ToShell::Show)]);
        assert_eq!(d(InputEvent::ToggleKeyboard), vec![Action::ToggleOsk]);
    }

    #[test]
    fn keyboard_toggle_without_osk_visible() {
        assert_eq!(
            decide(&AgentEvent::Input(InputEvent::ToggleKeyboard), FULL_IDLE),
            vec![Action::ToggleOsk]
        );
    }

    #[test]
    fn tray_commands() {
        let d = |cmd| decide(&AgentEvent::Tray(cmd), FULL_IDLE);
        assert_eq!(d(TrayCommand::Quit), vec![Action::StopShell, Action::Quit]);
        assert_eq!(d(TrayCommand::ToggleStripped), vec![Action::ToggleStripped]);
        assert_eq!(
            d(TrayCommand::ToggleRunAtLogon),
            vec![Action::ToggleRunAtLogon]
        );
        assert_eq!(
            d(TrayCommand::Sleep),
            vec![Action::Power(PowerAction::Sleep)]
        );
        assert_eq!(
            d(TrayCommand::Restart),
            vec![Action::Power(PowerAction::Restart)]
        );
        assert_eq!(
            d(TrayCommand::ShutDown),
            vec![Action::Power(PowerAction::ShutDown)]
        );
    }

    #[test]
    fn power_down_always_acks() {
        for event in [
            PowerEvent::Suspending,
            PowerEvent::ShuttingDown { restart: false },
        ] {
            let e = AgentEvent::Power(event);
            assert_eq!(decide(&e, FULL_IDLE), vec![Action::AckShutdown]);
            assert_eq!(decide(&e, WITH_TV), vec![Action::TvOff { ack: true }]);
        }
    }

    #[test]
    fn agent_restart_acks_without_tv_off() {
        let e = AgentEvent::Power(PowerEvent::ShuttingDown { restart: true });
        assert_eq!(decide(&e, FULL_IDLE), vec![Action::AckShutdown]);
        assert_eq!(decide(&e, WITH_TV), vec![Action::AckShutdown]);
    }

    #[test]
    fn unattended_wake_leaves_tv_off() {
        let e = AgentEvent::Power(PowerEvent::ResumedUnattended);
        assert_eq!(decide(&e, WITH_TV), vec![]);
        assert_eq!(decide(&e, FULL_IDLE), vec![]);
    }

    #[test]
    fn wake_turns_tv_on_only_when_configured() {
        for event in [PowerEvent::Resumed, PowerEvent::DisplayOn] {
            let e = AgentEvent::Power(event);
            assert_eq!(decide(&e, FULL_IDLE), vec![]);
            assert_eq!(decide(&e, WITH_TV), vec![Action::TvOn]);
        }
        let only_off = Snapshot {
            tv_on_on_wake: false,
            ..WITH_TV
        };
        assert_eq!(
            decide(&AgentEvent::Power(PowerEvent::Resumed), only_off),
            vec![]
        );
        assert_eq!(
            decide(&AgentEvent::Power(PowerEvent::Locked), WITH_TV),
            vec![]
        );
        assert_eq!(
            decide(&AgentEvent::Power(PowerEvent::DisplayOff), WITH_TV),
            vec![]
        );
    }

    fn from_shell(msg: ToAgent) -> Vec<Action> {
        decide(&AgentEvent::Shell(ShellEvent::Message(msg)), FULL_IDLE)
    }

    #[test]
    fn shell_library_commands() {
        assert_eq!(
            from_shell(ToAgent::Hello {
                version: "1".into(),
                pid: 1
            }),
            vec![Action::SendLibrary]
        );
        assert_eq!(
            from_shell(ToAgent::Launch {
                game_id: "steam:620".into()
            }),
            vec![Action::Launch {
                game_id: "steam:620".into()
            }]
        );
        assert_eq!(from_shell(ToAgent::Rescan), vec![Action::Rescan]);
        assert_eq!(
            from_shell(ToAgent::ExportDiagnostics),
            vec![Action::ExportDiagnostics]
        );
        assert_eq!(
            from_shell(ToAgent::ResetSettings),
            vec![Action::ResetSettings]
        );
        assert_eq!(
            from_shell(ToAgent::SetFavorite {
                game_id: "x".into(),
                favorite: false
            }),
            vec![Action::SetFavorite {
                game_id: "x".into(),
                favorite: false
            }]
        );
        assert_eq!(
            from_shell(ToAgent::Hide {
                game_id: "x".into()
            }),
            vec![Action::SetHidden {
                game_id: "x".into(),
                hidden: true
            }]
        );
        assert_eq!(
            from_shell(ToAgent::Unhide {
                game_id: "x".into()
            }),
            vec![Action::SetHidden {
                game_id: "x".into(),
                hidden: false
            }]
        );
        assert_eq!(
            from_shell(ToAgent::Uninstall {
                game_id: "x".into()
            }),
            vec![Action::Uninstall {
                game_id: "x".into()
            }]
        );
        assert_eq!(
            from_shell(ToAgent::OpenLauncher {
                launcher: Launcher::Steam
            }),
            vec![Action::OpenLauncher(Launcher::Steam)]
        );
        assert_eq!(from_shell(ToAgent::Hidden), vec![]);
    }

    #[test]
    fn y_opens_settings_only_with_shell_connected() {
        let y = AgentEvent::Input(InputEvent::Button(Button::North));
        assert_eq!(decide(&y, FULL_IDLE), vec![]);
        assert_eq!(
            decide(&y, snap(ShellMode::Full, true, true)),
            vec![Action::ToShell(ToShell::Nav { nav: Nav::Settings })]
        );
        // With the keyboard up, Y is Space.
        assert_eq!(decide(&y, OSK_UP), vec![Action::Osk(OskInput::Space)]);
    }

    #[test]
    fn view_and_rb_go_to_the_shell() {
        let connected = snap(ShellMode::Full, true, true);
        let d = |b, s| decide(&AgentEvent::Input(InputEvent::Button(b)), s);
        assert_eq!(
            d(Button::Back, connected),
            vec![Action::ToShell(ToShell::Nav { nav: Nav::View })]
        );
        assert_eq!(
            d(Button::RightShoulder, connected),
            vec![Action::ToShell(ToShell::Nav {
                nav: Nav::RightShoulder
            })]
        );
        assert_eq!(
            d(Button::LeftShoulder, connected),
            vec![Action::ToShell(ToShell::Nav {
                nav: Nav::LeftShoulder
            })]
        );
        assert_eq!(
            d(Button::West, connected),
            vec![Action::ToShell(ToShell::Nav { nav: Nav::West })]
        );
        assert_eq!(
            d(Button::LeftStick, connected),
            vec![Action::ToShell(ToShell::Nav { nav: Nav::Layout })]
        );
        assert_eq!(d(Button::LeftStick, FULL_IDLE), vec![]);
        assert_eq!(
            d(Button::RightStick, connected),
            vec![Action::ToShell(ToShell::Nav { nav: Nav::Art })]
        );
        assert_eq!(d(Button::RightStick, FULL_IDLE), vec![]);
        assert_eq!(d(Button::RightStick, OSK_UP), vec![]);
        assert_eq!(
            d(Button::RightTrigger, connected),
            vec![Action::ToShell(ToShell::Nav { nav: Nav::Search })]
        );
        assert_eq!(
            d(Button::LeftTrigger, connected),
            vec![Action::ToShell(ToShell::Nav {
                nav: Nav::Installed
            })]
        );
        assert_eq!(d(Button::LeftTrigger, FULL_IDLE), vec![]);
        let tilt = AgentEvent::Input(InputEvent::Tilt { x: 40, y: -5 });
        assert_eq!(
            decide(&tilt, connected),
            vec![Action::ToShell(ToShell::Tilt { x: 40, y: -5 })]
        );
        assert_eq!(decide(&tilt, FULL_IDLE), vec![]);
        assert_eq!(decide(&tilt, OSK_UP), vec![]);
        // With the keyboard up, L3 stays Shift.
        assert_eq!(
            d(Button::LeftStick, OSK_UP),
            vec![Action::Osk(OskInput::Shift)]
        );
        assert_eq!(d(Button::Back, FULL_IDLE), vec![]);
        // With the keyboard up, View is the symbols key.
        assert_eq!(
            d(Button::Back, OSK_UP),
            vec![Action::Osk(OskInput::Symbols)]
        );
    }

    #[test]
    fn art_events_become_actions() {
        let files = vec![(ArtKind::Grid, PathBuf::from("g.png"))];
        assert_eq!(
            decide(
                &AgentEvent::ArtFetched {
                    game_id: "epic:x".into(),
                    files: files.clone(),
                },
                FULL_IDLE
            ),
            vec![Action::StoreArt {
                game_id: "epic:x".into(),
                files
            }]
        );
        assert_eq!(decide(&AgentEvent::ArtFillDone, FULL_IDLE), vec![]);
        let picked = AgentEvent::ArtPicked {
            game_id: "epic:x".into(),
            kind: ArtKind::Hero,
            id: 7,
            file: PathBuf::from("h.png"),
        };
        assert_eq!(
            decide(&picked, FULL_IDLE),
            vec![Action::StorePick {
                game_id: "epic:x".into(),
                kind: ArtKind::Hero,
                id: 7,
                file: PathBuf::from("h.png"),
            }]
        );
    }

    #[test]
    fn finished_scan_is_applied() {
        let scanned = Scanned {
            errors: vec!["Steam: x".into()],
            ..Scanned::default()
        };
        assert_eq!(
            decide(&AgentEvent::LibraryScanned(scanned.clone()), FULL_IDLE),
            vec![Action::ApplyScan(scanned)]
        );
    }

    #[test]
    fn startup_scans_and_opens_shell_only_in_full_mode() {
        let mut s = Settings::default();
        assert_eq!(
            startup_actions(&s),
            vec![Action::Rescan, Action::StartShell]
        );
        s.startup.open_shell_at_logon = false;
        assert_eq!(startup_actions(&s), vec![Action::Rescan]);
        s.startup.open_shell_at_logon = true;
        s.shell.mode = ShellMode::Stripped;
        assert_eq!(startup_actions(&s), vec![Action::Rescan]);
    }

    #[test]
    fn toggle_mode_flips() {
        let mut s = Settings::default();
        assert_eq!(toggle_mode(&mut s), ShellMode::Stripped);
        assert_eq!(toggle_mode(&mut s), ShellMode::Full);
    }

    #[test]
    fn library_game_means_game_mode_even_windowed() {
        let f = Focus {
            osk_visible: false,
            shell_focused: false,
            library_game: true,
            fullscreen_app: false,
            steam_overlay: false,
        };
        assert_eq!(desired_input_mode(f, true), Mode::Game);
        // Steam's overlay over it takes the controller mouse.
        let overlay = Focus {
            steam_overlay: true,
            ..f
        };
        assert_eq!(desired_input_mode(overlay, true), Mode::Desktop);
        // The keyboard and the shell still win.
        let osk = Focus {
            osk_visible: true,
            ..f
        };
        assert_eq!(desired_input_mode(osk, false), Mode::Navigate);
        let shell = Focus {
            shell_focused: true,
            ..f
        };
        assert_eq!(desired_input_mode(shell, true), Mode::Navigate);
    }

    #[test]
    fn input_mode_follows_focus() {
        let f = |osk, shell, full| Focus {
            osk_visible: osk,
            shell_focused: shell,
            library_game: false,
            fullscreen_app: full,
            steam_overlay: false,
        };
        assert_eq!(
            desired_input_mode(f(false, false, false), true),
            Mode::Desktop
        );
        assert_eq!(
            desired_input_mode(f(false, true, false), true),
            Mode::Navigate
        );
        assert_eq!(
            desired_input_mode(f(false, true, false), false),
            Mode::Desktop
        );
        assert_eq!(desired_input_mode(f(false, false, true), true), Mode::Game);
        // The keyboard wins over a game, the shell wins over "full-screen".
        assert_eq!(
            desired_input_mode(f(true, false, true), false),
            Mode::Navigate
        );
        assert_eq!(
            desired_input_mode(f(false, true, true), false),
            Mode::Desktop
        );
    }

    /// Hellblade II: the launcher is hidden by something else before the game window, Guide
    /// shows it over the running game and the user goes back; the game's exit still brings
    /// the launcher back.
    #[test]
    fn session_brings_the_launcher_back_however_it_was_hidden() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let seen = |game_window, shell_shown| Seen {
            game_window,
            game_process: true,
            shell_shown,
            shell_focused: shell_shown,
            window_over_shell: false,
        };
        let mut s = GameSession::new(t0);
        assert_eq!(s.tick(at(10), seen(false, true)), SessionStep::Wait);
        // Shell reports Hidden (the game took the foreground), then the window comes up.
        assert_eq!(s.tick(at(21), seen(false, false)), SessionStep::Wait);
        assert_eq!(s.tick(at(25), seen(true, false)), SessionStep::Wait);
        // Guide shows the launcher over the game, the user returns to the game.
        assert_eq!(s.tick(at(26), seen(true, true)), SessionStep::Wait);
        assert_eq!(s.tick(at(40), seen(true, false)), SessionStep::Wait);
        // Game gone: bridged for GAME_GONE (window swaps), then over.
        assert_eq!(s.tick(at(87), seen(false, false)), SessionStep::Wait);
        assert_eq!(s.tick(at(90), seen(true, false)), SessionStep::Wait);
        assert_eq!(s.tick(at(91), seen(false, false)), SessionStep::Wait);
        assert_eq!(s.tick(at(96), seen(false, false)), SessionStep::End);
        // Played from the first window (25 s) until it went for good (91 s).
        assert_eq!(s.played(at(96)), Duration::from_secs(66));

        // No game process left: over at once.
        let mut s = GameSession::new(t0);
        assert_eq!(s.tick(at(5), seen(true, false)), SessionStep::Wait);
        let exited = Seen {
            game_process: false,
            ..seen(false, false)
        };
        assert_eq!(s.tick(at(60), exited), SessionStep::End);
    }

    #[test]
    fn session_start_hides_raises_and_gives_up() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let front = Seen {
            game_window: false,
            game_process: false,
            shell_shown: true,
            shell_focused: true,
            window_over_shell: false,
        };
        let mut s = GameSession::new(t0);
        let over = Seen {
            window_over_shell: true,
            ..front
        };
        assert_eq!(s.tick(at(5), over), SessionStep::Raise);
        assert_eq!(s.tick(at(40), front), SessionStep::Wait);
        assert_eq!(s.tick(at(50), front), SessionStep::Hide);
        assert_eq!(s.tick(at(181), Seen::default()), SessionStep::GiveUp);
        // Game window while the launcher is in front: the game goes in front of it.
        let mut s = GameSession::new(t0);
        let up = Seen {
            game_window: true,
            ..front
        };
        assert_eq!(s.tick(at(5), up), SessionStep::Front);
        assert!(s.running);
    }

    #[test]
    fn a_clicked_text_field_opens_the_keyboard_once() {
        let click = AgentEvent::Input(InputEvent::Clicked);
        let field = AgentEvent::TextFieldClicked { top: 1, bottom: 2 };
        assert_eq!(decide(&click, FULL_IDLE), vec![Action::CheckTextField]);
        assert_eq!(
            decide(&field, FULL_IDLE),
            vec![Action::ShowOsk { top: 1, bottom: 2 }]
        );
        let open = Snapshot {
            osk_visible: true,
            ..FULL_IDLE
        };
        let locked = Snapshot {
            locked: true,
            ..FULL_IDLE
        };
        for s in [open, locked] {
            assert_eq!(decide(&click, s), vec![]);
            assert_eq!(decide(&field, s), vec![]);
        }
    }

    #[test]
    fn a_connected_controller_is_told_to_the_open_launcher() {
        let connected = AgentEvent::Input(InputEvent::ControllerConnected {
            name: "DualSense Wireless Controller".into(),
        });
        assert_eq!(decide(&connected, FULL_IDLE), vec![]);
        assert_eq!(
            decide(&connected, snap(ShellMode::Full, true, true)),
            vec![Action::SendPad]
        );
    }

    #[test]
    fn osk_mapping() {
        assert_eq!(
            osk_input(&InputEvent::Nav(Nav::Accept)),
            Some(OskInput::Press)
        );
        assert_eq!(
            osk_input(&InputEvent::Nav(Nav::Back)),
            Some(OskInput::Close)
        );
        assert_eq!(osk_input(&InputEvent::Guide), None);
    }

    #[test]
    fn installs_go_to_the_store() {
        use sofa_core::library::Game;
        let uri = |id: &str, source, launch: &str| {
            let game = Game::new(
                id.into(),
                "x".into(),
                source,
                Launch::Uri { uri: launch.into() },
            );
            install_launch(&game).map(|l| match l {
                Launch::Uri { uri } => uri,
                Launch::Exe { .. } => unreachable!(),
            })
        };
        assert_eq!(
            uri("steam:620", Source::Steam, "steam://rungameid/620").as_deref(),
            Some("steam://install/620")
        );
        assert_eq!(
            uri(
                "epic:a",
                Source::Epic,
                "com.epicgames.launcher://apps/n%3Ai%3Aa?action=launch&silent=true"
            )
            .as_deref(),
            Some("com.epicgames.launcher://apps/n%3Ai%3Aa?action=install")
        );
        assert_eq!(
            uri("gog:1", Source::Gog, "goggalaxy://openGameView/1"),
            None
        );
    }
}
