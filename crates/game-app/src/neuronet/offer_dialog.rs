//! The offer box (`nn_offer_dialog.cpp`, the factory class
//! "NN_OfferDialog"): the box a Gf script sequence raises for a mission or
//! bar offer (`FGfScriptSequence::ShowOfferDialog`, the window
//! "ScriptSequence_OfferDialog") and for an info entry (the window
//! "ScriptSequence_InfoDialog"). It shows a text under a title chosen by
//! the offer's type, with Accept and Decline or a single Close button,
//! and hands the answer to its owner: 0 for Accept, 1 for Decline, Close,
//! Close2 or Escape.
//!
//! The port: the construction (`Create`), [`open`] (`Open`), `SetProperty`'s
//! and `OnEvent`'s answers, and [`dialog_args`] (`ShowOfferDialog`'s
//! choice of type and text). The reference's answer callback is a cdecl
//! function pointer with a context; the port's box keeps the answer for
//! its owner to take ([`take_answer`]): the script sequence takes it at its
//! next update and runs `OnOfferAnswer` or `OnInfoDialogClosed`
//! (`base::script_sequence`). The NeuroNet screen flag the constructor
//! sets and the destructor clears (`G_bNnScreenUp`) are the client's
//! requests [`ClientRequest::NnScreenUp`] and [`ClientRequest::NnScreenDown`]
//! (decision O70).

use game_sim::protocol::fmtstr::FmtStr;
use neuron_client::text::rdl::{RdlNode, RenderDisplayList, append_text_maybe_markup};
use neuron_client::ui::children::{
    ButtonInit, StaticInit, TextInit, WireButtonInit, create_button_control, create_rich_text_win,
    create_static_control, create_text_control, create_wire_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::Vector;

use super::news::{fmt_sprintf, reveal};
use crate::client::ClientRequest;

/// The factory class.
pub const CLASS: &[u8] = b"NN_OfferDialog";
const CLASS_NAME: &str = "NN_OfferDialog";
/// The window name of a sequence's offer (`ShowOfferDialog`).
pub const OFFER_WINDOW: &[u8] = b"ScriptSequence_OfferDialog";
/// The window name of a sequence's info box (kind-4 entries).
pub const INFO_WINDOW: &[u8] = b"ScriptSequence_InfoDialog";

const BACKGROUND_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp";
const CLOSE_MESH: &[u8] = b"Interface\\TextOffer\\x.3db";
const SELECT_SOUND: &[u8] = b"ui_select_item";

/// The event the box registers: 0xf (`USER_CANCEL`).
pub const EVENT_CANCEL: u32 = 0xf;
/// The text's style (`StyleNode(0x9ca4)`).
const TEXT_STYLE: u16 = 0x9ca4;
/// `G_NnTextScratchCapacity`.
const SCRATCH_CHARS: usize = 0x1000;
/// The titles by dialog type (`Open`'s stack table).
pub const TITLE_IDS: [u32; 5] = [0x546, 0x650, 0x547, 0x651, 0x651];
/// The buttons' row, where the single button puts Accept.
const BUTTON_Y: u32 = 0xbe57_0a3d;

/// Accept.
pub const ANSWER_ACCEPT: i32 = 0;
/// Decline, Close, Close2 or Escape.
pub const ANSWER_DECLINE: i32 = 1;

fn bits(b: u32) -> f32 {
    f32::from_bits(b)
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// `a - b` evaluated in double and stored as a float.
fn sub(a: f32, b: f32) -> f32 {
    (f64::from(a) - f64::from(b)) as f32
}

/// `a + b` evaluated in double and stored as a float.
fn add(a: f32, b: f32) -> f32 {
    (f64::from(a) + f64::from(b)) as f32
}

/// The window (`NnOfferDialog`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NnOfferDialog {
    pub control: WinControl,
    /// `+0x330` set: `Open` gave a callback. The answers it would get are
    /// kept in [`Self::answer`].
    pub has_callback: bool,
    /// The last answer the callback would have had.
    pub answer: Option<i32>,
    /// `+0x338`: only Accept shows and Escape does not answer.
    pub single_button: bool,
    /// `+0x33c` "OfferDialogAcceptButton".
    pub accept_button: Option<NodeId>,
    /// `+0x340` "OfferDialogAcceptText".
    pub accept_text: Option<NodeId>,
    /// `+0x344` "OfferDialogCloseButton".
    pub close_button: Option<NodeId>,
    /// `+0x348` "OfferDialogTitle".
    pub title: Option<NodeId>,
    /// `+0x34c` "OfferDialogOfferText".
    pub offer_text: Option<NodeId>,
    /// `+0x354` "OfferDialogDeclineButton".
    pub decline_button: Option<NodeId>,
    /// `+0x358` "OfferDialogDeclineText".
    pub decline_text: Option<NodeId>,
    /// `+0x35c` "OfferDialogClose2Button".
    pub close2_button: Option<NodeId>,
    /// `+0x360` "OfferDialogCloseText".
    pub close_text: Option<NodeId>,
}

#[derive(Default)]
struct Made {
    accept_button: Option<NodeId>,
    accept_text: Option<NodeId>,
    close_button: Option<NodeId>,
    title: Option<NodeId>,
    offer_text: Option<NodeId>,
    decline_button: Option<NodeId>,
    decline_text: Option<NodeId>,
    close2_button: Option<NodeId>,
    close_text: Option<NodeId>,
}

fn wire_button(ui: &mut Ui, id: NodeId, name: &[u8], at: Vector, tooltip: i32) -> Option<NodeId> {
    create_wire_button_control(
        ui,
        id,
        name,
        &WireButtonInit {
            sound: Some(SELECT_SOUND),
            position: at,
            half_extents: v(bits(0x3db8_51ec), bits(0x3cd4_fdf4), 0.0),
            tooltip,
            ..WireButtonInit::default()
        },
    )
}

fn button_text(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    at: Vector,
    width: f32,
    ids: u32,
) -> Option<NodeId> {
    create_text_control(
        ui,
        id,
        name,
        &TextInit {
            style: Some(b"ButtonText"),
            position: at,
            width,
            height: bits(0x3d75_c28f),
            ids,
            justification: 1,
            corner_anchor: true,
            ..TextInit::default()
        },
    )
}

/// `Flags & 0xfc` (hidden) or `Flags | 3` (shown).
fn show(ui: &mut Ui, id: Option<NodeId>, shown: bool) {
    if let Some(n) = id.and_then(|id| ui.node_mut(id)) {
        if shown {
            n.flags |= 3;
        } else {
            n.flags &= 0xfc;
        }
    }
}

impl NnOfferDialog {
    fn build(ui: &mut Ui, id: NodeId) -> Made {
        let _ = create_static_control(
            ui,
            id,
            b"OfferDialogBackground",
            Some(BACKGROUND_MESH),
            &StaticInit {
                no_wire_render: true,
                no_clear_render: true,
                ..StaticInit::default()
            },
        );
        let title = create_text_control(
            ui,
            id,
            b"OfferDialogTitle",
            &TextInit {
                style: Some(b"PageHeader"),
                position: v(bits(0xbed6_0419), bits(0x3e81_8937), 0.0),
                width: bits(0x3f56_c8b4),
                height: bits(0x3d75_c28f),
                ids: 0x3e8,
                justification: 1,
                corner_anchor: true,
                ..TextInit::default()
            },
        );
        let offer_text = create_rich_text_win(
            ui,
            id,
            b"OfferDialogOfferText",
            bits(0x3f48_f5c3),
            bits(0x3eae_147b),
            v(bits(0xbecc_cccd), bits(0x3e39_5810), 0.0),
            true,
        );
        let accept_button = wire_button(
            ui,
            id,
            b"OfferDialogAcceptButton",
            v(bits(0xbe11_6873), bits(BUTTON_Y), 0.0),
            0x332,
        );
        let close_button = create_button_control(
            ui,
            id,
            b"OfferDialogCloseButton",
            Some(CLOSE_MESH),
            &ButtonInit {
                sound: Some(SELECT_SOUND),
                position: v(bits(0x3ecb_4396), bits(0x3e6c_8b44), 0.0),
                half_extents: v(bits(0x3c93_74bc), bits(0x3c93_74bc), 0.0),
                tooltip: 0x409,
                ..ButtonInit::default()
            },
        );
        let decline_button = wire_button(
            ui,
            id,
            b"OfferDialogDeclineButton",
            v(bits(0x3e05_1eb8), bits(BUTTON_Y), 0.0),
            0x333,
        );
        let accept_text = button_text(
            ui,
            id,
            b"OfferDialogAcceptText",
            v(bits(0xbe6b_851f), bits(0xbe40_8312), 0.0),
            bits(0x3e30_20c5),
            0x4ad,
        );
        let decline_text = button_text(
            ui,
            id,
            b"OfferDialogDeclineText",
            v(bits(0x3d27_ef9e), bits(0xbe40_8312), 0.0),
            bits(0x3e35_3f7d),
            0x548,
        );
        let close2_button = wire_button(
            ui,
            id,
            b"OfferDialogClose2Button",
            v(0.0, bits(BUTTON_Y), 0.0),
            0x334,
        );
        let close_text = button_text(
            ui,
            id,
            b"OfferDialogCloseText",
            v(bits(0xbdb8_51ec), bits(0xbe42_8f5c), 0.0),
            bits(0x3e37_4bc7),
            0x3a1,
        );
        Made {
            accept_button,
            accept_text,
            close_button,
            title,
            offer_text,
            decline_button,
            decline_text,
            close2_button,
            close_text,
        }
    }

    /// The callback, when `Open` set one, with `answer`.
    fn answer(&mut self, answer: i32) {
        if self.has_callback {
            self.answer = Some(answer);
        }
    }

    /// `Open(type, text, single, callback, context)`: every type but 1
    /// marks the text's places known; the text formatted, after style
    /// 0x9ca4, into the offer pane scrolled to the top; the title of
    /// `kind`; Accept and Decline for types 0, 1 and 3, Close2 for 2 and
    /// 4, the buttons left alone for any other; a single button hides
    /// Decline and Close and centres Accept with its caption.
    ///
    /// The reference reads the title table without a range check; the
    /// port leaves the title alone for a type above 4 (D2032).
    fn open(&mut self, ui: &mut Ui, kind: i32, text: &FmtStr, single: bool) {
        if kind != 1 {
            reveal(ui, text);
        }
        self.has_callback = true;
        let scratch = fmt_sprintf(ui, text, SCRATCH_CHARS);
        let mut body = RenderDisplayList::new();
        body.push(RdlNode::Style(TEXT_STYLE));
        append_text_maybe_markup(&mut body, &scratch, false);
        if let Some(pane) = self.offer_text {
            ui.with_widget(pane, (), |w, ui| {
                if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                    r.base.set_scroll_origin(ui, 0, 0);
                    r.clear_content();
                    r.append_content(&body);
                }
            });
        }
        if let (Some(t), Some(&ids)) = (
            self.title,
            usize::try_from(kind).ok().and_then(|k| TITLE_IDS.get(k)),
        ) {
            ui.property(t, Property::Other(0x1e, ids as usize, 0));
        }
        match kind {
            0 | 1 | 3 => {
                show(ui, self.close2_button, false);
                show(ui, self.close_text, false);
                show(ui, self.accept_button, true);
                show(ui, self.accept_text, true);
                show(ui, self.decline_button, true);
                show(ui, self.decline_text, true);
            }
            2 | 4 => {
                show(ui, self.accept_button, false);
                show(ui, self.accept_text, false);
                show(ui, self.decline_button, false);
                show(ui, self.decline_text, false);
                show(ui, self.close2_button, true);
                show(ui, self.close_text, true);
            }
            _ => {}
        }
        if single {
            show(ui, self.decline_button, false);
            show(ui, self.decline_text, false);
            show(ui, self.close_button, false);
            self.single_button = true;
            let mut accept_old = Vector::ZERO;
            if let Some(b) = self.accept_button {
                ui.property(b, Property::GetOffset(&mut accept_old));
            }
            let accept_new = v(0.0, bits(BUTTON_Y), 0.0);
            if let Some(b) = self.accept_button {
                ui.property(b, Property::Offset(accept_new));
            }
            let dz = sub(accept_new.z, accept_old.z);
            let dy = sub(accept_new.y, accept_old.y);
            let dx = sub(accept_new.x, accept_old.x);
            if let Some(t) = self.accept_text {
                let mut text_old = Vector::ZERO;
                ui.property(t, Property::GetOffset(&mut text_old));
                let text_new = v(
                    add(dx, text_old.x),
                    add(text_old.y, dy),
                    add(text_old.z, dz),
                );
                ui.property(t, Property::Offset(text_new));
            }
        }
    }
}

impl Widget for NnOfferDialog {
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
    /// `NnOfferDialog::Create`: the background, the title, the offer
    /// pane, the Accept, Close, Decline and Close2 buttons with their
    /// captions, the window at `{0, 0, -1.288}`, the cancel event; then
    /// `Win3D`'s.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        // The constructor's `G_bNnScreenUp = true`.
        ui.request(ClientRequest::NnScreenUp);
        let mut made = Made::default();
        ui.lend(id, self, |ui| made = Self::build(ui, id));
        self.accept_button = made.accept_button;
        self.accept_text = made.accept_text;
        self.close_button = made.close_button;
        self.title = made.title;
        self.offer_text = made.offer_text;
        self.decline_button = made.decline_button;
        self.decline_text = made.decline_text;
        self.close2_button = made.close2_button;
        self.close_text = made.close_text;
        base::set_position(ui, id, &mut self.control, v(0.0, 0.0, bits(0xbfa4_dd2f)));
        ui.services.register_event(id, EVENT_CANCEL);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: `G_bNnScreenUp = false`, then `Event::Handler`'s
    /// (the registration dropped) and `WinControl`'s.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        ui.request(ClientRequest::NnScreenDown);
        ui.services.unregister_event(id, EVENT_CANCEL);
        base::on_delete(ui, id, &mut self.control);
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `SetProperty`: a click (0x26) on Close, Decline or Close2 answers 1,
    /// on Accept 0, each returning 1; anything else returns 0 and nothing
    /// reaches `WinControl`'s.
    fn property(&mut self, _ui: &mut Ui, _id: NodeId, property: Property<'_>) -> isize {
        let Property::FromChild {
            msg: 0x26, from, ..
        } = property
        else {
            return 0;
        };
        let from = Some(from);
        if from == self.close_button || from == self.decline_button || from == self.close2_button {
            self.answer(ANSWER_DECLINE);
            return 1;
        }
        if from != self.accept_button {
            return 0;
        }
        self.answer(ANSWER_ACCEPT);
        1
    }
}

/// `ShowOfferDialog`'s dialog type and text by the sequence's offer type
/// (`+0xc8`): 1 is type 1 over the first text, 2 type 2 over the second,
/// 3 type 0 and 4 type 3 over the first; any other is type 0 over the
/// first, with the reference's warning. Whether the second text is used.
#[must_use]
pub fn dialog_args(offer_type: i32) -> (i32, bool) {
    match offer_type {
        1 => (1, false),
        2 => (2, true),
        4 => (3, false),
        _ => (0, false),
    }
}

/// `NnOfferDialog::OnEvent` (the `Event::Handler` face): 0xf without the
/// single button answers 1 and is taken.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> bool {
    if msg != EVENT_CANCEL {
        return false;
    }
    ui.with_widget(id, false, |w, _| {
        let Some(d) = w.as_any_mut().downcast_mut::<NnOfferDialog>() else {
            return false;
        };
        if d.single_button {
            return false;
        }
        d.answer(ANSWER_DECLINE);
        true
    })
}

/// `WINFACTORY<NN_OfferDialog>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnOfferDialog::default()));
}

/// `WinFactoryCreate(window, "NN_OfferDialog", 0, 0)` and `Open(kind, text,
/// single, ...)`: the box made at the root under `window` (the sequence's
/// [`OFFER_WINDOW`] or [`INFO_WINDOW`]) and opened.
pub fn open(ui: &mut Ui, window: &[u8], kind: i32, text: &FmtStr, single: bool) -> Option<NodeId> {
    let id = ui.create(
        Box::new(NnOfferDialog::default()),
        Some(CLASS_NAME),
        None,
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(window));
    }
    ui.with_widget(id, (), |w, ui| {
        if let Some(d) = w.as_any_mut().downcast_mut::<NnOfferDialog>() {
            d.open(ui, kind, text, single);
        }
    });
    Some(id)
}

/// Whether a sequence's offer or info box holds an answer its owner has
/// not taken yet.
#[must_use]
pub fn answer_pending(ui: &Ui) -> bool {
    [OFFER_WINDOW, INFO_WINDOW].iter().any(|name| {
        ui.find_by_name(name)
            .and_then(|id| ui.widget::<NnOfferDialog>(id))
            .is_some_and(|d| d.answer.is_some())
    })
}

/// The answer the box's callback would have had since the last take.
pub fn take_answer(ui: &mut Ui, id: NodeId) -> Option<i32> {
    ui.with_widget(id, None, |w, _| {
        w.as_any_mut()
            .downcast_mut::<NnOfferDialog>()
            .and_then(|d| d.answer.take())
    })
}

/// A click on one of the box's buttons, as the button sends it
/// (`SetProperty(0x26, button)`). Whether the box took it.
pub fn click(ui: &mut Ui, id: NodeId, button: NodeId) -> bool {
    ui.property(
        id,
        Property::FromChild {
            msg: 0x26,
            from: button,
            value: 0,
        },
    ) != 0
}

#[cfg(test)]
mod tests {
    use neuron_client::ui::widescreen::Surface;

    use super::*;

    /// The client's requests the box made, in order (drained as the
    /// client's serving does, decision O70).
    fn requests(ui: &mut Ui) -> Vec<ClientRequest> {
        let mut out = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<ClientRequest>() {
                out.push(*r);
            }
        });
        out
    }

    /// The constructor raises the NeuroNet screen flag and the destructor
    /// lowers it (D2014's flag part).
    #[test]
    fn the_box_raises_the_neuronet_screen_flag_while_it_lives() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let id = open(&mut ui, INFO_WINDOW, 4, &FmtStr::default(), true).expect("the box");
        assert_eq!(requests(&mut ui), [ClientRequest::NnScreenUp]);
        ui.delete_tree(id);
        assert_eq!(requests(&mut ui), [ClientRequest::NnScreenDown]);
    }
}
