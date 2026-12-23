//! Run at logon via `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value
//! `Sofa Launcher`.

use std::path::Path;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};
use windows::core::{HSTRING, PCWSTR};

/// Run key under HKCU.
pub const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Value name inside [`RUN_KEY`].
pub const VALUE_NAME: &str = "Sofa Launcher";
/// Its name up to 0.4.0. Another app uses it too (names ignore case), so [`sync`] moves off it.
const OLD_VALUE_NAME: &str = "sofa";

/// Register the current executable to start at logon.
pub fn enable() -> anyhow::Result<()> {
    enable_at(RUN_KEY, &std::env::current_exe()?)
}

/// Remove the logon entry (no error if it is missing).
pub fn disable() -> anyhow::Result<()> {
    disable_at(RUN_KEY)
}

/// Make the logon entry match `want`, pointing at this executable. Called at every start:
/// a fresh install, an older copy's uninstall or a moved exe leave it missing or stale.
/// Debug builds leave it alone (they would point it at `target\debug`).
pub fn sync(want: bool) -> anyhow::Result<()> {
    if cfg!(debug_assertions) {
        return Ok(());
    }
    sync_at(RUN_KEY, &std::env::current_exe()?, want)
}

pub(crate) fn sync_at(subkey: &str, exe: &Path, want: bool) -> anyhow::Result<()> {
    // Only sofa's own entry: the other app's may be there by now.
    if read_value(subkey, OLD_VALUE_NAME).is_some_and(|v| v.contains("sofa-agent.exe")) {
        delete_value(subkey, OLD_VALUE_NAME)?;
    }
    match (want, read_at(subkey)) {
        (true, Some(value)) if value == command_line(exe) => Ok(()),
        (true, _) => enable_at(subkey, exe),
        (false, Some(_)) => disable_at(subkey),
        (false, None) => Ok(()),
    }
}

/// Whether a logon entry exists (it may point at another copy of the exe).
pub fn is_enabled() -> bool {
    read_at(RUN_KEY).is_some()
}

/// The Run value for `exe`: the path in double quotes.
pub fn command_line(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

/// Write [`VALUE_NAME`] = quoted `exe` under `HKCU\subkey`, creating the key if needed.
pub(crate) fn enable_at(subkey: &str, exe: &Path) -> anyhow::Result<()> {
    write_value(subkey, VALUE_NAME, exe)
}

fn write_value(subkey: &str, name: &str, exe: &Path) -> anyhow::Result<()> {
    let data: Vec<u8> = command_line(exe)
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut key = HKEY::default();
    // SAFETY: valid strings and out-pointer; the key is closed below.
    unsafe {
        check(RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(subkey),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        ))?;
        let result = RegSetValueExW(key, &HSTRING::from(name), None, REG_SZ, Some(&data));
        let _ = RegCloseKey(key);
        check(result)
    }
}

/// Delete [`VALUE_NAME`] under `HKCU\subkey`; a missing key or value is not an error.
pub(crate) fn disable_at(subkey: &str) -> anyhow::Result<()> {
    delete_value(subkey, VALUE_NAME)
}

fn delete_value(subkey: &str, name: &str) -> anyhow::Result<()> {
    let mut key = HKEY::default();
    // SAFETY: valid strings and out-pointer; the key is closed below.
    unsafe {
        let open = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(subkey),
            None,
            KEY_SET_VALUE,
            &mut key,
        );
        if open == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        check(open)?;
        let result = RegDeleteValueW(key, &HSTRING::from(name));
        let _ = RegCloseKey(key);
        if result == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        check(result)
    }
}

/// Read [`VALUE_NAME`] under `HKCU\subkey`, or `None` if missing or not a string.
pub(crate) fn read_at(subkey: &str) -> Option<String> {
    read_value(subkey, VALUE_NAME)
}

fn read_value(subkey: &str, name: &str) -> Option<String> {
    let subkey = HSTRING::from(subkey);
    let value = HSTRING::from(name);
    let mut bytes = 0u32;
    // SAFETY: first call queries the size, second fills a buffer of that size.
    unsafe {
        let size = RegGetValueW(
            HKEY_CURRENT_USER,
            &subkey,
            &value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        );
        if size != ERROR_SUCCESS {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2)];
        let read = RegGetValueW(
            HKEY_CURRENT_USER,
            &subkey,
            &value,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        );
        if read != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

fn check(code: WIN32_ERROR) -> anyhow::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(windows::core::Error::from_hresult(code.to_hresult()).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::RegDeleteTreeW;

    /// Temp key under HKCU, deleted on drop.
    struct TempKey(String);

    impl Drop for TempKey {
        fn drop(&mut self) {
            // SAFETY: deletes only the test key created by this test.
            unsafe {
                let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(self.0.as_str()));
            }
        }
    }

    #[test]
    fn enable_read_disable_against_temp_key() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let key = TempKey(format!(
            r"Software\sofa-test-{}-{nanos}",
            std::process::id()
        ));
        let exe = Path::new(r"C:\Program Files\sofa\sofa-agent.exe");

        assert_eq!(read_at(&key.0), None);
        disable_at(&key.0).unwrap(); // missing key is fine
        enable_at(&key.0, exe).unwrap();
        assert_eq!(
            read_at(&key.0).as_deref(),
            Some(r#""C:\Program Files\sofa\sofa-agent.exe""#)
        );
        disable_at(&key.0).unwrap();
        assert_eq!(read_at(&key.0), None);
        disable_at(&key.0).unwrap(); // missing value is fine

        // sync: written when missing or stale, removed when not wanted.
        sync_at(&key.0, exe, true).unwrap();
        assert_eq!(read_at(&key.0), Some(command_line(exe)));
        let moved = Path::new(r"D:\sofa\sofa-agent.exe");
        sync_at(&key.0, moved, true).unwrap();
        assert_eq!(read_at(&key.0), Some(command_line(moved)));
        sync_at(&key.0, moved, false).unwrap();
        assert_eq!(read_at(&key.0), None);

        // The old name goes, unless it is the other app's.
        let old = || read_value(&key.0, OLD_VALUE_NAME);
        write_value(&key.0, OLD_VALUE_NAME, exe).unwrap();
        sync_at(&key.0, exe, true).unwrap();
        assert_eq!((old(), read_at(&key.0)), (None, Some(command_line(exe))));
        let other = Path::new(r"C:\Users\me\AppData\Local\Programs\Sofa\Sofa.exe");
        write_value(&key.0, OLD_VALUE_NAME, other).unwrap();
        sync_at(&key.0, exe, false).unwrap();
        assert_eq!((old(), read_at(&key.0)), (Some(command_line(other)), None));
    }
}
