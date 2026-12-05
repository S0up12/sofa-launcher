//! LG webOS: **NOT IMPLEMENTED** (placeholder so the agent's config can name it).
//!
//! Plan (reference: JPersson77/LGTVCompanion): Wake-on-LAN
//! for power on, SSAP websocket on 3000 (`ws`) / 3001 (`wss`) with a client
//! key from the pairing prompt, `ssap://system/turnOff` for power off.

use std::net::Ipv4Addr;

use crate::PowerState;
use crate::error::{Result, TvError};
use crate::mac::MacAddr;

const UNSUPPORTED: &str = "LG webOS control is not implemented yet";

/// An LG webOS TV (stub: every call returns [`TvError::Unsupported`]).
#[derive(Debug, Clone)]
pub struct LgTv {
    /// TV address.
    pub ip: Ipv4Addr,
    /// TV MAC for Wake-on-LAN.
    pub mac: MacAddr,
    /// Client key from pairing.
    pub client_key: Option<String>,
}

impl LgTv {
    /// Creates the stub.
    pub fn new(ip: Ipv4Addr, mac: MacAddr) -> Self {
        LgTv {
            ip,
            mac,
            client_key: None,
        }
    }

    /// Not implemented.
    pub async fn power_on(&mut self, _wol_targets: &[Ipv4Addr]) -> Result<bool> {
        Err(TvError::Unsupported(UNSUPPORTED))
    }

    /// Not implemented.
    pub async fn power_off(&mut self) -> Result<bool> {
        Err(TvError::Unsupported(UNSUPPORTED))
    }

    /// Not implemented.
    pub async fn power_state(&self) -> Result<PowerState> {
        Err(TvError::Unsupported(UNSUPPORTED))
    }
}
