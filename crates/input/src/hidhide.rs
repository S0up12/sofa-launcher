//! HidHide (Nefarius): while sofa's virtual Xbox pad is plugged in, the real pad is hidden
//! from everything but sofa, so a game that reads both does not get every input twice.
//! sofa whitelists its own exe, adds the real pads' HID devices to the blacklist and turns
//! hiding on; [`Hidden::restore`] (or drop) puts every list and flag back. What was changed
//! is written to a file first, so a crash is undone on the next start.
//!
//! Hiding only blocks new opens: it must happen before the game opens its controllers.

use std::path::PathBuf;

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GETIDLIST_FILTER_ENUMERATOR, CM_GETIDLIST_FILTER_PRESENT, CM_Get_Device_ID_List_SizeW,
    CM_Get_Device_ID_ListW, CR_SUCCESS,
};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    QueryDosDeviceW,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::core::{HSTRING, w};

// CTL_CODE(0x8001, 2048 + n, METHOD_BUFFERED, FILE_READ_DATA), from HidHide's sources.
const GET_WHITELIST: u32 = 0x8001_6000;
const SET_WHITELIST: u32 = 0x8001_6004;
const GET_BLACKLIST: u32 = 0x8001_6008;
const SET_BLACKLIST: u32 = 0x8001_600C;
const GET_ACTIVE: u32 = 0x8001_6010;
const SET_ACTIVE: u32 = 0x8001_6014;

/// HidHide changes to undo.
pub struct Hidden {
    added: Vec<String>,
    was_active: bool,
    done: bool,
}

/// Hide the HID devices of pads with these (vendor, product) ids from everything but sofa.
/// `None` when there is nothing to hide or HidHide is not installed (logged).
pub fn hide(ids: &[(u16, u16)]) -> Option<Hidden> {
    let devices: Vec<String> = hid_device_ids()
        .into_iter()
        .filter(|d| ids.iter().any(|&(v, p)| matches_pad(d, v, p)))
        .collect();
    if devices.is_empty() {
        return None;
    }
    let ctl = match Control::open() {
        Ok(c) => c,
        Err(e) => {
            tracing::info!("HidHide not available ({e}); a game may also read the real pad");
            return None;
        }
    };
    let r = (|| -> windows::core::Result<Hidden> {
        let me = nt_path_of_self()?;
        let mut white = ctl.get_list(GET_WHITELIST)?;
        if !white.iter().any(|w| w.eq_ignore_ascii_case(&me)) {
            white.push(me);
            ctl.set_list(SET_WHITELIST, &white)?;
        }
        let mut black = ctl.get_list(GET_BLACKLIST)?;
        let added: Vec<String> = devices
            .into_iter()
            .filter(|d| !black.iter().any(|b| b.eq_ignore_ascii_case(d)))
            .collect();
        let hidden = Hidden {
            added: added.clone(),
            was_active: ctl.get_active()?,
            done: false,
        };
        hidden.save();
        black.extend(added);
        ctl.set_list(SET_BLACKLIST, &black)?;
        ctl.set_active(true)?;
        Ok(hidden)
    })();
    match r {
        Ok(h) => {
            tracing::info!(devices = ?h.added, "real pad hidden from games (HidHide)");
            Some(h)
        }
        Err(e) => {
            tracing::warn!("HidHide: could not hide the real pad: {e}");
            None
        }
    }
}

/// Undo a hide a crashed run left behind.
pub fn restore_leftover() {
    let Some(path) = state_file() else { return };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let mut lines = text.lines();
    let was_active = lines.next() == Some("1");
    let mut h = Hidden {
        added: lines.map(str::to_owned).collect(),
        was_active,
        done: false,
    };
    tracing::info!("HidHide: undoing a hide left by an earlier run");
    h.restore();
}

impl Hidden {
    /// Unhide: drop sofa's blacklist entries and put the active flag back.
    pub fn restore(&mut self) {
        if std::mem::replace(&mut self.done, true) {
            return;
        }
        let r = Control::open().and_then(|ctl| {
            let black: Vec<String> = ctl
                .get_list(GET_BLACKLIST)?
                .into_iter()
                .filter(|b| !self.added.iter().any(|a| a.eq_ignore_ascii_case(b)))
                .collect();
            ctl.set_list(SET_BLACKLIST, &black)?;
            ctl.set_active(self.was_active)
        });
        match r {
            Ok(()) => {
                if let Some(p) = state_file() {
                    let _ = std::fs::remove_file(p);
                }
                tracing::info!("real pad visible to games again (HidHide)");
            }
            Err(e) => tracing::warn!("HidHide: could not unhide the real pad: {e}"),
        }
    }

    fn save(&self) {
        let Some(path) = state_file() else { return };
        let mut text = String::from(if self.was_active { "1" } else { "0" });
        for a in &self.added {
            text.push('\n');
            text.push_str(a);
        }
        if let Err(e) = std::fs::write(&path, text) {
            tracing::warn!("HidHide: could not write {}: {e}", path.display());
        }
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        self.restore();
    }
}

/// `%APPDATA%\sofa\hidhide.txt`: line 1 the earlier active flag, then sofa's entries.
fn state_file() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join("sofa");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join("hidhide.txt"))
}

/// A HID device instance id belongs to this pad (USB `VID_054C&PID_0CE6`, Bluetooth
/// `VID&0002054C_PID&0CE6`).
fn matches_pad(id: &str, vid: u16, pid: u16) -> bool {
    let id = id.to_ascii_uppercase();
    id.contains(&format!("VID_{vid:04X}&PID_{pid:04X}"))
        || id.contains(&format!("{vid:04X}_PID&{pid:04X}"))
}

/// Instance ids of present devices under the HID enumerator.
fn hid_device_ids() -> Vec<String> {
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    let mut len = 0u32;
    // SAFETY: the size call fills `len`; the buffer then has that many u16s.
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut len, w!("HID"), flags) != CR_SUCCESS {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if CM_Get_Device_ID_ListW(w!("HID"), &mut buf, flags) != CR_SUCCESS {
            return Vec::new();
        }
        split_multi_sz(&buf)
    }
}

fn split_multi_sz(buf: &[u16]) -> Vec<String> {
    buf.split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

fn multi_sz(list: &[String]) -> Vec<u16> {
    let mut out: Vec<u16> = list
        .iter()
        .flat_map(|s| s.encode_utf16().chain([0]))
        .collect();
    out.push(0);
    out
}

/// This exe as HidHide's whitelist wants it: `\Device\HarddiskVolumeN\...`.
fn nt_path_of_self() -> windows::core::Result<String> {
    let exe = std::env::current_exe().map_err(|_| windows::core::Error::from_thread())?;
    let exe = exe.to_string_lossy();
    let (drive, rest) = exe.split_at(exe.find(':').map_or(0, |i| i + 1));
    let mut buf = [0u16; 512];
    // SAFETY: valid NUL-terminated input; output buffer length passed.
    let n = unsafe { QueryDosDeviceW(&HSTRING::from(drive), Some(&mut buf)) };
    if n == 0 {
        return Err(windows::core::Error::from_thread());
    }
    let device = split_multi_sz(&buf[..n as usize]);
    Ok(format!(
        "{}{rest}",
        device.first().map_or("", String::as_str)
    ))
}

/// An open `\\.\HidHide` control device.
struct Control(HANDLE);

impl Control {
    fn open() -> windows::core::Result<Self> {
        // SAFETY: plain CreateFileW on a device name; handle closed in Drop.
        unsafe {
            CreateFileW(
                w!(r"\\.\HidHide"),
                (GENERIC_READ | GENERIC_WRITE).0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
            .map(Self)
        }
    }

    fn ioctl(&self, code: u32, input: &[u8], output: &mut [u8]) -> windows::core::Result<usize> {
        let mut n = 0u32;
        // SAFETY: buffers are valid for the lengths passed; synchronous handle.
        unsafe {
            DeviceIoControl(
                self.0,
                code,
                (!input.is_empty()).then_some(input.as_ptr().cast()),
                input.len() as u32,
                (!output.is_empty()).then_some(output.as_mut_ptr().cast()),
                output.len() as u32,
                Some(&mut n),
                None,
            )?;
        }
        Ok(n as usize)
    }

    fn get_list(&self, code: u32) -> windows::core::Result<Vec<String>> {
        // The driver rejects any output buffer but the exact size; a call without one asks it.
        let size = self.ioctl(code, &[], &mut [])?;
        let mut buf = vec![0u8; size];
        let n = self.ioctl(code, &[], &mut buf)?;
        let wide: Vec<u16> = buf[..n]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        Ok(split_multi_sz(&wide))
    }

    fn set_list(&self, code: u32, list: &[String]) -> windows::core::Result<()> {
        let bytes: Vec<u8> = multi_sz(list)
            .iter()
            .flat_map(|c| c.to_le_bytes())
            .collect();
        self.ioctl(code, &bytes, &mut []).map(drop)
    }

    fn get_active(&self) -> windows::core::Result<bool> {
        let mut b = [0u8];
        self.ioctl(GET_ACTIVE, &[], &mut b)?;
        Ok(b[0] != 0)
    }

    fn set_active(&self, on: bool) -> windows::core::Result<()> {
        self.ioctl(SET_ACTIVE, &[u8::from(on)], &mut []).map(drop)
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        // SAFETY: handle from CreateFileW, closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_usb_and_bluetooth_ids() {
        let usb = r"HID\VID_054C&PID_0CE6&MI_03\7&12099795&0&0000";
        let bt = r"HID\{00001124-0000-1000-8000-00805f9b34fb}_VID&0002054c_PID&0ce6\8&1&0&0000";
        assert!(matches_pad(usb, 0x054C, 0x0CE6));
        assert!(matches_pad(bt, 0x054C, 0x0CE6));
        assert!(!matches_pad(usb, 0x045E, 0x028E));
    }

    #[test]
    fn multi_sz_round_trips() {
        let list = vec!["a".to_owned(), r"HID\x".to_owned()];
        assert_eq!(split_multi_sz(&multi_sz(&list)), list);
        assert_eq!(multi_sz(&[]), vec![0]);
    }
}
