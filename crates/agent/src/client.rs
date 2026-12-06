//! Store clients opened from the launcher: opening one and following its windows until the
//! user is done with it.
//!
//! The shell only names a [`Launcher`]; what is started comes from [`clients`].
//! A client that is closed stays in the tray, so its windows tell when the user is done, not
//! its process.

use std::time::{Duration, Instant};

use anyhow::Context;
use sofa_core::ipc::Launcher;
use sofa_core::library::clients::{self, Client};

use crate::library::{is_inside, normalize};
use crate::{foreground, launch};

/// Longest a client is waited for (a cold start, updating itself first).
const START_LIMIT: Duration = Duration::from_secs(90);

/// How long an opened client must have no window to count as closed. Bridges its window swaps
/// (updating, signing in, the main window). The launcher is behind it and in view meanwhile,
/// so waiting costs nothing.
const CLIENT_GONE: Duration = Duration::from_secs(15);

/// The same for a dialog: the launcher is hidden then, so it should come back soon.
const DIALOG_GONE: Duration = Duration::from_secs(3);

/// Open the client's main window (starting the client if needed) and follow it.
pub fn open(launcher: Launcher, now: Instant) -> anyhow::Result<ClientSession> {
    let client = clients::find(launcher).context("not installed")?;
    launch::start(&client.open)?;
    Ok(ClientSession::new(&client, CLIENT_GONE, now))
}

/// Follow the dialog a client is about to show (install, uninstall). Its windows that are
/// open already do not count: one of those staying open says nothing about the dialog.
pub fn expect_dialog(launcher: Launcher, now: Instant) -> Option<ClientSession> {
    let mut session = ClientSession::new(&clients::find(launcher)?, DIALOG_GONE, now);
    session.ignore = session.windows();
    Some(session)
}

/// A store client the user was sent to, until its windows are gone or the user is back in
/// the launcher.
#[derive(Debug, Clone)]
pub struct ClientSession {
    /// Install folder, normalised.
    dir: String,
    /// Folder in it with games, normalised.
    games: Option<String>,
    ignore: Vec<isize>,
    /// No window for this long: closed.
    gone: Duration,
    started: Instant,
    state: State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Starting,
    Up,
    /// Was up; no window since then.
    Gone(Instant),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Seen {
    /// A window of the client is up.
    pub window: bool,
    /// The launcher is shown and in front.
    pub shell_focused: bool,
    /// A library game is in front (started from the client).
    pub game: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Wait,
    /// The client's window came up: put it in front of the launcher.
    Front,
    /// The user closed the client: bring the launcher back.
    Return,
    /// The user is back in the launcher already (Guide).
    Back,
    /// Nothing to return from: a game took over, or no window ever came.
    Drop,
}

impl ClientSession {
    fn new(client: &Client, gone: Duration, now: Instant) -> Self {
        let dir = normalize(&client.dir.to_string_lossy());
        Self {
            games: client.games.map(|g| format!(r"{dir}\{g}")),
            dir,
            ignore: Vec::new(),
            gone,
            started: now,
            state: State::Starting,
        }
    }

    /// Whether the client has a window up.
    pub fn is_up(&self) -> bool {
        self.state == State::Up
    }

    /// The client's windows, top first, without the ignored ones.
    pub fn windows(&self) -> Vec<isize> {
        let mut windows = foreground::app_windows(|exe| self.owns(exe));
        windows.retain(|w| !self.ignore.contains(w));
        windows
    }

    /// Whether `exe` is part of the client. Its windows can belong to a helper in a subfolder
    /// (Steam's do); games installed inside its folder are not the client.
    fn owns(&self, exe: &str) -> bool {
        let exe = normalize(exe);
        is_inside(&exe, &self.dir) && !self.games.as_ref().is_some_and(|g| is_inside(&exe, g))
    }

    pub fn tick(&mut self, now: Instant, seen: Seen) -> Step {
        if seen.game {
            return Step::Drop;
        }
        match (self.state, seen.window) {
            (State::Up, true) if seen.shell_focused => Step::Back,
            (State::Up, true) => Step::Wait,
            (_, true) => {
                self.state = State::Up;
                Step::Front
            }
            (State::Up, false) => {
                self.state = State::Gone(now);
                Step::Wait
            }
            (State::Gone(since), false) if now.duration_since(since) >= self.gone => Step::Return,
            (State::Starting, false) if now.duration_since(self.started) >= START_LIMIT => {
                Step::Drop
            }
            (_, false) => Step::Wait,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(t0: Instant) -> ClientSession {
        ClientSession::new(
            &Client {
                dir: "c:/program files (x86)/steam".into(),
                games: Some("steamapps"),
                open: sofa_core::library::Launch::Uri { uri: String::new() },
            },
            DIALOG_GONE,
            t0,
        )
    }

    const NONE: Seen = Seen {
        window: false,
        shell_focused: false,
        game: false,
    };
    const WINDOW: Seen = Seen {
        window: true,
        ..NONE
    };
    const SHELL: Seen = Seen {
        shell_focused: true,
        ..NONE
    };

    #[test]
    fn steam_windows_are_the_clients_but_its_games_are_not() {
        let s = session(Instant::now());
        assert!(s.owns(r"C:\Program Files (x86)\Steam\Steam.exe"));
        assert!(s.owns(r"C:\Program Files (x86)\Steam\bin\cef\cef.win64\steamwebhelper.exe"));
        assert!(!s.owns(r"C:\Program Files (x86)\Steam\steamapps\common\Portal 2\portal2.exe"));
        assert!(!s.owns(r"C:\Program Files (x86)\SteamOther\x.exe"));
    }

    #[test]
    fn closing_the_client_returns_after_a_window_swap_would_be_over() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut s = session(t0);
        // The launcher stays in front while the client starts.
        assert_eq!(s.tick(at(1), SHELL), Step::Wait);
        assert_eq!(s.tick(at(20), WINDOW), Step::Front);
        assert!(s.is_up());
        assert_eq!(s.tick(at(21), WINDOW), Step::Wait);
        // Sign-in window to main window: the launcher behind them is in front meanwhile.
        assert_eq!(s.tick(at(30), SHELL), Step::Wait);
        assert!(!s.is_up());
        let swapped = Seen {
            window: true,
            ..SHELL
        };
        assert_eq!(s.tick(at(32), swapped), Step::Front);
        // Closed to the tray.
        assert_eq!(s.tick(at(40), NONE), Step::Wait);
        assert_eq!(s.tick(at(42), NONE), Step::Wait);
        assert_eq!(s.tick(at(43), NONE), Step::Return);
    }

    #[test]
    fn guide_ends_it_with_the_client_still_open() {
        let t0 = Instant::now();
        let mut s = session(t0);
        assert_eq!(s.tick(t0, WINDOW), Step::Front);
        let guide = Seen {
            shell_focused: true,
            ..WINDOW
        };
        assert_eq!(s.tick(t0, guide), Step::Back);
    }

    #[test]
    fn a_game_or_no_window_at_all_drops_it() {
        let t0 = Instant::now();
        let mut s = session(t0);
        assert_eq!(s.tick(t0, WINDOW), Step::Front);
        let game = Seen {
            game: true,
            ..WINDOW
        };
        assert_eq!(s.tick(t0, game), Step::Drop);
        let mut s = session(t0);
        assert_eq!(s.tick(t0 + START_LIMIT / 2, NONE), Step::Wait);
        assert_eq!(s.tick(t0 + START_LIMIT, NONE), Step::Drop);
    }
}
