//! Minimal read-only Windows registry access for the store scanners.

use std::collections::HashMap;
use std::path::Path;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegGetValueW, RegOpenKeyExW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Registry hive.
#[derive(Debug, Clone, Copy)]
pub enum Hive {
    CurrentUser,
    LocalMachine,
}

impl Hive {
    fn hkey(self) -> HKEY {
        match self {
            Hive::CurrentUser => HKEY_CURRENT_USER,
            Hive::LocalMachine => HKEY_LOCAL_MACHINE,
        }
    }
}

/// An open key, closed on drop.
struct Key(HKEY);

impl Key {
    fn open(hive: Hive, subkey: &str) -> Option<Self> {
        let mut hkey = HKEY::default();
        // SAFETY: valid hive handle, NUL-terminated subkey, valid out-pointer.
        let status = unsafe {
            RegOpenKeyExW(
                hive.hkey(),
                &HSTRING::from(subkey),
                None,
                KEY_READ,
                &mut hkey,
            )
        };
        (status == ERROR_SUCCESS).then_some(Self(hkey))
    }

    /// A REG_SZ / REG_EXPAND_SZ (expanded) value of this key.
    fn string(&self, value: &str) -> Option<String> {
        let name = HSTRING::from(value);
        let mut bytes: u32 = 0;
        // SAFETY: size query with no buffer.
        let status = unsafe {
            RegGetValueW(
                self.0,
                PCWSTR::null(),
                &name,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize).div_ceil(2) + 1];
        let mut bytes = u32::try_from(buf.len() * 2).ok()?;
        // SAFETY: `buf` holds `bytes` bytes.
        let status = unsafe {
            RegGetValueW(
                self.0,
                PCWSTR::null(),
                &name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the handle came from RegOpenKeyExW and is closed once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// Max key/value name length in UTF-16 units, plus NUL.
const NAME_CAP: usize = 16_384;

/// Read one string value. `None` if the key or value is missing or not a string.
pub fn read_string(hive: Hive, subkey: &str, value: &str) -> Option<String> {
    Key::open(hive, subkey)?.string(value)
}

/// Read one number (REG_DWORD). `None` if the key or value is missing or not a number.
pub fn read_u32(hive: Hive, subkey: &str, value: &str) -> Option<u32> {
    let mut data = 0u32;
    let mut bytes = size_of::<u32>() as u32;
    // SAFETY: NUL-terminated names; `data` holds `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            hive.hkey(),
            &HSTRING::from(subkey),
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut bytes),
        )
    };
    (status == ERROR_SUCCESS).then_some(data)
}

/// Names of the direct sub-keys of `subkey`. `None` if the key does not exist.
pub fn subkeys(hive: Hive, subkey: &str) -> Option<Vec<String>> {
    let key = Key::open(hive, subkey)?;
    let mut names = Vec::new();
    let mut buf = vec![0u16; NAME_CAP];
    for index in 0.. {
        let mut len = NAME_CAP as u32;
        // SAFETY: `buf` holds `len` UTF-16 units.
        let status = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        // ERROR_NO_MORE_ITEMS ends the enumeration; any other error stops it too.
        if status != ERROR_SUCCESS {
            break;
        }
        names.push(String::from_utf16_lossy(&buf[..len as usize]));
    }
    Some(names)
}

/// All string values of `subkey` (name -> data). Non-string values are skipped.
pub fn string_values(hive: Hive, subkey: &str) -> Option<HashMap<String, String>> {
    let key = Key::open(hive, subkey)?;
    let mut values = HashMap::new();
    let mut buf = vec![0u16; NAME_CAP];
    for index in 0.. {
        let mut len = NAME_CAP as u32;
        // SAFETY: `buf` holds `len` UTF-16 units; type/data are not requested.
        let status = unsafe {
            RegEnumValueW(
                key.0,
                index,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        let name = String::from_utf16_lossy(&buf[..len as usize]);
        if let Some(data) = key.string(&name) {
            values.insert(name, data);
        }
    }
    Some(values)
}

/// One entry of Windows' installed-programs list (an `Uninstall` sub-key).
#[derive(Debug, Clone, Default)]
pub struct Program {
    /// The sub-key's name (e.g. `Uplay Install 635`).
    pub key: String,
    pub values: HashMap<String, String>,
}

impl Program {
    /// A non-empty string value; names match case-insensitively, like the registry's.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
            .filter(|v| !v.is_empty())
    }
}

/// Every installed program Windows lists: machine-wide (64- and 32-bit), then the user's.
pub fn installed_programs() -> Vec<Program> {
    const UNINSTALL: &str = r"Microsoft\Windows\CurrentVersion\Uninstall";
    let roots = [
        (Hive::LocalMachine, format!(r"SOFTWARE\{UNINSTALL}")),
        (
            Hive::LocalMachine,
            format!(r"SOFTWARE\WOW6432Node\{UNINSTALL}"),
        ),
        (Hive::CurrentUser, format!(r"SOFTWARE\{UNINSTALL}")),
    ];
    let mut out = Vec::new();
    for (hive, root) in roots {
        for key in subkeys(hive, &root).unwrap_or_default() {
            if let Some(values) = string_values(hive, &format!(r"{root}\{key}")) {
                out.push(Program { key, values });
            }
        }
    }
    out
}

/// The uninstall command Windows lists for what is installed in `dir`: the program whose
/// `InstallLocation` is `dir`, or whose uninstaller sits in it.
pub fn uninstall_command(programs: &[Program], dir: &Path) -> Option<String> {
    let norm = |s: &str| {
        s.trim()
            .trim_matches('"')
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let dir = norm(&dir.to_string_lossy());
    if dir.is_empty() {
        return None;
    }
    programs.iter().find_map(|p| {
        let cmd = p.get("UninstallString")?;
        let at_dir = p.get("InstallLocation").is_some_and(|l| norm(l) == dir);
        // Directly in it: a folder of several games must not take one game's uninstaller.
        let exe = norm(&split_command(cmd).0);
        let inside = exe
            .rsplit_once('\\')
            .is_some_and(|(parent, _)| parent == dir);
        (at_dir || inside).then(|| cmd.to_owned())
    })
}

/// A command line split into the program and its arguments: a quoted program, else up to
/// `.exe` (uninstall commands often leave a path with spaces unquoted), else the first word.
pub fn split_command(cmd: &str) -> (String, String) {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"')
        && let Some(end) = rest.find('"')
    {
        return (rest[..end].to_owned(), rest[end + 1..].trim().to_owned());
    }
    // ASCII lower-casing keeps byte offsets.
    let end = cmd
        .to_ascii_lowercase()
        .find(".exe")
        .map(|i| i + 4)
        .filter(|&i| cmd[i..].is_empty() || cmd[i..].starts_with(' '))
        .or_else(|| cmd.find(' '))
        .unwrap_or(cmd.len());
    (cmd[..end].to_owned(), cmd[end..].trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_uninstall_commands() {
        let split = |c: &str| {
            let (exe, args) = split_command(c);
            (exe, args)
        };
        assert_eq!(
            split(r#""C:\Games\X\unins000.exe" /SILENT"#),
            (r"C:\Games\X\unins000.exe".into(), "/SILENT".into())
        );
        assert_eq!(
            split(r"C:\Program Files\X Game\uninstall.exe --lang=en"),
            (
                r"C:\Program Files\X Game\uninstall.exe".into(),
                "--lang=en".into()
            )
        );
        assert_eq!(
            split("MsiExec.exe /X{1234}"),
            ("MsiExec.exe".into(), "/X{1234}".into())
        );
        assert_eq!(split("rundll32 a,b"), ("rundll32".into(), "a,b".into()));
    }

    #[test]
    fn finds_the_uninstall_command_of_a_folder() {
        let program = |pairs: &[(&str, &str)]| Program {
            key: String::new(),
            values: pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        };
        let programs = [
            program(&[
                (
                    "UninstallString",
                    r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --uid=d4"#,
                ),
                ("InstallLocation", r"C:\Games\Diablo IV\"),
            ]),
            program(&[("UninstallString", r#""D:\GOG\Witcher 3\unins000.exe""#)]),
        ];
        let find = |dir: &str| uninstall_command(&programs, Path::new(dir));
        assert!(find(r"c:\games\diablo iv").unwrap().contains("--uid=d4"));
        assert!(find(r"D:\GOG\Witcher 3").unwrap().contains("unins000"));
        assert_eq!(find(r"D:\GOG"), None);
        assert_eq!(find(r"D:\GOG\Witcher"), None);
    }

    const CURRENT_VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

    #[test]
    fn reads_well_known_windows_keys() {
        let product = read_string(Hive::LocalMachine, CURRENT_VERSION, "ProductName").unwrap();
        assert!(product.starts_with("Windows"), "{product}");
        // CurrentMajorVersionNumber is a DWORD: not a string, so skipped.
        assert!(
            read_string(
                Hive::LocalMachine,
                CURRENT_VERSION,
                "CurrentMajorVersionNumber"
            )
            .is_none()
        );
        let values = string_values(Hive::LocalMachine, CURRENT_VERSION).unwrap();
        assert_eq!(values.get("ProductName"), Some(&product));
        assert!(!values.contains_key("CurrentMajorVersionNumber"));
        let subs = subkeys(Hive::LocalMachine, r"SOFTWARE\Microsoft").unwrap();
        assert!(subs.iter().any(|k| k.eq_ignore_ascii_case("Windows")));
    }

    #[test]
    fn missing_keys_are_none() {
        let key = r"SOFTWARE\sofa-test-key-that-does-not-exist";
        assert!(read_string(Hive::CurrentUser, key, "x").is_none());
        assert!(subkeys(Hive::CurrentUser, key).is_none());
        assert!(string_values(Hive::CurrentUser, key).is_none());
    }

    #[test]
    fn lists_installed_programs() {
        let programs = installed_programs();
        assert!(programs.iter().any(|p| p.get("displayname").is_some()));
    }
}
