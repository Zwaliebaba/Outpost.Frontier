//! The HUD command dispatcher's event registry (`hud_command_dispatch.cpp`,
//! `event_handler.h`): the `Event::Handler` faces registered per key-map
//! event id, the input focus that alone receives mode-1 events, and the
//! event record the handlers read.
//!
//! The screens register through the interface's services
//! (`ui.services.register_event`, `Event::Handler::RegisterEvent`): the
//! client's context ([`crate::client::ClientContext`]) wraps the services it
//! is given in [`EventServices`], which keeps the registrations in the
//! context's [`HudEvents`]. [`dispatch`] is `HudDispatchCommand`: the
//! handlers of an event, newest first, until one takes it.
//!
//! The cancel stack (`HudPushCancelHandler`, `HudRemoveCancelHandler`)
//! holds the windows that close on a `USER_CANCEL` no handler takes: mode 1
//! pops the newest and sends it 0x10.
//!
//! The main command handler (`main_command_handler.cpp`,
//! `FMainCommandHandler`), which a static constructor registers before
//! anything else, is [`Handler::MainCommand`]: [`HudEvents::with_static_handlers`]
//! registers its five events, and its `OnEvent` reads and writes the
//! client's state through [`MainCommandState`]. Not here yet (D1113): the
//! other static handler, the Win3D input handler (`win3d.cpp`, events 1, 2
//! and 4 to 13).

use std::cell::RefCell;
use std::rc::Rc;

use neuron_client::ui::controls::rich_text_edit::RichTextEditWin;
use neuron_client::ui::services::{HudRecord, ImeBox, MontageTile, SystemCursor, UiServices};
use neuron_client::ui::tree::{NodeId, Ui};

use crate::intro::char_select_single::PageCharacterSelectSingle;
use crate::intro::options::PageOptions;
use crate::intro::type_select::TypeSelect;
use crate::neuronet::commodity_by_base::NnCommodityByBase;
use crate::neuronet::confirm::NnConfirm;
use crate::neuronet::error::NnError;
use crate::neuronet::exit::NnExit;
use crate::neuronet::mission_vendor::NnMissionVendor;
use crate::neuronet::news::NnNews;
use crate::neuronet::pause::{NnPause, PauseInput};
use crate::neuronet::prompt::NnPrompt;
use crate::neuronet::repair::NnRepair;

/// `USER_CANCEL`'s event id.
pub const EVENT_CANCEL: u32 = 0xf;

/// What the cancel stack's window is sent when a `USER_CANCEL` pops it.
pub const EVENT_CANCEL_CLOSE: u32 = 0x10;

/// `USER_PAUSE`.
pub const USER_PAUSE: u32 = 0x14;
/// `USER_RESET`.
pub const USER_RESET: u32 = 0x15;
/// `USER_FULLSCREEN`.
pub const USER_FULLSCREEN: u32 = 0x17;
/// `USER_EXIT_GAME`.
pub const USER_EXIT_GAME: u32 = 0xc5;
/// `USER_SCREEN_SHOT`.
pub const USER_SCREEN_SHOT: u32 = 0xcb;

/// The main command handler's events, in the order its constructor
/// registers them.
pub const MAIN_COMMAND_EVENTS: [u32; 5] = [
    USER_EXIT_GAME,
    USER_PAUSE,
    USER_RESET,
    USER_FULLSCREEN,
    USER_SCREEN_SHOT,
];

/// What the main command handler reads of the client and writes back: the
/// client sets the pause's gates and input before it dispatches, and takes
/// the quit request after.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MainCommandState {
    /// `NnPauseOpen`'s gates are open: no NeuroNet screen, the server tick
    /// not held, no location in transition, and with the cursor drawn a
    /// docked player or a player object.
    pub pause_gates_open: bool,
    /// What the pause menu's `Create` reads.
    pub pause: PauseInput,
    /// `G_bClientQuitRequested` set by `USER_EXIT_GAME`.
    pub quit_requested: bool,
    /// `USER_SCREEN_SHOT`s taken, which take no screenshot (D1250).
    pub screen_shots: u32,
}

/// `WM_KEYDOWN`.
pub const WM_KEYDOWN: u32 = 0x100;
/// `WM_KEYUP`.
pub const WM_KEYUP: u32 = 0x101;

/// The registry (`G_HudCmdRegistryPtr`), the input focus
/// (`G_HudCmdMode1Filter`, `G_HudCmdFocusStack`) and the event record
/// (`G_HudCmdRecord`).
#[derive(Clone, Debug, Default)]
pub struct HudEvents {
    /// `(event id, handler)`, ordered by the id as a signed number, equal
    /// ids in registration order (the C++'s multimap).
    registry: Vec<(u32, Handler)>,
    /// The handler that alone receives mode-1 events.
    focus: Option<NodeId>,
    /// The foci pushed aside, oldest first.
    focus_stack: Vec<NodeId>,
    /// The cancel stack (`G_HudCmdCancelNodes`), oldest first.
    cancel: Vec<NodeId>,
    /// `HudCommandRecord()`: what the handler of an event reads.
    pub record: HudRecord,
    /// The HUD camera's event face's state, shared with the space state's
    /// controller ([`crate::hud_camera`]).
    pub camera: crate::hud_camera::SharedHudCamera,
    /// The main command handler's state.
    pub main: MainCommandState,
}

/// A registered `Event::Handler` face: a window's, or the HUD camera's
/// (`FHudCamera`'s face at +0xf8), which is no window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    Node(NodeId),
    HudCamera,
    /// `FMainCommandHandler` (`main_command_handler.cpp`).
    MainCommand,
}

impl PartialEq<NodeId> for Handler {
    fn eq(&self, other: &NodeId) -> bool {
        *self == Handler::Node(*other)
    }
}

impl HudEvents {
    /// The registry as the C++ client starts: the main command handler's
    /// static constructor registers its events.
    #[must_use]
    pub fn with_static_handlers() -> Self {
        let mut events = Self::default();
        for msg in MAIN_COMMAND_EVENTS {
            events.register_handler(Handler::MainCommand, msg);
        }
        events
    }

    /// `HudRegisterCommandHandler(handler, msg)`: after every entry whose id
    /// is not above `msg` (signed); the same pair may be registered twice.
    pub fn register(&mut self, handler: NodeId, msg: u32) {
        self.register_handler(Handler::Node(handler), msg);
    }

    /// [`Self::register`] for any face.
    pub fn register_handler(&mut self, handler: Handler, msg: u32) {
        let at = self
            .registry
            .iter()
            .position(|&(m, _)| m.cast_signed() > msg.cast_signed())
            .unwrap_or(self.registry.len());
        self.registry.insert(at, (msg, handler));
    }

    /// `HudUnregisterCommand(handler, msg)`: every entry of the pair.
    pub fn unregister(&mut self, handler: NodeId, msg: u32) {
        self.registry
            .retain(|&(m, h)| m != msg || h != Handler::Node(handler));
    }

    /// `HudUnregisterCommandHandler(handler)`: every entry of the handler.
    pub fn unregister_all(&mut self, handler: NodeId) {
        self.unregister_handler(Handler::Node(handler));
    }

    /// [`Self::unregister_all`] for any face.
    pub fn unregister_handler(&mut self, handler: Handler) {
        self.registry.retain(|&(_, h)| h != handler);
    }

    /// `HudGetInputFocus`.
    #[must_use]
    pub fn input_focus(&self) -> Option<NodeId> {
        self.focus
    }

    /// `HudPushInputFocus(handler)`: the current focus pushed aside.
    pub fn push_input_focus(&mut self, handler: NodeId) {
        if let Some(current) = self.focus {
            self.focus_stack.push(current);
        }
        self.focus = Some(handler);
    }

    /// `HudPopInputFocus(handler)`: the focus back to the last one pushed
    /// aside when the handler has it, else its first entry of the stack
    /// dropped.
    pub fn pop_input_focus(&mut self, handler: NodeId) {
        if self.focus == Some(handler) {
            self.focus = self.focus_stack.pop();
        } else if let Some(at) = self.focus_stack.iter().position(|&h| h == handler) {
            self.focus_stack.remove(at);
        }
    }

    /// `HudRemoveCancelHandler(handler, skip)`: the handler's entries
    /// after its first `skip` unlinked.
    pub fn remove_cancel(&mut self, handler: NodeId, skip: u32) {
        let mut skip = skip;
        self.cancel.retain(|&h| {
            if h != handler {
                return true;
            }
            if skip != 0 {
                skip -= 1;
                return true;
            }
            false
        });
    }

    /// `HudPushCancelHandler(handler, skip)`: [`Self::remove_cancel`], then
    /// the handler on top.
    pub fn push_cancel(&mut self, handler: NodeId, skip: u32) {
        self.remove_cancel(handler, skip);
        self.cancel.push(handler);
    }

    /// The cancel stack, oldest first.
    #[must_use]
    pub fn cancel_stack(&self) -> &[NodeId] {
        &self.cancel
    }

    /// The handlers `HudDispatchCommand(msg, mode)` calls, in registry
    /// order (it calls them last first); in mode 1 only the input focus,
    /// when there is one.
    #[must_use]
    pub fn handlers(&self, msg: u32, mode: i32) -> Vec<Handler> {
        self.registry
            .iter()
            .filter(|&&(m, h)| {
                m == msg && (mode != 1 || self.focus.is_none_or(|f| Handler::Node(f) == h))
            })
            .map(|&(_, h)| h)
            .collect()
    }

    /// No handler is registered (`G_HudCmdRegistryPtr` is null once the
    /// last handler unregistered all its events, or before the first).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.registry.is_empty()
    }
}

/// `Event::Handler::OnEvent` (slot 0) of the handler at `node`: the HUD's
/// elements' ([`crate::hud::on_event`]), the ported screens' and the
/// rich-text edit box's; false for any other node.
fn on_event(ui: &mut Ui, node: NodeId, msg: u32, record: &HudRecord) -> bool {
    if let Some(taken) = crate::hud::on_event(ui, node, msg, record) {
        return taken;
    }
    if ui.widget::<TypeSelect>(node).is_some() {
        return TypeSelect::on_event(ui, msg);
    }
    if ui.widget::<NnConfirm>(node).is_some() {
        return crate::neuronet::confirm::on_event(ui, node, msg);
    }
    if ui.widget::<NnPause>(node).is_some() {
        return crate::neuronet::pause::on_event(ui, node, msg);
    }
    if ui.widget::<NnExit>(node).is_some() {
        // A quit's `DestroyWindow` is the owner's (D1191).
        return crate::neuronet::exit::on_event(ui, node, msg).is_some();
    }
    if ui.widget::<NnError>(node).is_some() {
        return crate::neuronet::error::on_event(ui, node, msg);
    }
    if ui
        .widget::<crate::neuronet::offer_dialog::NnOfferDialog>(node)
        .is_some()
    {
        return crate::neuronet::offer_dialog::on_event(ui, node, msg);
    }
    if ui.widget::<NnPrompt>(node).is_some() {
        return crate::neuronet::prompt::on_event(ui, node, msg).is_some();
    }
    if let Some(page) = ui.widget_mut::<PageCharacterSelectSingle>(node) {
        return page.on_event(msg);
    }
    if let Some(page) = ui.widget_mut::<PageOptions>(node) {
        return page.on_event(msg);
    }
    if ui.widget::<NnRepair>(node).is_some() {
        return crate::neuronet::repair::on_event(ui, node, msg);
    }
    if ui.widget::<NnNews>(node).is_some() {
        return crate::neuronet::news::on_event(ui, node, msg);
    }
    if ui.widget::<NnMissionVendor>(node).is_some() {
        return crate::neuronet::mission_vendor::on_event(ui, node, msg);
    }
    if ui
        .widget::<crate::neuronet::scanner::NnScanner>(node)
        .is_some()
    {
        let blocked = crate::hud::contact_list::mouse_pick_blocked(ui);
        return crate::neuronet::scanner::on_event(ui, node, msg, blocked);
    }
    if ui.widget::<NnCommodityByBase>(node).is_some() {
        let blocked = crate::neuronet::commodity_by_base::mouse_pick_blocked(ui, node);
        return crate::neuronet::commodity_by_base::on_event(ui, node, msg, blocked);
    }
    ui.with_widget(node, false, |w, ui| {
        w.as_any_mut()
            .downcast_mut::<RichTextEditWin>()
            .is_some_and(|edit| edit.on_event(ui, node, msg, record))
    })
}

/// `FMainCommandHandler::OnEvent`: `USER_PAUSE` opens the pause menu
/// (`NnPauseOpen`, behind its gates) and is taken either way; `USER_RESET`
/// is taken; `USER_EXIT_GAME` requests the client's quit; `USER_SCREEN_SHOT`
/// is taken (no screenshot, D1250); `USER_FULLSCREEN` and anything else are
/// not.
fn main_command_on_event(ui: &mut Ui, events: &RefCell<HudEvents>, msg: u32) -> bool {
    match msg {
        USER_PAUSE => {
            let main = events.borrow().main;
            if main.pause_gates_open {
                let _ = crate::neuronet::pause::open(ui, main.pause);
            }
            true
        }
        USER_RESET => true,
        USER_EXIT_GAME => {
            events.borrow_mut().main.quit_requested = true;
            true
        }
        USER_SCREEN_SHOT => {
            events.borrow_mut().main.screen_shots += 1;
            true
        }
        _ => false,
    }
}

/// `HudDispatchCommand(msg, mode)`: false without a registered handler;
/// else the event's handlers, the last registered first, until one takes
/// it. A mode-1 `USER_CANCEL` key down that none takes, with a window on
/// the cancel stack, pops the newest and sends it 0x10 (`OnEvent`, its
/// answer ignored), and counts as taken.
pub fn dispatch(ui: &mut Ui, events: &RefCell<HudEvents>, msg: u32, mode: i32) -> bool {
    let (handlers, record) = {
        let events = events.borrow();
        if events.is_empty() {
            return false;
        }
        (events.handlers(msg, mode), events.record)
    };
    if handlers.into_iter().rev().any(|handler| match handler {
        Handler::Node(node) => on_event(ui, node, msg, &record),
        Handler::HudCamera => {
            let camera = std::rc::Rc::clone(&events.borrow().camera);
            let mut camera = camera.borrow_mut();
            crate::hud_camera::on_event(ui, &mut camera, msg, &record)
        }
        Handler::MainCommand => main_command_on_event(ui, events, msg),
    }) {
        return true;
    }
    if mode != 1 || msg != EVENT_CANCEL || !record.down {
        return false;
    }
    let Some(cancelled) = events.borrow_mut().cancel.pop() else {
        return false;
    };
    let _ = on_event(ui, cancelled, EVENT_CANCEL_CLOSE, &record);
    true
}

/// The services the context installs on its interface: the given ones,
/// but the input focus and the event registrations, which go to the
/// context's [`HudEvents`].
pub struct EventServices {
    /// The services the interface had.
    pub inner: Box<dyn UiServices>,
    /// The context's registry.
    pub events: Rc<RefCell<HudEvents>>,
}

impl UiServices for EventServices {
    fn find_ui_sound_slot(&mut self, name: &[u8]) -> i32 {
        self.inner.find_ui_sound_slot(name)
    }
    fn play_or_rewind_ui_sound_slot(&mut self, slot: u32) {
        self.inner.play_or_rewind_ui_sound_slot(slot);
    }
    fn play_ui_sound_slot(&mut self, slot: u32) {
        self.inner.play_ui_sound_slot(slot);
    }
    fn play_ui_sound_slot_flag1(&mut self, slot: u32) {
        self.inner.play_ui_sound_slot_flag1(slot);
    }
    fn stop_ui_sound_slot(&mut self, slot: u32) {
        self.inner.stop_ui_sound_slot(slot);
    }
    fn play_ui_rollover_sound(&mut self) {
        self.inner.play_ui_rollover_sound();
    }
    fn play_sound_arch(&mut self, name: &[u8]) {
        self.inner.play_sound_arch(name);
    }
    fn post_command(&mut self, command: u32) {
        self.inner.post_command(command);
    }
    fn montage_tile(&mut self, path: &[u8]) -> Option<MontageTile> {
        self.inner.montage_tile(path)
    }
    fn perf_option(&mut self, name: &[u8]) -> f32 {
        self.inner.perf_option(name)
    }
    fn key_binding_name(&mut self, command: i32) -> Option<Vec<u16>> {
        self.inner.key_binding_name(command)
    }
    fn set_system_cursor(&mut self, cursor: SystemCursor) {
        self.inner.set_system_cursor(cursor);
    }
    fn skip_local_server_tick(&mut self) -> bool {
        self.inner.skip_local_server_tick()
    }
    fn mouse_buttons(&mut self) -> u32 {
        self.inner.mouse_buttons()
    }
    fn letterbox_visible(&mut self) -> bool {
        self.inner.letterbox_visible()
    }
    fn intro_environment(&mut self) -> bool {
        self.inner.intro_environment()
    }
    fn player_ship(&mut self) -> bool {
        self.inner.player_ship()
    }
    fn game_option(&mut self, index: u32) -> i32 {
        self.inner.game_option(index)
    }
    fn knowledge_map_reveal(&mut self, ids: u32) {
        self.inner.knowledge_map_reveal(ids);
    }
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        self.inner.data_file(path)
    }
    fn elapsed_time(&mut self) -> f64 {
        self.inner.elapsed_time()
    }
    fn mouse_set_cursor(&mut self, name: &[u8]) {
        self.inner.mouse_set_cursor(name);
    }
    fn input_focus(&mut self) -> Option<NodeId> {
        self.events.borrow().input_focus()
    }
    fn push_input_focus(&mut self, node: NodeId) {
        self.events.borrow_mut().push_input_focus(node);
    }
    fn pop_input_focus(&mut self, node: NodeId) {
        self.events.borrow_mut().pop_input_focus(node);
    }
    fn register_event(&mut self, node: NodeId, msg: u32) {
        self.events.borrow_mut().register(node, msg);
    }
    fn unregister_event(&mut self, node: NodeId, msg: u32) {
        self.events.borrow_mut().unregister(node, msg);
    }
    fn push_cancel_handler(&mut self, node: NodeId, skip: u32) {
        self.events.borrow_mut().push_cancel(node, skip);
    }
    fn remove_cancel_handler(&mut self, node: NodeId, skip: u32) {
        self.events.borrow_mut().remove_cancel(node, skip);
    }
    fn create_ime_box(&mut self, owner: NodeId) -> Option<Box<dyn ImeBox>> {
        self.inner.create_ime_box(owner)
    }
    fn clear_ime_focus(&mut self) {
        self.inner.clear_ime_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::ui::widescreen::Surface;

    #[test]
    fn equal_ids_keep_their_order_and_the_focus_filters_mode_one() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let [a, b, c] = [(); 3].map(|()| ui.alloc(None));
        let mut events = HudEvents::default();
        events.register(a, EVENT_CANCEL);
        events.register(b, 1);
        events.register(c, EVENT_CANCEL);
        events.register(b, 0xffff_ffff);
        assert_eq!(
            events.registry,
            [(0xffff_ffff, b), (1, b), (15, a), (15, c)].map(|(m, h)| (m, Handler::Node(h)))
        );
        assert_eq!(events.handlers(EVENT_CANCEL, 1), [a, c]);
        events.push_input_focus(c);
        events.push_input_focus(a);
        assert_eq!(events.handlers(EVENT_CANCEL, 1), [a]);
        assert_eq!(events.handlers(EVENT_CANCEL, 0), [a, c]);
        events.pop_input_focus(c);
        events.pop_input_focus(a);
        assert_eq!(events.input_focus(), None);
        events.unregister(c, EVENT_CANCEL);
        events.unregister_all(b);
        assert_eq!(events.registry, [(15, Handler::Node(a))]);
    }

    #[test]
    fn the_player_ship_and_the_game_options_pass_through() {
        // An inner service whose answers differ from the trait's defaults, so
        // a missing forward (which would fall back to them) fails.
        struct Inner;
        impl UiServices for Inner {
            fn player_ship(&mut self) -> bool {
                true
            }
            fn game_option(&mut self, index: u32) -> i32 {
                0x100 + index as i32
            }
        }
        let mut services = EventServices {
            inner: Box::new(Inner),
            events: Rc::default(),
        };
        assert!(services.player_ship());
        assert_eq!(services.game_option(7), 0x107);
        let mut defaults = neuron_client::ui::services::NoServices;
        assert!(!defaults.player_ship());
        assert_ne!(defaults.game_option(7), 0x107);
    }

    #[test]
    fn the_cancel_stack_removes_after_the_skipped_entries() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let [a, b] = [(); 2].map(|()| ui.alloc(None));
        let mut events = HudEvents::default();
        events.push_cancel(a, 0);
        events.push_cancel(b, 0);
        // Pushing again moves the window to the top.
        events.push_cancel(a, 0);
        assert_eq!(events.cancel_stack(), [b, a]);
        // A skip keeps the first entries of the window.
        events.push_cancel(b, 1);
        assert_eq!(events.cancel_stack(), [b, a, b]);
        events.remove_cancel(b, 1);
        assert_eq!(events.cancel_stack(), [b, a]);
        events.remove_cancel(b, 0);
        assert_eq!(events.cancel_stack(), [a]);
    }

    #[test]
    fn a_cancel_no_handler_takes_closes_the_newest_window() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let events = Rc::new(RefCell::new(HudEvents::default()));
        let inner = std::mem::replace(
            &mut ui.services,
            Box::new(neuron_client::ui::services::NoServices),
        );
        ui.services = Box::new(EventServices {
            inner,
            events: Rc::clone(&events),
        });
        let repair = ui
            .create_by_class(
                Some(b"NN_Repair"),
                b"NN_Repair",
                None,
                &mut neuron_client::ui::tree::Payload::None,
            )
            .expect("the repair window");
        assert_eq!(events.borrow().cancel_stack(), [repair]);
        // A registered handler keeps the registry from being empty, as the
        // screens' do; it does not take the cancel.
        let column = ui.alloc(None);
        events.borrow_mut().register(column, EVENT_CANCEL);
        // Mode 0, or a key up, leaves the stack alone.
        assert!(!dispatch(&mut ui, &events, EVENT_CANCEL, 0));
        assert!(!dispatch(&mut ui, &events, EVENT_CANCEL, 1));
        events.borrow_mut().record.down = true;
        assert!(dispatch(&mut ui, &events, EVENT_CANCEL, 1));
        assert!(!ui.contains(repair), "the window is deleted");
        assert!(events.borrow().cancel_stack().is_empty());
        // Nothing left to close.
        assert!(!dispatch(&mut ui, &events, EVENT_CANCEL, 1));
    }

    #[test]
    fn a_dispatch_without_handlers_is_not_taken() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let events = RefCell::new(HudEvents::default());
        assert!(!dispatch(&mut ui, &events, EVENT_CANCEL, 1));
        let node = ui.alloc(None);
        events.borrow_mut().register(node, EVENT_CANCEL);
        assert!(!dispatch(&mut ui, &events, EVENT_CANCEL, 1));
    }

    #[test]
    fn the_main_command_handler_is_registered_first_and_answers_as_the_cpp() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let events = Rc::new(RefCell::new(HudEvents::with_static_handlers()));
        let inner = std::mem::replace(
            &mut ui.services,
            Box::new(neuron_client::ui::services::NoServices),
        );
        ui.services = Box::new(EventServices {
            inner,
            events: Rc::clone(&events),
        });
        // The five events, each with the handler alone, ordered by id.
        assert_eq!(
            events.borrow().registry,
            [
                USER_PAUSE,
                USER_RESET,
                USER_FULLSCREEN,
                USER_EXIT_GAME,
                USER_SCREEN_SHOT
            ]
            .map(|m| (m, Handler::MainCommand))
        );
        assert_eq!(MAIN_COMMAND_EVENTS, [0xc5, 0x14, 0x15, 0x17, 0xcb]);
        // A screen registered later is called first for the same event.
        let screen = ui.alloc(None);
        events.borrow_mut().register(screen, USER_PAUSE);
        assert_eq!(
            events.borrow().handlers(USER_PAUSE, 0),
            [Handler::MainCommand, Handler::Node(screen)]
        );
        events.borrow_mut().unregister_all(screen);

        // USER_FULLSCREEN is registered but not taken; RESET and the
        // screenshot are taken.
        assert!(!dispatch(&mut ui, &events, USER_FULLSCREEN, 0));
        assert!(dispatch(&mut ui, &events, USER_RESET, 0));
        assert!(dispatch(&mut ui, &events, USER_SCREEN_SHOT, 0));
        assert_eq!(events.borrow().main.screen_shots, 1);

        // USER_PAUSE is taken either way; the menu opens only behind open
        // gates, once.
        assert!(dispatch(&mut ui, &events, USER_PAUSE, 1));
        assert_eq!(
            crate::neuronet::pause::find(&ui),
            None,
            "closed gates open nothing"
        );
        events.borrow_mut().main.pause_gates_open = true;
        assert!(dispatch(&mut ui, &events, USER_PAUSE, 1));
        let menu = crate::neuronet::pause::find(&ui).expect("NN_Pause");
        assert!(ui.widget::<NnPause>(menu).is_some());
        // With the menu up the handler opens no second one.
        assert!(main_command_on_event(&mut ui, &events, USER_PAUSE));
        assert_eq!(
            crate::neuronet::pause::find(&ui),
            Some(menu),
            "one NN_Pause at most"
        );
        // A second USER_PAUSE reaches the menu first (registered later, and
        // the input focus): its OnEvent 0x14 resumes, closing it.
        assert!(dispatch(&mut ui, &events, USER_PAUSE, 1));
        assert_eq!(crate::neuronet::pause::find(&ui), None);

        // USER_EXIT_GAME requests the quit.
        assert!(!events.borrow().main.quit_requested);
        assert!(dispatch(&mut ui, &events, USER_EXIT_GAME, 0));
        assert!(events.borrow().main.quit_requested);
    }
}
