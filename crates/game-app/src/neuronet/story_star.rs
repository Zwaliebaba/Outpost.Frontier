//! The NeuroNet's mission log (`nn_story_star.cpp`, the factory class
//! "NeuroNetStoryStar"): the story-star panel the bar's mission-log button
//! (`USER_STORY_STAR`, panel 0x67) opens, with the history of the player's
//! objectives and log entries in a rich-text window, and the Mission and Log
//! toggles in single player.
//!
//! After the player's death the bar forces the log open
//! (`GetForceMissionLog`): the game is paused under it, and the reload and
//! main menu buttons stand in for the close button and the toggles. Their
//! choices are the client's ([`crate::client::ClientRequest::LoadAutosave`],
//! `OpenLoadSave(3)`, `QuitRequested`). Outside single player the rows are
//! respawn, new player and new server, each with the intro mode it leaves
//! the game with. The history's upkeep is `story_star_model`'s.

use game_sim::protocol::fmtstr::FmtStr;
use neuron_client::text::rdl::{RdlNode, RenderDisplayList, append_text_maybe_markup, load_ids};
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

use super::arrival_text::ids_text;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NeuroNetStoryStar";
const CLASS_NAME: &str = "NeuroNetStoryStar";
/// The bar's panel id (`NN_MainButton::OnEvent`'s 0x67).
pub const PANEL_ID: i32 = 0x67;

const FRAME_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp";
const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\x.3db";
const SELECT_SOUND: &[u8] = b"ui_select_item";
const BUTTON_TEXT_STYLE: &[u8] = b"ButtonText";

/// The plain style of the history and its highlight.
const PLAIN_STYLE: u16 = 0x9ca4;
const HIGHLIGHT_STYLE: u16 = 0x3d0a;
/// The text of an empty history.
const IDS_EMPTY_HISTORY: u32 = 0x40f;
/// A log heading: highlighted, never prefixed (`kIdsLogHeading`).
const IDS_LOG_HEADING: u32 = 0x723;
/// The prefixes of an entry without a ':': an objective, the first one of
/// the forced log, a log line.
const IDS_OBJECTIVE_PREFIX: u32 = 0x626;
const IDS_FORCED_PREFIX: u32 = 0x3db;
const IDS_LOG_PREFIX: u32 = 0x63c;
/// `G_NnTextScratchCapacity`, in characters.
const SCRATCH_CHARS: usize = 0x1000;

/// The bits of a reference `float` (`NnFloatBits`).
const fn f(bits: u32) -> f32 {
    f32::from_bits(bits)
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// What the window reads of the client; set by its owner when it opens it.
#[derive(Clone, Debug, Default)]
pub struct StoryStarInput {
    /// `SinglePlayer()`.
    pub single_player: bool,
    /// `NN_MainButton::GetForceMissionLog()` (the player died): the game
    /// paused under the log and the reload and main menu buttons in place
    /// of the close button and the toggles.
    pub force_mission_log: bool,
    /// `G_StoryStarHistory`, newest first, as `StoryStarLoadHistory` reads
    /// it from the player's mission log (`SendCommonSetMissionLog`).
    pub history: Vec<FmtStr>,
    /// `!G_BestPaths.empty()`: a mission's route is there, with or without
    /// waypoints, and the window opens on the objectives.
    pub has_best_path: bool,
    /// The current best path's waypoint texts (`BestPathGetWaypoint`'s
    /// markers through `StoryStarResolveIds`).
    pub best_path: Vec<FmtStr>,
}

/// `StoryStarLoadHistory(data, size)`: the records of a mission-log block
/// (its type at 0, the count at 4, the flattened format strings from 8), in
/// order. A block too short for its count gives the records read so far.
#[must_use]
pub fn load_history(data: &[u8]) -> Vec<FmtStr> {
    let Some(count) = data
        .get(4..8)
        .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    else {
        return Vec::new();
    };
    let mut history = Vec::new();
    let mut at = 8;
    for _ in 0..count.max(0) {
        let Ok((record, used)) = FmtStr::unflatten(data.get(at..).unwrap_or(&[])) else {
            break;
        };
        history.push(record);
        at += used;
    }
    history
}

/// `FormatFmtStrMadLib(text, buffer, chars, include_mission)` over the
/// interface's string tables.
fn format_entry(ui: &Ui, text: &FmtStr, chars: usize, include_mission: bool) -> Vec<u16> {
    super::mad_lib::format_fmt_str_mad_lib(ui.catalogs.as_deref(), text, chars, include_mission)
}

/// The window (`NeuroNetStoryStar`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NeuroNetStoryStar {
    pub control: WinControl,
    pub input: StoryStarInput,
    /// `+0x330` "StoryStarCloseButton".
    pub close_button: Option<NodeId>,
    /// `+0x334` "StoryStarHistoryText".
    pub history_text: Option<NodeId>,
    /// `+0x338`: the history's size when the text was built.
    pub history_shown_count: usize,
    /// `+0x36c..+0x378`: the Mission and Log toggles and their labels.
    pub mission_button: Option<NodeId>,
    pub mission_text: Option<NodeId>,
    pub log_button: Option<NodeId>,
    pub log_text: Option<NodeId>,
    /// `+0x37c`: the objectives page (the constructor's 1) or the log.
    pub mission_mode: bool,
    /// `+0x380`, `+0x384`: each page's kept scroll.
    pub mission_scroll_y: i32,
    pub log_scroll_y: i32,
    /// `+0x388`: the scroll the next `Draw` applies, -1 for none.
    pub pending_scroll_y: i32,
    /// `+0x354..+0x368` and their labels: the forced log's load-autosave,
    /// load-savegame and main menu buttons (the first two in single player).
    pub load_autosave_button: Option<NodeId>,
    pub load_savegame_button: Option<NodeId>,
    pub main_menu_button: Option<NodeId>,
    pub load_autosave_text: Option<NodeId>,
    pub load_savegame_text: Option<NodeId>,
    pub main_menu_text: Option<NodeId>,
    /// `+0x36c..+0x378`: the forced log's respawn, new player and new
    /// server buttons, outside single player.
    pub multiplayer_buttons: [Option<NodeId>; 3],
    /// `+0x38c`: the forced log paused the game (`NnModalPauseGame`).
    pub paused_game: bool,
    /// `+0x390`: the cursor's draw flag when it did.
    pub saved_cursor_draw_flag: bool,
}

impl NeuroNetStoryStar {
    /// `NeuroNetStoryStar::NeuroNetStoryStar`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            mission_mode: true,
            pending_scroll_y: -1,
            ..Self::default()
        }
    }

    fn with_history<R>(
        ui: &mut Ui,
        id: Option<NodeId>,
        f: impl FnOnce(&mut RichTextWin, &mut Ui) -> R,
    ) -> Option<R> {
        let id = id?;
        ui.with_widget(id, None, |w, ui| {
            w.as_any_mut()
                .downcast_mut::<RichTextWin>()
                .map(|r| f(r, ui))
        })
    }

    /// `Create`'s controls: the close button, or with the forced log the
    /// game paused (`G_bNnScreenUp`, `NnModalPauseGame`); the title and the
    /// text; then the forced log's reload and main menu buttons with their
    /// labels (`G_bNnKeepPanelOpen` raised), or in single player the Mission
    /// and Log toggles.
    fn create_controls(&mut self, ui: &mut Ui, id: NodeId) {
        if self.input.force_mission_log {
            ui.request(crate::client::ClientRequest::NnScreenUp);
            ui.request(crate::client::ClientRequest::ModalTick(true));
            self.saved_cursor_draw_flag = ui.cursor_drawn;
            ui.cursor_drawn = true;
            self.paused_game = true;
        }
        if !self.input.force_mission_log {
            self.close_button = create_button_control(
                ui,
                id,
                b"StoryStarCloseButton",
                Some(CLOSE_MESH),
                &ButtonInit {
                    sound: Some(SELECT_SOUND),
                    position: v(f(0x3ecf_5c29), f(0x3e74_bc6a), 0.0),
                    half_extents: v(f(0x3c93_74bc), f(0x3c93_74bc), 0.0),
                    tooltip: 0x409,
                    ..ButtonInit::default()
                },
            );
        }
        let single_player = self.input.single_player;
        let _ = create_text_control(
            ui,
            id,
            b"StoryStarTitle",
            &TextInit {
                style: Some(b"PageHeader"),
                position: v(f(0xbed7_0a3d), f(0x3e80_8312), 0.0),
                width: f(0x3f59_db23),
                height: f(0x3cf5_c28f),
                ids: if single_player { 0x610 } else { 0x62f },
                justification: 1,
                corner_anchor: true,
                ..TextInit::default()
            },
        );
        let height = if self.input.force_mission_log && !single_player {
            f(0x3e9e_353f)
        } else {
            f(0x3ebc_6a7f)
        };
        self.history_text = create_rich_text_win(
            ui,
            id,
            b"StoryStarHistoryText",
            f(0x3f45_1eb8),
            height,
            v(f(0xbec7_ae14), f(0x3e4c_cccd), 0.0),
            true,
        );
        self.mission_scroll_y = 0;
        self.log_scroll_y = 0;
        self.pending_scroll_y = -1;
        if self.input.force_mission_log {
            self.create_forced_buttons(ui, id, single_player);
        } else if single_player {
            let half = v(f(0x3e08_3127), f(0x3cd4_fdf4), 0.0);
            let toggle = |ui: &mut Ui, name: &[u8], x: u32, tooltip: i32| {
                create_wire_button_control(
                    ui,
                    id,
                    name,
                    &WireButtonInit {
                        sound: Some(SELECT_SOUND),
                        position: v(f(x), f(0xbe57_0a3d), 0.0),
                        half_extents: half,
                        tooltip,
                        ..WireButtonInit::default()
                    },
                )
            };
            let label = |ui: &mut Ui, name: &[u8], x: u32, width: u32, ids: u32| {
                create_text_control(
                    ui,
                    id,
                    name,
                    &TextInit {
                        style: Some(BUTTON_TEXT_STYLE),
                        position: v(f(x), f(0xbe40_8312), 0.0),
                        width: f(width),
                        height: f(0x3cf5_c28f),
                        ids,
                        justification: 1,
                        corner_anchor: true,
                        ..TextInit::default()
                    },
                )
            };
            self.mission_button = toggle(ui, b"MissionButton", 0xbe4f_df3b, 0x323);
            self.mission_text = label(ui, b"MissionText", 0xbeab_020c, 0x3e88_3127, 0x628);
            self.log_button = toggle(ui, b"LogButton", 0x3e4d_d2f2, 0x324);
            self.log_text = label(ui, b"LogText", 0x3d8b_4396, 0x3e89_374c, 0x629);
        }
    }

    /// The forced log's buttons (wire buttons, tooltips 0x320 to 0x322;
    /// outside single player 0x5d0 to 0x5d2) and their labels (ids 0x652,
    /// 0x653, 0x655; 0x751, 0x5ce, 0x5cf), in `Create`'s order; the bar
    /// keeps its panel open (`G_bNnKeepPanelOpen`).
    fn create_forced_buttons(&mut self, ui: &mut Ui, id: NodeId, single_player: bool) {
        super::main_button::set_keep_panel_open(ui, true);
        let half = v(f(0x3e08_3127), f(0x3cd4_fdf4), 0.0);
        // The two rows: single player's (and the main menu's), and
        // multiplayer's below it.
        let (upper, lower) = (0xbe57_0a3d, 0xbe17_8d50);
        let button = |ui: &mut Ui, name: &[u8], (x, y): (u32, u32), tooltip: i32| {
            create_wire_button_control(
                ui,
                id,
                name,
                &WireButtonInit {
                    sound: Some(SELECT_SOUND),
                    position: v(f(x), f(y), 0.0),
                    half_extents: half,
                    tooltip,
                    ..WireButtonInit::default()
                },
            )
        };
        if single_player {
            let (left, right) = ((0xbe8e_5604, upper), (0x3e8c_49ba, upper));
            self.load_autosave_button = button(ui, b"LoadAutosaveButton", left, 0x320);
            self.load_savegame_button = button(ui, b"LoadSavegameButton", right, 0x321);
        }
        self.main_menu_button = button(ui, b"MainMenuButton", (0xba83_126f, upper), 0x322);
        if !single_player {
            self.multiplayer_buttons = [
                button(ui, b"RespawnButtonButton", (0xbe8e_5604, lower), 0x5d0),
                button(ui, b"NewPlayerButtonButton", (0xba83_126f, lower), 0x5d1),
                button(ui, b"NewServerButtonButton", (0x3e8c_49ba, lower), 0x5d2),
            ];
        }
        let (upper, lower) = (0xbe42_8f5c, 0xbe03_126f);
        let label = |ui: &mut Ui, name: &[u8], (x, y): (u32, u32), ids: u32| {
            create_text_control(
                ui,
                id,
                name,
                &TextInit {
                    style: Some(BUTTON_TEXT_STYLE),
                    position: v(f(x), f(y), 0.0),
                    width: f(0x3e86_24dd),
                    height: f(0x3cf5_c28f),
                    ids,
                    justification: 1,
                    corner_anchor: true,
                    ..TextInit::default()
                },
            )
        };
        if single_player {
            let (left, right) = ((0xbed1_6873, upper), (0x3e12_6e98, upper));
            self.load_autosave_text = label(ui, b"LoadAutosaveText", left, 0x652);
            self.load_savegame_text = label(ui, b"LoadSavegameText", right, 0x653);
        }
        self.main_menu_text = label(ui, b"MainMenuText", (0xbe05_1eb8, upper), 0x655);
        if !single_player {
            let _ = label(ui, b"RespawnTextText", (0xbed1_6873, lower), 0x751);
            let _ = label(ui, b"NewPlayerTextText", (0xbe05_1eb8, lower), 0x5ce);
            let _ = label(ui, b"NewServerTextText", (0x3e12_6e98, lower), 0x5cf);
        }
    }

    /// A choice's first steps: the bar's panel closed
    /// (`NnMainButtonOnModalOpen`) and the navigation bar's service tab
    /// (`NavBarCloseService(true)`).
    ///
    /// The window is back in its node meanwhile: the bar's 0xEF02 deletes
    /// it there (PT210).
    fn close_panels(&mut self, ui: &mut Ui, id: NodeId) {
        ui.lend(id, self, super::main_button::on_modal_open);
        crate::base::nav_services::close_open_service(ui, true);
    }

    /// `SetMissionMode(mission)`: the current page's scroll kept, the new
    /// page's pending, the toggles highlighted, the text rebuilt.
    pub fn set_mission_mode(&mut self, ui: &mut Ui, mission: bool) {
        let scroll_y = Self::with_history(ui, self.history_text, |r, _| r.base.scroll_origin())
            .and_then(|(_, y)| y)
            .unwrap_or(0);
        if self.mission_mode {
            self.mission_scroll_y = scroll_y;
        } else {
            self.log_scroll_y = scroll_y;
        }
        self.mission_mode = mission;
        self.pending_scroll_y = if mission {
            self.mission_scroll_y
        } else {
            self.log_scroll_y
        };
        if self.mission_button.is_some() && self.log_button.is_some() {
            let on = usize::from(mission);
            let off = usize::from(!mission);
            for (control, value) in [
                (self.mission_button, on),
                (self.mission_text, on),
                (self.log_button, off),
                (self.log_text, off),
            ] {
                if let Some(c) = control {
                    ui.property(c, Property::Other(0xc, value, 0));
                }
            }
        }
        self.rebuild_history_text(ui);
    }

    /// `RebuildHistoryText`: the history's objectives (the objectives page)
    /// or its log lines (the log), each on its own line, into the text.
    pub fn rebuild_history_text(&mut self, ui: &mut Ui) {
        let mut list = RenderDisplayList::new();
        list.push(RdlNode::Style(PLAIN_STYLE));
        self.history_shown_count = self.input.history.len();
        let catalogs = ui.catalogs.clone();
        if self.input.history.is_empty() {
            if let Some(c) = catalogs.as_deref() {
                let _ = load_ids(&mut list, c, IDS_EMPTY_HISTORY);
            }
        } else {
            let mut any_shown = false;
            let mut current_found = false;
            for entry in &self.input.history {
                let formatted = format_entry(ui, entry, SCRATCH_CHARS, true);
                let mut text: &[u16] = &formatted;
                if self.mission_mode {
                    if formatted.first() == Some(&u16::from(b'*')) {
                        continue;
                    }
                    // The waypoint's marker and the entry, both without
                    // their `M` values, in the two halves of the field.
                    let half = SCRATCH_CHARS / 2;
                    let matched = !current_found && {
                        let entry = format_entry(ui, entry, half, false);
                        self.input
                            .best_path
                            .iter()
                            .any(|marker| format_entry(ui, marker, half, false) == entry)
                    };
                    if matched {
                        current_found = true;
                        list.push(RdlNode::Style(HIGHLIGHT_STYLE));
                    } else {
                        list.push(RdlNode::Style(PLAIN_STYLE));
                    }
                } else {
                    if formatted.first() != Some(&u16::from(b'*')) {
                        continue;
                    }
                    text = &formatted[1..];
                }
                if any_shown {
                    append_text_maybe_markup(&mut list, &[u16::from(b'\n')], false);
                }
                let heading = entry.mad_lib_id == IDS_LOG_HEADING;
                if heading {
                    list.push(RdlNode::Style(HIGHLIGHT_STYLE));
                }
                if !formatted.contains(&u16::from(b':')) && !heading {
                    let prefix = if self.mission_mode {
                        if self.input.force_mission_log && !any_shown {
                            IDS_FORCED_PREFIX
                        } else {
                            IDS_OBJECTIVE_PREFIX
                        }
                    } else {
                        IDS_LOG_PREFIX
                    };
                    let mut line = ids_text(catalogs.as_deref(), prefix, SCRATCH_CHARS);
                    line.extend_from_slice(text);
                    append_text_maybe_markup(&mut list, &line, false);
                } else {
                    append_text_maybe_markup(&mut list, text, false);
                }
                any_shown = true;
            }
        }
        let _ = Self::with_history(ui, self.history_text, |r, _| {
            r.clear_content();
            r.append_content(&list);
        });
    }
}

impl Widget for NeuroNetStoryStar {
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
    /// `NeuroNetStoryStar::Create`: the frame mesh and its half extents,
    /// the controls, the opening page (the log in single player with no
    /// best path and no forced log), no offset, hidden; then `Win3D`'s.
    /// `NavBarCloseService(1)` first: the navigation bar's open service tab.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        crate::base::nav_services::close_open_service(ui, true);
        let _ = base::set_mesh(ui, id, &mut self.control, FRAME_MESH, b"");
        let _ = self.control.half_extents_from_mesh();
        ui.lend(id, self, |ui| {
            ui.with_widget(id, (), |w, ui| {
                if let Some(s) = w.as_any_mut().downcast_mut::<NeuroNetStoryStar>() {
                    s.create_controls(ui, id);
                }
            });
        });
        let mut mission = true;
        if !self.input.has_best_path && !self.input.force_mission_log && self.input.single_player {
            self.mission_mode = false;
            mission = false;
        }
        ui.lend(id, self, |ui| {
            ui.with_widget(id, (), |w, ui| {
                if let Some(s) = w.as_any_mut().downcast_mut::<NeuroNetStoryStar>() {
                    s.set_mission_mode(ui, mission);
                }
            });
        });
        base::set_offset(ui, id, self, Vector::ZERO);
        if let Some(n) = ui.node_mut(id) {
            n.flags &= 0xfc;
        }
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructor: the bar no longer kept open; a game the forced log
    /// paused resumes (`NnModalResumeGame` with the kept cursor flag) and
    /// `G_bNnScreenUp` drops.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        super::main_button::set_keep_panel_open(ui, false);
        if self.paused_game {
            ui.request(crate::client::ClientRequest::ModalTick(false));
            ui.cursor_drawn = self.saved_cursor_draw_flag;
            self.paused_game = false;
            ui.request(crate::client::ClientRequest::NnScreenDown);
        }
        base::on_delete(ui, id, &mut self.control);
    }
    /// `NeuroNetStoryStar::Update`: `Win3D::Update`, then the text rebuilt
    /// when the history changed size.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        if self.history_shown_count != self.input.history.len() {
            self.rebuild_history_text(ui);
        }
    }
    /// `NeuroNetStoryStar::Draw` (`nn_story_star.cpp:1297`):
    /// `WinControl::Draw` (the frame mesh `Create` set, :846, then the
    /// children), then a pending scroll.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        base::draw(ui, id, &self.control, host);
        if self.pending_scroll_y >= 0 {
            let y = self.pending_scroll_y;
            let _ = Self::with_history(ui, self.history_text, |r, ui| {
                r.base.set_scroll_origin(ui, 0, y);
            });
            self.pending_scroll_y = -1;
        }
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `NeuroNetStoryStar::Slot23`: 0xEF01 puts the window on its parent's
    /// position and shows it; 0xEF02 unlinks and deletes it with its
    /// subtree. Neither reaches `WinControl`'s, nor does anything else.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        match msg {
            0xef01 => {
                if let Some(parent) = ui.node(id).and_then(|n| n.parent()) {
                    let position = ui.node(parent).map_or(Vector::ZERO, |n| n.position);
                    self.set_position(ui, id, position);
                }
                if let Some(n) = ui.node_mut(id) {
                    n.flags |= 3;
                }
                true
            }
            0xef02 => {
                // The window's own destructor runs: it is back in its node.
                ui.lend(id, self, |ui| {
                    ui.reparent(id, None);
                    ui.delete_tree(id);
                });
                true
            }
            _ => false,
        }
    }
    /// `NeuroNetStoryStar::SetProperty`: a click (0x26) on the Mission or
    /// Log toggle, the close button and the forced log's choices. Nothing
    /// reaches `WinControl`'s.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        if let Property::FromChild {
            msg: 0x26, from, ..
        } = property
        {
            if Some(from) == self.mission_button {
                self.set_mission_mode(ui, true);
                return 1;
            }
            if Some(from) == self.log_button {
                self.set_mission_mode(ui, false);
                return 1;
            }
            if Some(from) == self.close_button {
                self.close_panels(ui, id);
                return 1;
            }
            // `LoadAutosave`: the client reloads the autosave, or opens the
            // load window (mode 3) when there is none.
            if Some(from) == self.load_autosave_button {
                self.close_panels(ui, id);
                ui.request(crate::client::ClientRequest::LoadAutosave);
                return 1;
            }
            if Some(from) == self.load_savegame_button {
                self.close_panels(ui, id);
                ui.request(crate::client::ClientRequest::OpenLoadSave(
                    super::load_save::MODE_STORY_STAR,
                ));
                return 1;
            }
            // `SetClientQuitRequested(true)`.
            if Some(from) == self.main_menu_button {
                self.close_panels(ui, id);
                ui.request(crate::client::ClientRequest::QuitRequested);
                return 1;
            }
            // Outside single player: the mode the intro starts in, then
            // `USER_EXIT_GAME`. The respawn also keeps the objectives
            // still to be shown. The new server's `ShutdownServerConnection`
            // is the server page's own.
            if let Some(i) = self
                .multiplayer_buttons
                .iter()
                .position(|b| *b == Some(from))
            {
                use crate::client::ClientRequest;
                use crate::frame::{
                    INTRO_MODE_CHARACTERS, INTRO_MODE_RESPAWN, INTRO_MODE_SERVER_SELECT,
                };
                self.close_panels(ui, id);
                if i == 0 {
                    ui.request(ClientRequest::KeepObjectives);
                }
                let modes = [
                    INTRO_MODE_RESPAWN,
                    INTRO_MODE_CHARACTERS,
                    INTRO_MODE_SERVER_SELECT,
                ];
                ui.request(ClientRequest::IntroMode(modes[i]));
                ui.post_command(crate::hud_events::USER_EXIT_GAME);
                return 1;
            }
        }
        0
    }
}

/// The history and the best path for the open window, each frame (the
/// reference's window reads its globals as it rebuilds its text); its
/// `Update` rebuilds the text when the history's size changes. The rest is
/// what it was made with.
pub fn refresh_input(ui: &mut Ui, input: &StoryStarInput) {
    if let Some(id) = ui.find_by_name(CLASS)
        && let Some(w) = ui.widget_mut::<NeuroNetStoryStar>(id)
    {
        if w.input.history != input.history {
            w.input.history.clone_from(&input.history);
        }
        w.input.has_best_path = input.has_best_path;
        w.input.best_path.clone_from(&input.best_path);
    }
}

/// `WINFACTORY<NeuroNetStoryStar>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NeuroNetStoryStar::new()));
}

/// `WinFactoryCreate("NeuroNetStoryStar", "NeuroNetStoryStar", parent, 0)`
/// with what the window reads of the client at its `Create` (`input`):
/// the bar makes it under the panel's button.
pub fn make(ui: &mut Ui, parent: NodeId, input: StoryStarInput) -> Option<NodeId> {
    let window = NeuroNetStoryStar {
        input,
        ..NeuroNetStoryStar::new()
    };
    let id = ui.create(
        Box::new(window),
        Some(CLASS_NAME),
        Some(parent),
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    Some(id)
}

/// The owner's input for the window `id`, applied at its next update.
pub fn set_input(ui: &mut Ui, id: NodeId, input: StoryStarInput) {
    if let Some(w) = ui.widget_mut::<NeuroNetStoryStar>(id) {
        w.input = input;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mission_log_block_gives_its_records_in_order() {
        // Run r1's `SendCommonSetMissionLog`: type 1, three entries with
        // no values.
        let data = [
            1, 0, 0, 0, 3, 0, 0, 0, 0x35, 0x75, 0, 0, 0, 0, 0x30, 0x75, 0, 0, 0, 0, 0x11, 6, 0, 0,
            0, 0,
        ];
        let history = load_history(&data);
        let ids: Vec<u32> = history.iter().map(|h| h.mad_lib_id).collect();
        assert_eq!(ids, [0x7535, 0x7530, 0x611]);
        assert!(load_history(&data[..4]).is_empty());
        assert_eq!(load_history(&data[..14]).len(), 1);
    }

    #[test]
    fn the_window_opens_on_the_mission_page() {
        let w = NeuroNetStoryStar::new();
        assert!(w.mission_mode);
        assert_eq!(w.pending_scroll_y, -1);
    }
}
