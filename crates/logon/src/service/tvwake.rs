//! Switch the TV on at the logon screen (the agent only runs after logon, so after a cold
//! boot or a resume to the logon screen nobody else would). Never switches the TV off.
//!
//! Triggers are service start and `PBT_APMRESUMESUSPEND` (resume with a user present;
//! `PBT_APMRESUMEAUTOMATIC` alone is an unattended wake and is ignored), plus a lock right
//! after service start ([`StartLock`]: Automatic Restart Sign-On). Each arms a pending
//! request that the service loop resolves against the console state ([`decide`]):
//! - logon screen (no user signed in) -> switch on;
//! - lock screen and no `sofa-agent.exe` in that session -> switch on;
//! - lock screen with the agent running, or an unlocked desktop -> drop: the agent handles
//!   it, and two processes racing on Samsung's toggle-only `KEY_POWER` could switch the TV
//!   back off;
//! - state unknown -> wait (up to [`PENDING_LIMIT_MS`]).
//!
//! A user logon cancels a running power-on (the child's job is terminated): the agent starts
//! and takes over.
//!
//! The service process never talks to the TV (CLAUDE.md hard rule 2). A worker thread reads
//! and validates the admin-only `tv.json` (local data), then starts the sandboxed
//! `sofa-logon tv-on` child ([`super::tvspawn`]: privilege-less SYSTEM token at Low
//! integrity, one-process job) and hands it brand/ip/mac/token over a stdin pipe. The worker
//! terminates the child after [`tv_wire::CHILD_KILL_AFTER`] or on cancel, and copies its
//! one-line result, sanitised, into service.log. Neither the SCM handler nor the service loop
//! ever waits for the TV.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Instant;

use super::supervisor::Console;
use super::tvspawn;
use crate::{logln, tv_config, tv_wire};

/// Process name of the user-session agent.
pub const AGENT_EXE: &str = "sofa-agent.exe";
/// How long an armed trigger waits for a known console state.
pub const PENDING_LIMIT_MS: u64 = 60_000;
/// How long after a dropped service-start trigger a Lock still counts as part of the boot.
pub const START_LOCK_MS: u64 = 30_000;
/// How often the worker checks the child for exit, cancel and timeout.
const POLL_MS: u32 = 100;

/// What to do with an armed trigger, given the console state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Fire,
    Drop,
    Wait,
}

/// Pure decision. `agent_running(session)` is only asked on the lock screen; `None`
/// (enumeration failed) counts as "agent may run" and drops, to avoid a double toggle.
pub fn decide(console: Console, agent_running: impl FnOnce(u32) -> Option<bool>) -> Decision {
    let (Some(session), Some(info)) = (console.session, console.info) else {
        return Decision::Wait;
    };
    if !info.user_signed_in {
        return Decision::Fire;
    }
    match info.locked {
        None => Decision::Wait,
        Some(false) => Decision::Drop,
        Some(true) => match agent_running(session) {
            Some(false) => Decision::Fire,
            Some(true) | None => Decision::Drop,
        },
    }
}

/// Result of polling an armed trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Fire(&'static str),
    Dropped(&'static str),
    Expired(&'static str),
}

/// At most one pending request (a newer trigger replaces the older one).
#[derive(Debug, Default)]
pub struct Trigger {
    pending: Option<(u64, &'static str)>,
}

impl Trigger {
    pub fn arm(&mut self, now_ms: u64, why: &'static str) {
        self.pending = Some((now_ms + PENDING_LIMIT_MS, why));
    }

    pub fn disarm(&mut self) {
        self.pending = None;
    }

    /// Resolve the pending request, if any. `None` while nothing is pending or still waiting.
    pub fn poll(
        &mut self,
        now_ms: u64,
        console: Console,
        agent_running: impl FnOnce(u32) -> Option<bool>,
    ) -> Option<Outcome> {
        let (deadline, why) = self.pending?;
        let outcome = match decide(console, agent_running) {
            Decision::Fire => Outcome::Fire(why),
            Decision::Drop => Outcome::Dropped(why),
            Decision::Wait if now_ms >= deadline => Outcome::Expired(why),
            Decision::Wait => return None,
        };
        self.pending = None;
        Some(outcome)
    }
}

/// Automatic Restart Sign-On: after a restart Windows signs the user in and locks within
/// ~2 s, so the service-start trigger finds an unlocked desktop and drops. The first Lock
/// shortly after that arms the trigger again, once (then [`decide`] as always: an agent
/// already on the lock screen still owns the TV).
#[derive(Debug, Default)]
pub struct StartLock {
    until: Option<u64>,
}

impl StartLock {
    /// The service-start trigger was dropped at `now_ms`.
    pub fn start_dropped(&mut self, now_ms: u64) {
        self.until = Some(now_ms + START_LOCK_MS);
    }

    /// A Lock at `now_ms`: `true` once, inside the window.
    pub fn on_lock(&mut self, now_ms: u64) -> bool {
        self.until.take().is_some_and(|until| now_ms <= until)
    }
}

/// Handle to the TV worker thread.
pub struct TvWaker {
    tx: mpsc::Sender<&'static str>,
    cancel: Arc<AtomicU64>,
}

impl TvWaker {
    /// Start the worker thread; `exe` is this binary (started again as `tv-on`).
    pub fn start(exe: PathBuf) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicU64::new(0));
        let generation = Arc::clone(&cancel);
        std::thread::Builder::new()
            .name("tv-on".into())
            .spawn(move || worker(&exe, &rx, &generation))?;
        Ok(Self { tx, cancel })
    }

    /// Queue a power-on (requests that pile up while one runs are merged).
    pub fn power_on(&self, why: &'static str) {
        let _ = self.tx.send(why);
    }

    /// Abort a running power-on by terminating its child (no effect on later ones).
    pub fn cancel(&self) {
        self.cancel.fetch_add(1, Ordering::SeqCst);
    }
}

fn worker(exe: &std::path::Path, rx: &mpsc::Receiver<&'static str>, cancel: &AtomicU64) {
    // Ends when the service drops the TvWaker.
    while let Ok(why) = rx.recv() {
        while rx.try_recv().is_ok() {}
        let generation = cancel.load(Ordering::SeqCst);
        power_on_once(exe, why, || cancel.load(Ordering::SeqCst) != generation);
    }
}

/// How a child run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Exited(u32),
    Cancelled,
    TimedOut,
}

/// Service log text for `end`.
fn summary(end: End) -> String {
    match end {
        End::Exited(code) => format!("{} (exit {code})", tv_wire::describe_exit(code)),
        End::Cancelled => "cancelled (a user signed in; the agent takes over)".to_owned(),
        End::TimedOut => format!(
            "child killed after {:?} (no result)",
            tv_wire::CHILD_KILL_AFTER
        ),
    }
}

fn power_on_once(exe: &std::path::Path, why: &str, cancelled: impl Fn() -> bool) {
    let cfg = match tv_config::load() {
        Ok(Some(cfg)) => cfg,
        Ok(None) => {
            logln!("TV on ({why}): no tv.json, nothing to do");
            return;
        }
        Err(e) => {
            logln!("TV on ({why}): tv.json rejected: {e:#}");
            return;
        }
    };
    if !cfg.on_on_wake {
        logln!("TV on ({why}): disabled in tv.json (on_on_wake = false)");
        return;
    }
    let request = match tv_wire::encode(&cfg, std::process::id()) {
        Ok(r) => r,
        Err(e) => {
            logln!("TV on ({why}): {e:#}");
            return;
        }
    };
    logln!("TV on ({why}): switching on (sandboxed tv-on child)");
    let child = match tvspawn::spawn(exe, &request) {
        Ok(c) => c,
        Err(e) => {
            logln!("TV on ({why}): child not started: {e:#}");
            return;
        }
    };
    let started = Instant::now();
    let end = loop {
        if let Some(code) = child.wait(POLL_MS) {
            break End::Exited(code);
        }
        if cancelled() {
            child.kill();
            break End::Cancelled;
        }
        if started.elapsed() >= tv_wire::CHILD_KILL_AFTER {
            child.kill();
            break End::TimedOut;
        }
    };
    logln!("TV on ({why}): {}", summary(end));
    for line in tv_wire::sanitise_output(&child.output(), cfg.token.as_deref()) {
        logln!("TV on ({why}): child: {line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_right_after_a_dropped_start_rearms_once() {
        let mut s = StartLock::default();
        assert!(!s.on_lock(1_000), "start not dropped");
        s.start_dropped(1_000);
        assert!(s.on_lock(3_000));
        assert!(!s.on_lock(4_000), "only once");
        s.start_dropped(1_000);
        assert!(!s.on_lock(1_000 + START_LOCK_MS + 1), "too late");
    }
    use crate::service::supervisor::SessionInfo;

    fn console(session: Option<u32>, info: Option<(bool, Option<bool>)>) -> Console {
        Console {
            session,
            info: info.map(|(user_signed_in, locked)| SessionInfo {
                user_signed_in,
                locked,
            }),
        }
    }

    fn never(_: u32) -> Option<bool> {
        panic!("agent check must not run here")
    }

    #[test]
    fn summaries() {
        assert_eq!(summary(End::Exited(0)), "done (exit 0)");
        assert!(summary(End::Cancelled).contains("cancelled"));
        assert!(summary(End::TimedOut).contains("30s"));
        assert!(summary(End::Exited(tv_wire::exit::KILLED)).contains("killed"));
    }

    #[test]
    fn decisions() {
        use Decision::*;
        assert_eq!(decide(console(Some(1), Some((false, None))), never), Fire);
        assert_eq!(
            decide(console(Some(1), Some((false, Some(false)))), never),
            Fire
        );
        assert_eq!(
            decide(console(Some(1), Some((true, Some(false)))), never),
            Drop
        );
        assert_eq!(decide(console(Some(1), Some((true, None))), never), Wait);
        assert_eq!(decide(console(None, None), never), Wait);
        assert_eq!(decide(console(Some(1), None), never), Wait);
        let locked = console(Some(3), Some((true, Some(true))));
        assert_eq!(
            decide(locked, |s| Some(s == 3)),
            Drop,
            "agent runs in session 3"
        );
        assert_eq!(decide(locked, |_| Some(false)), Fire, "no agent");
        assert_eq!(
            decide(locked, |_| None),
            Drop,
            "unknown: avoid double toggle"
        );
    }

    #[test]
    fn trigger_fires_once_and_expires() {
        let logon = console(Some(1), Some((false, None)));
        let unknown = console(Some(1), None);
        let mut t = Trigger::default();
        assert_eq!(t.poll(0, logon, never), None, "nothing armed");

        t.arm(1_000, "service start");
        assert_eq!(t.poll(2_000, unknown, never), None, "waiting");
        assert_eq!(
            t.poll(3_000, logon, never),
            Some(Outcome::Fire("service start"))
        );
        assert_eq!(t.poll(4_000, logon, never), None, "fired only once");

        t.arm(10_000, "resume");
        assert_eq!(t.poll(10_000 + PENDING_LIMIT_MS - 1, unknown, never), None);
        assert_eq!(
            t.poll(10_000 + PENDING_LIMIT_MS, unknown, never),
            Some(Outcome::Expired("resume"))
        );

        t.arm(0, "resume");
        let desktop = console(Some(1), Some((true, Some(false))));
        assert_eq!(t.poll(0, desktop, never), Some(Outcome::Dropped("resume")));

        t.arm(0, "resume");
        t.disarm();
        assert_eq!(t.poll(0, logon, never), None);
    }
}
