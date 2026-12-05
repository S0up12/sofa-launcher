//! Volume control for combos, done with the media volume keys (`VK_VOLUME_*`).
//!
//! Sending the keys (instead of calling `IAudioEndpointVolume` directly) makes Windows show
//! its own volume pop-up, which is the feedback a couch user needs, and always acts on the
//! current default output (TV vs. headset). Muting and unmuting behave like a keyboard.

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP};

use crate::inject::{InputBackend, SendInputBackend, build_inputs};
use crate::output::{Output, VolumeOp};

/// A volume change failed.
#[derive(Debug, thiserror::Error)]
#[error("volume change failed: {0}")]
pub struct AudioError(String);

/// Performs [`VolumeOp`]s. Tests use a recording fake.
pub trait VolumeControl {
    fn apply(&mut self, op: VolumeOp) -> Result<(), AudioError>;
}

/// The virtual key for a volume operation.
pub fn volume_key(op: VolumeOp) -> u16 {
    match op {
        VolumeOp::Up => VK_VOLUME_UP.0,
        VolumeOp::Down => VK_VOLUME_DOWN.0,
        VolumeOp::ToggleMute => VK_VOLUME_MUTE.0,
    }
}

/// The real implementation: taps the matching media key through `SendInput`.
#[derive(Debug, Default)]
pub struct MediaKeyVolume;

impl VolumeControl for MediaKeyVolume {
    fn apply(&mut self, op: VolumeOp) -> Result<(), AudioError> {
        let inputs = build_inputs(&Output::KeyChord {
            vks: vec![volume_key(op)],
        });
        SendInputBackend
            .send(&inputs)
            .map_err(|e| AudioError(e.to_string()))
    }
}

/// Initialises COM (multi-threaded apartment) for the current thread and uninitialises it
/// on drop. Create it before SDL so SDL reuses our apartment.
#[derive(Debug)]
pub struct ComGuard {
    initialised: bool,
}

impl ComGuard {
    pub fn new() -> Self {
        // SAFETY: called once per thread; balanced by CoUninitialize in Drop on success.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() {
            tracing::warn!("CoInitializeEx failed ({hr:?}) on the input thread");
        }
        Self {
            initialised: hr.is_ok(),
        }
    }
}

impl Default for ComGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialised {
            // SAFETY: balances the successful CoInitializeEx on this same thread.
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_map_to_media_keys() {
        assert_eq!(volume_key(VolumeOp::Up), 0xAF);
        assert_eq!(volume_key(VolumeOp::Down), 0xAE);
        assert_eq!(volume_key(VolumeOp::ToggleMute), 0xAD);
    }

    #[test]
    fn media_key_tap_is_down_then_up() {
        let inputs = build_inputs(&Output::KeyChord {
            vks: vec![volume_key(VolumeOp::Up)],
        });
        assert_eq!(inputs.len(), 2);
    }
}
