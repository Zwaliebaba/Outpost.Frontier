//! GameApp's input router (work package P4.11): the routing of
//! `PumpMessages` (`message_pump.cpp`) into the engine.
//!
//! Each frame starts with the message pump. It first hands out the mouse
//! events the last frame's `MouseFrameUpdate` queued (`MouseDispatchEvents`:
//! a move posts HUD event 5, `HudPostCommand(5, 0)`; a button or a wheel
//! notch goes through `KeyMapRouteMouseEvent`, which posts its event, 6 to
//! 13 or 4, in mode 2 and then the key map's commands bound to it), then
//! offers every key and character message to `KeyMapRouteInputMessage`: the
//! raw event (1 or 2) in mode 1, then the held keys and the active
//! accelerator groups' commands. A message the handlers take is neither
//! translated nor dispatched. The events reach the interface through the
//! HUD command dispatcher's Win3D input handler
//! ([`crate::hud_events::Handler::Win3DInput`]), behind the input focus and
//! the screens registered after it, as in the C++ client. The IME's result
//! characters go to the focused edit box (`GSendChar`, `IMEFocus::OnChar`)
//! and the window's focus changes to the boxes' focus manager
//! (`IMEFocus::OnSetFocus`, `OnKillFocus`). The frame then runs the
//! interface and ends with the mouse's frame update
//! ([`neuron_client::engine::Engine::frame_with_mouse`]).
//!
//! A left press no handler takes goes to the NeuroNet bar
//! (`NnMainButtonOnUnclaimedMouse(WM_LBUTTONDOWN)`), served by the client
//! as [`crate::client::ClientRequest::UnclaimedPress`]: in space mouse
//! flight's raw message, docked the bar's own click.
//!
//! In the base, walk mode ([`crate::base::walk_mode`]) sees the keys and the
//! mouse events first (`BaseWalkHandleKey`, `BaseWalkConsumeMouseEvent`).

use std::cell::RefCell;

use neuron_client::engine::Engine;
use neuron_client::input::keyboard::{KeyEvent, KeyEventKind};
use neuron_client::input::mouse::{MouseEvent, WHEEL_BUTTON};
use neuron_client::render::ff::device::Backend;
use neuron_client::text_input::ime::ImeContext;
use neuron_client::ui::services::HudRecord;
use neuron_client::ui::tree::Ui;
use neuron_client::window::WindowEvent;

use crate::hud_events::{self, HudEvents};
use crate::keymap::{self as key_map, KeyMap};

/// `VK_SHIFT`.
const VK_SHIFT: u32 = 0x10;
/// `VK_CONTROL`.
const VK_CONTROL: u32 = 0x11;
/// `VK_MENU`.
const VK_MENU: u32 = 0x12;
/// The strafe commands (`USER_MANEUVER_SLIDE_EVADE_LEFT` to `_DOWN`) whose
/// held state the maneuver bar reads at a strafe key's release.
const STRAFE_COMMANDS: [u32; 4] = [0x85, 0x86, 0x87, 0x88];

/// Where the router delivers: the interface and the edit boxes.
pub trait InputTarget {
    /// The interface the dispatcher's handlers act on.
    fn ui(&mut self) -> Option<&mut Ui>;
    /// After an event the handlers saw: an edit box whose text changed
    /// outside its window's call writes it into the window.
    fn input_done(&mut self) {}
    /// `GetKeyState`'s high bit of Shift (1), Ctrl (4) and Alt (0x10).
    fn modifiers(&self) -> u32;
    /// `GetKeyState(vk) < 0`; none down by default.
    fn key_down(&self, vk: u32) -> bool {
        let _ = vk;
        false
    }
    /// `IMEFocus::OnChar`: a unit for the focused edit box.
    fn ime_char(&mut self, unit: u16, ime: &mut dyn ImeContext) -> bool;
    /// `IMEFocus::OnSetFocus` (`gained`) or `OnKillFocus`.
    fn window_focus(&mut self, gained: bool, ime: &mut dyn ImeContext);
    /// `f` on the interface and the engine's particle system and sounds
    /// together, for a dispatch whose served requests act on both (the
    /// HUD's fire commands, decision O70); false without an interface. The
    /// default lends no effects.
    fn with_ui_and_fx(
        &mut self,
        f: &mut dyn FnMut(&mut Ui, &mut dyn crate::fx_host::FxHost),
    ) -> bool {
        match self.ui() {
            Some(ui) => {
                f(ui, &mut crate::fx_host::no_fx());
                true
            }
            None => false,
        }
    }
}

/// The engine's boxes use the IME context the engine was given (the same
/// window's as the router's, `Engine::set_ime_context`).
impl<B: Backend + 'static> InputTarget for Engine<B> {
    fn ui(&mut self) -> Option<&mut Ui> {
        self.ui_mut()
    }

    /// The interface taken out of the engine for the call
    /// ([`Engine::with_ui_taken`]), so the effects host, which borrows the
    /// whole engine, can stand beside it.
    fn with_ui_and_fx(
        &mut self,
        f: &mut dyn FnMut(&mut Ui, &mut dyn crate::fx_host::FxHost),
    ) -> bool {
        self.with_ui_taken(|ui, engine| {
            let mut fx = crate::fx_host::EngineHosts(engine.effects_host());
            f(ui, &mut fx);
        })
        .is_some()
    }

    fn input_done(&mut self) {
        self.apply_ime_texts();
    }

    fn key_down(&self, vk: u32) -> bool {
        crate::client::Interface::key_down(self, vk)
    }

    fn modifiers(&self) -> u32 {
        let down = |vk| crate::client::Interface::key_down(self, vk);
        let mut bits = 0;
        if down(VK_SHIFT) {
            bits = key_map::MOD_SHIFT;
        }
        if down(VK_CONTROL) {
            bits |= key_map::MOD_CONTROL;
        }
        if down(VK_MENU) {
            bits |= key_map::MOD_ALT;
        }
        bits
    }

    fn ime_char(&mut self, unit: u16, _ime: &mut dyn ImeContext) -> bool {
        Engine::ime_char(self, unit)
    }

    fn window_focus(&mut self, gained: bool, _ime: &mut dyn ImeContext) {
        self.ime_window_focus(gained);
    }
}

/// The key map's state the router reads and keeps: the key map with its
/// active groups, and the held keys (`GHeldKeys`: a key down's live
/// modifiers, lent to its key up).
pub struct KeyRoute<'a> {
    pub events: &'a RefCell<HudEvents>,
    pub keymap: &'a KeyMap,
    pub held: &'a mut Vec<(u32, u32)>,
}

/// The router of one pump.
pub struct GameRouter<'a> {
    target: &'a mut dyn InputTarget,
    ime: &'a mut dyn ImeContext,
    route: KeyRoute<'a>,
    cursor: (i32, i32),
    wheel: i32,
    /// Events and messages the handlers took.
    pub taken: usize,
    /// The client's server of the windows' requests (decision O70), run
    /// after each handler of a dispatch; none leaves them queued.
    serve: Option<&'a mut crate::client::ServeFx<'a>>,
}

/// `BindingMatchesState`: the command's state bits for the record's key
/// down or up, the repeat bit for an auto-repeat, then any modifiers with
/// the shift-ignore bit, else exactly the binding's.
fn binding_matches(state: u32, binding_modifiers: u32, record: &HudRecord) -> bool {
    let need = if record.down {
        key_map::STATE_KEY_DOWN
    } else {
        key_map::STATE_KEY_UP
    };
    if state & need == 0 {
        return false;
    }
    if record.repeat && state & key_map::STATE_REPEAT == 0 {
        return false;
    }
    if state & key_map::STATE_SHIFT_IGNORE != 0 {
        return true;
    }
    binding_modifiers == record.modifiers
}

impl<'a> GameRouter<'a> {
    /// A router into `target` with the window's IME and the key map's
    /// state, at the mouse's software cursor and frame wheel delta as the
    /// last frame update left them.
    pub fn new(
        target: &'a mut dyn InputTarget,
        ime: &'a mut dyn ImeContext,
        route: KeyRoute<'a>,
        cursor: (i32, i32),
        wheel: i32,
    ) -> Self {
        GameRouter {
            target,
            ime,
            route,
            cursor,
            wheel,
            taken: 0,
            serve: None,
        }
    }

    /// The router with the client's server of the windows' requests: what
    /// a handler asked of the client is served as soon as the handler
    /// returns (decision O70), as the reference's handler made the call
    /// inside it.
    #[must_use]
    pub fn serving(mut self, serve: &'a mut crate::client::ServeFx<'a>) -> Self {
        self.serve = Some(serve);
        self
    }

    /// `HudDispatchCommand(msg, mode)` on the interface.
    fn dispatch(&mut self, msg: u32, mode: i32) -> bool {
        let events = self.route.events;
        let taken = match self.serve.as_deref_mut() {
            None => self
                .target
                .ui()
                .is_some_and(|ui| hud_events::dispatch(ui, events, msg, mode)),
            Some(serve) => {
                let mut taken = false;
                self.target.with_ui_and_fx(&mut |ui, fx| {
                    let mut each = |ui: &mut Ui, request: Box<dyn std::any::Any>| {
                        serve(ui, Some(&mut *fx), request);
                    };
                    taken = hud_events::dispatch_serving(ui, events, msg, mode, Some(&mut each));
                });
                taken
            }
        };
        self.target.input_done();
        taken
    }

    /// Every binding of the active groups (newest first) on the record's
    /// key whose command's state matches dispatches the command in `mode`,
    /// until one is taken; the key is read again for every binding.
    /// `KeyMapIsCommandHeld` of the strafe commands (0x85 to 0x88), which
    /// the maneuver bar reads at a strafe key's release, taken before the
    /// key's or button's events: the keys' state (`GetKeyState`) and the
    /// mouse buttons as they are while the message is handled.
    fn sample_strafe_held(&mut self) {
        let buttons = self.target.ui().map_or(0, |ui| ui.services.mouse_buttons());
        let keymap = self.route.keymap;
        let target = &*self.target;
        let held = STRAFE_COMMANDS
            .map(|id| keymap.is_command_held(id, &|vk| target.key_down(vk), buttons));
        self.route.events.borrow_mut().strafe_held = held;
    }

    fn dispatch_bound_commands(&mut self, mode: i32) -> bool {
        let keymap = self.route.keymap;
        for &group in &keymap.active {
            let Some(group) = keymap.groups.get(group) else {
                continue;
            };
            for &command in &group.commands {
                let Some(command) = keymap.commands.get(command) else {
                    continue;
                };
                for binding in &command.bindings {
                    let record = self.route.events.borrow().record;
                    if binding.virtual_key.cast_unsigned() != record.key {
                        continue;
                    }
                    if !binding_matches(command.state, binding.modifiers, &record) {
                        continue;
                    }
                    if self.dispatch(command.nickname_id, mode) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// `MouseDispatchEvents` for one queued mouse event: a move posts
    /// event 5 (`HudPostCommand(5, 0)`: a cleared record with the live
    /// modifiers and the posted flag, mode 0); a button or a wheel notch
    /// goes to [`Self::route_mouse_button`]. A button past the wheel has no
    /// key and posts nothing.
    pub fn mouse_event(&mut self, event: MouseEvent) {
        let left_press = matches!(
            event,
            MouseEvent::Button {
                index: 0,
                down: true,
                ..
            }
        );
        let walk = std::rc::Rc::clone(&self.route.events.borrow().walk);
        if self
            .target
            .ui()
            .is_some_and(|ui| walk.borrow_mut().consume_mouse_event(left_press, ui))
        {
            return;
        }
        let modifiers = self.target.modifiers();
        let taken = match event {
            MouseEvent::Moved => {
                {
                    let mut events = self.route.events.borrow_mut();
                    events.record = HudRecord {
                        modifiers,
                        down: true,
                        ..HudRecord::default()
                    };
                    events.win3d.cursor = self.cursor;
                }
                self.dispatch(5, 0)
            }
            MouseEvent::Button {
                index,
                down,
                double_click,
            } if index <= WHEEL_BUTTON => {
                let taken = self.route_mouse_button(index, down, double_click, modifiers);
                if !taken && index == 0 && down {
                    self.unclaimed_press();
                }
                taken
            }
            MouseEvent::Button { .. } => false,
        };
        if taken {
            self.taken += 1;
        }
        if neuron_client::input::mouse::trace_enabled() {
            trace_routed(event, self.cursor, taken);
        }
    }

    /// `NnMainButtonOnUnclaimedMouse(WM_LBUTTONDOWN, 0, 0)`: the client's
    /// request, served at once; nothing without the client's server.
    fn unclaimed_press(&mut self) {
        let Some(serve) = self.serve.as_deref_mut() else {
            return;
        };
        self.target.with_ui_and_fx(&mut |ui, fx| {
            serve(
                ui,
                Some(&mut *fx),
                Box::new(crate::client::ClientRequest::UnclaimedPress),
            );
        });
    }

    /// `KeyMapRouteMouseEvent`: the button's record (key `-1 - index`, down,
    /// no repeat, the double click) with the live modifiers posts its event
    /// (4 for the wheel, else `6 + index`) in mode 2, then the commands bound
    /// to the key in mode 2.
    fn route_mouse_button(
        &mut self,
        index: u32,
        down: bool,
        double_click: bool,
        modifiers: u32,
    ) -> bool {
        let key = (-1 - index.cast_signed()).cast_unsigned();
        let kind = if index == WHEEL_BUTTON { 4 } else { 6 + index };
        {
            let mut events = self.route.events.borrow_mut();
            events.record = HudRecord {
                key,
                modifiers,
                down,
                ..HudRecord::default()
            };
            events.win3d = hud_events::Win3DInputState {
                cursor: self.cursor,
                wheel: self.wheel,
                double_click,
            };
        }
        self.sample_strafe_held();
        if self.dispatch(kind, 2) {
            return true;
        }
        self.dispatch_bound_commands(2)
    }

    /// `KeyMapRouteInputMessage`: a key or character message before
    /// translation; `true` when the handlers took it. The record gets the
    /// key (0 for a character), the auto-repeat, the key-down flag (always
    /// set for a character), the message with its `wParam` and `lParam`
    /// and the modifiers; the raw event (1 or 2) goes out in mode 1. A key
    /// other than Shift, Ctrl and Alt, not an auto-repeat, is held while
    /// down with its live modifiers, which its key up borrows; then the
    /// commands bound to the key, in mode 1. Alt's own key is always taken.
    pub fn key_event(&mut self, event: &KeyEvent) -> bool {
        let taken = self.walk_key(event) || self.route_key(event);
        if taken {
            self.taken += 1;
        }
        taken
    }

    /// `BaseWalkHandleKey`: a key of walk mode's.
    fn walk_key(&mut self, event: &KeyEvent) -> bool {
        let (walk, focus) = {
            let events = self.route.events.borrow();
            (
                std::rc::Rc::clone(&events.walk),
                events.input_focus().is_some(),
            )
        };
        self.target.ui().is_some_and(|ui| {
            walk.borrow_mut()
                .handle_key(event.message, event.wparam, ui, focus)
        })
    }

    fn route_key(&mut self, event: &KeyEvent) -> bool {
        let is_key = event.kind == KeyEventKind::Key;
        let kind = if is_key { 1 } else { 2 };
        let record = HudRecord {
            key: if is_key { event.key } else { 0 },
            modifiers: event.modifiers.0,
            message: event.message,
            wparam: event.wparam,
            lparam: event.lparam,
            down: !is_key || event.down,
            repeat: is_key && event.repeat,
        };
        self.route.events.borrow_mut().record = record;
        self.sample_strafe_held();
        if self.dispatch(kind, 1) {
            return true;
        }
        if record.key != 0 {
            let live = record.modifiers;
            let mut restore = false;
            let key = record.key;
            if is_key && key != VK_SHIFT && key != VK_CONTROL && key != VK_MENU && !record.repeat {
                if record.down {
                    self.route.held.push((key, live));
                } else {
                    let mut lent = None;
                    self.route.held.retain(|&(k, m)| {
                        if k != 0 && k == key {
                            lent = Some(m);
                            false
                        } else {
                            true
                        }
                    });
                    if let Some(m) = lent {
                        self.route.events.borrow_mut().record.modifiers = m;
                        restore = true;
                    }
                }
            }
            if self.route.events.borrow().record.key != 0 && self.dispatch_bound_commands(1) {
                return true;
            }
            if restore {
                self.route.events.borrow_mut().record.modifiers = live;
            }
        }
        is_key && event.wparam == VK_MENU
    }

    /// `GSendChar`: a unit of the IME's result string.
    pub fn ime_char(&mut self, unit: u16) {
        self.target.ime_char(unit, self.ime);
    }

    /// The window events the edit boxes follow: the keyboard focus.
    pub fn window_event(&mut self, event: &WindowEvent) {
        if let WindowEvent::FocusGained | WindowEvent::FocusLost = event {
            let walk = std::rc::Rc::clone(&self.route.events.borrow().walk);
            if let Some(ui) = self.target.ui() {
                walk.borrow_mut()
                    .window_focus(*event == WindowEvent::FocusGained, ui);
            }
        }
        match event {
            WindowEvent::FocusGained => self.target.window_focus(true, self.ime),
            WindowEvent::FocusLost => self.target.window_focus(false, self.ime),
            WindowEvent::Mouse(e) => self.mouse_event(*e),
            WindowEvent::ImeChar(unit) => self.ime_char(*unit),
            _ => {}
        }
    }
}

/// Prints the first mouse events routed to the HUD dispatcher: the event,
/// the cursor and whether a handler took it.
fn trace_routed(event: MouseEvent, cursor: (i32, i32), taken: bool) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static LEFT: AtomicU32 = AtomicU32::new(64);
    if LEFT
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
        .is_ok()
    {
        println!("mouse-trace: routed {event:?} at {cursor:?} taken={taken}");
    }
}

#[cfg(windows)]
impl neuron_client::platform::window::InputRouter for GameRouter<'_> {
    fn mouse_event(&mut self, event: MouseEvent) {
        GameRouter::mouse_event(self, event);
    }

    fn key_event(&mut self, event: &KeyEvent) -> bool {
        GameRouter::key_event(self, event)
    }

    fn ime_char(&mut self, unit: u16) {
        GameRouter::ime_char(self, unit);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud_events::Handler;
    use crate::keymap::{KeyBinding, KeyCmd, KeyMapGroup};
    use neuron_client::input::keyboard::{Modifiers, WM_CHAR, WM_KEYDOWN, WM_KEYUP};
    use neuron_client::text_input::ime::NoIme;
    use neuron_client::ui::widescreen::Surface;

    /// A target with an interface, recording the IME's characters and the
    /// window's focus, at fixed modifiers.
    struct Target {
        ui: Ui,
        modifiers: u32,
        chars: Vec<u16>,
        focus: Vec<bool>,
        /// The keys `GetKeyState` finds down.
        down: Vec<u32>,
    }

    impl Target {
        fn new() -> Self {
            Target {
                ui: Ui::new(Surface::new(1024, 768)),
                modifiers: 0,
                chars: Vec::new(),
                focus: Vec::new(),
                down: Vec::new(),
            }
        }
    }

    impl InputTarget for Target {
        fn ui(&mut self) -> Option<&mut Ui> {
            Some(&mut self.ui)
        }
        fn modifiers(&self) -> u32 {
            self.modifiers
        }
        fn key_down(&self, vk: u32) -> bool {
            self.down.contains(&vk)
        }
        fn ime_char(&mut self, unit: u16, _: &mut dyn ImeContext) -> bool {
            self.chars.push(unit);
            true
        }
        fn window_focus(&mut self, gained: bool, _: &mut dyn ImeContext) {
            self.focus.push(gained);
        }
    }

    /// A key map with one active group binding `USER_CANCEL` (0xf) to
    /// Escape, key down, no modifiers.
    fn keymap() -> KeyMap {
        let mut map = KeyMap::new();
        map.commands.push(KeyCmd {
            nickname_id: hud_events::EVENT_CANCEL,
            bindings: vec![KeyBinding {
                virtual_key: 0x1b,
                modifiers: 0,
            }],
            ..KeyCmd::default()
        });
        map.groups.push(KeyMapGroup {
            nickname: b"G".to_vec(),
            commands: vec![0],
        });
        map.active.push(0);
        map
    }

    /// A window that every ray hits and that asks the client for its
    /// button's index on each mouse event.
    struct Asker;

    impl neuron_client::ui::tree::Widget for Asker {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
        fn hit_test(
            &mut self,
            _: &mut Ui,
            _: neuron_client::ui::tree::NodeId,
            _: neuron_core::math::Vector,
        ) -> bool {
            true
        }
        fn mouse_event(
            &mut self,
            ui: &mut Ui,
            _: neuron_client::ui::tree::NodeId,
            event: neuron_client::ui::message::MouseButton,
        ) -> bool {
            ui.request(event.field1());
            true
        }
    }

    /// Decision O70: what a window asks of the client in a dispatch is
    /// served as its handler returns, before the router's next event.
    #[test]
    fn a_windows_request_is_served_when_its_handler_returns() {
        let events = RefCell::new(HudEvents::with_static_handlers());
        let map = KeyMap::new();
        let mut held = Vec::new();
        let mut target = Target::new();
        target
            .ui
            .create(
                Box::new(Asker),
                None,
                None,
                &mut neuron_client::ui::tree::Payload::None,
            )
            .expect("made");
        let mut ime = NoIme;
        let route = KeyRoute {
            events: &events,
            keymap: &map,
            held: &mut held,
        };
        let served = RefCell::new(Vec::new());
        let mut serve = |ui: &mut Ui,
                         _: Option<&mut dyn crate::fx_host::FxHost>,
                         request: Box<dyn std::any::Any>| {
            let pending = ui.pending_requests();
            served
                .borrow_mut()
                .push((*request.downcast::<i32>().expect("the test's"), pending));
        };
        let mut router =
            GameRouter::new(&mut target, &mut ime, route, (12, 34), 0).serving(&mut serve);
        for down in [true, false] {
            router.mouse_event(MouseEvent::Button {
                index: 0,
                down,
                double_click: false,
            });
        }
        let served = served.into_inner();
        assert!(!served.is_empty(), "the window was asked");
        assert!(
            served.iter().all(|&(_, pending)| pending == 0),
            "{served:?}"
        );
        assert_eq!(target.ui.pending_requests(), 0);
    }

    #[test]
    fn mouse_events_post_the_win3d_events_with_their_records() {
        let events = RefCell::new(HudEvents::with_static_handlers());
        let map = KeyMap::new();
        let mut held = Vec::new();
        let mut target = Target::new();
        target.modifiers = key_map::MOD_SHIFT;
        let mut ime = NoIme;
        let route = KeyRoute {
            events: &events,
            keymap: &map,
            held: &mut held,
        };
        let mut router = GameRouter::new(&mut target, &mut ime, route, (12, 34), -2);
        router.mouse_event(MouseEvent::Moved);
        {
            let e = events.borrow();
            assert_eq!(e.win3d.cursor, (12, 34));
            assert!(e.record.down);
            assert_eq!(e.record.modifiers, key_map::MOD_SHIFT);
        }
        router.mouse_event(MouseEvent::Button {
            index: 1,
            down: true,
            double_click: true,
        });
        {
            let e = events.borrow();
            assert_eq!(e.record.key, (-2_i32).cast_unsigned());
            assert!(e.win3d.double_click);
            assert_eq!(e.win3d.wheel, -2);
        }
        // A button past the wheel has no key and changes nothing.
        router.mouse_event(MouseEvent::Button {
            index: 9,
            down: false,
            double_click: false,
        });
        assert!(events.borrow().record.down);
        // Nothing on an empty interface takes them.
        assert_eq!(router.taken, 0);
        router.ime_char(0x3042);
        router.window_event(&WindowEvent::FocusLost);
        router.window_event(&WindowEvent::FocusGained);
        assert_eq!(target.chars, [0x3042]);
        assert_eq!(target.focus, [false, true]);
    }

    #[test]
    fn keys_go_raw_then_to_their_commands_and_alt_is_taken() {
        let events = RefCell::new(HudEvents::with_static_handlers());
        let map = keymap();
        let mut held = Vec::new();
        let mut target = Target::new();
        let mut ime = NoIme;
        // A window on the cancel stack: an unclaimed USER_CANCEL key down
        // in mode 1 closes it, so Escape's command counts as taken.
        let window = target.ui.alloc(None);
        events.borrow_mut().push_cancel(window, 0);
        {
            let route = KeyRoute {
                events: &events,
                keymap: &map,
                held: &mut held,
            };
            let mut router = GameRouter::new(&mut target, &mut ime, route, (0, 0), 0);
            let escape =
                KeyEvent::from_message(WM_KEYDOWN, 0x1b, 0x0001_0001, Modifiers::NONE).unwrap();
            assert!(router.key_event(&escape));
            assert!(events.borrow().cancel_stack().is_empty());
            // The key down was held with its modifiers before the command.
            let ch = KeyEvent::from_message(WM_CHAR, 0x61, 0x001e_0001, Modifiers::NONE).unwrap();
            assert!(!router.key_event(&ch));
            assert_eq!(events.borrow().record.key, 0);
            assert!(events.borrow().record.down);
            let alt =
                KeyEvent::from_message(WM_KEYDOWN, VK_MENU, 0x0038_0001, Modifiers::ALT).unwrap();
            assert!(router.key_event(&alt));
            assert_eq!(router.taken, 2);
        }
        assert_eq!(held, [(0x1b, 0)]);
        // The key up lends the held modifiers and unholds it.
        let route = KeyRoute {
            events: &events,
            keymap: &map,
            held: &mut held,
        };
        let mut router = GameRouter::new(&mut target, &mut ime, route, (0, 0), 0);
        let up = KeyEvent::from_message(WM_KEYUP, 0x1b, 0xc001_0001, Modifiers::SHIFT).unwrap();
        assert!(!router.key_event(&up));
        assert_eq!(events.borrow().record.modifiers, Modifiers::SHIFT.0);
        assert!(held.is_empty());
    }

    /// Before a key's events the router samples the strafe commands' held
    /// state (`KeyMapIsCommandHeld(0x85..0x88)`) for the maneuver bar: at
    /// A's release with D still down, only D's command is held.
    #[test]
    fn a_key_samples_the_strafe_commands_held() {
        assert_eq!(
            STRAFE_COMMANDS.map(crate::keymap::nickname),
            [
                "USER_MANEUVER_SLIDE_EVADE_LEFT",
                "USER_MANEUVER_SLIDE_EVADE_RIGHT",
                "USER_MANEUVER_SLIDE_EVADE_UP",
                "USER_MANEUVER_SLIDE_EVADE_DOWN",
            ]
        );
        let events = RefCell::new(HudEvents::with_static_handlers());
        let mut map = KeyMap::new();
        for (id, key) in [(0x85, u32::from(b'A')), (0x86, u32::from(b'D'))] {
            map.commands.push(KeyCmd {
                nickname_id: id,
                bindings: vec![KeyBinding {
                    virtual_key: key.cast_signed(),
                    modifiers: 0,
                }],
                ..KeyCmd::default()
            });
        }
        let mut held = Vec::new();
        let mut target = Target::new();
        target.down = vec![u32::from(b'D')];
        let mut ime = NoIme;
        let route = KeyRoute {
            events: &events,
            keymap: &map,
            held: &mut held,
        };
        let mut router = GameRouter::new(&mut target, &mut ime, route, (0, 0), 0);
        let up = KeyEvent::from_message(WM_KEYUP, u32::from(b'A'), 0xc01e_0001, Modifiers::NONE)
            .unwrap();
        let _ = router.key_event(&up);
        assert_eq!(events.borrow().strafe_held, [false, true, false, false]);
    }

    #[test]
    fn the_input_focus_alone_gets_a_key() {
        let mut events = HudEvents::with_static_handlers();
        let focus = Ui::new(Surface::new(8, 8)).alloc(None);
        events.push_input_focus(focus);
        assert_eq!(events.handlers(1, 1), Vec::<Handler>::new());
        assert_eq!(
            events.handlers(5, 0),
            [Handler::GameflowHotspot, Handler::Win3DInput]
        );
    }

    #[test]
    fn bindings_match_the_reference_state() {
        let down = HudRecord {
            down: true,
            modifiers: 4,
            ..HudRecord::default()
        };
        assert!(binding_matches(key_map::STATE_KEY_DOWN, 4, &down));
        assert!(!binding_matches(key_map::STATE_KEY_DOWN, 0, &down));
        assert!(binding_matches(
            key_map::STATE_KEY_DOWN | key_map::STATE_SHIFT_IGNORE,
            0,
            &down
        ));
        assert!(!binding_matches(key_map::STATE_KEY_UP, 4, &down));
        let repeat = HudRecord {
            repeat: true,
            ..down
        };
        assert!(!binding_matches(key_map::STATE_KEY_DOWN, 4, &repeat));
        assert!(binding_matches(
            key_map::STATE_KEY_DOWN | key_map::STATE_REPEAT,
            4,
            &repeat
        ));
    }

    /// `MouseDispatchEvents`: a left press no handler takes goes to the
    /// NeuroNet bar (`NnMainButtonOnUnclaimedMouse`), as the client's
    /// request; a taken press, a release and another button do not.
    #[test]
    fn an_unclaimed_left_press_asks_the_client() {
        let events = RefCell::new(HudEvents::with_static_handlers());
        let map = KeyMap::new();
        let mut held = Vec::new();
        let mut target = Target::new();
        let mut ime = NoIme;
        let route = KeyRoute {
            events: &events,
            keymap: &map,
            held: &mut held,
        };
        let served = RefCell::new(Vec::new());
        let mut serve = |_: &mut Ui,
                         _: Option<&mut dyn crate::fx_host::FxHost>,
                         request: Box<dyn std::any::Any>| {
            if let Ok(r) = request.downcast::<crate::client::ClientRequest>() {
                served.borrow_mut().push(*r);
            }
        };
        let mut router =
            GameRouter::new(&mut target, &mut ime, route, (12, 34), 0).serving(&mut serve);
        for (index, down) in [(0, true), (0, false), (1, true), (2, true)] {
            router.mouse_event(MouseEvent::Button {
                index,
                down,
                double_click: false,
            });
        }
        assert_eq!(
            served.into_inner(),
            [crate::client::ClientRequest::UnclaimedPress]
        );
        // A window that takes the press keeps it from the bar.
        let served = RefCell::new(Vec::new());
        let mut serve = |_: &mut Ui,
                         _: Option<&mut dyn crate::fx_host::FxHost>,
                         request: Box<dyn std::any::Any>| {
            if let Ok(r) = request.downcast::<crate::client::ClientRequest>() {
                served.borrow_mut().push(*r);
            }
        };
        let mut target = Target::new();
        target
            .ui
            .create(
                Box::new(Asker),
                None,
                None,
                &mut neuron_client::ui::tree::Payload::None,
            )
            .expect("made");
        let mut held = Vec::new();
        let route = KeyRoute {
            events: &events,
            keymap: &map,
            held: &mut held,
        };
        let mut router =
            GameRouter::new(&mut target, &mut ime, route, (12, 34), 0).serving(&mut serve);
        router.mouse_event(MouseEvent::Button {
            index: 0,
            down: true,
            double_click: false,
        });
        assert!(served.into_inner().is_empty());
    }
}
