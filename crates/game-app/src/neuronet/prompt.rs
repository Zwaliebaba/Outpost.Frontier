//! The prompt (`nn_prompt.cpp`, the factory class "NN_Prompt"): a root
//! window with the NN_Error frame, the prompt's rich text, in mode 0 a
//! password edit box and an OK button, in modes 1 and 2 a yes and a no
//! button, and the X box. The three entry points raise it and run a modal
//! loop until it closes:
//! - `NnPromptRunTextEntry` (mode 0), the multiplayer server's password;
//! - `NnPromptRunYesNo` (mode 1), the main menu's online-play notice
//!   ([`crate::intro::type_select`]'s multiplayer, ids 0x601eb);
//! - `NnPromptRunChoice` (mode 2), the LAN or Internet choice that follows
//!   it, with the captions given.
//!
//! The port: the construction (`Create`), the entry points' head
//! ([`raise`], [`centre`]), `SetPromptIds`, `SetPromptRdl`,
//! `SetButtonRdl`, `OnEvent`'s, `Slot23`'s and `SetProperty`'s answers,
//! `CopyEditText`, the close (`Close`), the entry points' answers
//! ([`yes_no_result`], [`choice_result`]) and `Draw`'s overlay batch flush
//! (`Win3DFlushBeforeOverlayDraw`), and the modal loop (`PumpWhilePromptUp`):
//! [`run_yes_no`] and its like mark the prompt as a caller's, the
//! client runs the loop's frames while it is up
//! ([`crate::frame::tick_client_frame`]) and the caller gets the answer
//! ([`MSG_MODAL_ANSWER`]). The text entry's caller, the server list's
//! password, is P6.1's multiplayer client (D1200).

use std::rc::Rc;

use neuron_client::text::rdl::{Justify, RdlNode, RenderDisplayList, load_ids};
use neuron_client::ui::children::{
    ButtonInit, StaticInit, WireButtonInit, create_button_control, create_rich_text_win,
    create_rich_text_wire_button_control, create_static_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::rich_text_edit::RichTextEditWin;
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::controls::wire::WireWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{ChildMessage, DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::Vector;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_Prompt";
const CLASS_NAME: &str = "NN_Prompt";

const FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\errorexplanation.cmp";
const EXIT_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\X.3db";
const SELECT_SOUND: &[u8] = b"ui_select_item";

/// The edit box's fixed style (`StyleNode(0x9ca4)`).
const EDIT_STYLE: u16 = 0x9ca4;
/// The text entry's prompt style (`NnPromptRunTextEntry`'s 0x5c12).
const TEXT_ENTRY_STYLE: u16 = 0x5c12;
/// The buttons' caption style (`SetButtonRdl`'s `StyleNode(0x828b)`).
const CAPTION_STYLE: u16 = 0x828b;

/// The payload of the three entry points (`FNnPromptPayload`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PromptPayload {
    /// The OK or yes button's tool tip; 0 keeps the mode's default.
    pub yes_tooltip: i32,
    /// The no button's tool tip.
    pub no_tooltip: i32,
    /// 0 text entry, 1 yes or no, 2 a choice of two.
    pub mode: i32,
}

/// An answer: the result the entry point reads (`*Result`) and, in mode 0,
/// the edit box's text (`CopyEditText`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PromptAnswer {
    pub result: i32,
    pub text: Option<Vec<u16>>,
}

fn bits(b: u32) -> f32 {
    f32::from_bits(b)
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// The window (`NnPrompt`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NnPrompt {
    pub control: WinControl,
    /// `+0x33c`, the payload's mode.
    pub mode: i32,
    /// The payload (`Create`'s data), set before the window is made.
    pub payload: PromptPayload,
    /// `+0x340` "PromptText".
    pub text: Option<NodeId>,
    /// `+0x344` "PromptEdit" (mode 0).
    pub edit: Option<NodeId>,
    /// `+0x348` "PromptExit".
    pub exit_box: Option<NodeId>,
    /// `+0x34c` "PromptNo".
    pub no_box: Option<NodeId>,
    /// `+0x350` "PromptOk" or "PromptYes".
    pub yes_box: Option<NodeId>,
    /// `+0x338`: whether the entry point reads the edit box's text.
    pub wants_text: bool,
    /// The answer given (`*Result`, `*EditText`); the window deletes itself
    /// after it.
    pub answer: Option<PromptAnswer>,
    /// The caller an entry point's modal loop answers (`PumpWhilePromptUp`'s
    /// return into the entry point), `None` for a prompt opened without one.
    pub modal: Option<ModalCaller>,
}

/// The caller of an entry point's modal loop: the window whose code waits
/// for the answer, and which of its prompts it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModalCaller {
    pub owner: NodeId,
    pub tag: u32,
}

/// The message an entry point's caller gets when its prompt has answered
/// (`Slot23`'s broadcast face, port-only): the caller's tag and the result
/// (`*Result`, as a word).
pub const MSG_MODAL_ANSWER: u32 = 0x7f00_0001;

#[derive(Default)]
struct Made {
    text: Option<NodeId>,
    edit: Option<NodeId>,
    exit_box: Option<NodeId>,
    no_box: Option<NodeId>,
    yes_box: Option<NodeId>,
}

impl NnPrompt {
    fn build(ui: &mut Ui, id: NodeId, payload: PromptPayload) -> Made {
        let mode = payload.mode;
        let mut made = Made::default();
        let frame = StaticInit {
            offset: v(0.0, 0.0, bits(0xbfd9_999a)),
            no_wire_render: true,
            no_coloring: true,
            no_clear_render: true,
            ..StaticInit::default()
        };
        let _ = create_static_control(ui, id, b"PromptFrame", Some(FRAME_MESH), &frame);
        made.text = create_rich_text_win(
            ui,
            id,
            b"PromptText",
            bits(0x3f33_3333),
            bits(0x3e19_999a),
            v(bits(0xbeb3_3333), bits(0x3df5_c28f), -1.0),
            true,
        );
        if mode == 0 {
            made.edit = ui.create_by_class(
                Some(b"PromptEdit"),
                b"RichTextEditWin",
                Some(id),
                &mut Payload::None,
            );
        }
        if let Some(edit) = made.edit {
            init_edit(ui, edit);
        }
        let yes_tooltip = if payload.yes_tooltip != 0 {
            payload.yes_tooltip
        } else if mode == 0 {
            0xd48
        } else {
            0
        };
        let extents = v(bits(0x3d4c_cccd), bits(0x3c8b_4396), 0.0);
        let row = bits(0xbd85_1eb8);
        let button = |position, tooltip, caption_ids| WireButtonInit {
            sound: Some(SELECT_SOUND),
            position,
            half_extents: extents,
            tooltip,
            caption_ids,
            ..WireButtonInit::default()
        };
        if mode == 0 {
            made.yes_box = create_rich_text_wire_button_control(
                ui,
                id,
                b"PromptOk",
                &button(v(0.0, row, -1.0), yes_tooltip, 0x411),
            );
        } else if mode == 1 || mode == 2 {
            let (yes_caption, no_caption) = if mode == 1 { (0x4dc, 0x4dd) } else { (0, 0) };
            made.yes_box = create_rich_text_wire_button_control(
                ui,
                id,
                b"PromptYes",
                &button(v(bits(0xbd8f_5c29), row, -1.0), yes_tooltip, yes_caption),
            );
            made.no_box = create_rich_text_wire_button_control(
                ui,
                id,
                b"PromptNo",
                &button(
                    v(bits(0x3d8f_5c29), row, -1.0),
                    payload.no_tooltip,
                    no_caption,
                ),
            );
        }
        made.exit_box = create_button_control(
            ui,
            id,
            b"PromptExit",
            Some(EXIT_MESH),
            &ButtonInit {
                sound: Some(SELECT_SOUND),
                position: v(bits(0x3eb0_a3d7), bits(0x3dd7_0a3d), -1.0),
                half_extents: v(bits(0x3ca3_d70a), bits(0x3ca3_d70a), 0.0),
                ..ButtonInit::default()
            },
        );
        made
    }

    /// The events `Create` registers: mode 1 0x13, 0x12 and 0xf; mode 2
    /// 0xf only.
    fn events(&self) -> &'static [u32] {
        match self.mode {
            1 => &[0x13, 0x12, 0xf],
            2 => &[0xf],
            _ => &[],
        }
    }

    /// `CopyEditText`: the edit box's text, when the box exists and the
    /// entry point asked for it.
    fn copy_edit_text(&self, ui: &Ui) -> Option<Vec<u16>> {
        if !self.wants_text {
            return None;
        }
        let edit = ui.widget::<RichTextEditWin>(self.edit?)?;
        Some(edit.get_text(0x400).0)
    }

    /// The answer with the edit box's text, the mouse released (`Close`'s
    /// and `SetProperty`'s `ReleaseMouse`); the caller deletes the tree.
    fn answer(&mut self, ui: &mut Ui, id: NodeId, result: i32) {
        let text = self.copy_edit_text(ui);
        self.answer = Some(PromptAnswer { result, text });
        if self.control.captured {
            self.control.captured = false;
            ui.remove_capture(id);
        }
    }
}

/// `Create`'s edit box: its size and attach offset, no frame, password
/// mode, the fixed style 0x9ca4, IME off, the prefix (centred, a space),
/// the display rebuilt and the box activated.
fn init_edit(ui: &mut Ui, edit: NodeId) {
    ui.with_widget(edit, (), |w, ui| {
        let Some(e) = w.as_any_mut().downcast_mut::<RichTextEditWin>() else {
            return;
        };
        e.win
            .base
            .set_norm_size_in(ui, edit, bits(0x3f19_999a), bits(0x3cf5_c28f));
        e.win
            .base
            .set_attach_offset(ui, edit, v(bits(0xbe99_999a), bits(0xbc75_c28f), -1.0));
        e.win.base.draw_frame = false;
        e.set_password_mode(true);
        e.set_fixed_style(true);
        e.set_ime_enabled(ui, edit, false);
        Rc::make_mut(&mut e.fixed_style_list).push(RdlNode::Style(EDIT_STYLE));
        let prefix = Rc::make_mut(&mut e.prefix);
        *prefix = RenderDisplayList::new();
        prefix.push(RdlNode::Justify(Justify::from_value(1)));
        prefix.push(RdlNode::TextPtr(vec![u16::from(b' ')]));
        e.rebuild_display();
        e.activate(ui, edit);
    });
}

impl Widget for NnPrompt {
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
    /// `NnPrompt::Create`: `Win3D`'s first, the arrow cursor, the frame,
    /// the text, the mode's edit box and buttons, the X box, the draw layer
    /// 0x6e and sub-layer 6, the mode's events and the key focus. The
    /// constructor's modal capture count comes with it.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        ui.modal_capture_count += 1;
        if !ui.base_create(id, parent) {
            return false;
        }
        ui.set_mouse_cursor(b"arrow", false);
        self.mode = self.payload.mode;
        let payload = self.payload;
        let mut made = Made::default();
        ui.lend(id, self, |ui| made = Self::build(ui, id, payload));
        self.text = made.text;
        self.edit = made.edit;
        self.exit_box = made.exit_box;
        self.no_box = made.no_box;
        self.yes_box = made.yes_box;
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = 0x6e;
            n.draw_sub_layer = 6;
        }
        for &msg in self.events() {
            ui.services.register_event(id, msg);
        }
        ui.set_key_focus(Some(id));
        true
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
        for &msg in self.events() {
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
    /// `Slot23`: 0xf003 answers 0 and 0xf004 answers 1, each closing;
    /// anything else goes to `WinControl`'s, which takes nothing here.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        let result = match msg {
            0xf003 => 0,
            0xf004 => 1,
            _ => return false,
        };
        self.answer(ui, id, result);
        true
    }
    /// `Slot23` from the edit box: Escape is 0xf003, Enter 0xf004.
    fn child_message(&mut self, ui: &mut Ui, id: NodeId, message: &ChildMessage) -> bool {
        let msg = match message {
            ChildMessage::EditEscape { .. } => 0xf003,
            ChildMessage::EditEnter { .. } => 0xf004,
            _ => return false,
        };
        self.broadcast(ui, id, msg, 0, 0)
    }
    /// `SetProperty`'s clicks (0x26): the X box answers 0; the no box 3 in
    /// mode 2 and 0 otherwise; the OK or yes box 2 in mode 2 and 1
    /// otherwise. Each closes the window. (0x42, the offset and the
    /// position, is [`centre`]'s.) Every path returns 0.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
        {
            let from = Some(from);
            let result = if from == self.exit_box {
                0
            } else if from == self.no_box {
                if self.mode == 2 { 3 } else { 0 }
            } else if from == self.yes_box {
                if self.mode == 2 { 2 } else { 1 }
            } else {
                return 0;
            };
            self.answer(ui, id, result);
        }
        0
    }
}

/// The answer given, then the window deleted with its children (`Close`'s
/// and `Win3DDeleteTree`'s order); an entry point's caller then gets the
/// answer ([`MSG_MODAL_ANSWER`]), its loop having found no prompt.
fn finish(ui: &mut Ui, id: NodeId) -> Option<PromptAnswer> {
    let (answer, caller) = ui
        .widget::<NnPrompt>(id)
        .map_or((None, None), |p| (p.answer.clone(), p.modal));
    if let Some(answer) = &answer {
        ui.delete_tree(id);
        if let Some(caller) = caller {
            answer_caller(ui, caller, answer.clone());
        }
    }
    answer
}

/// `NnPrompt::OnEvent` (the `Event::Handler` face): 0x13 answers 1, 0xf
/// and 0x12 answer 0, each closing; anything else is not taken.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> Option<PromptAnswer> {
    let result = match msg {
        0x13 => 1,
        0xf | 0x12 => 0,
        _ => return None,
    };
    ui.with_widget(id, (), |w, ui| {
        if let Some(p) = w.as_any_mut().downcast_mut::<NnPrompt>() {
            p.answer(ui, id, result);
        }
    });
    finish(ui, id)
}

/// `Slot23(msg, 0, 0)`, then the window deleted when it answered.
pub fn slot23(ui: &mut Ui, id: NodeId, msg: u32) -> Option<PromptAnswer> {
    if !ui.send_broadcast(id, msg, 0, 0) {
        return None;
    }
    finish(ui, id)
}

/// Which of the prompt's boxes a click is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromptBox {
    /// "PromptOk" or "PromptYes".
    Yes,
    /// "PromptNo".
    No,
    /// "PromptExit", the X.
    Exit,
}

/// A click on the box `which` of the prompt `id`, as the box sends it
/// (`SetProperty(0x26, box)`), then the window deleted. The answer.
pub fn click(ui: &mut Ui, id: NodeId, which: PromptBox) -> Option<PromptAnswer> {
    let from = {
        let p = ui.widget::<NnPrompt>(id)?;
        match which {
            PromptBox::Yes => p.yes_box,
            PromptBox::No => p.no_box,
            PromptBox::Exit => p.exit_box,
        }
    }?;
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

/// `WINFACTORY<NN_Prompt>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnPrompt::default()));
}

/// `Win3DFindByClassName("NN_Prompt")`.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_class_name(CLASS)
}

/// The entry points' head (`RaisePrompt`): the prompt that is up, as it
/// is (the payload then goes nowhere), or a new root window made with the
/// payload.
pub fn raise(ui: &mut Ui, payload: PromptPayload) -> Option<NodeId> {
    if let Some(found) = find(ui) {
        return Some(found);
    }
    let window = NnPrompt {
        payload,
        ..NnPrompt::default()
    };
    let id = ui.create(Box::new(window), Some(CLASS_NAME), None, &mut Payload::None)?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    Some(id)
}

/// `CentrePrompt` (`SetProperty(0x42, {0, 0, 0})`: the offset zeroed and
/// the position set again), then the mouse captured, as each entry point
/// does next.
pub fn centre(ui: &mut Ui, id: NodeId) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(p) = w.as_any_mut().downcast_mut::<NnPrompt>() {
            base::set_offset(ui, id, p, Vector::ZERO);
            let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
            p.set_position(ui, id, position);
        }
    });
}

fn capture(ui: &mut Ui, id: NodeId) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(p) = w.as_any_mut().downcast_mut::<NnPrompt>() {
            base::capture_mouse(ui, id, &mut p.control);
        }
    });
}

fn with_rich_text(ui: &mut Ui, id: Option<NodeId>, f: impl FnOnce(&mut RichTextWin)) {
    if let Some(w) = id.and_then(|t| ui.widget_mut::<RichTextWin>(t)) {
        f(w);
    }
}

/// `SetPromptIds(ids, style)`: nothing without the text window or for ids
/// 0; else a list of the style and the ids' text, which replaces the
/// text's content only when the ids load. No trailing paragraph is
/// removed.
pub fn set_prompt_ids(ui: &mut Ui, id: NodeId, ids: u32, style: u16) {
    let Some(text) = ui.widget::<NnPrompt>(id).and_then(|p| p.text) else {
        return;
    };
    if ids == 0 {
        return;
    }
    let mut list = RenderDisplayList::new();
    list.push(RdlNode::Style(style));
    let loaded = ui
        .catalogs
        .clone()
        .is_some_and(|c| load_ids(&mut list, &c, ids));
    if loaded {
        with_rich_text(ui, Some(text), |w| {
            w.clear_content();
            w.append_content(&list);
        });
    }
}

/// `SetPromptRdl(text, style)`: the text's content replaced by the style
/// and `text`.
pub fn set_prompt_rdl(ui: &mut Ui, id: NodeId, text: &RenderDisplayList, style: u16) {
    let window = ui.widget::<NnPrompt>(id).and_then(|p| p.text);
    with_rich_text(ui, window, |w| {
        w.clear_content();
        w.append_node(&RdlNode::Style(style));
        w.append_content(text);
    });
}

/// `SetButtonRdl(which, caption)`: the yes (0) or no (1) box's caption
/// replaced by the style 0x828b, centred, and `caption`; anything else does
/// nothing.
pub fn set_button_rdl(ui: &mut Ui, id: NodeId, which: i32, caption: &RenderDisplayList) {
    let Some(p) = ui.widget::<NnPrompt>(id) else {
        return;
    };
    let button = match which {
        0 => p.yes_box,
        1 => p.no_box,
        _ => return,
    };
    let window = button
        .and_then(|b| ui.widget::<WireWidget>(b))
        .and_then(|w| w.wire.caption);
    with_rich_text(ui, window, |w| {
        w.clear_content();
        w.append_node(&RdlNode::Style(CAPTION_STYLE));
        w.append_node(&RdlNode::Justify(Justify::from_value(1)));
        w.append_content(caption);
    });
}

/// `NnPromptRunYesNo`'s set-up: the prompt raised in mode 1 with the tool
/// tips, centred, the text of `ids` in `style`, the mouse captured. The
/// caller runs the frames until [`find`] has no prompt (D1200), then reads
/// the answer with [`yes_no_result`].
pub fn open_yes_no(
    ui: &mut Ui,
    ids: u32,
    style: u16,
    yes_tooltip: i32,
    no_tooltip: i32,
) -> Option<NodeId> {
    let id = raise(
        ui,
        PromptPayload {
            yes_tooltip,
            no_tooltip,
            mode: 1,
        },
    )?;
    centre(ui, id);
    set_prompt_ids(ui, id, ids, style);
    capture(ui, id);
    Some(id)
}

/// `NnPromptRunChoice`'s set-up: the prompt raised in mode 2, centred, the
/// text and the two captions, the mouse captured. The answer goes through
/// [`choice_result`].
pub fn open_choice(
    ui: &mut Ui,
    text: &RenderDisplayList,
    style: u16,
    yes_caption: &RenderDisplayList,
    no_caption: &RenderDisplayList,
) -> Option<NodeId> {
    let id = raise(
        ui,
        PromptPayload {
            yes_tooltip: 0,
            no_tooltip: 0,
            mode: 2,
        },
    )?;
    centre(ui, id);
    set_prompt_rdl(ui, id, text, style);
    set_button_rdl(ui, id, 0, yes_caption);
    set_button_rdl(ui, id, 1, no_caption);
    capture(ui, id);
    Some(id)
}

/// `NnPromptRunTextEntry`'s set-up: the prompt raised in mode 0 with the
/// OK box's tool tip, centred, the text of `ids` in the style 0x5c12, the
/// edit box seeded with `text`, the mouse captured; the answer's text is
/// the box's. The answer goes through [`yes_no_result`] (OK is 1).
pub fn open_text_entry(ui: &mut Ui, ids: u32, text: &[u16], ok_tooltip: i32) -> Option<NodeId> {
    let id = raise(
        ui,
        PromptPayload {
            yes_tooltip: ok_tooltip,
            no_tooltip: 0,
            mode: 0,
        },
    )?;
    centre(ui, id);
    set_prompt_ids(ui, id, ids, TEXT_ENTRY_STYLE);
    let edit = ui.widget_mut::<NnPrompt>(id).and_then(|p| {
        p.wants_text = true;
        p.edit
    });
    if let Some(e) = edit.and_then(|e| ui.widget_mut::<RichTextEditWin>(e)) {
        e.set_text(text, None);
    }
    capture(ui, id);
    Some(id)
}

/// `NnPromptRunYesNo(ids, style, false, yes, no)`: [`open_yes_no`], the
/// prompt marked as `caller`'s modal loop. While it is up the client runs
/// the loop's frames in place of its own (`PumpWhilePromptUp`,
/// [`crate::frame::tick_client_frame`]); when it has answered, `caller`
/// gets [`MSG_MODAL_ANSWER`] with its tag and the result. `None` when no
/// prompt was raised, which answers 0 at once in the reference (the loop
/// finds no prompt).
pub fn run_yes_no(
    ui: &mut Ui,
    ids: u32,
    style: u16,
    yes_tooltip: i32,
    no_tooltip: i32,
    caller: ModalCaller,
) -> Option<NodeId> {
    let id = open_yes_no(ui, ids, style, yes_tooltip, no_tooltip)?;
    mark_modal(ui, id, caller);
    Some(id)
}

/// [`run_yes_no`] with a text of the port's own instead of the ids'.
pub fn run_yes_no_text(ui: &mut Ui, text: &str, style: u16, caller: ModalCaller) -> Option<NodeId> {
    let id = run_yes_no(ui, 0, style, 0, 0, caller)?;
    let mut list = RenderDisplayList::new();
    list.push(RdlNode::Justify(Justify::Center));
    list.push(RdlNode::Text(text.encode_utf16().collect()));
    set_prompt_rdl(ui, id, &list, style);
    Some(id)
}

/// `NnPromptRunTextEntry(ids, &text, false, ok_tooltip)`:
/// [`open_text_entry`] as `caller`'s modal loop, as [`run_yes_no`]. The
/// caller takes the text entered with [`take_entered_text`] while it gets
/// its answer; it counts only for the result 1.
pub fn run_text_entry(
    ui: &mut Ui,
    ids: u32,
    text: &[u16],
    ok_tooltip: i32,
    caller: ModalCaller,
) -> Option<NodeId> {
    let id = open_text_entry(ui, ids, text, ok_tooltip)?;
    mark_modal(ui, id, caller);
    Some(id)
}

/// [`run_text_entry`] with a text of the port's own instead of the ids',
/// for a line everyone may read: the edit box shows what is typed.
pub fn run_text_entry_text(ui: &mut Ui, text: &str, caller: ModalCaller) -> Option<NodeId> {
    let id = run_text_entry(ui, 0, &[], 0, caller)?;
    let edit = ui.widget::<NnPrompt>(id).and_then(|p| p.edit);
    if let Some(e) = edit.and_then(|e| ui.widget_mut::<RichTextEditWin>(e)) {
        e.set_password_mode(false);
    }
    let mut list = RenderDisplayList::new();
    list.push(RdlNode::Justify(Justify::Center));
    list.push(RdlNode::Text(text.encode_utf16().collect()));
    set_prompt_rdl(ui, id, &list, TEXT_ENTRY_STYLE);
    Some(id)
}

/// The text of the edit box of the prompt that is answering its caller
/// (`*EditText`), once.
#[must_use]
pub fn take_entered_text() -> Option<Vec<u16>> {
    ENTERED.with(std::cell::RefCell::take)
}

/// The caller answered: the text put where it can take it, then
/// [`MSG_MODAL_ANSWER`].
fn answer_caller(ui: &mut Ui, caller: ModalCaller, answer: PromptAnswer) {
    ENTERED.with(|t| t.replace(answer.text));
    ui.send_broadcast(
        caller.owner,
        MSG_MODAL_ANSWER,
        caller.tag,
        answer.result.cast_unsigned(),
    );
    ENTERED.with(|t| t.replace(None));
}

fn mark_modal(ui: &mut Ui, id: NodeId, caller: ModalCaller) {
    if let Some(p) = ui.widget_mut::<NnPrompt>(id) {
        p.modal = Some(caller);
    }
}

thread_local! {
    /// An entry point's prompt that answered and closed during its loop's
    /// frame, whose caller the frame's end answers (the loop's test at the
    /// end of its iteration).
    static CLOSED: std::cell::RefCell<Option<(ModalCaller, PromptAnswer)>> =
        const { std::cell::RefCell::new(None) };
    /// The text [`take_entered_text`] hands to the caller being answered.
    static ENTERED: std::cell::RefCell<Option<Vec<u16>>> =
        const { std::cell::RefCell::new(None) };
}

/// An entry point's modal loop is running: the prompt (`NN_Prompt`, the
/// loop's `Win3DFindByClassName`) is up and has a caller, or it closed this
/// frame and its caller has not had the answer yet.
#[must_use]
pub fn modal_running(ui: &Ui) -> bool {
    CLOSED.with_borrow(Option::is_some)
        || find(ui)
            .and_then(|id| ui.widget::<NnPrompt>(id))
            .is_some_and(|p| p.modal.is_some())
}

/// An entry point's prompt that answered is deleted at once (`Close`, which
/// the reference makes inside the answering call); its caller gets the
/// answer at the end of the loop's frame ([`finish_modal`]).
pub fn close_answered(ui: &mut Ui) {
    let Some(id) = find(ui) else {
        return;
    };
    let Some((caller, answer)) = ui
        .widget::<NnPrompt>(id)
        .and_then(|p| Some((p.modal?, p.answer.clone()?)))
    else {
        return;
    };
    ui.delete_tree(id);
    CLOSED.with(|c| c.replace(Some((caller, answer))));
}

/// The end of a modal loop's frame (the loop finding no prompt): a prompt
/// that answered is deleted, and its caller gets the answer
/// ([`MSG_MODAL_ANSWER`]), the entry point returning into the caller's
/// code, which may raise the next prompt. True when a caller was answered.
pub fn finish_modal(ui: &mut Ui) -> bool {
    close_answered(ui);
    let Some((caller, answer)) = CLOSED.with(std::cell::RefCell::take) else {
        return false;
    };
    answer_caller(ui, caller, answer);
    true
}

/// `NnPromptRunYesNo`'s result: yes only for 1.
#[must_use]
pub fn yes_no_result(answer: &PromptAnswer) -> bool {
    answer.result == 1
}

/// `NnPromptRunChoice`'s result over the caller's choice `preset`: `None`
/// (false) for 0; the yes box (2) chooses 0 and the no box (3) 1; any
/// other result keeps the preset.
#[must_use]
pub fn choice_result(answer: &PromptAnswer, preset: i32) -> Option<i32> {
    match answer.result {
        0 => None,
        2 => Some(0),
        3 => Some(1),
        _ => Some(preset),
    }
}
