//! `install` / `uninstall`: register or remove the `sofa-logon` service (needs elevation).
//!
//! The service runs this exe as SYSTEM, so the exe must live where only administrators can
//! write (Program Files). Otherwise any unelevated process could swap the binary and get
//! SYSTEM. `install` refuses other locations unless `--allow-unsafe-path` is given.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceErrorControl, ServiceFailureActions,
    ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

use crate::service::SERVICE_NAME;
use crate::win::require_elevation;

const DISPLAY_NAME: &str = "sofa logon PIN pad";
const DESCRIPTION: &str =
    "Shows a controller PIN pad on the Windows lock/logon screen and types the PIN into it.";

/// The only privileges the SCM leaves in the service's token
/// (`SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO`; SeChangeNotifyPrivilege is always added):
/// - `SeTcbPrivilege`: `SetTokenInformation(TokenSessionId)` and `(TokenUIAccess)` on the
///   helper token.
/// - `SeAssignPrimaryTokenPrivilege` + `SeIncreaseQuotaPrivilege`: `CreateProcessAsUserW` with
///   a primary token that is not the caller's own.
///
/// `OpenProcessToken`, `CreateRestrictedToken`, `DuplicateTokenEx`, job objects, WTS queries
/// and the log folder (created with the default owner) need none. Everything else LocalSystem
/// normally holds (SeDebug, SeImpersonate, SeBackup/Restore, SeTakeOwnership, SeLoadDriver, ...)
/// is removed from the service and, through it, from the helper.
pub const REQUIRED_PRIVILEGES: [&str; 3] = [
    "SeTcbPrivilege",
    "SeAssignPrimaryTokenPrivilege",
    "SeIncreaseQuotaPrivilege",
];

/// `REG_MULTI_SZ`-style list: each name NUL-terminated, plus a final NUL.
pub fn multi_sz(items: &[&str]) -> Vec<u16> {
    let mut out: Vec<u16> = items
        .iter()
        .flat_map(|s| s.encode_utf16().chain(std::iter::once(0)))
        .collect();
    out.push(0);
    out
}

/// Restrict the service token to [`REQUIRED_PRIVILEGES`].
fn set_required_privileges(service: &windows_service::service::Service) -> Result<()> {
    use windows::Win32::System::Services::{
        ChangeServiceConfig2W, SC_HANDLE, SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
        SERVICE_REQUIRED_PRIVILEGES_INFOW,
    };
    let mut list = multi_sz(&REQUIRED_PRIVILEGES);
    let info = SERVICE_REQUIRED_PRIVILEGES_INFOW {
        pmszRequiredPrivileges: windows::core::PWSTR(list.as_mut_ptr()),
    };
    // SAFETY: the handle is a live service handle opened with SERVICE_CHANGE_CONFIG; `info`
    // and the multi-string outlive the call.
    unsafe {
        ChangeServiceConfig2W(
            SC_HANDLE(service.raw_handle() as *mut _),
            SERVICE_CONFIG_REQUIRED_PRIVILEGES_INFO,
            Some((&info as *const SERVICE_REQUIRED_PRIVILEGES_INFOW).cast()),
        )
    }
    .context("ChangeServiceConfig2W(REQUIRED_PRIVILEGES_INFO)")
}

/// Directories considered admin-only: `%ProgramFiles%`, `%ProgramW6432%` and
/// `%ProgramFiles(x86)%`.
fn protected_roots() -> Vec<PathBuf> {
    ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect()
}

/// True if `exe` is inside one of `roots` (case-insensitive, component-wise).
pub fn is_under(exe: &Path, roots: &[PathBuf]) -> bool {
    let norm = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    let exe = norm(exe);
    roots.iter().any(|root| {
        let root = norm(root);
        !root.is_empty() && exe.len() > root.len() && exe[..root.len()] == root[..]
    })
}

/// Create the service (auto start, LocalSystem, `"<exe>" service`).
pub fn install(allow_unsafe_path: bool) -> Result<()> {
    require_elevation()?;
    let exe = std::env::current_exe().context("current_exe")?;
    if !is_under(&exe, &protected_roots()) {
        if !allow_unsafe_path {
            bail!(
                "{} is not under Program Files. A SYSTEM service must run a binary only admins can \
                 replace. Copy it to e.g. C:\\Program Files\\sofa\\ and install from there, or pass \
                 --allow-unsafe-path for a throwaway dev install.",
                exe.display()
            );
        }
        eprintln!(
            "WARNING: installing from a user-writable path; anything running as you can become SYSTEM."
        );
    }
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )
    .context("open Service Control Manager")?;
    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe.clone(),
        launch_arguments: vec![OsString::from("service")],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    };
    let service = manager
        .create_service(
            &info,
            ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS,
        )
        .context("create service (already installed? run `sofa-logon uninstall` first)")?;
    service.set_description(DESCRIPTION)?;
    if let Err(e) = set_required_privileges(&service) {
        eprintln!("WARNING: could not restrict the service's privileges: {e:#}");
    }
    service.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(3600)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![
            ServiceAction {
                action_type: ServiceActionType::Restart,
                delay: Duration::from_secs(5),
            };
            2
        ]),
    })?;
    println!(
        "installed service '{SERVICE_NAME}' -> \"{}\" service",
        exe.display()
    );
    println!("start it now with: sc start {SERVICE_NAME}   (or reboot)");
    Ok(())
}

/// Stop (if running) and delete the service. Stopping also kills the helper.
pub fn uninstall() -> Result<()> {
    require_elevation()?;
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .context("open Service Control Manager")?;
    let service = manager
        .open_service(
            SERVICE_NAME,
            ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE,
        )
        .context("open service (not installed?)")?;
    if service.query_status()?.current_state != ServiceState::Stopped {
        let _ = service.stop();
        for _ in 0..20 {
            if service.query_status()?.current_state == ServiceState::Stopped {
                break;
            }
            sleep(Duration::from_millis(250));
        }
    }
    service.delete().context("delete service")?;
    println!("service '{SERVICE_NAME}' removed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_privileges_multi_sz() {
        let w = multi_sz(&REQUIRED_PRIVILEGES);
        assert_eq!(&w[w.len() - 2..], &[0, 0], "double NUL terminator");
        let text = String::from_utf16(&w[..w.len() - 2]).unwrap();
        assert_eq!(
            text.split('\0').collect::<Vec<_>>(),
            [
                "SeTcbPrivilege",
                "SeAssignPrimaryTokenPrivilege",
                "SeIncreaseQuotaPrivilege"
            ]
        );
        // Names are exactly the SDK constants.
        // SAFETY: static wide strings from the windows crate.
        unsafe {
            assert_eq!(
                windows::Win32::Security::SE_TCB_NAME.to_string().unwrap(),
                REQUIRED_PRIVILEGES[0]
            );
            assert_eq!(
                windows::Win32::Security::SE_ASSIGNPRIMARYTOKEN_NAME
                    .to_string()
                    .unwrap(),
                REQUIRED_PRIVILEGES[1]
            );
            assert_eq!(
                windows::Win32::Security::SE_INCREASE_QUOTA_NAME
                    .to_string()
                    .unwrap(),
                REQUIRED_PRIVILEGES[2]
            );
        }
    }

    #[test]
    fn path_check() {
        let roots = vec![PathBuf::from(r"C:\Program Files")];
        assert!(is_under(
            Path::new(r"c:\program files\sofa\sofa-logon.exe"),
            &roots
        ));
        assert!(!is_under(
            Path::new(r"C:\Program Files Evil\sofa-logon.exe"),
            &roots
        ));
        assert!(!is_under(
            Path::new(r"C:\dev\target\sofa-logon.exe"),
            &roots
        ));
        assert!(!is_under(Path::new(r"C:\Program Files"), &roots));
        assert!(!is_under(Path::new(r"C:\x.exe"), &[PathBuf::new()]));
    }
}
