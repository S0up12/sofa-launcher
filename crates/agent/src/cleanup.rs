//! Closing the store client a game launch pulled up (e.g. the Rockstar launcher behind
//! GTA V) once the game exits, so switching games leaves nothing running. Only clients that
//! were not running before the launch are closed; Steam is left alone (it is the hub, and
//! restarting it per game is slow).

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

/// Pids of `source`'s client processes that sofa can see.
fn client_pids(source: Source) -> Vec<u32> {
    let dirs = client_dirs(source);
    if dirs.is_empty() {
        return Vec::new();
    }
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

/// The store to clean up after this launch: `source`'s client if it is not running yet.
pub fn to_close_after(source: Source) -> Option<Source> {
    (!client_dirs(source).is_empty() && client_pids(source).is_empty()).then_some(source)
}

/// End `source`'s client processes. Ones sofa may not touch (services, elevated) are skipped.
pub fn close_client(source: Source) {
    let pids = client_pids(source);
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
        assert!(client_dirs(Source::Steam).is_empty());
        assert_eq!(to_close_after(Source::Steam), None);
    }
}
