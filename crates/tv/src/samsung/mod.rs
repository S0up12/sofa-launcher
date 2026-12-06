//! Samsung Tizen TVs (2016+): REST info on 8001, remote keys over websocket
//! (8002 `wss` with token, 8001 `ws` fallback), power on via Wake-on-LAN.
//!
//! Power model, because `KEY_POWER` only *toggles*:
//! * 2018+: `/api/v2/` keeps answering in standby and reports
//!   `device.PowerState`, so On and Standby are distinct and Standby can be
//!   turned on with `KEY_POWER` without Wake-on-LAN.
//! * 2016–2017 (K/M series, e.g. the 2017 "MU"/"Q" M generation): no
//!   `PowerState`; in standby the TV usually does not answer at all, so
//!   "answers" = On and "silent" = off. Turning on needs Wake-on-LAN, which
//!   needs *Power On with Mobile* enabled and works reliably only wired.
//! * [`SamsungTv::power_off`] sends `KEY_POWER` only when the state is On, and
//!   [`SamsungTv::power_on`] only when the state is Standby (or after WOL when
//!   the TV is stuck in standby), never blindly.

mod channel;
pub mod info;
pub mod protocol;

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

use tokio::time::Instant;

use crate::PowerState;
use crate::error::{Result, TvError};
use crate::http::{self, GetOutcome};
use crate::mac::MacAddr;
use crate::wol;
use channel::{Channel, OpenError};
pub use info::DeviceInfo;

/// Default app name shown in the TV's device list and Allow prompt.
pub const DEFAULT_APP_NAME: &str = "sofa";

/// The power key (toggles on/off).
pub const KEY_POWER: &str = "KEY_POWER";

/// TCP ports used to reach the TV. Only tests change these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SamsungPorts {
    /// REST info (`/api/v2/`), plain HTTP.
    pub rest: u16,
    /// Plain websocket.
    pub ws: u16,
    /// TLS websocket.
    pub wss: u16,
}

impl Default for SamsungPorts {
    fn default() -> Self {
        SamsungPorts {
            rest: protocol::WS_PORT,
            ws: protocol::WS_PORT,
            wss: protocol::WSS_PORT,
        }
    }
}

/// Time limits for each step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SamsungTimeouts {
    /// Whole REST info request.
    pub info: Duration,
    /// TCP + TLS + websocket handshake.
    pub connect: Duration,
    /// Waiting for `ms.channel.connect` when sending a key (covers a quick Allow).
    pub accept: Duration,
    /// Waiting for `ms.channel.connect` in [`SamsungTv::pair`] (user walks to the TV).
    pub pair: Duration,
    /// How long [`SamsungTv::power_on`] waits for the TV to report On.
    pub wake: Duration,
    /// Gap between power-state polls while waking.
    pub poll: Duration,
}

impl Default for SamsungTimeouts {
    fn default() -> Self {
        SamsungTimeouts {
            info: Duration::from_millis(1500),
            connect: Duration::from_secs(3),
            accept: Duration::from_secs(10),
            pair: Duration::from_secs(30),
            wake: Duration::from_secs(20),
            poll: Duration::from_secs(1),
        }
    }
}

/// How long an open session may take to answer a ping.
/// How long `power_off` waits for the state when it already has a session open.
const WARM_STATE_LIMIT: Duration = Duration::from_millis(70);
const PING_LIMIT: Duration = Duration::from_secs(1);

/// Resend Wake-on-LAN this often while waiting (NICs can miss the first burst).
const WOL_RESEND: Duration = Duration::from_secs(5);

/// After WOL, if the TV sits in reported standby this long, press `KEY_POWER`
/// once. Some 2018+ sets wake only their network on WOL (uncertain); the delay
/// avoids toggling a TV that is still booting into On.
const STANDBY_GRACE: Duration = Duration::from_secs(5);

/// When to send WOL next: after [`WOL_RESEND`] if this send went out, at the next poll
/// if it failed.
fn wol_retry_at(now: Instant, sent: bool) -> Instant {
    if sent { now + WOL_RESEND } else { now }
}

/// A Samsung Tizen TV on the LAN.
#[derive(Debug, Clone)]
pub struct SamsungTv {
    /// TV address (give it a DHCP reservation).
    pub ip: Ipv4Addr,
    /// TV MAC for Wake-on-LAN (the active interface: wired vs Wi-Fi differ).
    pub mac: MacAddr,
    /// Token from an earlier pairing (port 8002 only); persist [`Self::token`].
    pub token: Option<String>,
    /// Name shown on the TV; changing it means pairing again.
    pub app_name: String,
    /// Ports (defaults: 8001 / 8001 / 8002).
    pub ports: SamsungPorts,
    /// Step time limits.
    pub timeouts: SamsungTimeouts,
    /// A session opened ahead of time by [`Self::keep_warm`].
    warm: Warm,
}

/// The open session belongs to one value: a clone starts without it.
#[derive(Default)]
struct Warm(Option<Box<Channel>>);

impl Clone for Warm {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for Warm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() { "open" } else { "none" })
    }
}

impl SamsungTv {
    /// A TV with default ports, timeouts and app name `sofa`, no token yet.
    pub fn new(ip: Ipv4Addr, mac: MacAddr) -> Self {
        SamsungTv {
            ip,
            mac,
            token: None,
            app_name: DEFAULT_APP_NAME.to_owned(),
            ports: SamsungPorts::default(),
            timeouts: SamsungTimeouts::default(),
            warm: Warm::default(),
        }
    }

    /// Sets the saved token (empty strings count as none).
    pub fn with_token(mut self, token: Option<String>) -> Self {
        self.token = token.filter(|t| !t.is_empty());
        self
    }

    /// Latest token (saved one, or a new one the TV issued). The agent
    /// persists it as `tv.token` when it changes.
    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    /// Reads `/api/v2/`. `Ok(None)` when nothing answers in time (off,
    /// deep standby, or wrong IP).
    pub async fn info(&self) -> Result<Option<DeviceInfo>> {
        let addr = SocketAddr::V4(SocketAddrV4::new(self.ip, self.ports.rest));
        match http::get(addr, "/api/v2/", self.timeouts.info).await? {
            GetOutcome::Unreachable => Ok(None),
            GetOutcome::Body(body) => DeviceInfo::from_json(&body).map(Some),
        }
    }

    /// Current power state. A malformed answer counts as Unreachable so that
    /// [`Self::power_off`] never toggles on a guess.
    pub async fn power_state(&self) -> PowerState {
        match self.info().await {
            Ok(Some(info)) => info.power_state(),
            Ok(None) | Err(_) => PowerState::Unreachable,
        }
    }

    /// Connects so the TV shows its Allow prompt (if this app is new to it)
    /// and waits for the user. Returns the token the TV issued, if any
    /// (2016–2017 sets on port 8001 never issue one; `Ok(None)` is success).
    pub async fn pair(&mut self) -> Result<Option<String>> {
        let channel = self.open(self.timeouts.pair).await?;
        let token = channel.token.clone();
        channel.close(false).await;
        Ok(token)
    }

    /// Sends one remote key, e.g. [`KEY_POWER`]. Tries `wss` (8002) with the
    /// token first and falls back to `ws` (8001) when 8002 cannot be reached.
    pub async fn send_key(&mut self, key: &str) -> Result<()> {
        let mut channel = self.open(self.timeouts.accept).await?;
        let sent = channel.send_key(key).await;
        channel.close(sent.is_ok()).await;
        sent
    }

    /// Turns the TV on. Returns `Ok(false)` if it already was on.
    ///
    /// * On → nothing.
    /// * Standby (2018+ reports it) → `KEY_POWER`, then wait for On.
    /// * Unreachable → Wake-on-LAN to every address in `wol_targets` (see
    ///   [`wol::targets_for`]), resent every 5 s, and wait up to
    ///   [`SamsungTimeouts::wake`] for On; [`TvError::WakeTimeout`] if it never
    ///   comes. A failing WOL send (right after resume the NIC may have no
    ///   address yet) is logged and retried at the next poll, never fatal.
    pub async fn power_on(&mut self, wol_targets: &[Ipv4Addr]) -> Result<bool> {
        match self.power_state().await {
            PowerState::On => Ok(false),
            PowerState::Standby => {
                self.send_key(KEY_POWER).await?;
                self.wait_for_on(None).await?;
                Ok(true)
            }
            PowerState::Unreachable => {
                self.wait_for_on(Some(wol_targets)).await?;
                Ok(true)
            }
        }
    }

    /// Keeps a session open while the TV is On, for [`Self::power_off`]: at sleep the
    /// network is gone before a new one is set up. Call every few seconds; returns
    /// whether a session is open. Sends no key.
    pub async fn keep_warm(&mut self) -> Result<bool> {
        if self.power_state().await != PowerState::On {
            self.drop_warm();
            return Ok(false);
        }
        if let Some(channel) = self.warm.0.as_mut() {
            if channel.ping(PING_LIMIT).await {
                return Ok(true);
            }
            self.drop_warm();
        }
        self.warm.0 = Some(Box::new(self.open(self.timeouts.accept).await?));
        // Info level: a TV that ignores pings shows up as this line every few seconds.
        tracing::info!("TV: opened a session to keep ready");
        Ok(true)
    }

    /// Forgets the open session (after a sleep it is dead, though a send may not say so).
    pub fn drop_warm(&mut self) {
        self.warm.0 = None;
    }

    /// Turns the TV off, but only if it is On (never toggles blindly).
    /// Returns whether a key was sent.
    pub async fn power_off(&mut self) -> Result<bool> {
        let start = Instant::now();
        // With a session open, don't let a slow or failing state check (the network is
        // going down) stop the key: only a TV that says it is not On does.
        let warm = self.warm.0.take();
        let state = match &warm {
            Some(_) => tokio::time::timeout(WARM_STATE_LIMIT, self.power_state())
                .await
                .unwrap_or(PowerState::Unreachable),
            None => self.power_state().await,
        };
        tracing::debug!(?state, elapsed = ?start.elapsed(), "TV off: state");
        let blind = warm.is_some() && state == PowerState::Unreachable;
        if state != PowerState::On && !blind {
            return Ok(false);
        }
        if let Some(mut channel) = warm {
            let sent = channel.send_key(KEY_POWER).await;
            tracing::debug!(elapsed = ?start.elapsed(), ok = sent.is_ok(), "TV off: key sent (open session)");
            channel.close(sent.is_ok()).await;
            if sent.is_ok() {
                return Ok(true);
            }
        }
        let mut channel = self.open(self.timeouts.accept).await?;
        tracing::debug!(elapsed = ?start.elapsed(), "TV off: channel open");
        let sent = channel.send_key(KEY_POWER).await;
        tracing::debug!(elapsed = ?start.elapsed(), ok = sent.is_ok(), "TV off: key sent");
        channel.close(sent.is_ok()).await;
        sent.map(|()| true)
    }

    /// Sends WOL once; logs and reports a failure instead of returning it.
    async fn send_wol(&self, targets: &[Ipv4Addr]) -> bool {
        match wol::send(self.mac, targets).await {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("Wake-on-LAN to {targets:?} failed (will retry): {e}");
                false
            }
        }
    }

    /// Polls until On. With `wol_targets`, sends WOL first and again every
    /// [`WOL_RESEND`] (at the next poll after a failed send) while the TV is
    /// unreachable, and presses `KEY_POWER` once if it stays in reported standby.
    async fn wait_for_on(&mut self, wol_targets: Option<&[Ipv4Addr]>) -> Result<()> {
        let start = Instant::now();
        let deadline = start + self.timeouts.wake;
        let mut next_wol = start;
        if let Some(targets) = wol_targets {
            next_wol = wol_retry_at(start, self.send_wol(targets).await);
        }
        let mut standby_since: Option<Instant> = None;
        let mut pressed = false;
        loop {
            let state = self.power_state().await;
            let now = Instant::now();
            match state {
                PowerState::On => return Ok(()),
                PowerState::Standby => {
                    let since = *standby_since.get_or_insert(now);
                    if wol_targets.is_some()
                        && !pressed
                        && now.duration_since(since) >= STANDBY_GRACE
                    {
                        pressed = true;
                        self.send_key(KEY_POWER).await?;
                    }
                }
                PowerState::Unreachable => {
                    standby_since = None;
                    if let Some(targets) = wol_targets
                        && now >= next_wol
                    {
                        next_wol = wol_retry_at(now, self.send_wol(targets).await);
                    }
                }
            }
            if now >= deadline {
                return Err(if wol_targets.is_some() {
                    TvError::WakeTimeout
                } else {
                    TvError::Timeout("waiting for the TV to report On after KEY_POWER")
                });
            }
            tokio::time::sleep(self.timeouts.poll).await;
        }
    }

    /// Opens a remote channel: `wss` first, `ws` if `wss` is unreachable.
    /// Stores any token the TV issues.
    async fn open(&mut self, accept_timeout: Duration) -> Result<Channel> {
        let host = self.ip.to_string();
        let connect = self.timeouts.connect;
        let wss_url = protocol::remote_url(
            &host,
            self.ports.wss,
            true,
            &self.app_name,
            self.token.as_deref(),
        );
        let channel = match Channel::open(&wss_url, true, connect, accept_timeout).await {
            Ok(ch) => ch,
            Err(OpenError::Refused(e)) => return Err(e),
            Err(OpenError::Transport(wss_err)) => {
                let ws_url =
                    protocol::remote_url(&host, self.ports.ws, false, &self.app_name, None);
                match Channel::open(&ws_url, false, connect, accept_timeout).await {
                    Ok(ch) => ch,
                    Err(OpenError::Refused(e)) => return Err(e),
                    Err(OpenError::Transport(ws_err)) => {
                        return Err(TvError::WebSocket(format!(
                            "port {}: {wss_err}; port {}: {ws_err}",
                            self.ports.wss, self.ports.ws
                        )));
                    }
                }
            }
        };
        if let Some(token) = &channel.token {
            self.token = Some(token.clone());
        }
        Ok(channel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_wol_is_retried_at_next_poll() {
        let now = Instant::now();
        assert_eq!(wol_retry_at(now, true), now + WOL_RESEND);
        assert_eq!(wol_retry_at(now, false), now);
    }
}
