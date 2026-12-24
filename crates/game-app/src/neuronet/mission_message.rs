//! The mission message (`nn_mission_message.cpp`, the factory class and
//! window "NeuroNetMissionMessage"):
//! - the server's pop-up (`NnMissionMessagePopUp`, kind 6, from
//!   `IClient::SendCommonPopUpDialog`, slot 95), a title and a text with
//!   Yes, No, Later and Ok by the server's button bits, each answered back
//!   with `IServer::PopUpDialog` (1, 2, 4 and 8). In space the pop-up
//!   pauses the game until it closes;
//! - the scan notice (`NnMissionMessageShowScanNotice`, kind 4, from
//!   `IClient::SendServerScanNotify`, slot 109): another ship scanned the
//!   player's cargo and found a good; Drop Cargo jettisons all of it,
//!   Cancel and the close box close, and the notice closes itself after
//!   20 seconds or at once when the scanner is gone or hostile.
//!
//! The port: `Create` for both kinds, `Update`'s close when a NeuroNet bar
//! panel opens (a pop-up answering "later") and the scan notice's count,
//! `Draw`'s cursor gate over `WinControl::Draw` (the frame mesh, then the
//! children) and `SetProperty`'s answers. The reference's window calls the
//! server, `G_bNnScreenUp` and its own delete (with the cursor flag and the
//! server tick's resume) from its own methods; the port's window makes the
//! same calls, in the same order, as the client's requests (decision O70:
//! [`ClientRequest::PopUpAnswer`], [`ClientRequest::NnScreenDown`],
//! [`ClientRequest::DropScannedCargo`],
//! [`ClientRequest::DeleteMissionMessage`]), which the client serves when
//! the window's update or the click's dispatch returns. `Create` closes the
//! navigation bar's open service (`NavBarCloseService(true)`) and `Update`
//! yields to an open base-service window (`NavBarHasServiceWindow`). Left
//! for later (D2023): the paused sounds of the tick's pause.
//! (`NnMainButtonOnModalOpen` after the builder's `ResetPanel` finds no
//! open panel.)

use game_sim::protocol::fmtstr::FmtStr;

use crate::client::ClientRequest;
use neuron_client::text::rdl::{RdlNode, RenderDisplayList, append_text_maybe_markup};
use neuron_client::ui::children::{
    ButtonInit, TextInit, WireButtonInit, create_button_control, create_rich_text_win,
    create_text_control, create_wire_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::Vector;

use super::arrival_text::char_upper;
use super::news::fmt_sprintf;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NeuroNetMissionMessage";
const CLASS_NAME: &str = "NeuroNetMissionMessage";

const FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp";
const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\x.3db";
const SELECT_SOUND: &[u8] = b"ui_select_item";
const BUTTON_TEXT: &[u8] = b"ButtonText";

/// The scan notice.
pub const KIND_SCAN_NOTICE: i32 = 4;
/// The server's pop-up.
pub const KIND_POP_UP: i32 = 6;

/// The pop-up's button bits and the answers they give.
pub const BUTTON_YES: u32 = 1;
pub const BUTTON_NO: u32 = 2;
pub const BUTTON_LATER: u32 = 4;
pub const BUTTON_OK: u32 = 8;

/// The text's style (`StyleNode(0x9ca4)`).
const TEXT_STYLE: u16 = 0x9ca4;
/// `G_NnTextScratchCapacity`.
const SCRATCH_CHARS: usize = 0x1000;
/// The answer buttons' row.
const BUTTON_Y: u32 = 0xbe56_0419;
/// The captions' row.
const CAPTION_Y: u32 = 0xbe3f_7cee;

fn bits(b: u32) -> f32 {
    f32::from_bits(b)
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// The window (`NeuroNetMissionMessage`'s `WinControl` face and its
/// state).
#[derive(Default)]
pub struct NeuroNetMissionMessage {
    pub control: WinControl,
    /// `+0x360`, from `G_NnMissionMessageKind`.
    pub kind: i32,
    /// `G_NnMissionMessageTitle`.
    pub title_text: FmtStr,
    /// `G_NnMissionMessageText`.
    pub body_text: FmtStr,
    /// `G_NnMissionMessageButtons`.
    pub buttons: u32,
    /// `IsPlayerDockedbaseline()` at `Create`, given by the owner.
    pub docked: bool,
    /// `+0x32c`, what `NnModalPauseGame` returned.
    pub saved_cursor_draw_flag: bool,
    /// `+0x368`: this window paused the game.
    pub paused_game: bool,
    /// `+0x330` "MissionCloseButton".
    pub close_button: Option<NodeId>,
    /// `+0x334` "MissionMessageTitle".
    pub title: Option<NodeId>,
    /// `+0x338` "MissionMessageText".
    pub text: Option<NodeId>,
    /// `+0x350` "MMYesButton".
    pub yes_button: Option<NodeId>,
    /// `+0x354` "MMNoButton".
    pub no_button: Option<NodeId>,
    /// `+0x358` "MMLaterButton".
    pub later_button: Option<NodeId>,
    /// `+0x35c` "MMOkButton".
    pub ok_button: Option<NodeId>,
    /// `+0x340`..`+0x34c` "DropCargoButton", "DropCargoText",
    /// "DCCancelButton", "DCCancelText".
    pub drop_cargo_button: Option<NodeId>,
    pub drop_cargo_text: Option<NodeId>,
    pub cancel_button: Option<NodeId>,
    pub cancel_text: Option<NodeId>,
    /// The scan notice's title: the scanner's pilot name when the scanner
    /// is a ship with one (`GetShipPilotName`), given by the owner.
    pub pilot_title: Option<Vec<u16>>,
    /// `+0x364`, the scan notice's seconds.
    pub elapsed: f32,
    /// The scanner is still there, a simple object and not hostile to the
    /// player (`GetAttitudeClass != -1`); the owner keeps it current
    /// before each update.
    pub scanner_ok: bool,
    /// What the owner has not taken yet.
    /// `Win3DDeleteTree(this)` asked of the client, which deletes the
    /// window when the call that ran it returns; nothing more is taken or
    /// drawn in between.
    pub closed: bool,
}

#[derive(Default)]
struct Made {
    close_button: Option<NodeId>,
    title: Option<NodeId>,
    text: Option<NodeId>,
    yes_button: Option<NodeId>,
    no_button: Option<NodeId>,
    later_button: Option<NodeId>,
    ok_button: Option<NodeId>,
    drop_cargo_button: Option<NodeId>,
    drop_cargo_text: Option<NodeId>,
    cancel_button: Option<NodeId>,
    cancel_text: Option<NodeId>,
}

fn close_button(ui: &mut Ui, id: NodeId) -> Option<NodeId> {
    create_button_control(
        ui,
        id,
        b"MissionCloseButton",
        Some(CLOSE_MESH),
        &ButtonInit {
            sound: Some(SELECT_SOUND),
            position: v(bits(0x3ecd_4fdf), bits(0x3e72_b021), 0.0),
            half_extents: v(bits(0x3c93_74bc), bits(0x3c93_74bc), 0.0),
            tooltip: 0x409,
            ..ButtonInit::default()
        },
    )
}

fn wire_button(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    x: f32,
    half_width: u32,
    tooltip: i32,
) -> Option<NodeId> {
    create_wire_button_control(
        ui,
        id,
        name,
        &WireButtonInit {
            sound: Some(SELECT_SOUND),
            position: v(x, bits(BUTTON_Y), 0.0),
            half_extents: v(bits(half_width), bits(0x3cd4_fdf4), 0.0),
            tooltip,
            ..WireButtonInit::default()
        },
    )
}

fn answer_button(ui: &mut Ui, id: NodeId, name: &[u8], x: f32, tooltip: i32) -> Option<NodeId> {
    wire_button(ui, id, name, x, 0x3dcc_cccd, tooltip)
}

fn caption(ui: &mut Ui, id: NodeId, name: &[u8], x: f32, width: f32, ids: u32) -> Option<NodeId> {
    create_text_control(
        ui,
        id,
        name,
        &TextInit {
            style: Some(BUTTON_TEXT),
            position: v(x, bits(CAPTION_Y), 0.0),
            width,
            height: bits(0x3cf5_c28f),
            ids,
            justification: 1,
            corner_anchor: true,
            ..TextInit::default()
        },
    )
}

impl NeuroNetMissionMessage {
    /// The pop-up's window as its builder leaves the globals.
    #[must_use]
    pub fn pop_up(title: FmtStr, text: FmtStr, buttons: u32, docked: bool) -> Self {
        Self {
            kind: KIND_POP_UP,
            title_text: title,
            body_text: text,
            buttons,
            docked,
            ..Self::default()
        }
    }

    /// The scan notice's window as its builder leaves the globals, with
    /// the scanner's pilot name for its title.
    #[must_use]
    pub fn scan_notice(text: FmtStr, pilot_title: Option<Vec<u16>>) -> Self {
        Self {
            kind: KIND_SCAN_NOTICE,
            body_text: text,
            pilot_title,
            scanner_ok: true,
            ..Self::default()
        }
    }

    /// `Create`'s children: the close box (every kind but the pop-up), the
    /// title, the pop-up's upper-cased title and its answer buttons with
    /// their captions, the scan notice's Drop Cargo and Cancel with theirs
    /// and its pilot title, the message pane.
    fn build(
        ui: &mut Ui,
        id: NodeId,
        kind: i32,
        buttons: u32,
        title_text: &FmtStr,
        pilot_title: Option<&[u16]>,
        body: &RenderDisplayList,
    ) -> Made {
        let mut made = Made::default();
        if kind != KIND_POP_UP {
            made.close_button = close_button(ui, id);
        }
        let title_ids = match kind {
            1 | 3 => 0x4cf,
            KIND_SCAN_NOTICE => 0,
            _ => 0x412,
        };
        made.title = create_text_control(
            ui,
            id,
            b"MissionMessageTitle",
            &TextInit {
                style: Some(b"PageHeader"),
                position: v(bits(0xbed5_8106), bits(0x3e84_1893), 0.0),
                width: bits(0x3f56_45a2),
                height: bits(0x3d75_c28f),
                ids: title_ids,
                justification: 1,
                corner_anchor: true,
                ..TextInit::default()
            },
        );
        if kind == KIND_POP_UP {
            let title = char_upper(&fmt_sprintf(ui, title_text, SCRATCH_CHARS));
            if let Some(t) = made.title {
                ui.property(t, Property::SetText(Some(&title)));
            }
            let width = bits(0x3e4a_c083);
            if buttons & BUTTON_YES != 0 {
                made.yes_button = answer_button(ui, id, b"MMYesButton", bits(0xbe6b_851f), 0x335);
                let _ = caption(ui, id, b"MMYesText", bits(0xbea8_f5c3), width, 0x4dc);
            }
            if buttons & BUTTON_NO != 0 {
                made.no_button = answer_button(ui, id, b"MMNoButton", 0.0, 0x336);
                let _ = caption(ui, id, b"MMNoText", bits(0xbdc8_b439), width, 0x4dd);
            }
            if buttons & BUTTON_LATER != 0 {
                made.later_button =
                    answer_button(ui, id, b"MMLaterButton", bits(0x3e6b_851f), 0x337);
                let _ = caption(ui, id, b"MMLaterText", bits(0x3e07_2b02), width, 0x622);
            }
            if buttons & BUTTON_OK != 0 {
                made.close_button = close_button(ui, id);
                made.ok_button = answer_button(ui, id, b"MMOkButton", bits(0xbc44_9ba6), 0);
                let _ = caption(
                    ui,
                    id,
                    b"MMOkText",
                    bits(0xbddf_3b64),
                    bits(0x3e47_ae14),
                    0x411,
                );
            }
        }
        if kind == KIND_SCAN_NOTICE {
            let half = 0x3e08_3127;
            let width = bits(0x3e85_1eb8);
            made.drop_cargo_button =
                wire_button(ui, id, b"DropCargoButton", bits(0xbe3c_6a7f), half, 0x338);
            made.drop_cargo_text =
                caption(ui, id, b"DropCargoText", bits(0xbea0_4189), width, 0x51f);
            made.cancel_button =
                wire_button(ui, id, b"DCCancelButton", bits(0x3e38_51ec), half, 0x63e);
            made.cancel_text = caption(ui, id, b"DCCancelText", bits(0x3d4c_cccd), width, 0x63d);
            if let (Some(t), Some(pilot)) = (made.title, pilot_title.filter(|p| !p.is_empty())) {
                ui.property(t, Property::SetText(Some(pilot)));
            }
        }
        made.text = create_rich_text_win(
            ui,
            id,
            b"MissionMessageText",
            bits(0x3f45_1eb8),
            bits(0x3ebd_70a4),
            v(bits(0xbec7_ae14), bits(0x3e8d_4fdf), bits(0xbfa4_dd2f)),
            true,
        );
        if let Some(pane) = made.text {
            ui.with_widget(pane, (), |w, ui| {
                if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                    r.base.set_scroll_origin(ui, 0, 0);
                    r.clear_content();
                    r.append_content(body);
                }
            });
        }
        made
    }

    /// `Win3DDeleteTree(this)`: asked of the client (decision O70).
    fn close(&mut self, ui: &mut Ui, id: NodeId) {
        self.closed = true;
        ui.request(ClientRequest::DeleteMissionMessage(id));
    }
}

impl Widget for NeuroNetMissionMessage {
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
    /// `NeuroNetMissionMessage::Create`: the frame mesh and its half
    /// extents; for the pop-up, in space the game paused (the cursor flag
    /// saved and forced on; the tick's pause is the owner's), the arrow
    /// cursor drawn; layer 1, sub-layer 6; the children; the window offset
    /// to `{0, 0.076, -1.288}` at its position; the NeuroNet bar's panel and
    /// the navigation bar's service closed; then `Win3D`'s.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let _ = base::set_mesh(ui, id, &mut self.control, FRAME_MESH, b"");
        let _ = self.control.half_extents_from_mesh();
        if self.kind == KIND_POP_UP {
            if !self.docked {
                self.saved_cursor_draw_flag = ui.cursor_drawn;
                ui.cursor_drawn = true;
                self.paused_game = true;
            }
            ui.cursor_drawn = true;
            ui.set_mouse_cursor(b"Arrow", false);
        }
        if let Some(n) = ui.node_mut(id) {
            n.draw_sub_layer = 6;
            n.draw_layer = 1;
        }
        let text = fmt_sprintf(ui, &self.body_text, SCRATCH_CHARS);
        let mut body = RenderDisplayList::new();
        body.push(RdlNode::Style(TEXT_STYLE));
        append_text_maybe_markup(&mut body, &text, false);
        let (kind, buttons, title_text) = (self.kind, self.buttons, self.title_text.clone());
        let pilot = self.pilot_title.clone();
        let mut made = Made::default();
        ui.lend(id, self, |ui| {
            made = Self::build(ui, id, kind, buttons, &title_text, pilot.as_deref(), &body);
        });
        self.close_button = made.close_button;
        self.title = made.title;
        self.text = made.text;
        self.yes_button = made.yes_button;
        self.no_button = made.no_button;
        self.later_button = made.later_button;
        self.ok_button = made.ok_button;
        self.drop_cargo_button = made.drop_cargo_button;
        self.drop_cargo_text = made.drop_cargo_text;
        self.cancel_button = made.cancel_button;
        self.cancel_text = made.cancel_text;
        base::set_offset(ui, id, self, v(0.0, bits(0x3d9b_a5e3), bits(0xbfa4_dd2f)));
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        self.set_position(ui, id, position);
        // The NeuroNet bar's open panel closes (`NnMainButtonOnModalOpen`),
        // and the navigation bar's open service tab, its windows told
        // (`NavBarCloseService(true)`).
        super::main_button::on_modal_open(ui);
        crate::base::nav_services::close_open_service(ui, true);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `Update`: the children's; then, unless this window paused the game,
    /// an open NeuroNet bar panel or base-service window
    /// (`NavBarHasServiceWindow`) takes it down, a pop-up answering
    /// "later" first. The scan notice counts the frame's time to 20
    /// seconds and then closes; a scanner that is gone, not a simple
    /// object or hostile sets the count to 20 first, so any running time
    /// closes it. The sum is kept in double for the compare, as the x87
    /// does, and stored as a float.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        if self.closed {
            return;
        }
        if !self.paused_game
            && (super::main_button::has_active_panel(
                ui,
                ui.find_by_name(super::main_button::CLASS),
            ) || crate::base::nav_services::has_service_window(ui))
        {
            if self.kind == KIND_POP_UP {
                ui.request(ClientRequest::PopUpAnswer(BUTTON_LATER));
            }
            self.close(ui, id);
            return;
        }
        if self.kind != KIND_SCAN_NOTICE {
            return;
        }
        if !self.scanner_ok {
            self.elapsed = 20.0;
        }
        let sum = ui.frame_time + f64::from(self.elapsed);
        self.elapsed = sum as f32;
        if sum > 20.0 {
            self.close(ui, id);
        }
    }
    /// `Draw` (`nn_mission_message.cpp:428`): only while the cursor is
    /// drawn (and, in the port, not once closed), `WinControl::Draw`: the
    /// frame mesh `Create` set (`CHAR_infowindow.cmp`, the panel behind
    /// the title, the text and the buttons), then the children.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if ui.cursor_drawn && !self.closed {
            base::draw(ui, id, &self.control, host);
        }
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `SetProperty`: a click (0x26) on Drop Cargo drops the scanned good,
    /// on Cancel nothing more; on Yes, No or Later it answers 1, 2 or 4
    /// with the screen flag down; on the close box or Ok the screen flag
    /// goes down and a pop-up answers 8. Each closes the window and
    /// returns 1; anything else returns 0 and nothing reaches
    /// `WinControl`'s.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        let Property::FromChild {
            msg: 0x26, from, ..
        } = property
        else {
            return 0;
        };
        if self.closed {
            return 0;
        }
        let from = Some(from);
        if from == self.drop_cargo_button || from == self.cancel_button {
            if from == self.drop_cargo_button {
                ui.request(ClientRequest::DropScannedCargo);
            }
            self.close(ui, id);
            return 1;
        }
        let answer = if from == self.yes_button {
            BUTTON_YES
        } else if from == self.no_button {
            BUTTON_NO
        } else if from == self.later_button {
            BUTTON_LATER
        } else if from == self.close_button || from == self.ok_button {
            // The flag first, then a pop-up answers "close" with the flag
            // down again.
            ui.request(ClientRequest::NnScreenDown);
            if self.kind == KIND_POP_UP {
                ui.request(ClientRequest::PopUpAnswer(BUTTON_OK));
                ui.request(ClientRequest::NnScreenDown);
            }
            self.close(ui, id);
            return 1;
        } else {
            return 0;
        };
        ui.request(ClientRequest::PopUpAnswer(answer));
        ui.request(ClientRequest::NnScreenDown);
        self.close(ui, id);
        1
    }
}

/// `WINFACTORY<NeuroNetMissionMessage>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NeuroNetMissionMessage::default()));
}

/// `G_NnMissionMessage`: the open window.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_name(CLASS)
}

/// `WinFactoryCreate("NeuroNetMissionMessage", ...)` over the builder's
/// globals: the window made at the root. The owner deletes any open one
/// first (`NnMissionMessageDestroy`).
pub fn open(ui: &mut Ui, window: NeuroNetMissionMessage) -> Option<NodeId> {
    let id = ui.create(Box::new(window), Some(CLASS_NAME), None, &mut Payload::None)?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    Some(id)
}

/// A click on one of the window's buttons, as the button sends it
/// (`SetProperty(0x26, button)`). Whether the window took it.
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
mod tests;
