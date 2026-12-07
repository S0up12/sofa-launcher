//! The input thread: SDL polling at ~250 Hz, engine, side effects, control channel.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use sofa_core::settings::InputSettings;

use crate::audio::{ComGuard, MediaKeyVolume};
use crate::dispatch::Dispatcher;
use crate::engine::Engine;
use crate::foreground::cursor_display_scale;
use crate::hidhide;
use crate::inject::SendInputBackend;
use crate::output::Output;
use crate::pads::{PadEvent, Pads};
use crate::pointer_size::PointerSize;
use crate::state::PadSnapshot;
use crate::virtual_pad::VirtualPad;
use crate::{InputError, InputEvent, Mode};

/// Sleep between polls (~250 Hz).
const TICK: Duration = Duration::from_millis(4);
/// Sleep between polls while no pad is connected: only hot-plug and control messages to catch.
const IDLE_TICK: Duration = Duration::from_millis(50);
/// Sleep between polls once the pad has rested for [`REST_AFTER`] (~60 Hz, a quarter of the
/// CPU): the first press after a pause waits at most this long. Never while the virtual pad
/// feeds a game.
const REST_TICK: Duration = Duration::from_millis(16);
/// No input for this long rests the poll rate.
const REST_AFTER: Duration = Duration::from_secs(2);
/// How often the pointer's display scale is re-read.
const SCALE_REFRESH: Duration = Duration::from_secs(1);
/// Minimum gap between two "tick panicked" log lines.
const PANIC_LOG_GAP: Duration = Duration::from_secs(5);

enum Control {
    Mode(Mode),
    VirtualPad(bool),
    ResetLight,
    Settings(Box<InputSettings>),
    Shutdown,
}

/// Handle to the running input thread. Dropping it also shuts the thread down.
#[derive(Debug)]
pub struct InputHandle {
    tx: mpsc::Sender<Control>,
    mode: Arc<AtomicU8>,
    held: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl InputHandle {
    /// Switch behaviour (see [`Mode`]). Held clicks/keys are released on a switch.
    pub fn set_mode(&self, mode: Mode) {
        self.mode.store(mode_to_u8(mode), Ordering::Relaxed);
        self.send(Control::Mode(mode));
    }

    /// The last mode set.
    pub fn mode(&self) -> Mode {
        mode_from_u8(self.mode.load(Ordering::Relaxed))
    }

    /// Whether a button is down on any pad.
    pub fn button_held(&self) -> bool {
        self.held.load(Ordering::Relaxed)
    }

    /// Plug in (`true`) or unplug the virtual Xbox pad. Skipped while a real Xbox pad is
    /// connected, and when ViGEmBus is missing (logged once per request).
    pub fn set_virtual_pad(&self, on: bool) {
        self.send(Control::VirtualPad(on));
    }

    /// Put the DualSense light bar back after a game changed it.
    pub fn reset_light(&self) {
        self.send(Control::ResetLight);
    }

    /// Replace settings (invalid bindings are logged and ignored).
    pub fn update_settings(&self, settings: InputSettings) {
        self.send(Control::Settings(Box::new(settings)));
    }

    /// Stop the thread (releasing anything held) and wait for it.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn send(&self, c: Control) {
        if self.tx.send(c).is_err() {
            tracing::warn!("input thread is not running");
        }
    }

    fn stop(&mut self) {
        if let Some(t) = self.thread.take() {
            let _ = self.tx.send(Control::Shutdown);
            if t.join().is_err() {
                tracing::error!("input thread panicked");
            }
        }
    }
}

impl Drop for InputHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start the input thread. Returns once SDL is up (or with the error that stopped it).
/// `on_event` runs on the input thread and should return quickly.
pub fn spawn(
    settings: InputSettings,
    on_event: impl Fn(InputEvent) + Send + 'static,
) -> Result<InputHandle, InputError> {
    let (tx, rx) = mpsc::channel();
    let (init_tx, init_rx) = mpsc::sync_channel(1);
    let held = Arc::new(AtomicBool::new(false));
    let held_in = held.clone();
    let thread = std::thread::Builder::new()
        .name("sofa-input".into())
        .spawn(move || run(settings, on_event, rx, init_tx, &held_in))?;
    match init_rx.recv() {
        Ok(Ok(())) => Ok(InputHandle {
            tx,
            mode: Arc::new(AtomicU8::new(mode_to_u8(Mode::default()))),
            held,
            thread: Some(thread),
        }),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            let _ = thread.join();
            Err(InputError::ThreadDied)
        }
    }
}

fn run(
    settings: InputSettings,
    on_event: impl Fn(InputEvent),
    rx: Receiver<Control>,
    init_tx: SyncSender<Result<(), InputError>>,
    held: &AtomicBool,
) {
    // COM first (MTA), so SDL's own CoInitialize joins our apartment; dropped last.
    let _com = ComGuard::new();
    let mut pads = match Pads::open() {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("input engine failed to start: {e}");
            let _ = init_tx.send(Err(e));
            return;
        }
    };
    let _ = init_tx.send(Ok(()));
    hidhide::restore_leftover();
    tracing::info!(
        "input engine running. If the pointer fights back or buttons fire twice, turn off \
         Steam's desktop controller configuration (Steam > Settings > Controller)"
    );

    let (mut engine, warnings) = Engine::new(settings);
    log_warnings(&warnings);
    let mut dispatcher = Dispatcher::new(SendInputBackend, MediaKeyVolume, on_event);
    let mut last = Instant::now();
    let mut last_scale: Option<Instant> = None;
    let mut last_panic_log: Option<Instant> = None;
    let mut virtual_pad = VirtualPadSlot::default();
    let mut last_input = Instant::now();
    let mut pointer_size = PointerSize::new();

    loop {
        let tick = catch_unwind(AssertUnwindSafe(|| {
            let mut reset_light = false;
            let keep_running = drain_control(
                &rx,
                &mut engine,
                &mut dispatcher,
                &mut virtual_pad.wanted,
                &mut reset_light,
            );
            if !keep_running {
                return false;
            }
            if reset_light {
                pads.reset_light();
            }
            for ev in pads.poll() {
                dispatcher.emit(match ev {
                    PadEvent::Connected { name, .. } => InputEvent::ControllerConnected { name },
                    PadEvent::Disconnected { name, .. } => {
                        InputEvent::ControllerDisconnected { name }
                    }
                });
            }
            let now = Instant::now();
            if last_scale.is_none_or(|t| now - t >= SCALE_REFRESH) {
                engine.set_pointer_scale(cursor_display_scale());
                last_scale = Some(now);
            }
            let dt = (now - last).as_secs_f32();
            last = now;
            let merged = pads.merged();
            held.store(!merged.buttons.is_empty(), Ordering::Relaxed);
            if in_use(&merged) {
                last_input = now;
            }
            virtual_pad.update(&mut pads, &merged, engine.mode() == Mode::Game);
            let out = engine.step(&merged, dt);
            pointer_size.update(
                engine.effective_mode() == Mode::Desktop && !pads.is_empty(),
                out.iter().any(|o| matches!(o, Output::MoveMouse { .. })),
                engine.pointer_size(),
                now,
            );
            dispatcher.apply(out);
            true
        }));
        match tick {
            Ok(true) => {}
            Ok(false) => break,
            Err(_) => {
                let now = Instant::now();
                if last_panic_log.is_none_or(|t| now - t >= PANIC_LOG_GAP) {
                    tracing::error!("input tick panicked; releasing held input and continuing");
                    last_panic_log = Some(now);
                }
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    dispatcher.apply(engine.release_all());
                }));
            }
        }
        std::thread::sleep(if pads.is_empty() {
            IDLE_TICK
        } else if virtual_pad.pad.is_some() || last_input.elapsed() < REST_AFTER {
            TICK
        } else {
            REST_TICK
        });
    }

    dispatcher.apply(engine.release_all());
    tracing::info!("input engine stopped");
}

/// Something on the pad is pressed or deflected past resting noise.
fn in_use(s: &PadSnapshot) -> bool {
    !s.buttons.is_empty()
        || s.left.0.hypot(s.left.1) > 0.15
        || s.right.0.hypot(s.right.1) > 0.15
        || s.left_trigger > 0.05
        || s.right_trigger > 0.05
}

/// Apply pending control messages. Returns `false` on shutdown (or a dropped handle).
fn drain_control<B, V, F>(
    rx: &Receiver<Control>,
    engine: &mut Engine,
    dispatcher: &mut Dispatcher<B, V, F>,
    virtual_wanted: &mut bool,
    reset_light: &mut bool,
) -> bool
where
    B: crate::inject::InputBackend,
    V: crate::audio::VolumeControl,
    F: Fn(InputEvent),
{
    loop {
        match rx.try_recv() {
            Ok(Control::Mode(m)) => {
                tracing::debug!("input mode -> {m:?}");
                dispatcher.apply(engine.set_mode(m));
            }
            Ok(Control::VirtualPad(on)) => *virtual_wanted = on,
            Ok(Control::ResetLight) => *reset_light = true,
            Ok(Control::Settings(s)) => {
                let (out, warnings) = engine.update_settings(*s);
                log_warnings(&warnings);
                dispatcher.apply(out);
            }
            Ok(Control::Shutdown) | Err(TryRecvError::Disconnected) => return false,
            Err(TryRecvError::Empty) => return true,
        }
    }
}

/// The virtual pad and what the agent asked for.
#[derive(Default)]
struct VirtualPadSlot {
    wanted: bool,
    pad: Option<VirtualPad>,
    /// The real pad hidden from games while the virtual one is in (restored on drop).
    // shortcut: a pad that connects while this is set is not hidden; hide it on reconnect
    // if that turns out to matter.
    hidden: Option<hidhide::Hidden>,
    /// Plugging in failed (or was skipped) for the current request; retried on the next.
    gave_up: bool,
}

impl VirtualPadSlot {
    /// Plug in or unplug as asked; feed the pad `state` while `feed`, else a neutral pad
    /// (the launcher or desktop has the controller).
    fn update(&mut self, pads: &mut Pads, state: &PadSnapshot, feed: bool) {
        if !self.wanted {
            self.gave_up = false;
            if self.pad.take().is_some() {
                self.hidden = None;
                pads.set_virtual_active(false);
                tracing::info!("virtual Xbox pad unplugged");
            }
            return;
        }
        if self.pad.is_none() && !self.gave_up {
            self.gave_up = true;
            if pads.has_xbox_pad() {
                tracing::info!("an Xbox pad is connected; no virtual pad needed");
                return;
            }
            pads.set_virtual_active(true);
            match VirtualPad::plug() {
                Ok(pad) => {
                    tracing::info!("virtual Xbox pad plugged in");
                    self.pad = Some(pad);
                    self.hidden = hidhide::hide(&pads.real_ids());
                }
                Err(e) => {
                    pads.set_virtual_active(false);
                    tracing::warn!(
                        "could not plug in a virtual Xbox pad ({e}); games that only read                          Xbox pads will not see the controller. Is ViGEmBus installed?"
                    );
                }
            }
        }
        if let Some(pad) = &mut self.pad {
            pad.submit(&if feed { *state } else { PadSnapshot::default() });
        }
    }
}

fn log_warnings(warnings: &[String]) {
    for w in warnings {
        tracing::warn!("input settings: {w}");
    }
}

fn mode_to_u8(m: Mode) -> u8 {
    match m {
        Mode::Desktop => 0,
        Mode::Navigate => 1,
        Mode::Game => 2,
        Mode::Paused => 3,
    }
}

fn mode_from_u8(v: u8) -> Mode {
    match v {
        1 => Mode::Navigate,
        2 => Mode::Game,
        3 => Mode::Paused,
        _ => Mode::Desktop,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resting_pad_is_not_in_use() {
        let mut s = PadSnapshot {
            left: (0.03, -0.02),
            ..Default::default()
        };
        assert!(!in_use(&s), "stick noise");
        s.right_trigger = 0.4;
        assert!(in_use(&s));
        s = PadSnapshot {
            left: (0.0, 0.5),
            ..Default::default()
        };
        assert!(in_use(&s));
    }

    #[test]
    fn mode_round_trips() {
        for m in [Mode::Desktop, Mode::Navigate, Mode::Game, Mode::Paused] {
            assert_eq!(mode_from_u8(mode_to_u8(m)), m);
        }
    }
}
