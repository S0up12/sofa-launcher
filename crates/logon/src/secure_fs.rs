//! Hardened file access under `%ProgramFiles%\sofa` for code that runs as SYSTEM (or as an
//! elevated admin writing files SYSTEM later reads).
//!
//! Threat model: an unprivileged user must not be able to plant a junction, symlink or hard
//! link that redirects a privileged create/read/append/rename, or plant a file whose content
//! SYSTEM trusts. Therefore:
//! - the root is fixed (`FOLDERID_ProgramFiles` from the known-folder API, never the
//!   environment or the exe path);
//! - folders are created with an explicit, protected DACL ([`DIR_SDDL`]) and, on every use,
//!   opened without following reparse points; their owner (SYSTEM or Administrators) and DACL
//!   (no write for anyone else) are verified on that same handle;
//! - files are opened with `FILE_FLAG_OPEN_REPARSE_POINT` and rejected if they are a reparse
//!   point or directory, have more than one link, or their final path is not directly inside
//!   the verified folder;
//! - renames go through the already-validated handle (`SetFileInformationByHandle`).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, GENERIC_ALL,
    GENERIC_WRITE, HANDLE, HLOCAL, LocalFree,
};
use windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT, SetSecurityInfo,
};
use windows::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, GetAce,
    GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT, FILE_CREATION_DISPOSITION,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_NAME_NORMALIZED,
    FILE_READ_ATTRIBUTES, FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FileRenameInfo, GETFINALPATHNAMEBYHANDLE_FLAGS, GetFileInformationByHandle,
    GetFinalPathNameByHandleW, OPEN_EXISTING, READ_CONTROL, SetFileInformationByHandle,
    VOLUME_NAME_DOS,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::{Owned, PCWSTR, PWSTR};

use crate::win::wide;

/// DACL for `sofa` and `sofa\logs`: protected (no inheritance from Program Files), SYSTEM and
/// Administrators full control, Users read/list. Children inherit it.
pub const DIR_SDDL: &str = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FRFX;;;BU)";

/// DACL for admin-only files (`tv.json`): protected, SYSTEM and Administrators only.
pub const ADMIN_FILE_SDDL: &str = "D:P(A;;FA;;;SY)(A;;FA;;;BA)";

/// SIDs allowed to own the protected folders and files.
const TRUSTED_OWNERS: [&str; 2] = ["S-1-5-18", "S-1-5-32-544"];
/// SIDs that may hold write rights: SYSTEM, Administrators, TrustedInstaller (inherited on
/// Program Files subfolders) and CREATOR OWNER (inherit-only placeholder; whoever can create
/// children is already trusted).
const TRUSTED_WRITERS: [&str; 4] = [
    "S-1-5-18",
    "S-1-5-32-544",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
    "S-1-3-0",
];
/// Access bits that allow modifying a file or folder (or its children, owner or DACL).
const WRITE_MASK: u32 = 0x0002 // FILE_WRITE_DATA / FILE_ADD_FILE
    | 0x0004 // FILE_APPEND_DATA / FILE_ADD_SUBDIRECTORY
    | 0x0010 // FILE_WRITE_EA
    | 0x0040 // FILE_DELETE_CHILD
    | 0x0100 // FILE_WRITE_ATTRIBUTES
    | 0x0001_0000 // DELETE
    | 0x0004_0000 // WRITE_DAC
    | 0x0008_0000 // WRITE_OWNER
    | 0x0200_0000 // MAXIMUM_ALLOWED
    | GENERIC_ALL.0
    | GENERIC_WRITE.0;
const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const ACCESS_DENIED_ACE_TYPE: u8 = 1;

/// `%ProgramFiles%\sofa`, from the known-folder API (not the environment).
pub fn sofa_dir() -> Result<PathBuf> {
    // SAFETY: valid GUID; the returned string is freed with CoTaskMemFree below.
    let p = unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None) }
        .context("SHGetKnownFolderPath(ProgramFiles)")?;
    // SAFETY: `p` is a NUL-terminated string from the API.
    let s = unsafe { p.to_string() };
    // SAFETY: allocated by SHGetKnownFolderPath.
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    let root = PathBuf::from(s.context("ProgramFiles path is not UTF-16")?);
    if !root.is_absolute() {
        bail!("ProgramFiles path is not absolute");
    }
    Ok(root.join("sofa"))
}

/// A security descriptor built from SDDL (freed on drop).
pub struct Sd(PSECURITY_DESCRIPTOR);

impl Sd {
    pub fn from_sddl(sddl: &str) -> Result<Self> {
        let w = wide(sddl);
        let mut psd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: NUL-terminated SDDL; `psd` is freed in Drop.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(w.as_ptr()),
                SDDL_REVISION_1,
                &mut psd,
                None,
            )
        }
        .context("ConvertStringSecurityDescriptorToSecurityDescriptorW")?;
        Ok(Self(psd))
    }

    /// Security attributes pointing at this descriptor (valid while `self` lives).
    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: false.into(),
        }
    }

    /// The DACL inside this descriptor (valid while `self` lives).
    fn dacl(&self) -> Result<*mut ACL> {
        let mut present = windows::core::BOOL::default();
        let mut defaulted = windows::core::BOOL::default();
        let mut dacl: *mut ACL = std::ptr::null_mut();
        // SAFETY: valid descriptor; out pointers are valid.
        unsafe { GetSecurityDescriptorDacl(self.0, &mut present, &mut dacl, &mut defaulted) }
            .context("GetSecurityDescriptorDacl")?;
        if !present.as_bool() || dacl.is_null() {
            bail!("descriptor has no DACL");
        }
        Ok(dacl)
    }

    /// Run the owner/DACL check on this descriptor.
    #[cfg(test)]
    pub fn check(&self) -> Result<()> {
        // SAFETY: valid descriptor.
        unsafe { check_security_descriptor(self.0) }
    }
}

impl Drop for Sd {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

/// Create `dir` with [`DIR_SDDL`] unless it already exists (then [`verify_dir`] decides).
pub fn ensure_dir(dir: &Path) -> Result<()> {
    let sd = Sd::from_sddl(DIR_SDDL)?;
    let sa = sd.attributes();
    let path = wide(&dir.to_string_lossy());
    // SAFETY: NUL-terminated path; `sa` and the descriptor outlive the call.
    let res = unsafe { CreateDirectoryW(PCWSTR(path.as_ptr()), Some(&sa)) };
    match res {
        Ok(()) => Ok(()),
        Err(e) if e.code() == ERROR_ALREADY_EXISTS.to_hresult() => Ok(()),
        Err(e) => Err(e).with_context(|| format!("CreateDirectoryW({})", dir.display())),
    }
}

/// Open a directory without following reparse points.
fn open_dir_no_follow(path: &Path, access: u32) -> Result<Owned<HANDLE>> {
    open_raw(
        path,
        access,
        OPEN_EXISTING,
        FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0,
        None,
    )
}

/// Open a file without following reparse points. `sa` applies only if the file is created.
pub fn open_file_no_follow(
    path: &Path,
    access: u32,
    disposition: FILE_CREATION_DISPOSITION,
    sa: Option<&SECURITY_ATTRIBUTES>,
) -> Result<Owned<HANDLE>> {
    open_raw(
        path,
        access,
        disposition,
        FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_ATTRIBUTE_NORMAL.0,
        sa,
    )
}

fn open_raw(
    path: &Path,
    access: u32,
    disposition: FILE_CREATION_DISPOSITION,
    flags: u32,
    sa: Option<&SECURITY_ATTRIBUTES>,
) -> Result<Owned<HANDLE>> {
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    let w = wide(&path.to_string_lossy());
    // SAFETY: NUL-terminated path; `sa` (if any) outlives the call; the handle is wrapped
    // immediately.
    let h = unsafe {
        CreateFileW(
            PCWSTR(w.as_ptr()),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            sa.map(std::ptr::from_ref),
            disposition,
            FILE_FLAGS_AND_ATTRIBUTES(flags),
            None,
        )
    }
    .with_context(|| format!("CreateFileW({})", path.display()))?;
    // SAFETY: valid handle we own from here on.
    Ok(unsafe { Owned::new(h) })
}

/// True if `e` (from an open in this module) means "file or folder does not exist".
pub fn is_not_found(e: &anyhow::Error) -> bool {
    e.chain()
        .filter_map(|c| c.downcast_ref::<windows::core::Error>())
        .any(|w| {
            w.code() == ERROR_FILE_NOT_FOUND.to_hresult()
                || w.code() == ERROR_PATH_NOT_FOUND.to_hresult()
        })
}

pub fn file_info(h: HANDLE) -> Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: valid handle and out struct.
    unsafe { GetFileInformationByHandle(h, &mut info) }.context("GetFileInformationByHandle")?;
    Ok(info)
}

pub fn final_path(h: HANDLE) -> Result<String> {
    let mut buf = vec![0u16; 1024];
    // SAFETY: valid handle; buffer length is passed via the slice.
    let n = unsafe {
        GetFinalPathNameByHandleW(
            h,
            &mut buf,
            GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0),
        )
    } as usize;
    if n == 0 || n >= buf.len() {
        bail!("GetFinalPathNameByHandleW failed or path too long");
    }
    Ok(String::from_utf16_lossy(&buf[..n]))
}

/// Check that `dir` is a real directory (not a reparse point) with a trusted owner and no
/// write access for untrusted SIDs. Returns its final path.
pub fn verify_dir(dir: &Path) -> Result<String> {
    let h = open_dir_no_follow(dir, READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0)?;
    let info = file_info(*h)?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0
    {
        bail!("{} is a reparse point or not a directory", dir.display());
    }
    verify_handle_security(*h).with_context(|| format!("unsafe ACL on {}", dir.display()))?;
    final_path(*h)
}

/// Owner/DACL check on an open handle (needs `READ_CONTROL`).
pub fn verify_handle_security(h: HANDLE) -> Result<()> {
    let mut psd = PSECURITY_DESCRIPTOR::default();
    // SAFETY: valid handle opened with READ_CONTROL; `psd` is freed below.
    let err = unsafe {
        GetSecurityInfo(
            h,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut psd),
        )
    };
    if err != ERROR_SUCCESS {
        bail!("GetSecurityInfo: {err:?}");
    }
    // SAFETY: `psd` is a valid self-relative descriptor from GetSecurityInfo.
    let checked = unsafe { check_security_descriptor(psd) };
    // SAFETY: allocated by GetSecurityInfo.
    unsafe { LocalFree(Some(HLOCAL(psd.0))) };
    checked
}

/// Replace the DACL of an open handle (needs `WRITE_DAC`) with the protected DACL of `sd`.
pub fn set_protected_dacl(h: HANDLE, sd: &Sd) -> Result<()> {
    let dacl = sd.dacl()?;
    // SAFETY: valid handle; the DACL points into `sd`, which outlives the call.
    let err = unsafe {
        SetSecurityInfo(
            h,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(dacl),
            None,
        )
    };
    if err != ERROR_SUCCESS {
        bail!("SetSecurityInfo: {err:?}");
    }
    Ok(())
}

/// Owner and DACL checks.
///
/// # Safety
/// `psd` must point to a valid security descriptor.
unsafe fn check_security_descriptor(psd: PSECURITY_DESCRIPTOR) -> Result<()> {
    let mut owner = PSID::default();
    let mut defaulted = windows::core::BOOL::default();
    // SAFETY: caller guarantees `psd`; out pointers are valid.
    unsafe { GetSecurityDescriptorOwner(psd, &mut owner, &mut defaulted) }
        .context("GetSecurityDescriptorOwner")?;
    if owner.0.is_null() {
        bail!("no owner");
    }
    // SAFETY: owner SID points into `psd`.
    let owner = unsafe { sid_string(owner) }?;
    if !owner_trusted(&owner) {
        bail!("owner {owner} is not SYSTEM or Administrators");
    }
    let mut present = windows::core::BOOL::default();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    // SAFETY: as above.
    unsafe { GetSecurityDescriptorDacl(psd, &mut present, &mut dacl, &mut defaulted) }
        .context("GetSecurityDescriptorDacl")?;
    if !present.as_bool() || dacl.is_null() {
        bail!("no DACL (everyone has full access)");
    }
    // SAFETY: `dacl` points into `psd`.
    let count = unsafe { (*dacl).AceCount };
    for i in 0..u32::from(count) {
        let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: index < AceCount.
        unsafe { GetAce(dacl, i, &mut ace) }.context("GetAce")?;
        // SAFETY: every ACE starts with an ACE_HEADER.
        let ace_type = unsafe { (*(ace as *const ACE_HEADER)).AceType };
        match ace_type {
            ACCESS_DENIED_ACE_TYPE => continue,
            ACCESS_ALLOWED_ACE_TYPE => {}
            other => bail!("unexpected ACE type {other}"),
        }
        // SAFETY: allowed ACEs have the ACCESS_ALLOWED_ACE layout; the SID starts at SidStart.
        let (mask, sid) = unsafe {
            let a = &*(ace as *const ACCESS_ALLOWED_ACE);
            (a.Mask, PSID(&a.SidStart as *const u32 as *mut _))
        };
        // SAFETY: SID inside the ACE.
        let sid = unsafe { sid_string(sid) }?;
        if !ace_ok(&sid, mask) {
            bail!("{sid} has write access (mask {mask:#x})");
        }
    }
    Ok(())
}

/// `S-1-...` form of a SID.
///
/// # Safety
/// `sid` must be a valid SID.
unsafe fn sid_string(sid: PSID) -> Result<String> {
    let mut s = PWSTR::null();
    // SAFETY: caller guarantees `sid`; `s` is freed with LocalFree.
    unsafe { ConvertSidToStringSidW(sid, &mut s) }.context("ConvertSidToStringSidW")?;
    // SAFETY: NUL-terminated string from the API.
    let out = unsafe { s.to_string() };
    // SAFETY: allocated by ConvertSidToStringSidW.
    unsafe { LocalFree(Some(HLOCAL(s.0.cast()))) };
    Ok(out?)
}

fn owner_trusted(sid: &str) -> bool {
    TRUSTED_OWNERS.contains(&sid)
}

/// An allow ACE is acceptable if its SID is trusted or it grants no write-type right.
fn ace_ok(sid: &str, mask: u32) -> bool {
    TRUSTED_WRITERS.contains(&sid) || mask & WRITE_MASK == 0
}

/// A file handle is acceptable only if it is a plain file with exactly one link.
fn file_attrs_ok(attributes: u32, links: u32) -> bool {
    attributes & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_DIRECTORY.0) == 0 && links == 1
}

/// True if `file` (a final path) is directly inside `dir` (a final path).
fn is_direct_child(dir: &str, file: &str) -> bool {
    let Some((parent, name)) = file.rsplit_once('\\') else {
        return false;
    };
    !name.is_empty()
        && !dir.is_empty()
        && parent.to_lowercase() == dir.trim_end_matches('\\').to_lowercase()
}

/// Validate an open file handle: plain file, one link, directly inside `dir_final`.
pub fn check_file(h: HANDLE, path: &Path, dir_final: &str) -> Result<BY_HANDLE_FILE_INFORMATION> {
    let info = file_info(h)?;
    if !file_attrs_ok(info.dwFileAttributes, info.nNumberOfLinks) {
        bail!(
            "{} is a reparse point, directory or hard link (links={})",
            path.display(),
            info.nNumberOfLinks
        );
    }
    let fin = final_path(h)?;
    if !is_direct_child(dir_final, &fin) {
        bail!("{} resolves outside its folder ({fin})", path.display());
    }
    Ok(info)
}

/// File size from handle information.
pub fn size_of_info(info: &BY_HANDLE_FILE_INFORMATION) -> u64 {
    (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow)
}

/// `\\?\` form of an absolute path (what the rename API expects for a full name).
fn verbatim(path: &Path) -> String {
    let s = path.to_string_lossy();
    if s.starts_with(r"\\?\") {
        s.into_owned()
    } else {
        format!(r"\\?\{s}")
    }
}

/// Rename the open file itself (replacing `to`): a link at `to` is replaced, never followed.
pub fn rename_handle(h: HANDLE, to: &Path) -> Result<()> {
    let name: Vec<u16> = verbatim(to).encode_utf16().collect();
    let bytes = size_of::<FILE_RENAME_INFO>() + name.len() * 2;
    let mut buf = vec![0u64; bytes.div_ceil(8)];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: `buf` is zeroed, 8-aligned and large enough for the header plus the name and
    // a NUL (FileName[1] already reserves one u16).
    unsafe {
        (*info).Anonymous.ReplaceIfExists = true;
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            name.len(),
        );
        SetFileInformationByHandle(h, FileRenameInfo, info.cast(), bytes as u32)
    }
    .context("SetFileInformationByHandle(FileRenameInfo)")
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows::Win32::Storage::FileSystem::{
        DELETE, FILE_APPEND_DATA, FILE_GENERIC_READ, OPEN_ALWAYS, SYNCHRONIZE,
    };

    /// Fresh scratch folder under %TEMP% (pid + counter: SystemTime nanos collide on Windows).
    pub fn scratch() -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "sofa-logon-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    pub fn dir_final(dir: &Path) -> String {
        let h = open_dir_no_follow(dir, READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0).unwrap();
        final_path(*h).unwrap()
    }

    fn open_append(path: &Path, dir_final: &str) -> Result<(std::fs::File, u64)> {
        let h = open_file_no_follow(
            path,
            FILE_APPEND_DATA.0 | FILE_READ_ATTRIBUTES.0 | DELETE.0 | SYNCHRONIZE.0,
            OPEN_ALWAYS,
            None,
        )?;
        let info = check_file(*h, path, dir_final)?;
        // SAFETY: we own the handle; ownership moves into the File.
        let f = unsafe { std::fs::File::from_raw_handle(h.0.cast()) };
        std::mem::forget(h);
        Ok((f, size_of_info(&info)))
    }

    #[test]
    fn open_rename_and_reject_hard_link() {
        let dir = scratch();
        let fin = dir_final(&dir);
        let path = dir.join("t.log");
        let (mut f, size) = open_append(&path, &fin).unwrap();
        assert_eq!(size, 0);
        f.write_all(b"one\n").unwrap();
        let old = dir.join("t.old.log");
        std::fs::write(&old, "stale").unwrap();
        rename_handle(HANDLE(f.as_raw_handle().cast()), &old).unwrap();
        drop(f);
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "one\n");

        let link = dir.join("h.log");
        std::fs::hard_link(&old, &link).unwrap();
        assert!(open_append(&link, &fin).is_err());
        assert!(open_append(&path, r"\\?\C:\Windows").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_not_found() {
        let dir = scratch();
        let e = open_file_no_follow(
            &dir.join("nope.json"),
            FILE_GENERIC_READ.0,
            OPEN_EXISTING,
            None,
        )
        .unwrap_err();
        assert!(is_not_found(&e));
        let e = open_file_no_follow(
            &dir.join("nodir").join("nope.json"),
            FILE_GENERIC_READ.0,
            OPEN_EXISTING,
            None,
        )
        .unwrap_err();
        assert!(is_not_found(&e));
        assert!(!is_not_found(&anyhow::anyhow!("other")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn check_sddl(sddl: &str) -> Result<()> {
        Sd::from_sddl(sddl).unwrap().check()
    }

    #[test]
    fn own_dacls_pass_with_trusted_owner() {
        for dacl in [DIR_SDDL, ADMIN_FILE_SDDL] {
            check_sddl(&format!("O:SY{dacl}")).unwrap();
            check_sddl(&format!("O:BA{dacl}")).unwrap();
            assert!(check_sddl(&format!("O:BU{dacl}")).is_err());
            assert!(check_sddl(dacl).is_err(), "missing owner must fail");
        }
    }

    #[test]
    fn program_files_style_subfolder_passes() {
        // What an admin-created Program Files subfolder inherits.
        check_sddl(
            "O:BAD:AI(A;OICIIO;GA;;;CO)(A;OICIIO;GA;;;SY)(A;;0x1301bf;;;SY)(A;OICIIO;GA;;;BA)\
             (A;;0x1301bf;;;BA)(A;OICIIO;GXGR;;;BU)(A;;0x1200a9;;;BU)\
             (A;CIIO;GA;;;S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464)\
             (A;;0x1200a9;;;AC)",
        )
        .unwrap();
    }

    #[test]
    fn user_write_is_rejected() {
        for bad in [
            "O:SYD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BU)",
            "O:SYD:P(A;OICI;FA;;;SY)(A;CI;0x4;;;BU)", // add subdirectory (ProgramData style)
            "O:SYD:P(A;OICI;FA;;;SY)(A;OICIIO;GW;;;AU)",
            "O:SYD:P(A;OICI;FA;;;SY)(A;;WD;;;WD)",
            "O:SYD:NO_ACCESS_CONTROL",
        ] {
            assert!(check_sddl(bad).is_err(), "{bad}");
        }
        // Deny ACEs never grant anything.
        check_sddl("O:SYD:P(D;;FA;;;BU)(A;OICI;FA;;;SY)").unwrap();
    }

    #[test]
    fn ace_and_owner_rules() {
        assert!(owner_trusted("S-1-5-18"));
        assert!(owner_trusted("S-1-5-32-544"));
        assert!(!owner_trusted("S-1-5-32-545"));
        assert!(ace_ok("S-1-5-32-545", 0x1200a9));
        assert!(!ace_ok("S-1-5-32-545", 0x4));
        assert!(!ace_ok("S-1-1-0", GENERIC_ALL.0));
        assert!(ace_ok("S-1-5-18", GENERIC_ALL.0));
    }

    #[test]
    fn file_handle_rules() {
        assert!(file_attrs_ok(0x20, 1));
        assert!(!file_attrs_ok(0x20, 2), "hard link");
        assert!(!file_attrs_ok(FILE_ATTRIBUTE_REPARSE_POINT.0, 1));
        assert!(!file_attrs_ok(FILE_ATTRIBUTE_DIRECTORY.0, 1));
    }

    #[test]
    fn direct_child_check() {
        let dir = r"\\?\C:\Program Files\sofa\logs";
        assert!(is_direct_child(
            dir,
            r"\\?\C:\Program Files\sofa\logs\service.log"
        ));
        assert!(is_direct_child(
            dir,
            r"\\?\c:\program files\SOFA\logs\pinpad.log"
        ));
        assert!(is_direct_child(
            &format!("{dir}\\"),
            r"\\?\C:\Program Files\sofa\logs\x.log"
        ));
        assert!(!is_direct_child(dir, r"\\?\C:\Windows\System32\evil.dll"));
        assert!(!is_direct_child(
            dir,
            r"\\?\C:\Program Files\sofa\logs\sub\x.log"
        ));
        assert!(!is_direct_child(dir, r"\\?\C:\Program Files\sofa\logs\"));
        assert!(!is_direct_child("", r"\x.log"));
    }

    #[test]
    fn sofa_dir_is_fixed_under_program_files() {
        let d = sofa_dir().unwrap();
        assert!(d.ends_with("sofa"));
        let pf = std::env::var_os("ProgramW6432")
            .or_else(|| std::env::var_os("ProgramFiles"))
            .unwrap();
        assert!(
            d.to_string_lossy()
                .to_lowercase()
                .starts_with(&pf.to_string_lossy().to_lowercase())
        );
    }

    #[test]
    fn verbatim_prefix() {
        assert_eq!(
            verbatim(Path::new(r"C:\Program Files\sofa\logs\a.old.log")),
            r"\\?\C:\Program Files\sofa\logs\a.old.log"
        );
        assert_eq!(verbatim(Path::new(r"\\?\C:\x")), r"\\?\C:\x");
    }
}
