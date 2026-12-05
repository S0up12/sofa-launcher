//! Turns raw power/session window messages into [`PowerEvent`]s, with de-duplication.
//! Pure logic, so it is unit-tested without a window.

use windows::Win32::UI::WindowsAndMessaging::{
    ENDSESSION_CLOSEAPP, ENDSESSION_LOGOFF, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND,
    PBT_APMSUSPEND, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use crate::events::PowerEvent;

/// `GUID_CONSOLE_DISPLAY_STATE` data values.
const DISPLAY_OFF: u32 = 0;
const DISPLAY_ON: u32 = 1;
const DISPLAY_DIMMED: u32 = 2;

/// Where the PC is in a suspend/resume cycle.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Phase {
    #[default]
    Awake,
    Suspended,
    /// Woken without a user (wake timer, maintenance, WOL): `PBT_APMRESUMEAUTOMATIC` only.
    WokeUnattended,
}

/// Remembers enough state to report each transition once.
#[derive(Debug, Default)]
pub struct PowerTracker {
    phase: Phase,
    /// `None` until the first display notification (sent right at registration).
    display_on: Option<bool>,
}

impl PowerTracker {
    /// Handle a `WM_POWERBROADCAST` `wParam` (`PBT_*`).
    ///
    /// Windows always sends `PBT_APMRESUMEAUTOMATIC` on wake, and additionally
    /// `PBT_APMRESUMESUSPEND` only when a user is there (input, or a user-initiated wake).
    /// So the automatic one only reports [`PowerEvent::ResumedUnattended`] (no TV), and
    /// [`PowerEvent::Resumed`] comes from `PBT_APMRESUMESUSPEND`, once per suspend.
    pub fn broadcast(&mut self, pbt: u32) -> Option<PowerEvent> {
        match (pbt, self.phase) {
            (PBT_APMSUSPEND, Phase::Awake | Phase::WokeUnattended) => {
                self.phase = Phase::Suspended;
                Some(PowerEvent::Suspending)
            }
            (PBT_APMRESUMEAUTOMATIC, Phase::Suspended) => {
                self.phase = Phase::WokeUnattended;
                Some(PowerEvent::ResumedUnattended)
            }
            (PBT_APMRESUMESUSPEND, Phase::Suspended | Phase::WokeUnattended) => {
                self.phase = Phase::Awake;
                Some(PowerEvent::Resumed)
            }
            _ => None,
        }
    }

    /// Handle a `GUID_CONSOLE_DISPLAY_STATE` value (0 off, 1 on, 2 dimmed).
    /// The initial notification only records the state; dimmed counts as on.
    pub fn display_state(&mut self, value: u32) -> Option<PowerEvent> {
        let on = match value {
            DISPLAY_OFF => false,
            DISPLAY_ON | DISPLAY_DIMMED => true,
            _ => return None,
        };
        let previous = self.display_on.replace(on);
        match previous {
            Some(was) if was != on => Some(if on {
                PowerEvent::DisplayOn
            } else {
                PowerEvent::DisplayOff
            }),
            _ => None,
        }
    }

    /// Handle a `WM_WTSSESSION_CHANGE` `wParam` (`WTS_*`).
    pub fn session_change(code: u32) -> Option<PowerEvent> {
        match code {
            WTS_SESSION_LOCK => Some(PowerEvent::Locked),
            WTS_SESSION_UNLOCK => Some(PowerEvent::Unlocked),
            _ => None,
        }
    }
}

/// What a `WM_ENDSESSION` means for the TV.
///
/// `WM_QUERYENDSESSION` is never acted on: the end can still be vetoed by another app.
/// Only a confirmed end (`ending`, i.e. `wParam` = TRUE) of a real shutdown/restart
/// reports [`PowerEvent::ShuttingDown`]. Logoff (`ENDSESSION_LOGOFF`) and Restart Manager
/// closing this app for an update (`ENDSESSION_CLOSEAPP`) leave the TV alone.
/// `agent_restart` marks a restart this agent started itself (it comes straight back).
pub fn end_session(ending: bool, flags: u32, agent_restart: bool) -> Option<PowerEvent> {
    if !ending || flags & (ENDSESSION_LOGOFF | ENDSESSION_CLOSEAPP) != 0 {
        return None;
    }
    Some(PowerEvent::ShuttingDown {
        restart: agent_restart,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::ENDSESSION_CRITICAL;

    #[test]
    fn user_resume_after_automatic() {
        let mut t = PowerTracker::default();
        assert_eq!(t.broadcast(PBT_APMRESUMEAUTOMATIC), None);
        assert_eq!(t.broadcast(PBT_APMRESUMESUSPEND), None);
        assert_eq!(t.broadcast(PBT_APMSUSPEND), Some(PowerEvent::Suspending));
        assert_eq!(t.broadcast(PBT_APMSUSPEND), None);
        assert_eq!(
            t.broadcast(PBT_APMRESUMEAUTOMATIC),
            Some(PowerEvent::ResumedUnattended)
        );
        assert_eq!(t.broadcast(PBT_APMRESUMEAUTOMATIC), None);
        assert_eq!(t.broadcast(PBT_APMRESUMESUSPEND), Some(PowerEvent::Resumed));
        assert_eq!(t.broadcast(PBT_APMRESUMESUSPEND), None);
        assert_eq!(t.broadcast(PBT_APMRESUMEAUTOMATIC), None);
    }

    #[test]
    fn user_resume_may_come_first() {
        let mut t = PowerTracker::default();
        assert_eq!(t.broadcast(PBT_APMSUSPEND), Some(PowerEvent::Suspending));
        assert_eq!(t.broadcast(PBT_APMRESUMESUSPEND), Some(PowerEvent::Resumed));
        assert_eq!(t.broadcast(PBT_APMRESUMEAUTOMATIC), None);
    }

    #[test]
    fn unattended_wake_then_sleep_again() {
        // Wake timer / maintenance / WOL at 3 AM: no user-present resume, back to sleep.
        let mut t = PowerTracker::default();
        assert_eq!(t.broadcast(PBT_APMSUSPEND), Some(PowerEvent::Suspending));
        assert_eq!(
            t.broadcast(PBT_APMRESUMEAUTOMATIC),
            Some(PowerEvent::ResumedUnattended)
        );
        assert_eq!(t.broadcast(PBT_APMSUSPEND), Some(PowerEvent::Suspending));
        // A user turns up during an unattended wake.
        assert_eq!(
            t.broadcast(PBT_APMRESUMEAUTOMATIC),
            Some(PowerEvent::ResumedUnattended)
        );
        assert_eq!(t.broadcast(PBT_APMRESUMESUSPEND), Some(PowerEvent::Resumed));
    }

    #[test]
    fn display_transitions_only() {
        let mut t = PowerTracker::default();
        assert_eq!(t.display_state(DISPLAY_ON), None); // initial
        assert_eq!(t.display_state(DISPLAY_DIMMED), None);
        assert_eq!(t.display_state(DISPLAY_OFF), Some(PowerEvent::DisplayOff));
        assert_eq!(t.display_state(DISPLAY_OFF), None);
        assert_eq!(t.display_state(DISPLAY_DIMMED), Some(PowerEvent::DisplayOn));
        assert_eq!(t.display_state(7), None);
    }

    #[test]
    fn session_lock_unlock() {
        assert_eq!(
            PowerTracker::session_change(WTS_SESSION_LOCK),
            Some(PowerEvent::Locked)
        );
        assert_eq!(
            PowerTracker::session_change(WTS_SESSION_UNLOCK),
            Some(PowerEvent::Unlocked)
        );
        assert_eq!(PowerTracker::session_change(1), None);
    }

    #[test]
    fn end_session_only_for_confirmed_shutdown_or_restart() {
        let shutdown = Some(PowerEvent::ShuttingDown { restart: false });
        assert_eq!(end_session(true, 0, false), shutdown);
        assert_eq!(end_session(true, ENDSESSION_CRITICAL, false), shutdown);
        assert_eq!(
            end_session(true, 0, true),
            Some(PowerEvent::ShuttingDown { restart: true })
        );
        // Vetoed / cancelled.
        assert_eq!(end_session(false, 0, false), None);
        // Logoff and Restart Manager (app update) keep the TV on.
        assert_eq!(end_session(true, ENDSESSION_LOGOFF, false), None);
        assert_eq!(end_session(true, ENDSESSION_CLOSEAPP, false), None);
        assert_eq!(
            end_session(true, ENDSESSION_CLOSEAPP | ENDSESSION_CRITICAL, false),
            None
        );
    }
}
