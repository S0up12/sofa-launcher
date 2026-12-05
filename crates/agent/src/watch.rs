//! Rescan the library when a store installs or removes a game, without polling.
//!
//! One thread waits on OS change notifications: the installed-programs registry keys
//! (Steam, GOG, Rockstar, EA, Ubisoft and Battle.net add an entry there), the Epic
//! manifests folder and each Steam library's `steamapps` folder (app manifests change when
//! a download finishes). Changes come in bursts during an install, so the rescan waits
//! until things have been quiet for [`QUIET`] (or [`MAX_WAIT`] after the first change).
//! ponytail: Xbox and plain game folders are not watched; a manual rescan or the next
//! start picks those up.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use sofa_core::library::{epic, steam};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FindFirstChangeNotificationW,
    FindNextChangeNotification,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_NOTIFY, KEY_WOW64_32KEY, KEY_WOW64_64KEY,
    REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, REG_SAM_FLAGS, RegNotifyChangeKeyValue,
    RegOpenKeyExW,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForMultipleObjects};
use windows::core::{HSTRING, w};

use crate::events::{AgentEvent, EventSender};

/// Rescan once nothing changed for this long.
const QUIET: Duration = Duration::from_secs(8);
/// ...or this long after the first change, while a download keeps writing.
const MAX_WAIT: Duration = Duration::from_secs(60);

/// Start the watcher thread. Sends [`AgentEvent::StoresChanged`] after each burst.
pub fn spawn(events: EventSender) {
    let spawned = std::thread::Builder::new()
        .name("sofa-store-watch".into())
        .spawn(move || {
            if let Err(e) = run(&events) {
                tracing::warn!("store watcher stopped: {e}");
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("store watcher not started: {e}");
    }
}

/// What is watched; the index is the position in the wait list.
enum Source {
    Key(HKEY),
    Dir,
}

fn run(events: &EventSender) -> windows::core::Result<()> {
    let mut sources = Vec::new();
    let mut handles = Vec::new();

    const UNINSTALL: windows::core::PCWSTR =
        w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall");
    for (root, view) in [
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY),
        (HKEY_CURRENT_USER, REG_SAM_FLAGS(0)),
    ] {
        let mut key = HKEY::default();
        // SAFETY: valid root, static path and out pointer.
        if unsafe { RegOpenKeyExW(root, UNINSTALL, None, KEY_NOTIFY | view, &mut key) }.is_err() {
            continue;
        }
        // SAFETY: plain auto-reset event, never closed (the thread lives as long as the agent).
        let event = unsafe { CreateEventW(None, false, false, None) }?;
        arm_key(key, event)?;
        sources.push(Source::Key(key));
        handles.push(event);
    }

    for dir in watched_dirs() {
        // SAFETY: owned wide string; a missing folder just fails.
        let Ok(handle) = (unsafe {
            FindFirstChangeNotificationW(
                &HSTRING::from(dir.as_os_str()),
                false,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
            )
        }) else {
            continue;
        };
        sources.push(Source::Dir);
        handles.push(handle);
    }
    tracing::info!("watching {} store locations for installs", handles.len());
    if handles.is_empty() {
        return Ok(());
    }

    let mut burst = Burst::default();
    loop {
        let timeout = burst.wait(Instant::now()).map_or(INFINITE, |d| {
            d.as_millis().min(u128::from(INFINITE - 1)) as u32
        });
        // SAFETY: every handle stays open for the life of the thread.
        let r = unsafe { WaitForMultipleObjects(&handles, false, timeout) };
        if r == WAIT_TIMEOUT {
            if burst.due(Instant::now()) {
                burst = Burst::default();
                tracing::info!("store change seen: rescanning");
                if events.send(AgentEvent::StoresChanged).is_err() {
                    return Ok(());
                }
            }
            continue;
        }
        let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        let Some(source) = sources.get(i) else {
            return Err(windows::core::Error::from_thread());
        };
        match source {
            Source::Key(key) => arm_key(*key, handles[i])?,
            // SAFETY: handle from FindFirstChangeNotificationW.
            Source::Dir => unsafe { FindNextChangeNotification(handles[i]) }?,
        }
        burst.changed(Instant::now());
    }
}

/// Ask for one signal on `event` when anything under `key` changes.
fn arm_key(key: HKEY, event: HANDLE) -> windows::core::Result<()> {
    // SAFETY: open key and event; asynchronous, so this returns at once.
    unsafe {
        RegNotifyChangeKeyValue(
            key,
            true,
            REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
            Some(event),
            true,
        )
    }
    .ok()
}

/// The Epic manifests folder and every Steam library's `steamapps`.
fn watched_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = epic::default_manifests_dir().into_iter().collect();
    if let Some(root) = steam::find_root() {
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        let mut libraries = std::fs::read_to_string(vdf)
            .ok()
            .and_then(|t| steam::parse_library_folders(&t).ok())
            .unwrap_or_default();
        if !libraries.contains(&root) {
            libraries.push(root);
        }
        dirs.extend(libraries.into_iter().map(|l| l.join("steamapps")));
    }
    dirs
}

/// A run of changes: rescan when it has been quiet for [`QUIET`] or [`MAX_WAIT`] passed.
#[derive(Debug, Default)]
struct Burst {
    first: Option<Instant>,
    last: Option<Instant>,
}

impl Burst {
    fn changed(&mut self, now: Instant) {
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    fn deadline(&self) -> Option<Instant> {
        Some((self.last? + QUIET).min(self.first? + MAX_WAIT))
    }

    /// How long to wait before the rescan is due; `None` = nothing pending.
    fn wait(&self, now: Instant) -> Option<Duration> {
        self.deadline().map(|d| d.saturating_duration_since(now))
    }

    fn due(&self, now: Instant) -> bool {
        self.deadline().is_some_and(|d| now >= d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_waits_for_quiet_but_not_forever() {
        let t = Instant::now();
        let mut b = Burst::default();
        assert_eq!(b.wait(t), None);
        assert!(!b.due(t));

        b.changed(t);
        assert_eq!(b.wait(t), Some(QUIET));
        assert!(!b.due(t + QUIET / 2));
        assert!(b.due(t + QUIET));

        // Steady changes push it back, up to MAX_WAIT after the first one.
        let mut now = t;
        while now < t + MAX_WAIT {
            now += QUIET / 2;
            b.changed(now);
            if b.due(now) {
                break;
            }
        }
        assert!(b.due(t + MAX_WAIT));
        assert!(now <= t + MAX_WAIT);
    }
}
