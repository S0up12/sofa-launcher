//! `autologon enable | disable | status` ("skip Windows login").
//!
//! Same storage as Sysinternals Autologon: the password is an LSA secret named
//! `DefaultPassword` (`LsaOpenPolicy` + `LsaStorePrivateData`), which Winlogon reads at boot;
//! it never goes into the registry as text. The Winlogon key gets `AutoAdminLogon = "1"`,
//! `DefaultUserName` and `DefaultDomainName`. Runs in an elevated terminal only, never in the
//! service; the password lives in a zeroed-on-drop buffer and is never printed or logged.

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, HANDLE, NTSTATUS, STATUS_OBJECT_NAME_NOT_FOUND, WIN32_ERROR,
};
use windows::Win32::Security::Authentication::Identity::{
    LSA_HANDLE, LSA_OBJECT_ATTRIBUTES, LSA_UNICODE_STRING, LsaClose, LsaFreeMemory,
    LsaNtStatusToWinError, LsaOpenPolicy, LsaRetrievePrivateData, LsaStorePrivateData,
    POLICY_CREATE_SECRET, POLICY_GET_PRIVATE_INFORMATION,
};
use windows::Win32::Security::{LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, LogonUserW};
use windows::Win32::System::Registry::{
    HKEY, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_DWORD,
    REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW,
};
use windows::core::{PCWSTR, PWSTR};

use crate::console::{self, Secret};
use crate::win::{from_wide, require_elevation, wide};

const WINLOGON: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon";
const PASSWORDLESS: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\PasswordLess\Device";
const SECRET_NAME: &str = "DefaultPassword";
/// Domain Winlogon uses for Microsoft accounts (user name = e-mail address).
const MSA_DOMAIN: &str = "MicrosoftAccount";

pub const WARNING: &str = "\
WARNING: automatic sign-in is a security trade-off. Anyone who switches this PC on is signed
in as this user without a password or PIN (files, browser sessions, saved logins). The
password is stored as an LSA secret (like Sysinternals Autologon): not readable by normal
users, but any administrator or SYSTEM process can read it back. Use it only on a PC that
stays at home, ideally with a local account that is not reused elsewhere.";

pub const HELLO_NOTE: &str = "\
Windows Hello: autologon does not work while Settings > Accounts > Sign-in options >
\"For improved security, only allow Windows Hello sign-in for Microsoft accounts on this
device\" is on. Turn that switch off first (it can be turned back on after disabling
autologon).";

/// CLI entry: `autologon <action>`.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Enable { yes: bool },
    Disable,
    Status,
}

pub fn run(action: Action) -> Result<()> {
    require_elevation()?;
    match action {
        Action::Enable { yes } => enable(yes),
        Action::Disable => disable(),
        Action::Status => {
            for line in status_lines(&read_status()?) {
                println!("{line}");
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------------------
// Pure parts

/// Split what the user typed into (user, domain).
/// - empty: the default account;
/// - `DOMAIN\user` (`.\user` = this computer);
/// - `name@example.com`: a Microsoft account (domain `MicrosoftAccount`);
/// - `user`: a local account on this computer.
pub fn parse_account(
    input: &str,
    default: &(String, String),
    computer: &str,
) -> Result<(String, String)> {
    let input = input.trim();
    let (user, domain) = if input.is_empty() {
        default.clone()
    } else if let Some((d, u)) = input.split_once('\\') {
        let d = if d == "." { computer } else { d };
        (u.to_owned(), d.to_owned())
    } else if input.contains('@') {
        (input.to_owned(), MSA_DOMAIN.to_owned())
    } else {
        (input.to_owned(), computer.to_owned())
    };
    let bad = |s: &str| {
        s.is_empty()
            || s.chars().count() > 256
            || s.chars().any(|c| c.is_control() || c == '\\' || c == '"')
    };
    if bad(&user) || bad(&domain) {
        bail!("invalid account name {input:?}");
    }
    Ok((user, domain))
}

/// Everything `status` reports. No secret values, only presence.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub auto_admin_logon: Option<String>,
    pub user: Option<String>,
    pub domain: Option<String>,
    /// LSA secret present (`None` = could not tell).
    pub lsa_secret: Option<bool>,
    /// A plaintext `DefaultPassword` value exists in the Winlogon key.
    pub plaintext_password: bool,
    pub auto_logon_count: Option<u32>,
    /// `DevicePasswordLessBuildVersion` (2 = Hello-only sign-in for Microsoft accounts on).
    pub hello_only: Option<u32>,
}

impl Status {
    pub fn enabled(&self) -> bool {
        self.auto_admin_logon.as_deref().map(str::trim) == Some("1")
    }
}

pub fn status_lines(s: &Status) -> Vec<String> {
    let show = |v: &Option<String>| v.clone().unwrap_or_else(|| "(not set)".into());
    let mut out = vec![
        format!(
            "autologon: {}",
            if s.enabled() { "ENABLED" } else { "disabled" }
        ),
        format!("  AutoAdminLogon    = {}", show(&s.auto_admin_logon)),
        format!("  DefaultUserName   = {}", show(&s.user)),
        format!("  DefaultDomainName = {}", show(&s.domain)),
        format!(
            "  LSA secret DefaultPassword: {}",
            match s.lsa_secret {
                Some(true) => "stored",
                Some(false) => "not stored",
                None => "unknown (query failed)",
            }
        ),
    ];
    if s.plaintext_password {
        out.push(
            "  WARNING: a plaintext DefaultPassword value exists in the Winlogon key; \
             `autologon disable` (or enable) removes it"
                .into(),
        );
    }
    if let Some(n) = s.auto_logon_count {
        out.push(format!(
            "  AutoLogonCount = {n}: Windows turns autologon off after that many sign-ins"
        ));
    }
    out.push(format!(
        "  Hello-only sign-in for Microsoft accounts: {}",
        match s.hello_only {
            Some(2) => "ON (blocks autologon; turn it off in Sign-in options)",
            Some(0) | None => "off",
            Some(_) => "unknown value",
        }
    ));
    if s.enabled() && s.lsa_secret == Some(false) && !s.plaintext_password {
        out.push(
            "  WARNING: enabled but no password stored; Windows will show the sign-in screen"
                .into(),
        );
    }
    out
}

// ---------------------------------------------------------------------------------------
// Commands

fn enable(yes: bool) -> Result<()> {
    println!("{WARNING}\n\n{HELLO_NOTE}\n");
    if hello_only() == Some(2) {
        println!("NOTE: the Hello-only switch is currently ON on this PC.\n");
    }
    if !yes && !console::confirm("Enable automatic sign-in?")? {
        println!("cancelled");
        return Ok(());
    }
    let computer = computer_name().unwrap_or_default();
    let default = console_account().unwrap_or_else(|| (String::new(), computer.clone()));
    println!(
        "Account: DOMAIN\\user, a local user name, or the e-mail address of a Microsoft account."
    );
    let typed = console::read_line(&format!(
        "User name [{}]: ",
        if default.0.is_empty() {
            "none".to_owned()
        } else {
            format!("{}\\{}", default.1, default.0)
        }
    ))?;
    let (user, domain) = parse_account(&typed, &default, &computer)?;

    let password = console::read_secret(&format!("Password for {domain}\\{user}: "))?;
    if password.is_empty() {
        bail!("empty password: cancelled (nothing changed)");
    }
    let again = console::read_secret("Repeat the password: ")?;
    if !password.same_as(&again) {
        bail!("the passwords do not match (nothing changed)");
    }
    drop(again);

    if let Err(e) = verify_credentials(&user, &domain, &password) {
        println!("Could not verify the password with Windows: {e:#}");
        if !console::confirm("Store it anyway?")? {
            bail!("cancelled (nothing changed)");
        }
    }
    store_secret(Some(&password)).context("store LSA secret DefaultPassword")?;
    drop(password);

    let key = Key::open(WINLOGON, true)?;
    key.set_sz("DefaultUserName", &user)?;
    key.set_sz("DefaultDomainName", &domain)?;
    key.set_sz("AutoAdminLogon", "1")?;
    if key.delete("DefaultPassword")? {
        println!("removed an old plaintext DefaultPassword registry value");
    }
    if key.delete("AutoLogonCount")? {
        println!("removed AutoLogonCount (it would switch autologon off after N sign-ins)");
    }
    println!("\nautologon enabled for {domain}\\{user}. Restart to test.");
    if hello_only() == Some(2) {
        println!("Remember: turn off the Hello-only switch, or autologon will not happen.");
    }
    Ok(())
}

fn disable() -> Result<()> {
    let removed = store_secret(None).context("remove LSA secret DefaultPassword")?;
    let key = Key::open(WINLOGON, true)?;
    key.set_sz("AutoAdminLogon", "0")?;
    let plaintext = key.delete("DefaultPassword")?;
    println!("autologon disabled (AutoAdminLogon = 0)");
    println!(
        "LSA secret DefaultPassword: {}",
        if removed { "removed" } else { "was not stored" }
    );
    if plaintext {
        println!("removed a plaintext DefaultPassword registry value");
    }
    Ok(())
}

fn read_status() -> Result<Status> {
    let key = Key::open(WINLOGON, false)?;
    Ok(Status {
        auto_admin_logon: key.get_sz("AutoAdminLogon")?,
        user: key.get_sz("DefaultUserName")?,
        domain: key.get_sz("DefaultDomainName")?,
        lsa_secret: secret_exists()
            .inspect_err(|e| eprintln!("LSA query failed: {e:#}"))
            .ok(),
        plaintext_password: key.exists("DefaultPassword")?,
        auto_logon_count: key.get_dword("AutoLogonCount")?,
        hello_only: hello_only(),
    })
}

fn hello_only() -> Option<u32> {
    Key::open(PASSWORDLESS, false)
        .ok()?
        .get_dword("DevicePasswordLessBuildVersion")
        .ok()
        .flatten()
}

// ---------------------------------------------------------------------------------------
// Windows

/// `LogonUserW` check, so a typo does not leave a broken autologon behind.
fn verify_credentials(user: &str, domain: &str, password: &Secret) -> Result<()> {
    let u = wide(user);
    let d = wide(domain);
    let mut token = HANDLE::default();
    // SAFETY: NUL-terminated strings that outlive the call; `token` receives a handle.
    unsafe {
        LogonUserW(
            PCWSTR(u.as_ptr()),
            PCWSTR(d.as_ptr()),
            password.as_pcwstr(),
            LOGON32_LOGON_INTERACTIVE,
            LOGON32_PROVIDER_DEFAULT,
            &mut token,
        )
    }?;
    // SAFETY: valid handle we own.
    unsafe { CloseHandle(token) }?;
    Ok(())
}

fn nt_check(status: NTSTATUS, what: &str) -> Result<()> {
    if status.is_ok() {
        return Ok(());
    }
    // SAFETY: plain conversion.
    let code = unsafe { LsaNtStatusToWinError(status) };
    Err(windows::core::Error::from(WIN32_ERROR(code))).context(what.to_owned())
}

/// Open the local LSA policy (closed on drop).
struct Policy(LSA_HANDLE);

impl Policy {
    fn open(access: u32) -> Result<Self> {
        let attrs = LSA_OBJECT_ATTRIBUTES::default();
        let mut h = LSA_HANDLE::default();
        // SAFETY: zeroed attributes (as documented), valid out pointer.
        let st = unsafe { LsaOpenPolicy(None, &attrs, access, &mut h) };
        nt_check(st, "LsaOpenPolicy")?;
        Ok(Self(h))
    }
}

impl Drop for Policy {
    fn drop(&mut self) {
        // SAFETY: handle from LsaOpenPolicy.
        unsafe {
            let _ = LsaClose(self.0);
        }
    }
}

/// `LSA_UNICODE_STRING` over `buf` (byte lengths, no terminator).
fn lsa_string(buf: *mut u16, chars: usize) -> LSA_UNICODE_STRING {
    LSA_UNICODE_STRING {
        Length: (chars * 2) as u16,
        MaximumLength: (chars * 2) as u16,
        Buffer: PWSTR(buf),
    }
}

/// Store (`Some`) or delete (`None`) the `DefaultPassword` secret. Returns whether a secret
/// was stored / existed before deletion.
fn store_secret(password: Option<&Secret>) -> Result<bool> {
    let policy = Policy::open(POLICY_CREATE_SECRET as u32)?;
    let mut name: Vec<u16> = SECRET_NAME.encode_utf16().collect();
    let key = lsa_string(name.as_mut_ptr(), name.len());
    match password {
        Some(p) => {
            // The API only reads the buffer; LSA_UNICODE_STRING just has a mutable pointer type.
            let data = lsa_string(p.as_pcwstr().0.cast_mut(), p.as_slice().len());
            // SAFETY: both strings point at live buffers of the stated lengths.
            let st = unsafe { LsaStorePrivateData(policy.0, &key, Some(&data)) };
            nt_check(st, "LsaStorePrivateData")?;
            Ok(true)
        }
        None => {
            // SAFETY: as above; a null data pointer deletes the secret.
            let st = unsafe { LsaStorePrivateData(policy.0, &key, None) };
            if st == STATUS_OBJECT_NAME_NOT_FOUND {
                return Ok(false);
            }
            nt_check(st, "LsaStorePrivateData(delete)")?;
            Ok(true)
        }
    }
}

/// Whether the secret exists. Reading is the only way to tell: the value is wiped and freed
/// immediately and never leaves this function.
fn secret_exists() -> Result<bool> {
    let policy = Policy::open(POLICY_GET_PRIVATE_INFORMATION as u32)?;
    let mut name: Vec<u16> = SECRET_NAME.encode_utf16().collect();
    let key = lsa_string(name.as_mut_ptr(), name.len());
    let mut data: *mut LSA_UNICODE_STRING = std::ptr::null_mut();
    // SAFETY: valid key string and out pointer; `data` is freed with LsaFreeMemory below.
    let st = unsafe { LsaRetrievePrivateData(policy.0, &key, &mut data) };
    if st == STATUS_OBJECT_NAME_NOT_FOUND {
        return Ok(false);
    }
    nt_check(st, "LsaRetrievePrivateData")?;
    if !data.is_null() {
        // SAFETY: LSA returned a valid string whose buffer holds `Length` bytes.
        unsafe {
            let s = &*data;
            if !s.Buffer.is_null() {
                let chars = usize::from(s.Length) / 2;
                console::zero(std::slice::from_raw_parts_mut(s.Buffer.0, chars));
            }
            let _ = LsaFreeMemory(Some(data.cast_const().cast()));
        }
    }
    Ok(true)
}

/// A registry key under HKLM (64-bit view), closed on drop.
struct Key(HKEY);

impl Key {
    fn open(path: &str, write: bool) -> Result<Self> {
        let p = wide(path);
        let mut access = KEY_QUERY_VALUE | KEY_WOW64_64KEY;
        if write {
            access |= KEY_SET_VALUE;
        }
        let mut h = HKEY::default();
        // SAFETY: NUL-terminated path, valid out pointer.
        unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(p.as_ptr()), None, access, &mut h) }
            .ok()
            .with_context(|| format!(r"open HKLM\{path}"))?;
        Ok(Self(h))
    }

    /// Type and size of a value; `None` if it does not exist. Never reads the data.
    fn meta(&self, name: &str) -> Result<Option<(REG_VALUE_TYPE, u32)>> {
        let n = wide(name);
        let mut ty = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        // SAFETY: NUL-terminated name, valid out pointers, no data buffer.
        let r = unsafe {
            RegQueryValueExW(
                self.0,
                PCWSTR(n.as_ptr()),
                None,
                Some(&mut ty),
                None,
                Some(&mut size),
            )
        };
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        r.ok().with_context(|| format!("query {name}"))?;
        Ok(Some((ty, size)))
    }

    fn exists(&self, name: &str) -> Result<bool> {
        Ok(self.meta(name)?.is_some())
    }

    fn get_sz(&self, name: &str) -> Result<Option<String>> {
        let Some((ty, size)) = self.meta(name)? else {
            return Ok(None);
        };
        if ty != REG_SZ && ty != REG_EXPAND_SZ {
            return Ok(Some(format!("(unexpected type {})", ty.0)));
        }
        let n = wide(name);
        let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
        let mut bytes = (buf.len() * 2) as u32;
        // SAFETY: `buf` holds `bytes` writable bytes.
        unsafe {
            RegQueryValueExW(
                self.0,
                PCWSTR(n.as_ptr()),
                None,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        }
        .ok()
        .with_context(|| format!("read {name}"))?;
        Ok(Some(from_wide(&buf)))
    }

    fn get_dword(&self, name: &str) -> Result<Option<u32>> {
        let Some((ty, _)) = self.meta(name)? else {
            return Ok(None);
        };
        let n = wide(name);
        let mut v = 0u32;
        let mut bytes = 4u32;
        // SAFETY: `v` is 4 writable bytes.
        unsafe {
            RegQueryValueExW(
                self.0,
                PCWSTR(n.as_ptr()),
                None,
                None,
                Some((&mut v as *mut u32).cast()),
                Some(&mut bytes),
            )
        }
        .ok()
        .with_context(|| format!("read {name}"))?;
        if ty == REG_DWORD {
            Ok(Some(v))
        } else {
            // AutoLogonCount is sometimes written as a string.
            Ok(self.get_sz(name)?.and_then(|s| s.trim().parse().ok()))
        }
    }

    fn set_sz(&self, name: &str, value: &str) -> Result<()> {
        let n = wide(name);
        let data: Vec<u8> = wide(value).iter().flat_map(|c| c.to_le_bytes()).collect();
        // SAFETY: NUL-terminated name; data is a NUL-terminated UTF-16 string.
        unsafe { RegSetValueExW(self.0, PCWSTR(n.as_ptr()), None, REG_SZ, Some(&data)) }
            .ok()
            .with_context(|| format!("set {name}"))
    }

    /// Delete a value; `Ok(false)` if it did not exist.
    fn delete(&self, name: &str) -> Result<bool> {
        let n = wide(name);
        // SAFETY: NUL-terminated name.
        let r = unsafe { RegDeleteValueW(self.0, PCWSTR(n.as_ptr())) };
        if r == ERROR_FILE_NOT_FOUND {
            return Ok(false);
        }
        r.ok().with_context(|| format!("delete {name}"))?;
        Ok(true)
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: key opened by RegOpenKeyExW.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

/// NetBIOS computer name (the domain of local accounts).
fn computer_name() -> Option<String> {
    use windows::Win32::System::SystemInformation::{ComputerNameNetBIOS, GetComputerNameExW};
    let mut buf = [0u16; 64];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` holds `len` u16 slots.
    unsafe { GetComputerNameExW(ComputerNameNetBIOS, Some(PWSTR(buf.as_mut_ptr())), &mut len) }
        .ok()?;
    Some(from_wide(&buf[..len as usize]))
}

/// (user, domain) of whoever is signed in on the console, if anyone.
fn console_account() -> Option<(String, String)> {
    use windows::Win32::System::RemoteDesktop::{
        WTS_INFO_CLASS, WTSDomainName, WTSFreeMemory, WTSGetActiveConsoleSessionId,
        WTSQuerySessionInformationW, WTSUserName,
    };
    // SAFETY: no preconditions.
    let session = unsafe { WTSGetActiveConsoleSessionId() };
    if session == u32::MAX {
        return None;
    }
    let query = |class: WTS_INFO_CLASS| -> Option<String> {
        let mut buf = PWSTR::null();
        let mut bytes = 0u32;
        // SAFETY: valid out pointers; `buf` is freed with WTSFreeMemory.
        unsafe { WTSQuerySessionInformationW(None, session, class, &mut buf, &mut bytes) }.ok()?;
        // SAFETY: NUL-terminated string from the API.
        let s = unsafe { buf.to_string() }.ok();
        // SAFETY: allocated by WTSQuerySessionInformationW.
        unsafe { WTSFreeMemory(buf.0.cast()) };
        s
    };
    let user = query(WTSUserName).filter(|u| !u.is_empty())?;
    let domain = query(WTSDomainName).unwrap_or_default();
    Some((user, domain))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def() -> (String, String) {
        ("player".into(), "GAMINGPC".into())
    }

    #[test]
    fn account_parsing() {
        let p = |s: &str| parse_account(s, &def(), "GAMINGPC");
        assert_eq!(p("").unwrap(), def());
        assert_eq!(p("  ").unwrap(), def());
        assert_eq!(p("bob").unwrap(), ("bob".into(), "GAMINGPC".into()));
        assert_eq!(p(r".\bob").unwrap(), ("bob".into(), "GAMINGPC".into()));
        assert_eq!(p(r"CORP\alice").unwrap(), ("alice".into(), "CORP".into()));
        assert_eq!(
            p("me@outlook.com").unwrap(),
            ("me@outlook.com".into(), "MicrosoftAccount".into())
        );
        assert!(p(r"CORP\").is_err());
        assert!(p(r"\bob").is_err());
        assert!(p(r"A\B\C").is_err());
        assert!(p("bad\u{7}name").is_err());
        assert!(parse_account("", &(String::new(), "PC".into()), "PC").is_err());
    }

    #[test]
    fn status_never_shows_secrets_and_flags_problems() {
        let s = Status {
            auto_admin_logon: Some("1".into()),
            user: Some("player".into()),
            domain: Some("PC".into()),
            lsa_secret: Some(false),
            plaintext_password: true,
            auto_logon_count: Some(3),
            hello_only: Some(2),
        };
        let text = status_lines(&s).join("\n");
        assert!(text.contains("ENABLED"));
        assert!(text.contains("plaintext DefaultPassword value exists"));
        assert!(text.contains("AutoLogonCount = 3"));
        assert!(text.contains("ON (blocks autologon"));
        assert!(
            !text.contains("no password stored"),
            "plaintext counts as stored"
        );

        let s = Status {
            auto_admin_logon: Some("1".into()),
            lsa_secret: Some(false),
            ..Status::default()
        };
        assert!(status_lines(&s).join("\n").contains("no password stored"));
        let off = Status::default();
        assert!(!off.enabled());
        assert!(status_lines(&off)[0].contains("disabled"));
    }

    #[test]
    fn lsa_string_lengths_are_bytes() {
        let mut v: Vec<u16> = SECRET_NAME.encode_utf16().collect();
        let s = lsa_string(v.as_mut_ptr(), v.len());
        assert_eq!(s.Length as usize, SECRET_NAME.len() * 2);
        assert_eq!(s.MaximumLength, s.Length);
    }

    #[test]
    fn read_only_registry_queries_work_unelevated() {
        // HKLM Winlogon is readable by users; never writes.
        let key = Key::open(WINLOGON, false).unwrap();
        assert!(key.get_sz("Shell").unwrap().is_some());
        assert_eq!(key.get_sz("sofa-no-such-value").unwrap(), None);
        assert!(!key.exists("sofa-no-such-value").unwrap());
        assert!(computer_name().is_some_and(|n| !n.is_empty()));
    }
}
