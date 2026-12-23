//! Agent <-> shell messages, sent as newline-delimited JSON over [`pipe_name`].
//!
//! The agent owns input and data; the shell only renders. So controller input
//! reaches the shell as [`Nav`] events, never as raw pad state.

use serde::{Deserialize, Serialize};

use crate::library::{Achievement, ArtFit, GameTile};
use crate::settings::{CaseColor, PadStyle};

/// Base name of the pipe the agent listens on; the real name adds the session id
/// ([`pipe_name`]) because the pipe namespace is shared by every session on the machine.
pub const PIPE_PREFIX: &str = r"\\.\pipe\sofa";

/// Environment variable the agent sets on the shells it starts; a shell without it was
/// started some other way (a shortcut) and hands over to the agent.
pub const FROM_AGENT_ENV: &str = "SOFA_FROM_AGENT";
/// Set with it when the shell must stay hidden until the agent sends Show (Guide mid-game).
pub const START_HIDDEN_ENV: &str = "SOFA_START_HIDDEN";

/// `\\.\pipe\sofa-<session>`.
pub fn pipe_name_for_session(session: u32) -> String {
    format!("{PIPE_PREFIX}-{session}")
}

/// The pipe name for this process's session (agent and shell run in the same session).
/// Falls back to [`PIPE_PREFIX`] if the session cannot be queried.
pub fn pipe_name() -> String {
    crate::winsec::current_session_id()
        .map_or_else(|| PIPE_PREFIX.to_owned(), pipe_name_for_session)
}

/// Longest accepted line (one message). A peer sending more without a newline is broken
/// or hostile: drop the connection rather than buffer without bound.
pub const MAX_LINE: usize = 1 << 20;

/// Navigation input the agent forwards to the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Nav {
    Up,
    Down,
    Left,
    Right,
    Accept,
    Back,
    Menu,
    Guide,
    /// View / Back / Select button (launcher: hide or un-hide the focused game).
    View,
    /// Right shoulder button (launcher: show or leave the hidden games).
    RightShoulder,
    /// Left shoulder button (launcher: next sort order / view).
    LeftShoulder,
    /// X / Square (launcher: the focused game's controller, virtual Xbox pad or direct).
    West,
    /// Left stick click (launcher: next carousel layout).
    Layout,
    /// Right stick click (launcher: art picker for the focused game).
    Art,
    /// Y / Triangle (launcher: settings menu).
    Settings,
    /// Right trigger (launcher: search).
    Search,
    /// Left trigger (launcher: show the games not installed too, or only the installed).
    Installed,
}

/// A kind of SteamGridDB art.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtKind {
    /// Portrait case art.
    Grid,
    /// Wide background.
    Hero,
    /// Transparent title logo.
    Logo,
    /// What is printed on the disc (square covers first).
    Disc,
}

/// One image the art picker offers: SteamGridDB's id and a local thumbnail.
/// A secret inside a message (the SteamGridDB key typed in setup): its `Debug` shows
/// nothing, so a logged message cannot leak it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// A TV found on the network during setup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundTv {
    pub ip: String,
    pub mac: String,
    pub name: String,
}

/// A store client the shell can ask for. A closed list on purpose: the agent decides what is
/// started, the shell never names a program or address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Launcher {
    Steam,
    Epic,
    Xbox,
    Gog,
    Ea,
    Ubisoft,
    Rockstar,
    Battlenet,
}

/// A Windows Settings page setup opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowsPage {
    Bluetooth,
    SignIn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtChoice {
    pub id: u64,
    pub thumb: String,
}

/// Game ids of showcase mode's stand-in games (the shell's, not the library's): their art
/// is looked up like any game's but answered with [`ToShell::ShowcaseArt`], never stored.
pub const SHOWCASE_PREFIX: &str = "showcase:";

/// Agent -> shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToShell {
    Nav {
        nav: Nav,
    },
    /// Right stick position in percent (-100..100, +x right, +y down; 0 inside the
    /// deadzone), sent on change while the launcher is in front: tilts the focused case.
    Tilt {
        x: i8,
        y: i8,
    },
    Show,
    Hide,
    /// Show the launcher directly behind the window in front (a running game) without
    /// activating it: when the game closes, the launcher is what is left, not the desktop.
    Backdrop,
    /// The Guide overlay over the running `game` (`None` closes it, the game is gone).
    /// `power_mode` is the current Windows power mode, `None` if it cannot be read.
    Overlay {
        game: Option<String>,
        power_mode: Option<PowerMode>,
        /// Id of the game whose disc is out, for a shell started again mid-game. With
        /// `game: None` that game just ended: the disc goes back in.
        disc: Option<String>,
        /// The game minimised itself behind the menu, which then covers the desktop.
        #[serde(default)]
        minimized: bool,
        /// Seconds until the sleep timer puts the PC to sleep, `None` if it is off.
        #[serde(default)]
        sleep_in: Option<u32>,
    },
    /// The whole library in library order, hidden games flagged with `hidden` (the shell
    /// leaves them out unless the user asks to see them); the shell sorts. Sent after the
    /// shell's `Hello` and after every change.
    Library {
        games: Vec<GameTile>,
    },
    /// A store scan started (`true`) or finished (`false`). Sent on every change and
    /// after the shell's `Hello`.
    Scanning {
        active: bool,
    },
    /// The store clients on this PC. Sent after the shell's `Hello` and after every scan.
    Launchers {
        launchers: Vec<Launcher>,
    },
    /// Button glyphs of the connected controller. Sent after the shell's `Hello` and when
    /// a controller connects.
    Pad {
        style: PadStyle,
        /// ViGEmBus is missing, so non-Steam games get no virtual Xbox pad.
        vigem_missing: bool,
        /// A controller is connected (none: the launcher shows keyboard keys).
        #[serde(default)]
        connected: bool,
    },
    /// All settings ([`crate::settings::Settings::for_shell`]: no TV token). Sent after
    /// the shell's `Hello` and after every change.
    Settings {
        settings: serde_json::Value,
    },
    /// Updates: this version, a newer one if found, whether it is being downloaded, and
    /// why the last try failed. Answer to [`ToAgent::UpdateStatus`], and sent on changes.
    Update {
        current: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        available: Option<String>,
        busy: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
    },
    /// Answer to [`ToAgent::Achievements`]: empty when Steam has none cached for it.
    Achievements {
        game_id: String,
        list: Vec<Achievement>,
    },
    /// Answer to [`ToAgent::ExportDiagnostics`]: the zip's path, or `None` if it failed.
    Diagnostics {
        file: Option<String>,
    },
    /// Answer to [`ToAgent::FindArt`]. `problem` says why there are no choices (no key,
    /// offline); an empty list without one means SteamGridDB has none. `search` is the
    /// request's; `game`: the SteamGridDB game the choices are for.
    ArtChoices {
        game_id: String,
        kind: ArtKind,
        choices: Vec<ArtChoice>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        game: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
    },
    /// Art picked for a showcase game ([`SHOWCASE_PREFIX`]): the downloaded file, kept out
    /// of the library.
    ShowcaseArt {
        game_id: String,
        kind: ArtKind,
        file: String,
    },
    /// Setup: what is set up already (answer to [`ToAgent::SetupStatus`]).
    SetupStatus {
        /// A SteamGridDB key is stored.
        art_key: bool,
        /// The lock-screen PIN pad (sofa-logon service) is installed.
        logon_service: bool,
    },
    /// Setup: the TVs found ([`ToAgent::FindTvs`]).
    Tvs {
        tvs: Vec<FoundTv>,
    },
    /// Setup: pairing done ([`ToAgent::PairTv`]); `problem` says why it failed.
    TvPaired {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
    },
    /// Setup: the key is stored ([`ToAgent::SetArtKey`]); `problem` says why not.
    ArtKeySaved {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        problem: Option<String>,
    },
}

/// Shell -> agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToAgent {
    /// First message after connecting. `pid` lets the agent recognise a shell it did not
    /// start (e.g. `npm run tauri dev`) as "the launcher is in front".
    Hello {
        version: String,
        pid: u32,
    },
    Launch {
        game_id: String,
    },
    /// The restarted launcher is drawn: the cover screen can go.
    Ready,
    /// The shell hid its window (close button, Back).
    Hidden,
    /// The launcher is in a window (`true`) or full screen: in a window, being shown is not
    /// being in front.
    Windowed {
        on: bool,
    },
    /// Scan the stores again.
    Rescan,
    SetFavorite {
        game_id: String,
        favorite: bool,
    },
    /// Give a game the real controller instead of the virtual Xbox pad (or back).
    SetDirectPad {
        game_id: String,
        direct_pad: bool,
    },
    /// Hide a library game (sets its `hidden` flag; unknown ids are ignored).
    Hide {
        game_id: String,
    },
    /// Show a hidden game again.
    Unhide {
        game_id: String,
    },
    /// Hand a game to its store's (or Windows') uninstaller; ignored unless the game's
    /// tile offers it.
    Uninstall {
        game_id: String,
    },
    /// Open a store client's own window; the launcher comes back when it is closed.
    OpenLauncher {
        launcher: Launcher,
    },
    /// Back to the running game (overlay), once the button that asked is released.
    Resume,
    /// Ask the running game to close (overlay).
    CloseGame,
    Power {
        action: PowerAction,
    },
    SetPowerMode {
        mode: PowerMode,
    },
    /// Start the sleep timer (again), `None` stops it. It also stops with the game.
    SetSleepTimer {
        minutes: Option<u8>,
    },
    /// Swap the output between the two displays (TV <-> monitor).
    SwapDisplay,
    /// Display and Controller settings back to their defaults
    /// ([`crate::settings::Settings::with_display_and_controller_defaults`]); answered with
    /// [`ToShell::Settings`].
    ResetSettings,
    /// Zip logs, settings (no secrets) and the game list to the Desktop (answered with
    /// [`ToShell::Diagnostics`]).
    ExportDiagnostics,
    /// A Steam game's achievements, for its details (answered with [`ToShell::Achievements`]).
    Achievements {
        game_id: String,
    },
    /// Ask for [`ToShell::Update`].
    UpdateStatus,
    /// Download the available update, then hand over to its setup (sofa closes).
    InstallUpdate,
    /// List SteamGridDB art for a game (answered with [`ToShell::ArtChoices`]); `search`:
    /// under this name, when the automatic match is the wrong game. `title`: for a game
    /// not in the library (showcase mode's [`SHOWCASE_PREFIX`] ids).
    FindArt {
        game_id: String,
        kind: ArtKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    /// Use one of the last offered choices (`None`: drop the art, back to the generated
    /// cover). Ids the agent did not offer are ignored.
    SetArt {
        game_id: String,
        kind: ArtKind,
        id: Option<u64>,
    },
    /// A game's case colour (`None`: back to the setting).
    SetCaseColor {
        game_id: String,
        color: Option<CaseColor>,
    },
    /// Where a game's cover sits in its case, or with `disc` the art on its disc (`None`:
    /// filling it).
    SetArtFit {
        game_id: String,
        fit: Option<ArtFit>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        disc: bool,
    },
    /// Change one setting from the launcher's menu: `path` is a JSON pointer such as
    /// `/ui/hints` (see [`crate::settings::Settings::with_change`]).
    SetSetting {
        path: String,
        value: serde_json::Value,
    },
    /// Several [`ToAgent::SetSetting`] changes at once, saved once (a Display preset):
    /// `[path, value]` pairs, all or none applied.
    SetSettings {
        changes: Vec<(String, serde_json::Value)>,
    },
    /// Setup: answered with [`ToShell::SetupStatus`].
    SetupStatus,
    /// Setup: search the network for TVs (answered with [`ToShell::Tvs`]).
    FindTvs,
    /// Setup: pair with a found TV and save it (answered with [`ToShell::TvPaired`]).
    PairTv {
        ip: String,
        mac: String,
    },
    /// Setup: check and store the SteamGridDB key (answered with [`ToShell::ArtKeySaved`]),
    /// then fetch missing art.
    SetArtKey {
        key: Secret,
    },
    /// Setup: open a Windows Settings page.
    OpenWindowsSettings {
        page: WindowsPage,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerAction {
    Sleep,
    Restart,
    ShutDown,
}

/// The Windows 11 power mode (Settings > Power).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerMode {
    Efficiency,
    Balanced,
    Performance,
}

/// Encode one message as a single newline-terminated JSON line.
pub fn encode<T: Serialize>(msg: &T) -> serde_json::Result<String> {
    let mut line = serde_json::to_string(msg)?;
    line.push('\n');
    Ok(line)
}

/// Decode one line produced by [`encode`] (trailing newline optional).
pub fn decode<'a, T: Deserialize<'a>>(line: &'a str) -> serde_json::Result<T> {
    serde_json::from_str(line.trim_end())
}

/// A line longer than the splitter's limit arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("message line longer than {0} bytes")]
pub struct LineTooLong(pub usize);

/// Splits a byte stream into newline-terminated lines with a length cap ([`MAX_LINE`]).
///
/// Feed it whatever each `read` returned; it hands back the complete lines (without the
/// newline, invalid UTF-8 replaced) and keeps the unfinished tail. Pure, so both ends of
/// the pipe can use it with any I/O.
#[derive(Debug)]
pub struct LineSplitter {
    buf: Vec<u8>,
    max: usize,
}

impl Default for LineSplitter {
    fn default() -> Self {
        Self::new(MAX_LINE)
    }
}

impl LineSplitter {
    /// A splitter that rejects lines longer than `max` bytes (newline excluded).
    pub fn new(max: usize) -> Self {
        Self {
            buf: Vec::new(),
            max,
        }
    }

    /// Append `bytes`; return the lines they completed. After an error the stream is out
    /// of sync: drop the connection.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, LineTooLong> {
        self.buf.extend_from_slice(bytes);
        let mut lines = Vec::new();
        let mut start = 0;
        while let Some(offset) = self.buf[start..].iter().position(|&b| b == b'\n') {
            let end = start + offset;
            if end - start > self.max {
                return Err(LineTooLong(self.max));
            }
            lines.push(String::from_utf8_lossy(&self.buf[start..end]).into_owned());
            start = end + 1;
        }
        self.buf.drain(..start);
        if self.buf.len() > self.max {
            return Err(LineTooLong(self.max));
        }
        Ok(lines)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Source;

    #[test]
    fn wire_format_is_tagged_json_line() {
        let line = encode(&ToShell::Nav { nav: Nav::Accept }).unwrap();
        assert_eq!(line, "{\"type\":\"nav\",\"nav\":\"accept\"}\n");
    }

    #[test]
    fn round_trip() {
        let msg = ToAgent::Launch {
            game_id: "steam:1174180".into(),
        };
        let back: ToAgent = decode(&encode(&msg).unwrap()).unwrap();
        assert_eq!(back, msg);
    }

    #[test]
    fn hello_carries_pid() {
        let msg = ToAgent::Hello {
            version: "0.1.0".into(),
            pid: 4242,
        };
        let line = encode(&msg).unwrap();
        assert_eq!(
            line,
            "{\"type\":\"hello\",\"version\":\"0.1.0\",\"pid\":4242}\n"
        );
        assert_eq!(decode::<ToAgent>(&line).unwrap(), msg);
    }

    #[test]
    fn library_commands_wire_format() {
        let cases = [
            (ToAgent::Rescan, r#"{"type":"rescan"}"#),
            (
                ToAgent::ExportDiagnostics,
                r#"{"type":"export_diagnostics"}"#,
            ),
            (ToAgent::ResetSettings, r#"{"type":"reset_settings"}"#),
            (ToAgent::UpdateStatus, r#"{"type":"update_status"}"#),
            (ToAgent::InstallUpdate, r#"{"type":"install_update"}"#),
            (
                ToAgent::SetFavorite {
                    game_id: "steam:620".into(),
                    favorite: true,
                },
                r#"{"type":"set_favorite","game_id":"steam:620","favorite":true}"#,
            ),
            (
                ToAgent::SetDirectPad {
                    game_id: "epic:x".into(),
                    direct_pad: true,
                },
                r#"{"type":"set_direct_pad","game_id":"epic:x","direct_pad":true}"#,
            ),
            (
                ToAgent::Hide {
                    game_id: "epic:x".into(),
                },
                r#"{"type":"hide","game_id":"epic:x"}"#,
            ),
            (
                ToAgent::Unhide {
                    game_id: "epic:x".into(),
                },
                r#"{"type":"unhide","game_id":"epic:x"}"#,
            ),
            (ToAgent::Hidden, r#"{"type":"hidden"}"#),
            (ToAgent::Resume, r#"{"type":"resume"}"#),
            (ToAgent::CloseGame, r#"{"type":"close_game"}"#),
            (
                ToAgent::Power {
                    action: PowerAction::ShutDown,
                },
                r#"{"type":"power","action":"shut_down"}"#,
            ),
            (
                ToAgent::SetPowerMode {
                    mode: PowerMode::Performance,
                },
                r#"{"type":"set_power_mode","mode":"performance"}"#,
            ),
            (
                ToAgent::SetSleepTimer { minutes: Some(30) },
                r#"{"type":"set_sleep_timer","minutes":30}"#,
            ),
            (ToAgent::SwapDisplay, r#"{"type":"swap_display"}"#),
            (
                ToAgent::FindArt {
                    game_id: "epic:x".into(),
                    kind: ArtKind::Grid,
                    search: None,
                    title: None,
                },
                r#"{"type":"find_art","game_id":"epic:x","kind":"grid"}"#,
            ),
            (
                ToAgent::FindArt {
                    game_id: "epic:x".into(),
                    kind: ArtKind::Logo,
                    search: Some("hades".into()),
                    title: Some("Hades".into()),
                },
                r#"{"type":"find_art","game_id":"epic:x","kind":"logo","search":"hades","title":"Hades"}"#,
            ),
            (
                ToAgent::SetArt {
                    game_id: "epic:x".into(),
                    kind: ArtKind::Logo,
                    id: Some(7),
                },
                r#"{"type":"set_art","game_id":"epic:x","kind":"logo","id":7}"#,
            ),
            (
                ToAgent::SetCaseColor {
                    game_id: "epic:x".into(),
                    color: Some(CaseColor::Blue),
                },
                r#"{"type":"set_case_color","game_id":"epic:x","color":"blue"}"#,
            ),
            (
                ToAgent::SetCaseColor {
                    game_id: "epic:x".into(),
                    color: None,
                },
                r#"{"type":"set_case_color","game_id":"epic:x","color":null}"#,
            ),
            (
                ToAgent::SetArtFit {
                    game_id: "epic:x".into(),
                    fit: Some(ArtFit {
                        zoom: 120,
                        x: -50,
                        y: 30,
                    }),
                    disc: false,
                },
                r#"{"type":"set_art_fit","game_id":"epic:x","fit":{"zoom":120,"x":-50,"y":30}}"#,
            ),
            (
                ToAgent::SetArtFit {
                    game_id: "epic:x".into(),
                    fit: None,
                    disc: true,
                },
                r#"{"type":"set_art_fit","game_id":"epic:x","fit":null,"disc":true}"#,
            ),
        ];
        for (msg, json) in cases {
            assert_eq!(encode(&msg).unwrap(), format!("{json}\n"));
            assert_eq!(decode::<ToAgent>(json).unwrap(), msg);
        }
    }

    #[test]
    fn only_known_launchers_can_be_opened() {
        let open = |l: &str| {
            decode::<ToAgent>(&format!(r#"{{"type":"open_launcher","launcher":{l}}}"#)).ok()
        };
        assert_eq!(
            open(r#""steam""#),
            Some(ToAgent::OpenLauncher {
                launcher: Launcher::Steam
            })
        );
        assert_eq!(open(r#""cmd.exe""#), None);
        assert_eq!(open(r#""steam://run/1""#), None);
        assert_eq!(
            encode(&ToShell::Launchers {
                launchers: vec![Launcher::Steam]
            })
            .unwrap(),
            "{\"type\":\"launchers\",\"launchers\":[\"steam\"]}\n"
        );
    }

    #[test]
    fn scanning_and_new_nav_wire_format() {
        let line = encode(&ToShell::Scanning { active: true }).unwrap();
        assert_eq!(line, "{\"type\":\"scanning\",\"active\":true}\n");
        let line = encode(&ToShell::Nav {
            nav: Nav::RightShoulder,
        })
        .unwrap();
        assert_eq!(line, "{\"type\":\"nav\",\"nav\":\"right_shoulder\"}\n");
        assert_eq!(decode::<Nav>("\"view\"").unwrap(), Nav::View);
        assert_eq!(decode::<Nav>("\"layout\"").unwrap(), Nav::Layout);
        assert_eq!(decode::<Nav>("\"art\"").unwrap(), Nav::Art);
        let line = encode(&ToShell::ArtChoices {
            game_id: "steam:620".into(),
            kind: ArtKind::Hero,
            choices: vec![ArtChoice {
                id: 3,
                thumb: "t.png".into(),
            }],
            search: None,
            game: None,
            problem: None,
        })
        .unwrap();
        assert_eq!(
            line,
            "{\"type\":\"art_choices\",\"game_id\":\"steam:620\",\"kind\":\"hero\",\"choices\":[{\"id\":3,\"thumb\":\"t.png\"}]}
"
        );
        let line = encode(&ToShell::Pad {
            style: PadStyle::Playstation,
            vigem_missing: false,
            connected: true,
        })
        .unwrap();
        assert_eq!(
            line,
            "{\"type\":\"pad\",\"style\":\"playstation\",\"vigem_missing\":false,\"connected\":true}\n"
        );
        let line = encode(&ToShell::Overlay {
            game: Some("Portal 2".into()),
            power_mode: Some(PowerMode::Balanced),
            disc: None,
            minimized: false,
            sleep_in: Some(1800),
        })
        .unwrap();
        assert_eq!(
            line,
            "{\"type\":\"overlay\",\"game\":\"Portal 2\",\"power_mode\":\"balanced\",\"disc\":null,\"minimized\":false,\"sleep_in\":1800}\n"
        );
    }

    #[test]
    fn pipe_name_is_per_session() {
        assert_eq!(pipe_name_for_session(3), r"\\.\pipe\sofa-3");
        assert!(
            pipe_name().starts_with(r"\\.\pipe\sofa-"),
            "{}",
            pipe_name()
        );
    }

    /// Worst realistic tile: long title, both art paths, every flag set.
    fn big_tile(i: usize) -> GameTile {
        let art = |kind: &str| {
            Some(format!(
                r"C:\Users\SomeLongUserName\AppData\Roaming\sofa\art\steam_{i:07}_{kind}.png"
            ))
        };
        GameTile {
            id: format!("steam:{}", 1_000_000 + i),
            title: format!("A Rather Long Game Title: The Definitive Edition, Part {i}"),
            source: Source::Steam,
            installed: true,
            update_pending: true,
            uninstall: false,
            favorite: true,
            hidden: false,
            direct_pad: false,
            pad_manual: false,
            last_played: Some(1_790_000_000 + i as u64),
            playtime_secs: 0,
            grid: art("grid"),
            hero: art("hero"),
            logo: art("logo"),
            // Only there for games the user gave one.
            disc: None,
            disc_fit: None,
            icon: None,
            case_color: Some(CaseColor::Platform),
            art_fit: None,
            art_search: None,
            about: None,
        }
    }

    #[test]
    fn library_message_round_trip() {
        let msg = ToShell::Library {
            games: vec![big_tile(1)],
        };
        let line = encode(&msg).unwrap();
        assert!(line.starts_with(r#"{"type":"library","games":[{"id":"steam:1000001""#));
        assert_eq!(decode::<ToShell>(&line).unwrap(), msg);
    }

    #[test]
    fn library_of_2000_games_fits_one_line() {
        let msg = ToShell::Library {
            games: (0..2000).map(big_tile).collect(),
        };
        let line = encode(&msg).unwrap();
        assert!(
            line.len() < MAX_LINE,
            "{} bytes for 2000 games exceeds MAX_LINE",
            line.len()
        );
        let mut s = LineSplitter::default();
        let lines = s.push(line.as_bytes()).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(decode::<ToShell>(&lines[0]).unwrap(), msg);
    }

    #[test]
    fn splitter_handles_partial_and_multiple_lines() {
        let mut s = LineSplitter::new(16);
        assert_eq!(s.push(b"ab").unwrap(), Vec::<String>::new());
        assert_eq!(s.push(b"c\nde\n\nf").unwrap(), vec!["abc", "de", ""]);
        assert_eq!(s.push(b"g\n").unwrap(), vec!["fg"]);
        assert_eq!(s.push(b"").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn splitter_caps_line_length() {
        let mut s = LineSplitter::new(4);
        assert_eq!(s.push(b"1234\n").unwrap(), vec!["1234"]);
        // Complete but too long.
        assert_eq!(s.push(b"12345\n"), Err(LineTooLong(4)));
        // Unfinished and already too long.
        let mut s = LineSplitter::new(4);
        assert_eq!(s.push(b"123"), Ok(vec![]));
        assert_eq!(s.push(b"45"), Err(LineTooLong(4)));
    }

    #[test]
    fn splitter_replaces_invalid_utf8() {
        let mut s = LineSplitter::default();
        assert_eq!(s.push(b"a\xffb\n").unwrap(), vec!["a\u{fffd}b"]);
    }
}
