//! Notification-area icon and its context menu.

use sofa_core::i18n::tr;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION,
    NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyMenu, GetCursorPos,
    GetSystemMetrics, HICON, HMENU, IDI_APPLICATION, LR_DEFAULTCOLOR, LoadIconW, MENU_ITEM_FLAGS,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, PostMessageW, SM_CXSMICON, SetForegroundWindow,
    SetMenuDefaultItem, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_NULL,
};
use windows::core::HSTRING;

use crate::events::TrayCommand;

/// Our one icon's id within the window.
const TRAY_ID: u32 = 1;
/// Tooltip text.
const TIP: &str = "sofa";
/// App icon shared with the shell.
const ICON_BYTES: &[u8] = include_bytes!("../../shell/src-tauri/icons/icon.ico");
/// Icon format version for `CreateIconFromResourceEx`.
const ICON_VERSION: u32 = 0x0003_0000;

/// Check marks shown in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MenuState {
    pub stripped: bool,
    pub run_at_logon: bool,
}

impl MenuState {
    /// Pack into a `WPARAM` for posting across threads.
    pub fn to_bits(self) -> usize {
        usize::from(self.stripped) | (usize::from(self.run_at_logon) << 1)
    }

    /// Inverse of [`MenuState::to_bits`].
    pub fn from_bits(bits: usize) -> Self {
        Self {
            stripped: bits & 1 != 0,
            run_at_logon: bits & 2 != 0,
        }
    }
}

/// Menu layout: `None` is a separator.
fn items() -> [Option<(TrayCommand, &'static str)>; 10] {
    [
        Some((TrayCommand::OpenShell, tr("Open sofa"))),
        None,
        Some((
            TrayCommand::ToggleStripped,
            tr("Stripped mode (no launcher)"),
        )),
        Some((TrayCommand::ToggleRunAtLogon, tr("Run at logon"))),
        None,
        Some((TrayCommand::Sleep, tr("Sleep"))),
        Some((TrayCommand::Restart, tr("Restart"))),
        Some((TrayCommand::ShutDown, tr("Shut down"))),
        None,
        Some((TrayCommand::Quit, tr("Quit sofa"))),
    ]
}

/// Menu item id for `cmd` (never 0, which `TrackPopupMenu` uses for "nothing chosen").
pub fn id_for(cmd: TrayCommand) -> u32 {
    match cmd {
        TrayCommand::OpenShell => 1,
        TrayCommand::ToggleStripped => 2,
        TrayCommand::ToggleRunAtLogon => 3,
        TrayCommand::Sleep => 4,
        TrayCommand::Restart => 5,
        TrayCommand::ShutDown => 6,
        TrayCommand::Quit => 7,
    }
}

/// Inverse of [`id_for`].
pub fn command_for_id(id: u32) -> Option<TrayCommand> {
    items()
        .into_iter()
        .flatten()
        .map(|(cmd, _)| cmd)
        .find(|&cmd| id_for(cmd) == id)
}

/// Load the app icon at the small-icon size, falling back to the stock application icon.
pub fn load_icon() -> HICON {
    // SAFETY: plain Win32 calls; the slice outlives the call.
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON).max(16);
        if let Some(image) = crate::ico::best_image(ICON_BYTES, size as u32) {
            match CreateIconFromResourceEx(image, true, ICON_VERSION, size, size, LR_DEFAULTCOLOR) {
                Ok(icon) => return icon,
                Err(e) => tracing::warn!("tray icon: {e}"),
            }
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ID,
        ..Default::default()
    }
}

/// Add the icon; `callback` is the window message that receives clicks
/// (`NOTIFYICON_VERSION_4` semantics: event in `LOWORD(lParam)`). Returns success.
pub fn add(hwnd: HWND, icon: HICON, callback: u32) -> bool {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
    nid.uCallbackMessage = callback;
    nid.hIcon = icon;
    for (dst, src) in nid.szTip.iter_mut().zip(TIP.encode_utf16()) {
        *dst = src;
    }
    // SAFETY: `nid` is fully initialised and lives across the calls.
    unsafe {
        if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
            return false;
        }
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
    }
    true
}

/// Remove the icon (no-op if it is not there).
pub fn remove(hwnd: HWND) {
    let nid = data(hwnd);
    // SAFETY: `nid` identifies our icon.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

/// Show the context menu at the cursor and return the chosen command.
/// Runs a modal loop: the caller must not hold window state borrows across it.
pub fn show_menu(hwnd: HWND, state: MenuState) -> Option<TrayCommand> {
    // SAFETY: menu handle is created and destroyed here; hwnd is our window.
    unsafe {
        let menu = match CreatePopupMenu() {
            Ok(menu) => menu,
            Err(e) => {
                tracing::warn!("tray menu: {e}");
                return None;
            }
        };
        let chosen = fill_and_track(hwnd, menu, state);
        let _ = DestroyMenu(menu);
        chosen
    }
}

/// SAFETY: `menu` must be a valid popup menu and `hwnd` our window.
unsafe fn fill_and_track(hwnd: HWND, menu: HMENU, state: MenuState) -> Option<TrayCommand> {
    // SAFETY: per function contract.
    unsafe {
        for item in items() {
            let result = match item {
                None => AppendMenuW(menu, MF_SEPARATOR, 0, None),
                Some((cmd, text)) => {
                    let checked = match cmd {
                        TrayCommand::ToggleStripped => state.stripped,
                        TrayCommand::ToggleRunAtLogon => state.run_at_logon,
                        _ => false,
                    };
                    let flags = MF_STRING
                        | if checked {
                            MF_CHECKED
                        } else {
                            MENU_ITEM_FLAGS(0)
                        };
                    AppendMenuW(menu, flags, id_for(cmd) as usize, &HSTRING::from(text))
                }
            };
            if let Err(e) = result {
                tracing::warn!("tray menu item: {e}");
            }
        }
        let _ = SetMenuDefaultItem(menu, id_for(TrayCommand::OpenShell), 0);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Without this the menu does not close when clicking elsewhere (KB135788).
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        command_for_id(id.0 as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_are_unique() {
        let cmds: Vec<_> = items().into_iter().flatten().map(|(c, _)| c).collect();
        assert_eq!(cmds.len(), 7);
        for cmd in &cmds {
            assert_ne!(id_for(*cmd), 0);
            assert_eq!(command_for_id(id_for(*cmd)), Some(*cmd));
        }
        assert_eq!(command_for_id(0), None);
    }

    #[test]
    fn menu_state_bits() {
        for stripped in [false, true] {
            for run_at_logon in [false, true] {
                let s = MenuState {
                    stripped,
                    run_at_logon,
                };
                assert_eq!(MenuState::from_bits(s.to_bits()), s);
            }
        }
    }
}
