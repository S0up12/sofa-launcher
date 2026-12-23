//! Routes engine [`Output`]s to injection, volume control and the agent callback.

use crate::InputEvent;
use crate::audio::VolumeControl;
use crate::inject::{InputBackend, build_inputs};
use crate::output::{MouseButton, Output};

/// Performs outputs. Generic over the side-effect backends so tests can use fakes.
pub struct Dispatcher<B, V, F> {
    backend: B,
    volume: V,
    emit: F,
    /// Injection is currently failing (logged once until it recovers, not every tick).
    inject_failing: bool,
}

impl<B, V, F> Dispatcher<B, V, F>
where
    B: InputBackend,
    V: VolumeControl,
    F: Fn(InputEvent),
{
    pub fn new(backend: B, volume: V, emit: F) -> Self {
        Self {
            backend,
            volume,
            emit,
            inject_failing: false,
        }
    }

    /// Perform `outputs` in order. Errors are logged, never returned.
    pub fn apply(&mut self, outputs: impl IntoIterator<Item = Output>) {
        for output in outputs {
            match output {
                Output::Emit(ev) => self.emit(ev),
                Output::Volume(op) => {
                    if let Err(e) = self.volume.apply(op) {
                        tracing::warn!("{e}");
                    }
                }
                other => {
                    self.inject(&other);
                    if let Output::MouseButton {
                        button: MouseButton::Left,
                        down: false,
                    } = other
                    {
                        self.emit(InputEvent::Clicked);
                    }
                }
            }
        }
    }

    /// Report an event to the agent.
    pub fn emit(&self, event: InputEvent) {
        (self.emit)(event);
    }

    fn inject(&mut self, output: &Output) {
        let inputs = build_inputs(output);
        if inputs.is_empty() {
            return;
        }
        match self.backend.send(&inputs) {
            Ok(()) if self.inject_failing => {
                self.inject_failing = false;
                tracing::info!("input injection works again");
            }
            Ok(()) => {}
            Err(e) if !self.inject_failing => {
                self.inject_failing = true;
                tracing::warn!(
                    "{e} (an elevated window has focus? Windows blocks injection into it)"
                );
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioError;
    use crate::inject::InjectError;
    use crate::output::{MouseButton, VolumeOp};
    use std::cell::RefCell;
    use std::rc::Rc;
    use windows::Win32::UI::Input::KeyboardAndMouse::INPUT;

    #[derive(Default)]
    struct FakeBackend {
        batches: Rc<RefCell<Vec<usize>>>,
        fail: bool,
    }

    impl InputBackend for FakeBackend {
        fn send(&mut self, inputs: &[INPUT]) -> Result<(), InjectError> {
            if self.fail {
                return Err(InjectError {
                    sent: 0,
                    total: inputs.len(),
                    source: windows::core::Error::empty(),
                });
            }
            self.batches.borrow_mut().push(inputs.len());
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakeVolume(Rc<RefCell<Vec<VolumeOp>>>);

    impl VolumeControl for FakeVolume {
        fn apply(&mut self, op: VolumeOp) -> Result<(), AudioError> {
            self.0.borrow_mut().push(op);
            Ok(())
        }
    }

    #[test]
    fn routes_each_output_kind() {
        let backend = FakeBackend::default();
        let batches = backend.batches.clone();
        let volume = FakeVolume::default();
        let ops = volume.0.clone();
        let events = Rc::new(RefCell::new(Vec::new()));
        let ev2 = events.clone();
        let mut d = Dispatcher::new(backend, volume, move |e| ev2.borrow_mut().push(e));

        d.apply([
            Output::MoveMouse { dx: 1, dy: 2 },
            Output::KeyChord {
                vks: vec![0x12, 0x09],
            },
            Output::Volume(VolumeOp::Up),
            Output::Emit(InputEvent::Guide),
            Output::MouseButton {
                button: MouseButton::Left,
                down: true,
            },
            Output::MouseButton {
                button: MouseButton::Left,
                down: false,
            },
            Output::Wheel { v: 0, h: 0 },
        ]);

        assert_eq!(*batches.borrow(), [1, 4, 1, 1]);
        assert_eq!(*ops.borrow(), [VolumeOp::Up]);
        assert_eq!(*events.borrow(), [InputEvent::Guide, InputEvent::Clicked]);
    }

    #[test]
    fn injection_failure_is_absorbed() {
        let backend = FakeBackend {
            fail: true,
            ..Default::default()
        };
        let mut d = Dispatcher::new(backend, FakeVolume::default(), |_| {});
        d.apply([Output::MoveMouse { dx: 1, dy: 0 }]);
        assert!(d.inject_failing);
        d.backend.fail = false;
        d.apply([Output::MoveMouse { dx: 1, dy: 0 }]);
        assert!(!d.inject_failing);
    }
}
