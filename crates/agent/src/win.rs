//! The agent's hidden top-level window and the main-thread message loop.
//!
//! A real (hidden, `WS_EX_TOOLWINDOW`) top-level window rather than a message-only one,
//! because only top-level windows receive broadcasts such as `TaskbarCreated`,
//! `WM_QUERYENDSESSION` and `WM_POWERBROADCAST`. It owns the tray icon and turns power,
//! session and display notifications into [`AgentEvent`]s.
//!
//! Window state lives in a thread-local because the window procedure is re-entered
//! (`TrackPopupMenu`, `DestroyWindow`); borrows are kept short and never span such calls.

use std::cell::RefCell;
use std::ffi::c_void;
use std::time::Duration;

use anyhow::Context;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
    UnregisterPowerSettingNotification,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_HOME,
};
use windows::Win32::UI::Shell::NIN_SELECT;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyIcon, DestroyWindow,
    DispatchMessageW, GetMessageW, HICON, KillTimer, MSG, PBT_POWERSETTINGCHANGE, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetTimer, TranslateMessage, WM_APP,
    WM_CONTEXTMENU, WM_DESTROY, WM_ENDSESSION, WM_HOTKEY, WM_POWERBROADCAST, WM_QUERYENDSESSION,
    WM_TIMER, WM_WTSSESSION_CHANGE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{GUID, w};

use crate::events::{AgentEvent, EventSender, PowerEvent, ShutdownWait, TrayCommand};
use crate::power_actions;
use crate::power_state::{self, PowerTracker};
use crate::tray::{self, MenuState};

/// Tray icon callback message.
const WM_APP_TRAY: u32 = WM_APP + 1;
/// Posted by [`WindowHandle::set_menu_state`]; `wParam` = [`MenuState::to_bits`].
const WM_APP_MENU_STATE: u32 = WM_APP + 2;
/// Posted by [`WindowHandle::quit`].
const WM_APP_QUIT: u32 = WM_APP + 3;
/// Ctrl+Alt+Home anywhere: the Guide button for a keyboard (the launcher, or the menu
/// over a running game).
const HOTKEY_GUIDE: i32 = 1;
/// `NIN_KEYSELECT` (`NIN_SELECT | NINF_KEY`): tray icon activated with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
/// Timer that retries `WTSRegisterSessionNotification` (fails early at logon).
const WTS_RETRY_TIMER: usize = 1;
const WTS_RETRY_MS: u32 = 2_000;
const WTS_MAX_RETRIES: u32 = 30;
/// How long shutdown is held up waiting for the dispatcher (TV off).
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
/// `GUID_CONSOLE_DISPLAY_STATE` (defined here to avoid the `Win32_System_SystemServices` feature).
const GUID_CONSOLE_DISPLAY_STATE: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

struct State {
    events: EventSender,
    shutdown: ShutdownWait,
    menu: MenuState,
    icon: HICON,
    taskbar_created: u32,
    power: PowerTracker,
    display_notify: Option<HPOWERNOTIFY>,
    wts_registered: bool,
    wts_retries: u32,
    cleaned_up: bool,
}

impl State {
    fn send(&self, event: AgentEvent) {
        if self.events.send(event).is_err() {
            tracing::warn!("dispatcher is gone; window event dropped");
        }
    }
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Run `f` on the window state, unless it is missing or already borrowed (re-entry).
fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|cell| match cell.try_borrow_mut() {
        Ok(mut state) => state.as_mut().map(f),
        Err(_) => {
            tracing::warn!("window state re-entered; message ignored");
            None
        }
    })
}

/// Thread-safe handle for posting requests to the window thread.
#[derive(Debug, Clone, Copy)]
pub struct WindowHandle(isize);

impl WindowHandle {
    fn hwnd(self) -> HWND {
        HWND(self.0 as *mut c_void)
    }

    fn post(self, msg: u32, wparam: usize) {
        // SAFETY: PostMessageW is thread-safe; a stale handle just fails.
        if let Err(e) = unsafe { PostMessageW(Some(self.hwnd()), msg, WPARAM(wparam), LPARAM(0)) } {
            tracing::warn!("posting to agent window: {e}");
        }
    }

    /// Update the tray menu check marks.
    pub fn set_menu_state(self, state: MenuState) {
        self.post(WM_APP_MENU_STATE, state.to_bits());
    }

    /// Remove the tray icon, destroy the window and end [`AgentWindow::run`].
    pub fn quit(self) {
        self.post(WM_APP_QUIT, 0);
    }
}

/// The hidden window. Create and run it on the main thread.
pub struct AgentWindow {
    hwnd: HWND,
}

impl AgentWindow {
    /// Create the window, tray icon and notifications.
    pub fn create(
        events: EventSender,
        shutdown: ShutdownWait,
        menu: MenuState,
    ) -> anyhow::Result<Self> {
        // SAFETY: standard window creation on the current thread.
        unsafe {
            let instance = GetModuleHandleW(None).context("GetModuleHandleW")?;
            let class = w!("sofa-agent-window");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return Err(windows::core::Error::from_thread()).context("RegisterClassW");
            }
            STATE.with(|cell| {
                *cell.borrow_mut() = Some(State {
                    events,
                    shutdown,
                    menu,
                    icon: tray::load_icon(),
                    taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
                    power: PowerTracker::default(),
                    display_notify: None,
                    wts_registered: false,
                    wts_retries: 0,
                    cleaned_up: false,
                })
            });
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class,
                w!("sofa-agent"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .context("CreateWindowExW")?;

            // No state borrow across these calls: they may deliver messages synchronously.
            let icon = with_state(|s| s.icon).unwrap_or_default();
            if !tray::add(hwnd, icon, WM_APP_TRAY) {
                tracing::warn!("tray icon not added yet (taskbar not running?)");
            }
            match RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            ) {
                Ok(handle) => {
                    with_state(|s| s.display_notify = Some(handle));
                }
                Err(e) => tracing::warn!("display notifications unavailable: {e}"),
            }
            register_session_notification(hwnd);
            if let Err(e) = RegisterHotKey(
                Some(hwnd),
                HOTKEY_GUIDE,
                MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                u32::from(VK_HOME.0),
            ) {
                // Another app has it: the tray icon still opens sofa.
                tracing::warn!("Ctrl+Alt+Home not available: {e}");
            }
            Ok(Self { hwnd })
        }
    }

    /// Handle for other threads.
    pub fn handle(&self) -> WindowHandle {
        WindowHandle(self.hwnd.0 as isize)
    }

    /// Pump messages until the window is destroyed ([`WindowHandle::quit`]).
    pub fn run(self) -> anyhow::Result<()> {
        let mut msg = MSG::default();
        // SAFETY: standard message loop on the thread that created the window.
        unsafe {
            loop {
                let result = GetMessageW(&mut msg, None, 0, 0).0;
                if result == 0 {
                    break;
                }
                if result == -1 {
                    return Err(windows::core::Error::from_thread()).context("GetMessageW");
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        STATE.with(|cell| cell.borrow_mut().take());
        Ok(())
    }
}

/// Register for lock/unlock; on failure retry on a timer (WTS may not be ready at logon).
fn register_session_notification(hwnd: HWND) {
    // SAFETY: hwnd is our window.
    let result = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) };
    let retry = with_state(|s| match &result {
        Ok(()) => {
            s.wts_registered = true;
            false
        }
        Err(e) => {
            s.wts_retries += 1;
            let retry = s.wts_retries <= WTS_MAX_RETRIES;
            tracing::warn!(
                attempt = s.wts_retries,
                "session notifications unavailable: {e}"
            );
            retry
        }
    })
    .unwrap_or(false);
    // SAFETY: timer on our own window.
    unsafe {
        if retry {
            SetTimer(Some(hwnd), WTS_RETRY_TIMER, WTS_RETRY_MS, None);
        } else {
            let _ = KillTimer(Some(hwnd), WTS_RETRY_TIMER);
        }
    }
}

/// Undo everything `create` registered. Safe to call twice.
fn cleanup(hwnd: HWND) {
    let Some(Some((notify, wts, icon))) = with_state(|s| {
        if s.cleaned_up {
            return None;
        }
        s.cleaned_up = true;
        Some((s.display_notify.take(), s.wts_registered, s.icon))
    }) else {
        return;
    };
    tray::remove(hwnd);
    // SAFETY: handles were created by this window and are released once.
    unsafe {
        if let Some(notify) = notify {
            let _ = UnregisterPowerSettingNotification(notify);
        }
        if wts {
            let _ = WTSUnRegisterSessionNotification(hwnd);
        }
        let _ = KillTimer(Some(hwnd), WTS_RETRY_TIMER);
        if !icon.is_invalid() {
            let _ = DestroyIcon(icon);
        }
    }
}

/// `WM_ENDSESSION`: on a confirmed shutdown/restart send [`PowerEvent::ShuttingDown`] and
/// wait briefly for the ack (TV off). Logoff, Restart Manager and cancelled ends do nothing
/// (see [`power_state::end_session`]).
fn end_session(ending: bool, flags: u32) {
    let agent_restart = power_actions::agent_restart_pending();
    let Some(event) = power_state::end_session(ending, flags, agent_restart) else {
        if ending {
            tracing::info!(flags, "session ending (logoff or app close); TV left alone");
        } else {
            tracing::info!("session end cancelled");
            power_actions::clear_agent_restart();
        }
        return;
    };
    with_state(|s| {
        tracing::info!(?event, "session ending");
        s.shutdown.clear();
        s.send(AgentEvent::Power(event));
        // Blocks this thread only; recv_timeout does not pump messages, so no re-entry.
        if !s.shutdown.wait(SHUTDOWN_GRACE) {
            tracing::warn!("dispatcher did not ack shutdown in time");
        }
    });
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_APP_TRAY => {
            let event = (lparam.0 as u32) & 0xFFFF;
            match event {
                NIN_SELECT | NIN_KEYSELECT => {
                    with_state(|s| s.send(AgentEvent::Tray(TrayCommand::OpenShell)));
                }
                WM_CONTEXTMENU => {
                    if let Some(menu) = with_state(|s| s.menu)
                        && let Some(cmd) = tray::show_menu(hwnd, menu)
                    {
                        with_state(|s| s.send(AgentEvent::Tray(cmd)));
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_MENU_STATE => {
            with_state(|s| s.menu = MenuState::from_bits(wparam.0));
            LRESULT(0)
        }
        WM_APP_QUIT => {
            cleanup(hwnd);
            // SAFETY: our window; WM_DESTROY re-enters wndproc with no borrow held.
            if let Err(e) = unsafe { DestroyWindow(hwnd) } {
                tracing::error!("DestroyWindow: {e}");
                // SAFETY: plain Win32 call.
                unsafe { PostQuitMessage(0) };
            }
            LRESULT(0)
        }
        WM_HOTKEY if wparam.0 == HOTKEY_GUIDE as usize => {
            with_state(|s| s.send(AgentEvent::Input(sofa_input::InputEvent::Guide)));
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: our window; failing only means it was never registered.
            let _ = unsafe { UnregisterHotKey(Some(hwnd), HOTKEY_GUIDE) };
            cleanup(hwnd);
            // SAFETY: plain Win32 call.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            let pbt = wparam.0 as u32;
            with_state(|s| {
                let event = if pbt == PBT_POWERSETTINGCHANGE {
                    // SAFETY: for PBT_POWERSETTINGCHANGE, lParam points at a
                    // POWERBROADCAST_SETTING valid for the duration of the message.
                    unsafe { display_value(lparam) }.and_then(|v| s.power.display_state(v))
                } else {
                    s.power.broadcast(pbt)
                };
                if let Some(event) = event {
                    let suspending = event == PowerEvent::Suspending;
                    if suspending {
                        s.shutdown.clear();
                    }
                    s.send(AgentEvent::Power(event));
                    // Like shutdown: give the dispatcher a moment to switch the TV off before
                    // the PC sleeps (Windows allows ~2 s here). recv_timeout does not pump
                    // messages, so no re-entry.
                    if suspending && !s.shutdown.wait(SHUTDOWN_GRACE) {
                        tracing::warn!("dispatcher did not ack suspend in time");
                    }
                }
            });
            LRESULT(1)
        }
        WM_WTSSESSION_CHANGE => {
            if let Some(event) = PowerTracker::session_change(wparam.0 as u32) {
                with_state(|s| s.send(AgentEvent::Power(event)));
            }
            LRESULT(0)
        }
        WM_QUERYENDSESSION => {
            // Only a question: another app may still veto it. Act on WM_ENDSESSION.
            tracing::debug!(flags = lparam.0 as u32, "session end queried");
            LRESULT(1)
        }
        WM_ENDSESSION => {
            end_session(wparam.0 != 0, lparam.0 as u32);
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == WTS_RETRY_TIMER => {
            register_session_notification(hwnd);
            LRESULT(0)
        }
        _ => {
            let taskbar_created = STATE.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|s| s.as_ref().map(|s| s.taskbar_created))
            });
            if taskbar_created.is_some_and(|m| m != 0 && m == msg) {
                // Explorer restarted: the icon is gone, add it again.
                if let Some(icon) = with_state(|s| s.icon)
                    && !tray::add(hwnd, icon, WM_APP_TRAY)
                {
                    tracing::warn!("re-adding tray icon failed");
                }
                return LRESULT(0);
            }
            // SAFETY: default handling for everything else.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
    }
}

/// Console display state (0 off, 1 on, 2 dimmed) from a power-setting broadcast.
///
/// SAFETY: `lparam` must be the lParam of a `PBT_POWERSETTINGCHANGE` broadcast.
unsafe fn display_value(lparam: LPARAM) -> Option<u32> {
    let setting = lparam.0 as *const POWERBROADCAST_SETTING;
    if setting.is_null() {
        return None;
    }
    // SAFETY: per function contract; Data is a DWORD for this GUID, read unaligned.
    unsafe {
        let setting_ref = &*setting;
        if setting_ref.PowerSetting != GUID_CONSOLE_DISPLAY_STATE
            || (setting_ref.DataLength as usize) < size_of::<u32>()
        {
            return None;
        }
        let data = std::ptr::addr_of!((*setting).Data).cast::<u32>();
        Some(data.read_unaligned())
    }
}
