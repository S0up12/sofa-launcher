//! TV power control over the network. Samsung Tizen first; LG webOS later.
//!
//! The agent maps its settings to a [`Tv`] and calls [`Tv::power_on`] on
//! resume and [`Tv::power_off`] before sleep/shutdown. Both check the current
//! state first, because Samsung's `KEY_POWER` only toggles. After any call,
//! persist [`Tv::token`] if it changed (Samsung 2018+ issues one on pairing).
//!
//! This crate knows nothing about sofa-core settings types on purpose.

pub mod error;
pub mod http;
pub mod lg;
pub mod mac;
pub mod samsung;
pub mod wol;

use std::net::Ipv4Addr;

pub use error::{Result, TvError};
pub use lg::LgTv;
pub use mac::MacAddr;
pub use samsung::{DeviceInfo, SamsungTv};

/// What the TV is doing, as far as the network can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PowerState {
    /// Screen on (or, for 2016–2017 Samsung sets, "answers on the network").
    On,
    /// Reachable but the screen is off (only TVs that report it, e.g. Samsung 2018+).
    Standby,
    /// No answer: off, deep standby, or wrong address.
    Unreachable,
}

/// A controllable TV.
#[derive(Debug, Clone)]
pub enum Tv {
    /// Samsung Tizen (2016+).
    Samsung(SamsungTv),
    /// LG webOS (placeholder, not implemented).
    Lg(LgTv),
}

impl Tv {
    /// Turns the TV on if needed; returns whether anything was done.
    /// `wol_targets` are the Wake-on-LAN destinations (see [`wol::targets_for`]).
    pub async fn power_on(&mut self, wol_targets: &[Ipv4Addr]) -> Result<bool> {
        match self {
            Tv::Samsung(tv) => tv.power_on(wol_targets).await,
            Tv::Lg(tv) => tv.power_on(wol_targets).await,
        }
    }

    /// Turns the TV off only if it is on; returns whether anything was done.
    pub async fn power_off(&mut self) -> Result<bool> {
        match self {
            Tv::Samsung(tv) => tv.power_off().await,
            Tv::Lg(tv) => tv.power_off().await,
        }
    }

    /// Keeps a session ready for [`Self::power_off`] (see [`SamsungTv::keep_warm`]).
    pub async fn keep_warm(&mut self) -> Result<bool> {
        match self {
            Tv::Samsung(tv) => tv.keep_warm().await,
            Tv::Lg(_) => Ok(false),
        }
    }

    /// Forgets that session.
    pub fn drop_warm(&mut self) {
        if let Tv::Samsung(tv) = self {
            tv.drop_warm();
        }
    }

    /// Current power state.
    pub async fn power_state(&self) -> Result<PowerState> {
        match self {
            Tv::Samsung(tv) => Ok(tv.power_state().await),
            Tv::Lg(tv) => tv.power_state().await,
        }
    }

    /// Latest pairing token to persist (`tv.token` in settings.json).
    pub fn token(&self) -> Option<&str> {
        match self {
            Tv::Samsung(tv) => tv.token(),
            Tv::Lg(tv) => tv.client_key.as_deref(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lg_stub_is_unsupported() {
        let mac: MacAddr = "AA:BB:CC:DD:EE:FF".parse().unwrap();
        let mut tv = Tv::Lg(LgTv::new(Ipv4Addr::LOCALHOST, mac));
        assert!(matches!(tv.power_off().await, Err(TvError::Unsupported(_))));
        assert!(matches!(
            tv.power_on(&[Ipv4Addr::LOCALHOST]).await,
            Err(TvError::Unsupported(_))
        ));
        assert!(matches!(
            tv.power_state().await,
            Err(TvError::Unsupported(_))
        ));
    }
}
