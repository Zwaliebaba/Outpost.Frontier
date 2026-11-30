//! The NeuroNet's navigation map (`nn_navmap*.cpp`, the factory class
//! "NeuroNetNavMap"): the panel the bar's map button (`USER_NAV_MAP`,
//! panel 0x63) opens, with the map of the player's system, its filters,
//! the waypoint and mission panels and the known-base list.
//!
//! The port so far is the window tree: the construction and `Create` (every
//! control, with the reference's float arithmetic), slot 23's first show
//! (0xEF01: `InitialShow`'s system view and name, the filter row) and close
//! (0xEF02), the panels `Create` fills (`RefreshObjectives` over the best
//! path, `HideObjectTools`, `RefreshMissionInfo` without a route,
//! `SetFilterMode`), and `Update`'s window part (the ship button and the
//! side panels' slide, `SyncSidePanels` / `SlideSidePanels`), over what the
//! window's owner gives it ([`NavMapInput`]).
//!
//! Left for later (D1170): the map itself (its meshes, items, jump links,
//! trade lanes, zones, terrain and labels, `LoadMapResources`,
//! `BuildSystemItems` and `PlaceItems`, the universe view), the draw, the
//! mouse, the hover tips, the zoom and the transitions, the player's
//! waypoints and the best path's rows (the port's input has neither yet),
//! the briefing's controls, the slide's sound and the multiplayer group
//! positions.

use neuron_client::text::rdl::{RdlNode, RenderDisplayList, append_text_maybe_markup};
use neuron_client::ui::children::{
    ButtonInit, StaticInit, TextInit, WireButtonInit, create_button_control, create_rich_text_win,
    create_static_control, create_text_control, create_ui_scroll, create_wire_button_control,
    create_wire_static_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget};
use neuron_core::math::Vector;

use super::arrival_text::{char_upper, ids_text};
use crate::hud::button_mover::ButtonMover;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NeuroNetNavMap";
const CLASS_NAME: &str = "NeuroNetNavMap";
/// The bar's panel id (`NN_MainButton::OnEvent`'s 0x63).
pub const PANEL_ID: i32 = 0x63;

const DIR: &str = "Interface\\NeuroNet\\NavMap\\NewNavMap\\";
const SELECT_SOUND: &[u8] = b"ui_select_item";
const FILTER_SOUND: &[u8] = b"ui_filter_select";

/// The two bases `Create` adds the right panel's offsets to.
const PANEL_BASE_A: f32 = -0.434;
const PANEL_BASE_B: f32 = 0.421;
/// The info text's style.
const INFO_STYLE: u16 = 0x9ca4;
/// The filter title per mode.
const FILTER_TITLE_IDS: [u32; 8] = [0x53a, 0x53b, 0x53c, 0x53d, 0x550, 0x551, 0x1, 0x3c8];
/// The name ids of the hidden systems' name (`SetProperty(0x1e, 0x62a)`).
const IDS_HIDDEN_SYSTEM: u32 = 0x62a;
/// The slide's seconds.
const SLIDE_SECONDS: f32 = 0.4;

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// `a + b` evaluated in double and stored as a float.
fn fadd(a: f32, b: f32) -> f32 {
    (f64::from(a) + f64::from(b)) as f32
}

fn mesh(name: &str) -> Vec<u8> {
    format!("{DIR}{name}").into_bytes()
}

/// What the window reads of the client; given by its owner when it makes
/// it.
#[derive(Clone, Debug, Default)]
pub struct NavMapInput {
    /// `IsMissionBriefingNavMapUp()`. The briefing's controls are D1170's.
    pub briefing: bool,
    /// `GetPlayerStarSystemIdbaseline()`.
    pub player_system: u32,
    /// The player's system's `strid_name` (`ISystem` slot 3), 0 for none.
    pub player_system_name_ids: i32,
    /// Whether the player's system is one of the four the map never names
    /// ("Ep02", "Ep03", "Ep03b", "Ep02c": `SkipSystemIds`).
    pub player_system_hidden: bool,
    /// `GetPlayerWaypointCountbaseline()`. The rows of the player's
    /// waypoints are D1170's.
    pub waypoint_count: i32,
    /// `BestPathGetWaypointCount()`. The best path's rows are D1170's.
    pub best_path_count: i32,
}

/// The state the reference keeps in file statics (`G_NavMapFilterMode`,
/// `G_NavMapZoneFilter`, `G_bNavMapShowLabels`): they outlive a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavMapStatics {
    pub filter_mode: i32,
    pub zone_filter: i32,
    pub show_labels: bool,
}

impl Default for NavMapStatics {
    fn default() -> Self {
        Self {
            filter_mode: 0,
            zone_filter: 0,
            show_labels: true,
        }
    }
}

/// The window's controls (`+0x3a8..` in the reference).
#[derive(Clone, Debug, Default)]
pub struct Controls {
    pub right_window: Option<NodeId>,
    pub left_window: Option<NodeId>,
    pub universe_button: Option<NodeId>,
    pub label_button: Option<NodeId>,
    pub close_button: Option<NodeId>,
    pub ship_button: Option<NodeId>,
    pub system_name: Option<NodeId>,
    pub debug_text: Option<NodeId>,
    pub no_best_path_text: Option<NodeId>,
    pub legend_filter: Option<NodeId>,
    pub base_list_filter: Option<NodeId>,
    pub physical_filter: Option<NodeId>,
    pub political_filter: Option<NodeId>,
    pub patrol_filter: Option<NodeId>,
    pub mineable_filter: Option<NodeId>,
    pub mission_filter: Option<NodeId>,
    pub all_filter: Option<NodeId>,
    pub hostile_filter: Option<NodeId>,
    pub friendly_filter: Option<NodeId>,
    pub in_zoom: Option<NodeId>,
    pub out_zoom: Option<NodeId>,
    pub set_waypoint: Option<NodeId>,
    pub best_path: Option<NodeId>,
    pub jump_gate: Option<NodeId>,
    pub select_object: Option<NodeId>,
    pub info: Option<NodeId>,
    pub clear_waypoint: Option<NodeId>,
    pub info_text: Option<NodeId>,
    pub info_card: Option<NodeId>,
    pub info_title: Option<NodeId>,
    pub clear_all_button: Option<NodeId>,
    pub clear_all_text: Option<NodeId>,
    pub abort_button: Option<NodeId>,
    pub abort_text: Option<NodeId>,
    pub abort_yes_button: Option<NodeId>,
    pub abort_yes_text: Option<NodeId>,
    pub abort_no_button: Option<NodeId>,
    pub abort_no_text: Option<NodeId>,
    pub option_bridge: Option<NodeId>,
    pub objectives: [Option<NodeId>; 3],
    pub objective_scroll: Option<NodeId>,
    pub objective_texts: [Option<NodeId>; 3],
    pub faction_labels: [Option<NodeId>; 4],
    pub filter_title: Option<NodeId>,
    pub grid_letters: [Option<NodeId>; 8],
    pub grid_numbers: [Option<NodeId>; 8],
    pub legend_labels: [Option<NodeId>; 5],
    pub close_infocard_button: Option<NodeId>,
    pub close_infocard_text: Option<NodeId>,
    pub base_texts: [Option<NodeId>; 15],
    pub base_system_texts: [Option<NodeId>; 15],
    pub base_list_scroll: Option<NodeId>,
    pub base_title: Option<NodeId>,
    pub system_title: Option<NodeId>,
}

fn prop(ui: &mut Ui, id: Option<NodeId>, property: Property<'_>) {
    if let Some(id) = id {
        ui.property(id, property);
    }
}

fn hide(ui: &mut Ui, id: Option<NodeId>, hidden: bool) {
    prop(ui, id, Property::Hidden(hidden));
}

/// `Flags &= 0xfc`.
fn clear_shown(ui: &mut Ui, id: Option<NodeId>) {
    if let Some(n) = id.and_then(|i| ui.node_mut(i)) {
        n.flags &= 0xfc;
    }
}

/// `Flags & kWin3DVisible`.
fn shown(ui: &Ui, id: Option<NodeId>) -> bool {
    id.and_then(|i| ui.node(i))
        .is_some_and(|n| n.flags & VISIBLE != 0)
}

#[allow(clippy::too_many_arguments)]
fn button(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    mesh_path: &[u8],
    sound: &'static [u8],
    position: Vector,
    half: Vector,
    tooltip: i32,
) -> Option<NodeId> {
    create_button_control(
        ui,
        id,
        name,
        Some(mesh_path),
        &ButtonInit {
            sound: Some(sound),
            position,
            half_extents: half,
            tooltip,
            ..ButtonInit::default()
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn text(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    style: &[u8],
    position: Vector,
    width: f32,
    height: f32,
    ids: u32,
    justification: i32,
) -> Option<NodeId> {
    create_text_control(
        ui,
        id,
        name,
        &TextInit {
            style: Some(style),
            position,
            width,
            height,
            ids,
            justification,
            corner_anchor: true,
            ..TextInit::default()
        },
    )
}

fn wire_button(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    position: Vector,
    half: Vector,
    tooltip: i32,
) -> Option<NodeId> {
    create_wire_button_control(
        ui,
        id,
        name,
        &WireButtonInit {
            sound: Some(SELECT_SOUND),
            position,
            half_extents: half,
            tooltip,
            ..WireButtonInit::default()
        },
    )
}

fn static_control(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    mesh_path: &[u8],
    offset: Vector,
) -> Option<NodeId> {
    create_static_control(
        ui,
        id,
        name,
        Some(mesh_path),
        &StaticInit {
            offset,
            no_wire_render: true,
            no_clear_render: true,
            ..StaticInit::default()
        },
    )
}

/// The objective line idiom: the label's string goes multi-line.
fn make_multi_line(ui: &mut Ui, id: Option<NodeId>) {
    if let Some(t) = id.and_then(|i| ui.widget_mut::<TextControlWidget>(i)) {
        t.text.text.set_multi_line(true);
    }
}

impl Controls {
    /// `Create`'s controls, in its order (the briefing's are D1170's).
    #[allow(clippy::too_many_lines)]
    fn create(ui: &mut Ui, id: NodeId) -> Self {
        let mut c = Controls::default();
        let zero = Vector::ZERO;
        c.right_window = static_control(
            ui,
            id,
            b"NavMapRightWindow",
            &mesh("NAV_navmap_right.cmp"),
            v(0.19, -0.23, -0.22),
        );
        c.left_window = static_control(
            ui,
            id,
            b"NavMapLeftWindow",
            &mesh("NAV_navmap_left.cmp"),
            v(1.045, -0.23, -0.22),
        );
        let small = v(0.018, 0.018, 0.0);
        c.universe_button = button(
            ui,
            id,
            b"NavMapUniverseButton",
            &mesh("NAV_universebutton.3db"),
            SELECT_SOUND,
            v(-0.26, 0.295, 0.0),
            small,
            0x219c,
        );
        c.label_button = button(
            ui,
            id,
            b"NavMapLabelButton",
            &mesh("NAV_labels.3db"),
            SELECT_SOUND,
            v(-0.214, 0.295, 0.0),
            small,
            0x416,
        );
        c.close_button = button(
            ui,
            id,
            b"NavMapCloseButton",
            b"Interface\\NeuroNet\\Inventory\\x.3db",
            SELECT_SOUND,
            v(0.258, 0.295, 0.0),
            small,
            0x409,
        );
        c.ship_button = button(
            ui,
            id,
            b"NavMapShipButton",
            b"Interface\\neuronet\\inventory\\gotoship.3db",
            SELECT_SOUND,
            v(0.212, 0.295, 0.0),
            small,
            0x4de,
        );
        c.system_name = text(
            ui,
            id,
            b"NavMapSystemName",
            b"SubHeader",
            v(-0.274, -0.252, 0.0),
            0.549,
            0.06,
            0,
            1,
        );
        let amber = palette::AMBER.to_le_bytes();
        c.debug_text = text(
            ui,
            id,
            b"NavMapDebugText",
            b"Normal",
            v(-0.314, -0.222, 0.0),
            0.64,
            0.06,
            0x4d2,
            1,
        );
        prop(ui, c.debug_text, Property::Colour(amber, true));
        c.no_best_path_text = text(
            ui,
            id,
            b"NavMapNoBestPathText",
            b"Normal",
            v(-0.314, -0.222, 0.0),
            0.64,
            0.06,
            0x573,
            1,
        );
        prop(ui, c.no_best_path_text, Property::Colour(amber, true));
        // The filter toggles along the top edge.
        let filter = |ui: &mut Ui, name: &[u8], file: &str, x: f32, y: f32, tooltip: i32| {
            button(
                ui,
                id,
                name,
                &mesh(file),
                FILTER_SOUND,
                v(x, y, 0.0),
                small,
                tooltip,
            )
        };
        c.legend_filter = filter(
            ui,
            b"NavMapLegendFilter",
            "NAV_legendtoggle.3db",
            0.092,
            0.295,
            0x54e,
        );
        c.base_list_filter = filter(
            ui,
            b"NavMapBaseListFilter",
            "NAV_knownbases.3db",
            0.138,
            0.295,
            0x3c7,
        );
        c.physical_filter = filter(
            ui,
            b"NavMapPhysicalFilter",
            "NAV_filter_physical.3db",
            -0.092,
            0.295,
            0x4d3,
        );
        prop(ui, c.physical_filter, Property::Other(0xc, 1, 0));
        c.political_filter = filter(
            ui,
            b"NavMapPoliticalFilter",
            "NAV_filter_political.3db",
            -0.046,
            0.295,
            0x4d4,
        );
        c.patrol_filter = filter(
            ui,
            b"NavMapPatrolFilter",
            "NAV_patrol.3db",
            0.0,
            0.295,
            0x521,
        );
        c.mineable_filter = filter(
            ui,
            b"NavMapmineableFilter",
            "NAV_minablezonefilter.3db",
            0.046,
            0.295,
            0x54f,
        );
        c.mission_filter = filter(
            ui,
            b"NavMapMissionFilter",
            "NAV_filter_missions.3db",
            -0.018,
            0.295,
            0x522,
        );
        c.all_filter = filter(
            ui,
            b"NavMapAllFilter",
            "NAV_allzonefilter.3db",
            0.161,
            0.246,
            0x559,
        );
        hide(ui, c.all_filter, true);
        c.hostile_filter = filter(
            ui,
            b"NavMapHostileFilter",
            "NAV_hostilezonefilter.3db",
            0.207,
            0.246,
            0x55a,
        );
        hide(ui, c.hostile_filter, true);
        c.friendly_filter = filter(
            ui,
            b"NavMapFriendlyFilter",
            "NAV_friendlyzonefilter.3db",
            0.253,
            0.246,
            0x55b,
        );
        hide(ui, c.friendly_filter, true);
        // The object tools (each mesh's rotation scaled by 1.7 on its
        // engine instance: D1170).
        let tool_half = v(0.02, 0.02, 0.0);
        let zoom_position = v(0.25, 0.298, 0.0);
        let waypoint_position = v(-0.68, 0.228, 0.0);
        let tool = |ui: &mut Ui, name: &[u8], file: &str, position: Vector, tooltip: i32| {
            button(
                ui,
                id,
                name,
                &mesh(file),
                SELECT_SOUND,
                position,
                tool_half,
                tooltip,
            )
        };
        c.in_zoom = tool(ui, b"NavMapInZoom", "NAV_zoomin.cmp", zoom_position, 0x4d5);
        c.out_zoom = tool(
            ui,
            b"NavMapOutZoom",
            "NAV_zoomout.cmp",
            zoom_position,
            0x4d6,
        );
        c.set_waypoint = tool(
            ui,
            b"NavMapSetWaypointButton",
            "NAV_addwaypoint.cmp",
            waypoint_position,
            0x4d7,
        );
        c.best_path = tool(
            ui,
            b"NavMapBestPathButton",
            "NAV_shortestpath.cmp",
            waypoint_position,
            0x56e,
        );
        c.jump_gate = tool(
            ui,
            b"NavMapJumpGateButton",
            "NAV_jumptosystem.cmp",
            waypoint_position,
            0x571,
        );
        c.select_object = tool(
            ui,
            b"NavMapSelectObjectButton",
            "NAV_selectorhand.cmp",
            waypoint_position,
            0x572,
        );
        c.info = tool(ui, b"NavMapInfo", "NAV_info.cmp", zoom_position, 0x4d9);
        c.clear_waypoint = tool(
            ui,
            b"NavMapClearWaypointButton",
            "NAV_subtractwaypoint.cmp",
            waypoint_position,
            0x4d8,
        );
        // The info text and the info card, both losing +0x6c bit 1.
        c.info_text = create_rich_text_win(
            ui,
            id,
            b"NavMapInfoText",
            0.27,
            0.33,
            v(fadd(PANEL_BASE_A, 0.93), -0.06, 0.0),
            true,
        );
        if let Some(n) = c.info_text.and_then(|i| ui.node_mut(i)) {
            n.flags &= 0xfd;
        }
        c.info_card = create_rich_text_win(
            ui,
            id,
            b"NavMapInfoCard",
            0.43,
            0.41,
            v(0.4, -0.02, 0.0),
            true,
        );
        if let Some(n) = c.info_card.and_then(|i| ui.node_mut(i)) {
            n.flags &= 0xfd;
        }
        c.info_title = text(
            ui,
            id,
            b"NavMapInfoTitle",
            b"Normal",
            v(fadd(PANEL_BASE_A, 0.36), 0.256, 0.0),
            0.32,
            0.03,
            0,
            1,
        );
        // The waypoint and mission buttons under the info text.
        c.clear_all_button = wire_button(
            ui,
            id,
            b"NavMapClearAllWaypointsButton",
            v(fadd(PANEL_BASE_B, -0.516), -0.237, 0.0),
            v(0.146, 0.026, 0.0),
            0x327,
        );
        c.clear_all_text = text(
            ui,
            id,
            b"NavMapClearAllWaypointsText",
            b"ButtonText",
            v(fadd(PANEL_BASE_B, -0.659), -0.209, 0.0),
            0.288,
            0.03,
            0x219d,
            1,
        );
        c.abort_button = wire_button(
            ui,
            id,
            b"NavMapAbortMissionButton",
            v(fadd(PANEL_BASE_A, 0.53), -0.23, 0.0),
            v(0.133, 0.026, 0.0),
            0x328,
        );
        c.abort_text = text(
            ui,
            id,
            b"NavMapAbortMissionText",
            b"ButtonText",
            v(fadd(PANEL_BASE_A, 0.397), -0.206, 0.0),
            0.266,
            0.03,
            0x4da,
            1,
        );
        hide(ui, c.abort_button, true);
        hide(ui, c.abort_text, true);
        c.abort_yes_button = wire_button(
            ui,
            id,
            b"NavMapAbortYesButton",
            v(fadd(PANEL_BASE_A, 0.447), -0.23, 0.0),
            v(0.067, 0.026, 0.0),
            0x329,
        );
        c.abort_yes_text = text(
            ui,
            id,
            b"NavMapAbortYesText",
            b"ButtonText",
            v(fadd(PANEL_BASE_A, 0.381), -0.206, 0.0),
            0.132,
            0.03,
            0x4dc,
            1,
        );
        c.abort_no_button = wire_button(
            ui,
            id,
            b"NavMapAbortNoButton",
            v(fadd(PANEL_BASE_A, 0.617), -0.23, 0.0),
            v(0.067, 0.026, 0.0),
            0x32a,
        );
        c.abort_no_text = text(
            ui,
            id,
            b"NavMapAbortNoText",
            b"ButtonText",
            v(fadd(PANEL_BASE_A, 0.55), -0.206, 0.0),
            0.132,
            0.03,
            0x4dd,
            1,
        );
        for control in [
            c.abort_yes_button,
            c.abort_yes_text,
            c.abort_no_button,
            c.abort_no_text,
        ] {
            hide(ui, control, true);
        }
        c.option_bridge = static_control(
            ui,
            id,
            b"NavMapOptionBridge",
            &mesh("NAV_selector.3db"),
            zero,
        );
        hide(ui, c.option_bridge, true);
        // The three objective boxes, their scroll bar and texts.
        let objective_half = v(0.146, 0.068, 0.0);
        let x = fadd(PANEL_BASE_B, -0.547);
        for (index, (name, y)) in [
            (&b"NavMapMissionObjective1"[..], 0.181),
            (b"NavMapMissionObjective2", 0.046),
            (b"NavMapMissionObjective3", -0.089),
        ]
        .into_iter()
        .enumerate()
        {
            c.objectives[index] = create_wire_static_control(
                ui,
                id,
                name,
                &WireButtonInit {
                    position: v(x, y, 0.0),
                    half_extents: objective_half,
                    ..WireButtonInit::default()
                },
            );
        }
        c.objective_scroll = create_ui_scroll(
            ui,
            id,
            b"NavMapMissionObjectiveScroll",
            v(fadd(PANEL_BASE_B, 0.3261), -0.058, 0.0),
            0.019,
            0.285,
            0,
            5,
            3,
            false,
        );
        let x = fadd(PANEL_BASE_B, -0.686);
        for (index, (name, y)) in [
            (
                &b"NavMapMissionObjectiveText1"[..],
                f32::from_bits(0x3e80_8313),
            ),
            (b"NavMapMissionObjectiveText2", 0.116),
            (b"NavMapMissionObjectiveText3", f32::from_bits(0xbc9b_a5e4)),
        ]
        .into_iter()
        .enumerate()
        {
            let t = text(
                ui,
                id,
                name,
                b"NewsMission",
                v(x, y, 0.0),
                0.285,
                0.03,
                0,
                0,
            );
            prop(ui, t, Property::Other(0x22, 0, 5));
            make_multi_line(ui, t);
            c.objective_texts[index] = t;
        }
        // The four faction labels of the universe view, hidden.
        for (index, (name, x, y, ids)) in [
            (&b"NavMapHelionLabel"[..], -0.055, -0.09, 0x4e1),
            (b"NavMapVesperaLabel", -0.245, -0.123, 0x4e2),
            (b"NavMapOrsenaLabel", 0.005, 0.121, 0x4e3),
            (b"NavMapDornmarkLabel", 0.065, -0.15, 0x4e4),
        ]
        .into_iter()
        .enumerate()
        {
            let t = text(
                ui,
                id,
                name,
                b"SubHeader",
                v(x, y, 0.0),
                0.132,
                0.03,
                ids,
                0,
            );
            hide(ui, t, true);
            c.faction_labels[index] = t;
        }
        c.filter_title = text(
            ui,
            id,
            b"NavMapFilterTitle",
            b"Normal",
            v(-0.274, 0.266, 0.0),
            0.547,
            0.03,
            0,
            1,
        );
        // The grid letters A..H, x = i * 0.07 - 0.279.
        for index in 0..8u8 {
            let name = format!("NavMapGridLetter{}", char::from(b'A' + index));
            let x = (f64::from(index) * f64::from(0.07f32) - f64::from(0.279f32)) as f32;
            c.grid_letters[usize::from(index)] = text(
                ui,
                id,
                name.as_bytes(),
                b"Normal",
                v(x, -0.294, 0.0),
                0.08,
                0.03,
                u32::from(index) + 0x506,
                1,
            );
        }
        // The grid numbers 1..8, y = 0.252 - i * 0.07.
        for index in 0..8u8 {
            let name = format!("NavMapGridNumber{}", index + 1);
            let y = (f64::from(0.252f32) - f64::from(index) * f64::from(0.07f32)) as f32;
            c.grid_numbers[usize::from(index)] = text(
                ui,
                id,
                name.as_bytes(),
                b"Normal",
                v(-0.309, y, 0.0),
                0.032,
                0.03,
                u32::from(index) + 0x515,
                1,
            );
        }
        // The legend labels, hidden, in the idle colour.
        let idle = palette::IDLE.to_le_bytes();
        for (index, (name, y, ids)) in [
            (&b"NavMapHostileLabel"[..], 0.194, 0x553),
            (b"NavMapFriendlyLabel", 0.09, 0x555),
            (b"NavMapNeutralLabel", 0.14, 0x556),
            (b"NavMapPlayerShipLabel", -0.047, 0x557),
            (b"NavMapMissionWaypointsLabel", -0.198, 0x3af),
        ]
        .into_iter()
        .enumerate()
        {
            let t = text(
                ui,
                id,
                name,
                b"Normal",
                v(-0.159, y, 0.0),
                0.53,
                0.03,
                ids,
                0,
            );
            hide(ui, t, true);
            prop(ui, t, Property::Colour(idle, true));
            c.legend_labels[index] = t;
        }
        // The info card's close button and caption, hidden.
        c.close_infocard_button = wire_button(
            ui,
            id,
            b"NavMapCloseInfocardButton",
            v(0.0, -0.254, 0.0),
            v(0.133, 0.026, 0.0),
            0x32b,
        );
        c.close_infocard_text = text(
            ui,
            id,
            b"NavMapCloseInfocardText",
            b"ButtonText",
            v(-0.133, -0.229, 0.0),
            0.266,
            0.03,
            0x3a1,
            1,
        );
        clear_shown(ui, c.close_infocard_button);
        clear_shown(ui, c.close_infocard_text);
        // The fifteen known-base rows, y = 0.171 - i * 0.03.
        for index in 0..15usize {
            let y = (f64::from(0.171f32) - index as f64 * f64::from(0.03f32)) as f32;
            c.base_texts[index] = text(
                ui,
                id,
                format!("NavMapBaseText{index}").as_bytes(),
                b"ItemName",
                v(-0.259, y, 0.0),
                0.39,
                0.03,
                0,
                0,
            );
            c.base_system_texts[index] = text(
                ui,
                id,
                format!("NavMapBaseSystemText{index}").as_bytes(),
                b"ItemName",
                v(0.019, y, 0.0),
                0.21,
                0.03,
                0,
                0,
            );
        }
        c.base_list_scroll = create_ui_scroll(
            ui,
            id,
            b"NavMapBaseListScroll",
            v(0.829, -0.058, 0.0),
            0.019,
            0.406,
            0,
            5,
            3,
            false,
        );
        c.base_title = text(
            ui,
            id,
            b"NavMapBaseTitleText",
            b"SubHeader",
            v(-0.261, 0.219, 0.0),
            0.279,
            0.03,
            0x3cc,
            0,
        );
        c.system_title = text(
            ui,
            id,
            b"NavMapSystemTitleText",
            b"SubHeader",
            v(0.016, 0.219, 0.0),
            0.219,
            0.03,
            0x3cd,
            0,
        );
        c
    }

    /// The filter row `InitialShow` hides and 0xEF01 shows again.
    fn filter_row(&self) -> [Option<NodeId>; 9] {
        [
            self.universe_button,
            self.label_button,
            self.physical_filter,
            self.political_filter,
            self.patrol_filter,
            self.filter_title,
            self.legend_filter,
            self.base_list_filter,
            self.mineable_filter,
        ]
    }

    fn zone_filters(&self) -> [Option<NodeId>; 3] {
        [self.all_filter, self.hostile_filter, self.friendly_filter]
    }
}

/// The window (`NeuroNetNavMap`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NeuroNetNavMap {
    pub control: WinControl,
    pub input: NavMapInput,
    pub statics: NavMapStatics,
    pub c: Controls,
    /// `ViewMode`: 0 the universe, 1 a system, 2 zoomed in.
    pub view_mode: i32,
    /// `bInitialShowDone`.
    pub initial_show_done: bool,
    /// `CurrentSystem`'s id (0 for none).
    pub current_system: u32,
    /// `bSystemViewPending`, `bDrawnOnce`.
    pub system_view_pending: bool,
    pub drawn_once: bool,
    /// `Field_0x818`.
    pub field_0x818: bool,
    /// `bTransition`.
    pub transition: bool,
    /// `bBestPathObjectives`.
    pub best_path_objectives: bool,
    /// `ObjectiveFirstRow`.
    pub objective_first_row: i32,
    /// `bSidePanelsOpen`.
    pub side_panels_open: bool,
    /// `bObjectToolsShown`.
    pub object_tools_shown: bool,
    /// The `ButtonMover` base.
    pub mover: ButtonMover,
}

impl NeuroNetNavMap {
    fn new(input: NavMapInput, statics: NavMapStatics) -> Self {
        Self {
            input,
            statics,
            view_mode: 1,
            best_path_objectives: true,
            ..Self::default()
        }
    }

    /// `RefreshObjectives`. The player's waypoints' rows and the best
    /// path's (`FBestPathWaypoint` records) are D1170's: the input gives
    /// only their counts, and with records the rows are left as they are.
    fn refresh_objectives(&mut self, ui: &mut Ui) {
        let c = self.c.clone();
        let listed = if self.best_path_objectives {
            self.input.best_path_count
        } else {
            self.input.waypoint_count
        };
        if listed == 0 {
            for row in 0..3 {
                hide(ui, c.objective_texts[row], true);
                hide(ui, c.objectives[row], true);
            }
        }
        let first_scroll = (listed - 3).max(0);
        prop(ui, c.objective_scroll, Property::ScrollRange(0, listed - 1));
        prop(
            ui,
            c.objective_scroll,
            Property::Inactive(first_scroll == 0),
        );
        if self.objective_first_row >= listed {
            self.objective_first_row = 0;
        }
    }

    /// `HideObjectTools`.
    fn hide_object_tools(&mut self, ui: &mut Ui) {
        let c = &self.c;
        for control in [
            c.in_zoom,
            c.out_zoom,
            c.info,
            c.set_waypoint,
            c.best_path,
            c.jump_gate,
            c.select_object,
            c.clear_waypoint,
            c.option_bridge,
        ] {
            hide(ui, control, true);
        }
        self.object_tools_shown = false;
    }

    /// `RefreshMissionInfo` without a route (`G_BestPaths` empty): no abort
    /// button, a blank title and text. (A route's title and text are
    /// D1170's.)
    fn refresh_mission_info(&mut self, ui: &mut Ui) {
        let c = self.c.clone();
        hide(ui, c.abort_button, true);
        hide(ui, c.abort_text, true);
        let blank: Vec<u16> = " ".encode_utf16().collect();
        prop(ui, c.info_title, Property::SetText(Some(&blank)));
        if let Some(n) = c.info_text.and_then(|i| ui.node_mut(i)) {
            n.flags &= 0xfd;
        }
        let mut content = RenderDisplayList::new();
        content.push(RdlNode::Style(INFO_STYLE));
        append_text_maybe_markup(&mut content, &blank, false);
        if let Some(info) = c.info_text {
            ui.with_widget(info, (), |w, ui| {
                if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                    r.clear_content();
                    r.append_content(&content);
                    r.base.set_scroll_origin(ui, 0, 0);
                }
            });
        }
    }

    /// `SetFilterMode(mode)`.
    fn set_filter_mode(&mut self, ui: &mut Ui, mode: i32) {
        let c = self.c.clone();
        let base_list = usize::from(mode == 7);
        for control in c
            .base_texts
            .iter()
            .chain(&c.base_system_texts)
            .chain(&[c.base_title, c.system_title])
        {
            prop(ui, *control, Property::Other(0x24, base_list, 0));
        }
        let old = self.statics.filter_mode;
        if old == 6 || old == 7 {
            for control in [c.info_card, c.close_infocard_button, c.close_infocard_text] {
                clear_shown(ui, control);
            }
            if self.view_mode == 0 {
                for label in c.faction_labels {
                    hide(ui, label, false);
                }
            } else {
                for control in [
                    c.physical_filter,
                    c.political_filter,
                    c.patrol_filter,
                    c.legend_filter,
                    c.base_list_filter,
                    c.mineable_filter,
                    c.label_button,
                ] {
                    if let Some(n) = control.and_then(|i| ui.node_mut(i)) {
                        n.flags |= 3;
                    }
                }
                // The mission filter only with mission zones (none yet: D1170).
            }
        }
        self.statics.filter_mode = mode;
        let pressed = |m: i32| usize::from(mode == m);
        prop(ui, c.physical_filter, Property::Other(0xc, pressed(0), 0));
        prop(ui, c.political_filter, Property::Other(0xc, pressed(1), 0));
        prop(ui, c.patrol_filter, Property::Other(0xc, pressed(2), 0));
        prop(ui, c.mission_filter, Property::Other(0xc, pressed(3), 0));
        prop(ui, c.legend_filter, Property::Other(0xc, pressed(4), 0));
        prop(ui, c.base_list_filter, Property::Other(0xc, pressed(7), 0));
        prop(ui, c.mineable_filter, Property::Other(0xc, pressed(5), 0));
        let zones_hidden = !(mode == 1 || mode == 2);
        for control in c.zone_filters() {
            hide(ui, control, zones_hidden);
        }
        if mode == 6 {
            for control in [
                c.physical_filter,
                c.political_filter,
                c.patrol_filter,
                c.mission_filter,
                c.legend_filter,
                c.base_list_filter,
                c.mineable_filter,
                c.label_button,
            ] {
                clear_shown(ui, control);
            }
        }
        let title = usize::try_from(mode)
            .ok()
            .and_then(|m| FILTER_TITLE_IDS.get(m))
            .copied()
            .unwrap_or(0);
        prop(ui, c.filter_title, Property::Other(0x1e, title as usize, 0));
    }

    /// `InitialShow`: the system view of the player's system and its name
    /// (the requested system and the universe view are D1170's), the
    /// filter row hidden, then the update. The map's resources and the
    /// corners are the map's (D1170).
    fn initial_show(&mut self, ui: &mut Ui, id: NodeId) {
        if self.initial_show_done {
            return;
        }
        self.initial_show_done = true;
        let c = self.c.clone();
        if self.view_mode != 0 {
            self.current_system = self.input.player_system;
            self.drawn_once = false;
            self.system_view_pending = true;
            if self.current_system == 0 || self.input.player_system_hidden {
                prop(
                    ui,
                    c.system_name,
                    Property::Other(0x1e, IDS_HIDDEN_SYSTEM as usize, 0),
                );
            } else {
                let catalogs = ui.catalogs.clone();
                let name = ids_text(
                    catalogs.as_deref(),
                    self.input.player_system_name_ids.cast_unsigned(),
                    0x1000,
                );
                let upper = char_upper(&name);
                prop(ui, c.system_name, Property::SetText(Some(&upper)));
            }
        }
        for control in c.filter_row() {
            hide(ui, control, true);
        }
        hide(ui, c.mission_filter, true);
        for control in c.zone_filters() {
            hide(ui, control, true);
        }
        self.update(ui, id);
    }

    /// `SyncSidePanels`: the side panels slide open when any waypoint,
    /// abort or objective control or the info text shows, and closed when
    /// none does.
    fn sync_side_panels(&mut self, ui: &mut Ui) {
        if self.mover.is_active() {
            return;
        }
        let c = &self.c;
        let any = [
            c.clear_all_button,
            c.clear_all_text,
            c.abort_button,
            c.abort_text,
            c.abort_yes_button,
            c.abort_yes_text,
            c.abort_no_button,
            c.abort_no_text,
        ]
        .into_iter()
        .chain(c.objectives)
        .chain(c.objective_texts)
        .chain([c.info_text])
        .any(|control| shown(ui, control));
        if any != self.side_panels_open {
            self.slide_side_panels(any);
        }
    }

    /// `SlideSidePanels(open)` (its sound is D1170's): the two side windows
    /// and every panel control between its off-screen place and its own.
    fn slide_side_panels(&mut self, open: bool) {
        if open == self.side_panels_open {
            return;
        }
        self.mover.start(SLIDE_SECONDS);
        self.side_panels_open = open;
        let c = self.c.clone();
        let (left_out, left_in) = (v(1.045, -0.23, -0.22), v(0.657, -0.23, -0.22));
        let (right_in, right_out) = (v(0.19, -0.23, -0.22), v(0.585, -0.23, -0.22));
        if open {
            self.mover.add_button(c.left_window, left_out, left_in);
            self.mover.add_button(c.right_window, right_in, right_out);
        } else {
            self.mover.add_button(c.left_window, left_in, left_out);
            self.mover.add_button(c.right_window, right_out, right_in);
        }
        let panel = |base: f32, offset: f64| (f64::from(base) + offset) as f32;
        let b = |x: f32| -f64::from(x);
        let p = |x: f32| f64::from(x);
        let slides: [(Option<NodeId>, f32, f32, f32); 17] = [
            (
                c.clear_all_button,
                panel(PANEL_BASE_B, b(0.516)),
                -0.516,
                -0.237,
            ),
            (
                c.clear_all_text,
                panel(PANEL_BASE_B, b(0.659)),
                -0.659,
                -0.209,
            ),
            (c.info_text, panel(PANEL_BASE_A, p(0.93)), 0.897, -0.06),
            (
                c.info_title,
                panel(PANEL_BASE_A, p(0.36)),
                f32::from_bits(0x3ea7_6c8c),
                0.256,
            ),
            (
                c.abort_button,
                panel(PANEL_BASE_A, p(0.53)),
                f32::from_bits(0x3efe_76c8),
                -0.23,
            ),
            (
                c.abort_text,
                panel(PANEL_BASE_A, p(0.397)),
                f32::from_bits(0x3eba_5e36),
                -0.206,
            ),
            (
                c.abort_yes_button,
                panel(PANEL_BASE_A, p(0.447)),
                0.414,
                -0.23,
            ),
            (
                c.abort_yes_text,
                panel(PANEL_BASE_A, p(0.381)),
                f32::from_bits(0x3eb2_2d0f),
                -0.206,
            ),
            (
                c.abort_no_button,
                panel(PANEL_BASE_A, p(0.617)),
                0.584,
                -0.23,
            ),
            (c.abort_no_text, panel(PANEL_BASE_A, p(0.55)), 0.517, -0.206),
            (
                c.objectives[0],
                panel(PANEL_BASE_B, b(0.547)),
                -0.517,
                0.181,
            ),
            (
                c.objectives[1],
                panel(PANEL_BASE_B, b(0.547)),
                -0.517,
                0.046,
            ),
            (
                c.objectives[2],
                panel(PANEL_BASE_B, b(0.547)),
                -0.517,
                -0.089,
            ),
            (
                c.objective_scroll,
                panel(PANEL_BASE_B, p(0.3261)),
                0.3261,
                -0.058,
            ),
            (
                c.objective_texts[0],
                panel(PANEL_BASE_B, b(0.686)),
                -0.656,
                f32::from_bits(0x3e80_8313),
            ),
            (
                c.objective_texts[1],
                panel(PANEL_BASE_B, b(0.686)),
                -0.656,
                0.116,
            ),
            (
                c.objective_texts[2],
                panel(PANEL_BASE_B, b(0.686)),
                -0.656,
                f32::from_bits(0xbc9b_a5e4),
            ),
        ];
        for (control, off_x, on_x, y) in slides {
            let off = v(off_x, y, 0.0);
            let on = v(on_x, y, 0.0);
            if open {
                self.mover.add_button(control, off, on);
            } else {
                self.mover.add_button(control, on, off);
            }
        }
    }
}

impl Widget for NeuroNetNavMap {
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
    /// `NeuroNetNavMap::HitTest`: `WinControl`'s (the side panels' boxes
    /// are D1170's).
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.control, ray)
    }
    /// `NeuroNetNavMap::SetPosition`: `WinControl`'s (the map's own
    /// position field is the map's, D1170).
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    /// `NeuroNetNavMap::Create`.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let _ = base::set_mesh(
            ui,
            id,
            &mut self.control,
            &mesh("navmap_background.cmp"),
            b"",
        );
        let mut made = Controls::default();
        ui.lend(id, self, |ui| made = Controls::create(ui, id));
        // The map's own pick box, set after the side panels.
        self.control.half_extents = v(0.35, 0.33, 0.0);
        self.c = made;
        let c = self.c.clone();
        // "Clear all waypoints" hides without waypoints or in best-path mode.
        let hide_clear_all = self.input.waypoint_count == 0 || self.best_path_objectives;
        hide(ui, c.clear_all_button, hide_clear_all);
        hide(ui, c.clear_all_text, hide_clear_all);
        self.refresh_objectives(ui);
        // BuildJumpLinks: the universe view's only.
        self.hide_object_tools(ui);
        self.refresh_mission_info(ui);
        self.refresh_objectives(ui);
        // A best path forces the mission filter; the info-card modes do not
        // survive a reopen.
        if self.input.best_path_count > 0 {
            self.statics.filter_mode = 3;
        } else if matches!(self.statics.filter_mode, 6 | 7) {
            self.statics.filter_mode = 0;
        }
        prop(
            ui,
            c.label_button,
            Property::Other(0xc, usize::from(self.statics.show_labels), 0),
        );
        let mode = self.statics.filter_mode;
        self.set_filter_mode(ui, mode);
        let zone = self.statics.zone_filter;
        prop(
            ui,
            c.all_filter,
            Property::Other(0xc, usize::from(zone == 0), 0),
        );
        prop(
            ui,
            c.hostile_filter,
            Property::Other(0xc, usize::from(zone == 1), 0),
        );
        prop(
            ui,
            c.friendly_filter,
            Property::Other(0xc, usize::from(zone == 2), 0),
        );
        // Hidden until shown (0xEF01); the frame offset, the position again.
        if let Some(n) = ui.node_mut(id) {
            n.flags &= 0xfc;
        }
        base::set_offset(ui, id, self, v(0.624, -0.23, -0.22));
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        self.set_position(ui, id, position);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    /// `NeuroNetNavMap::Update`'s window part: `Win3D`'s update, the slide,
    /// the side panels and the ship button (shown unless the player's own
    /// system is open or a transition runs). The cursor's tools, the map's
    /// items and transitions and the hover tips are D1170's.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        let _ = self.mover.update(ui, ui.frame_time);
        self.sync_side_panels(ui);
        let mut ship = !(self.current_system == self.input.player_system && self.view_mode != 0);
        if self.transition {
            ship = false;
        }
        if ship != shown(ui, self.c.ship_button) {
            hide(ui, self.c.ship_button, !ship);
        }
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        ui.draw_children(id, host);
        self.drawn_once = true;
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    /// `NeuroNetNavMap::Slot23`: 0xEF01 follows the parent, makes the first
    /// show and the filter row of the system view; 0xEF02 unlinks and
    /// deletes the window with its subtree.
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        match msg {
            0xef01 => {
                if let Some(parent) = ui.parent(id) {
                    let position = ui.node(parent).map_or(Vector::ZERO, |n| n.position);
                    self.set_position(ui, id, position);
                }
                self.initial_show(ui, id);
                if let Some(n) = ui.node_mut(id) {
                    n.flags |= 3;
                }
                self.field_0x818 = false;
                let c = self.c.clone();
                if self.view_mode != 0 {
                    for control in c.filter_row() {
                        hide(ui, control, false);
                    }
                    // The mission filter shows only with mission zones (the
                    // best path's 'Z' tokens; none yet, D1170).
                    hide(ui, c.mission_filter, true);
                    if self.statics.filter_mode == 3 {
                        self.set_filter_mode(ui, 0);
                    }
                    let mode = self.statics.filter_mode;
                    let zones_hidden = !(mode == 1 || mode == 2);
                    for control in c.zone_filters() {
                        hide(ui, control, zones_hidden);
                    }
                    for label in c.faction_labels {
                        hide(ui, label, true);
                    }
                }
                hide(ui, c.debug_text, !self.field_0x818);
                hide(ui, c.no_best_path_text, true);
                false
            }
            0xef02 => {
                ui.lend(id, self, |ui| {
                    if let Some(n) = ui.node_mut(id) {
                        n.flags &= 0xfc;
                    }
                    ui.reparent(id, None);
                    ui.delete_tree(id);
                });
                true
            }
            _ => base::broadcast(ui, id, self, msg),
        }
    }
}

/// `WINFACTORY<NeuroNetNavMap>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || {
        Box::new(NeuroNetNavMap::new(
            NavMapInput::default(),
            NavMapStatics::default(),
        ))
    });
}

/// `WinFactoryCreate("NeuroNetNavMap", "NeuroNetNavMap", parent, 0)` with
/// what the window reads of the client (`input`) and the file statics it
/// starts from (`statics`): the bar makes it under the panel's button.
pub fn make(
    ui: &mut Ui,
    parent: NodeId,
    input: NavMapInput,
    statics: NavMapStatics,
) -> Option<NodeId> {
    let window = NeuroNetNavMap::new(input, statics);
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

/// The four systems the map never names (`SkipSystemIds`).
pub const HIDDEN_SYSTEMS: [&[u8]; 4] = [b"Ep02", b"Ep03", b"Ep03b", b"Ep02c"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_steps_round_as_the_reference_stores_them() {
        // x = i * 0.07f - 0.279f in double, stored as a float.
        let x = |i: u8| (f64::from(i) * f64::from(0.07f32) - f64::from(0.279f32)) as f32;
        assert_eq!(x(0).to_bits(), 0xbe8e_d917);
        assert_eq!(fadd(PANEL_BASE_B, -0.516).to_bits(), 0xbdc2_8f58);
        assert_eq!(fadd(PANEL_BASE_B, -0.547).to_bits(), 0xbe01_0624);
    }

    #[test]
    fn the_statics_start_on_the_physical_map_with_labels() {
        let s = NavMapStatics::default();
        assert_eq!((s.filter_mode, s.zone_filter, s.show_labels), (0, 0, true));
    }
}
