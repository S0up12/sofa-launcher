//! `sofa-logon service`: the SCM entry point.
//!
//! Accepts STOP, SHUTDOWN, SESSIONCHANGE and POWEREVENT. Every event (and a 5 s wall-clock
//! tick) re-runs [`reconcile`]: query the console session, decide via [`supervisor`], then
//! start, keep or kill the two helpers (PIN pad while locked, keyboard while not). The tick catches missed transitions, a crashed
//! helper (respawned at most once per tick) and the service starting while the logon screen
//! is already up.
//!
//! Optional TV-on ([`tvwake`]): service start and a user-present resume arm a trigger that
//! the same loop resolves; a worker thread runs the TV work in a sandboxed `tv-on` child
//! ([`tvspawn`]); the service process itself never parses network data.

pub mod launch;
pub mod sandbox;
pub mod session;
pub mod supervisor;
pub mod tvspawn;
pub mod tvwake;

use std::ffi::OsString;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use windows_service::service::{
    PowerEventParam, ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState,
    ServiceStatus, ServiceType, SessionChangeReason,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::{define_windows_service, service_dispatcher};

use crate::logln;
use crate::win::now_ms;
use launch::{Helper, Kind};
use supervisor::{Backoff, Console, Plan, SessionEvent, Supervisor, Want};
use tvwake::{Outcome, StartLock, Trigger, TvWaker};

/// Service name in the SCM.
pub const SERVICE_NAME: &str = "sofa-logon";
const TICK: Duration = Duration::from_secs(5);

enum Msg {
    Session(SessionEvent),
    /// `PBT_APMRESUMESUSPEND`: resumed because of user input.
    Resumed,
    Stop,
}

define_windows_service!(ffi_service_main, service_main);

/// Hand the thread to the service dispatcher (only works when started by the SCM).
pub fn run() -> Result<()> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main).context(
        "not started by the Service Control Manager (use `sofa-logon install`, then start the service)",
    )
}

fn service_main(_args: Vec<OsString>) {
    crate::log::init("service");
    logln!("service starting v{}", env!("CARGO_PKG_VERSION"));
    if let Err(e) = run_service() {
        logln!("service error: {e:#}");
    }
    logln!("service stopped");
}

fn map_event(reason: SessionChangeReason, session: u32) -> SessionEvent {
    match reason {
        SessionChangeReason::SessionLock => SessionEvent::Lock(session),
        SessionChangeReason::SessionUnlock => SessionEvent::Unlock(session),
        SessionChangeReason::SessionLogon => SessionEvent::Logon(session),
        SessionChangeReason::SessionLogoff => SessionEvent::Logoff(session),
        SessionChangeReason::ConsoleConnect => SessionEvent::ConsoleConnect(session),
        _ => SessionEvent::Other,
    }
}

fn status(state: ServiceState, accept: ServiceControlAccept) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: accept,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::from_secs(5),
        process_id: None,
    }
}

fn run_service() -> Result<()> {
    let exe = std::env::current_exe().context("current_exe")?;
    let (tx, rx) = mpsc::channel::<Msg>();
    let handler = move |control| match control {
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        ServiceControl::Stop | ServiceControl::Shutdown => {
            let _ = tx.send(Msg::Stop);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::SessionChange(p) => {
            let _ = tx.send(Msg::Session(map_event(p.reason, p.notification.session_id)));
            ServiceControlHandlerResult::NoError
        }
        // Always NoError for power events (an error to a query would veto a suspend).
        ServiceControl::PowerEvent(p) => {
            if matches!(p, PowerEventParam::ResumeSuspend) {
                let _ = tx.send(Msg::Resumed);
            }
            ServiceControlHandlerResult::NoError
        }
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let status_handle = service_control_handler::register(SERVICE_NAME, handler)?;
    status_handle.set_service_status(status(
        ServiceState::Running,
        ServiceControlAccept::STOP
            | ServiceControlAccept::SHUTDOWN
            | ServiceControlAccept::SESSION_CHANGE
            | ServiceControlAccept::POWER_EVENT,
    ))?;

    let mut supervisor = Supervisor::default();
    let mut pinpad = Slot::new(Kind::PinPad);
    let mut keyboard = Slot::new(Kind::Keyboard);
    let waker = TvWaker::start(exe.clone())
        .inspect_err(|e| logln!("TV worker not started: {e}"))
        .ok();
    let mut tv = Trigger::default();
    let mut start_lock = StartLock::default();
    tv.arm(now_ms(), START);
    let console = session::query_console();
    reconcile(&exe, &supervisor, console, &mut pinpad);
    reconcile(&exe, &supervisor, console, &mut keyboard);
    poll_tv(&mut tv, &mut start_lock, console, waker.as_ref());
    // Wall-clock ticks: a stream of events must not postpone the WTS cross-check.
    let mut next_tick = Instant::now() + TICK;
    loop {
        match rx.recv_timeout(next_tick.saturating_duration_since(Instant::now())) {
            Ok(Msg::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(Msg::Session(ev)) => {
                if ev != SessionEvent::Other {
                    logln!("session event {ev:?}");
                }
                if matches!(ev, SessionEvent::Lock(_)) && start_lock.on_lock(now_ms()) {
                    tv.arm(now_ms(), "lock after service start");
                }
                if matches!(ev, SessionEvent::Logon(_)) {
                    // The user's agent starts now and owns the TV from here on.
                    tv.disarm();
                    if let Some(w) = &waker {
                        w.cancel();
                    }
                }
                supervisor.on_event(ev);
            }
            Ok(Msg::Resumed) => {
                logln!("resumed (user present)");
                tv.arm(now_ms(), "resume");
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let console = session::query_console();
        if Instant::now() >= next_tick {
            next_tick = Instant::now() + TICK;
            if supervisor.on_tick(console) {
                logln!("WTS lock flag contradicts the last session event; trusting WTS");
            }
        }
        reconcile(&exe, &supervisor, console, &mut pinpad);
        reconcile(&exe, &supervisor, console, &mut keyboard);
        poll_tv(&mut tv, &mut start_lock, console, waker.as_ref());
    }

    if let Some(w) = &waker {
        w.cancel();
    }
    status_handle.set_service_status(status(
        ServiceState::StopPending,
        ServiceControlAccept::empty(),
    ))?;
    pinpad.stop("service stop");
    keyboard.stop("service stop");
    status_handle
        .set_service_status(status(ServiceState::Stopped, ServiceControlAccept::empty()))?;
    Ok(())
}

/// Why the trigger armed at service start fired.
const START: &str = "service start";

/// Resolve a pending TV-on trigger against the console state; never blocks.
fn poll_tv(
    tv: &mut Trigger,
    start_lock: &mut StartLock,
    console: Console,
    waker: Option<&TvWaker>,
) {
    let agent = |s| session::process_in_session(s, tvwake::AGENT_EXE);
    match tv.poll(now_ms(), console, agent) {
        None => {}
        Some(Outcome::Fire(why)) => match waker {
            Some(w) => w.power_on(why),
            None => logln!("TV on ({why}): worker not running"),
        },
        Some(Outcome::Dropped(why)) => {
            logln!("TV on ({why}): skipped, desktop or agent active ({console:?})");
            if why == START {
                start_lock.start_dropped(now_ms());
            }
        }
        Some(Outcome::Expired(why)) => logln!("TV on ({why}): console state unknown, skipped"),
    }
}

/// Service-side state of one helper: the process (if any) and its crash backoff.
struct Slot {
    kind: Kind,
    helper: Option<Helper>,
    backoff: Backoff,
    /// Last reconcile found the console state unknown (log transitions only).
    unknown: bool,
}

impl Slot {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            helper: None,
            backoff: Backoff::default(),
            unknown: false,
        }
    }

    fn stop(&mut self, why: &str) {
        if let Some(h) = self.helper.take() {
            if h.alive() {
                self.backoff.healthy();
            }
            h.kill();
            logln!("{:?} stopped ({why})", self.kind);
        }
    }
}

/// Bring the helper in line with what the supervisor wants.
fn reconcile(exe: &Path, supervisor: &Supervisor, console: Console, slot: &mut Slot) {
    let now = now_ms();
    if slot.helper.as_ref().is_some_and(|h| !h.alive()) {
        slot.helper = None;
        slot.backoff.crashed(now);
        logln!("{:?} exited on its own; backing off", slot.kind);
    }
    let want = match slot.kind {
        Kind::PinPad => supervisor.desired(console),
        Kind::Keyboard => supervisor.desired_keyboard(console),
    };
    let unknown = want == Want::Unknown;
    if unknown != slot.unknown {
        slot.unknown = unknown;
        if unknown {
            logln!("console session state unknown (WTS query failed); keeping current plan");
        }
    }
    let current = slot.helper.as_ref().map(|h| (h.session, h.alive()));
    match supervisor::plan(current, want) {
        Plan::Keep => {}
        Plan::Kill => slot.stop(&format!("{console:?}")),
        Plan::Spawn(s) | Plan::Respawn(s) => {
            slot.stop(&format!("moving to session {s}"));
            if slot.backoff.ready(now) {
                slot.helper = launch::spawn(exe, s, slot.kind)
                    .inspect_err(|e| logln!("{:?} start failed in session {s}: {e:#}", slot.kind))
                    .ok();
                if slot.helper.is_none() {
                    slot.backoff.crashed(now);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_session_reasons() {
        assert_eq!(
            map_event(SessionChangeReason::SessionLock, 3),
            SessionEvent::Lock(3)
        );
        assert_eq!(
            map_event(SessionChangeReason::SessionUnlock, 3),
            SessionEvent::Unlock(3)
        );
        assert_eq!(
            map_event(SessionChangeReason::RemoteConnect, 3),
            SessionEvent::Other
        );
    }
}
