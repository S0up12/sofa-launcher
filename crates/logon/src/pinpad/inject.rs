//! Keystroke output: real `SendInput` on the secure desktop, or stdout in preview mode.
//!
//! Desktop binding: the helper is *created* on `winsta0\winlogon` by the service, so its UI
//! thread is already bound to that desktop. It deliberately does NOT follow the input desktop
//! with `OpenInputDesktop` + `SetThreadDesktop` (as VNC servers do): that would let a late
//! keystroke land on the user's `Default` desktop after unlock. `SendInput` only reaches the
//! input desktop anyway, and the thread owns a window, so `SetThreadDesktop` would fail on it.
//!
//! Right before EVERY key tap (not once per burst: the curtain dismiss is followed by a 300 ms
//! pause) [`secure_target`] checks that
//! - the input desktop is `Winlogon`, and
//! - WTS reports this process's own session as locked or without a signed-in user.
//!
//! The second check matters because `Winlogon` is also the UAC consent desktop of an unlocked
//! session, where an Enter would approve an elevation. On any failure (or an unknown state)
//! the rest of the burst is dropped.
//!
//! Logging: nothing per keystroke (that would leak PIN length and timing). At most one
//! summary line per pad show, without counts.

use anyhow::{Context, Result};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, DESKTOP_JOURNALPLAYBACK,
    DESKTOP_READOBJECTS, DESKTOP_WRITEOBJECTS, GetUserObjectInformationW, HDESK, OpenInputDesktop,
    SetThreadDesktop, UOI_NAME,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    MAP_VIRTUAL_KEY_TYPE, MapVirtualKeyW, SendInput, VIRTUAL_KEY,
};

use super::keys::{Action, Output, Planner};
use crate::service::session::{is_secure_screen, own_session, query_session};
use crate::win::{from_wide, now_ms};

/// Where pad actions go.
pub trait Sink {
    /// Deliver one action (and forget it).
    fn deliver(&mut self, action: Action);
    /// The pad was just shown.
    fn shown(&mut self) {}
    /// The pad was just hidden.
    fn hidden(&mut self) {}
}

/// Preview: prints what would be typed, never the digit value.
pub struct Preview;

impl Sink for Preview {
    fn deliver(&mut self, action: Action) {
        println!(
            "{}",
            match action {
                Action::Digit(_) => "digit pressed",
                Action::Backspace => "backspace",
                Action::Submit => "submit",
            }
        );
    }
}

/// Outcome of one keystroke burst.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Burst {
    /// Taps actually handed to `SendInput` (tests only; never logged).
    pub taps: usize,
    /// Why the rest of the burst was dropped, if it was.
    pub dropped: Option<String>,
    /// `SendInput` rejected at least one tap.
    pub send_failed: bool,
}

/// Run planned steps. `check` runs right before every tap; on failure the remaining steps
/// are dropped.
pub fn run_steps(
    steps: &[Output],
    mut check: impl FnMut() -> std::result::Result<(), String>,
    mut tap: impl FnMut(u16) -> bool,
    mut sleep: impl FnMut(u32),
) -> Burst {
    let mut out = Burst::default();
    for step in steps {
        match *step {
            Output::Tap(vk) => {
                if let Err(why) = check() {
                    out.dropped = Some(why);
                    break;
                }
                if tap(vk) {
                    out.taps += 1;
                } else {
                    out.send_failed = true;
                }
            }
            Output::Delay(ms) => sleep(ms),
        }
    }
    out
}

/// What happened while the pad was shown (no counts, no timing).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    active: bool,
    submitted: bool,
    dropped: Option<String>,
    send_failed: bool,
}

impl Summary {
    /// Fold one burst in.
    pub fn record(&mut self, action: Action, burst: &Burst) {
        self.active = true;
        if action == Action::Submit && burst.dropped.is_none() && !burst.send_failed {
            self.submitted = true;
        }
        if self.dropped.is_none() {
            self.dropped.clone_from(&burst.dropped);
        }
        self.send_failed |= burst.send_failed;
    }

    /// The single summary line for this show (if anything was typed), and reset.
    pub fn take_line(&mut self) -> Option<String> {
        let s = std::mem::take(self);
        s.active.then(|| {
            format!(
                "pad summary: submit sent={}, keystrokes dropped={}, SendInput errors={}",
                yes_no(s.submitted),
                s.dropped
                    .map_or_else(|| "no".to_string(), |why| format!("yes ({why})")),
                yes_no(s.send_failed)
            )
        })
    }
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

/// The one diagnostic line per pad show about the first keystroke (no digits, no counts):
/// whether it went out, or why it was dropped / rejected.
pub fn first_burst_line(burst: &Burst) -> String {
    match (&burst.dropped, burst.send_failed) {
        (Some(why), _) => format!("pad: keystrokes blocked ({why})"),
        (None, true) => format!(
            "pad: SendInput rejected a keystroke (error {})",
            std::io::Error::last_os_error()
        ),
        (None, false) => "pad: keystrokes are being sent".to_string(),
    }
}

/// Real keystrokes into LogonUI.
pub struct Injector {
    planner: Planner,
    session: Option<u32>,
    summary: Summary,
    /// The first-keystroke line was already written for this show.
    reported: bool,
}

impl Injector {
    pub fn new() -> Self {
        Self {
            planner: Planner::default(),
            session: own_session(),
            summary: Summary::default(),
            reported: false,
        }
    }

    fn sleep(ms: u32) {
        std::thread::sleep(std::time::Duration::from_millis(ms.into()));
    }
}

impl Sink for Injector {
    fn deliver(&mut self, action: Action) {
        let steps = self.planner.plan(action, now_ms());
        let session = self.session;
        let burst = run_steps(&steps, || secure_target(session), tap, Self::sleep);
        if burst.dropped.is_some() {
            // The curtain dismiss may not have gone out: send it again next time.
            self.planner.rearm();
        }
        if !self.reported {
            self.reported = true;
            crate::logln!("{}", first_burst_line(&burst));
        }
        self.summary.record(action, &burst);
    }

    fn shown(&mut self) {
        self.planner.rearm();
        self.summary = Summary::default();
        self.reported = false;
        // After Win+L the lock-screen curtain (LockApp) is shown on the user's *Default*
        // desktop; Windows only switches to `Winlogon` (where this pad lives) once the curtain
        // is lifted. So the pad is invisible until then: lift it right away.
        let session = self.session;
        let burst = run_steps(
            &self.planner.curtain(),
            || secure_target(session),
            tap,
            Self::sleep,
        );
        let outcome = match (&burst.dropped, burst.send_failed) {
            (None, false) => "sent".to_string(),
            (None, true) => "rejected by SendInput".to_string(),
            (Some(_), _) => match lift_curtain_on_default(session) {
                Ok(()) => "sent to the lock-screen curtain".to_string(),
                Err(why) => {
                    self.planner.rearm();
                    format!("not sent ({why})")
                }
            },
        };
        if burst.send_failed {
            self.planner.rearm();
        }
        crate::logln!("curtain dismiss {outcome}");
    }

    fn hidden(&mut self) {
        if let Some(line) = self.summary.take_line() {
            crate::logln!("{line}");
        }
    }
}

/// May a key be sent right now? See the module docs.
fn secure_target(session: Option<u32>) -> std::result::Result<(), String> {
    match input_desktop_name() {
        Ok(name) if name.eq_ignore_ascii_case("winlogon") => {}
        Ok(_) => return Err("input desktop is not Winlogon".into()),
        Err(e) => return Err(format!("input desktop unknown: {e:#}")),
    }
    let info = session.and_then(query_session);
    if !is_secure_screen(info) {
        return Err("WTS does not report the session as locked or signed out".into());
    }
    Ok(())
}

/// Whether a curtain-lifting key may go to the `Default` desktop: only while WTS reports
/// this session as locked (never on an unlocked desktop, never when the state is unknown).
pub fn may_lift_curtain(input_desktop: &str, locked: Option<bool>) -> bool {
    input_desktop.eq_ignore_ascii_case("default") && locked == Some(true)
}

/// Lift the lock-screen curtain: from a short-lived thread bound to the input desktop
/// (`Default`, where LockApp shows the curtain), tap Ctrl once. The pad's own UI thread owns
/// windows on `Winlogon` and cannot switch desktops, hence the extra thread. Only Ctrl is ever
/// sent here, and only while the session is locked.
fn lift_curtain_on_default(session: Option<u32>) -> std::result::Result<(), String> {
    let locked = session.and_then(query_session).and_then(|i| i.locked);
    let name = input_desktop_name().map_err(|e| format!("input desktop unknown: {e:#}"))?;
    if !may_lift_curtain(&name, locked) {
        return Err(format!("input desktop {name}, session locked={locked:?}"));
    }
    std::thread::Builder::new()
        .name("curtain".into())
        .spawn(|| -> std::result::Result<(), String> {
            let access = DESKTOP_ACCESS_FLAGS(
                DESKTOP_READOBJECTS.0 | DESKTOP_WRITEOBJECTS.0 | DESKTOP_JOURNALPLAYBACK.0,
            );
            // SAFETY: opens the current input desktop; the handle stays with this thread,
            // which exits right after the tap (the OS releases the binding).
            let desk = unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, access) }
                .map_err(|e| format!("OpenInputDesktop: {e}"))?;
            // Re-check: the desktop may have switched since the caller looked.
            if !desktop_name(desk).is_ok_and(|n| n.eq_ignore_ascii_case("default")) {
                // SAFETY: our handle, not bound to any thread.
                unsafe {
                    let _ = CloseDesktop(desk);
                }
                return Err("input desktop changed".into());
            }
            // SAFETY: this fresh thread owns no windows or hooks, so it may switch desktops.
            unsafe { SetThreadDesktop(desk) }.map_err(|e| format!("SetThreadDesktop: {e}"))?;
            if tap(super::keys::vk::CONTROL) {
                Ok(())
            } else {
                Err(format!(
                    "SendInput failed ({})",
                    std::io::Error::last_os_error()
                ))
            }
        })
        .map_err(|e| format!("thread: {e}"))?
        .join()
        .map_err(|_| "curtain thread panicked".to_string())?
}

/// Name of the current input desktop (`Winlogon` on the lock/logon screen).
pub fn input_desktop_name() -> Result<String> {
    // SAFETY: read-only open; the handle is closed below.
    let desk = unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) }
        .context("OpenInputDesktop")?;
    let name = desktop_name(desk);
    // SAFETY: handle from OpenInputDesktop.
    unsafe {
        let _ = CloseDesktop(desk);
    }
    name
}

fn desktop_name(desk: HDESK) -> Result<String> {
    let mut buf = [0u16; 64];
    // SAFETY: buffer and its byte size are passed.
    unsafe {
        GetUserObjectInformationW(
            windows::Win32::Foundation::HANDLE(desk.0),
            UOI_NAME,
            Some(buf.as_mut_ptr().cast()),
            (buf.len() * 2) as u32,
            None,
        )
    }
    .context("GetUserObjectInformationW(UOI_NAME)")?;
    Ok(from_wide(&buf))
}

fn key(vk: u16, up: bool) -> INPUT {
    // SAFETY: MapVirtualKeyW has no preconditions (MAPVK_VK_TO_VSC = 0).
    let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAP_VIRTUAL_KEY_TYPE(0)) } as u16;
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Press and release one key. Returns `false` if `SendInput` did not take both events.
fn tap(vk: u16) -> bool {
    let inputs = [key(vk, false), key(vk, true)];
    // SAFETY: valid INPUT array with correct element size.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    sent == inputs.len() as u32
}

#[cfg(test)]
mod tests {
    use super::super::keys::{CURTAIN_DELAY_MS, vk};
    use super::*;

    const BURST: [Output; 3] = [
        Output::Tap(vk::CONTROL),
        Output::Delay(CURTAIN_DELAY_MS),
        Output::Tap(0x31),
    ];

    #[test]
    fn checks_before_every_tap() {
        let mut checks = 0;
        let mut tapped = Vec::new();
        let b = run_steps(
            &BURST,
            || {
                checks += 1;
                Ok(())
            },
            |vk| {
                tapped.push(vk);
                true
            },
            |_| {},
        );
        assert_eq!(checks, 2);
        assert_eq!(tapped, vec![vk::CONTROL, 0x31]);
        assert_eq!(b.taps, 2);
        assert_eq!(b.dropped, None);
    }

    #[test]
    fn unlock_during_curtain_delay_drops_the_digit() {
        // The desktop/WTS state changes during the 300 ms pause after the curtain tap.
        let mut tapped = Vec::new();
        let secure = std::cell::Cell::new(true);
        let b = run_steps(
            &BURST,
            || {
                if secure.get() {
                    Ok(())
                } else {
                    Err("unlocked".into())
                }
            },
            |vk| {
                tapped.push(vk);
                true
            },
            |_| secure.set(false),
        );
        assert_eq!(tapped, vec![vk::CONTROL]);
        assert_eq!(b.dropped.as_deref(), Some("unlocked"));
    }

    #[test]
    fn send_failure_is_recorded() {
        let b = run_steps(&BURST, || Ok(()), |_| false, |_| {});
        assert!(b.send_failed);
        assert_eq!(b.taps, 0);
    }

    #[test]
    fn summary_has_no_counts_and_one_line_per_show() {
        let mut s = Summary::default();
        assert_eq!(s.take_line(), None, "nothing typed, nothing logged");
        let ok = Burst {
            taps: 1,
            ..Default::default()
        };
        for _ in 0..6 {
            s.record(Action::Digit(4), &ok);
        }
        s.record(
            Action::Digit(1),
            &Burst {
                dropped: Some("input desktop is not Winlogon".into()),
                ..Default::default()
            },
        );
        s.record(Action::Submit, &ok);
        let line = s.take_line().unwrap();
        assert_eq!(
            line,
            "pad summary: submit sent=yes, keystrokes dropped=yes (input desktop is not \
             Winlogon), SendInput errors=no"
        );
        assert!(!line.chars().any(|c| c.is_ascii_digit()));
        assert_eq!(s.take_line(), None, "reset after taking");
    }
}

#[cfg(test)]
mod diagnostics_tests {
    use super::*;

    #[test]
    fn curtain_lift_only_on_locked_default_desktop() {
        assert!(may_lift_curtain("Default", Some(true)));
        assert!(
            !may_lift_curtain("Default", Some(false)),
            "unlocked desktop"
        );
        assert!(!may_lift_curtain("Default", None), "unknown state");
        assert!(
            !may_lift_curtain("Winlogon", Some(true)),
            "handled by the normal path"
        );
    }

    #[test]
    fn first_burst_line_never_contains_digits() {
        let ok = first_burst_line(&Burst {
            taps: 3,
            ..Burst::default()
        });
        assert_eq!(ok, "pad: keystrokes are being sent");
        let blocked = first_burst_line(&Burst {
            taps: 0,
            dropped: Some("input desktop is not Winlogon".into()),
            send_failed: false,
        });
        assert!(blocked.starts_with("pad: keystrokes blocked ("));
        assert!(!ok.chars().any(|c| c.is_ascii_digit()));
    }
}
