//! The exit dialog (`nn_exit.cpp`, the factory class "NN_Exit"): a root
//! window with a frame, a text frame, the question and two buttons with
//! their captions. The first button (0x727) quits and the second (0x728)
//! goes back. `RequestClientQuitDialog` raises it (`NnExitOpen(false)`)
//! from the main menu's cancel and its Exit caption
//! ([`crate::intro::type_select::TypeSelect`]).
//!
//! The port: the construction (`Create`'s window part, the arrow cursor,
//! the closing of the pause menu, the input focus and the events), [`open`]
//! (`NnExitOpen`), `SetProperty`'s clicks, `OnEvent`'s answers, the
//! close (`Close`), which deletes the dialog, and a quit's
//! `DestroyWindow(g_client.window)`, which the interface's services
//! ([`neuron_client::ui::services::UiServices::destroy_window`]) ask of the
//! client, the bar panel's close (`NnMainButtonOnModalOpen`),
//! `NavBarCloseService`, the server tick's hold (`NnModalPauseGame`,
//! `NnModalResumeGame`, served by the client as the call returns) and
//! `Draw`'s cursor flag and overlay flush. No ported window opens it with
//! `Update`'s immediate close (0xf003).

use neuron_client::ui::children::{
    StaticInit, TextInit, WireButtonInit, create_static_control, create_text_control,
    create_wire_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::Vector;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_Exit";
const CLASS_NAME: &str = "NN_Exit";

const FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\Options\\alt-f4window.cmp";
const TEXT_FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\Options\\alt-f4textplain.3db";

/// The events the dialog registers: 0x13 and 0x11 quit, 0x12 and 0xf
/// (`USER_CANCEL`) go back.
pub const EVENTS: [u32; 4] = [0x13, 0x12, 0xf, 0x11];

/// The dialog's answer (`Close`'s result: 0 quit, 1 back).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitAnswer {
    /// `Close(0)` and `DestroyWindow(g_client.window)`: the game window
    /// closes.
    Quit,
    /// `Close(1)`: back to where the player was.
    Back,
}

fn bits(b: u32) -> f32 {
    f32::from_bits(b)
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// The window (`NnExit`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NnExit {
    pub control: WinControl,
    /// `+0x33c` "ExitText".
    pub text: Option<NodeId>,
    /// `+0x340` "ExitButtonBox0" and "ExitButtonBox1".
    pub button_box: [Option<NodeId>; 2],
    /// `+0x348` "ExitButtonText0" and "ExitButtonText1".
    pub button_text: [Option<NodeId>; 2],
    /// `bCursorDrawFlag`: what `NnModalPauseGame` returned (D1190).
    pub cursor_draw_flag: bool,
    /// `bImmediate`: `Update` quits at once (D1296).
    pub immediate: bool,
}

#[derive(Default)]
struct Made {
    text: Option<NodeId>,
    button_box: [Option<NodeId>; 2],
    button_text: [Option<NodeId>; 2],
}

fn prop(ui: &mut Ui, id: Option<NodeId>, property: Property<'_>) {
    if let Some(id) = id {
        ui.property(id, property);
    }
}

impl NnExit {
    fn build(ui: &mut Ui, id: NodeId) -> Made {
        let mut made = Made::default();
        let _ = create_static_control(
            ui,
            id,
            b"ExitFrame",
            Some(FRAME_MESH),
            &StaticInit {
                offset: v(0.0, 0.0, -1.0),
                no_wire_render: true,
                no_coloring: true,
                no_clear_render: true,
                ..StaticInit::default()
            },
        );
        let _ = create_static_control(
            ui,
            id,
            b"ExitTextFrame",
            Some(TEXT_FRAME_MESH),
            &StaticInit {
                offset: v(0.0, bits(0x3cf5_c288), -1.0),
                no_mesh_render: true,
                no_coloring: true,
                no_clear_render: true,
                ..StaticInit::default()
            },
        );
        made.text = create_text_control(
            ui,
            id,
            b"ExitText",
            &TextInit {
                style: Some(b"PageHeader"),
                position: v(0.0, bits(0x3d0b_4394), -1.0),
                width: bits(0x3eb8_51ec),
                height: bits(0x3cf5_c28f),
                justification: 1,
                ..TextInit::default()
            },
        );
        let step = bits(0x3e4c_cccd);
        let origin = bits(0x3e6b_851e);
        let box_offset = bits(0x3e05_1eb8);
        let caption_offset = bits(0x3e05_1eb9);
        for index in 0..2 {
            // Row = i * 0.2 - 0.23 in the x87 registers, stored as a float;
            // the box and the caption add their offsets to it.
            let row = (f64::from(index as u8) * f64::from(step) - f64::from(origin)) as f32;
            let box_x = (f64::from(row) + f64::from(box_offset)) as f32;
            let caption_x = (f64::from(row) + f64::from(caption_offset)) as f32;
            let name = format!("ExitButtonBox{index}");
            made.button_box[index] = create_wire_button_control(
                ui,
                id,
                name.as_bytes(),
                &WireButtonInit {
                    sound: Some(b"ui_select_item"),
                    position: v(box_x, bits(0xbd99_999a), -1.0),
                    half_extents: v(bits(0x3db6_45a2), bits(0x3cac_0831), 0.0),
                    ..WireButtonInit::default()
                },
            );
            let name = format!("ExitButtonText{index}");
            made.button_text[index] = create_text_control(
                ui,
                id,
                name.as_bytes(),
                &TextInit {
                    style: Some(b"ButtonText"),
                    position: v(caption_x, bits(0xbd91_6873), -1.0),
                    width: bits(0x3e8a_3d71),
                    height: bits(0x3cf5_c28f),
                    justification: 1,
                    ..TextInit::default()
                },
            );
        }
        prop(ui, made.text, Property::Other(0x1e, 0x726, 0));
        prop(ui, made.button_text[0], Property::Other(0x1e, 0x727, 0));
        prop(ui, made.button_text[1], Property::Other(0x1e, 0x728, 0));
        made
    }

    /// `Close` and, on a quit, `DestroyWindow`: `NnModalResumeGame` (the
    /// server's tick resumed by the client as this returns, the cursor flag
    /// put back), the mouse released (the unset `ResultFn` is D1296's), the dialog's
    /// tree deleted with the window back in its node, so its destructor
    /// pops the input focus and drops its events, then the game window's
    /// destruction asked of the client.
    fn close(&mut self, ui: &mut Ui, id: NodeId, answer: ExitAnswer) {
        crate::client::trace_modal_request("the exit window (NN_Exit)", false);
        ui.request(crate::client::ClientRequest::ModalTick(false));
        ui.cursor_drawn = self.cursor_draw_flag;
        if self.control.captured {
            self.control.captured = false;
            ui.remove_capture(id);
        }
        ui.lend(id, self, |ui| ui.delete_tree(id));
        if answer == ExitAnswer::Quit {
            ui.services.destroy_window();
        }
    }
}

impl Widget for NnExit {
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
    /// `NnExit::Create`: the pause menu closed (`CloseNow`) and the arrow
    /// cursor; the frames, the question, the two buttons and their
    /// captions; the draw layer 0x6e and sub-layer 6, the cursor flag, the
    /// input focus and the four events; then `Win3D`'s.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        // `NnMainButtonOnModalOpen`, unless the panel is held open.
        if !super::main_button::keep_panel_open(ui) {
            super::main_button::on_modal_open(ui);
        }
        // `NavBarCloseService(true)`: the navigation bar's open service tab.
        crate::base::nav_services::close_open_service(ui, true);
        if let Some(pause) = ui.find_by_name(super::pause::CLASS) {
            super::pause::close_now(ui, pause);
        }
        ui.set_mouse_cursor(b"arrow", false);
        let mut made = Made::default();
        ui.lend(id, self, |ui| made = Self::build(ui, id));
        self.text = made.text;
        self.button_box = made.button_box;
        self.button_text = made.button_text;
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = 0x6e;
            n.draw_sub_layer = 6;
        }
        // `NnModalPauseGame`: the server's tick paused (the client's, as
        // this returns), the cursor flag kept and forced on.
        crate::client::trace_modal_request("the exit window (NN_Exit)", true);
        ui.request(crate::client::ClientRequest::ModalTick(true));
        self.cursor_draw_flag = ui.cursor_drawn;
        ui.cursor_drawn = true;
        ui.services.push_input_focus(id);
        for msg in EVENTS {
            ui.services.register_event(id, msg);
        }
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: the input focus popped; then `Event::Handler`'s
    /// (the registrations dropped) and `WinControl`'s.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        ui.services.pop_input_focus(id);
        for msg in EVENTS {
            ui.services.unregister_event(id, msg);
        }
        base::on_delete(ui, id, &mut self.control);
    }
    /// `Draw`: the cursor flag forced on, the overlay batch flushed
    /// (`Win3DFlushBeforeOverlayDraw`), then `WinControl`'s.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if !ui.cursor_drawn {
            ui.cursor_drawn = true;
        }
        host.flush_before_overlay();
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `SetProperty`: the first box's click quits, the second's goes back.
    /// (0x42, the offset and the position, is [`open`]'s.)
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
        {
            if Some(from) == self.button_box[0] {
                self.close(ui, id, ExitAnswer::Quit);
            } else if Some(from) == self.button_box[1] {
                self.close(ui, id, ExitAnswer::Back);
            }
        }
        0
    }
}

/// `NnExit::OnEvent` (the `Event::Handler` face): 0xf and 0x12 go back,
/// 0x11 and 0x13 quit; anything else is not taken. Either answer closes
/// the dialog. The answer, `None` when not taken.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> Option<ExitAnswer> {
    let answer = match msg {
        0xf | 0x12 => ExitAnswer::Back,
        0x11 | 0x13 => ExitAnswer::Quit,
        _ => return None,
    };
    ui.with_widget(id, (), |w, ui| {
        if let Some(e) = w.as_any_mut().downcast_mut::<NnExit>() {
            e.close(ui, id, answer);
        }
    });
    Some(answer)
}

/// A click on the dialog `id`'s button `index` (0 quit, 1 back), as the box
/// sends it, which closes the dialog. The answer.
pub fn click(ui: &mut Ui, id: NodeId, index: usize) -> Option<ExitAnswer> {
    let from = ui.widget::<NnExit>(id)?.button_box.get(index).copied()??;
    let answer = if index == 0 {
        ExitAnswer::Quit
    } else {
        ExitAnswer::Back
    };
    ui.property(
        id,
        Property::FromChild {
            msg: 0x26,
            from,
            value: 0,
        },
    );
    Some(answer)
}

/// `WINFACTORY<NN_Exit>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnExit::default()));
}

/// `Win3DFindByClassName("NN_Exit")`.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_class_name(CLASS)
}

/// `NnExitOpen(immediate)`: nothing while an `NN_Exit` exists; otherwise
/// the root window made, slot 42's 0x42 with a zero offset, `bImmediate`
/// and the mouse captured.
pub fn open(ui: &mut Ui, immediate: bool) -> Option<NodeId> {
    if find(ui).is_some() {
        return None;
    }
    let id = ui.create(
        Box::new(NnExit::default()),
        Some(CLASS_NAME),
        None,
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    ui.with_widget(id, (), |w, ui| {
        if let Some(e) = w.as_any_mut().downcast_mut::<NnExit>() {
            base::set_offset(ui, id, e, Vector::ZERO);
            let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
            e.set_position(ui, id, position);
            e.immediate = immediate;
            base::capture_mouse(ui, id, &mut e.control);
        }
    });
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client_services::{ClientServiceState, ClientServices};
    use crate::hud_events::{EventServices, Handler, HudEvents};
    use neuron_client::ui::widescreen::Surface;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// An interface with the client's services stack: the dispatcher's
    /// over the client's state.
    struct Client {
        ui: Ui,
        events: Rc<RefCell<HudEvents>>,
        state: Rc<RefCell<ClientServiceState>>,
        /// The open dialog's children.
        tree: Vec<NodeId>,
    }

    fn client() -> Client {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let events = Rc::new(RefCell::new(HudEvents::default()));
        let state = Rc::new(RefCell::new(ClientServiceState::default()));
        ui.services = Box::new(EventServices {
            inner: Box::new(ClientServices {
                inner: Box::new(neuron_client::ui::services::NoServices),
                state: Rc::clone(&state),
            }),
            events: Rc::clone(&events),
        });
        Client {
            ui,
            events,
            state,
            tree: Vec::new(),
        }
    }

    fn open_dialog(c: &mut Client) -> NodeId {
        let dialog = open(&mut c.ui, false).expect("NN_Exit");
        c.tree = c.ui.children(dialog);
        assert_eq!(
            c.tree.len(),
            7,
            "the frames, the text, the boxes, the captions"
        );
        let events = c.events.borrow();
        assert_eq!(events.input_focus(), Some(dialog));
        for msg in EVENTS {
            assert_eq!(events.handlers(msg, 0), [Handler::Node(dialog)]);
        }
        dialog
    }

    /// The dialog and its tree gone, its focus and events dropped, and the
    /// window's destruction asked of the client only on a quit.
    fn assert_closed(c: &Client, dialog: NodeId, quit: bool) {
        assert!(!c.ui.contains(dialog));
        assert!(find(&c.ui).is_none());
        assert!(
            c.tree.iter().all(|&n| !c.ui.contains(n)),
            "its tree deleted"
        );
        let events = c.events.borrow();
        assert_eq!(events.input_focus(), None);
        assert!(events.is_empty(), "the dialog's events dropped");
        assert_eq!(c.state.borrow().destroy_window, quit);
    }

    #[test]
    fn each_button_closes_the_dialog_and_the_quit_destroys_the_window() {
        for (index, answer) in [(1, ExitAnswer::Back), (0, ExitAnswer::Quit)] {
            let mut c = client();
            let dialog = open_dialog(&mut c);
            assert_eq!(click(&mut c.ui, dialog, index), Some(answer));
            assert_closed(&c, dialog, answer == ExitAnswer::Quit);
        }
    }

    fn asked(ui: &mut Ui) -> Vec<crate::client::ClientRequest> {
        let mut asked = Vec::new();
        ui.drain_requests(&mut |_, request| {
            asked.push(
                *request
                    .downcast::<crate::client::ClientRequest>()
                    .expect("the client's"),
            );
        });
        asked
    }

    /// `NnModalPauseGame` at the open and `NnModalResumeGame` at the close:
    /// the server's tick paused and resumed through the client, the cursor
    /// flag forced on and then put back.
    #[test]
    fn the_dialog_holds_the_tick_and_the_cursor_while_it_is_up() {
        use crate::client::ClientRequest::ModalTick;
        let mut c = client();
        c.ui.cursor_drawn = false;
        let dialog = open_dialog(&mut c);
        assert!(c.ui.cursor_drawn);
        assert_eq!(asked(&mut c.ui), [ModalTick(true)]);
        assert_eq!(click(&mut c.ui, dialog, 1), Some(ExitAnswer::Back));
        assert!(!c.ui.cursor_drawn, "the flag it found put back");
        assert_eq!(asked(&mut c.ui), [ModalTick(false)]);
    }

    #[test]
    fn each_event_closes_the_dialog_through_the_dispatcher() {
        for (msg, quit) in [(0xf, false), (0x12, false), (0x11, true), (0x13, true)] {
            let mut c = client();
            let dialog = open_dialog(&mut c);
            // Another event is not taken and keeps the dialog.
            assert!(!crate::hud_events::dispatch(&mut c.ui, &c.events, 0x14, 1));
            assert!(c.ui.contains(dialog));
            assert!(crate::hud_events::dispatch(&mut c.ui, &c.events, msg, 1));
            assert_closed(&c, dialog, quit);
        }
    }

    #[test]
    fn the_answers_of_on_event() {
        let mut c = client();
        let dialog = open_dialog(&mut c);
        assert_eq!(on_event(&mut c.ui, dialog, 0x14), None);
        assert_eq!(on_event(&mut c.ui, dialog, 0x12), Some(ExitAnswer::Back));
        assert_closed(&c, dialog, false);
        let dialog = open_dialog(&mut c);
        assert_eq!(on_event(&mut c.ui, dialog, 0x11), Some(ExitAnswer::Quit));
        assert_closed(&c, dialog, true);
    }
}
