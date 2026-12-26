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
//! client's state through [`MainCommandState`]. The other static handler,
//! the Win3D input handler (`win3d.cpp`, `FWin3DInputHandler`), is
//! [`Handler::Win3DInput`]: events 1 (a key), 2 (a character), 4 (the
//! wheel), 5 (a move) and 6 to 13 (the buttons) go to the interface
//! ([`Ui::handle`]) with the record and the mouse state the router left in
//! [`Win3DInputState`]. GameApp's router ([`crate::input_router`]) posts
//! them as the key map does (`KeyMapRouteInputMessage`,
//! `MouseDispatchEvents`, `KeyMapRouteMouseEvent`).

use std::cell::RefCell;
use std::rc::Rc;

use neuron_client::ui::controls::rich_text_edit::{RichTextEditWin, UiTextEdit};
use neuron_client::ui::message::{ButtonAction, Input, KeyMods, MouseButton};
use neuron_client::ui::services::{HudRecord, ImeBox, MontageTile, SystemCursor, UiServices};
use neuron_client::ui::tree::{NodeId, Ui};

use crate::chat::state::ChatHandle;
use crate::chat::text_input::ChatTextInput;
use crate::intro::account_select::PageAccountSelect;
use crate::intro::char_create::PageCharacterCreate;
use crate::intro::char_select::PageCharacterSelect;
use crate::intro::char_select_single::PageCharacterSelectSingle;
use crate::intro::options::PageOptions;
use crate::intro::server_select::PageServerSelect;
use crate::intro::type_select::TypeSelect;
use crate::neuronet::commodity_by_base::NnCommodityByBase;
use crate::neuronet::confirm::NnConfirm;
use crate::neuronet::error::NnError;
use crate::neuronet::exit::NnExit;
use crate::neuronet::mission_vendor::NnMissionVendor;
use crate::neuronet::network_operation::NnNetworkOperation;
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

/// `USER_CHAT`: the chat's input line opens.
pub const USER_CHAT: u32 = 0x5d;

/// The Win3D input handler's events, in the order its constructor
/// registers them.
pub const WIN3D_INPUT_EVENTS: [u32; 12] = [5, 4, 6, 7, 8, 9, 10, 11, 12, 13, 1, 2];

/// `FGameflowHotspotHandler`'s events, in its constructor's order:
/// `USER_MOVE` (5) and `USER_BUTTON0` (6).
pub const GAMEFLOW_HOTSPOT_EVENTS: [u32; 2] = [5, 6];

/// What the Win3D input handler reads beside the record: the software
/// cursor (`GetClientSoftwareCursor`) for a move, the frame's wheel delta
/// (`GetClientMouseWheel`) for event 4, and a button event's second flag
/// (record +0x1a, the double click), which the port's record does not
/// carry. The router sets them before it posts the event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Win3DInputState {
    pub cursor: (i32, i32),
    pub wheel: i32,
    pub double_click: bool,
}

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
    /// `USER_SCREEN_SHOT`s taken since the client last took their
    /// screenshots ([`crate::screen_shot`]).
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
    /// The turret camera's angles and rates, shared with the space state's
    /// controller ([`crate::space_camera_turret`]).
    pub turret: crate::space_camera_turret::SharedTurret,
    /// The main command handler's state.
    pub main: MainCommandState,
    /// The chat, for its command handler.
    pub chat: ChatHandle,
    /// The Win3D input handler's mouse state.
    pub win3d: Win3DInputState,
    /// `KeyMapIsCommandHeld` of the strafe commands 0x85 to 0x88 as the
    /// router sampled them before the event (the maneuver bar's strafe
    /// release).
    pub strafe_held: [bool; 4],
    /// The Gf script manager's face's state.
    pub gf_script: GfScriptEvents,
    /// What the room runtimes' face reads and writes back.
    pub room_camera: RoomCameraEvents,
    /// The gameflow's hotspot tracking (`FGameflowHotspotHandler`),
    /// shared with the base's rooms.
    pub hotspots: crate::base::hotspot::SharedHotspots,
    /// Walk mode's controller, shared with the base's rooms and the
    /// engine's frame.
    pub walk: crate::base::walk_mode::SharedWalk,
}

/// What the Gf script manager's face (`FGfScriptManager`'s
/// `Event::Handler`, [`Handler::GfScriptManager`]) reads of the client and
/// writes back. The manager is the location's
/// ([`crate::base::script_sequence::ScriptManager`]): the client sets
/// `letterboxed` and the arrival caption before it dispatches, and takes
/// the skip after, before the manager's next update reads it. Nothing
/// between the dispatch and the update adds, removes or plays a sequence,
/// so the marks are the ones `OnEvent` makes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GfScriptEvents {
    /// A sequence of the manager is letterboxed (`+0x06`).
    pub letterboxed: bool,
    /// `OnEvent(0xf)` took the event: the letterboxed sequences that play
    /// and may be skipped are to be marked to skip
    /// ([`crate::base::script_sequence::ScriptManager::skip`]).
    pub skip: bool,
    /// `G_NnArrivalText`, which `NnArrivalTextHurry` reads and clears.
    pub arrival_text: Option<NodeId>,
}

/// What a room runtime's face (`FRoomRuntime`'s `Event::Handler`,
/// [`Handler::RoomCamera`]) reads of the client and writes back: set and
/// taken with [`GfScriptEvents`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomCameraEvents {
    /// A room's camera is on its way (`bCameraMoving`).
    pub moving: bool,
    /// `OnEvent(0xf)` took the event: the move finishes at once
    /// ([`crate::base::room_camera::CameraMove::skip_asked`]).
    pub skip: bool,
}

/// A registered `Event::Handler` face: a window's, or the HUD camera's
/// (`FHudCamera`'s face at +0xf8), which is no window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handler {
    Node(NodeId),
    HudCamera,
    /// `FMainCommandHandler` (`main_command_handler.cpp`).
    MainCommand,
    /// `FChatCommandHandler` (`chat_init.cpp`), registered for
    /// [`USER_CHAT`].
    Chat,
    /// `FWin3DInputHandler` (`win3d.cpp`).
    Win3DInput,
    /// `G_GfScriptManager`'s face (`gf_script_object.cpp`), registered for
    /// `USER_CANCEL` while a base or the intro base is entered.
    GfScriptManager,
    /// The room runtimes' (`room_control.cpp:1129`), registered for
    /// `USER_CANCEL` as a runtime is made.
    RoomCamera,
    /// `FGameflowHotspotHandler` (`gameflow.cpp`): the base's hotspots'
    /// hover and click (`USER_MOVE`, `USER_BUTTON0`).
    GameflowHotspot,
    /// `SpaceApp`'s event face (`FSpaceAppEventFace`, `space_state.cpp:419`),
    /// registered for [`SPACE_APP_EVENTS`] while the space state runs.
    SpaceApp,
    /// The turret camera's face (`FTurretCamera`'s `Event::Handler`),
    /// registered for [`crate::space_camera_turret::TURRET_EVENTS`] while
    /// the turret camera is the active one.
    TurretCamera,
}

/// The ids `InitSpaceState` registers on the space app's face, in its
/// order (`space_state.cpp:974`).
pub const SPACE_APP_EVENTS: [u32; 7] = [0xc3, 0xc4, 0x0f, 0x31, 0x39, 0x38, 0xbf];

impl PartialEq<NodeId> for Handler {
    fn eq(&self, other: &NodeId) -> bool {
        *self == Handler::Node(*other)
    }
}

impl HudEvents {
    /// The registry as the C++ client starts: the static constructors
    /// register their events, the Win3D input handler's (`win3d.cpp`), the
    /// main command handler's and the chat's. Their events are disjoint, so
    /// the order of the constructors changes no dispatch.
    #[must_use]
    pub fn with_static_handlers() -> Self {
        let mut events = Self::default();
        // The hotspots' handler first, so the Win3D input handler (later,
        // so called first) keeps an event a window takes (D1712).
        for msg in GAMEFLOW_HOTSPOT_EVENTS {
            events.register_handler(Handler::GameflowHotspot, msg);
        }
        for msg in WIN3D_INPUT_EVENTS {
            events.register_handler(Handler::Win3DInput, msg);
        }
        for msg in MAIN_COMMAND_EVENTS {
            events.register_handler(Handler::MainCommand, msg);
        }
        events.register_handler(Handler::Chat, USER_CHAT);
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
        self.unregister_handler_event(Handler::Node(handler), msg);
    }

    /// [`Self::unregister`] for any face.
    pub fn unregister_handler_event(&mut self, handler: Handler, msg: u32) {
        self.registry.retain(|&(m, h)| m != msg || h != handler);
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
fn on_event(
    ui: &mut Ui,
    node: NodeId,
    msg: u32,
    record: &HudRecord,
    wheel: i32,
    strafe_held: [bool; 4],
) -> bool {
    if let Some(taken) = crate::hud::on_event(ui, node, msg, record, wheel, strafe_held) {
        return taken;
    }
    if ui.widget::<TypeSelect>(node).is_some() {
        return TypeSelect::on_event(ui, msg);
    }
    if ui
        .widget::<crate::neuronet::main_button::NnMainButton>(node)
        .is_some()
    {
        return crate::neuronet::main_button::on_event(ui, node, msg);
    }
    if ui.widget::<NnConfirm>(node).is_some() {
        return crate::neuronet::confirm::on_event(ui, node, msg);
    }
    if ui.widget::<NnPause>(node).is_some() {
        return crate::neuronet::pause::on_event(ui, node, msg);
    }
    if ui
        .widget::<crate::neuronet::navmap::NeuroNetNavMap>(node)
        .is_some()
    {
        return crate::neuronet::navmap::on_event(ui, node, msg);
    }
    if ui.widget::<NnExit>(node).is_some() {
        // Either answer closes it; a quit asks the client to destroy
        // the game window.
        return crate::neuronet::exit::on_event(ui, node, msg).is_some();
    }
    if ui.widget::<NnError>(node).is_some() {
        return crate::neuronet::error::on_event(ui, node, msg);
    }
    if ui.widget::<NnNetworkOperation>(node).is_some() {
        return crate::neuronet::network_operation::on_event(ui, node, msg);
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
    // `NnLoadSave::OnEvent`: only `USER_CANCEL`, taken either way; outside
    // the story star's mode it closes the window.
    if ui
        .widget::<crate::neuronet::load_save::NnLoadSave>(node)
        .is_some()
    {
        return msg == EVENT_CANCEL && crate::neuronet::load_save::cancel(ui, node);
    }
    if let Some(page) = ui.widget_mut::<PageCharacterSelectSingle>(node) {
        return page.on_event(msg);
    }
    if let Some(page) = ui.widget_mut::<PageOptions>(node) {
        return page.on_event(msg);
    }
    if ui.widget::<PageAccountSelect>(node).is_some() {
        return ui.with_widget(node, false, |w, ui| {
            w.as_any_mut()
                .downcast_mut::<PageAccountSelect>()
                .is_some_and(|p| p.on_event(ui, msg))
        });
    }
    if ui.widget::<PageCharacterCreate>(node).is_some() {
        return ui.with_widget(node, false, |w, ui| {
            w.as_any_mut()
                .downcast_mut::<PageCharacterCreate>()
                .is_some_and(|p| p.on_event(ui, msg))
        });
    }
    if let Some(page) = ui.widget_mut::<PageCharacterSelect>(node) {
        return page.on_event(msg);
    }
    if ui.widget::<PageServerSelect>(node).is_some() {
        return ui.with_widget(node, false, |w, ui| {
            w.as_any_mut()
                .downcast_mut::<PageServerSelect>()
                .is_some_and(|p| p.on_event(ui, msg))
        });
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
        .widget::<crate::neuronet::ship_trader::NnShipTrader>(node)
        .is_some()
    {
        return crate::neuronet::ship_trader::on_event(ui, node, msg);
    }
    if ui
        .widget::<crate::neuronet::scanner::NnScanner>(node)
        .is_some()
    {
        let blocked = crate::hud::contact_list::mouse_pick_blocked(ui);
        return crate::neuronet::scanner::on_event(ui, node, msg, blocked);
    }
    if ui.widget::<NnCommodityByBase>(node).is_some() {
        let blocked = crate::hud::contact_list::mouse_pick_blocked(ui);
        return crate::neuronet::commodity_by_base::on_event(ui, node, msg, blocked);
    }
    // The edit box's face, a `UITextEdit`'s included (`NN_LoadSave`'s
    // `LoadSave_Edit2`, read-only, so its `USER_CANCEL` posts the command
    // again in mode 0, which reaches the window).
    ui.with_widget(node, false, |w, ui| {
        let any = w.as_any_mut();
        if any.is::<UiTextEdit>() {
            return any
                .downcast_mut::<UiTextEdit>()
                .is_some_and(|t| t.edit.on_event(ui, node, msg, record));
        }
        if any.is::<ChatTextInput>() {
            return any
                .downcast_mut::<ChatTextInput>()
                .is_some_and(|line| line.on_event(ui, node, msg, record));
        }
        any.downcast_mut::<RichTextEditWin>()
            .is_some_and(|edit| edit.on_event(ui, node, msg, record))
    })
}

/// `FMainCommandHandler::OnEvent`: `USER_PAUSE` opens the pause menu
/// (`NnPauseOpen`, behind its gates) and is taken either way; `USER_RESET`
/// is taken; `USER_EXIT_GAME` requests the client's quit; `USER_SCREEN_SHOT`
/// is taken (counted for the client's screenshot, `screen_shot`); `USER_FULLSCREEN` and anything else are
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

/// `FChatCommandHandler::OnEvent` for [`USER_CHAT`]: the input line opens
/// while the chat's window is wanted, which it only is outside single
/// player.
fn chat_on_event(ui: &mut Ui, events: &RefCell<HudEvents>) -> bool {
    let chat = Rc::clone(&events.borrow().chat);
    if !chat.borrow().window_wanted {
        return false;
    }
    crate::chat::text_input::set_open(ui, &chat, true);
    true
}

/// `FGfScriptManager::OnEvent` (`gf_script_object.cpp:1640-1660`): only
/// `USER_CANCEL`, and only with a letterboxed sequence. Then each
/// letterboxed sequence that plays and may be skipped is to be marked to
/// skip ([`GfScriptEvents::skip`]), the arrival caption hurried
/// (`NnArrivalTextHurry`) and the event taken.
fn gf_script_on_event(ui: &mut Ui, events: &RefCell<HudEvents>, msg: u32) -> bool {
    if msg != EVENT_CANCEL {
        return false;
    }
    let mut window = {
        let mut events = events.borrow_mut();
        if !events.gf_script.letterboxed {
            return false;
        }
        events.gf_script.skip = true;
        events.gf_script.arrival_text
    };
    crate::neuronet::arrival_text::hurry(ui, &mut window);
    events.borrow_mut().gf_script.arrival_text = window;
    true
}

/// `FRoomRuntime::OnEvent` (`room_control.cpp:1129`): `USER_CANCEL` with
/// the room's camera on its way finishes the move and is taken; the next
/// finds it standing.
fn room_camera_on_event(events: &RefCell<HudEvents>, msg: u32) -> bool {
    let mut events = events.borrow_mut();
    if msg != EVENT_CANCEL || !std::mem::take(&mut events.room_camera.moving) {
        return false;
    }
    events.room_camera.skip = true;
    true
}

/// `FWin3DInputHandler::OnEvent`: the event to the interface. 1 is
/// `Win3DDispatchKey(record)`, 2 the character (`Slot22` to the key focus,
/// else the registered objects), 4 the wheel at the frame's delta, 5 the
/// software cursor's ray with the pick and the hover, and 6 to 13 button
/// `msg - 6` (down, a double click with the record's second flag, or up)
/// through the capture chain and the pick. Any other event is not taken.
fn win3d_input_on_event(ui: &mut Ui, msg: u32, record: &HudRecord, state: Win3DInputState) -> bool {
    let input = match msg {
        1 => Input::Key {
            key: record.key,
            mods: KeyMods::from_record(record.down, record.modifiers),
        },
        2 => Input::Char {
            wparam: record.wparam,
            lparam: record.lparam,
        },
        4 => Input::Wheel(state.wheel),
        5 => Input::Move {
            x: state.cursor.0,
            y: state.cursor.1,
        },
        6..=13 => Input::Button(MouseButton {
            index: msg - 6,
            action: match (record.down, state.double_click) {
                (false, _) => ButtonAction::Up,
                (true, false) => ButtonAction::Down,
                (true, true) => ButtonAction::DoubleClick,
            },
        }),
        _ => return false,
    };
    ui.handle(input)
}

/// The ids `FSpaceAppEventFace::OnEvent` answers (`space_state.cpp:419`,
/// its byte table): `USER_CANCEL`, the view toggle, the rear view on and
/// off, the turret view.
pub const SPACE_APP_ARMS: [u32; 5] = [EVENT_CANCEL, 0x31, 0x38, 0x39, 0xbf];

/// `FSpaceAppEventFace::OnEvent(msg)` (`space_state.cpp:419-551`): an id
/// of [`SPACE_APP_ARMS`] goes to the client as
/// [`crate::client::ClientRequest::SpaceAppEvent`], served at once with
/// the space state's controller, which marks the event taken where the
/// reference's arm answers true; every other id (0xc3, 0xc4) answers
/// false.
fn space_app_on_event(ui: &mut Ui, msg: u32, record: &HudRecord) -> bool {
    if SPACE_APP_ARMS.contains(&msg) {
        ui.request(crate::client::ClientRequest::SpaceAppEvent {
            msg,
            key_down: record.down,
        });
    }
    false
}

/// `TurretCameraOnEvent(msg)`: false while the mouse pick is blocked
/// (`HudIsMousePickBlocked`); true when the HUD camera's face takes it;
/// else the turret's own ids ([`crate::space_camera_turret::TurretState::on_event`])
/// with the record's key state.
fn turret_on_event(ui: &mut Ui, events: &RefCell<HudEvents>, msg: u32, record: &HudRecord) -> bool {
    if crate::hud::contact_list::mouse_pick_blocked(ui) {
        return false;
    }
    let (camera, turret) = {
        let e = events.borrow();
        (Rc::clone(&e.camera), Rc::clone(&e.turret))
    };
    if crate::hud_camera::on_event(ui, &mut camera.borrow_mut(), msg, record) {
        return true;
    }
    turret.borrow_mut().on_event(msg, record.down)
}

/// `HudDispatchCommand(msg, mode)`: false without a registered handler;
/// else the event's handlers, the last registered first, until one takes
/// it. A mode-1 `USER_CANCEL` key down that none takes, with a window on
/// the cancel stack, pops the newest and sends it 0x10 (`OnEvent`, its
/// answer ignored), and counts as taken.
pub fn dispatch(ui: &mut Ui, events: &RefCell<HudEvents>, msg: u32, mode: i32) -> bool {
    dispatch_serving(ui, events, msg, mode, None)
}

/// [`dispatch`] with the client's requests served (decision O70): after
/// each handler's `OnEvent` (and the cancel stack's window) the windows'
/// requests are drained through `serve` before the next handler runs, as
/// the reference's handler made the call inside its own. Without a server
/// they stay queued.
pub fn dispatch_serving(
    ui: &mut Ui,
    events: &RefCell<HudEvents>,
    msg: u32,
    mode: i32,
    mut serve: Option<&mut neuron_client::ui::tree::Serve<'_>>,
) -> bool {
    // A served request may answer for its handler (the targetable
    // objects' pick): the event is then taken.
    let mut served = |ui: &mut Ui, taken: bool| {
        if let Some(serve) = serve.as_deref_mut() {
            ui.drain_requests(serve);
            return ui.take_event_taken() || taken;
        }
        taken
    };
    let (handlers, record, win3d, strafe_held) = {
        let events = events.borrow();
        if events.is_empty() {
            return false;
        }
        (
            events.handlers(msg, mode),
            events.record,
            events.win3d,
            events.strafe_held,
        )
    };
    if handlers.into_iter().rev().any(|handler| {
        let taken = match handler {
            Handler::Node(node) => on_event(ui, node, msg, &record, win3d.wheel, strafe_held),
            Handler::HudCamera => {
                let camera = std::rc::Rc::clone(&events.borrow().camera);
                let mut camera = camera.borrow_mut();
                crate::hud_camera::on_event(ui, &mut camera, msg, &record)
            }
            Handler::MainCommand => main_command_on_event(ui, events, msg),
            Handler::Chat => chat_on_event(ui, events),
            Handler::Win3DInput => win3d_input_on_event(ui, msg, &record, win3d),
            Handler::GfScriptManager => gf_script_on_event(ui, events, msg),
            Handler::RoomCamera => room_camera_on_event(events, msg),
            Handler::SpaceApp => space_app_on_event(ui, msg, &record),
            Handler::TurretCamera => turret_on_event(ui, events, msg, &record),
            Handler::GameflowHotspot => {
                let hotspots = Rc::clone(&events.borrow().hotspots);
                let mut tracker = hotspots.borrow_mut();
                match msg {
                    5 => tracker.on_move(win3d.cursor),
                    6 => tracker.on_button(win3d.cursor, record.down),
                    _ => false,
                }
            }
        };
        served(ui, taken)
    }) {
        return true;
    }
    if mode != 1 || msg != EVENT_CANCEL || !record.down {
        return false;
    }
    let Some(cancelled) = events.borrow_mut().cancel.pop() else {
        return false;
    };
    let _ = on_event(
        ui,
        cancelled,
        EVENT_CANCEL_CLOSE,
        &record,
        win3d.wheel,
        strafe_held,
    );
    served(ui, true)
}

/// `HudPostCommand(msg, skip_mods)`: unless `skip_mods`, the record
/// cleared but for the modifiers (the live keys' in the reference; here the
/// last routed input's, which the router sets with the live modifiers) and
/// the posted flag; then `HudDispatchCommand(msg, 0)` with the client's
/// requests served. Whether a handler took it. A command posted while
/// another event's request is served leaves that event as taken as it was
/// (PT308).
pub fn post_command(
    ui: &mut Ui,
    events: &RefCell<HudEvents>,
    msg: u32,
    skip_mods: bool,
    serve: Option<&mut neuron_client::ui::tree::Serve<'_>>,
) -> bool {
    if !skip_mods {
        let mut events = events.borrow_mut();
        let modifiers = events.record.modifiers;
        events.record = HudRecord {
            modifiers,
            down: true,
            ..HudRecord::default()
        };
    }
    let outer = ui.take_event_taken();
    let taken = dispatch_serving(ui, events, msg, 0, serve);
    if outer {
        ui.mark_event_taken();
    }
    taken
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
    fn start_sound_arch(&mut self, name: &[u8]) {
        self.inner.start_sound_arch(name);
    }
    fn stop_sound_arch(&mut self, name: &[u8]) {
        self.inner.stop_sound_arch(name);
    }
    fn posted_command(&mut self, command: u32) {
        self.inner.posted_command(command);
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
    fn server_tick_paused(&mut self) -> bool {
        self.inner.server_tick_paused()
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
    fn nn_screen_up(&mut self) -> bool {
        self.inner.nn_screen_up()
    }
    fn location_in_transition(&mut self) -> bool {
        self.inner.location_in_transition()
    }
    fn docked(&mut self) -> bool {
        self.inner.docked()
    }
    fn game_option(&mut self, index: u32) -> i32 {
        self.inner.game_option(index)
    }
    fn knowledge_map_reveal(&mut self, ids: u32) {
        self.inner.knowledge_map_reveal(ids);
    }
    fn background_music_bound(&mut self) -> bool {
        self.inner.background_music_bound()
    }
    fn fmt_name_ids(&self, tag: u16, id: u32) -> Option<u32> {
        self.inner.fmt_name_ids(tag, id)
    }
    fn rep_instance_name(&self, id: i32) -> Option<Vec<u16>> {
        self.inner.rep_instance_name(id)
    }
    fn set_game_session_flags(&mut self, mask: u32, set: bool) {
        self.inner.set_game_session_flags(mask, set);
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
    fn destroy_window(&mut self) {
        self.inner.destroy_window();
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

    /// `HudPostCommand`: the record cleared but for the modifiers, the
    /// posted flag set, and the command dispatched in mode 0; a window's
    /// request made by a handler is served as it returns.
    #[test]
    fn a_posted_command_is_dispatched_with_a_fresh_record() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let events = RefCell::new(HudEvents::with_static_handlers());
        events.borrow_mut().record = HudRecord {
            key: 0x41,
            modifiers: 1,
            message: WM_KEYDOWN,
            down: false,
            ..HudRecord::default()
        };
        assert!(post_command(
            &mut ui,
            &events,
            USER_SCREEN_SHOT,
            false,
            None
        ));
        let e = events.borrow();
        assert_eq!(e.main.screen_shots, 1);
        assert_eq!(
            e.record,
            HudRecord {
                modifiers: 1,
                down: true,
                ..HudRecord::default()
            }
        );
        drop(e);
        // Nothing takes an unregistered command.
        assert!(!post_command(&mut ui, &events, 0x3333, false, None));
    }

    /// `HudPostCommand(msg, 1)`: the record is kept as the posting handler
    /// read it (the steering keys' posts).
    #[test]
    fn a_post_that_skips_the_modifiers_keeps_the_record() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let events = RefCell::new(HudEvents::with_static_handlers());
        let record = HudRecord {
            key: 0x41,
            modifiers: 1,
            message: WM_KEYDOWN,
            down: false,
            ..HudRecord::default()
        };
        events.borrow_mut().record = record;
        assert!(post_command(&mut ui, &events, USER_SCREEN_SHOT, true, None));
        assert_eq!(events.borrow().main.screen_shots, 1);
        assert_eq!(events.borrow().record, record);
    }

    /// The interface with the arrival caption's class, and the caption.
    fn with_caption() -> (Ui, NodeId) {
        let mut ui = Ui::new(Surface::new(1024, 768));
        crate::neuronet::arrival_text::register(&mut ui.factory);
        let mut window = None;
        let id = crate::neuronet::arrival_text::ensure(&mut ui, &mut window).expect("caption");
        (ui, id)
    }

    fn caption_delay(ui: &Ui, id: NodeId) -> f32 {
        ui.widget::<crate::neuronet::arrival_text::NnArrivalText>(id)
            .expect("live")
            .delay
    }

    #[test]
    fn the_script_manager_takes_a_cancel_with_a_letterboxed_sequence() {
        let (mut ui, caption) = with_caption();
        let events = RefCell::new(HudEvents::with_static_handlers());
        {
            let mut e = events.borrow_mut();
            e.register_handler(Handler::GfScriptManager, EVENT_CANCEL);
            e.gf_script.letterboxed = true;
            e.gf_script.arrival_text = Some(caption);
            e.record.down = true;
        }
        // Another event is not the manager's.
        assert!(!dispatch(&mut ui, &events, 0x10, 1));
        assert!(!events.borrow().gf_script.skip);
        assert!(dispatch(&mut ui, &events, EVENT_CANCEL, 1));
        assert!(events.borrow().gf_script.skip);
        assert_eq!(caption_delay(&ui, caption), 1.0, "the caption hurried");
        // A second press: the caption's delay is already 1.
        assert!(dispatch(&mut ui, &events, EVENT_CANCEL, 1));
        assert_eq!(events.borrow().gf_script.arrival_text, Some(caption));
    }

    #[test]
    fn without_a_letterboxed_sequence_the_cancel_falls_through() {
        let (mut ui, caption) = with_caption();
        let earlier = ui.alloc(None);
        let events = RefCell::new(HudEvents::with_static_handlers());
        {
            let mut e = events.borrow_mut();
            e.register_handler(Handler::GfScriptManager, EVENT_CANCEL);
            e.gf_script.arrival_text = Some(caption);
            e.push_cancel(earlier, 0);
            e.record.down = true;
        }
        // The manager declines; the cancel stack's window is popped.
        assert!(dispatch(&mut ui, &events, EVENT_CANCEL, 1));
        assert!(events.borrow().cancel_stack().is_empty());
        assert!(!events.borrow().gf_script.skip);
        assert_eq!(caption_delay(&ui, caption), 4.0, "no hurry");
        // With a letterboxed sequence the manager takes it before the stack.
        events.borrow_mut().push_cancel(earlier, 0);
        events.borrow_mut().gf_script.letterboxed = true;
        assert!(dispatch(&mut ui, &events, EVENT_CANCEL, 1));
        assert_eq!(events.borrow().cancel_stack(), [earlier]);
        // A window registered after the manager is asked first.
        let page = ui.alloc(None);
        events.borrow_mut().register(page, EVENT_CANCEL);
        assert_eq!(
            events.borrow().handlers(EVENT_CANCEL, 0),
            [Handler::GfScriptManager, Handler::Node(page)]
        );
        // The input focus filters the manager out of mode 1.
        events.borrow_mut().gf_script.skip = false;
        events.borrow_mut().push_input_focus(page);
        assert_eq!(events.borrow().handlers(EVENT_CANCEL, 1), [page]);
        events
            .borrow_mut()
            .unregister_handler_event(Handler::GfScriptManager, EVENT_CANCEL);
        assert_eq!(events.borrow().handlers(EVENT_CANCEL, 0), [page]);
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
            fn nn_screen_up(&mut self) -> bool {
                true
            }
            fn location_in_transition(&mut self) -> bool {
                true
            }
            fn docked(&mut self) -> bool {
                true
            }
        }
        let mut services = EventServices {
            inner: Box::new(Inner),
            events: Rc::default(),
        };
        assert!(services.player_ship());
        assert_eq!(services.game_option(7), 0x107);
        assert!(services.nn_screen_up() && services.location_in_transition() && services.docked());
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

    /// A page edit box (`UITextEdit`, read-only, `NN_LoadSave`'s
    /// `LoadSave_Edit2`) holding the input focus: its `USER_CANCEL` from a
    /// key (a raw message in the record) is taken and posted again
    /// (`HudPostCommand(0xf, 0)`), which reaches the window in mode 0.
    #[test]
    fn a_page_edit_boxs_cancel_is_posted_again() {
        use neuron_client::ui::controls::rich_text_edit::UiTextEdit;
        use neuron_client::ui::page::EntryPayload;
        use neuron_client::ui::tree::{Payload, PostedCommand};
        let mut ui = Ui::new(Surface::new(1024, 768));
        let events = Rc::new(RefCell::new(HudEvents::default()));
        let inner = std::mem::replace(
            &mut ui.services,
            Box::new(neuron_client::ui::services::NoServices),
        );
        ui.services = Box::new(EventServices {
            inner,
            events: Rc::clone(&events),
        });
        let payload = EntryPayload::Text {
            right: 0.5,
            bottom: 0.04,
            caption: Vec::new(),
        };
        let edit = ui
            .create_by_class(
                Some(b"LoadSave_Edit2"),
                b"UITextEdit",
                None,
                &mut Payload::Page(&payload),
            )
            .expect("the edit box");
        ui.with_widget(edit, (), |w, ui| {
            let t = w.as_any_mut().downcast_mut::<UiTextEdit>().unwrap();
            t.edit.activate(ui, edit);
        });
        assert_eq!(events.borrow().input_focus(), Some(edit));
        events.borrow_mut().record = HudRecord {
            message: WM_KEYDOWN,
            down: true,
            ..HudRecord::default()
        };
        assert!(dispatch(&mut ui, &events, EVENT_CANCEL, 1));
        let mut posted = Vec::new();
        ui.drain_requests(&mut |_, request| {
            if let Ok(p) = request.downcast::<PostedCommand>() {
                posted.push((p.command, p.skip_mods));
            }
        });
        assert_eq!(posted, [(EVENT_CANCEL, false)]);
    }

    /// Decision O70 (4): a request served after a handler may take the
    /// handler's event (the targetable objects' pick), and the dispatch
    /// stops there; without a server the request stays queued.
    #[test]
    fn a_served_request_may_take_its_handlers_event() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let events = RefCell::new(HudEvents::default());
        let node = ui.alloc(None);
        events.borrow_mut().register(node, EVENT_CANCEL);
        ui.request(7_u32);
        assert!(!dispatch(&mut ui, &events, EVENT_CANCEL, 1));
        assert_eq!(ui.pending_requests(), 1, "plain dispatch: kept");
        let served = RefCell::new(Vec::new());
        let mut serve = |ui: &mut Ui, request: Box<dyn std::any::Any>| {
            served
                .borrow_mut()
                .push(*request.downcast::<u32>().expect("the test's"));
            ui.mark_event_taken();
        };
        assert!(dispatch_serving(
            &mut ui,
            &events,
            EVENT_CANCEL,
            1,
            Some(&mut serve)
        ));
        assert_eq!(*served.borrow(), [7]);
        // Taken once: the next dispatch serves nothing and takes nothing.
        assert!(!dispatch_serving(
            &mut ui,
            &events,
            EVENT_CANCEL,
            1,
            Some(&mut serve)
        ));
    }

    /// PT308: the turret view's toggle (0xbf) takes its key and posts 0x36
    /// (`FSpaceAppEventFace::OnEvent`, whose arm answers true): the posted
    /// command's dispatch does not use up the answer.
    #[test]
    fn a_posted_command_leaves_the_event_that_posted_it_taken() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let events = RefCell::new(HudEvents::default());
        let node = ui.alloc(None);
        events.borrow_mut().register(node, 0xbf);
        events.borrow_mut().register(node, 0x36);
        ui.request(7_u32);
        let mut posted = None;
        let mut serve = |ui: &mut Ui, request: Box<dyn std::any::Any>| {
            if request.is::<neuron_client::ui::tree::PostedCommand>() {
                posted = Some(post_command(ui, &events, 0x36, false, Some(&mut |_, _| ())));
            } else {
                ui.mark_event_taken();
                ui.post_command(0x36);
            }
        };
        let taken = dispatch_serving(&mut ui, &events, 0xbf, 1, Some(&mut serve));
        assert!(taken, "the toggle's own answer");
        assert_eq!(posted, Some(false), "nobody took the posted command");
        assert!(!ui.take_event_taken(), "used once");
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
    fn the_win3d_input_handler_takes_its_twelve_events_to_the_interface() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let events = RefCell::new(HudEvents::with_static_handlers());
        // Registered by id: 1, 2, 4 to 13, each the handler alone.
        let win3d: Vec<u32> = events
            .borrow()
            .registry
            .iter()
            .filter(|&&(_, h)| h == Handler::Win3DInput)
            .map(|&(m, _)| m)
            .collect();
        assert_eq!(win3d, [1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]);
        assert_eq!(WIN3D_INPUT_EVENTS, [5, 4, 6, 7, 8, 9, 10, 11, 12, 13, 1, 2]);
        // A move sets the interface's cursor and ray from the router's
        // cursor; nothing is picked on an empty interface.
        events.borrow_mut().win3d.cursor = (100, 200);
        assert!(!dispatch(&mut ui, &events, 5, 0));
        assert_eq!(ui.cursor, (100, 200));
        // A button down is a button 0 down; event 3 and 14 are not the
        // handler's.
        events.borrow_mut().record.down = true;
        assert!(!dispatch(&mut ui, &events, 6, 2));
        assert!(!dispatch(&mut ui, &events, 3, 2));
        assert!(events.borrow().handlers(3, 2).is_empty());
        assert!(events.borrow().handlers(14, 2).is_empty());
        // A key in mode 1 reaches the handler without an input focus, and
        // only the focus with one.
        assert_eq!(events.borrow().handlers(1, 1), [Handler::Win3DInput]);
        let focus = ui.alloc(None);
        events.borrow_mut().push_input_focus(focus);
        assert!(events.borrow().handlers(1, 1).is_empty());
        assert_eq!(events.borrow().handlers(1, 2), [Handler::Win3DInput]);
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
        // The five events, each with the handler alone, ordered by id
        // after the Win3D input handler's (1 to 13).
        let main: Vec<_> = events
            .borrow()
            .registry
            .iter()
            .copied()
            .filter(|&(_, h)| h == Handler::MainCommand)
            .collect();
        assert_eq!(
            main,
            [
                USER_PAUSE,
                USER_RESET,
                USER_FULLSCREEN,
                USER_EXIT_GAME,
                USER_SCREEN_SHOT
            ]
            .map(|m| (m, Handler::MainCommand))
        );
        assert_eq!(events.borrow().registry.len(), 20);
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

    /// `NN_LoadSave` registers `USER_CANCEL`; the event reaches its `OnEvent`,
    /// which closes the window (outside the story star's mode) and takes it.
    #[test]
    fn user_cancel_closes_the_load_and_save_window() {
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
        let window = crate::neuronet::load_save::open(
            &mut ui,
            crate::neuronet::load_save::LoadSaveInput {
                mode: 1,
                ..Default::default()
            },
        )
        .expect("NN_LoadSave");
        assert!(dispatch(&mut ui, &events, EVENT_CANCEL, 1));
        assert!(ui.node(window).is_none(), "closed");
        assert_eq!(crate::neuronet::load_save::find(&ui), None);
    }

    /// The space app's face asks the client for its five arms, with the
    /// key's state, and answers false itself; 0xc3 and 0xc4 ask nothing.
    #[test]
    fn the_space_app_face_asks_the_client_for_its_arms() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let events = RefCell::new(HudEvents::with_static_handlers());
        {
            let mut e = events.borrow_mut();
            for msg in SPACE_APP_EVENTS {
                e.register_handler(Handler::SpaceApp, msg);
            }
            e.record.down = true;
        }
        let mut asked = Vec::new();
        for msg in [0xc3, EVENT_CANCEL, 0x31, 0x38] {
            let mut serve = |_: &mut Ui, request: Box<dyn std::any::Any>| {
                if let Ok(r) = request.downcast::<crate::client::ClientRequest>() {
                    asked.push(*r);
                }
            };
            let _ = dispatch_serving(&mut ui, &events, msg, 0, Some(&mut serve));
        }
        assert_eq!(
            asked,
            [EVENT_CANCEL, 0x31, 0x38].map(|msg| crate::client::ClientRequest::SpaceAppEvent {
                msg,
                key_down: true
            })
        );
    }
}
