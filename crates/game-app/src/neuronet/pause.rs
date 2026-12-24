//! The pause menu (`nn_pause.cpp`, the factory class "NN_Pause"): the
//! window `USER_PAUSE` raises through the main command handler
//! (`NnPauseOpen`), a black plane, a frame, a title and up to five rows of
//! a wire box and a caption, one per action: resume, save, load, options and
//! quit docked in single player (save only when the gameflow's scripts can
//! be skipped), resume, load, options and quit otherwise in single player,
//! and resume, the address book, disconnect, options and quit in
//! multiplayer.
//!
//! The window: the construction (`Create`, with the bar's panel closed,
//! `NavBarCloseService`, the rollover hidden, the arrow cursor and
//! `NnModalPauseGame`: the server's tick held and the cursor forced on),
//! [`open`] (`NnPauseOpen`'s make, offset and mouse capture), `Update`
//! (the cursor forced on and the pending close), `Draw`'s overlay flush,
//! `OnEvent`'s resume on 0xf, 0x11 and 0x14, and the buttons' clicks with
//! [`NnPause::do_action`]: resume (`ResumeAndDelete`: `NnModalResumeGame`,
//! the mouse released, the window deleted), the load and save window (the
//! client's, [`crate::client::ClientRequest::OpenLoadSave`]), the in-game
//! preferences window ([`crate::client::ClientRequest::OpenPreferences`],
//! [`crate::nn_preferences::open_in_game`]) and the quit's yes/no box
//! ([`super::confirm::open`], whose yes posts `USER_EXIT_GAME` and
//! resumes), and [`close_now`]. On a server the address book row leaves for
//! its character page and the disconnect row asks and leaves for the server
//! page.

use neuron_client::ui::children::{
    StaticInit, TextInit, WireButtonInit, create_static_control, create_text_control,
    create_wire_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::wire::WireWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::Vector;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_Pause";
const CLASS_NAME: &str = "NN_Pause";

const BLACK_PLANE_MESH: &[u8] = b"Interface\\NeuroNet\\MISC_bigblackplane.3db";
const FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\Options\\escapewindow2.cmp";

/// The rows the window can have.
pub const ROWS: usize = 5;

fn bits(b: u32) -> f32 {
    f32::from_bits(b)
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// What `Create` reads of the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PauseInput {
    /// `SinglePlayer()`.
    pub single_player: bool,
    /// `GetClientLocationCurrentBase() != 0`.
    pub docked: bool,
    /// `G_GfScriptManager.CanSkipAll()`: no letterboxed sequence that may
    /// not be skipped is running.
    pub can_skip_scripts: bool,
}

impl Default for PauseInput {
    fn default() -> Self {
        Self {
            single_player: true,
            docked: false,
            can_skip_scripts: true,
        }
    }
}

/// The button actions `Create` gives the rows (`+0x360`), 0 for an unused
/// row: 1 resume, 2 save, 3 load, 4 options, 5 quit, 6 the address book
/// (multiplayer) and 7 disconnect.
#[must_use]
pub fn row_actions(input: PauseInput) -> [i32; ROWS] {
    if input.single_player {
        if input.can_skip_scripts && input.docked {
            [1, 2, 3, 4, 5]
        } else {
            [1, 3, 4, 5, 0]
        }
    } else {
        [1, 6, 7, 4, 5]
    }
}

/// A row's caption and tool tip ids by its action; none outside 1..7.
#[must_use]
pub fn action_ids(action: i32) -> Option<(u32, i32)> {
    Some(match action {
        1 => (0x71d, 0x33a),
        2 => (0x71e, 0x33b),
        3 => (0x71f, 0x33c),
        4 => (0x720, 0x33d),
        5 => (0x721, 0x33e),
        6 => (0x752, 0x33f),
        7 => (0x725, 0x340),
        _ => return None,
    })
}

/// What a row's click asks of the window's owner after [`NnPause`] closed
/// (or, for the dialogs, while it stays).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseAction {
    /// Resume: the window closed.
    Resume,
    /// The load and save window in its mode (2 save, 1 load) after the
    /// window closed.
    LoadSave(i32),
    /// The preferences window after the window closed.
    Preferences,
    /// The "quit?" confirmation under the window (D1180).
    ConfirmQuit,
    /// Intro mode 2 and `USER_EXIT_GAME` (the address book), the window
    /// closed.
    AddressBook,
    /// Intro mode 3 and the "disconnect?" confirmation (D1180).
    ConfirmDisconnect,
}

/// The window (`NN_Pause`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NnPause {
    pub control: WinControl,
    pub input: PauseInput,
    /// `+0x330`: the software cursor's draw flag when the window opened.
    pub cursor_draw_flag: bool,
    /// `+0x331`: `Update` deletes the window.
    pub close_pending: bool,
    /// The close is `ResumeAndDelete`'s, which deletes the window in the
    /// reference: what is left of it here no longer forces the cursor on.
    resumed: bool,
    /// `+0x334` "PauseTitle".
    pub title: Option<NodeId>,
    /// `+0x338` "PauseButtonBox0..4".
    pub button_box: [Option<NodeId>; ROWS],
    /// `+0x34c` "PauseButtonText0..4".
    pub button_text: [Option<NodeId>; ROWS],
    /// `+0x360`.
    pub button_action: [i32; ROWS],
    /// The last click's action, for the owner ([`take_action`]).
    pub pending_action: Option<PauseAction>,
}

#[derive(Default)]
struct Made {
    title: Option<NodeId>,
    button_box: [Option<NodeId>; ROWS],
    button_text: [Option<NodeId>; ROWS],
}

fn statics(z: f32) -> StaticInit<'static> {
    let _ = z;
    StaticInit {
        no_wire_render: true,
        no_coloring: true,
        no_clear_render: true,
        ..StaticInit::default()
    }
}

impl NnPause {
    fn build(ui: &mut Ui, id: NodeId, actions: &[i32; ROWS], single_player: bool) -> Made {
        let mut made = Made::default();
        // "Pause_BlackPlane" at (0, 0, -1) and "PauseFrame" at
        // (0, 0.009, -1): no wire, no colouring, no clear render.
        let mut plane = statics(0.0);
        plane.offset = v(0.0, 0.0, -1.0);
        let _ = create_static_control(ui, id, b"Pause_BlackPlane", Some(BLACK_PLANE_MESH), &plane);
        let mut frame = statics(0.0);
        frame.offset = v(0.0, bits(0x3c13_74c0), -1.0);
        let _ = create_static_control(ui, id, b"PauseFrame", Some(FRAME_MESH), &frame);
        made.title = create_text_control(
            ui,
            id,
            b"PauseTitle",
            &TextInit {
                style: Some(b"PageHeader"),
                position: v(bits(0xb280_0000), bits(0x3e61_47af), -1.0),
                width: bits(0x3eb3_3333),
                height: bits(0x3cf5_c28f),
                justification: 1,
                ..TextInit::default()
            },
        );
        let count = actions.iter().filter(|&&a| a != 0).count();
        // Row origin and step: 0.149 and 0.0825, or 0.128375 and 0.09625
        // for four rows.
        let (origin, step) = if count == 4 {
            (bits(0x3e03_74bd), bits(0x3dc5_1eb9))
        } else {
            (bits(0x3e18_9375), bits(0x3da8_f5c3))
        };
        for index in 0..count {
            // Y = origin - i * step in the x87 registers, stored as float.
            let row_y = (f64::from(origin) - index as f64 * f64::from(step)) as f32;
            let name = format!("PauseButtonBox{index}");
            made.button_box[index] = create_wire_button_control(
                ui,
                id,
                name.as_bytes(),
                &WireButtonInit {
                    position: v(0.0, row_y, -1.0),
                    half_extents: v(bits(0x3e33_3333), bits(0x3ce5_6042), 0.0),
                    ..WireButtonInit::default()
                },
            );
            // The last box gets `+0x35d |= 1`: it flushes the line batchers
            // at the end of its draw.
            if index == count - 1
                && let Some(b) = made.button_box[index]
            {
                ui.with_widget(b, (), |w, _| {
                    if let Some(w) = w.as_any_mut().downcast_mut::<WireWidget>() {
                        w.wire.wire_state2 |= 1;
                    }
                });
            }
            let text_y = (f64::from(row_y) + f64::from(bits(0x3ba3_d70a))) as f32;
            let name = format!("PauseButtonText{index}");
            made.button_text[index] = create_text_control(
                ui,
                id,
                name.as_bytes(),
                &TextInit {
                    style: Some(b"ButtonText"),
                    position: v(bits(0x3230_0000), text_y, -1.0),
                    width: bits(0x3e8a_3d71),
                    height: bits(0x3cf5_c28f),
                    justification: 1,
                    ..TextInit::default()
                },
            );
        }
        // The title: 0x71c in single player, 0x724 in multiplayer.
        let title_ids = if single_player { 0x71c } else { 0x724 };
        prop(ui, made.title, Property::Other(0x1e, title_ids, 0));
        for index in 0..count {
            let Some((caption, tooltip)) = action_ids(actions[index]) else {
                continue;
            };
            prop(
                ui,
                made.button_text[index],
                Property::Other(0x1e, caption as usize, 0),
            );
            prop(ui, made.button_box[index], Property::ToolTip(tooltip));
        }
        made
    }

    /// `DoAction`: the row's action. Resume, the load and save window, the
    /// preferences window and the address book close the window first; the
    /// load and save window opens between `SetClientServerTickPause(true)`
    /// and `(false)` around the close, as the client serves the window's
    /// requests in order; the quit raises the yes/no box under it
    /// ([`super::confirm::open`]), and so does the disconnect.
    pub fn do_action(&mut self, ui: &mut Ui, id: NodeId, action: i32) -> Option<PauseAction> {
        use crate::client::ClientRequest;
        let taken = match action {
            0 | 1 => PauseAction::Resume,
            2 | 3 => {
                let mode = if action == 2 { 2 } else { 1 };
                ui.request(ClientRequest::ModalTick(true));
                self.resume_and_delete(ui, id);
                ui.request(ClientRequest::OpenLoadSave(mode));
                ui.request(ClientRequest::ModalTick(false));
                return Some(PauseAction::LoadSave(mode));
            }
            // The in-game preferences window: the tick held and resumed
            // around the close, the window made by the client with its
            // context in between.
            4 => {
                ui.request(ClientRequest::ModalTick(true));
                self.resume_and_delete(ui, id);
                ui.request(ClientRequest::OpenPreferences);
                ui.request(ClientRequest::ModalTick(false));
                return Some(PauseAction::Preferences);
            }
            5 => {
                // `GetIdsStringWWithRawFallback(0x75b)`, `NnConfirmOpen(this,
                // text, 0)`: the window stays.
                let text = super::arrival_text::ids_text(ui.catalogs.as_deref(), 0x75b, 0x400);
                super::confirm::open(ui, Some(id), &text, None);
                return Some(PauseAction::ConfirmQuit);
            }
            6 => {
                ui.request(ClientRequest::IntroMode(
                    crate::frame::INTRO_MODE_CHARACTERS,
                ));
                ui.post_command(crate::hud_events::USER_EXIT_GAME);
                PauseAction::AddressBook
            }
            // The mode is set before the question and stays after a no, as
            // the reference's does.
            7 => {
                ui.request(ClientRequest::IntroMode(
                    crate::frame::INTRO_MODE_SERVER_SELECT,
                ));
                let text = super::arrival_text::ids_text(ui.catalogs.as_deref(), 0x76b, 0x400);
                super::confirm::open(ui, Some(id), &text, None);
                return Some(PauseAction::ConfirmDisconnect);
            }
            _ => return None,
        };
        self.resume_and_delete(ui, id);
        Some(taken)
    }

    /// `ResumeAndDelete`: `NnModalResumeGame` (the server's tick resumed by
    /// the client as the call returns, the cursor flag put back), the mouse
    /// released, then every child deleted, `Destroy` and the window's
    /// deletion (its caller's, or the next `Update`'s).
    fn resume_and_delete(&mut self, ui: &mut Ui, id: NodeId) {
        ui.request(crate::client::ClientRequest::ModalTick(false));
        ui.cursor_drawn = self.cursor_draw_flag;
        if self.control.captured {
            self.control.captured = false;
            ui.remove_capture(id);
        }
        self.close_pending = true;
        self.resumed = true;
    }
}

fn prop(ui: &mut Ui, id: Option<NodeId>, property: Property<'_>) {
    if let Some(id) = id {
        ui.property(id, property);
    }
}

impl Widget for NnPause {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn win_control(&self) -> Option<&WinControl> {
        Some(&self.control)
    }
    fn win_control_mut(&mut self) -> Option<&mut WinControl> {
        Some(&mut self.control)
    }
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.control, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    /// `NN_Pause::Create`: the bar's panel closed (`NnMainButtonOnModalOpen`,
    /// without `NN_Exit`'s test), the navigation bar's service closed, the
    /// rollover hidden and the arrow cursor; the plane, the frame, the title
    /// and a row per action, the captions and tool tips, the draw layer 100
    /// and sub-layer 6, `NnModalPauseGame`, the input focus, the events
    /// 0x11, 0xf and 0x14; then `Win3D`'s.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        super::main_button::on_modal_open(ui);
        // `NavBarCloseService(true)`: the navigation bar's open service tab.
        crate::base::nav_services::close_open_service(ui, true);
        // `NnRolloverHideGlobal`, `MouseSetCursor("arrow", 0)`.
        hide_rollover(ui);
        ui.set_mouse_cursor(b"arrow", false);
        let actions = row_actions(self.input);
        let single_player = self.input.single_player;
        let mut made = Made::default();
        ui.lend(id, self, |ui| {
            made = Self::build(ui, id, &actions, single_player);
        });
        self.title = made.title;
        self.button_box = made.button_box;
        self.button_text = made.button_text;
        self.button_action = actions;
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = 0x64;
            n.draw_sub_layer = 6;
        }
        // `NnModalPauseGame`: the server's tick held (the client's, as this
        // returns), the cursor flag kept and forced on.
        ui.request(crate::client::ClientRequest::ModalTick(true));
        self.cursor_draw_flag = ui.cursor_drawn;
        ui.cursor_drawn = true;
        // `HudPushInputFocus`: mode 1's events (the keys' `USER_CANCEL`)
        // reach the menu alone, not the yes/no box it raises.
        ui.services.push_input_focus(id);
        for msg in [0x11, 0xf, 0x14] {
            ui.services.register_event(id, msg);
        }
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: the input focus popped; then `Event::Handler`'s and
    /// `WinControl`'s.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        ui.services.pop_input_focus(id);
        for msg in [0x11, 0xf, 0x14] {
            ui.services.unregister_event(id, msg);
        }
        base::on_delete(ui, id, &mut self.control);
    }
    /// `Update`: `WinControl`'s, the software cursor forced on, then a
    /// pending close deletes the window. A window that `ResumeAndDelete`
    /// closed leaves the cursor as it put it back (PT189).
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        if !ui.cursor_drawn && !self.resumed {
            ui.cursor_drawn = true;
        }
        if self.close_pending {
            ui.lend(id, self, |ui| {
                ui.reparent(id, None);
                ui.delete_tree(id);
            });
        }
    }
    /// `Draw`: the overlay batch flushed (`Win3DFlushBeforeOverlayDraw`),
    /// then `WinControl`'s.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        host.flush_before_overlay();
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `Slot23`: 0x3006 (the confirmation's answer) goes on to
    /// `SetProperty`: a yes posts `USER_EXIT_GAME` (0xc5), resumes the game
    /// (`NnModalResumeGame`), releases the mouse and closes the window at
    /// its next `Update`; a no does nothing. Always false.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, a: u32, _b: u32) -> bool {
        if msg == super::confirm::MSG_ANSWER && a == 1 {
            ui.post_command(0xc5);
            ui.request(crate::client::ClientRequest::ModalTick(false));
            ui.cursor_drawn = self.cursor_draw_flag;
            if self.control.captured {
                self.control.captured = false;
                ui.remove_capture(id);
            }
            self.close_pending = true;
        }
        false
    }
    /// `SetProperty`: a click (0x26) from a row's box runs its action.
    /// Nothing reaches `WinControl`'s. (0x42, the offset and the position,
    /// is [`open`]'s.)
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::FromChild {
                msg: 0x26, from, ..
            } => {
                if let Some(index) = self.button_box.iter().position(|b| *b == Some(from)) {
                    let action = self.button_action[index];
                    self.pending_action = self.do_action(ui, id, action);
                }
                0
            }
            _ => 0,
        }
    }
}

/// `NnRolloverHideGlobal`: the rollover hidden, when there is one.
fn hide_rollover(ui: &mut Ui) {
    let Some(r) = ui.rollover else { return };
    ui.with_widget(r, (), |w, ui| {
        if let Some(roll) = w
            .as_any_mut()
            .downcast_mut::<neuron_client::ui::controls::tooltip::Rollover>()
        {
            roll.hide(ui, r);
        }
    });
}

/// `WINFACTORY<NN_Pause>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnPause::default()));
}

/// `NnPauseOpen`'s make: nothing while an `NN_Pause` exists; otherwise
/// `WinFactoryCreate("NN_Pause", "NN_Pause", 0, 0)` with `input`, slot 42's
/// 0x42 with a zero offset and the mouse captured. (Its gates, a NeuroNet
/// screen, the held tick, a location in transition and the cursor without a
/// docked or flying player, are the caller's: D1180.)
pub fn open(ui: &mut Ui, input: PauseInput) -> Option<NodeId> {
    if find(ui).is_some() {
        return None;
    }
    let window = NnPause {
        input,
        ..NnPause::default()
    };
    let id = ui.create(Box::new(window), Some(CLASS_NAME), None, &mut Payload::None)?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    // Slot 42's 0x42: `SetOffset` with the zero offset, `SetPosition` at
    // the window's position; then `CaptureMouse`.
    ui.with_widget(id, (), |w, ui| {
        if let Some(p) = w.as_any_mut().downcast_mut::<NnPause>() {
            base::set_offset(ui, id, p, Vector::ZERO);
            let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
            p.set_position(ui, id, position);
            base::capture_mouse(ui, id, &mut p.control);
        }
    });
    Some(id)
}

/// `CloseNow` (`ResumeAndDelete`) on the window `id`: the mouse released,
/// the children's trees, `Destroy` and the window deleted (the tick's
/// resume is D1180's).
pub fn close_now(ui: &mut Ui, id: NodeId) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(p) = w.as_any_mut().downcast_mut::<NnPause>() {
            p.resume_and_delete(ui, id);
        }
    });
    ui.reparent(id, None);
    ui.delete_tree(id);
}

/// `NnPause::OnEvent` (the `Event::Handler` face): 0xf, 0x11 and 0x14
/// resume (`DoAction(1)`: the window closed and deleted) and are taken;
/// anything else is not.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> bool {
    if !matches!(msg, 0xf | 0x11 | 0x14) {
        return false;
    }
    let mut close = false;
    ui.with_widget(id, (), |w, ui| {
        if let Some(p) = w.as_any_mut().downcast_mut::<NnPause>() {
            p.pending_action = p.do_action(ui, id, 1);
            close = p.close_pending;
        }
    });
    if close {
        ui.reparent(id, None);
        ui.delete_tree(id);
    }
    true
}

/// `Win3DFindByClassName("NN_Pause")`.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_class_name(CLASS)
}

/// A row's click on the window `id` (`SetProperty(0x26, box)`), as its box
/// sends it; then the window deleted if the action closed it. The action
/// for the owner.
pub fn click_row(ui: &mut Ui, id: NodeId, row: usize) -> Option<PauseAction> {
    let from = ui
        .widget::<NnPause>(id)?
        .button_box
        .get(row)
        .copied()
        .flatten()?;
    ui.property(
        id,
        Property::FromChild {
            msg: 0x26,
            from,
            value: 0,
        },
    );
    let (action, close) = ui
        .widget_mut::<NnPause>(id)
        .map(|p| (p.pending_action.take(), p.close_pending))?;
    if close {
        ui.reparent(id, None);
        ui.delete_tree(id);
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ClientRequest::{ModalTick, OpenLoadSave};
    use neuron_client::ui::widescreen::Surface;

    /// The window's requests of the client, in order; anything else (a
    /// posted command) is dropped.
    fn asked(ui: &mut Ui) -> Vec<crate::client::ClientRequest> {
        let mut asked = Vec::new();
        ui.drain_requests(&mut |_, request| {
            if let Ok(r) = request.downcast::<crate::client::ClientRequest>() {
                asked.push(*r);
            }
        });
        asked
    }

    fn docked() -> PauseInput {
        PauseInput {
            single_player: true,
            docked: true,
            can_skip_scripts: true,
        }
    }

    /// `NnModalPauseGame` at the open (the tick held, the cursor forced on
    /// and its flag kept); the save row (2): the tick held and resumed
    /// around `ResumeAndDelete`, the load and save window in mode 2 asked
    /// between them, the window gone and the cursor flag put back.
    #[test]
    fn the_menu_pauses_and_the_save_row_opens_the_load_and_save_window() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        register(&mut ui.factory);
        ui.cursor_drawn = false;
        let id = open(&mut ui, docked()).expect("the menu");
        assert!(ui.cursor_drawn);
        assert_eq!(asked(&mut ui), [ModalTick(true)]);
        assert_eq!(click_row(&mut ui, id, 1), Some(PauseAction::LoadSave(2)));
        assert!(find(&ui).is_none());
        assert_eq!(
            asked(&mut ui),
            [
                ModalTick(true),
                ModalTick(false),
                OpenLoadSave(2),
                ModalTick(false)
            ]
        );
        assert!(!ui.cursor_drawn);
        // Resume (row 0): the tick resumed with the window's close.
        ui.cursor_drawn = true;
        let id = open(&mut ui, docked()).expect("the menu again");
        let _ = asked(&mut ui);
        assert_eq!(click_row(&mut ui, id, 0), Some(PauseAction::Resume));
        assert_eq!(asked(&mut ui), [ModalTick(false)]);
        assert!(find(&ui).is_none());
        // Options (row 3): the in-game preferences window asked between the
        // tick's hold and resume.
        let id = open(&mut ui, docked()).expect("the menu once more");
        let _ = asked(&mut ui);
        assert_eq!(click_row(&mut ui, id, 3), Some(PauseAction::Preferences));
        assert_eq!(
            asked(&mut ui),
            [
                ModalTick(true),
                ModalTick(false),
                crate::client::ClientRequest::OpenPreferences,
                ModalTick(false)
            ]
        );
    }

    /// Resume by a click (PT189): the click's window is gone at its next
    /// `Update`, and the cursor stays hidden where it was.
    #[test]
    fn a_click_on_resume_puts_the_cursor_back() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        register(&mut ui.factory);
        ui.cursor_drawn = false;
        let id = open(&mut ui, docked()).expect("the menu");
        ui.update_all(0.03);
        assert!(ui.cursor_drawn, "shown over the menu");
        let from = ui.widget::<NnPause>(id).unwrap().button_box[0].unwrap();
        let click = Property::FromChild {
            msg: 0x26,
            from,
            value: 0,
        };
        ui.property(id, click);
        assert!(!ui.cursor_drawn);
        ui.update_all(0.03);
        assert!(find(&ui).is_none());
        assert!(!ui.cursor_drawn);
    }

    /// The quit's "yes" (`SetProperty(0x3006, 1)`): `USER_EXIT_GAME`, the
    /// game resumed and the window deleted at its next `Update`, which also
    /// keeps the cursor drawn while the menu is up.
    #[test]
    fn the_quits_yes_resumes_and_the_next_update_deletes_the_menu() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        register(&mut ui.factory);
        let id = open(&mut ui, docked()).expect("the menu");
        let _ = asked(&mut ui);
        ui.cursor_drawn = false;
        ui.update_all(0.01);
        assert!(ui.cursor_drawn, "Update forces the cursor on");
        let _ = ui.with_widget(id, false, |w, ui| {
            w.broadcast(ui, id, super::super::confirm::MSG_ANSWER, 1, 0)
        });
        assert_eq!(asked(&mut ui), [ModalTick(false)]);
        assert!(find(&ui).is_some());
        ui.update_all(0.01);
        assert!(find(&ui).is_none());
    }

    #[test]
    fn the_rows_follow_the_mode() {
        let docked = PauseInput {
            single_player: true,
            docked: true,
            can_skip_scripts: true,
        };
        assert_eq!(row_actions(docked), [1, 2, 3, 4, 5]);
        let unskippable = PauseInput {
            can_skip_scripts: false,
            ..docked
        };
        assert_eq!(row_actions(unskippable), [1, 3, 4, 5, 0]);
        let multiplayer = PauseInput {
            single_player: false,
            ..docked
        };
        assert_eq!(row_actions(multiplayer), [1, 6, 7, 4, 5]);
        assert_eq!(action_ids(2), Some((0x71e, 0x33b)));
        assert_eq!(action_ids(0), None);
    }
}
