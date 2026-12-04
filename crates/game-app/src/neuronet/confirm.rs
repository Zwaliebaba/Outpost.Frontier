//! The yes/no box (`nn_confirm.cpp`, the factory class "NN_Confirm"): a
//! frame, the question, and a yes and a no button with their captions. Its answer goes to the parent's
//! slot 23 as `(0x3006, 1 = yes / 0 = no, 0)`.
//!
//! The pause menu's quit raises it with ids 0x75b
//! ([`super::pause::NnPause`], `NnConfirmOpen(this, text, 0)`); the load
//! and save window's delete and overwrite questions follow with their
//! actions (D1181).
//!
//! The single-player Load Game page's Delete Game raises it with ids 0x75c
//! and the save's name ([`open_formatted`], `NnConfirmOpenFormatted`).
//!
//! The port: the construction (`Create`), [`open`] (`NnConfirmOpen`'s
//! find, make, offset and mouse capture), [`open_formatted`], `SetProperty`'s clicks and
//! offset, `OnEvent`'s answers, the answer's close (`Answer`) and `Draw`'s
//! overlay batch flush (`Win3DFlushBeforeOverlayDraw`), and the invalid
//! button's report. `SetProperty(0xf003)` (a no, as `OnEvent(0xf)`) is
//! answered as the reference's; no ported window sends it.

use neuron_client::ui::children::{
    StaticInit, TextInit, WireButtonInit, create_static_control, create_text_control,
    create_wire_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::Vector;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_Confirm";
const CLASS_NAME: &str = "NN_Confirm";

const FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\Options\\alt-f4window.cmp";

/// The answer's message to the parent's slot 23.
pub const MSG_ANSWER: u32 = 0x3006;

/// The events the box registers (`RegisterEvent`): 0x13 and 0x11 say yes,
/// 0x12 and 0xf (`USER_CANCEL`) say no.
pub const EVENTS: [u32; 4] = [0x13, 0x12, 0xf, 0x11];

fn bits(b: u32) -> f32 {
    f32::from_bits(b)
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// `a + b` in the x87 registers, stored as a float.
fn add(a: f32, b: f32) -> f32 {
    (f64::from(a) + f64::from(b)) as f32
}

/// `a - b` in the x87 registers, stored as a float.
fn sub(a: f32, b: f32) -> f32 {
    (f64::from(a) - f64::from(b)) as f32
}

/// The window (`NN_Confirm`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NnConfirm {
    pub control: WinControl,
    /// The question (`FNnConfirmPayload::Text`), UTF-16.
    pub question: Vec<u16>,
    /// The question's style (`FNnConfirmPayload::Style`).
    pub style: Vec<u8>,
    /// `+0x330` "Confirm_deleteBox".
    pub frame: Option<NodeId>,
    /// `+0x334` "Confirm_delTxt".
    pub text: Option<NodeId>,
    /// `+0x338` "Confirm_delBtnYes".
    pub yes_box: Option<NodeId>,
    /// `+0x33c` "Confirm_delBtnNo".
    pub no_box: Option<NodeId>,
    /// `+0x340` "Confirm_delBtnYesText".
    pub yes_text: Option<NodeId>,
    /// `+0x344` "Confirm_delBtnNoText".
    pub no_text: Option<NodeId>,
    /// The answer given (`Answer`'s argument); the box deletes itself after it.
    pub answer: Option<u32>,
}

#[derive(Default)]
struct Made {
    frame: Option<NodeId>,
    text: Option<NodeId>,
    yes_box: Option<NodeId>,
    no_box: Option<NodeId>,
    yes_text: Option<NodeId>,
    no_text: Option<NodeId>,
}

impl NnConfirm {
    fn build(ui: &mut Ui, id: NodeId, question: &[u16], style: &[u8]) -> Made {
        let mut made = Made::default();
        // The base (-0.018, 0, -1) and the frame at base + (0.02, 0.015, 0).
        let base = [bits(0xbc93_74bc), 0.0f32, -1.0f32];
        let delta = [bits(0x3ca3_d70a), bits(0x3c75_c28f), 0.0f32];
        let frame = StaticInit {
            offset: v(
                add(base[0], delta[0]),
                add(base[1], delta[1]),
                add(base[2], delta[2]),
            ),
            no_wire_render: true,
            no_coloring: true,
            no_clear_render: true,
            ..StaticInit::default()
        };
        made.frame = create_static_control(ui, id, b"Confirm_deleteBox", Some(FRAME_MESH), &frame);
        let row = bits(0x3d4c_cccd);
        let text_x = bits(0x3ccc_cccd);
        let yes_x = bits(0x3dae_147b);
        let no_x = bits(0x3e05_1eb8);
        made.text = create_text_control(
            ui,
            id,
            b"Confirm_delTxt",
            &TextInit {
                style: Some(style),
                position: v(add(base[0], text_x), add(base[1], row), base[2]),
                width: bits(0x3ecc_cccd),
                height: bits(0x3df5_c28f),
                ids: 0x4ad,
                justification: 1,
                ..TextInit::default()
            },
        );
        // The question's string goes multi-line, then takes the text.
        if let Some(t) = made
            .text
            .and_then(|t| ui.widget_mut::<TextControlWidget>(t))
        {
            t.text.text.set_multi_line(true);
        }
        if let Some(t) = made.text {
            ui.property(t, Property::SetText(Some(question)));
        }
        let extents = v(bits(0x3db8_51ec), bits(0x3cac_0831), 0.0);
        let yes_position = v(sub(base[0], yes_x), sub(base[1], row), base[2]);
        let no_position = v(add(base[0], no_x), sub(base[1], row), base[2]);
        made.yes_box = create_wire_button_control(
            ui,
            id,
            b"Confirm_delBtnYes",
            &WireButtonInit {
                position: yes_position,
                half_extents: extents,
                ..WireButtonInit::default()
            },
        );
        made.no_box = create_wire_button_control(
            ui,
            id,
            b"Confirm_delBtnNo",
            &WireButtonInit {
                position: no_position,
                half_extents: extents,
                ..WireButtonInit::default()
            },
        );
        let caption = |position, ids| TextInit {
            style: Some(b"ButtonText"),
            position,
            width: bits(0x3e8a_3d71),
            height: bits(0x3cf5_c28f),
            ids,
            justification: 1,
            ..TextInit::default()
        };
        made.yes_text = create_text_control(
            ui,
            id,
            b"Confirm_delBtnYesText",
            &caption(yes_position, 0x4dc),
        );
        made.no_text = create_text_control(
            ui,
            id,
            b"Confirm_delBtnNoText",
            &caption(no_position, 0x4dd),
        );
        made
    }
}

impl Widget for NnConfirm {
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
    /// `NN_Confirm::Create`: the frame, the multi-line question, the two
    /// buttons and their captions, the draw layer 0x6e and sub-layer 7, the
    /// four events, the key focus and the modal capture count; then
    /// `Win3D`'s.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let question = std::mem::take(&mut self.question);
        let style = std::mem::take(&mut self.style);
        let mut made = Made::default();
        ui.lend(id, self, |ui| made = Self::build(ui, id, &question, &style));
        self.question = question;
        self.style = style;
        self.frame = made.frame;
        self.text = made.text;
        self.yes_box = made.yes_box;
        self.no_box = made.no_box;
        self.yes_text = made.yes_text;
        self.no_text = made.no_text;
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = 0x6e;
            n.draw_sub_layer = 7;
        }
        for msg in EVENTS {
            ui.services.register_event(id, msg);
        }
        ui.set_key_focus(Some(id));
        ui.modal_capture_count += 1;
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: the modal capture count back and the key focus
    /// cleared; then `Event::Handler`'s (the registrations dropped) and
    /// `WinControl`'s.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        ui.modal_capture_count -= 1;
        ui.set_key_focus(None);
        for msg in EVENTS {
            ui.services.unregister_event(id, msg);
        }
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
    /// `Slot23`: everything goes on to `SetProperty`, whose 0xf003 (a no,
    /// as `OnEvent(0xf)`) no ported window sends (D1190); always false.
    fn broadcast(&mut self, _ui: &mut Ui, _id: NodeId, _msg: u32, _a: u32, _b: u32) -> bool {
        false
    }
    /// `SetProperty`: the yes or no box's click answers. (0x42, the offset
    /// and the position, is [`open`]'s.) Every path returns 0.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
        {
            let answer = if Some(from) == self.yes_box {
                1
            } else if Some(from) == self.no_box {
                0
            } else {
                neuron_core::diag::dump(
                    neuron_core::diag::DumpFlags::ERROR,
                    "Client\\nn\\NN_LoadSave.cpp(1455) : *** ERROR: Invalid button in confirmation dialog\n",
                );
                return 0;
            };
            self.answer = Some(answer);
            answer_close(ui, id, &mut self.control, answer);
        }
        0
    }
}

/// `Answer(yes)`: the parent's slot 23 with `(0x3006, yes, 0)` when there
/// is a parent, the mouse released; the box is deleted with its children
/// right after (`delete this`, see [`finish_answer`]).
fn answer_close(ui: &mut Ui, id: NodeId, control: &mut WinControl, answer: u32) {
    if let Some(parent) = ui.parent(id) {
        let _ = ui.send_broadcast(parent, MSG_ANSWER, answer, 0);
    }
    if control.captured {
        control.captured = false;
        ui.remove_capture(id);
    }
}

/// The rest of `Answer` once the widget is back in the tree: every child
/// deleted, `Destroy` and the box's deletion (`Win3DDeleteTree`'s order).
fn finish_answer(ui: &mut Ui, id: NodeId) {
    ui.delete_tree(id);
}

/// `NN_Confirm::OnEvent` (the `Event::Handler` face): 0xf and 0x12 say no,
/// 0x11 and 0x13 say yes; anything else is not taken.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> bool {
    let answer = match msg {
        0xf | 0x12 => 0,
        0x11 | 0x13 => 1,
        _ => return false,
    };
    ui.with_widget(id, (), |w, ui| {
        if let Some(c) = w.as_any_mut().downcast_mut::<NnConfirm>() {
            c.answer = Some(answer);
            answer_close(ui, id, &mut c.control, answer);
        }
    });
    finish_answer(ui, id);
    true
}

/// A click on the box `id`'s yes (`true`) or no button, as the button sends
/// it (`SetProperty(0x26, box)`), then the box deleted. The answer.
pub fn click(ui: &mut Ui, id: NodeId, yes: bool) -> Option<u32> {
    let from = {
        let c = ui.widget::<NnConfirm>(id)?;
        if yes { c.yes_box } else { c.no_box }
    }?;
    ui.property(
        id,
        Property::FromChild {
            msg: 0x26,
            from,
            value: 0,
        },
    );
    let answer = ui.widget::<NnConfirm>(id).and_then(|c| c.answer);
    if answer.is_some() {
        finish_answer(ui, id);
    }
    answer
}

/// `WINFACTORY<NN_Confirm>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnConfirm::default()));
}

/// `Win3DFindByClassName("NN_Confirm")`.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_class_name(CLASS)
}

/// `NnConfirmOpen(parent, text, style)`: nothing while an `NN_Confirm`
/// exists; otherwise the box made under `parent` with the question and the
/// style (`None`: "ConfirmText"), slot 42's 0x42 with a zero offset and the
/// mouse captured.
pub fn open(
    ui: &mut Ui,
    parent: Option<NodeId>,
    question: &[u16],
    style: Option<&[u8]>,
) -> Option<NodeId> {
    if find(ui).is_some() {
        return None;
    }
    let window = NnConfirm {
        question: question.to_vec(),
        style: style.unwrap_or(b"ConfirmText").to_vec(),
        ..NnConfirm::default()
    };
    let id = ui.create(
        Box::new(window),
        Some(CLASS_NAME),
        parent,
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    ui.with_widget(id, (), |w, ui| {
        if let Some(c) = w.as_any_mut().downcast_mut::<NnConfirm>() {
            base::set_offset(ui, id, c, Vector::ZERO);
            let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
            c.set_position(ui, id, position);
            base::capture_mouse(ui, id, &mut c.control);
        }
    });
    Some(id)
}

/// The question `NnConfirmOpenFormatted` formats (`%s` takes the name).
pub const FORMATTED_IDS: u32 = 0x75c;

/// `NnConfirmOpenFormatted(parent, name, style)` (`nn_confirm.cpp:249-268`):
/// the text of ids 0x75c (`GetIdsStringWWithRawFallback` into 0x400
/// characters) with `name` for its `%s` (`swprintf` into 0x400
/// characters), the style "ConfirmPlayerText" when none is given, then
/// [`open`]'s find, make, offset and mouse capture.
pub fn open_formatted(
    ui: &mut Ui,
    parent: Option<NodeId>,
    name: &[u16],
    style: Option<&[u8]>,
) -> Option<NodeId> {
    let mut format = ui.ids_string(FORMATTED_IDS);
    format.truncate(0x3ff);
    // `%s` reads the name up to its terminator.
    let name = &name[..name.iter().position(|&u| u == 0).unwrap_or(name.len())];
    let mut question = super::arrival_text::format_strings(&format, &[name]);
    question.truncate(0x3ff);
    open(
        ui,
        parent,
        &question,
        Some(style.unwrap_or(b"ConfirmPlayerText")),
    )
}
