//! The network wait (`nn_network_operation.cpp`, the factory class
//! "NN_NetworkOperation"): a frame with a line of text over everything,
//! while the client waits for a server's answer. Escape (its key going up,
//! or `USER_CANCEL`) closes it, which cancels the wait. Before it, for the
//! wait's first seconds, an invisible window blocks the interface
//! (`nn_blocking_dialog.cpp`, "BlockingDialog").
//!
//! The port: `Create`, `Close`, `KeyEvent`, `OnEvent`, `Draw` and the entry
//! points ([`open`], [`close`], [`find`]). `ResultFn` (`+0x330`) is never
//! set in the reference.

use neuron_client::ui::children::{
    StaticInit, TextInit, create_static_control, create_text_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::{KeyMods, MouseButton};
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::Vector;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_NetworkOperation";
const CLASS_NAME: &str = "NN_NetworkOperation";

/// The blocking window's factory class and name.
pub const BLOCKING_CLASS: &[u8] = b"BlockingDialog";
const BLOCKING_CLASS_NAME: &str = "BlockingDialog";

const FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\Options\\alt-f4window.cmp";
/// The text `Create` gives itself, and `WaitForServerResponse`'s.
pub const IDS_WAITING: u32 = 0x736;
/// The events registered: 0xf (`USER_CANCEL`) closes, 0x11 is swallowed.
const EVENTS: [u32; 2] = [0xf, 0x11];
const KEY_ESCAPE: u32 = 0x1b;

/// The window (`NnNetworkOperation`), and `BlockingDialog`, which has no
/// controls, no events and nothing that closes it from inside.
#[derive(Default)]
pub struct NnNetworkOperation {
    /// It is the `BlockingDialog`.
    pub blocking: bool,
    pub control: WinControl,
    /// The cursor flag `NnModalPauseGame` returned.
    pub cursor_draw_flag: bool,
    /// `+0x33c` "ExitText".
    pub text: Option<NodeId>,
}

impl NnNetworkOperation {
    fn build(ui: &mut Ui, id: NodeId) -> Option<NodeId> {
        let frame = StaticInit {
            offset: Vector::new(0.0, 0.0, -1.0),
            no_wire_render: true,
            no_coloring: true,
            no_clear_render: true,
            ..StaticInit::default()
        };
        let _ = create_static_control(ui, id, b"ExitFrame", Some(FRAME_MESH), &frame);
        let text = create_text_control(
            ui,
            id,
            b"ExitText",
            &TextInit {
                style: Some(b"Normal"),
                position: Vector::new(0.0, f32::from_bits(0x3d71_a9fc), -1.0),
                width: f32::from_bits(0x3eb8_51ec),
                height: f32::from_bits(0x3cf5_c28f),
                ids: IDS_WAITING,
                justification: 1,
                ..TextInit::default()
            },
        );
        if let Some(t) = text.and_then(|t| ui.widget_mut::<TextControlWidget>(t)) {
            t.text.text.set_multi_line(true);
        }
        text
    }

    /// `Close`: `NnModalResumeGame`, the mouse released, then the window
    /// and its children deleted inside the call.
    fn dismiss(&mut self, ui: &mut Ui, id: NodeId) {
        ui.request(crate::client::ClientRequest::ModalTick(false));
        ui.cursor_drawn = self.cursor_draw_flag;
        base::release_mouse(ui, id, &mut self.control);
        ui.lend(id, self, |ui| ui.delete_tree(id));
    }
}

impl Widget for NnNetworkOperation {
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
    /// The constructor's timing pause and modal capture count, then
    /// `Create`: the arrow cursor, the frame, the multi-line text, the draw
    /// layer 0x6e and sub-layer 6, the game paused, the focuses and the two
    /// events; then `Win3D`'s.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        ui.request(crate::client::ClientRequest::TimingPause(true));
        ui.modal_capture_count += 1;
        ui.set_mouse_cursor(b"arrow", false);
        if self.blocking {
            self.control.half_extents = Vector::new(2.0, 2.0, 0.0);
        } else {
            let mut text = None;
            ui.lend(id, self, |ui| text = Self::build(ui, id));
            self.text = text;
        }
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = if self.blocking { 0x64 } else { 0x6e };
            n.draw_sub_layer = 6;
        }
        ui.request(crate::client::ClientRequest::ModalTick(true));
        self.cursor_draw_flag = ui.cursor_drawn;
        ui.cursor_drawn = true;
        ui.set_key_focus(Some(id));
        if !self.blocking {
            ui.services.push_input_focus(id);
            for msg in EVENTS {
                ui.services.register_event(id, msg);
            }
        }
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: the modal capture count, the focuses and the timing
    /// pause back, the events dropped.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        ui.modal_capture_count -= 1;
        ui.set_key_focus(None);
        if !self.blocking {
            ui.services.pop_input_focus(id);
            for msg in EVENTS {
                ui.services.unregister_event(id, msg);
            }
        }
        ui.request(crate::client::ClientRequest::TimingPause(false));
        base::on_delete(ui, id, &mut self.control);
    }
    /// `Draw`: the overlay batch flushed, then `WinControl`'s.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        host.flush_before_overlay();
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `KeyEvent`: Escape going up closes.
    fn key_event(&mut self, ui: &mut Ui, id: NodeId, key: u32, mods: &mut KeyMods) -> bool {
        if self.blocking || mods.0 & KeyMods::DOWN != 0 || key != KEY_ESCAPE {
            return false;
        }
        self.dismiss(ui, id);
        true
    }
    /// `SetProperty`: 0x42 is [`open`]'s; every message returns 0.
    fn property(&mut self, _ui: &mut Ui, _id: NodeId, _property: Property<'_>) -> isize {
        0
    }
}

/// `NnNetworkOperation::OnEvent`: 0xf closes the window, 0x11 is taken.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> bool {
    match msg {
        0xf => {
            dismiss(ui, id);
            true
        }
        0x11 => true,
        _ => false,
    }
}

fn dismiss(ui: &mut Ui, id: NodeId) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(n) = w.as_any_mut().downcast_mut::<NnNetworkOperation>() {
            n.dismiss(ui, id);
        }
    });
}

/// `WINFACTORY<NN_NetworkOperation>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnNetworkOperation::default()));
    factory.register(BLOCKING_CLASS_NAME, || {
        Box::new(NnNetworkOperation {
            blocking: true,
            ..NnNetworkOperation::default()
        })
    });
}

/// `NnNetworkOperationIsOpen`: the window that is up.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_class_name(CLASS)
}

/// `NnNetworkOperationOpen(ids)`: nothing while one is up; else a root
/// window, centred, with the text `ids` and the mouse captured.
pub fn open(ui: &mut Ui, ids: u32) -> Option<NodeId> {
    if find(ui).is_some() {
        return None;
    }
    let id = raise(ui, CLASS)?;
    let text = ui.widget::<NnNetworkOperation>(id).and_then(|n| n.text);
    if let Some(text) = text {
        ui.property(text, Property::Other(0x1e, ids as usize, 0));
    }
    Some(id)
}

/// A root window of `class`, centred, with the mouse captured.
fn raise(ui: &mut Ui, class: &[u8]) -> Option<NodeId> {
    let id = ui.create_by_class(Some(class), class, None, &mut Payload::None)?;
    ui.with_widget(id, (), |w, ui| {
        if let Some(n) = w.as_any_mut().downcast_mut::<NnNetworkOperation>() {
            base::set_offset(ui, id, n, Vector::ZERO);
            base::capture_mouse(ui, id, &mut n.control);
        }
    });
    Some(id)
}

/// `NnNetworkOperationClose`.
pub fn close(ui: &mut Ui) {
    if let Some(id) = find(ui) {
        dismiss(ui, id);
    }
}

/// `BlockingDialogOpen`: nothing while one is up.
pub fn open_blocking(ui: &mut Ui) {
    if ui.find_by_class_name(BLOCKING_CLASS).is_none() {
        let _ = raise(ui, BLOCKING_CLASS);
    }
}

/// `BlockingDialogClose`.
pub fn close_blocking(ui: &mut Ui) {
    if let Some(id) = ui.find_by_class_name(BLOCKING_CLASS) {
        dismiss(ui, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ClientRequest::{self, ModalTick, TimingPause};
    use neuron_client::ui::widescreen::Surface;

    fn asked(ui: &mut Ui) -> Vec<ClientRequest> {
        let mut asked = Vec::new();
        ui.drain_requests(&mut |_, request| {
            asked.push(*request.downcast::<ClientRequest>().expect("the client's"));
        });
        asked
    }

    #[test]
    fn the_blocking_window_takes_the_mouse_until_it_is_closed() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        register(&mut ui.factory);
        open_blocking(&mut ui);
        open_blocking(&mut ui);
        let id = ui.find_by_class_name(BLOCKING_CLASS).expect("the window");
        assert_eq!(ui.capture(), Some(id));
        assert!(ui.children(id).is_empty() && find(&ui).is_none());
        let escape = ui.with_widget(id, true, |w, ui| {
            w.key_event(ui, id, KEY_ESCAPE, &mut KeyMods(KeyMods::UP))
        });
        assert!(!escape);
        close_blocking(&mut ui);
        assert_eq!((ui.capture(), ui.modal_capture_count), (None, 0));
        assert!(!ui.contains(id));
    }

    #[test]
    fn the_wait_window_opens_once_and_closes_every_way() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        register(&mut ui.factory);
        ui.cursor_drawn = false;
        type Way = fn(&mut Ui, NodeId) -> bool;
        let ways: [Way; 3] = [
            |ui, _| {
                close(ui);
                true
            },
            |ui, id| on_event(ui, id, 0xf),
            |ui, id| {
                let mut key = |mods| {
                    ui.with_widget(id, false, |w, ui| {
                        w.key_event(ui, id, KEY_ESCAPE, &mut KeyMods(mods))
                    })
                };
                !key(KeyMods::DOWN) && key(KeyMods::UP)
            },
        ];
        for way in ways {
            let id = open(&mut ui, IDS_WAITING).expect("the window");
            assert_eq!(open(&mut ui, IDS_WAITING), None, "one at a time");
            assert_eq!(asked(&mut ui), [TimingPause(true), ModalTick(true)]);
            assert_eq!((find(&ui), ui.capture()), (Some(id), Some(id)));
            assert!(ui.cursor_drawn && ui.modal_capture_count == 1);
            assert!(on_event(&mut ui, id, 0x11), "swallowed");
            assert!(!on_event(&mut ui, id, 0x12));
            assert_eq!(find(&ui), Some(id));
            assert!(way(&mut ui, id));
            assert_eq!((find(&ui), ui.capture()), (None, None));
            assert_eq!(asked(&mut ui), [ModalTick(false), TimingPause(false)]);
            assert!(!ui.cursor_drawn && ui.modal_capture_count == 0);
        }
    }
}
