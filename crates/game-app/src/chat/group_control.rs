//! The group-request window (`nn_group_control.cpp`, the factory class
//! "NN_GroupControl"): the "attention required" box of multiplayer group
//! invitations and trade requests, made hidden by `ChatInit`.
//!
//! It shows the oldest invitation of the chat ([`super::group`]) with the
//! buttons to accept or decline it, and the one to leave the group; the
//! bar's group button lights up while an invitation waits. The bar opens
//! it as panel 0x69. The requests for a trade are answered here too.

use std::rc::Rc;

use neuron_client::text::rdl::{Justify, RdlNode, RenderDisplayList};
use neuron_client::ui::children::{
    ButtonInit, WireButtonInit, create_button_control, create_rich_text_win,
    create_rich_text_wire_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::controls::wire::WireWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{ACTIVE, DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget};
use neuron_core::math::{Matrix, Vector};

use super::group::{load_texts, text};
use super::state::ChatHandle;
use crate::neuronet::main_button;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_GroupControl";

/// `G_HudChromeColorRgba` (`nn_ui_pulse.cpp`).
pub const HUD_CHROME_COLOR: [u8; 4] = [0x87, 0xC3, 0xE0, 0xC0];

/// `G_GroupBtnLeaveX`: never written.
const LEAVE_X: f32 = 0.0;

/// `NnGroupControl`.
#[derive(Default)]
pub struct NnGroupControl {
    pub control: WinControl,
    /// `+0x360`: the texts (shared by the reference nodes that show them).
    pub texts: Vec<Rc<RenderDisplayList>>,
    pub btn_close: Option<NodeId>,
    pub btn_leave: Option<NodeId>,
    pub btn_accept: Option<NodeId>,
    pub btn_decline: Option<NodeId>,
    pub request_display: Option<NodeId>,
    pub attention_title: Option<NodeId>,
    /// The chat whose group and invitations it shows, once the client bound
    /// it ([`bind`]).
    chat: Option<ChatHandle>,
    /// The chat's group and table generations last shown (`+0x330`).
    shown: (i32, i32),
}

/// Registers the "NN_GroupControl" class.
pub fn register(factory: &mut Factory) {
    factory.register("NN_GroupControl", || Box::new(NnGroupControl::default()));
}

fn with_rich_text(ui: &mut Ui, id: Option<NodeId>, f: impl FnOnce(&mut RichTextWin)) {
    if let Some(r) = id.and_then(|id| ui.widget_mut::<RichTextWin>(id)) {
        f(r);
    }
}

/// The caption window of a rich-text wire button (`TextWinRef`).
fn caption_of(ui: &Ui, button: Option<NodeId>) -> Option<NodeId> {
    ui.widget::<WireWidget>(button?)?.wire.caption
}

fn set_flags(ui: &mut Ui, id: Option<NodeId>, f: impl FnOnce(u8) -> u8) {
    if let Some(n) = id.and_then(|id| ui.node_mut(id)) {
        n.flags = f(n.flags);
    }
}

impl NnGroupControl {
    fn text_ref(&self, index: usize) -> Option<RdlNode> {
        self.texts.get(index).map(|t| RdlNode::Ref(Rc::clone(t)))
    }

    /// `RefreshRequestDisplay`: the oldest invitation with its player's
    /// name, Accept and Decline active, or "no outstanding invitations"
    /// and neither; Leave active in a group; and the bar's group button
    /// while the window is hidden.
    pub fn refresh_request_display(&mut self, ui: &mut Ui, id: NodeId) {
        let (request, name, in_group) = self.chat.as_ref().map_or((None, None, false), |chat| {
            let chat = chat.borrow();
            self.shown = (chat.group_generation, chat.table.generation);
            let request = chat.requests.front().copied();
            let name = request.and_then(|r| chat.table.name(r.from).cloned());
            (request, name, !chat.group.is_empty())
        });
        let asked = request.is_some();
        let trade = request.is_some_and(|r| r.ship != 0);
        let captions = if trade {
            [text::ACCEPT_TRADE, text::DECLINE_TRADE]
        } else {
            [text::ACCEPT, text::DECLINE]
        };
        for (button, caption) in [self.btn_accept, self.btn_decline]
            .into_iter()
            .zip(captions)
        {
            let node = self.text_ref(caption);
            let window = caption_of(ui, button);
            with_rich_text(ui, window.filter(|_| asked), |r| {
                r.clear_content();
                if let Some(n) = &node {
                    r.append_node(n);
                }
            });
        }
        for button in [self.btn_accept, self.btn_decline] {
            set_flags(ui, button, |f| if asked { f | ACTIVE } else { f & !ACTIVE });
        }
        let mut nodes = vec![
            RdlNode::Justify(Justify::from_value(1)),
            RdlNode::Style(0x9ca4),
        ];
        if asked {
            let from = if trade {
                text::TRADE_FROM
            } else {
                text::INVITE_FROM
            };
            nodes.extend(self.text_ref(from));
            nodes.push(RdlNode::Paragraph);
            nodes.push(RdlNode::Justify(Justify::from_value(1)));
            nodes.push(RdlNode::Style(0xd5ec));
        } else {
            nodes.extend(self.text_ref(text::NO_INVITATIONS));
        }
        with_rich_text(ui, self.request_display, |r| {
            r.clear_content();
            for node in &nodes {
                r.append_node(node);
            }
            if let Some(name) = &name {
                r.append_content(name);
            }
        });
        set_flags(ui, self.btn_leave, |f| {
            if in_group { f | ACTIVE } else { f & !ACTIVE }
        });
        if ui.node(id).is_some_and(|n| n.flags & VISIBLE == 0) {
            main_button::set_group_request(ui, asked.then_some(trade));
        }
    }

    /// The display follows what changed: the invitations and the group, and
    /// in an open window (`table`) also the players' names.
    fn follow(&mut self, ui: &mut Ui, id: NodeId, table: bool) {
        let Some(chat) = self.chat.as_ref() else {
            return;
        };
        let now = {
            let chat = chat.borrow();
            (chat.group_generation, chat.table.generation)
        };
        if now.0 != self.shown.0 || (table && now.1 != self.shown.1) {
            self.refresh_request_display(ui, id);
        }
    }

    /// Accept or Decline: the oldest invitation answered; with none left
    /// the bar's panel closes.
    fn answer(&mut self, ui: &mut Ui, id: NodeId, accept: bool) {
        let Some(chat) = self.chat.clone() else {
            return;
        };
        if !chat.borrow_mut().answer_request(accept) {
            return;
        }
        self.refresh_request_display(ui, id);
        if chat.borrow().requests.is_empty() {
            ui.lend(id, self, main_button::on_modal_open);
        }
    }
}

/// The children `Create` makes.
#[derive(Default)]
struct Children {
    request_display: Option<NodeId>,
    btn_accept: Option<NodeId>,
    btn_decline: Option<NodeId>,
    btn_leave: Option<NodeId>,
    btn_close: Option<NodeId>,
    attention_title: Option<NodeId>,
}

impl Children {
    fn store(self, g: &mut NnGroupControl) {
        g.request_display = self.request_display;
        g.btn_accept = self.btn_accept;
        g.btn_decline = self.btn_decline;
        g.btn_leave = self.btn_leave;
        g.btn_close = self.btn_close;
        g.attention_title = self.attention_title;
    }

    /// The children of `Create`, made while the window is back in its node.
    fn create(ui: &mut Ui, id: NodeId, texts: &[Rc<RenderDisplayList>]) -> Children {
        let mut c = Children::default();
        let text_ref = |i: usize| texts.get(i).map(|t| RdlNode::Ref(Rc::clone(t)));
        c.request_display = ui.create_by_class(
            Some(b"RequestDisplay"),
            b"RichTextWin",
            Some(id),
            &mut Payload::None,
        );
        if let Some(rd) = c.request_display {
            ui.with_widget(rd, (), |w, ui| {
                let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() else {
                    return;
                };
                let r = &mut r.base;
                r.set_attach_offset(ui, rd, Vector::new(-0.23, 0.2, 0.0));
                r.set_norm_size_in(ui, rd, 0.46, 0.15);
                r.set_auto_scrollbar(true);
                r.frame_color = HUD_CHROME_COLOR;
                r.set_align_mode(2);
                r.hover.ids_alt = 0x1b83;
                r.tooltip_enabled = true;
            });
        }

        let half = Vector::new(0.089, 0.021, 0.0);
        let wire = |position: Vector, tooltip: i32| WireButtonInit {
            sound: Some(b"ui_select_item"),
            position,
            half_extents: half,
            tooltip,
            ..WireButtonInit::default()
        };
        c.btn_accept = create_rich_text_wire_button_control(
            ui,
            id,
            b"BtnAccept",
            &wire(Vector::new(-0.11, -0.03, 0.0), 0x1b80),
        );
        append_caption(ui, c.btn_accept, text_ref(text::ACCEPT));
        c.btn_decline = create_rich_text_wire_button_control(
            ui,
            id,
            b"BtnDecline",
            &wire(Vector::new(0.12, -0.03, 0.0), 0x1b81),
        );
        append_caption(ui, c.btn_decline, text_ref(text::DECLINE));
        c.btn_leave = create_rich_text_wire_button_control(
            ui,
            id,
            b"BtnLeave",
            &wire(Vector::new(LEAVE_X, -0.1, 0.0), 0x1b82),
        );
        append_caption(ui, c.btn_leave, text_ref(text::LEAVE));

        c.btn_close = create_button_control(
            ui,
            id,
            b"BtnClose",
            Some(b"Interface\\NeuroNet\\Inventory\\X.3db"),
            &ButtonInit {
                sound: Some(b"ui_select_item"),
                position: Vector::new(0.23, 0.23, 0.0),
                half_extents: Vector::new(0.02, 0.02, 0.0),
                tooltip: 0x409,
                ..ButtonInit::default()
            },
        );

        // 0.035 + 0.2 in single precision, as the reference's constant.
        let title_y = 0.035_f32 + 0.2_f32;
        c.attention_title = create_rich_text_win(
            ui,
            id,
            b"AttentionTitle",
            0.46,
            0.035,
            Vector::new(-0.23, title_y, 0.0),
            false,
        );
        let attention = text_ref(text::ATTENTION);
        with_rich_text(ui, c.attention_title, |r| {
            r.append_node(&RdlNode::Style(0x9ca4));
            r.append_node(&RdlNode::Style(0x1df5));
            if let Some(n) = &attention {
                r.append_node(n);
            }
        });

        set_flags(ui, c.btn_leave, |f| f | ACTIVE | VISIBLE);
        set_flags(ui, c.btn_accept, |f| f | ACTIVE | VISIBLE);
        set_flags(ui, c.btn_decline, |f| f | ACTIVE | VISIBLE);
        c
    }
}

/// The text node appended to a wire button's caption window.
fn append_caption(ui: &mut Ui, button: Option<NodeId>, node: Option<RdlNode>) {
    let caption = caption_of(ui, button);
    with_rich_text(ui, caption, |r| {
        if let Some(n) = &node {
            r.append_node(n);
        }
    });
}

impl Widget for NnGroupControl {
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
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    /// `NnGroupControl::Create`: `Win3D::Create`, the offset (0, 0.052, 0),
    /// the mesh, `+0x2d2`, the 25 texts, the children, Accept, Decline and
    /// Leave shown, the empty request display, then the half extents from
    /// the mesh.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        if !ui.base_create(id, parent) {
            return false;
        }
        self.control.offset = Vector::new(0.0, 0.052, 0.0);
        base::set_mesh(
            ui,
            id,
            &mut self.control,
            b"Interface\\intro\\objects\\MULTI_attentionreq'd.cmp",
            b"",
        );
        self.control.field_2d2 = true;
        self.texts = load_texts(ui.catalogs.as_deref());
        // The children are made with the window back in its node, so that
        // they find it as their parent control; their ids come out after.
        let mut made = Children::default();
        let texts = self.texts.clone();
        ui.lend(id, self, |ui| made = Children::create(ui, id, &texts));
        made.store(self);
        self.refresh_request_display(ui, id);
        let _ = self.control.half_extents_from_mesh();
        true
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        self.follow(ui, id, true);
        ui.base_update(id);
    }
    /// `UpdateInactive`: the invitations of a hidden window grow old.
    fn update_inactive(&mut self, ui: &mut Ui, id: NodeId) {
        if ui.node(id).is_some_and(|n| n.flags & VISIBLE == 0)
            && let Some(chat) = self.chat.as_ref()
        {
            chat.borrow_mut().expire_requests();
        }
        self.follow(ui, id, false);
        ui.base_update_inactive(id);
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        base::draw(ui, id, &self.control, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `Slot23`: 0xEF01 places the window at the bar's button, 0xEF02 takes
    /// it from the bar and hides it; both refresh the display.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        match msg {
            0xEF01 => {
                let parent = ui.parent(id).and_then(|p| ui.node(p));
                if let Some(position) = parent.map(|n| n.position) {
                    self.set_position(ui, id, position);
                }
            }
            0xEF02 => {
                if ui.parent(id).is_some() {
                    ui.lend(id, self, |ui| ui.reparent(id, None));
                }
                set_flags(ui, Some(id), |f| f & !(ACTIVE | VISIBLE));
            }
            _ => return base::broadcast(ui, id, self, msg),
        }
        self.refresh_request_display(ui, id);
        true
    }
    /// `SetProperty`: the four buttons.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
        {
            let from = Some(from);
            if from == self.btn_accept {
                self.answer(ui, id, true);
                return 0;
            }
            if from == self.btn_leave {
                if let Some(chat) = self.chat.as_ref() {
                    chat.borrow_mut().leave_group();
                }
                return 0;
            }
            if from == self.btn_decline {
                self.answer(ui, id, false);
            } else if from == self.btn_close {
                ui.lend(id, self, main_button::on_modal_open);
            }
        }
        base::property(ui, id, self, property)
    }
}

/// The window shows `chat`'s group and invitations from now on.
pub fn bind(ui: &mut Ui, chat: &ChatHandle) {
    let Some(id) = ui.find_by_name(CLASS) else {
        return;
    };
    ui.with_widget(id, (), |w, ui| {
        if let Some(w) = w.as_any_mut().downcast_mut::<NnGroupControl>() {
            w.chat = Some(Rc::clone(chat));
            w.refresh_request_display(ui, id);
        }
    });
}
