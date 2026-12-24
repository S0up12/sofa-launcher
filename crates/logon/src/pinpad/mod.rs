//! `sofa-logon pinpad [--preview]`: the controller PIN pad.
//!
//! Normal mode runs as SYSTEM on `winsta0\winlogon`, started only by the service. It reads the
//! controller (no other input: no IPC, no network, no files besides its own log) and types
//! each digit into LogonUI the moment it is pressed. Preview mode shows the same UI on the
//! current desktop and prints actions instead of injecting them.
//!
//! The PIN is never stored: only a digit count for the dots, and nothing typed is logged
//! (at most one summary line per pad show, without counts).

pub mod gamepad;
pub mod grid;
pub mod inject;
pub mod keys;
pub mod layout;
pub mod nav;
pub mod shortcuts;
pub mod state;
pub mod window;

use std::time::Duration;

use anyhow::{Result, bail};
use sofa_core::i18n;
use sofa_core::settings::{Language, PadStyle};

use crate::logln;
use crate::win::{is_local_system, now_ms};
use gamepad::{PadEvent, Pads};
use inject::{Injector, Preview, Sink};
use nav::Repeat;
use state::{Effect, Input, PadId, Pinpad};
use window::PadWindow;

/// Loop period while the pad is visible (repaint / repeat latency).
const VISIBLE_TICK_MS: u64 = 16;
/// Loop period while hidden.
const HIDDEN_TICK_MS: u64 = 100;
/// How often to re-assert top-most while visible.
const TOPMOST_EVERY_MS: u64 = 1000;

struct Ui {
    pad: Pinpad,
    pads: Pads,
    repeat: Repeat,
    window: PadWindow,
    sink: Box<dyn Sink>,
}

/// Pad id used for navigation steps that come from the repeat timer (SDL ids start at 1).
const NO_PAD: PadId = 0;

impl Ui {
    fn apply(&mut self, from: PadId, input: Input) {
        for fx in self.pad.handle(from, input) {
            match fx {
                Effect::Show => {
                    self.resync();
                    self.window.show(self.pad.view());
                    self.sink.shown();
                    logln!("pad shown");
                }
                Effect::Hide => {
                    self.resync();
                    self.window.hide();
                    self.sink.hidden();
                    logln!("pad hidden");
                }
                Effect::Redraw => self.window.update(self.pad.view()),
                Effect::Key(action) => self.sink.deliver(action),
            }
        }
    }

    /// Show/Hide cleared all held state; re-seed modifiers from what is physically held.
    fn resync(&mut self) {
        self.repeat.clear();
        self.pad.resync(self.pads.resync());
    }

    fn on_pad_event(&mut self, ev: PadEvent) {
        match ev {
            PadEvent::Input(id, i) => self.apply(id, i),
            PadEvent::DirDown(id, d) => {
                if self.pad.visible() {
                    let d = self.repeat.press(id, d, now_ms());
                    self.apply(id, Input::Nav(d));
                }
            }
            PadEvent::DirUp(id, d) => self.repeat.release(id, d),
            PadEvent::Connected(name, id) => {
                logln!("controller connected: {name} (id {id})");
                self.window.set_pad(PadStyle::from_name(&name));
            }
            PadEvent::Disconnected(id) => {
                self.pad.pad_removed(id);
                self.repeat.clear_pad(id);
                logln!("controller disconnected (id {id})");
            }
        }
    }
}

/// Run the pad until the window is destroyed or the process is terminated.
pub fn run(preview: bool) -> Result<()> {
    let sink: Box<dyn Sink> = if preview {
        println!("sofa-logon pinpad preview: press Guide, Back or Start on a controller.");
        println!("Nothing is injected; actions are printed here. Ctrl+C to quit.");
        Box::new(Preview)
    } else {
        // Check first: only SYSTEM may create or open the log folder.
        if !is_local_system()? {
            bail!(
                "`pinpad` is started by the sofa-logon service as SYSTEM on the secure desktop; \
                 use `pinpad --preview` to try the UI"
            );
        }
        crate::log::init("pinpad");
        match inject::input_desktop_name() {
            Ok(name) => logln!("pinpad started; input desktop = {name}"),
            Err(e) => logln!("pinpad started; input desktop unknown: {e:#}"),
        }
        Box::new(Injector::new())
    };

    // The user's settings are out of reach before sign-in: Windows' own language, as the
    // lock screen around the pad.
    i18n::set_dutch(Language::Auto.is_dutch());
    let window = PadWindow::create()?;
    let pads = Pads::new()?;
    let mut ui = Ui {
        pad: Pinpad::default(),
        pads,
        repeat: Repeat::default(),
        window,
        sink,
    };
    let mut last_top = 0u64;
    while ui.window.pump() {
        let base = if ui.pad.visible() {
            VISIBLE_TICK_MS
        } else {
            HIDDEN_TICK_MS
        };
        let wait = ui.repeat.due_in(now_ms()).unwrap_or(base).min(base);
        for ev in ui.pads.wait(Duration::from_millis(wait)) {
            ui.on_pad_event(ev);
        }
        let now = now_ms();
        if ui.pad.visible() {
            if let Some(d) = ui.repeat.tick(now) {
                ui.apply(NO_PAD, Input::Nav(d));
            }
            if now.saturating_sub(last_top) >= TOPMOST_EVERY_MS {
                ui.window.keep_on_top();
                last_top = now;
            }
        }
    }
    Ok(())
}
