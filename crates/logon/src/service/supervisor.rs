//! Pure decision logic: should the pinpad or keyboard helper run, and in which session?
//!
//! Inputs are session events (fast, preferred for lock/unlock while WTS lags) and a periodic
//! query of the console session (catches what events miss: service start, logoff creating a
//! new session, a crashed helper, a lost Unlock). A failed query is "unknown": it never
//! starts a helper and never looks like the logon screen.

/// Session event relevant to the pad (from `SERVICE_CONTROL_SESSIONCHANGE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEvent {
    Lock(u32),
    Unlock(u32),
    Logon(u32),
    Logoff(u32),
    ConsoleConnect(u32),
    Other,
}

/// User and lock state of one session, as reported by WTS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionInfo {
    /// A user is signed in to the session (`WTSINFOEX` user name non-empty).
    pub user_signed_in: bool,
    /// `WTSINFOEX.SessionFlags`: `Some(true)` locked, `Some(false)` unlocked, `None` unknown.
    pub locked: Option<bool>,
}

/// What a query of the active console session found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Console {
    /// `WTSGetActiveConsoleSessionId`, `None` while no session is attached (transition).
    pub session: Option<u32>,
    /// `None` if the WTS query failed: state unknown (never treated as "logon screen").
    pub info: Option<SessionInfo>,
}

/// What the supervisor wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    /// A helper in this session.
    Helper(u32),
    /// No helper.
    NoHelper,
    /// State unknown (WTS query failed): keep whatever runs now, never start one.
    Unknown,
}

/// Consecutive ticks of definite WTS disagreement after which the event hint is dropped.
pub const DISAGREE_TICKS: u32 = 2;

/// Tracks the last lock state reported by events for one session.
///
/// The event hint wins over the WTS lock flag (which can lag behind the event), but only
/// until WTS reports a definite, contrary flag on [`DISAGREE_TICKS`] consecutive ticks: then
/// the hint is dropped and WTS is trusted, so a lost Unlock event cannot leave the helper
/// running on an unlocked session forever (and a lost Lock cannot hide it forever).
#[derive(Debug, Clone, Copy, Default)]
pub struct Supervisor {
    hint: Option<(u32, bool)>,
    disagree: u32,
}

impl Supervisor {
    /// Record an event.
    pub fn on_event(&mut self, event: SessionEvent) {
        match event {
            SessionEvent::Lock(s) => self.hint = Some((s, true)),
            SessionEvent::Unlock(s) | SessionEvent::Logon(s) => self.hint = Some((s, false)),
            SessionEvent::Logoff(s) if self.hint.is_some_and(|(h, _)| h == s) => self.hint = None,
            _ => return,
        }
        self.disagree = 0;
    }

    /// Periodic (timer) check of the hint against WTS. Returns `true` when the hint was dropped.
    pub fn on_tick(&mut self, console: Console) -> bool {
        let definite = match (self.hint, console) {
            (
                Some((s, hint)),
                Console {
                    session: Some(cs),
                    info:
                        Some(SessionInfo {
                            user_signed_in: true,
                            locked: Some(wts),
                        }),
                },
            ) if s == cs => Some(hint != wts),
            _ => None,
        };
        if definite != Some(true) {
            self.disagree = 0;
            return false;
        }
        self.disagree += 1;
        if self.disagree < DISAGREE_TICKS {
            return false;
        }
        self.hint = None;
        self.disagree = 0;
        true
    }

    /// Whether the keyboard helper should run: while a user is signed in and not locked, so
    /// exactly when the PIN pad should not.
    pub fn desired_keyboard(&self, console: Console) -> Want {
        match (self.desired(console), console) {
            (
                Want::NoHelper,
                Console {
                    session: Some(session),
                    info: Some(_),
                },
            ) => Want::Helper(session),
            (Want::Unknown, _) => Want::Unknown,
            _ => Want::NoHelper,
        }
    }

    /// Whether a helper should run, and in which session.
    pub fn desired(&self, console: Console) -> Want {
        let Some(session) = console.session else {
            return Want::NoHelper;
        };
        let hint = match self.hint {
            Some((s, locked)) if s == session => Some(locked),
            _ => None,
        };
        let Some(info) = console.info else {
            // Unknown state: an Unlock/Logon hint still allows stopping (always safe).
            return if hint == Some(false) {
                Want::NoHelper
            } else {
                Want::Unknown
            };
        };
        if !info.user_signed_in {
            // Logon screen (boot, after sign-out, "switch user").
            return Want::Helper(session);
        }
        if hint.unwrap_or(info.locked.unwrap_or(false)) {
            Want::Helper(session)
        } else {
            Want::NoHelper
        }
    }
}

/// What the service should do with its helper process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    Keep,
    Kill,
    Spawn(u32),
    /// Kill the current helper, then spawn in this session.
    Respawn(u32),
}

/// Compare the running helper (`Some((session, alive))`) with what is wanted.
pub fn plan(current: Option<(u32, bool)>, want: Want) -> Plan {
    match (current, want) {
        (_, Want::Unknown) | (None, Want::NoHelper) => Plan::Keep,
        (None, Want::Helper(s)) => Plan::Spawn(s),
        (Some(_), Want::NoHelper) => Plan::Kill,
        (Some((cur, alive)), Want::Helper(s)) if cur == s && alive => Plan::Keep,
        (Some(_), Want::Helper(s)) => Plan::Respawn(s),
    }
}

/// Exponential backoff for a helper that keeps dying on its own (e.g. SDL init failure).
#[derive(Debug, Clone, Copy, Default)]
pub struct Backoff {
    crashes: u32,
    not_before_ms: u64,
}

impl Backoff {
    const BASE_MS: u64 = 2_000;
    const MAX_MS: u64 = 300_000;

    /// May a helper be spawned now?
    pub fn ready(&self, now_ms: u64) -> bool {
        now_ms >= self.not_before_ms
    }

    /// The helper was found dead without us killing it.
    pub fn crashed(&mut self, now_ms: u64) {
        self.crashes = self.crashes.saturating_add(1);
        let delay = Self::BASE_MS
            .saturating_mul(1 << self.crashes.min(16))
            .min(Self::MAX_MS);
        self.not_before_ms = now_ms + delay;
    }

    /// The helper was alive when we stopped it on purpose: forget earlier crashes.
    pub fn healthy(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console(session: u32, user: bool, locked: Option<bool>) -> Console {
        Console {
            session: Some(session),
            info: Some(SessionInfo {
                user_signed_in: user,
                locked,
            }),
        }
    }

    fn unknown(session: u32) -> Console {
        Console {
            session: Some(session),
            info: None,
        }
    }

    #[test]
    fn the_keyboard_runs_on_the_unlocked_desktop_only() {
        let console = |user_signed_in, locked| Console {
            session: Some(1),
            info: Some(SessionInfo {
                user_signed_in,
                locked,
            }),
        };
        let mut s = Supervisor::default();
        assert_eq!(
            s.desired_keyboard(console(true, Some(false))),
            Want::Helper(1)
        );
        assert_eq!(
            s.desired_keyboard(console(true, Some(true))),
            Want::NoHelper
        );
        // The logon screen: nobody's desktop.
        assert_eq!(s.desired_keyboard(console(false, None)), Want::NoHelper);
        // Locking stops it at once, before Windows' own flag follows.
        s.on_event(SessionEvent::Lock(1));
        assert_eq!(
            s.desired_keyboard(console(true, Some(false))),
            Want::NoHelper
        );
        let nobody = Console {
            session: None,
            info: None,
        };
        assert_eq!(s.desired_keyboard(nobody), Want::NoHelper);
        let unknown = Console {
            session: Some(2),
            info: None,
        };
        assert_eq!(s.desired_keyboard(unknown), Want::Unknown);
    }

    #[test]
    fn logon_screen_wants_helper() {
        let s = Supervisor::default();
        assert_eq!(s.desired(console(1, false, None)), Want::Helper(1));
        assert_eq!(
            s.desired(Console {
                session: None,
                info: None
            }),
            Want::NoHelper
        );
    }

    #[test]
    fn failed_query_is_unknown_not_logon_screen() {
        let mut s = Supervisor::default();
        assert_eq!(s.desired(unknown(1)), Want::Unknown);
        // Unknown never spawns, and keeps a running helper.
        assert_eq!(plan(None, Want::Unknown), Plan::Keep);
        assert_eq!(plan(Some((1, true)), Want::Unknown), Plan::Keep);
        s.on_event(SessionEvent::Lock(1));
        assert_eq!(s.desired(unknown(1)), Want::Unknown);
        // An Unlock hint still lets the service stop the helper.
        s.on_event(SessionEvent::Unlock(1));
        assert_eq!(s.desired(unknown(1)), Want::NoHelper);
    }

    #[test]
    fn query_flags_used_without_events() {
        let s = Supervisor::default();
        assert_eq!(s.desired(console(1, true, Some(true))), Want::Helper(1));
        assert_eq!(s.desired(console(1, true, Some(false))), Want::NoHelper);
        assert_eq!(s.desired(console(1, true, None)), Want::NoHelper);
    }

    #[test]
    fn events_override_stale_flags() {
        let mut s = Supervisor::default();
        s.on_event(SessionEvent::Lock(2));
        assert_eq!(s.desired(console(2, true, Some(false))), Want::Helper(2));
        s.on_event(SessionEvent::Unlock(2));
        assert_eq!(s.desired(console(2, true, Some(true))), Want::NoHelper);
        // Hint for another session is ignored.
        assert_eq!(s.desired(console(3, true, Some(true))), Want::Helper(3));
        s.on_event(SessionEvent::Logoff(2));
        assert_eq!(s.desired(console(2, true, Some(true))), Want::Helper(2));
    }

    #[test]
    fn wts_wins_after_two_disagreeing_ticks() {
        let mut s = Supervisor::default();
        s.on_event(SessionEvent::Lock(2));
        let unlocked = console(2, true, Some(false));
        // First disagreeing tick: the hint still wins (WTS may lag).
        assert!(!s.on_tick(unlocked));
        assert_eq!(s.desired(unlocked), Want::Helper(2));
        // Second consecutive one: trust WTS (lost Unlock event).
        assert!(s.on_tick(unlocked));
        assert_eq!(s.desired(unlocked), Want::NoHelper);
    }

    #[test]
    fn disagreement_must_be_consecutive_and_definite() {
        let mut s = Supervisor::default();
        s.on_event(SessionEvent::Unlock(2));
        let locked = console(2, true, Some(true));
        assert!(!s.on_tick(locked));
        assert!(!s.on_tick(console(2, true, Some(false)))); // agrees: reset
        assert!(!s.on_tick(locked));
        assert!(!s.on_tick(unknown(2))); // query failed: reset
        assert!(!s.on_tick(locked));
        assert!(!s.on_tick(console(2, true, None))); // flag unknown: reset
        assert!(!s.on_tick(locked));
        s.on_event(SessionEvent::Unlock(2)); // fresh event: reset
        assert!(!s.on_tick(locked));
        assert_eq!(s.desired(locked), Want::NoHelper);
        assert!(s.on_tick(locked));
        assert_eq!(s.desired(locked), Want::Helper(2));
    }

    #[test]
    fn logon_event_stops_helper() {
        let mut s = Supervisor::default();
        s.on_event(SessionEvent::Logon(1));
        assert_eq!(s.desired(console(1, true, None)), Want::NoHelper);
    }

    #[test]
    fn plans() {
        assert_eq!(plan(None, Want::NoHelper), Plan::Keep);
        assert_eq!(plan(None, Want::Helper(1)), Plan::Spawn(1));
        assert_eq!(plan(Some((1, true)), Want::NoHelper), Plan::Kill);
        assert_eq!(plan(Some((1, true)), Want::Helper(1)), Plan::Keep);
        assert_eq!(plan(Some((1, false)), Want::Helper(1)), Plan::Respawn(1));
        assert_eq!(plan(Some((1, true)), Want::Helper(2)), Plan::Respawn(2));
    }

    #[test]
    fn backoff_grows_and_resets() {
        let mut b = Backoff::default();
        assert!(b.ready(0));
        b.crashed(0);
        assert!(!b.ready(3_999));
        assert!(b.ready(4_000));
        b.crashed(4_000);
        assert!(!b.ready(11_999));
        for _ in 0..30 {
            b.crashed(0);
        }
        assert!(b.ready(Backoff::MAX_MS));
        b.healthy();
        assert!(b.ready(0));
    }
}
