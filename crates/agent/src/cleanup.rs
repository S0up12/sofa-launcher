//! Closing the store clients a game launch pulled up (the Rockstar launcher behind GTA V,
//! Steam and Ubisoft Connect behind UNO) some time after the game exits, so they do not keep
//! using memory. While the game runs it needs them: they are only minimised. Clients that
//! were running before the launch are left alone.

use sofa_core::library::Source;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess,
};
use windows::core::PWSTR;

/// Lower-case install-path fragments of a store's client processes.
fn client_dirs(source: Source) -> &'static [&'static str] {
    match source {
        Source::Rockstar => &[
            r"\rockstar games\launcher\",
            r"\rockstar games\social club\",
        ],
        Source::Steam => &[r"\steam.exe"],
        Source::Epic => &[r"\epic games\launcher\"],
        Source::Gog => &[r"\gog galaxy\"],
        Source::Ea => &[r"\electronic arts\ea desktop\"],
        // Games install inside the launcher folder (`games\`), so only its own exes.
        Source::Ubisoft => &[
            r"\ubisoft game launcher\upc.exe",
            r"\ubisoft game launcher\ubisoftconnect.exe",
            r"\ubisoft game launcher\uplaywebcore.exe",
            r"\ubisoft game launcher\ubisoftgamelauncher.exe",
        ],
        Source::Battlenet => &[r"\battle.net\"],
        _ => &[],
    }
}

/// The stores with a client to close.
const CLIENTS: [Source; 7] = [
    Source::Steam,
    Source::Epic,
    Source::Gog,
    Source::Rockstar,
    Source::Ea,
    Source::Ubisoft,
    Source::Battlenet,
];

/// Pids of `source`'s client processes that sofa can see.
fn client_pids(source: Source) -> Vec<u32> {
    let dirs = client_dirs(source);
    processes()
        .into_iter()
        .filter(|(_, path)| is_client(dirs, path))
        .map(|(pid, _)| pid)
        .collect()
}

fn is_client(dirs: &[&str], path: &str) -> bool {
    let path = path.to_lowercase();
    dirs.iter().any(|d| path.contains(d))
}

/// The stores whose client is not running now. Asked before a launch: the ones that run after
/// the game were started by it (a Steam game can start Ubisoft Connect too).
pub fn not_running() -> Vec<Source> {
    let running = processes();
    (CLIENTS.into_iter())
        .filter(|&s| !running.iter().any(|(_, p)| is_client(client_dirs(s), p)))
        .collect()
}

/// Minimise the windows of these stores' clients, left open behind a game.
pub fn minimize_clients(sources: &[Source]) {
    for window in crate::foreground::app_windows(|exe| {
        sources.iter().any(|&s| is_client(client_dirs(s), exe))
    }) {
        crate::foreground::minimize(window);
    }
}

/// Close these stores' clients, as far as they run.
pub fn close_clients(sources: &[Source]) {
    for &source in sources {
        if source == Source::Steam {
            close_steam();
        } else {
            close_client(source);
        }
    }
}

/// Ask Steam to exit, unless it is in use: a window is open (sofa starts it without one), or
/// a game of its runs.
fn close_steam() {
    let running = processes();
    let dirs = client_dirs(Source::Steam);
    let Some((_, exe)) = running.iter().find(|(_, p)| is_client(dirs, p)) else {
        return;
    };
    let in_use = (running.iter()).any(|(_, p)| p.to_lowercase().contains(r"\steamapps\common\"))
        || !crate::foreground::app_windows(|p| {
            is_client(dirs, p) || p.to_lowercase().ends_with(r"\steamwebhelper.exe")
        })
        .is_empty();
    if in_use {
        tracing::info!("Steam is in use; left open");
        return;
    }
    match std::process::Command::new(exe).arg("-shutdown").spawn() {
        Ok(_) => tracing::info!("asked Steam to exit"),
        Err(e) => tracing::warn!("asking Steam to exit: {e}"),
    }
}

/// End `source`'s client processes. Ones sofa may not touch (services, elevated) are skipped.
fn close_client(source: Source) {
    let pids = client_pids(source);
    if pids.is_empty() {
        return;
    }
    let mut closed = 0;
    for pid in &pids {
        // SAFETY: terminate-only handle, closed right after use.
        unsafe {
            if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, *pid) {
                closed += usize::from(TerminateProcess(p, 0).is_ok());
                let _ = CloseHandle(p);
            }
        }
    }
    tracing::info!(
        ?source,
        closed,
        found = pids.len(),
        "closed the store client"
    );
}

/// (pid, full exe path) of every process whose path can be read.
pub(crate) fn processes() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    // SAFETY: snapshot handle is closed before returning; entry.dwSize is set as required.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut entry).is_ok();
        while more {
            if let Some(path) = exe_path(entry.th32ProcessID) {
                out.push((entry.th32ProcessID, path));
            }
            more = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    out
}

pub(crate) fn exe_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: limited query handle, closed before returning; buffer valid for `len`.
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r =
            QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(p);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_store_client_paths_only() {
        let rockstar = client_dirs(Source::Rockstar);
        assert!(is_client(
            rockstar,
            r"C:\Program Files\Rockstar Games\Launcher\Launcher.exe"
        ));
        assert!(!is_client(rockstar, r"D:\Grand Theft Auto V\GTA5.exe"));
        let ubisoft = client_dirs(Source::Ubisoft);
        let launcher = r"C:\Program Files (x86)\Ubisoft\Ubisoft Game Launcher";
        assert!(is_client(ubisoft, &format!(r"{launcher}\upc.exe")));
        assert!(!is_client(
            ubisoft,
            &format!(r"{launcher}\games\Far Cry 5\bin\FarCry5.exe")
        ));
        let steam = client_dirs(Source::Steam);
        assert!(is_client(steam, r"C:\Program Files (x86)\Steam\steam.exe"));
        assert!(!is_client(
            steam,
            r"D:\SteamLibrary\steamapps\common\Uno\UNO.exe"
        ));
        assert!(
            CLIENTS.iter().all(|&s| !client_dirs(s).is_empty()),
            "an empty list would match nothing"
        );
    }
}
