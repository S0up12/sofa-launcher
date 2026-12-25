//! TV power: maps `settings.tv` to a [`sofa_tv::Tv`] and runs on/off in the background.
//!
//! Off runs on Suspending/ShuttingDown with a short limit (the window holds the PC for at
//! most ~2 s); on runs on Resumed/DisplayOn with a long limit (Wake-on-LAN + boot). Both
//! check the TV's state first, so repeated events are harmless.
//!
//! A sofa-started sleep/shutdown switches the TV off first ([`TvControl::off`], with a
//! longer limit, while the network is surely up); the Suspending/ShuttingDown off that follows
//! then sees it was just done and sends nothing: the TV still reports On for a while after
//! switching off, and a second power key would switch it back on.
//!
//! Off wins over on: an in-flight power-on (which holds the TV for up to [`ON_LIMIT`]) is
//! aborted before the power-off takes the TV, so a quick wake-then-sleep never leaves the
//! TV on with the PC asleep.

use std::future::Future;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use sofa_core::settings::{TvBrand, TvSettings};
use sofa_tv::{LgTv, MacAddr, SamsungTv, Tv, TvError, wol};
use tokio::sync::Mutex;
use tokio::task::AbortHandle;
use windows::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOW, WTSQuerySessionInformationW, WTSSessionInfo,
};
use windows::core::PWSTR;

use crate::events::{AgentEvent, EventSender, ShutdownAck};

/// Off must finish before the window's 2 s grace ends.
pub const OFF_LIMIT: Duration = Duration::from_millis(1600);
/// On includes Wake-on-LAN and waiting for the TV to boot (sofa-tv polls up to ~20 s).
pub const ON_LIMIT: Duration = Duration::from_secs(30);
/// Off before a sofa-started sleep/shutdown: nothing holds the PC yet.
pub const OFF_BEFORE_POWER_LIMIT: Duration = Duration::from_secs(5);
/// No second off this soon after one (the TV reports On for ~16 s after switching off).
const RECENT_OFF: Duration = Duration::from_secs(60);

/// An agent starting this soon after sign-in is part of a boot or sign-in, not a restart
/// (update, manual start). The Run key started it 38 s after boot on the test PC.
const JUST_SIGNED_IN: Duration = Duration::from_secs(5 * 60);

/// Whether this session's user signed in moments ago. Windows' automatic sign-in after a
/// restart makes the logon service hand a boot over to the agent, which then gets no resume
/// event. Logon time, not uptime: Fast Startup does not reset the uptime.
pub fn just_signed_in() -> bool {
    let mut buf = PWSTR::null();
    let mut len = 0;
    // SAFETY: on success the buffer holds a WTSINFOW, freed below.
    unsafe {
        if WTSQuerySessionInformationW(
            None,
            WTS_CURRENT_SESSION,
            WTSSessionInfo,
            &mut buf,
            &mut len,
        )
        .is_err()
        {
            return false;
        }
        let info = std::ptr::read_unaligned(buf.0.cast::<WTSINFOW>());
        WTSFreeMemory(buf.0.cast());
        recent(info.LogonTime, info.CurrentTime)
    }
}

/// Both as Windows file times (100 ns); a logon time of 0 (unknown) is not recent.
fn recent(logon: i64, now: i64) -> bool {
    let limit = (JUST_SIGNED_IN.as_nanos() / 100) as i64;
    logon > 0 && (0..limit).contains(&(now - logon))
}

/// How often the session for the next off is checked and, if needed, reopened.
const WARM_EVERY: Duration = Duration::from_secs(10);

/// Cheap to clone; all clones drive the same TV (one command at a time).
#[derive(Clone)]
pub struct TvControl {
    tv: Arc<Mutex<Tv>>,
    ip: Ipv4Addr,
    /// The running power-on task, if any (aborted by [`Self::power_off`]).
    on_task: Arc<std::sync::Mutex<Option<AbortHandle>>>,
    /// The running keep-warm step, if any (aborted by [`Self::off`]: it holds the TV).
    warm_step: Arc<std::sync::Mutex<Option<AbortHandle>>>,
    /// When an off last switched the TV off; cleared by [`Self::power_on`].
    off_at: Arc<std::sync::Mutex<Option<Instant>>>,
}

impl TvControl {
    /// Build from settings. Fails on an unparsable IP or MAC.
    pub fn from_settings(s: &TvSettings) -> anyhow::Result<Self> {
        let ip: Ipv4Addr = s.ip.parse().with_context(|| format!("TV ip {:?}", s.ip))?;
        let mac: MacAddr = s
            .mac
            .parse()
            .with_context(|| format!("TV mac {:?}", s.mac))?;
        let tv = match s.brand {
            TvBrand::SamsungTizen => {
                Tv::Samsung(SamsungTv::new(ip, mac).with_token(s.token.clone()))
            }
            TvBrand::LgWebos => Tv::Lg(LgTv::new(ip, mac)),
        };
        Ok(Self::new(tv, ip))
    }

    fn new(tv: Tv, ip: Ipv4Addr) -> Self {
        Self {
            tv: Arc::new(Mutex::new(tv)),
            ip,
            on_task: Arc::default(),
            warm_step: Arc::default(),
            off_at: Arc::default(),
        }
    }

    /// Keep a session to the TV open while it is on, so an off at sleep only has to send
    /// the key. Ends when every clone of this control is gone, or when the TV refuses.
    pub fn keep_warm(&self, events: EventSender) {
        let tv = Arc::downgrade(&self.tv);
        let step_handle = Arc::clone(&self.warm_step);
        let on_task = Arc::clone(&self.on_task);
        let off_at = Arc::clone(&self.off_at);
        tokio::spawn(async move {
            // One unanswered try can be a TV that is still booting; three are a prompt
            // nobody accepts.
            let mut unanswered = 0;
            loop {
                tokio::time::sleep(WARM_EVERY).await;
                let Some(tv) = tv.upgrade() else { break };
                if lock(&on_task).as_ref().is_some_and(|t| !t.is_finished())
                    || lock(&off_at).is_some_and(|at| at.elapsed() < RECENT_OFF)
                {
                    continue;
                }
                let events = events.clone();
                let step = tokio::spawn(async move {
                    let mut tv = tv.lock().await;
                    let before = tv.token().map(str::to_owned);
                    let result = tv.keep_warm().await;
                    let token = tv.token().map(str::to_owned);
                    if token != before {
                        send_token(&events, token);
                    }
                    result
                });
                *lock(&step_handle) = Some(step.abort_handle());
                match step.await {
                    Ok(Ok(true)) => unanswered = 0,
                    Ok(Err(e)) => {
                        // Asking again would put the Allow prompt on the TV every time.
                        unanswered += u32::from(matches!(e, TvError::Timeout(_)));
                        let refused = matches!(e, TvError::Unauthorized | TvError::Rejected { .. });
                        if refused || unanswered >= 3 {
                            tracing::warn!("TV refused a session, not asking again: {e}");
                            break;
                        }
                        tracing::debug!("TV keep-warm: {e}");
                    }
                    _ => {}
                }
            }
        });
    }

    /// Switch the TV off in the background. `ack` (if any) is released when done or after
    /// [`OFF_LIMIT`], so a sleeping/shutting-down PC is never held longer.
    pub fn power_off(&self, events: EventSender, ack: Option<ShutdownAck>) {
        let off = self.off(events, OFF_LIMIT);
        tokio::spawn(async move {
            off.await;
            if let Some(ack) = ack {
                ack.ack();
            }
        });
    }

    /// Switch the TV off, done when it is or after `limit`. Aborts a running power-on right
    /// away so the off does not queue behind it.
    pub fn off(&self, events: EventSender, limit: Duration) -> impl Future<Output = ()> + use<> {
        if let Some(on) = self.lock_on_task().take()
            && !on.is_finished()
        {
            tracing::info!("aborting TV power-on in progress");
            on.abort();
        }
        if let Some(step) = lock(&self.warm_step).take() {
            step.abort();
        }
        let tv = Arc::clone(&self.tv);
        let off_at = Arc::clone(&self.off_at);
        async move {
            let work = async {
                let mut tv = tv.lock().await;
                if lock(&off_at).is_some_and(|at| at.elapsed() < RECENT_OFF) {
                    return None;
                }
                let result = tv.power_off().await;
                if matches!(result, Ok(true)) {
                    *lock(&off_at) = Some(Instant::now());
                }
                Some((result, tv.token().map(str::to_owned)))
            };
            match tokio::time::timeout(limit, work).await {
                Ok(Some((result, token))) => {
                    report("off", result);
                    send_token(&events, token);
                }
                Ok(None) => tracing::info!("TV off: already switched off moments ago"),
                Err(_) => tracing::warn!("TV off did not finish within {limit:?}"),
            }
        }
    }

    /// Switch the TV on in the background (Wake-on-LAN if needed). Does nothing while an
    /// earlier power-on is still running (resume and display-on usually come together).
    pub fn power_on(&self, events: EventSender) {
        *lock(&self.off_at) = None;
        let mut on_task = self.lock_on_task();
        if on_task.as_ref().is_some_and(|t| !t.is_finished()) {
            tracing::debug!("TV power-on already in progress");
            return;
        }
        let tv = Arc::clone(&self.tv);
        let ip = self.ip;
        let task = tokio::spawn(async move {
            let work = async {
                // Adapters may have changed since start-up (resume, DHCP): look now.
                let targets = tokio::task::spawn_blocking(move || wol::targets_for(ip))
                    .await
                    .unwrap_or_else(|_| vec![wol::guess_broadcast(ip), Ipv4Addr::BROADCAST]);
                let mut tv = tv.lock().await;
                // This follows a wake: a session from before the sleep is dead.
                tv.drop_warm();
                let result = tv.power_on(&targets).await;
                (result, tv.token().map(str::to_owned))
            };
            match tokio::time::timeout(ON_LIMIT, work).await {
                Ok((result, token)) => {
                    report("on", result);
                    send_token(&events, token);
                }
                Err(_) => tracing::warn!("TV on did not finish within {ON_LIMIT:?}"),
            }
        });
        *on_task = Some(task.abort_handle());
    }

    fn lock_on_task(&self) -> std::sync::MutexGuard<'_, Option<AbortHandle>> {
        lock(&self.on_task)
    }
}

/// Never held across an await; a poisoned lock still holds a usable value.
fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn report(what: &str, result: sofa_tv::Result<bool>) {
    match result {
        Ok(true) => tracing::info!("TV {what}: done"),
        Ok(false) => tracing::info!("TV {what}: already {what}"),
        Err(e) => tracing::warn!("TV {what} failed: {e}"),
    }
}

/// Hand a (possibly new) pairing token to the dispatcher, which persists it if it changed.
fn send_token(events: &EventSender, token: Option<String>) {
    if let Some(token) = token {
        let _ = events.send(AgentEvent::TvToken(sofa_core::ipc::Secret(token)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events;
    use sofa_tv::samsung::SamsungPorts;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::net::TcpListener;

    fn settings(ip: &str, mac: &str) -> TvSettings {
        TvSettings {
            brand: TvBrand::SamsungTizen,
            ip: ip.into(),
            mac: mac.into(),
            token: None,
            off_on_sleep: true,
            on_on_wake: true,
        }
    }

    #[test]
    fn only_a_fresh_sign_in_is_recent() {
        let second = 10_000_000;
        let logon = 1_000 * second;
        assert!(recent(logon, logon + 40 * second));
        assert!(!recent(logon, logon + 600 * second));
        assert!(!recent(logon, logon - second));
        assert!(!recent(0, 40 * second));
    }

    #[test]
    fn builds_from_valid_settings() {
        let tv = TvControl::from_settings(&settings("192.168.1.50", "AA:BB:CC:DD:EE:FF")).unwrap();
        assert_eq!(tv.ip, Ipv4Addr::new(192, 168, 1, 50));
    }

    #[test]
    fn rejects_bad_ip_or_mac() {
        assert!(TvControl::from_settings(&settings("tv.local", "AA:BB:CC:DD:EE:FF")).is_err());
        assert!(TvControl::from_settings(&settings("192.168.1.50", "nope")).is_err());
    }

    /// A REST port that accepts and never answers, counting connections: each
    /// `power_state` query is one connection that hangs until the info timeout.
    async fn silent_rest() -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&count);
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((sock, _)) = listener.accept().await {
                seen.fetch_add(1, Ordering::SeqCst);
                held.push(sock);
            }
        });
        (port, count)
    }

    #[tokio::test]
    async fn power_off_aborts_power_on_in_flight() {
        let (rest, connections) = silent_rest().await;
        let mut samsung = SamsungTv::new(Ipv4Addr::LOCALHOST, "AA:BB:CC:DD:EE:FF".parse().unwrap());
        samsung.ports = SamsungPorts {
            rest,
            ws: rest,
            wss: rest,
        };
        // power_on's first state query hangs for this long while holding the TV.
        samsung.timeouts.info = Duration::from_secs(30);
        let control = TvControl::new(Tv::Samsung(samsung), Ipv4Addr::LOCALHOST);
        let (tx, _rx) = events::channel();

        control.power_on(tx.clone());
        tokio::time::timeout(Duration::from_secs(5), async {
            while connections.load(Ordering::SeqCst) < 1 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("power_on never queried the TV");
        // A second power_on while the first runs is a no-op.
        control.power_on(tx.clone());

        let (ack, wait) = events::shutdown_channel();
        control.power_off(tx, Some(ack));
        // power_off got the TV (its own state query) instead of waiting behind power_on.
        tokio::time::timeout(Duration::from_secs(1), async {
            while connections.load(Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("power_off queued behind power_on");
        assert_eq!(connections.load(Ordering::SeqCst), 2);
        // ...and still acks within the limit.
        let acked = tokio::task::spawn_blocking(move || wait.wait(OFF_LIMIT * 2))
            .await
            .unwrap();
        assert!(acked);
    }

    /// The off right after a sofa-started one sends nothing (the TV would switch back on);
    /// a power-on clears that.
    #[tokio::test]
    async fn no_second_off_right_after_one() {
        let (rest, connections) = silent_rest().await;
        let mut samsung = SamsungTv::new(Ipv4Addr::LOCALHOST, "AA:BB:CC:DD:EE:FF".parse().unwrap());
        samsung.ports = SamsungPorts {
            rest,
            ws: rest,
            wss: rest,
        };
        samsung.timeouts.info = Duration::from_millis(100);
        let control = TvControl::new(Tv::Samsung(samsung), Ipv4Addr::LOCALHOST);
        let (tx, _rx) = events::channel();

        *lock(&control.off_at) = Some(Instant::now());
        control.off(tx.clone(), OFF_LIMIT).await;
        assert_eq!(connections.load(Ordering::SeqCst), 0);

        control.power_on(tx.clone());
        control.lock_on_task().take().unwrap().abort();
        control.off(tx, OFF_LIMIT).await;
        assert!(connections.load(Ordering::SeqCst) >= 1);
    }
}
