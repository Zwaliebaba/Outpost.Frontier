//! The mission vendor of a base (`nn_mission_vendor.cpp`, the factory class
//! "NN_MissionVendor", the job board): five rows of the base's mission
//! offers, a scroll bar, the selected offer's destination, title, reward
//! and briefing, its icon and video, and an accept button; without offers,
//! a line saying why.
//!
//! The bar room's mission hotspot makes it (`MissionVendorButton::
//! Activate`: `WinFactoryCreate("NN_MissionVendor", ...)` with no parent,
//! then the software cursor on): [`open`].
//!
//! The port so far: the construction and `Create` (both the board and the
//! line without offers), `LoadOffers`, `RefreshRows`, `ShowSelected`, the
//! icon of `UpdateVideo`, `Draw`'s state, `SetProperty`'s hover, scroll,
//! row click and closes, `OnEvent`'s close and the cancel stack's push and
//! removal, over a [`MissionVendorInput`] its owner gives (the base's
//! offers from the location controller's mirror, the player's ship and
//! the server's reason for an empty board), the accept button's
//! `IServer::MissionResponse` (a client request) and its answer
//! ([`on_accept_result`], with the close it asks of `Update`), and the
//! video screen's material group and the offer's texture swapped into it
//! ([`crate::swapped_material`]).

use game_sim::protocol::base_props::{MissionVendorAcceptance, MissionVendorProperties};
use game_sim::protocol::fmtstr::FmtStr;
use neuron_client::ui::children::{create_rich_text_win, create_ui_scroll};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::wire::join_column;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::math::{Matrix, Vector};

use crate::swapped_material::SwappedMaterial;

use super::news::{
    HEADLINE_ICON_MESH, SELECT_SOUND, VIDEO_MATERIAL, VIDEO_SCREEN_MESH, add, close_button,
    delete_material_group, delete_self, fill_story, fmt_sprintf, frame_static, icon_static,
    load_material_group, no_video_material, prop, reveal, row_y, story_list, text, v, wire,
};

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_MissionVendor";
const CLASS_NAME: &str = "NN_MissionVendor";

/// The rows.
pub const ROWS: usize = 5;

const BACKGROUND_MESH: &[u8] = b"Interface\\NeuroNet\\NewsVendor\\NEWS_background.cmp";
const HEADLINE_FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\NewsVendor\\NEWS_headlineframe.3db";
const STORY_FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\NewsVendor\\NEWS_textframe.3db";
const VIDEO_FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\NewsVendor\\NEWS_videowindow.3db";
const ACCEPT_SOUND: &[u8] = b"ui_execute_transaction";
/// The offers' textures (`kVideoTextureLibrary`).
const MISSION_VIDEO_TEXTURES: &[u8] = b"Interface\\NeuroNet\\MissionVendor\\MissionVendor.txm";
const MISSION_VENDOR_CPP: &str = "Client\\nn\\NN_MissionVendor.cpp";

/// `MissionVendorProperties::get_icon_texture`: the texture of a mission
/// class, 1 to 6; none for another.
#[must_use]
pub fn icon_texture(class: u32) -> Option<&'static [u8]> {
    Some(match class {
        1 => b"MIS_destroy",
        2 => b"MIS_destroyinstallation",
        3 => b"MIS_assassinate",
        4 => b"MIS_destroycontraband",
        5 => b"MIS_bountyoffer",
        6 => b"MIS_retrievemissingitem",
        _ => return None,
    })
}

/// The seven icon meshes of the mission classes (`IconPaths`).
const ICON_MESHES: [&[u8]; 7] = [
    HEADLINE_ICON_MESH,
    b"Interface\\NeuroNet\\MissionVendor\\MV_missiondestroy.3db",
    b"Interface\\NeuroNet\\MissionVendor\\MV_missiondestroyinstall.3db",
    b"Interface\\NeuroNet\\MissionVendor\\MV_missionassassinate.3db",
    b"Interface\\NeuroNet\\MissionVendor\\MV_missiondestroycontra.3db",
    b"Interface\\NeuroNet\\MissionVendor\\MV_missionbounty.3db",
    b"Interface\\NeuroNet\\MissionVendor\\MV_missionretrieve.3db",
];
/// Their tooltips (`G_MissionVendorIconIds`).
const ICON_IDS: [i32; 7] = [0, 0x32fa, 0x32fb, 0x32fc, 0x32fd, 0x32fe, 0x32ff];
/// The reward lines: with the credits, and without any.
const IDS_REWARD: u32 = 0x732;
const IDS_NO_REWARD: u32 = 0x741;
/// The reject line's text.
const IDS_REJECT: u32 = 0x72f;

/// What the window reads of the client at its `Create`; given by its owner
/// when it makes it.
#[derive(Clone, Debug, Default)]
pub struct MissionVendorInput {
    /// The offers of the base of the current room, in the bucket's list
    /// order (`GetClientLocationBaseMissionOffers`; `Create` counts the
    /// current room's base's and `LoadOffers` copies the current base's,
    /// the same base in a bar).
    pub offers: Vec<MissionVendorProperties>,
    /// `GetPlayerShipArchetypeIdbaseline()`, 0 without a ship.
    pub ship_arch_id: u32,
    /// `G_MissionVendorNoMissionsReason` (`GFMISSIONVENDORWHYEMPTY`).
    pub no_missions_reason: i32,
}

/// The ids of the line without offers: 0x3b0 without a ship, else the
/// server's reason's (0 and 4 0x3d0, 1 to 3 0x384 to 0x386, any other
/// none).
#[must_use]
pub fn no_missions_ids(ship_arch_id: u32, reason: i32) -> u32 {
    if ship_arch_id == 0 {
        return 0x3b0;
    }
    match reason {
        0 | 4 => 0x3d0,
        1 => 0x384,
        2 => 0x385,
        3 => 0x386,
        _ => 0,
    }
}

/// The reward line: mad-lib 0x732 with the credits, or 0x741 without any.
fn reward(credits: u32) -> FmtStr {
    if credits != 0 {
        let mut fmt = FmtStr::new(IDS_REWARD);
        fmt.append_int(credits);
        fmt
    } else {
        FmtStr::new(IDS_NO_REWARD)
    }
}

/// The children `Create` makes with offers, in its order.
#[derive(Default)]
struct Board {
    /// The video screen's material group.
    material_group: Option<i32>,
    accept_button: Option<NodeId>,
    summary_icons: [Option<NodeId>; ROWS],
    icon_frames: [Option<NodeId>; ROWS],
    summary_boxes: [Option<NodeId>; ROWS],
    summary_dests: [Option<NodeId>; ROWS],
    summary_titles: [Option<NodeId>; ROWS],
    summary_rewards: [Option<NodeId>; ROWS],
    summary_scroll: Option<NodeId>,
    mission_reject: Option<NodeId>,
    mission_dest: Option<NodeId>,
    mission_title: Option<NodeId>,
    mission_reward: Option<NodeId>,
    full_text: Option<NodeId>,
    mission_icon: Option<NodeId>,
}

impl Board {
    #[allow(clippy::too_many_lines)]
    fn create(ui: &mut Ui, id: NodeId, base_position: Vector) -> Self {
        let (x, y, z) = (base_position.x, base_position.y, base_position.z);
        let mut made = Self::default();
        frame_static(
            ui,
            id,
            b"MissionVendorHeadlinesFrame",
            HEADLINE_FRAME_MESH,
            v(add(x, -0.215), add(y, 0.217), z),
        );
        frame_static(
            ui,
            id,
            b"MissionVendorStoryFrame",
            STORY_FRAME_MESH,
            v(add(x, -0.006), add(y, -0.149), z),
        );
        frame_static(
            ui,
            id,
            b"MissionVendorVideoFrame",
            VIDEO_FRAME_MESH,
            v(add(x, 0.364), add(y, 0.288), z),
        );
        // The video screen's material group, then the screen itself.
        made.material_group = Some(load_material_group(ui, VIDEO_SCREEN_MESH));
        frame_static(
            ui,
            id,
            b"MissionVendorVideoScreen",
            VIDEO_SCREEN_MESH,
            v(add(x, 0.364), add(y, 0.288), z),
        );
        text(
            ui,
            id,
            b"MissionVendorAcceptText",
            b"ButtonText",
            v(add(x, 0.237), add(y, 0.105), z),
            0.277,
            0x3e9,
            1,
            true,
        );
        made.accept_button = wire(
            ui,
            id,
            b"MissionVendorAcceptButton",
            Some(ACCEPT_SOUND),
            v(add(x, 0.37), add(y, 0.078), z),
            v(0.133, 0.026, 0.0),
            0x331,
        );
        let top = v(add(x, -0.39), add(y, 0.36), z);
        for row in 0..ROWS {
            let ry = row_y(top.y, row);
            made.summary_icons[row] = icon_static(
                ui,
                id,
                format!("MissionVendorSummaryIcon{row}").as_bytes(),
                v(add(top.x, -0.125), ry, top.z),
                Vector::ZERO,
            );
            made.icon_frames[row] = wire(
                ui,
                id,
                format!("MissionVendorIconFrame{row}").as_bytes(),
                Some(SELECT_SOUND),
                v(add(top.x, -0.125), ry, top.z),
                v(0.03, 0.03, 0.0),
                0x72c,
            );
            made.summary_boxes[row] = wire(
                ui,
                id,
                format!("MissionVendorSummaryBox{row}").as_bytes(),
                None,
                v(add(top.x, 0.185), ry, top.z),
                v(0.245, 0.031, 0.0),
                0x72c,
            );
            made.summary_dests[row] = text(
                ui,
                id,
                format!("MissionVendorSummaryDest{row}").as_bytes(),
                b"NewsMission",
                v(add(top.x, 0.195), add(ry, 0.017), top.z),
                0.49,
                0,
                0,
                false,
            );
            made.summary_titles[row] = text(
                ui,
                id,
                format!("MissionVendorSummaryTitle{row}").as_bytes(),
                b"NewsMission",
                v(add(top.x, 0.195), add(ry, -0.009), top.z),
                0.49,
                0,
                0,
                false,
            );
            made.summary_rewards[row] = text(
                ui,
                id,
                format!("MissionVendorSummaryReward{row}").as_bytes(),
                b"NewsMission",
                v(add(top.x, 0.293), add(ry, 0.004), top.z),
                0.27,
                0,
                2,
                false,
            );
        }
        made.summary_scroll = create_ui_scroll(
            ui,
            id,
            b"MissionVendorSummaryScroll",
            v(add(x, 0.09), add(y, 0.397), z),
            0.019,
            0.317,
            0,
            5,
            5,
            false,
        );
        made.mission_reject = text(
            ui,
            id,
            b"MissionVendorMissionReject",
            b"Normal",
            v(add(x, -0.493), add(y, 0.0085), z),
            0.7,
            IDS_REJECT,
            0,
            true,
        );
        made.mission_dest = text(
            ui,
            id,
            b"MissionVendorMissionDest",
            b"NewsMission",
            v(add(x, -0.494), add(y, 0.022), z),
            0.7,
            0,
            0,
            true,
        );
        made.mission_title = text(
            ui,
            id,
            b"MissionVendorMissionTitle",
            b"NewsMission",
            v(add(x, -0.494), add(y, -0.006), z),
            0.7,
            0,
            0,
            true,
        );
        made.mission_reward = text(
            ui,
            id,
            b"MissionVendorMissionReward",
            b"NewsMission",
            v(add(x, 0.348), add(y, 0.009), z),
            0.2,
            0,
            2,
            true,
        );
        made.full_text = create_rich_text_win(
            ui,
            id,
            b"MissionVendorMissionFullText",
            1.08,
            0.27,
            v(add(x, -0.556), add(y, -0.051), z),
            true,
        );
        made.mission_icon = icon_static(
            ui,
            id,
            b"MissionVendorIcon",
            v(-0.535, -0.111, base_position.z),
            v(0.03, 0.03, 0.0),
        );
        made
    }
}

/// The window (`NN_MissionVendor`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NnMissionVendor {
    pub control: WinControl,
    pub input: MissionVendorInput,
    /// `+0x330` {0, -0.1, -1.498}, set by `Create`.
    pub base_position: Vector,
    /// `+0x348`: the video screen's material group, `None` where `Create`
    /// made no board (the reference leaves the field unwritten there).
    pub material_group: Option<i32>,
    /// `+0x34c`: the selected offer's texture.
    pub video_texture: Option<Vec<u8>>,
    /// `+0x35c`: the video screen's material with the texture swapped in.
    pub video_material: SwappedMaterial,
    /// `+0x370`: the first offer in row 0.
    pub scroll_offset: i32,
    /// `+0x378`: the selected offer, -1 none.
    pub selected: i32,
    /// `+0x344`: `OnAcceptResult` saw the server accept; the next
    /// `Update` closes the window.
    pub close_requested: bool,
    /// `+0x37c`: the full text without a selection.
    pub status_text: FmtStr,
    /// `+0x394`: the copy of the bucket.
    pub offers: Vec<MissionVendorProperties>,
    /// `+0x448`: the offer under the mouse, -1 none.
    pub hovered: i32,
    /// `+0x44c`: the row last clicked, -1 none.
    pub clicked: i32,
    /// `+0x458`: the board has no offers.
    pub no_missions: bool,
    pub close_button: Option<NodeId>,
    pub title: Option<NodeId>,
    pub background: Option<NodeId>,
    pub accept_button: Option<NodeId>,
    pub summary_icons: [Option<NodeId>; ROWS],
    pub icon_frames: [Option<NodeId>; ROWS],
    pub summary_boxes: [Option<NodeId>; ROWS],
    pub summary_dests: [Option<NodeId>; ROWS],
    pub summary_titles: [Option<NodeId>; ROWS],
    pub summary_rewards: [Option<NodeId>; ROWS],
    pub summary_scroll: Option<NodeId>,
    pub mission_reject: Option<NodeId>,
    pub mission_dest: Option<NodeId>,
    pub mission_title: Option<NodeId>,
    pub mission_reward: Option<NodeId>,
    pub full_text: Option<NodeId>,
    pub mission_icon: Option<NodeId>,
}

impl NnMissionVendor {
    /// `NN_MissionVendor::NN_MissionVendor`.
    #[must_use]
    pub fn new(input: MissionVendorInput) -> Self {
        Self {
            input,
            hovered: -1,
            ..Self::default()
        }
    }

    fn take_board(&mut self, made: Board) {
        self.material_group = made.material_group;
        self.accept_button = made.accept_button;
        self.summary_icons = made.summary_icons;
        self.icon_frames = made.icon_frames;
        self.summary_boxes = made.summary_boxes;
        self.summary_dests = made.summary_dests;
        self.summary_titles = made.summary_titles;
        self.summary_rewards = made.summary_rewards;
        self.summary_scroll = made.summary_scroll;
        self.mission_reject = made.mission_reject;
        self.mission_dest = made.mission_dest;
        self.mission_title = made.mission_title;
        self.mission_reward = made.mission_reward;
        self.full_text = made.full_text;
        self.mission_icon = made.mission_icon;
    }

    /// The icon mesh and tooltip of a mission class: the first and 0
    /// unless the class is one of the seven.
    fn icon_for(class: u32) -> (&'static [u8], i32) {
        let index = class as usize;
        if index < ICON_MESHES.len() {
            (ICON_MESHES[index], ICON_IDS[index])
        } else {
            (ICON_MESHES[0], 0)
        }
    }

    /// `LoadOffers`: the bucket copied in order, the rows from the top,
    /// offer 0 selected, the scroll range.
    fn load_offers(&mut self, ui: &mut Ui) {
        self.offers = self.input.offers.clone();
        self.scroll_offset = 0;
        self.selected = 0;
        let last = self.offers.len() as i32 - 1;
        prop(ui, self.summary_scroll, Property::ScrollRange(0, last));
    }

    /// `RefreshRows`: the rows from the scroll offset, each shown with its
    /// offer's icon, tooltip, destination, title, reward and selection;
    /// every unused row hidden and cleared.
    fn refresh_rows(&self, ui: &mut Ui) {
        let mut row = 0;
        let start = self.scroll_offset.max(0) as usize;
        for (index, offer) in self.offers.iter().enumerate().skip(start) {
            let controls = self.row_controls(row);
            for c in controls {
                prop(ui, c, Property::Inactive(false));
            }
            for c in controls {
                prop(ui, c, Property::Hidden(false));
            }
            let (mesh, ids) = Self::icon_for(offer.mission_class);
            prop(ui, self.summary_icons[row], Property::Mesh(mesh, b""));
            prop(ui, self.icon_frames[row], Property::ToolTip(ids));
            prop(ui, self.summary_boxes[row], Property::ToolTip(ids));
            let dest = fmt_sprintf(ui, &offer.title, 0x400);
            prop(ui, self.summary_dests[row], Property::SetText(Some(&dest)));
            let title = fmt_sprintf(ui, &offer.description, 0x400);
            prop(
                ui,
                self.summary_titles[row],
                Property::SetText(Some(&title)),
            );
            let reward = fmt_sprintf(ui, &reward(offer.icon_texture_id), 0x400);
            prop(
                ui,
                self.summary_rewards[row],
                Property::SetText(Some(&reward)),
            );
            let selected = usize::from(index as i32 == self.selected);
            prop(ui, self.icon_frames[row], Property::Other(0xc, selected, 0));
            prop(
                ui,
                self.summary_boxes[row],
                Property::Other(0xc, selected, 0),
            );
            row += 1;
            if row >= ROWS {
                return;
            }
        }
        for row in row..ROWS {
            let controls = self.row_controls(row);
            for c in controls {
                prop(ui, c, Property::Inactive(true));
            }
            for c in controls {
                prop(ui, c, Property::Hidden(true));
            }
            prop(
                ui,
                self.summary_icons[row],
                Property::Mesh(ICON_MESHES[0], b""),
            );
            for c in [
                self.summary_boxes[row],
                self.summary_dests[row],
                self.summary_titles[row],
                self.summary_rewards[row],
            ] {
                prop(ui, c, Property::Other(0x1e, 0, 0));
            }
        }
    }

    fn row_controls(&self, row: usize) -> [Option<NodeId>; 6] {
        [
            self.summary_icons[row],
            self.icon_frames[row],
            self.summary_boxes[row],
            self.summary_dests[row],
            self.summary_titles[row],
            self.summary_rewards[row],
        ]
    }

    /// The selected offer, when it is one of the offers (the reference
    /// reads past the array for a selection outside it; D1298).
    fn selected_offer(&self) -> Option<&MissionVendorProperties> {
        usize::try_from(self.selected)
            .ok()
            .and_then(|i| self.offers.get(i))
    }

    /// `ShowSelected`: without a selection the reject line, the three
    /// lines cleared and the status text in the pane; else the offer's
    /// lines, its briefing in the pane and `UpdateVideo`.
    fn show_selected(&mut self, ui: &mut Ui) {
        if self.selected == -1 {
            prop(
                ui,
                self.mission_reject,
                Property::Other(0x1e, IDS_REJECT as usize, 0),
            );
            for c in [self.mission_dest, self.mission_title, self.mission_reward] {
                prop(ui, c, Property::Other(0x1e, 0, 0));
            }
            let status = fmt_sprintf(ui, &self.status_text, 0x400);
            fill_story(ui, self.full_text, &story_list(&status), false);
            return;
        }
        let Some(offer) = self.selected_offer().cloned() else {
            return;
        };
        let dest = fmt_sprintf(ui, &offer.title, 0x400);
        prop(ui, self.mission_dest, Property::SetText(Some(&dest)));
        let title = fmt_sprintf(ui, &offer.description, 0x400);
        prop(ui, self.mission_title, Property::SetText(Some(&title)));
        let reward = fmt_sprintf(ui, &reward(offer.icon_texture_id), 0x400);
        prop(ui, self.mission_reward, Property::SetText(Some(&reward)));
        prop(ui, self.mission_reject, Property::Other(0x1e, 0, 0));
        let briefing = fmt_sprintf(ui, &offer.briefing, 0x400);
        fill_story(ui, self.full_text, &story_list(&briefing), false);
        self.update_video(ui, &offer);
    }

    /// `ResetVideo`: the texture name emptied and the swap released.
    fn reset_video(&mut self, ui: &mut Ui) {
        self.video_texture = None;
        self.video_material
            .release(crate::swapped_material::mesh_loader(ui));
    }

    /// `UpdateVideo`: the offer's class's texture swapped into
    /// "MV_vidmaterial" (the previous swap undone first), then its icon
    /// mesh and tooltip, shown. A class without a texture leaves the swap
    /// alone (the reference reads through null).
    fn update_video(&mut self, ui: &mut Ui, offer: &MissionVendorProperties) {
        if let Some(texture) = icon_texture(offer.mission_class) {
            self.reset_video(ui);
            self.video_texture = Some(texture.to_vec());
            if !self
                .video_material
                .init(crate::swapped_material::mesh_loader(ui), VIDEO_MATERIAL)
            {
                no_video_material(MISSION_VENDOR_CPP, 0x3af, "vendor\n");
            }
            self.video_material.swap(
                crate::swapped_material::mesh_loader(ui),
                texture,
                MISSION_VIDEO_TEXTURES,
            );
        }
        let (mesh, ids) = Self::icon_for(offer.mission_class);
        prop(ui, self.mission_icon, Property::Mesh(mesh, b""));
        prop(ui, self.mission_icon, Property::ToolTip(ids));
        prop(ui, self.mission_icon, Property::Hidden(false));
    }

    /// `RevealSelectedOffer`: the title, the description and the briefing.
    fn reveal_selected(&self, ui: &mut Ui) {
        if let Some(offer) = self.selected_offer().cloned() {
            reveal(ui, &offer.title);
            reveal(ui, &offer.description);
            reveal(ui, &offer.briefing);
        }
    }

    /// `Draw`'s state with offers: every child at layer 0x64, the hovered
    /// row's frame and box 0x65, the selected row's 0x66 (while a row was
    /// clicked); both columns joined, the background 0x63 and the briefing
    /// 0x67. Without offers nothing.
    fn draw_state(&self, ui: &mut Ui, id: NodeId) {
        if self.no_missions {
            return;
        }
        let row_controls = |row: i32| -> [Option<NodeId>; 2] {
            usize::try_from(row)
                .ok()
                .filter(|&r| r < ROWS)
                .map_or([None, None], |r| {
                    [self.icon_frames[r], self.summary_boxes[r]]
                })
        };
        let hovered = row_controls(self.hovered - self.scroll_offset);
        let selected = row_controls(self.selected - self.scroll_offset);
        for child in ui.children(id) {
            let mut layer = 0x64;
            if self.hovered >= 0 && hovered.contains(&Some(child)) {
                layer = 0x65;
            }
            if self.clicked >= 0 && selected.contains(&Some(child)) {
                layer = 0x66;
            }
            if let Some(n) = ui.node_mut(child) {
                n.draw_layer = layer;
            }
        }
        for column in [&self.icon_frames, &self.summary_boxes] {
            let ids: Vec<NodeId> = column.iter().flatten().copied().collect();
            if ids.len() == ROWS {
                join_column(ui, &ids);
            }
        }
        for (node, layer) in [(self.background, 0x63), (self.full_text, 0x67)] {
            if let Some(n) = node.and_then(|n| ui.node_mut(n)) {
                n.draw_layer = layer;
            }
        }
    }

    fn row_of(&self, from: NodeId) -> Option<usize> {
        (0..ROWS)
            .find(|&r| self.icon_frames[r] == Some(from) || self.summary_boxes[r] == Some(from))
    }

    /// `SetProperty`'s hover walk: the hovered offer written (0x2c) or
    /// cleared (0x2d, compared with the row minus the scroll offset, as
    /// the reference does) on every pass until the sender's row is found;
    /// then the row's other wire button gets the same message.
    fn hover(&mut self, ui: &mut Ui, msg: i32, from: NodeId) {
        let found = self.row_of(from);
        let passes = found.map_or(ROWS, |r| r + 1);
        for row in 0..passes {
            let row = row as i32;
            if msg == 0x2c {
                self.hovered = self.scroll_offset + row;
            } else if self.hovered == row - self.scroll_offset {
                self.hovered = -1;
            }
        }
        let Some(row) = found else { return };
        for other in [self.icon_frames[row], self.summary_boxes[row]] {
            if other != Some(from) {
                prop(ui, other, Property::Other(msg, 0, 0));
            }
        }
    }
}

impl Widget for NnMissionVendor {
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
    /// `NN_MissionVendor::Create`: the extents, hit offset and base
    /// position, the background, the close button and the title; without
    /// offers the line why, the cancel handler and `Win3D::Create`; with
    /// them the board, layer 0x64, the offers, the rows, the selected
    /// offer and its reveals, the cancel handler and `Win3D::Create`.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        self.control.half_extents = v(0.43, 0.3, 0.0);
        self.control.hit_offset = v(0.0, 0.033, -1.0);
        self.base_position = v(0.0, -0.1, -1.498);
        let base_position = self.base_position;
        let (x, y, z) = (base_position.x, base_position.y, base_position.z);
        let count = self.input.offers.len();
        let no_missions_ids =
            no_missions_ids(self.input.ship_arch_id, self.input.no_missions_reason);
        let mut parts = (None, None, None);
        let mut board = None;
        ui.lend(id, self, |ui| {
            let background = super::news::create_background(
                ui,
                id,
                b"MissionVendorBackground",
                BACKGROUND_MESH,
                v(x, y, z),
            );
            let close = close_button(
                ui,
                id,
                b"MissionVendorCloseButton",
                v(add(x, 0.584), add(y, 0.455), z),
                0.025,
                0x72e,
            );
            let title = text(
                ui,
                id,
                b"MissionVendorTitle",
                b"PageHeader",
                v(add(x, -0.6), add(y, 0.486), z),
                1.2,
                0x72b,
                1,
                true,
            );
            parts = (background, close, title);
            if count == 0 {
                text(
                    ui,
                    id,
                    b"MissionVendorNoMissions",
                    b"SubHeader",
                    v(-0.54, -0.01, base_position.z),
                    1.055,
                    no_missions_ids,
                    1,
                    true,
                );
            } else {
                board = Some(Board::create(ui, id, base_position));
            }
        });
        (self.background, self.close_button, self.title) = parts;
        if let Some(made) = board {
            self.take_board(made);
            if let Some(n) = ui.node_mut(id) {
                n.draw_layer = 0x64;
            }
            self.load_offers(ui);
            self.refresh_rows(ui);
            self.show_selected(ui);
            if self.selected != -1 {
                self.reveal_selected(ui);
            }
        } else {
            self.no_missions = true;
        }
        ui.services.push_cancel_handler(id, 0);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: `NN_MissionVendor`'s (the swap released and the
    /// material group deleted), `WinControl`'s, then `Event::Handler`'s
    /// (off the cancel stack).
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        self.reset_video(ui);
        if let Some(group) = self.material_group.take() {
            delete_material_group(ui, group);
        }
        base::on_delete(ui, id, &mut self.control);
        ui.services.remove_cancel_handler(id, 0);
    }
    /// `NN_MissionVendor::Update`: `Win3D::Update`, then the close
    /// `OnAcceptResult` asked for (`NavBarCloseService(false)` and
    /// `DeleteSelf`). (The frame time it reads is dropped.)
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        if std::mem::take(&mut self.close_requested) {
            crate::base::nav_services::close_open_service(ui, false);
            ui.lend(id, self, |ui| delete_self(ui, id));
        }
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        self.draw_state(ui, id);
        ui.draw_children(id, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `NN_MissionVendor::SetProperty`: every message answers 0 and none
    /// reaches `WinControl`'s.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::Other(0x4e, _, _) => {
                ui.lend(id, self, |ui| delete_self(ui, id));
            }
            Property::ScrollChanged(from, value) => {
                if Some(from) == self.summary_scroll && value != self.scroll_offset {
                    self.scroll_offset = value;
                    self.refresh_rows(ui);
                }
            }
            Property::FromChild {
                msg: msg @ (0x2c | 0x2d),
                from,
                ..
            } => self.hover(ui, msg, from),
            Property::FromChild {
                msg: 0x26, from, ..
            } => {
                if Some(from) == self.close_button {
                    // The result callback is never set (`ResultCallback`
                    // stays null), so none is called.
                    crate::base::nav_services::close_open_service(ui, false);
                    ui.lend(id, self, |ui| delete_self(ui, id));
                } else if Some(from) == self.accept_button {
                    // The selected offer accepted:
                    // `IServer::MissionResponse(target, system, true,
                    // session)`. The window stays open until
                    // `OnAcceptResult`.
                    if self.selected >= 0
                        && let Some(offer) = self.selected_offer()
                    {
                        ui.request(crate::client::ClientRequest::MissionVendorAccept {
                            target_id: offer.target_id,
                            system_id: offer.system_id,
                        });
                    }
                } else {
                    self.clicked = self.row_of(from).map_or(-1, |r| r as i32);
                    self.selected = self.scroll_offset + self.clicked;
                    self.refresh_rows(ui);
                    self.show_selected(ui);
                    if self.selected != -1 {
                        self.reveal_selected(ui);
                    }
                }
            }
            _ => {}
        }
        0
    }
}

/// `WINFACTORY<NN_MissionVendor>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || {
        Box::new(NnMissionVendor::new(MissionVendorInput::default()))
    });
}

/// `MissionVendorButton::Activate`: the window made with no parent,
/// reading `input` (the software cursor's flag is the owner's).
pub fn open(ui: &mut Ui, input: MissionVendorInput) -> Option<NodeId> {
    let id = ui.create(
        Box::new(NnMissionVendor::new(input)),
        Some(CLASS_NAME),
        None,
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    Some(id)
}

/// `NN_MissionVendor::OnAcceptResult`: the server's answer to the accept,
/// for the open window (`Win3DFindByClassName`), if any. Accepted, the
/// window closes at its next `Update`; refused, the selection is cleared
/// and the reason becomes the status text, then the rows and the pane are
/// shown again.
pub fn on_accept_result(ui: &mut Ui, result: &MissionVendorAcceptance) {
    let Some(id) = ui.find_by_class_name(CLASS) else {
        return;
    };
    ui.with_widget(id, (), |w, ui| {
        let Some(window) = w.as_any_mut().downcast_mut::<NnMissionVendor>() else {
            return;
        };
        if result.accepted {
            window.close_requested = true;
            return;
        }
        window.selected = -1;
        window.status_text = result.reason.clone();
        window.refresh_rows(ui);
        window.show_selected(ui);
        if window.selected != -1 {
            window.reveal_selected(ui);
        }
    });
}

/// `NN_MissionVendor::OnEvent` (the `Event::Handler` face): `USER_CANCEL`'s
/// close (0x10, which the cancel stack sends) deletes the window with its
/// children after the navigation bar's close (`NavBarCloseService(false)`);
/// any other event is not taken. (The result callback before them is never
/// set.)
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> bool {
    if msg != 0x10 {
        return false;
    }
    crate::base::nav_services::close_open_service(ui, false);
    delete_self(ui, id);
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ClientRequest;
    use neuron_client::ui::widescreen::Surface;

    fn offer(key: i32, target_id: u32, system_id: u32) -> MissionVendorProperties {
        MissionVendorProperties {
            key,
            target_id,
            system_id,
            ..MissionVendorProperties::default()
        }
    }

    fn accepts(ui: &mut Ui) -> Vec<ClientRequest> {
        let mut out = Vec::new();
        ui.drain_requests(&mut |_, request| {
            if let Ok(r) = request.downcast::<ClientRequest>() {
                out.push(*r);
            }
        });
        out
    }

    /// The accept asks the server about the selected offer and leaves the
    /// window open; a refusal clears the selection and shows the reason;
    /// an acceptance closes the window at its next update.
    #[test]
    fn the_accept_asks_the_server_and_its_answer_closes_or_refuses() {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let input = MissionVendorInput {
            offers: vec![offer(1, 0x11, 0x21), offer(2, 0x12, 0x22)],
            ship_arch_id: 7,
            no_missions_reason: 0,
        };
        let id = open(&mut ui, input).expect("the window");
        fn window(ui: &Ui, id: NodeId) -> &NnMissionVendor {
            ui.widget::<NnMissionVendor>(id).expect("open")
        }
        let accept = window(&ui, id).accept_button.expect("the accept button");
        assert_eq!(window(&ui, id).selected, 0);
        let click = || Property::FromChild {
            msg: 0x26,
            from: accept,
            value: 0,
        };
        ui.property(id, click());
        assert_eq!(
            accepts(&mut ui),
            [ClientRequest::MissionVendorAccept {
                target_id: 0x11,
                system_id: 0x21,
            }]
        );
        assert!(ui.contains(id), "open until the answer");

        // Refused: no selection, the reason as the status text; a second
        // accept asks nothing.
        let reason = FmtStr::new(0x1234);
        on_accept_result(
            &mut ui,
            &MissionVendorAcceptance {
                key: 1,
                target_id: 0x11,
                accepted: false,
                reason: reason.clone(),
            },
        );
        assert_eq!(window(&ui, id).selected, -1);
        assert_eq!(window(&ui, id).status_text, reason);
        ui.property(id, click());
        assert!(accepts(&mut ui).is_empty());

        // Accepted: the next update closes it.
        on_accept_result(
            &mut ui,
            &MissionVendorAcceptance {
                accepted: true,
                ..MissionVendorAcceptance::default()
            },
        );
        assert!(window(&ui, id).close_requested);
        ui.update_all(0.0);
        assert!(!ui.contains(id), "closed");
        // With no window open an answer does nothing.
        on_accept_result(&mut ui, &MissionVendorAcceptance::default());
    }

    #[test]
    fn the_empty_boards_line_names_the_missing_ship_first() {
        assert_eq!(no_missions_ids(0, 3), 0x3b0);
        assert_eq!(no_missions_ids(7, 0), 0x3d0);
        assert_eq!(no_missions_ids(7, 1), 0x384);
        assert_eq!(no_missions_ids(7, 3), 0x386);
        assert_eq!(no_missions_ids(7, 4), 0x3d0);
        assert_eq!(no_missions_ids(7, 5), 0);
    }
}
