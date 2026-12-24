//! The chat's input line (`chat_text_input.cpp`, the factory class
//! "ChatTextInputDisplay"; the one window is named "CTID"): an edit box
//! that opens with the name of whom it writes to, over a tiled background.
//!
//! Enter sends the text to the target and closes the line, Escape closes
//! it, and the arrow keys Up and Down go through the players and channels
//! ([`Chat::previous_target`], [`Chat::next_target`]).

use std::rc::Rc;

use neuron_client::text::rdl::{RdlNode, RenderDisplayList};
use neuron_client::ui::control::WinControl;
use neuron_client::ui::controls::rich_text_edit::{EVENT_KEY, RichTextEditWin};
use neuron_client::ui::factory::Factory;
use neuron_client::ui::immediate::{capability, primitive, render_state};
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::services::HudRecord;
use neuron_client::ui::tree::{
    ACTIVE, ChildMessage, DrawHost, NodeId, Payload, Property, Ui, Widget,
};
use neuron_core::math::{Matrix, Transform, Vector};

use crate::hud_events::USER_PAUSE;

use super::state::{ChatHandle, GROUP, LOCAL, NONE, SYSTEM, UNIVERSE, append_ids_text};

/// The factory class.
pub const CLASS: &str = "ChatTextInputDisplay";
/// The window's name.
pub const NAME: &[u8] = b"CTID";

/// `G_ChatImageRoot` and "chat.txm", and the texture in it.
const BACKGROUND_FILE: &[u8] = b"Interface\\NeuroNet\\Chat\\chat.txm";
const BACKGROUND_TEXTURE: &[u8] = b"ChatBackground";
/// One tile's size, and the quad's colour (`kChatBgColor`).
const TILE: (f32, f32) = (0.08, 0.0533);
const BACKGROUND_COLOR: [u8; 4] = [0x00, 0x00, 0x80, 0xB0];

/// `NormWidth`, `NormHeight`.
const SIZE: (f32, f32) = (0.46, 0.065);
/// `ChatSetInputOpen`'s place: `G_ChatInputX`, below the centre.
const PLACE: [f32; 3] = [0.46 * -0.5, -0.265, -1.0];
/// The longest line.
const MAX_LENGTH: i32 = 0x50;

/// The targets with a text of their own, in `Create`'s order: the text's
/// id and the reference's debug text.
const PREFIXES: [(u32, u32, &str); 5] = [
    (SYSTEM, 0x6003B, "DEBUG - system"),
    (LOCAL, 0x6003A, "DEBUG - local"),
    (GROUP, 0x60039, "DEBUG - group"),
    (NONE, 0x60038, "DEBUG - console"),
    (UNIVERSE, 0x6003C, "DEBUG - universe"),
];

/// `SetTarget`'s style and frame colour (R, G, B, A).
const fn look(target: u32) -> (u16, [u8; 4]) {
    match target {
        SYSTEM => (0xD801, [0x87, 0xC3, 0xE0, 0xFF]),
        LOCAL => (0x1D9D, [0x3B, 0xBF, 0x1D, 0xFF]),
        GROUP => (0xBA28, [0xFF, 0x7E, 0xFD, 0xFF]),
        UNIVERSE => (0xD681, [0xFF; 4]),
        NONE => (0x73F7, [0x3B, 0xBF, 0x1D, 0xFF]),
        _ => (0x8283, [0x3B, 0xBF, 0x1D, 0xFF]),
    }
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// `ChatTextInputDisplay`.
#[derive(Default)]
pub struct ChatTextInput {
    pub edit: RichTextEditWin,
    chat: ChatHandle,
    /// `+0x534`: the table's generation last looked at.
    table_generation: i32,
    /// `+0x539`: the line closes when its message is sent.
    close_after_send: bool,
    /// `+0x568`: whom the line writes to.
    pub target: u32,
    /// The five targets' names, in [`PREFIXES`]' order.
    prefixes: Vec<Rc<RenderDisplayList>>,
    /// The background's texture record, once looked for.
    background: Option<Option<u32>>,
}

impl ChatTextInput {
    /// `SetTarget`: the frame's colour, the text the line opens with (a
    /// space, the target's name and "->") and the style of what is typed.
    /// The display is made anew by [`RichTextEditWin::rebuild_display`].
    pub fn set_target(&mut self, target: u32) {
        let (style, color) = look(target);
        self.edit.win.base.frame_color = color;
        self.target = target;
        let mut list = RenderDisplayList::new();
        list.push(RdlNode::Style(style));
        list.push(RdlNode::Text(units(" ")));
        if let Some(at) = PREFIXES.iter().position(|p| p.0 == target) {
            if let Some(name) = self.prefixes.get(at) {
                list.nodes.extend(name.nodes.iter().cloned());
            }
        } else if let Some(name) = self.chat.borrow().table.name(target) {
            list.nodes.extend(name.nodes.iter().cloned());
        }
        list.push(RdlNode::Text(units("->")));
        self.edit.prefix = Rc::new(list);
        self.edit.fixed_style_list = Rc::new(RenderDisplayList {
            nodes: vec![RdlNode::Style(style)],
        });
    }

    /// `SetTarget`, then `RebuildDisplay`.
    pub fn retarget(&mut self, target: u32) {
        self.set_target(target);
        self.edit.rebuild_display();
    }

    /// `ChatSetInputOpen(true)` on the line: the chat's target, shown with
    /// the input focus, closed after one message.
    fn open(&mut self, ui: &mut Ui, id: NodeId) {
        self.close_after_send = true;
        let target = self.chat.borrow().target;
        // The reference changes the shown prefix in place (D474).
        self.retarget(target);
        self.edit.activate(ui, id);
        // `OnActivated`.
        ui.services.register_event(id, USER_PAUSE);
        self.edit.set_max_length(MAX_LENGTH);
        self.edit.win.set_layout_flag(true);
        self.edit.win.base.keep_scrolled_to_end = true;
    }

    /// `ChatSetInputOpen(false)` on the line: emptied and hidden, the input
    /// focus given up.
    fn close(&mut self, ui: &mut Ui, id: NodeId) {
        self.edit.clear_text(ui, id);
        // `OnDeactivating`.
        ui.services.unregister_event(id, USER_PAUSE);
        self.edit.deactivate(ui, id, true);
    }

    /// `OnKeyDown`: Enter, Escape, Up and Down of an open line; every other
    /// key is the edit box's.
    fn on_key_down(&mut self, ui: &mut Ui, id: NodeId, record: &HudRecord) -> bool {
        if record.down && ui.node(id).is_some_and(|n| n.flags & ACTIVE != 0) {
            match record.key {
                0x0D => {
                    if !self.edit.cells.is_empty() {
                        let text = Rc::clone(&self.edit.text_display);
                        self.chat.borrow_mut().submit(self.target, &text);
                    }
                    self.edit.clear_text(ui, id);
                    if self.close_after_send {
                        self.close(ui, id);
                        self.close_after_send = false;
                    }
                    return true;
                }
                0x1B => {
                    self.close(ui, id);
                    return true;
                }
                0x26 => {
                    let target = self.chat.borrow().previous_target(self.target);
                    self.retarget(target);
                    return true;
                }
                0x28 => {
                    let target = self.chat.borrow().next_target(self.target);
                    self.retarget(target);
                    return true;
                }
                _ => {}
            }
        }
        self.edit.on_key_down(ui, id, record)
    }

    /// `OnEvent`: the pause command closes the line and is posted on (which
    /// opens the pause menu); a key is [`ChatTextInput::on_key_down`]'s,
    /// everything else the edit box's.
    pub fn on_event(&mut self, ui: &mut Ui, id: NodeId, msg: u32, record: &HudRecord) -> bool {
        match msg {
            USER_PAUSE => {
                self.close(ui, id);
                ui.post_command(USER_PAUSE);
                true
            }
            EVENT_KEY => self.on_key_down(ui, id, record),
            _ => self.edit.on_event(ui, id, msg, record),
        }
    }

    /// `FChatBackground::Draw`: the tiled texture over the line's box,
    /// blended, without the depth test; nothing without the texture.
    fn draw_background(&mut self, host: &mut dyn DrawHost, transform: &Transform) {
        let record = *self.background.get_or_insert_with(|| {
            let textures = host.shape_textures()?;
            textures.load_group(BACKGROUND_FILE)?;
            textures.find(BACKGROUND_TEXTURE)
        });
        let Some(record) = record else { return };
        let texture = host
            .shape_textures()
            .map_or(0, |t| t.frame_handle(record, 0));
        let Some(imm) = host.immediate() else { return };
        imm.set_render_state(render_state::ZENABLE, 0);
        imm.set_render_state(render_state::ZWRITEENABLE, 0);
        imm.set_render_state(render_state::CULLMODE, 1);
        imm.disable(capability::LIGHTING);
        imm.enable(capability::BLEND);
        imm.set_blend_func(5, 6);
        imm.bind_modelview(transform);
        imm.bind_texture(texture);
        imm.color4ubv(BACKGROUND_COLOR);
        let (width, height) = SIZE;
        let u = width / TILE.0;
        let v = height / TILE.1;
        imm.begin(primitive::QUADS);
        for (u, v, x, y) in [
            (0.0, v, 0.0, 0.0),
            (u, v, width, 0.0),
            (u, 0.0, width, -height),
            (0.0, 0.0, 0.0, -height),
        ] {
            imm.tex_coord(u, v);
            imm.vertex(x, y, 0.0);
        }
        imm.end();
    }
}

impl Widget for ChatTextInput {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn win_control(&self) -> Option<&WinControl> {
        self.edit.win_control()
    }
    fn win_control_mut(&mut self) -> Option<&mut WinControl> {
        self.edit.win_control_mut()
    }
    /// `Create`: the edit box framed at its size, the targets' names, the
    /// fixed style, the system's channel, the hit box and the draw layers.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let (width, height) = SIZE;
        let created = self.edit.create_sized(ui, id, parent, width, height);
        self.edit.win.base.draw_frame = true;
        self.close_after_send = false;
        self.prefixes = PREFIXES
            .iter()
            .map(|&(_, ids, debug)| {
                let mut list = RenderDisplayList::new();
                append_ids_text(ui.catalogs.as_deref(), &mut list, ids, debug);
                Rc::new(list)
            })
            .collect();
        self.edit.set_fixed_style(true);
        self.retarget(SYSTEM);
        let half = Vector::new(width * 0.5, height * 0.5, 0.0);
        self.edit.win.base.control.half_extents = half;
        self.edit.win.base.control.hit_offset = half;
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = 7;
            n.draw_sub_layer = 7;
        }
        created
    }
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        self.edit.hit_test(ui, id, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        self.edit.set_position(ui, id, position);
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        self.edit.set_orientation(ui, id, orientation);
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        self.edit.destroy(ui, id);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        ui.services.unregister_event(id, USER_PAUSE);
        self.edit.on_delete(ui, id);
    }
    /// `Update`: a target that left the table gives way to the system's
    /// channel, the chat's target too.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        let (generation, known) = {
            let chat = self.chat.borrow();
            (
                chat.table.generation,
                chat.table.name(self.target).is_some(),
            )
        };
        if self.table_generation != generation {
            if !known {
                self.chat.borrow_mut().target = SYSTEM;
                self.retarget(SYSTEM);
            }
            self.table_generation = generation;
        }
        self.edit.update(ui, id);
    }
    fn update_inactive(&mut self, ui: &mut Ui, id: NodeId) {
        Widget::update_inactive(&mut self.edit, ui, id);
    }
    /// `Draw`: what was queued goes out, then the background and the box.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        host.flush_before_overlay();
        if let Some(transform) = ui
            .node(id)
            .map(|n| Transform::new(n.orientation, n.position))
        {
            self.draw_background(host, &transform);
        }
        self.edit.draw(ui, id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        self.edit.mouse_event(ui, id, event)
    }
    fn child_message(&mut self, ui: &mut Ui, id: NodeId, message: &ChildMessage) -> bool {
        Widget::child_message(&mut self.edit, ui, id, message)
    }
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        self.edit.property(ui, id, property)
    }
}

/// `WINFACTORY<ChatTextInputDisplay>`. [`set_open`] binds the window to
/// the chat.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS, || Box::new(ChatTextInput::default()));
}

fn with_line(ui: &mut Ui, id: NodeId, f: impl FnOnce(&mut ChatTextInput, &mut Ui)) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(line) = w.as_any_mut().downcast_mut::<ChatTextInput>() {
            f(line, ui);
        }
    });
}

/// `ChatIsInputOpen`: the line is there. It is made at its first opening
/// and only hidden afterwards, so this stays true, as the reference's.
#[must_use]
pub fn is_open(ui: &Ui) -> bool {
    ui.find_by_name(NAME).is_some()
}

/// `ChatSetInputOpen`: the line made when it is first opened, then opened
/// or closed.
pub fn set_open(ui: &mut Ui, chat: &ChatHandle, open: bool) {
    let found = ui.find_by_name(NAME);
    if !open {
        if let Some(id) = found {
            with_line(ui, id, |line, ui| line.close(ui, id));
        }
        return;
    }
    let id = found.or_else(|| {
        let id = ui.create_by_class(Some(NAME), CLASS.as_bytes(), None, &mut Payload::None)?;
        let [x, y, z] = PLACE;
        ui.set_position(id, Vector::new(x, y, z));
        with_line(ui, id, |line, _| line.chat = Rc::clone(chat));
        Some(id)
    });
    if let Some(id) = id {
        with_line(ui, id, |line, ui| line.open(ui, id));
    }
}

/// The chat's target changed elsewhere: the line follows (`SetTarget`,
/// `RebuildDisplay`).
pub fn follow_target(ui: &mut Ui, target: u32) {
    if let Some(id) = ui.find_by_name(NAME) {
        with_line(ui, id, |line, _| line.retarget(target));
    }
}
