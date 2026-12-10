//! What the Guide overlay does to the system: close the game, read and set the Windows
//! power mode, swap the display (blocking Win32 calls, all quick), and close Steam's own
//! overlay, which answers the same button.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use sofa_core::ipc::PowerMode;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_TOPOLOGY_ID,
    DISPLAYCONFIG_TOPOLOGY_INTERNAL, GetDisplayConfigBufferSizes, QDC_DATABASE_CURRENT,
    QueryDisplayConfig, SDC_APPLY, SDC_TOPOLOGY_EXTERNAL, SDC_TOPOLOGY_INTERNAL, SetDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
use windows::core::GUID;

/// Ask a window to close, as its close button would (the game may ask to save first).
pub fn close_window(hwnd: HWND) -> bool {
    // SAFETY: posting a message to a window handle; a stale handle only fails.
    unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// How long after going back to the game Steam's overlay may still come up.
const STEAM_OVERLAY_WAIT: Duration = Duration::from_secs(4);
const STEAM_OVERLAY_TRIES: u8 = 3;

/// Steam opens its overlay on the Guide button too, and shows it once the game is back in
/// front: close it with its own shortcut. Steam writes to a log when it shows and hides the
/// overlay; without a line saying it is open, nothing is pressed. `game` is the window in
/// front (an `HWND`); nothing is pressed while another one is.
pub fn close_steam_overlay(game: isize) {
    let Some(root) = sofa_core::library::steam::find_root() else {
        return;
    };
    std::thread::spawn(move || {
        let shortcut = sofa_core::library::steam::overlay_shortcut(&root);
        let shortcut = shortcut.as_deref().unwrap_or("Shift\tKEY_TAB");
        let Some(keys) = steam_keys(shortcut) else {
            tracing::warn!(shortcut, "no key sofa knows to close Steam's overlay");
            return;
        };
        let log = root.join("logs").join("gameoverlay_renderer.txt");
        let start = Instant::now();
        let mut tries = 0;
        while start.elapsed() < STEAM_OVERLAY_WAIT && tries < STEAM_OVERLAY_TRIES {
            std::thread::sleep(Duration::from_millis(100));
            if crate::foreground::foreground_window() != game {
                continue;
            }
            if !steam_overlay_open(&log) {
                if tries > 0 {
                    return;
                }
                continue;
            }
            tries += 1;
            match sofa_input::hold_keys(&keys) {
                Ok(()) => tracing::info!(tries, "closing Steam's overlay"),
                Err(e) => tracing::warn!("closing Steam's overlay: {e}"),
            }
            // Its answer, or the next press opens it again.
            std::thread::sleep(Duration::from_millis(700));
        }
    });
}

/// Virtual keys of a shortcut as Steam writes it: `Shift<tab>KEY_TAB`.
fn steam_keys(shortcut: &str) -> Option<Vec<u16>> {
    let names: Vec<String> = (shortcut.split_whitespace())
        .map(|k| k.trim_start_matches("KEY_").replace("PAD_", "Numpad"))
        .collect();
    sofa_input::keys::parse_chord(&names.join("+")).ok()
}

fn steam_overlay_open(log: &Path) -> bool {
    /// The end of the log is enough: both lines come with few others.
    const TAIL: u64 = 64 * 1024;
    let read = || -> std::io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(log)?;
        let len = file.metadata()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(TAIL)))?;
        let mut tail = Vec::new();
        file.read_to_end(&mut tail)?;
        Ok(tail)
    };
    read().is_ok_and(|tail| last_says_open(&String::from_utf8_lossy(&tail)))
}

/// Whether the last show/hide line of Steam's overlay log is a show, and the game did not
/// end after it (a game that ends with the overlay open writes no hide line).
fn last_says_open(log: &str) -> bool {
    let shown = log.rfind("Showing overlay");
    shown > log.rfind("Hiding overlay") && shown > log.rfind("GameOverlayRenderer.dll detaching")
}

/// Whether Steam's overlay is open over a game, for the input mode: the controller mouse
/// works in it. Steam writes a new log per game; it is read again only when it changed.
#[derive(Default)]
pub struct SteamOverlay {
    /// `None` until first asked; then the log's path, if Steam is installed.
    log: Option<Option<std::path::PathBuf>>,
    /// The log's size and time when last read.
    seen: Option<(u64, std::time::SystemTime)>,
    open: bool,
}

impl SteamOverlay {
    pub fn is_open(&mut self) -> bool {
        let log = self.log.get_or_insert_with(|| {
            sofa_core::library::steam::find_root()
                .map(|root| root.join("logs").join("gameoverlay_renderer.txt"))
        });
        let Some(log) = log else {
            return false;
        };
        let now = std::fs::metadata(&*log)
            .ok()
            .and_then(|m| Some((m.len(), m.modified().ok()?)));
        if now != self.seen {
            self.seen = now;
            self.open = now.is_some() && steam_overlay_open(log);
        }
        self.open
    }
}

// The power-mode slider's overlay schemes. Not in the SDK headers; the calls Settings uses
// (as documented by e.g. PowerToys and Lenovo Legion Toolkit).
const EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const BALANCED: GUID = GUID::zeroed();
const PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

// raw-dylib: the SDK import library lacks these exports.
#[link(name = "powrprof", kind = "raw-dylib")]
unsafe extern "system" {
    fn PowerGetEffectiveOverlayScheme(guid: *mut GUID) -> u32;
    fn PowerSetActiveOverlayScheme(guid: GUID) -> u32;
}

/// The current power mode; `None` if Windows has none (an older build, a custom plan).
pub fn power_mode() -> Option<PowerMode> {
    let mut guid = GUID::zeroed();
    // SAFETY: writes one GUID.
    if unsafe { PowerGetEffectiveOverlayScheme(&mut guid) } != 0 {
        return None;
    }
    match guid {
        EFFICIENCY => Some(PowerMode::Efficiency),
        BALANCED => Some(PowerMode::Balanced),
        PERFORMANCE => Some(PowerMode::Performance),
        // ponytail: the battery-only "better battery" scheme reads as unknown.
        _ => None,
    }
}

pub fn set_power_mode(mode: PowerMode) -> anyhow::Result<()> {
    let guid = match mode {
        PowerMode::Efficiency => EFFICIENCY,
        PowerMode::Balanced => BALANCED,
        PowerMode::Performance => PERFORMANCE,
    };
    // SAFETY: plain call with a GUID by value.
    let err = unsafe { PowerSetActiveOverlayScheme(guid) };
    if err != 0 {
        bail!("PowerSetActiveOverlayScheme failed: {err}");
    }
    Ok(())
}

/// Swap the output between the two displays: "PC screen only" becomes "second screen
/// only" and anything else (second only, extend, duplicate) becomes "PC screen only",
/// as Win+P does. Windows remembers each topology's resolution and refresh rate.
pub fn swap_display() -> anyhow::Result<()> {
    let to = if current_topology()? == DISPLAYCONFIG_TOPOLOGY_INTERNAL {
        SDC_TOPOLOGY_EXTERNAL
    } else {
        SDC_TOPOLOGY_INTERNAL
    };
    // SAFETY: no arrays: the topology flag picks a stored configuration.
    let err = unsafe { SetDisplayConfig(None, None, SDC_APPLY | to) };
    if err != ERROR_SUCCESS.0 as i32 {
        bail!("SetDisplayConfig failed: {err}");
    }
    Ok(())
}

fn current_topology() -> anyhow::Result<DISPLAYCONFIG_TOPOLOGY_ID> {
    let (mut paths, mut modes) = (0u32, 0u32);
    // SAFETY: the sizes size the arrays passed next.
    unsafe { GetDisplayConfigBufferSizes(QDC_DATABASE_CURRENT, &mut paths, &mut modes) }
        .ok()
        .context("GetDisplayConfigBufferSizes")?;
    let mut path_array = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
    let mut mode_array = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
    let mut topology = DISPLAYCONFIG_TOPOLOGY_ID::default();
    // SAFETY: arrays as large as the counts say.
    unsafe {
        QueryDisplayConfig(
            QDC_DATABASE_CURRENT,
            &mut paths,
            path_array.as_mut_ptr(),
            &mut modes,
            mode_array.as_mut_ptr(),
            Some(&mut topology),
        )
    }
    .ok()
    .context("QueryDisplayConfig")?;
    Ok(topology)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_overlay_state_from_its_log() {
        let shown = "19:57:22 - Showing overlay and saving cursor show count: -2
";
        let hidden = "19:57:30 - Hiding overlay and restoring cursor show count: -2
";
        assert!(!last_says_open(""));
        assert!(last_says_open(shown));
        assert!(!last_says_open(&format!("{shown}{hidden}")));
        assert!(last_says_open(&format!(
            "{shown}{hidden}{shown}other
"
        )));
        let ended = "19:58:00 - GameOverlayRenderer.dll detaching\n";
        assert!(
            !last_says_open(&format!("{shown}{ended}")),
            "game ended with it open"
        );
    }

    #[test]
    fn steam_shortcuts() {
        let keys = |s: &str| sofa_input::keys::parse_chord(s).ok();
        assert_eq!(steam_keys("Shift\tKEY_TAB"), keys("Shift+Tab"));
        assert_eq!(steam_keys("CTRL\tShift\tKEY_F10"), keys("Ctrl+Shift+F10"));
        assert_eq!(steam_keys("ALT\tKEY_PAD_5"), keys("Alt+Numpad5"));
        assert!(steam_keys("KEY_BACKQUOTE").is_some());
        assert_eq!(steam_keys("KEY_NONE"), None, "switched off");
        assert_eq!(steam_keys(""), None);
    }

    /// Reads only; never changes the mode or the displays.
    #[test]
    fn reads_power_mode_and_topology() {
        println!("power mode: {:?}", power_mode());
        println!("topology: {:?}", current_topology().unwrap());
    }
}
