//! The error box (`nn_error.cpp`, the factory class "NN_Error"): the
//! NN_Error frame, the explanation, an OK button with its caption and the
//! title "OutpostFrontier Encountered an Error". Its dismissal goes to the
//! parent's slot 23 as `(0x3006, 0, 0)`.
//!
//! Single-player callers:
//! - the load and save window, when the server counted failed saves
//!   (`NnErrorOpen(0x5cd, this)`, non-blocking, over that window);
//! - the single-player character select's failed delete (0x73b, 0x73c,
//!   blocking through `NnErrorRunModal`);
//! - the fatal-error path's narrow message (`NnErrorRunModalMessage`).
//!
//! The port: the construction (`Create`), [`open`] (`NnErrorOpen` and
//! `NnErrorRunModal`'s head: the find, the make, the offset, the title
//! hidden, the explanation's ids, the mouse capture), [`open_message`]
//! (`NnErrorRunModalMessage`'s head: the title shown, the message as the
//! explanation), `KeyEvent`'s, `SetProperty`'s and `OnEvent`'s dismissals
//! and the dismissal itself (`Dismiss`). Left for later (D1220): the
//! modal loops of `NnErrorRunModal` and `NnErrorRunModalMessage`, whose
//! caller runs the client's frames until [`find`] has no box. The client
//! timing pause of the constructor and the destructor and the server tick
//! of `NnModalPauseGame` and `NnModalResumeGame` are the client's, served
//! as the call that made them returns; `Draw` flushes the overlay batch.

use neuron_client::ui::children::{
    StaticInit, TextInit, WireButtonInit, create_static_control, create_text_control,
    create_wire_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::{KeyMods, MouseButton};
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::Vector;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_Error";
const CLASS_NAME: &str = "NN_Error";

const FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\errorexplanation.cmp";
const SELECT_SOUND: &[u8] = b"ui_select_item";

/// The title `Create` sets (`SetProperty(0x1d, ...)`).
pub const TITLE_TEXT: &str = "OutpostFrontier Encountered an Error";

/// The dismissal's message to the parent's slot 23.
pub const MSG_DISMISSED: u32 = 0x3006;

/// The events the box registers (`RegisterEvent`): 0xf (`USER_CANCEL`) and
/// 0x11, each dismissing.
pub const EVENTS: [u32; 2] = [0xf, 0x11];

/// The keys that dismiss when they go down: Escape and Enter.
const KEY_ESCAPE: u32 = 0x1b;
const KEY_ENTER: u32 = 0x0d;

fn bits(b: u32) -> f32 {
    f32::from_bits(b)
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// The window (`NnError`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NnError {
    pub control: WinControl,
    /// `+0x330`, the cursor flag `NnModalPauseGame` returns.
    pub cursor_draw_flag: bool,
    /// `+0x334` "Text", the explanation.
    pub text: Option<NodeId>,
    /// `+0x338` "ErrorOkayButton".
    pub okay_button: Option<NodeId>,
    /// `+0x33c` "ErrorOkayText".
    pub okay_text: Option<NodeId>,
    /// `+0x340` "ErrorDialogTitle".
    pub title: Option<NodeId>,
    /// Set by the dismissal; the box deletes itself after it.
    pub dismissed: bool,
}

#[derive(Default)]
struct Made {
    text: Option<NodeId>,
    okay_button: Option<NodeId>,
    okay_text: Option<NodeId>,
    title: Option<NodeId>,
}

/// A text control's string made multi-line (`bMultiLine = 1` and the
/// layout invalidated, unless it already is).
fn multi_line(ui: &mut Ui, text: Option<NodeId>) {
    if let Some(t) = text.and_then(|t| ui.widget_mut::<TextControlWidget>(t)) {
        t.text.text.set_multi_line(true);
    }
}

impl NnError {
    fn build(ui: &mut Ui, id: NodeId) -> Made {
        let mut made = Made::default();
        let frame = StaticInit {
            offset: v(0.0, 0.0, bits(0xbfd9_999a)),
            no_wire_render: true,
            no_coloring: true,
            no_clear_render: true,
            ..StaticInit::default()
        };
        let _ = create_static_control(ui, id, b"Frame", Some(FRAME_MESH), &frame);
        made.text = create_text_control(
            ui,
            id,
            b"Text",
            &TextInit {
                style: Some(b"SubHeader"),
                position: v(0.0, 0.0, -1.0),
                width: bits(0x3f07_ae14),
                height: bits(0x3e08_b439),
                ids: 0,
                justification: 1,
                ..TextInit::default()
            },
        );
        multi_line(ui, made.text);
        made.okay_button = create_wire_button_control(
            ui,
            id,
            b"ErrorOkayButton",
            &WireButtonInit {
                sound: Some(SELECT_SOUND),
                position: v(bits(0xbc44_9ba6), bits(0xbd99_999a), -1.0),
                half_extents: v(bits(0x3e08_3127), bits(0x3cd4_fdf4), 0.0),
                ..WireButtonInit::default()
            },
        );
        made.okay_text = create_text_control(
            ui,
            id,
            b"ErrorOkayText",
            &TextInit {
                style: Some(b"ButtonText"),
                position: v(bits(0xbcbc_6a7f), bits(0xbdb8_51ec), -1.0),
                width: bits(0x3e21_cac1),
                height: bits(0x3d75_c28f),
                ids: 0x411,
                justification: 1,
                ..TextInit::default()
            },
        );
        made.title = create_text_control(
            ui,
            id,
            b"ErrorDialogTitle",
            &TextInit {
                style: Some(b"PageHeader"),
                position: v(bits(0xbe6c_8b44), bits(0x3def_9db2), -1.0),
                width: bits(0x3ee6_6666),
                height: bits(0x3d75_c28f),
                ids: 0x3e8,
                justification: 1,
                corner_anchor: true,
                ..TextInit::default()
            },
        );
        multi_line(ui, made.title);
        if let Some(t) = made.title {
            let title: Vec<u16> = TITLE_TEXT.encode_utf16().collect();
            ui.property(t, Property::SetText(Some(&title)));
        }
        made
    }

    /// `Dismiss`'s part inside the widget: the parent's slot 23 with
    /// `(0x3006, 0, 0)` when there is a parent, `NnModalResumeGame` (the
    /// server's tick resumed by the client as the call returns, the cursor
    /// flag put back) and the mouse released. The box is deleted with its children
    /// right after ([`finish`]).
    fn dismiss(&mut self, ui: &mut Ui, id: NodeId) {
        self.dismissed = true;
        if let Some(parent) = ui.parent(id) {
            let _ = ui.send_broadcast(parent, MSG_DISMISSED, 0, 0);
        }
        crate::client::trace_modal_request("the error window (NN_Error)", false);
        ui.request(crate::client::ClientRequest::ModalTick(false));
        ui.cursor_drawn = self.cursor_draw_flag;
        if self.control.captured {
            self.control.captured = false;
            ui.remove_capture(id);
        }
    }
}

impl Widget for NnError {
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
    /// `NnError::Create` (with the constructor's modal capture count): the
    /// arrow cursor, the frame, the multi-line explanation, the OK button
    /// and its caption, the multi-line title with its text, the draw layer
    /// 0x6e and sub-layer 6, the cursor flag, the key focus, the input
    /// focus and the two events; then `Win3D`'s.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        // The constructor's `PushClientTimingPause`, served by the client as
        // this returns.
        ui.request(crate::client::ClientRequest::TimingPause(true));
        ui.modal_capture_count += 1;
        ui.set_mouse_cursor(b"arrow", false);
        let mut made = Made::default();
        ui.lend(id, self, |ui| made = Self::build(ui, id));
        self.text = made.text;
        self.okay_button = made.okay_button;
        self.okay_text = made.okay_text;
        self.title = made.title;
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = 0x6e;
            n.draw_sub_layer = 6;
        }
        // `NnModalPauseGame`: the server's tick paused (the client's, as
        // this returns), the cursor flag kept and forced on.
        crate::client::trace_modal_request("the error window (NN_Error)", true);
        ui.request(crate::client::ClientRequest::ModalTick(true));
        self.cursor_draw_flag = ui.cursor_drawn;
        ui.cursor_drawn = true;
        ui.set_key_focus(Some(id));
        ui.services.push_input_focus(id);
        for msg in EVENTS {
            ui.services.register_event(id, msg);
        }
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: the modal capture count back, the key focus
    /// cleared, the input focus popped, the timing pause popped (served by
    /// the client as the call returns); then `Event::Handler`'s (the
    /// registrations dropped) and `WinControl`'s.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        ui.modal_capture_count -= 1;
        ui.set_key_focus(None);
        ui.services.pop_input_focus(id);
        for msg in EVENTS {
            ui.services.unregister_event(id, msg);
        }
        ui.request(crate::client::ClientRequest::TimingPause(false));
        base::on_delete(ui, id, &mut self.control);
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
    /// `KeyEvent`: Escape or Enter going down (modifier bit 2) dismisses;
    /// anything else is not taken. The box itself is deleted by
    /// [`key_event`] once the widget is back in the tree.
    fn key_event(&mut self, ui: &mut Ui, id: NodeId, key: u32, mods: &mut KeyMods) -> bool {
        if mods.0 & KeyMods::DOWN == 0 || (key != KEY_ESCAPE && key != KEY_ENTER) {
            return false;
        }
        self.dismiss(ui, id);
        true
    }
    /// `SetProperty`: a click on the OK box (0x26) dismisses. (0x42, the
    /// offset and the position, is [`open`]'s.) Every path returns 0.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
            && Some(from) == self.okay_button
        {
            self.dismiss(ui, id);
        }
        0
    }
}

/// The rest of `Dismiss` once the widget is back in the tree: every child
/// deleted, `Destroy` and the box's deletion (`Win3DDeleteTree`'s order),
/// when the box was dismissed. Whether it was.
fn finish(ui: &mut Ui, id: NodeId) -> bool {
    let dismissed = ui.widget::<NnError>(id).is_some_and(|e| e.dismissed);
    if dismissed {
        ui.delete_tree(id);
    }
    dismissed
}

/// `NnError::OnEvent` (the `Event::Handler` face): 0xf and 0x11 dismiss;
/// anything else is not taken.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> bool {
    if !EVENTS.contains(&msg) {
        return false;
    }
    ui.with_widget(id, (), |w, ui| {
        if let Some(e) = w.as_any_mut().downcast_mut::<NnError>() {
            e.dismiss(ui, id);
        }
    });
    finish(ui, id)
}

/// A key sent to the box (`KeyEvent`), then the box deleted when it was
/// dismissed. Whether the key was taken.
pub fn key_event(ui: &mut Ui, id: NodeId, key: u32, mods: KeyMods) -> bool {
    let mut mods = mods;
    let taken = ui.with_widget(id, false, |w, ui| w.key_event(ui, id, key, &mut mods));
    let _ = finish(ui, id);
    taken
}

/// A click on the OK box, as the box sends it (`SetProperty(0x26, box)`),
/// then the box deleted. Whether it was dismissed.
pub fn click_okay(ui: &mut Ui, id: NodeId) -> bool {
    let Some(from) = ui.widget::<NnError>(id).and_then(|e| e.okay_button) else {
        return false;
    };
    ui.property(
        id,
        Property::FromChild {
            msg: 0x26,
            from,
            value: 0,
        },
    );
    finish(ui, id)
}

/// `WINFACTORY<NN_Error>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnError::default()));
}

/// `NnErrorFind` (`Win3DFindByClassName("NN_Error")`).
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_class_name(CLASS)
}

/// The head `NnErrorOpen` and `NnErrorRunModalMessage` share: nothing
/// while a box exists; else the box made under `parent`, slot 42's 0x42
/// with a zero offset, the title's visibility (`Flags & 0xfc` or `| 3`).
fn raise(ui: &mut Ui, parent: Option<NodeId>, show_title: bool) -> Option<NodeId> {
    if find(ui).is_some() {
        return None;
    }
    let id = ui.create(
        Box::new(NnError::default()),
        Some(CLASS_NAME),
        parent,
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    let mut title = None;
    ui.with_widget(id, (), |w, ui| {
        if let Some(e) = w.as_any_mut().downcast_mut::<NnError>() {
            base::set_offset(ui, id, e, Vector::ZERO);
            let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
            e.set_position(ui, id, position);
            title = e.title;
        }
    });
    if let Some(n) = title.and_then(|t| ui.node_mut(t)) {
        if show_title {
            n.flags |= 3;
        } else {
            n.flags &= 0xfc;
        }
    }
    Some(id)
}

fn capture(ui: &mut Ui, id: NodeId) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(e) = w.as_any_mut().downcast_mut::<NnError>() {
            base::capture_mouse(ui, id, &mut e.control);
        }
    });
}

/// `NnErrorOpen(ids, parent)`, also `NnErrorRunModal`'s head: nothing while
/// a box exists; else the box made under `parent`, centred, the title
/// hidden, the explanation set to the text of `ids` (`SetProperty(0x1e)`)
/// and the mouse captured. For `NnErrorRunModal` the caller then runs its
/// frames until [`find`] has no box (D1220).
pub fn open(ui: &mut Ui, ids: u32, parent: Option<NodeId>) -> Option<NodeId> {
    let id = raise(ui, parent, false)?;
    let text = ui.widget::<NnError>(id).and_then(|e| e.text);
    if let Some(t) = text {
        ui.property(t, Property::Other(0x1e, ids as usize, 0));
    }
    capture(ui, id);
    Some(id)
}

/// `NnErrorRunModalMessage(message)`'s head: nothing while a box exists;
/// else a root box, centred, the title shown, the narrow `message` widened
/// (`mbstowcs`, at most 0x400 characters) as the explanation
/// (`SetProperty(0x1d)`) and the mouse captured. The loop is D1220's.
pub fn open_message(ui: &mut Ui, message: &[u8]) -> Option<NodeId> {
    let id = raise(ui, None, true)?;
    let wide: Vec<u16> = message
        .iter()
        .take_while(|&&b| b != 0)
        .take(0x3ff)
        .map(|&b| u16::from(b))
        .collect();
    let text = ui.widget::<NnError>(id).and_then(|e| e.text);
    if let Some(t) = text {
        ui.property(t, Property::SetText(Some(&wide)));
    }
    capture(ui, id);
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ClientRequest::{ModalTick, TimingPause};
    use neuron_client::ui::widescreen::Surface;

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

    /// The constructor's `PushClientTimingPause` and `NnModalPauseGame` at
    /// the open; `NnModalResumeGame` at the dismissal and the destructor's
    /// `PopClientTimingPause`, in the reference's order; the cursor flag
    /// forced on and then put back.
    #[test]
    fn the_box_pauses_the_timing_and_the_tick_while_it_is_up() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        ui.cursor_drawn = false;
        let id = open(&mut ui, 0x5cd, None).expect("NN_Error");
        assert!(ui.cursor_drawn);
        assert_eq!(asked(&mut ui), [TimingPause(true), ModalTick(true)]);
        assert!(click_okay(&mut ui, id));
        assert!(find(&ui).is_none());
        assert!(!ui.cursor_drawn, "the flag it found put back");
        assert_eq!(asked(&mut ui), [ModalTick(false), TimingPause(false)]);
    }
}
