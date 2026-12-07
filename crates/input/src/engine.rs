//! The pure controller engine: (mode, settings, previous state, current state, dt) -> outputs.
//!
//! No Win32 calls happen here; [`Engine::step`] returns [`Output`]s that
//! [`crate::dispatch::Dispatcher`] performs.
//!
//! Mode rules (see [`Mode`]):
//! - Guide always emits [`InputEvent::Guide`] on press, in every mode, and never acts as a
//!   binding or combo part.
//! - Desktop: bindings (hold-to-hold for clicks and single keys, chords tap on press),
//!   pointer on `mouse_stick`, scroll on the other stick, combos. With
//!   `settings.enabled == false` Desktop behaves like Game.
//! - Navigate: D-pad + left stick -> [`InputEvent::Nav`] with repeat; South = Accept,
//!   East = Back, Start = Menu; any other button -> [`InputEvent::Button`]. Combos work.
//! - Game: combos only. Paused: nothing but Guide.
//!
//! Mode or settings changes release everything held and swallow the releases of buttons
//! still held, so nothing fires half-way across a switch.

use std::collections::BTreeMap;

use sofa_core::ipc::Nav;
use sofa_core::settings::{Button, InputSettings};

use crate::bindings::{Binding, Compiled};
use crate::buttons::{ButtonSet, edges};
use crate::combos::ComboTracker;
use crate::navrepeat::{Dir, NavRepeat};
use crate::output::{MouseButton, Output};
use crate::state::{PadSnapshot, other_stick};
use crate::stick::{PointerMotion, ScrollMotion};
use crate::{InputEvent, Mode};

/// Something held down on behalf of a button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum HoldTarget {
    Mouse(MouseButton),
    Key(u16),
}

impl HoldTarget {
    fn output(self, down: bool) -> Output {
        match (self, down) {
            (HoldTarget::Mouse(button), down) => Output::MouseButton { button, down },
            (HoldTarget::Key(vk), true) => Output::KeyDown(vk),
            (HoldTarget::Key(vk), false) => Output::KeyUp(vk),
        }
    }
}

/// Reference-counted holds, so two buttons bound to the same click don't release it early.
#[derive(Debug, Default)]
struct Holds {
    by_button: BTreeMap<Button, HoldTarget>,
    counts: BTreeMap<HoldTarget, u32>,
}

impl Holds {
    fn press(&mut self, button: Button, target: HoldTarget) -> Option<Output> {
        if self.by_button.contains_key(&button) {
            return None;
        }
        self.by_button.insert(button, target);
        let n = self.counts.entry(target).or_insert(0);
        *n += 1;
        (*n == 1).then(|| target.output(true))
    }

    fn release(&mut self, button: Button) -> Option<Output> {
        let target = self.by_button.remove(&button)?;
        let n = self.counts.get_mut(&target)?;
        *n = n.saturating_sub(1);
        if *n == 0 {
            self.counts.remove(&target);
            Some(target.output(false))
        } else {
            None
        }
    }

    fn release_all(&mut self) -> Vec<Output> {
        self.by_button.clear();
        std::mem::take(&mut self.counts)
            .into_keys()
            .map(|t| t.output(false))
            .collect()
    }
}

/// Engine state carried between ticks.
#[derive(Debug)]
pub struct Engine {
    mode: Mode,
    compiled: Compiled,
    prev: ButtonSet,
    combos: ComboTracker,
    nav: NavRepeat,
    pointer: PointerMotion,
    scroll: ScrollMotion,
    holds: Holds,
    pointer_scale: f32,
    /// Last [`InputEvent::Tilt`] sent.
    tilt: (i8, i8),
}

impl Engine {
    /// New engine in [`Mode::Desktop`]. Returns warnings for invalid settings entries.
    pub fn new(settings: InputSettings) -> (Self, Vec<String>) {
        let (compiled, warnings) = Compiled::new(settings);
        (
            Self {
                mode: Mode::Desktop,
                compiled,
                prev: ButtonSet::EMPTY,
                combos: ComboTracker::default(),
                nav: NavRepeat::default(),
                pointer: PointerMotion::default(),
                scroll: ScrollMotion::default(),
                holds: Holds::default(),
                pointer_scale: 1.0,
                tilt: (0, 0),
            },
            warnings,
        )
    }

    /// The mode last set.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Switch mode; returns releases for anything held.
    pub fn set_mode(&mut self, mode: Mode) -> Vec<Output> {
        if mode == self.mode {
            return Vec::new();
        }
        self.mode = mode;
        self.reset()
    }

    /// Replace settings; returns releases for anything held, plus warnings for invalid entries.
    pub fn update_settings(&mut self, settings: InputSettings) -> (Vec<Output>, Vec<String>) {
        let (compiled, warnings) = Compiled::new(settings);
        self.compiled = compiled;
        (self.reset(), warnings)
    }

    /// Display scale factor (DPI / 96) applied to pointer speed, so `mouse_speed` means
    /// pixels per second at 100 % scale.
    pub fn set_pointer_scale(&mut self, scale: f32) {
        self.pointer_scale = if scale.is_finite() && scale > 0.0 {
            scale.clamp(0.5, 5.0)
        } else {
            1.0
        };
    }

    /// The `pointer_size` setting (percent).
    pub(crate) fn pointer_size(&self) -> u16 {
        self.compiled.settings.pointer_size
    }

    /// Release everything held (for shutdown). Buttons still held stay swallowed.
    pub fn release_all(&mut self) -> Vec<Output> {
        self.reset()
    }

    fn reset(&mut self) -> Vec<Output> {
        self.combos.reset(self.prev);
        self.nav.reset();
        self.pointer.reset();
        self.scroll.reset();
        self.tilt = (0, 0);
        self.holds.release_all()
    }

    /// The mode that actually applies (Desktop with the master switch off acts as Game).
    pub(crate) fn effective_mode(&self) -> Mode {
        match self.mode {
            Mode::Desktop if !self.compiled.settings.enabled => Mode::Game,
            m => m,
        }
    }

    /// Advance one tick with the merged pad state and the elapsed time in seconds.
    pub fn step(&mut self, cur: &PadSnapshot, dt: f32) -> Vec<Output> {
        let mut out = Vec::new();
        let e = edges(self.prev, cur.buttons);
        self.prev = cur.buttons;

        if e.pressed.contains(Button::Guide) {
            out.push(Output::Emit(InputEvent::Guide));
        }
        let mode = self.effective_mode();
        if mode == Mode::Paused {
            return out;
        }
        let mut e = e;
        e.pressed.remove(Button::Guide);
        e.released.remove(Button::Guide);

        let oc = self.combos.step(&self.compiled.combos, &e);
        for idx in oc.fired {
            if let Some(b) = self.compiled.combo_actions.get(idx) {
                out.extend(b.tap());
            }
        }

        match mode {
            Mode::Desktop => {
                for b in oc.press {
                    self.press_binding(b, &mut out);
                }
                for b in oc.tap {
                    out.extend(self.compiled.binding(b).tap());
                }
                for b in oc.release {
                    out.extend(self.holds.release(b));
                }
                self.move_pointer(cur, dt, &mut out);
            }
            Mode::Navigate => {
                for b in oc.press {
                    out.extend(nav_output(b, false));
                }
                for b in oc.tap {
                    out.extend(nav_output(b, true));
                }
                let dpad = cur
                    .buttons
                    .intersection(ButtonSet::DPAD)
                    .difference(self.combos.suppressed());
                if let Some(d) = self.nav.step(dpad, cur.left, dt) {
                    out.push(Output::Emit(InputEvent::Nav(d.nav())));
                }
                let t = tilt(cur.right, self.compiled.settings.deadzone);
                if t != self.tilt {
                    self.tilt = t;
                    out.push(Output::Emit(InputEvent::Tilt { x: t.0, y: t.1 }));
                }
            }
            Mode::Game | Mode::Paused => {}
        }
        out
    }

    fn press_binding(&mut self, button: Button, out: &mut Vec<Output>) {
        match self.compiled.binding(button) {
            Binding::Mouse(m) => out.extend(self.holds.press(button, HoldTarget::Mouse(*m))),
            Binding::Key(vk) => out.extend(self.holds.press(button, HoldTarget::Key(*vk))),
            other => out.extend(other.tap()),
        }
    }

    fn move_pointer(&mut self, cur: &PadSnapshot, dt: f32, out: &mut Vec<Output>) {
        let s = &self.compiled.settings;
        let (dx, dy) = self.pointer.step(
            cur.stick(s.mouse_stick),
            s.deadzone,
            s.mouse_speed * self.pointer_scale,
            s.mouse_curve,
            dt,
        );
        if dx != 0 || dy != 0 {
            out.push(Output::MoveMouse { dx, dy });
        }
        let (v, h) = self.scroll.step(
            cur.stick(other_stick(s.mouse_stick)),
            s.deadzone,
            s.scroll_speed,
            s.mouse_curve,
            dt,
        );
        if v != 0 || h != 0 {
            out.push(Output::Wheel { v, h });
        }
    }
}

/// Right stick as percent in steps of 5 (so a resting hand sends nothing), 0 inside `deadzone`.
fn tilt((x, y): (f32, f32), deadzone: f32) -> (i8, i8) {
    if x.hypot(y) < deadzone {
        return (0, 0);
    }
    let pct = |v: f32| ((v.clamp(-1.0, 1.0) * 20.0).round() * 5.0) as i8;
    (pct(x), pct(y))
}

/// Navigate-mode output for a button press. D-pad presses are handled by auto-repeat, except
/// for a deferred tap (D-pad used as a combo modifier), which emits one step.
fn nav_output(b: Button, tap: bool) -> Option<Output> {
    let ev = match b {
        Button::South => InputEvent::Nav(Nav::Accept),
        Button::East => InputEvent::Nav(Nav::Back),
        Button::Start => InputEvent::Nav(Nav::Menu),
        _ => match Dir::from_button(b) {
            Some(d) if tap => InputEvent::Nav(d.nav()),
            Some(_) => return None,
            None => InputEvent::Button(b),
        },
    };
    Some(Output::Emit(ev))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::VolumeOp;
    use Button::*;
    use sofa_core::settings::{Action, Combo, Stick};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_SHIFT, VK_TAB, VK_UP,
    };

    const DT: f32 = 0.004;

    struct Rig {
        e: Engine,
        snap: PadSnapshot,
    }

    impl Rig {
        fn new() -> Self {
            Self::with(InputSettings::default())
        }
        fn with(s: InputSettings) -> Self {
            let (e, w) = Engine::new(s);
            assert!(w.is_empty(), "{w:?}");
            Self {
                e,
                snap: PadSnapshot::default(),
            }
        }
        fn buttons(&mut self, held: &[Button]) -> Vec<Output> {
            self.snap.buttons = held.iter().copied().collect();
            self.e.step(&self.snap, DT)
        }
        fn tick(&mut self) -> Vec<Output> {
            self.e.step(&self.snap, DT)
        }
    }

    fn click(down: bool) -> Output {
        Output::MouseButton {
            button: MouseButton::Left,
            down,
        }
    }

    fn emits(out: &[Output]) -> Vec<InputEvent> {
        out.iter()
            .filter_map(|o| match o {
                Output::Emit(e) => Some(e.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn click_is_hold_to_hold() {
        let mut r = Rig::new();
        assert_eq!(r.buttons(&[South]), [click(true)]);
        assert!(r.buttons(&[South]).is_empty(), "no repeat while held");
        assert_eq!(r.buttons(&[]), [click(false)]);
    }

    #[test]
    fn two_buttons_same_click_refcounted() {
        let mut r = Rig::new();
        assert_eq!(r.buttons(&[South]), [click(true)]);
        assert!(r.buttons(&[South, RightTrigger]).is_empty());
        assert!(r.buttons(&[RightTrigger]).is_empty(), "still held by RT");
        assert_eq!(r.buttons(&[]), [click(false)]);
    }

    #[test]
    fn single_key_is_held_and_chord_is_tapped() {
        let mut r = Rig::new();
        assert_eq!(r.buttons(&[East]), [Output::KeyDown(VK_ESCAPE.0)]);
        assert_eq!(r.buttons(&[]), [Output::KeyUp(VK_ESCAPE.0)]);
        assert_eq!(r.buttons(&[Start]), [Output::KeyDown(VK_LWIN.0)]);
        assert_eq!(r.buttons(&[]), [Output::KeyUp(VK_LWIN.0)]);
        assert_eq!(
            r.buttons(&[LeftShoulder]),
            [Output::KeyChord {
                vks: vec![VK_CONTROL.0, VK_SHIFT.0, VK_TAB.0]
            }]
        );
        assert!(r.buttons(&[]).is_empty());
        assert_eq!(r.buttons(&[DpadUp]), [Output::KeyDown(VK_UP.0)]);
    }

    #[test]
    fn emit_bindings() {
        let mut r = Rig::new();
        assert_eq!(
            r.buttons(&[North]),
            [Output::Emit(InputEvent::ToggleKeyboard)]
        );
    }

    #[test]
    fn guide_emits_in_every_mode() {
        for mode in [Mode::Desktop, Mode::Navigate, Mode::Game, Mode::Paused] {
            let mut r = Rig::new();
            r.e.set_mode(mode);
            assert_eq!(
                r.buttons(&[Guide]),
                [Output::Emit(InputEvent::Guide)],
                "{mode:?}"
            );
            assert!(r.buttons(&[Guide]).is_empty());
            assert!(r.buttons(&[]).is_empty());
        }
    }

    #[test]
    fn guide_binding_is_ignored() {
        let mut s = InputSettings::default();
        s.bindings.insert(Guide, Action::LeftClick);
        let (mut e, w) = Engine::new(s);
        assert_eq!(w.len(), 1);
        let snap = PadSnapshot {
            buttons: [Guide].into_iter().collect(),
            ..Default::default()
        };
        assert_eq!(e.step(&snap, DT), [Output::Emit(InputEvent::Guide)]);
    }

    #[test]
    fn combo_volume_and_suppression() {
        let mut r = Rig::new();
        assert!(r.buttons(&[RightStick]).is_empty());
        assert_eq!(
            r.buttons(&[RightStick, DpadLeft]),
            [Output::Volume(VolumeOp::Down)],
            "DpadLeft's own Left-key binding must not fire"
        );
        assert!(r.buttons(&[RightStick]).is_empty(), "no KeyUp for Left");
        assert!(r.buttons(&[]).is_empty(), "RS used: no tap");
    }

    #[test]
    fn combo_chord() {
        let mut r = Rig::new();
        r.buttons(&[RightStick]);
        assert_eq!(
            r.buttons(&[RightStick, DpadDown]),
            [Output::KeyChord {
                vks: vec![VK_MENU.0, VK_TAB.0]
            }]
        );
    }

    #[test]
    fn unused_modifier_binding_taps_on_release() {
        let mut s = InputSettings::default();
        s.bindings.insert(RightStick, Action::MiddleClick);
        let mut r = Rig::with(s);
        assert!(r.buttons(&[RightStick]).is_empty());
        let out = r.buttons(&[]);
        assert_eq!(
            out,
            [
                Output::MouseButton {
                    button: MouseButton::Middle,
                    down: true
                },
                Output::MouseButton {
                    button: MouseButton::Middle,
                    down: false
                }
            ]
        );
    }

    #[test]
    fn game_mode_only_combos_and_guide() {
        let mut r = Rig::new();
        r.e.set_mode(Mode::Game);
        r.snap.right = (1.0, 0.0);
        r.snap.left = (0.0, 1.0);
        assert!(r.buttons(&[South]).is_empty());
        assert!(r.buttons(&[]).is_empty());
        r.buttons(&[RightStick]);
        assert_eq!(
            r.buttons(&[RightStick, DpadRight]),
            [Output::Volume(VolumeOp::Up)]
        );
    }

    #[test]
    fn paused_mode_only_guide() {
        let mut r = Rig::new();
        r.e.set_mode(Mode::Paused);
        r.snap.right = (1.0, 0.0);
        assert!(r.buttons(&[RightStick]).is_empty());
        assert!(r.buttons(&[RightStick, DpadRight]).is_empty());
        assert!(r.buttons(&[South]).is_empty());
    }

    #[test]
    fn disabled_desktop_acts_like_game() {
        let s = InputSettings {
            enabled: false,
            ..Default::default()
        };
        let mut r = Rig::with(s);
        r.snap.right = (1.0, 0.0);
        assert!(r.buttons(&[South]).is_empty());
        r.buttons(&[RightStick]);
        assert_eq!(
            r.buttons(&[RightStick, DpadRight]),
            [Output::Volume(VolumeOp::Up)]
        );
    }

    #[test]
    fn desktop_pointer_and_scroll_sticks() {
        let mut r = Rig::new();
        r.snap.right = (1.0, 0.0);
        r.snap.left = (0.0, -1.0);
        let mut dx = 0;
        let mut wheel = 0;
        for _ in 0..250 {
            for o in r.tick() {
                match o {
                    Output::MoveMouse { dx: x, dy } => {
                        assert_eq!(dy, 0);
                        dx += x;
                    }
                    Output::Wheel { v, h } => {
                        assert_eq!(h, 0);
                        wheel += v;
                    }
                    other => panic!("unexpected {other:?}"),
                }
            }
        }
        assert!((1399..=1400).contains(&dx), "{dx}");
        assert!(wheel > 1300, "12 notches/s up: {wheel}");
    }

    #[test]
    fn swapped_mouse_stick_and_pointer_scale() {
        let s = InputSettings {
            mouse_stick: Stick::Left,
            ..Default::default()
        };
        let mut r = Rig::with(s);
        r.e.set_pointer_scale(2.0);
        r.snap.left = (0.0, 1.0);
        let mut dy = 0;
        for _ in 0..250 {
            for o in r.tick() {
                if let Output::MoveMouse { dy: y, .. } = o {
                    dy += y;
                }
            }
        }
        assert!((2799..=2800).contains(&dy), "{dy}");
    }

    #[test]
    fn navigate_mode_events() {
        let mut r = Rig::new();
        r.e.set_mode(Mode::Navigate);
        r.tick(); // let nav repeat see neutral after the reset
        r.snap.right = (1.0, 0.0);
        assert_eq!(
            emits(&r.buttons(&[South])),
            [
                InputEvent::Nav(Nav::Accept),
                InputEvent::Tilt { x: 100, y: 0 }
            ]
        );
        assert_eq!(emits(&r.buttons(&[])), []);
        assert_eq!(emits(&r.buttons(&[East])), [InputEvent::Nav(Nav::Back)]);
        assert_eq!(emits(&r.buttons(&[Start])), [InputEvent::Nav(Nav::Menu)]);
        assert_eq!(emits(&r.buttons(&[West])), [InputEvent::Button(West)]);
        assert_eq!(
            emits(&r.buttons(&[RightTrigger])),
            [InputEvent::Button(RightTrigger)]
        );
        assert_eq!(emits(&r.buttons(&[DpadDown])), [InputEvent::Nav(Nav::Down)]);
        // No pointer movement in Navigate.
        assert!(
            r.buttons(&[])
                .iter()
                .all(|o| !matches!(o, Output::MoveMouse { .. }))
        );
    }

    #[test]
    fn navigate_right_stick_tilts_on_change_only() {
        let mut r = Rig::new();
        r.e.set_mode(Mode::Navigate);
        r.snap.right = (0.05, 0.0); // inside the deadzone
        assert_eq!(emits(&r.tick()), []);
        r.snap.right = (0.42, -0.61);
        assert_eq!(emits(&r.tick()), [InputEvent::Tilt { x: 40, y: -60 }]);
        r.snap.right = (0.41, -0.6); // same 5% step
        assert_eq!(emits(&r.tick()), []);
        r.snap.right = (0.0, 0.0);
        assert_eq!(emits(&r.tick()), [InputEvent::Tilt { x: 0, y: 0 }]);
        // Not outside Navigate.
        r.e.set_mode(Mode::Desktop);
        r.snap.right = (0.9, 0.0);
        assert!(emits(&r.tick()).is_empty());
    }

    #[test]
    fn navigate_left_stick_and_repeat() {
        let mut r = Rig::new();
        r.e.set_mode(Mode::Navigate);
        r.tick();
        r.snap.left = (0.0, -0.9);
        let mut ups = 0;
        for _ in 0..250 {
            ups += emits(&r.tick())
                .iter()
                .filter(|e| **e == InputEvent::Nav(Nav::Up))
                .count();
        }
        assert!((6..=7).contains(&ups), "{ups}");
    }

    #[test]
    fn navigate_combo_consumes_dpad() {
        let mut r = Rig::new();
        r.e.set_mode(Mode::Navigate);
        r.tick();
        assert!(r.buttons(&[RightStick]).is_empty());
        let out = r.buttons(&[RightStick, DpadLeft]);
        assert_eq!(out, [Output::Volume(VolumeOp::Down)]);
        for _ in 0..200 {
            assert!(r.tick().is_empty(), "consumed D-pad must not navigate");
        }
        // Unused RS releases as a Button event? It was used, so nothing.
        assert!(r.buttons(&[]).is_empty());
        // Unused RS tap -> Button(RightStick).
        r.buttons(&[RightStick]);
        assert_eq!(emits(&r.buttons(&[])), [InputEvent::Button(RightStick)]);
    }

    #[test]
    fn mode_switch_releases_holds_and_swallows_release() {
        let mut r = Rig::new();
        assert_eq!(r.buttons(&[South]), [click(true)]);
        assert_eq!(r.e.set_mode(Mode::Navigate), [click(false)]);
        assert!(r.e.set_mode(Mode::Navigate).is_empty(), "same mode: no-op");
        assert!(r.buttons(&[]).is_empty(), "South release must not Accept");
    }

    #[test]
    fn held_dpad_across_mode_switch_does_not_navigate() {
        let mut r = Rig::new();
        r.buttons(&[DpadDown]);
        r.e.set_mode(Mode::Navigate);
        for _ in 0..200 {
            assert!(r.tick().is_empty());
        }
        r.buttons(&[]);
        assert_eq!(emits(&r.buttons(&[DpadDown])), [InputEvent::Nav(Nav::Down)]);
    }

    #[test]
    fn settings_update_releases_and_recompiles() {
        let mut r = Rig::new();
        r.buttons(&[East]);
        let mut s = InputSettings::default();
        s.bindings.insert(East, Action::RightClick);
        s.combos = vec![Combo {
            hold: LeftShoulder,
            press: South,
            action: Action::OpenShell,
        }];
        let (out, w) = r.e.update_settings(s);
        assert!(w.is_empty());
        assert_eq!(out, [Output::KeyUp(VK_ESCAPE.0)]);
        assert!(r.buttons(&[]).is_empty());
        assert_eq!(
            r.buttons(&[East]),
            [Output::MouseButton {
                button: MouseButton::Right,
                down: true
            }]
        );
        r.buttons(&[]);
        r.buttons(&[LeftShoulder]);
        assert_eq!(
            emits(&r.buttons(&[LeftShoulder, South])),
            [InputEvent::OpenShell]
        );
    }

    #[test]
    fn release_all_on_shutdown() {
        let mut r = Rig::new();
        r.buttons(&[South, East]);
        let out = r.e.release_all();
        assert_eq!(out.len(), 2);
        assert!(out.contains(&click(false)));
        assert!(out.contains(&Output::KeyUp(VK_ESCAPE.0)));
    }

    #[test]
    fn multiple_pads_drive_together() {
        let mut a = PadSnapshot::default();
        a.buttons.insert(South);
        let b = PadSnapshot {
            right: (1.0, 0.0),
            ..Default::default()
        };
        let (mut e, _) = Engine::new(InputSettings::default());
        let out = e.step(&PadSnapshot::merge([&a, &b]), DT);
        assert_eq!(out[0], click(true));
        assert!(matches!(out[1], Output::MoveMouse { dx, .. } if dx > 0));
    }
}
