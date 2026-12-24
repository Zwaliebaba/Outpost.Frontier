//! The NeuroNet's navigation map (`nn_navmap*.cpp`, the factory class
//! "NeuroNetNavMap"): the panel the bar's map button (`USER_NAV_MAP`,
//! panel 0x63) opens, with the map of the player's system, its filters,
//! the waypoint and mission panels and the known-base list.
//!
//! The port so far is the window tree: the construction and `Create` (every
//! control, with the reference's float arithmetic), slot 23's first show
//! (0xEF01: `InitialShow`'s system view and name, the filter row) and close
//! (0xEF02), the panels `Create` fills (`RefreshObjectives`' rows of the
//! player's waypoints and of the best path's records, `HideObjectTools`,
//! `RefreshMissionInfo` with the route's title and text, `SetFilterMode`),
//! and `Update`'s window part (the ship button and the side panels' slide,
//! `SyncSidePanels` / `SlideSidePanels`, and the objective rows' switch
//! between the waypoints and the best path with the "clear all" button),
//! over what the window's owner gives it ([`NavMapInput`]).
//!
//! The map itself (its items, links, zones, terrain and labels, the views
//! and their transitions) is [`map`]'s; the mouse, the object tools, the
//! hover tips and the briefing's mode are here.

use std::cell::Cell;
use std::rc::Rc;

use neuron_client::text::rdl::{RdlNode, RenderDisplayList, append_text_maybe_markup};
use neuron_client::ui::children::{
    ButtonInit, StaticInit, TextInit, WireButtonInit, create_button_control, create_rich_text_win,
    create_static_control, create_text_control, create_ui_scroll, create_wire_button_control,
    create_wire_static_control,
};
use neuron_client::ui::control::{WinControl, base, cursor_ray_inline, ray_hits_box};
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, VISIBLE, Widget};
use neuron_core::math::{Transform, Vector};

use super::arrival_text::{char_upper, format_strings, ids_text};
use super::news::fmt_sprintf;
use crate::best_path::BestPath;
use crate::hud::button_mover::ButtonMover;

mod map;

pub use map::PlayerPlace;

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
/// `kNavMapHoverDrop`: the tip's drop below the mouse ray.
const HOVER_DROP: f32 = 0.03;
/// The hover key's bit of a zone (the reference keys by the zone's
/// address, an item by the item's).
const ZONE_KEY: u32 = 0x8000_0000;
/// The hover key of a group member's vibe.
const GROUP_KEY: u32 = 0x4000_0000;
/// `kNavMapGroupPollSeconds`.
const GROUP_POLL_SECONDS: f32 = 30.0;
/// `kNavMapNoBestPathSeconds`.
const NO_BEST_PATH_SECONDS: f32 = 8.0;
/// `ShowInfoCard`'s title style.
const INFO_TITLE_STYLE: u16 = 0xf64;
/// The universe view's title, "Universe".
const IDS_UNIVERSE: u32 = 0x505;
/// `kNavMapToolSpacing`: the object tools' distance from the click.
const TOOL_SPACING: f32 = 0.038;
/// `kNavMapToolsLegendU`, `kNavMapToolsLegendV`: the political legend's
/// corner, where no tools open.
const TOOLS_LEGEND_U: f32 = 0.81;
const TOOLS_LEGEND_V: f32 = -0.0133;
/// `kNavMapSelectMinSize`.
const SELECT_MIN_SIZE: f32 = 700.0;
/// `kNavMapToolsCloseDist2`.
const TOOLS_CLOSE_DIST2: f32 = 0.005;
/// `kNavMapRayOffsetX`, `kNavMapRayOffsetY`.
const RAY_OFFSET_X: f32 = 0.0025;
const RAY_OFFSET_Y: f32 = 0.001;
/// `kNavMapSwitchSeconds`, `kNavMapViewSwitchSeconds`: a view switch's
/// fade.
const SWITCH_SECONDS: f32 = 0.4;
/// The slide's seconds.
const SLIDE_SECONDS: f32 = 0.4;
/// `G_NnTextScratchCapacity`: the scratch lines, in characters.
const SCRATCH_CAPACITY: usize = 0x1000;
/// "Player Waypoint %d", "%s System", "OBJECTIVE %d\n", the other
/// records' prefix and "Sector %s%s".
const IDS_WAYPOINT: u32 = 0x54b;
const IDS_WAYPOINT_SYSTEM: u32 = 0x54c;
const IDS_STOP: u32 = 0x4df;
const IDS_RECORD: u32 = 0x331c;
const IDS_SECTOR: u32 = 0x54d;
/// The first row letter and column number of the sector's name.
const IDS_SECTOR_ROW: u32 = 0x515;
const IDS_SECTOR_COLUMN: u32 = 0x506;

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

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// `_swprintf(out, format, n)` of the one-number formats the rows use
/// ("Player Waypoint %d", "OBJECTIVE %d\n"): `%d` takes the number, `%%`
/// is a percent sign, any other `%` is copied as text.
pub(crate) fn format_number(format: &[u16], n: i32) -> Vec<u16> {
    const PERCENT: u16 = b'%' as u16;
    const D: u16 = b'd' as u16;
    let mut out = Vec::new();
    let mut number = Some(n);
    let mut i = 0;
    while i < format.len() {
        match (format[i], format.get(i + 1).copied()) {
            (PERCENT, Some(D)) => {
                if let Some(n) = number.take() {
                    out.extend(wide(&n.to_string()));
                }
                i += 2;
            }
            (PERCENT, Some(PERCENT)) => {
                out.push(PERCENT);
                i += 2;
            }
            (unit, _) => {
                out.push(unit);
                i += 1;
            }
        }
    }
    out
}

/// `NavMapSectorName(pos, out)` (`hud_target.cpp:811-859`): the position
/// scaled by the player's system's `NavMapScale` (1 without a system), the
/// row band of `z * scale + 2700` and the column band of `x * scale`, and
/// ids 0x54d's format with the row's caption (ids 0x515 + row) and the
/// column's (0x506 + column), 0x10 characters each.
pub(crate) fn sector_name(ui: &Ui, pos: Vector, scale: Option<f32>) -> Vec<u16> {
    let scale = f64::from(scale.unwrap_or(1.0));
    let row_coord = (scale * f64::from(pos.z) + 2700.0) as f32;
    let column_coord = (scale * f64::from(pos.x)) as f32;
    let catalogs = ui.catalogs.as_deref();
    let format = ids_text(catalogs, IDS_SECTOR, 0x40);
    let row = ids_text(
        catalogs,
        IDS_SECTOR_ROW + crate::hud::caption::sector_band(row_coord),
        0x10,
    );
    let column = ids_text(
        catalogs,
        IDS_SECTOR_COLUMN + crate::hud::caption::sector_band(column_coord),
        0x10,
    );
    format_strings(&format, &[&row, &column])
}

/// The text of a player's waypoint's row: "Player Waypoint %d" with its
/// id, the line of its system's name when it has a system, and the line of
/// its sector.
fn waypoint_row_text(ui: &Ui, waypoint: &NavMapWaypoint, scale: Option<f32>) -> Vec<u16> {
    let catalogs = ui.catalogs.as_deref();
    let mut out = format_number(
        &ids_text(catalogs, IDS_WAYPOINT, SCRATCH_CAPACITY),
        waypoint.auto_id,
    );
    let sector = sector_name(ui, waypoint.position, scale);
    if let Some(name_ids) = waypoint.system_name_ids {
        let format = ids_text(catalogs, IDS_WAYPOINT_SYSTEM, SCRATCH_CAPACITY);
        out.push(u16::from(b'\n'));
        let name = ids_text(catalogs, name_ids.cast_unsigned(), 0x100);
        out.extend(format_strings(&format, &[&name]));
    }
    out.push(u16::from(b'\n'));
    out.extend(sector);
    out
}

/// The objective rows' texts and states [`NeuroNetNavMap`]'s
/// `RefreshObjectives` sets: each shown row's text (`None` leaves the
/// row's text as it was), up to three; the rows after them are hidden.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjectiveRows {
    /// The shown rows' texts, in order.
    pub texts: Vec<Vec<u16>>,
    /// Whether the shown rows take the idle colour (the waypoints' rows).
    pub idle_colour: bool,
    /// The records the scroll bar ranges over.
    pub listed: i32,
    /// `ObjectiveFirstRow` after the refresh.
    pub first_row: i32,
}

/// `RefreshObjectives`' rows over the player's waypoints
/// (`best_path == false`) or the first route's records, from `first_row`.
#[must_use]
pub fn objective_rows(
    ui: &Ui,
    input: &NavMapInput,
    best_path: bool,
    first_row: i32,
) -> ObjectiveRows {
    let catalogs = ui.catalogs.as_deref();
    let mut rows = ObjectiveRows {
        first_row,
        ..ObjectiveRows::default()
    };
    if !best_path {
        // The scroll range first; the first row back to 0 past the end.
        let count = input.waypoint_count();
        rows.listed = count;
        rows.idle_colour = true;
        if rows.first_row >= count {
            rows.first_row = 0;
        }
        for waypoint in input
            .waypoints
            .iter()
            .skip(usize::try_from(rows.first_row).unwrap_or(0))
            .take(3)
        {
            rows.texts.push(waypoint_row_text(
                ui,
                waypoint,
                input.player_system_nav_map_scale,
            ));
        }
        return rows;
    }
    // The best path: kind 9 is neither listed nor counted; the records
    // before the first row only advance the stop number. (The reference's
    // loop runs to five times the count; the records past the end are null
    // and skipped.)
    let records = input.route.as_ref().map_or(&[][..], |r| &r.waypoints[..]);
    let mut stop = 1;
    for (index, record) in records.iter().enumerate() {
        let kind = record.state & 0xf;
        if kind != 9 {
            rows.listed += 1;
        }
        if i32::try_from(index).unwrap_or(i32::MAX) < rows.first_row {
            if kind == 0xa {
                stop += 1;
            }
            continue;
        }
        if kind == 9 || rows.texts.len() >= 3 {
            continue;
        }
        let mut text = if kind == 0xa {
            let format = ids_text(catalogs, IDS_STOP, SCRATCH_CAPACITY);
            stop += 1;
            format_number(&format, stop - 1)
        } else {
            ids_text(catalogs, IDS_RECORD, SCRATCH_CAPACITY)
        };
        text.extend(fmt_sprintf(ui, &record.marker, SCRATCH_CAPACITY));
        rows.texts.push(text);
    }
    if rows.first_row >= rows.listed {
        rows.first_row = 0;
    }
    rows
}

/// `kNavMapPi`.
const NAVMAP_PI: f32 = std::f32::consts::PI;
/// `PlaceGridLabels`' constants (`nn_navmap_view.cpp:45-60`).
const GRID_OFFSET_X: f32 = 0.027;
const GRID_OFFSET_Y: f32 = 0.0115;
const GRID_OFFSET_NEG_Y: f32 = -0.0115;
const GRID_STEP: f32 = 0.07;
const GRID_FIRST_LETTER: f32 = 0.279;
const GRID_FIRST_NUMBER: f32 = 0.252;
const GRID_LETTER_MAX: f32 = 0.23;
const GRID_LETTER_MIN: f32 = -0.31;
const GRID_NUMBER_MAX: f32 = 0.274;
const GRID_NUMBER_MIN: f32 = -0.257;
const GRID_LETTER_ROW: f32 = -0.294;
const GRID_NUMBER_COLUMN: f32 = -0.309;
const GRID_ZOOMED_SCALE: f32 = 8.6;

/// What the window reads of the client; given by its owner when it makes
/// it.
#[derive(Clone, Debug, Default)]
pub struct NavMapInput {
    /// `!SinglePlayer()`: the abort question's text, and the map asks the
    /// server where the group is.
    pub multiplayer: bool,
    /// `IsMissionBriefingNavMapUp()`: the mission briefing's map.
    pub briefing: bool,
    /// `GetPlayerStarSystemIdbaseline()`.
    pub player_system: u32,
    /// The player's system's `strid_name` (`ISystem` slot 3), 0 for none.
    pub player_system_name_ids: i32,
    /// Whether the player's system is one of the four the map never names
    /// ("Ep02", "Ep03", "Ep03b", "Ep02c": `SkipSystemIds`).
    pub player_system_hidden: bool,
    /// The player's system's `NavMapScale` (`ISystem` slot 20), `None`
    /// without a system (`NavMapSectorName` then scales by 1).
    pub player_system_nav_map_scale: Option<f32>,
    /// The player's waypoints in their list's order
    /// (`GetPlayerWaypointCountbaseline`, `GetPlayerWaypointbaseline`).
    pub waypoints: Vec<NavMapWaypoint>,
    /// The first route of `G_BestPaths` (`BestPathGetFirst`), `None` with
    /// an empty map.
    pub route: Option<BestPath>,
    /// `G_bNavMapRouteChanged` as the count of its raises
    /// ([`crate::best_path::BestPaths::route_generation`]).
    pub route_generation: u32,
    /// The server's best-path answers so far, and the last one's no-path
    /// byte (`G_bNavMapNoBestPath`).
    pub best_path_answer: (u32, u8),
    /// The objects of the player's system as `BuildSystemItems` reads them
    /// (read once per system by the client), `None` without the system.
    pub system: Option<std::rc::Rc<NavMapSystem>>,
    /// Each of [`NavMapSystem::objects`]' visit-map flags
    /// (`GetPlayerVisitFlags` of its nickname id), in their order;
    /// `PlaceItems` ORs them into the item's visit byte.
    pub object_visits: Vec<u8>,
    /// Where `PlayerMapPosition` puts the player.
    pub place: PlayerPlace,
    /// Each of [`NavMapInput::route`]'s records' place and system:
    /// `BestPathWaypointResolvePosition`, else `ResolveBestPathWaypoint`'s
    /// token walk (`nn_navmap_update.cpp:871`); `None` for neither.
    pub route_positions: Vec<Option<(Vector, u32)>>,
    /// In space, the id of the player's ship's target (`get_target`), 0
    /// docked or without one: the blink hides its item.
    pub target_id: u32,
    /// `G_NavMapRequestedSystem`: the system a focus request
    /// (`NavMapRequestFocus`) asks the map to open on, with what the map
    /// reads of it; `None` without a request.
    pub requested: Option<(u32, NavMapSystemInfo)>,
    /// `G_NavMapRequestedPos` with the request (`G_bNavMapRequestedPos`):
    /// the requested system object's position, `None` for none.
    pub requested_pos: Option<[f32; 3]>,
    /// `BestPathWaypointSystem` of each of [`NavMapInput::route`]'s
    /// records (0 for none).
    pub route_systems: Vec<u32>,
    /// `IsPlayerDockedbaseline()`.
    pub docked: bool,
    /// `G_InfocardMap`, `None` before `NnSystemInit` loads it.
    pub infocard_map:
        Option<std::rc::Rc<std::collections::BTreeMap<u32, super::help::InfocardMapEntry>>>,
    /// The zones of the system [`NavMapInput::system`] is (`None` without
    /// it), with the visit map's flags of each.
    pub zones: Option<std::rc::Rc<NavMapZones>>,
    pub zone_visits: Vec<u8>,
    /// Each zone's population's feeling towards the player (`BuildZoneShading`:
    /// each entry's `GetGroupFeelingsTowards(player vibe, group)` by its
    /// weight over the weights, 0 without a population).
    pub zone_feels: Vec<f32>,
    /// The universe's systems (`None` without the data).
    pub universe: Option<std::rc::Rc<NavMapUniverse>>,
    /// The player's visit-map flags (`GetPlayerVisitFlags`) of each of
    /// [`NavMapUniverse::systems`], then of each system's connection
    /// objects, in their order.
    pub universe_visits: Vec<u8>,
    /// The group's other members, on a remote server.
    pub group: Vec<GroupMember>,
}

/// A record of the server's group positions (`FNavMapGroupMember`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GroupPosition {
    /// The member's ship's place; docked, whatever the server has there.
    pub position: [f32; 3],
    /// The base the member is docked at, 0 in space.
    pub base: u32,
    pub system: u32,
    /// The member's vibe.
    pub vibe: i32,
}

/// `NavMapSetGroupPositions`' records: a count, then 24 bytes for each of
/// the group's other members. The reference never moves on in the block, so
/// the first record is read `count` times.
#[must_use]
pub fn group_positions(data: &[u8]) -> Vec<GroupPosition> {
    let word = |at: usize| -> Option<[u8; 4]> { data.get(at..at + 4)?.try_into().ok() };
    let count = word(0).map_or(0, i32::from_le_bytes);
    let float = |at| word(at).map(f32::from_le_bytes);
    let record = || {
        Some(GroupPosition {
            position: [float(4)?, float(8)?, float(12)?],
            base: word(16).map(u32::from_le_bytes)?,
            system: word(20).map(u32::from_le_bytes)?,
            vibe: word(24).map(i32::from_le_bytes)?,
        })
    };
    // No more than the block has room for, whatever its count says.
    let room = data.len().saturating_sub(4) / 24;
    let count = usize::try_from(count).unwrap_or(0).min(room);
    record().map_or_else(Vec::new, |r| vec![r; count])
}

/// A member the map shows (`G_NavMapGroupPositions`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupMember {
    /// The place in the system, a docked member's its base's.
    pub position: [f32; 3],
    pub system: u32,
    pub vibe: i32,
    /// `Reputation::Vibe::GetName`'s display name, `None` for a member with
    /// an affiliation or without a vibe the client knows.
    pub name: Option<Vec<u16>>,
}

/// Whether the map keeps a member at `position`: not within 128 of the
/// origin on all three axes.
#[must_use]
pub fn group_place_kept(position: [f32; 3]) -> bool {
    !position.iter().all(|v| f64::from(*v).abs() < 128.0)
}

/// What the map reads of a system it opens on (`ISystem` slots 3 and 20,
/// and `SkipSystemIds`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NavMapSystemInfo {
    /// `strid_name`, 0 for none.
    pub name_ids: i32,
    /// One of the four systems the map never names.
    pub hidden: bool,
}

/// A system's objects for the map's system view (`BuildSystemItems`'
/// `GetSystemObject` reads), each with what its solar archetype and its
/// client companion give.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavMapSystem {
    /// The system's id.
    pub system: u32,
    /// `GetNavMapScale`.
    pub nav_map_scale: f32,
    /// The system objects with a solar archetype, in the file's order.
    pub objects: Vec<NavMapObject>,
}

/// One system as `BuildUniverseItems` and `BuildJumpLinks` read it
/// (`Universe::GetFirstSystem` / `GetNextSystem`, in id order).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavMapUniverseSystem {
    /// `GetId`.
    pub id: u32,
    /// `GetPos`'s x and y.
    pub pos: [f32; 2],
    /// `GetVisit`, `GetIdsInfo`, `GetStridName`.
    pub visit: u8,
    pub ids_info: i32,
    pub strid_name: i32,
    /// One of the four systems the map never names (`SkipSystemIds`).
    pub hidden: bool,
    /// `GetConnection`'s records: the `goto` system, the object's id
    /// (`ObjectId`) and its `visit` byte.
    pub connections: Vec<(u32, u32, u8)>,
}

/// The universe as the map reads it: every system, read once per session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavMapUniverse {
    pub systems: Vec<NavMapUniverseSystem>,
}

impl NavMapUniverse {
    /// `Universe::get_system(id)`.
    #[must_use]
    pub fn system(&self, id: u32) -> Option<&NavMapUniverseSystem> {
        self.systems.iter().find(|s| s.id == id)
    }
}

/// The open system's zones as `NavMapZoneAt` and `BuildMapZones` read
/// them: the system's zone list (`GetZones`) and its zone tree
/// (`GetZoneTree`, built once by the client).
#[derive(Clone, Debug, PartialEq)]
pub struct NavMapZones {
    pub system: u32,
    pub zones: Vec<game_sim::data::zone::Zone>,
    pub tree: game_sim::data::spatial::SpatialPartition,
}

impl NavMapZones {
    /// `NavMapZoneAt` (`nn_navmap_update.cpp:636`): of the zones the tree
    /// finds for a 0.1 sphere at `pos` (system units), those (with
    /// `named`) with a name, (with `info`) with an infocard, (unless
    /// `show_all`) the player knows (the visit map's flags of the zone OR
    /// its own `visit`, bit 0, and with `info` bit 3 too), that hold `pos`
    /// across x and z: the index of the one of the smallest radius (a
    /// strictly smaller one wins).
    #[must_use]
    pub fn zone_at(
        &self,
        pos: [f32; 3],
        named: bool,
        info: bool,
        show_all: bool,
        visits: &[u8],
    ) -> Option<usize> {
        let point = Vector::new(pos[0], pos[1], pos[2]);
        let sphere = game_sim::data::zone::query::Sphere {
            center: point,
            radius: 0.1,
        };
        let mut found = game_sim::data::spatial::QueryResult::default();
        if self.tree.query_sphere(&sphere, &mut found) == 0 {
            return None;
        }
        let mut best = None;
        let mut best_radius = 1.0e20_f32;
        for index in found
            .items
            .iter()
            .filter_map(|&h| usize::try_from(h).ok()?.checked_sub(1))
        {
            let Some(zone) = self.zones.get(index) else {
                continue;
            };
            if named && zone.ids_name == 0 {
                continue;
            }
            if info && zone.ids_info == 0 {
                continue;
            }
            if !show_all {
                let visit = visits.get(index).copied().unwrap_or(0) | zone.visit;
                if visit & 1 == 0 || (info && visit & 8 == 0) {
                    continue;
                }
            }
            if !zone.in_zone_xz(point, 0.0) {
                continue;
            }
            let radius = zone.radius();
            if radius < best_radius {
                best_radius = radius;
                best = Some(index);
            }
        }
        best
    }
}

/// `FNavMapBaseEntry`: a base row's system, position and names (indices
/// into [`NavMapBaseList`]'s name lists).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NavMapBaseEntry {
    pub system: u32,
    pub pos: [f32; 3],
    pub base_index: usize,
    pub system_index: usize,
}

/// `BuildBaseList`'s lists: the rows and the base and system names.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavMapBaseList {
    pub entries: Vec<NavMapBaseEntry>,
    pub base_names: Vec<Vec<u16>>,
    pub system_names: Vec<Vec<u16>>,
}

/// One visited system as `BuildBaseList` reads it: its id and name, and
/// its `[Object]`s that are bases (their position, name ids and the
/// visit map's flags joined to their own `visit`).
pub struct BaseListSystem {
    pub id: u32,
    pub name: Vec<u16>,
    pub bases: Vec<([f32; 3], i32, u8)>,
}

/// `BuildBaseList` (`nn_navmap_input.cpp:1141`): each system (whose
/// visit bit 0 is set: the caller passes only those) named, then each of
/// its visited bases with a listed name (`IsCommodityByBaseListedName`)
/// as a row; sorted by base name.
pub fn build_base_list(
    systems: &[BaseListSystem],
    name: &dyn Fn(i32) -> Vec<u16>,
) -> NavMapBaseList {
    let mut list = NavMapBaseList::default();
    for system in systems {
        list.system_names.push(system.name.clone());
        let system_index = list.system_names.len() - 1;
        for &(pos, ids_name, visit) in &system.bases {
            if visit & 1 == 0 || !super::commodity_by_base::is_listed_name(ids_name) {
                continue;
            }
            list.entries.push(NavMapBaseEntry {
                system: system.id,
                pos,
                base_index: list.base_names.len(),
                system_index,
            });
            list.base_names.push(name(ids_name));
        }
    }
    sort_base_list(&mut list, true);
    list
}

/// `_wcsicmp`: A-Z folded to a-z.
fn wcsicmp(a: &[u16], b: &[u16]) -> std::cmp::Ordering {
    let fold = |c: u16| {
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&c) {
            c + 32
        } else {
            c
        }
    };
    a.iter().map(|&c| fold(c)).cmp(b.iter().map(|&c| fold(c)))
}

/// `SortBaseList`: a bubble sort (which a stable sort repeats) by the
/// base names, or by the system names and then the base names.
pub fn sort_base_list(list: &mut NavMapBaseList, by_base: bool) {
    let (bases, systems) = (&list.base_names, &list.system_names);
    list.entries.sort_by(|a, b| {
        let by_name = || wcsicmp(&bases[a.base_index], &bases[b.base_index]);
        if by_base {
            by_name()
        } else {
            wcsicmp(&systems[a.system_index], &systems[b.system_index]).then_with(by_name)
        }
    });
}

/// One `[Object]` of a system file with a solar archetype.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavMapObject {
    /// `CreateID(nickname)`.
    pub id: u32,
    /// `base`: the base it is, 0 for none (`ObjectBaseId`).
    pub base: u32,
    pub nickname: Vec<u8>,
    pub pos: Vector,
    pub archetype: u32,
    /// The solar archetype's `ObjectType`.
    pub object_type: u32,
    /// The solar archetype's `SolarRadius`.
    pub solar_radius: f32,
    /// The companion's `shape_name` (`CliSolarShapeName`).
    pub shape_name: Vec<u8>,
    pub ids_name: i32,
    pub ids_info: i32,
    /// The object's own `visit` byte.
    pub visit: u8,
    /// `goto`'s system, 0 for none.
    pub goto: u32,
    /// A trade-lane ring's links (`next_ring`, `prev_ring`), empty for none.
    pub next_ring: Vec<u8>,
    pub prev_ring: Vec<u8>,
}

impl NavMapInput {
    /// `GetPlayerWaypointCountbaseline()`.
    #[must_use]
    pub fn waypoint_count(&self) -> i32 {
        i32::try_from(self.waypoints.len()).unwrap_or(i32::MAX)
    }

    /// `BestPathGetWaypointCount()`: the first route's records, 0 without
    /// a route.
    #[must_use]
    pub fn best_path_count(&self) -> i32 {
        self.route
            .as_ref()
            .map_or(0, |r| i32::try_from(r.waypoints.len()).unwrap_or(i32::MAX))
    }

    /// `BestPathHasText()`: the first route has records and its text's
    /// mad-lib is neither 0 nor 1.
    #[must_use]
    pub fn best_path_has_text(&self) -> bool {
        self.route
            .as_ref()
            .is_some_and(|r| !r.waypoints.is_empty() && !matches!(r.text.mad_lib_id, 0 | 1))
    }
}

/// One of the player's waypoints (`FPlayerWaypointRecord`) as the
/// objective rows read it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NavMapWaypoint {
    /// `AutoId`.
    pub auto_id: i32,
    /// `Pos`.
    pub position: Vector,
    /// `SystemId`.
    pub system: u32,
    /// The `strid_name` of the waypoint's system
    /// (`Universe::get_system(SystemId)`), `None` when there is no such
    /// system.
    pub system_name_ids: Option<i32>,
    /// `ObjectId`: the waypoint's target object, 0 for none.
    pub object_id: u32,
}

/// The state the reference keeps in file statics (`G_NavMapFilterMode`,
/// `G_NavMapZoneFilter`, `G_bNavMapShowLabels`): they outlive a window,
/// which keeps the owner's copy ([`SharedNavMapStatics`]) current.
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

/// The owner's copy of the statics, which every window starts from and
/// writes its changes to.
pub type SharedNavMapStatics = Rc<Cell<NavMapStatics>>;

/// The window's controls (`+0x3a8..` in the reference).
#[derive(Clone, Debug, Default)]
pub struct Controls {
    /// `+0xf18`, `+0xf1c`, `+0xf20`: the briefing's text, continue button
    /// and its caption (briefing only).
    pub mission_briefing_text: Option<NodeId>,
    pub continue_button: Option<NodeId>,
    pub continue_text: Option<NodeId>,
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

/// `AskAbortMission`'s question: single player's and multiplayer's.
const IDS_ABORT_QUESTION: u32 = 0x4db;
const IDS_ABORT_QUESTION_MULTIPLAYER: u32 = 0x689;

/// The info text's content: the info style, then `text` through
/// `AppendTextMaybeXmlRdl`, scrolled to its origin.
fn set_info_text(ui: &mut Ui, info: Option<NodeId>, text: &[u16]) {
    let mut content = RenderDisplayList::new();
    content.push(RdlNode::Style(INFO_STYLE));
    append_text_maybe_markup(&mut content, text, false);
    if let Some(info) = info {
        ui.with_widget(info, (), |w, ui| {
            if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                r.clear_content();
                r.append_content(&content);
                r.base.set_scroll_origin(ui, 0, 0);
            }
        });
    }
}

/// The objective line idiom: the label's string goes multi-line.
fn make_multi_line(ui: &mut Ui, id: Option<NodeId>) {
    if let Some(t) = id.and_then(|i| ui.widget_mut::<TextControlWidget>(i)) {
        t.text.text.set_multi_line(true);
    }
}

impl Controls {
    /// `Create`'s controls, in its order (`briefing`: the mission
    /// briefing's, `IsMissionBriefingNavMapUp`).
    #[allow(clippy::too_many_lines)]
    fn create(ui: &mut Ui, id: NodeId, briefing: bool) -> Self {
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
        // The briefing: no close button; the briefing's text, the continue
        // button and its caption.
        if briefing {
            if let Some(n) = c.close_button.and_then(|b| ui.node_mut(b)) {
                n.flags &= 0xfc;
            }
            c.mission_briefing_text = text(
                ui,
                id,
                b"MissionBriefingText",
                b"MissionObjective",
                v(-0.76, 0.47, 0.0),
                1.48,
                0.06,
                0x627,
                1,
            );
            c.continue_button = wire_button(
                ui,
                id,
                b"NavMapContinueButton",
                v(-0.004, -0.443, 0.0),
                v(0.153, 0.036, 0.0),
                0x326,
            );
            c.continue_text = text(
                ui,
                id,
                b"NavMapContinueText",
                b"ButtonText",
                v(-0.76, -0.418, 0.0),
                1.51,
                0.03,
                0x48e,
                1,
            );
        }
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
        // The object tools, each mesh's rotation scaled by 1.7
        // (`ScaleToolButtonMesh`).
        let tool_half = v(0.02, 0.02, 0.0);
        let zoom_position = v(0.25, 0.298, 0.0);
        let waypoint_position = v(-0.68, 0.228, 0.0);
        let tool = |ui: &mut Ui, name: &[u8], file: &str, position: Vector, tooltip: i32| {
            let tool = button(
                ui,
                id,
                name,
                &mesh(file),
                SELECT_SOUND,
                position,
                tool_half,
                tooltip,
            );
            if let Some(mesh) = tool
                .and_then(|t| ui.win_control_mut(t))
                .and_then(|w| w.mesh.as_mut())
            {
                map::scale_rotation(&mut **mesh, 1.7);
            }
            tool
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
    shared_statics: SharedNavMapStatics,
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
    /// `bTransition`, `bViewSwitch`.
    pub transition: bool,
    pub view_switch: bool,
    /// `PendingSystem`: the system a click asks the map to open (its id).
    pub pending_system: Option<u32>,
    /// `EnterSystemView` waits for the client's objects of the system it
    /// opens (the client hears of it through `NavMapShows`).
    pub system_items_pending: bool,
    /// `FilterModeBeforeInfoCard`.
    pub filter_mode_before_info_card: i32,
    /// The select tool's select-target command 0x1c (`SpaceSendCommand`)
    /// and waypoint selections (`HudWaypointSelectPlayerWaypoint` true,
    /// `HudWaypointSelectBestPath` false, with the index), for the HUD's
    /// passes to take ([`take_selection`], [`take_waypoint_selections`]).
    pub pending_select: Option<u32>,
    pub pending_waypoints: Vec<(bool, i32)>,
    /// `bBaseListBuilt` (the list asked of the client), the list once it
    /// came, `BaseListFirstRow` and `bBaseListByBase`.
    pub base_list_asked: bool,
    pub base_list: Option<NavMapBaseList>,
    pub base_list_first_row: i32,
    pub base_list_by_base: bool,
    /// The info card waiting for its base's goods (`ShowInfoCard`'s
    /// arguments: the name, the info, the visit bits and the base).
    pub info_pending: Option<(i32, i32, u8, u32)>,
    /// `MissionZoneIds`: the zones of the best path's 'Z' tokens.
    pub mission_zone_ids: Vec<u32>,
    /// `bMouseDown`, `bDragging`, `DragMouseX` / `DragMouseY`: the drag.
    pub mouse_down: bool,
    pub dragging: bool,
    pub drag_mouse: (i32, i32),
    /// `ClickMapPos`, `ClickRayPos`, `ClickU`, `ClickV`: where the object
    /// tools opened.
    pub click_map_pos: [f32; 3],
    pub click_ray_pos: [f32; 3],
    pub click_u: f32,
    pub click_v: f32,
    /// `G_NavMapRequestedPos` as the first show took it with the requested
    /// system: zoomed on once the system view is built.
    pub requested_pos: Option<[f32; 3]>,
    /// `bBestPathObjectives`.
    pub best_path_objectives: bool,
    /// `ObjectiveFirstRow`.
    pub objective_first_row: i32,
    /// `HoveredObjective`: the objective row under the cursor, drawn over
    /// the others.
    pub hovered_objective: Option<usize>,
    /// `bSidePanelsOpen`.
    pub side_panels_open: bool,
    /// `bObjectToolsShown`.
    pub object_tools_shown: bool,
    /// `LastWaypointCount` (-1 until `Update` first compares it).
    pub last_waypoint_count: i32,
    /// The route count `RefreshObjectives` last saw: a different one in the
    /// input is `G_bNavMapRouteChanged` set.
    pub route_seen: u32,
    /// `GroupPollTimer`.
    pub group_poll_timer: f32,
    /// `+0xc6c`: how long the "no best path" text still shows.
    pub no_best_path_timer: f32,
    /// The best-path answers the map has taken.
    pub answers_seen: u32,
    /// The `ButtonMover` base.
    pub mover: ButtonMover,
    /// The map: its meshes, items, markers and camera (PT22).
    map: map::MapState,
}

impl NeuroNetNavMap {
    fn new(input: NavMapInput, statics: SharedNavMapStatics) -> Self {
        Self {
            answers_seen: input.best_path_answer.0,
            input,
            statics: statics.get(),
            shared_statics: statics,
            view_mode: 1,
            best_path_objectives: true,
            last_waypoint_count: -1,
            ..Self::default()
        }
    }

    /// The statics as the window changed them, for the next window.
    fn keep_statics(&self) {
        self.shared_statics.set(self.statics);
    }

    /// `IServer::RequestGroupPositions` with one zero word, on a remote
    /// server.
    fn ask_for_group(&self, ui: &mut Ui) {
        if self.input.multiplayer {
            ui.request(crate::client::ClientRequest::NavMapGroupPositions);
        }
    }

    /// `PlaceItems` with the visit map's flags of the system's objects.
    fn place_items(&mut self, ui: &mut Ui) {
        let visits: std::collections::BTreeMap<u32, u8> = self
            .input
            .system
            .as_ref()
            .map(|s| {
                s.objects
                    .iter()
                    .zip(&self.input.object_visits)
                    .map(|(o, &v)| (o.id, v))
                    .collect()
            })
            .unwrap_or_default();
        let mut visits = visits;
        if self.view_mode == 0
            && let Some(universe) = &self.input.universe
        {
            for (system, &v) in universe.systems.iter().zip(&self.input.universe_visits) {
                visits.insert(system.id, v);
            }
        }
        let zooming = self.transition && !self.view_switch;
        self.map
            .place_items(ui, &|id| visits.get(&id).copied().unwrap_or(0), zooming);
    }

    /// Whether `system` is one of the four the map never names.
    fn hidden_system(system: u32) -> bool {
        system == 0
            || HIDDEN_SYSTEMS
                .iter()
                .any(|n| neuron_core::id::create_id(n) == system)
    }

    /// `NavMapShowSystemName`: the system's name in capitals, or "hidden
    /// system" (ids 0x62a) for none or one of the four.
    fn show_system_name(&self, ui: &mut Ui, system: u32) {
        let name_ids = if system == self.input.player_system {
            Some(self.input.player_system_name_ids)
        } else {
            self.input
                .universe
                .as_ref()
                .and_then(|u| u.system(system))
                .map(|s| s.strid_name)
        };
        let c = &self.c;
        match name_ids {
            Some(ids) if !Self::hidden_system(system) => {
                let catalogs = ui.catalogs.clone();
                let name = ids_text(catalogs.as_deref(), ids.cast_unsigned(), 0x1000);
                let upper = char_upper(&name);
                prop(ui, c.system_name, Property::SetText(Some(&upper)));
            }
            _ => prop(
                ui,
                c.system_name,
                Property::Other(0x1e, IDS_HIDDEN_SYSTEM as usize, 0),
            ),
        }
    }

    /// `EnterSystemView` (`nn_navmap_view.cpp:278`): the info card's filter
    /// mode given back, view 1, the items cleared and the system's built
    /// with the player's marker, the universe button shown, the filter row
    /// shown unless the system is hidden (the mission filter only with
    /// mission zones, the political ones only in modes 1 and 2), the
    /// faction labels hidden; no pan, the flat mesh opaque, the items and
    /// grid placed and every grid label shown. The client is asked for the
    /// system's objects (`NavMapShows`); until they come the items wait
    /// (the reference reads the system at once).
    fn enter_system_view(&mut self, ui: &mut Ui) {
        if self.statics.filter_mode == 6 {
            self.set_filter_mode(ui, self.filter_mode_before_info_card);
        }
        self.view_mode = 1;
        self.map.clear_items(ui);
        ui.request(crate::client::ClientRequest::NavMapShows(
            self.current_system,
        ));
        self.system_items_pending = true;
        self.build_entered_system(ui);
        let c = self.c.clone();
        hide(ui, c.universe_button, false);
        let hidden = Self::hidden_system(self.current_system);
        for control in [
            c.label_button,
            c.physical_filter,
            c.political_filter,
            c.patrol_filter,
            c.mineable_filter,
        ] {
            hide(ui, control, hidden);
        }
        // The mission filter needs mission zones.
        hide(
            ui,
            c.mission_filter,
            self.mission_zone_ids.is_empty() || hidden,
        );
        let mode = self.statics.filter_mode;
        for control in c.zone_filters() {
            hide(ui, control, !(mode == 1 || mode == 2) || hidden);
        }
        for control in [c.filter_title, c.legend_filter, c.base_list_filter] {
            hide(ui, control, hidden);
        }
        for label in c.faction_labels {
            hide(ui, label, true);
        }
        self.map.pan_offset = [0.0; 3];
        self.map.set_map_mesh_transform(self.view_mode, 1.0);
        self.place_items(ui);
        self.place_grid_labels(ui);
        for label in c.grid_letters.into_iter().chain(c.grid_numbers) {
            hide(ui, label, false);
        }
    }

    /// `EnterSystemView`'s `BuildSystemItems` and `AddPlayerMarker`, once
    /// the client's objects are those of the open system.
    fn build_entered_system(&mut self, ui: &mut Ui) {
        if !self.system_items_pending
            || self.input.system.as_ref().map(|s| s.system) != Some(self.current_system)
        {
            return;
        }
        self.system_items_pending = false;
        let hidden = Self::hidden_system(self.current_system);
        self.map.build_system_items(ui, &self.input, hidden);
        self.map.add_player_marker(
            ui,
            &self.input,
            &self.input.place,
            self.view_mode,
            self.current_system,
        );
        self.place_items(ui);
        // A base row's zoom on its base.
        if let Some(pos) = self.requested_pos.take() {
            self.zoom_on(ui, pos);
        }
    }

    /// Whether a system is on the best path and on the player's waypoints,
    /// the player's own always (`AddJumpLink`'s tests of a link's ends).
    fn link_ends(&self) -> impl Fn(u32) -> (bool, bool) + 'static {
        let player = self.input.player_system;
        let route = self.input.route_systems.clone();
        let waypoints: Vec<u32> = self.input.waypoints.iter().map(|w| w.system).collect();
        move |system| {
            (
                system == player || route.contains(&system),
                system == player || waypoints.contains(&system),
            )
        }
    }

    /// `EnterUniverseView` (`nn_navmap_view.cpp:374`): view 0, the base
    /// list's and legend's filter mode back to 0 (the info card's to its
    /// saved one), the items cleared and the stars built with the jump
    /// links and the player's marker on the player's star; the filter row
    /// hidden and the faction labels shown; no pan, the items placed, the
    /// grid hidden and the title "Universe" (ids 0x505).
    fn enter_universe_view(&mut self, ui: &mut Ui) {
        self.view_mode = 0;
        match self.statics.filter_mode {
            4 | 7 => self.set_filter_mode(ui, 0),
            6 => self.set_filter_mode(ui, self.filter_mode_before_info_card),
            _ => {}
        }
        self.map.clear_items(ui);
        self.system_items_pending = false;
        if let Some(universe) = self.input.universe.clone() {
            let on_path = self.link_ends();
            self.map
                .build_universe_items(ui, &universe, &self.input.universe_visits, &on_path);
        }
        self.map.add_player_marker(
            ui,
            &self.input,
            &self.input.place,
            self.view_mode,
            self.current_system,
        );
        self.map.player_marker_to_star(self.input.player_system);
        let c = self.c.clone();
        for control in [
            c.label_button,
            c.universe_button,
            c.physical_filter,
            c.political_filter,
            c.patrol_filter,
            c.mission_filter,
            c.mineable_filter,
            c.legend_filter,
            c.base_list_filter,
            c.all_filter,
            c.hostile_filter,
            c.friendly_filter,
            c.filter_title,
        ] {
            hide(ui, control, true);
        }
        for label in c.faction_labels {
            hide(ui, label, false);
        }
        self.map.pan_offset = [0.0; 3];
        self.place_items(ui);
        for label in c.grid_letters.into_iter().chain(c.grid_numbers) {
            hide(ui, label, true);
        }
        prop(
            ui,
            c.system_name,
            Property::Other(0x1e, IDS_UNIVERSE as usize, 0),
        );
    }

    /// `NavMapTintTexts`: the palette's idle colour with `alpha` on the
    /// system's name, the faction labels and the grid labels, the override
    /// on with `on`.
    fn tint_texts(&self, ui: &mut Ui, alpha: u8, on: bool) {
        let mut colour = palette::IDLE.to_le_bytes();
        colour[3] = alpha;
        let c = &self.c;
        for control in [c.system_name]
            .into_iter()
            .chain(c.faction_labels)
            .chain(c.grid_letters)
            .chain(c.grid_numbers)
        {
            prop(ui, control, Property::Colour(colour, on));
        }
    }

    /// A view switch's start (sound 8): the texts fade out over 0.4 s
    /// towards `view`.
    fn start_view_switch(&mut self, ui: &mut Ui, view: i32) {
        self.view_switch = true;
        self.transition = true;
        self.map.transition_view = view;
        self.map.transition_time = 0.0;
        self.map.transition_duration = SWITCH_SECONDS;
        ui.services.play_or_rewind_ui_sound_slot(8);
    }

    /// `Update`'s pending system (`nn_navmap_update.cpp:1469`), once no
    /// transition runs: done when it is open; from the universe a switch
    /// into its star's system (none without the star); from a system
    /// straight into the other one.
    fn open_pending_system(&mut self, ui: &mut Ui) {
        if self.transition {
            return;
        }
        let Some(pending) = self.pending_system else {
            return;
        };
        if pending == self.current_system && matches!(self.view_mode, 1 | 2) {
            self.pending_system = None;
        } else if !matches!(self.view_mode, 1 | 2) {
            if self.map.has_star(pending) {
                self.current_system = pending;
                self.start_view_switch(ui, 1);
            }
        } else {
            self.set_filter_mode(ui, 0);
            self.current_system = pending;
            self.show_system_name(ui, pending);
            self.map.zoom_scale = 1.0;
            self.view_switch = false;
            self.transition = false;
            self.enter_system_view(ui);
            self.map.transition_view = self.view_mode;
        }
    }

    /// `Update`'s "no best path" text (`nn_navmap_update.cpp:1869`): an
    /// answer without a path shows it for 8 s.
    fn show_no_best_path(&mut self, ui: &mut Ui) {
        let (answers, no_path) = self.input.best_path_answer;
        if std::mem::replace(&mut self.answers_seen, answers) != answers && no_path != 0 {
            hide(ui, self.c.no_best_path_text, false);
            self.no_best_path_timer = NO_BEST_PATH_SECONDS;
        }
        if self.no_best_path_timer > 0.0 {
            let left = f64::from(self.no_best_path_timer) - ui.frame_time;
            self.no_best_path_timer = left as f32;
            if left <= 0.0 {
                hide(ui, self.c.no_best_path_text, true);
                self.no_best_path_timer = 0.0;
            }
        }
    }

    /// `RefreshObjectives` (`nn_navmap_panels.cpp:299-433`): up to three
    /// rows of the player's waypoints (`bBestPathObjectives` clear, the
    /// rows in the idle colour) or of the first route's records, shown
    /// with their texts, the rows after them hidden, and the scroll bar's
    /// range over the listed records. `G_bNavMapRouteChanged`, which it
    /// clears, is the route count it records ([`NavMapInput::route_generation`]).
    fn refresh_objectives(&mut self, ui: &mut Ui) {
        self.route_seen = self.input.route_generation;
        let c = self.c.clone();
        let rows = objective_rows(
            ui,
            &self.input,
            self.best_path_objectives,
            self.objective_first_row,
        );
        let scroll = |ui: &mut Ui| {
            let first_scroll = (rows.listed - 3).max(0);
            prop(
                ui,
                c.objective_scroll,
                Property::ScrollRange(0, rows.listed - 1),
            );
            prop(
                ui,
                c.objective_scroll,
                Property::Inactive(first_scroll == 0),
            );
        };
        if !self.best_path_objectives {
            scroll(ui);
        }
        let idle = palette::IDLE.to_le_bytes();
        for (row, text) in rows.texts.iter().enumerate() {
            prop(ui, c.objective_texts[row], Property::SetText(Some(text)));
            if rows.idle_colour {
                prop(ui, c.objective_texts[row], Property::Colour(idle, true));
            }
            hide(ui, c.objective_texts[row], false);
            hide(ui, c.objectives[row], false);
        }
        for row in rows.texts.len()..3 {
            hide(ui, c.objective_texts[row], true);
            hide(ui, c.objectives[row], true);
        }
        if self.best_path_objectives {
            scroll(ui);
        }
        self.objective_first_row = rows.first_row;
    }

    /// The objective part of `RefreshWaypointItems`
    /// (`nn_navmap_update.cpp:1099-1133`), which `Update` runs in the
    /// system view: the rows follow the player's waypoints while there are
    /// some and no best path with a text, else the best path; and on a new
    /// waypoint count the "clear all waypoints" button (hidden without
    /// waypoints or over the best path) and the rows again. A changed route
    /// (`G_bNavMapRouteChanged`) refreshes the rows and the mission info.
    fn follow_objectives(&mut self, ui: &mut Ui) {
        let count = self.input.waypoint_count();
        let has_text = self.input.best_path_has_text();
        if count == 0 || !has_text {
            if count != 0 && self.best_path_objectives {
                self.best_path_objectives = false;
                self.refresh_objectives(ui);
            } else if has_text && !self.best_path_objectives {
                self.best_path_objectives = true;
                self.refresh_objectives(ui);
            }
        }
        if self.input.route_generation != self.route_seen {
            self.refresh_objectives(ui);
            self.refresh_mission_info(ui);
        }
        if count != self.last_waypoint_count {
            self.last_waypoint_count = count;
            let hide_all = count == 0 || self.best_path_objectives;
            hide(ui, self.c.clear_all_button, hide_all);
            hide(ui, self.c.clear_all_text, hide_all);
            self.refresh_objectives(ui);
        }
    }

    /// A system point scaled into the map, as map-frame fractions, zoomed
    /// on (`ZoomToClick`).
    fn zoom_on(&mut self, ui: &mut Ui, pos: [f32; 3]) {
        let scale = f64::from(self.map.system_scale);
        let x = (f64::from(pos[0]) * scale) as f32;
        let z = (scale * f64::from(pos[2])) as f32;
        let ext_x = f64::from(self.map.map_extent_x);
        let ext_z = f64::from(self.map.map_extent_z);
        let u = ((f64::from(x) + ext_x) / (ext_x + ext_x)) as f32;
        let v = ((f64::from(z) + ext_z) / (ext_z + ext_z)) as f32;
        self.zoom_to_click(ui, u, v);
    }

    /// `ZoomToClick`: the object tools hidden, the zoom's run to the click
    /// (fractions of the map) and the zoom sound (6).
    fn zoom_to_click(&mut self, ui: &mut Ui, click_u: f32, click_v: f32) {
        self.hide_object_tools(ui);
        self.map.zoom_to_click(click_u, click_v);
        self.transition = true;
        ui.services.play_or_rewind_ui_sound_slot(6);
    }

    /// `Update`'s transition step (`nn_navmap_update.cpp:1752-1866`): the
    /// clock runs by the frame. At its end a switch out of a system
    /// enters the universe and fades its texts back in, and one into a
    /// system enters it with its name; a switch that has faded in gives
    /// the texts their opaque colour and the mission info again; a zoom
    /// makes the target view current with both zoomed meshes opaque. Then
    /// the ease: a switch fades the texts (out, then back in on the way
    /// into the target view); a zoom moves the pan and zoom, the meshes
    /// and the grid labels. True when the items need placing again.
    fn advance_transition(&mut self, ui: &mut Ui, frame_time: f64) -> bool {
        let time = frame_time + f64::from(self.map.transition_time);
        self.map.transition_time = time as f32;
        if time >= f64::from(self.map.transition_duration) {
            let view = self.map.transition_view;
            self.map.transition_time = self.map.transition_duration;
            self.transition = false;
            if view == 0 || (view == 1 && self.view_mode != 2) {
                self.view_switch = false;
                if self.view_mode == view {
                    self.tint_texts(ui, palette::IDLE.to_le_bytes()[3], false);
                    self.refresh_mission_info(ui);
                    return false;
                }
                if view == 0 {
                    self.map.zoom_scale = 1.0;
                    self.enter_universe_view(ui);
                } else {
                    self.enter_system_view(ui);
                    self.show_system_name(ui, self.current_system);
                }
                self.start_view_switch_silent(view);
                return false;
            }
            self.view_mode = view;
            self.map.zoom_meshes_opaque();
        }
        let ease = (1.0
            - ((f64::from(self.map.transition_time) / f64::from(self.map.transition_duration)
                * f64::from(NAVMAP_PI))
            .cos()
                + 1.0)
                * 0.5) as f32;
        self.map.transition_ease = ease;
        if self.view_switch {
            if self.map.transition_view == self.view_mode {
                self.map.transition_ease = (1.0 - f64::from(ease)) as f32;
            }
            let alpha = neuron_core::num::trunc_to_i32(
                (1.0 - f64::from(self.map.transition_ease))
                    * f64::from(palette::IDLE.to_le_bytes()[3]),
            );
            self.tint_texts(ui, alpha.to_le_bytes()[0], true);
            return false;
        }
        self.map.zoom_step(ease, self.view_mode);
        self.place_grid_labels(ui);
        true
    }

    /// The fade back in after a switch's view change (no sound).
    fn start_view_switch_silent(&mut self, view: i32) {
        self.view_switch = true;
        self.transition = true;
        self.map.transition_view = view;
        self.map.transition_time = 0.0;
        self.map.transition_duration = SWITCH_SECONDS;
    }

    /// `PlaceGridLabels`: the grid letters along the bottom and numbers down
    /// the side, each at `From + (To - From) * Ease`, an end at (the grid's
    /// offset plus the label's step) times the end's scale (8.6 zoomed in);
    /// a label past the frame's edge hidden.
    fn place_grid_labels(&mut self, ui: &mut Ui) {
        let (mut scale_from, mut scale_to, mut ease) = (1.0f32, 1.0f32, 0.0f32);
        let (mut from_x, mut from_y, mut to_x, mut to_y) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let delta = self.map.transition_delta;
        let sub = |a: f32, b: f32| (f64::from(a) - f64::from(b)) as f32;
        let add = |a: f32, b: f32| (f64::from(a) + f64::from(b)) as f32;
        if self.transition {
            ease = self.map.transition_ease;
            if self.view_mode == 2 {
                from_x = sub(GRID_OFFSET_X, delta[0]);
                scale_to = 1.0;
                from_y = sub(GRID_OFFSET_NEG_Y, delta[1]);
                scale_from = GRID_ZOOMED_SCALE;
            } else {
                scale_from = 1.0;
                scale_to = GRID_ZOOMED_SCALE;
                to_x = add(delta[0], GRID_OFFSET_X);
                from_x = GRID_OFFSET_X;
                from_y = GRID_OFFSET_NEG_Y;
                to_y = sub(delta[1], GRID_OFFSET_Y);
            }
        } else if self.view_mode == 2 {
            scale_to = GRID_ZOOMED_SCALE;
            from_x = add(self.map.pan_offset[0], GRID_OFFSET_X);
            from_y = sub(self.map.pan_offset[1], GRID_OFFSET_Y);
            scale_from = GRID_ZOOMED_SCALE;
        }
        let blend = |a: f64, b: f64| ((b - a) * f64::from(ease) + a) as f32;
        let c = self.c.clone();
        for (index, label) in c.grid_letters.into_iter().enumerate() {
            let step = index as f64 * f64::from(GRID_STEP);
            let a =
                ((f64::from(from_x) + step) - f64::from(GRID_FIRST_LETTER)) * f64::from(scale_from);
            let b = ((step + f64::from(to_x)) - f64::from(GRID_FIRST_LETTER)) * f64::from(scale_to);
            let x = blend(a, b);
            if x > GRID_LETTER_MAX || x < GRID_LETTER_MIN {
                hide(ui, label, true);
                continue;
            }
            hide(ui, label, false);
            prop(ui, label, Property::Offset(v(x, GRID_LETTER_ROW, 0.0)));
        }
        for (index, label) in c.grid_numbers.into_iter().enumerate() {
            let step = f64::from(GRID_FIRST_NUMBER) - index as f64 * f64::from(GRID_STEP);
            let a = (f64::from(from_y) + step) * f64::from(scale_from);
            let b = (step + f64::from(to_y)) * f64::from(scale_to);
            let y = blend(a, b);
            if y > GRID_NUMBER_MAX || y < GRID_NUMBER_MIN {
                hide(ui, label, true);
                continue;
            }
            hide(ui, label, false);
            prop(ui, label, Property::Offset(v(GRID_NUMBER_COLUMN, y, 0.0)));
        }
    }

    /// `CursorRayPoint` (`nn_navmap_update.cpp:768`): the cursor on the
    /// Win3D camera's near plane, turned by the camera, scaled onto the
    /// window's depth, moved by (0.0025, -0.001) and made relative to the
    /// window in x and y (z 0); `None` outside `ScreenRect`.
    fn cursor_ray_point(&self, ui: &Ui, id: NodeId) -> Option<[f32; 3]> {
        if !self.map.cursor_inside(ui.cursor) {
            return None;
        }
        let cam = &ui.camera;
        let (sx, sy) = (ui.cursor.0 as f32, ui.cursor.1 as f32);
        let local = Vector::new(
            ((f64::from(sx) - f64::from(cam.screen_center_x)) / f64::from(cam.x_scale)
                * f64::from(cam.z_near)) as f32,
            ((f64::from(sy) - f64::from(cam.screen_center_y)) / f64::from(cam.y_scale)
                * f64::from(cam.z_near)) as f32,
            -cam.z_near,
        );
        let turned = neuron_core::math::transform_matrix(&cam.world, local);
        let offset = self.control.offset;
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        let k = (f64::from(offset.z) + f64::from(position.z)) / f64::from(turned.z);
        let x = (f64::from(turned.x) * k) as f32;
        let y = (f64::from(turned.y) * k) as f32;
        let origin_x = f64::from(position.x) + f64::from(offset.x);
        let origin_y = (f64::from(offset.y) + f64::from(position.y)) as f32;
        let px = (f64::from(x) + f64::from(RAY_OFFSET_X)) as f32;
        let py = (f64::from(y) - f64::from(RAY_OFFSET_Y)) as f32;
        Some([
            (f64::from(px) - origin_x) as f32,
            (f64::from(py) - f64::from(origin_y)) as f32,
            0.0,
        ])
    }

    /// `MouseEvent` (`nn_navmap_input.cpp:608`): the left and right
    /// buttons only, the tip hidden; nothing in the legend, info card and
    /// base list modes or outside `ScreenRect`. A press zoomed in arms the
    /// drag; a release that ended no drag opens the object tools; a double
    /// click the info card. The reference never sets the flag of its debug
    /// beam (`Field_0x818`).
    fn map_mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        let field0 = event.field0();
        if field0 != -1 && field0 != -2 {
            return false;
        }
        ui.hide_tooltip();
        if matches!(self.statics.filter_mode, 4 | 6 | 7) {
            return true;
        }
        if !self.map.cursor_inside(ui.cursor) {
            return true;
        }
        let field1 = event.field1();
        if field1 == 2 && self.view_mode == 2 {
            self.mouse_down = true;
            self.dragging = false;
            self.drag_mouse = ui.cursor;
        }
        if field1 == 3 {
            // The info card of the star or object under the cursor, else of
            // the zone at the last click (the reference reads the click's
            // point here, not the cursor's).
            let camera = ui.camera;
            let Some(pos) = self
                .map
                .map_point_under_cursor(&camera, ui.cursor, self.view_mode)
            else {
                return true;
            };
            match self.map.item_at(pos, false) {
                Some(index) => {
                    if self.map.items[index].kind == 0 {
                        self.show_item_info_card(ui, id, index);
                    }
                }
                None => {
                    let _ = self.show_zone_info_card(ui, id);
                }
            }
            return true;
        }
        if field1 != 1 || self.dragging {
            return true;
        }
        if !self.field_0x818 || !matches!(self.view_mode, 1 | 2) {
            self.show_object_tools(ui, id);
        }
        true
    }

    /// `ShowObjectTools` (`nn_navmap_input.cpp:739`): not during a
    /// transition; none in the political legend's corner. The tools around
    /// the cursor's ray point (zoom and jump left, waypoint and select
    /// right, info above, clear and best path below), the click
    /// remembered, the option bridge at the point, and each tool shown by
    /// what is under the cursor: a waypoint marker (an end of the route,
    /// its target a star), a best-path stop over a star, a star or
    /// object, or a zone; then sound 9.
    fn show_object_tools(&mut self, ui: &mut Ui, id: NodeId) {
        if self.transition {
            return;
        }
        let camera = ui.camera;
        let Some(map_pos) = self
            .map
            .map_point_under_cursor(&camera, ui.cursor, self.view_mode)
        else {
            return;
        };
        let Some(ray_pos) = self.cursor_ray_point(ui, id) else {
            return;
        };
        let Some((u, frac_v)) = self.map.cursor_map_fraction(&camera, ui.cursor) else {
            return;
        };
        let mode = self.statics.filter_mode;
        if (mode == 1 || mode == 2) && u > TOOLS_LEGEND_U && frac_v < TOOLS_LEGEND_V {
            return;
        }
        let c = self.c.clone();
        let at = |dx: f32, dy: f32| {
            v(
                (f64::from(ray_pos[0]) + f64::from(dx)) as f32,
                (f64::from(ray_pos[1]) + f64::from(dy)) as f32,
                ray_pos[2],
            )
        };
        let left = at(-TOOL_SPACING, 0.0);
        for control in [c.in_zoom, c.out_zoom, c.jump_gate] {
            prop(ui, control, Property::Offset(left));
        }
        let right = at(TOOL_SPACING, 0.0);
        for control in [c.set_waypoint, c.select_object] {
            prop(ui, control, Property::Offset(right));
        }
        prop(ui, c.info, Property::Offset(at(0.0, TOOL_SPACING)));
        let below = at(0.0, -TOOL_SPACING);
        for control in [c.clear_waypoint, c.best_path] {
            prop(ui, control, Property::Offset(below));
        }

        let (mut info, mut jump, mut waypoint_end, mut waypoint_marker) =
            (false, false, false, false);
        let item = self.map.item_at(map_pos, false);
        if let Some(index) = item {
            let it = &self.map.items[index];
            match it.kind {
                3 => {
                    waypoint_marker = true;
                    let ids = self.input.waypoints.iter().map(|w| w.auto_id);
                    let max = ids.clone().fold(-1, i32::max);
                    let min = ids.fold(0x7fff_ffff, i32::min);
                    if it.variant == max || it.variant == min {
                        waypoint_end = true;
                    }
                    let record = usize::try_from(it.ordinal - 1)
                        .ok()
                        .and_then(|i| self.input.waypoints.get(i));
                    if let Some(record) = record
                        && record.object_id != 0
                        && let Some(target) = self
                            .map
                            .items
                            .iter()
                            .find(|t| t.shown && t.id == record.object_id)
                        && target.system != 0
                    {
                        jump = true;
                    }
                }
                4 => {
                    if let Some(under) = self.map.item_at(map_pos, true)
                        && self.view_mode != 0
                        && self.map.items[under].system != 0
                    {
                        info = true;
                        jump = true;
                    }
                }
                0 | 1 => {
                    info = true;
                    if self.view_mode != 0 && it.system != 0 {
                        jump = true;
                    }
                }
                _ => {}
            }
            if matches!(it.kind, 3 | 4)
                && let Some(under) = self.map.item_at(map_pos, true)
                && self.map.items[under].kind == 0
            {
                info = true;
            }
        }
        if self.view_mode == 0 && !info {
            return;
        }
        let mut zone_hit = false;
        if !info {
            let inv = 1.0 / f64::from(self.map.system_scale);
            let at = [
                (f64::from(map_pos[0]) * inv) as f32,
                (f64::from(map_pos[1]) * inv) as f32,
                (inv * f64::from(map_pos[2])) as f32,
            ];
            if self.input.zones.as_deref().is_some_and(|z| {
                z.zone_at(at, false, true, false, &self.input.zone_visits)
                    .is_some()
            }) {
                info = true;
                zone_hit = true;
            }
        }
        self.click_map_pos = map_pos;
        self.click_ray_pos = ray_pos;
        self.click_v = frac_v;
        self.click_u = u;
        self.object_tools_shown = true;
        hide(ui, c.option_bridge, false);
        let attach = c
            .option_bridge
            .and_then(|b| ui.win_control(b))
            .map_or(Vector::ZERO, |w| w.attach_position);
        let bridge = v(
            (f64::from(ray_pos[0]) + f64::from(attach.x)) as f32,
            (f64::from(ray_pos[1]) + f64::from(attach.y)) as f32,
            (f64::from(ray_pos[2]) + f64::from(attach.z)) as f32,
        );
        prop(ui, c.option_bridge, Property::Offset(bridge));
        let zoom = if self.view_mode == 2 {
            c.out_zoom
        } else {
            c.in_zoom
        };
        hide(ui, zoom, jump);
        let max_id = self
            .input
            .waypoints
            .iter()
            .map(|w| w.auto_id)
            .fold(0, i32::max);
        let waypoints_full = max_id >= 0x63;
        let mut select = false;
        let mut hide_clear = true;
        if info || waypoint_end {
            select = !(self.view_mode == 0 || self.input.docked)
                && self.current_system == self.input.player_system;
            let it = item.map(|i| &self.map.items[i]);
            if waypoint_end {
                if it.is_some_and(|it| it.variant != 1) {
                    select = false;
                }
                if self.view_mode != 0 {
                    hide_clear = false;
                }
            } else if self.view_mode == 1
                && let Some(it) = it
                && f64::from(self.map.system_scale) * f64::from(it.size)
                    < f64::from(SELECT_MIN_SIZE)
            {
                select = false;
            }
        }
        hide(ui, c.clear_waypoint, hide_clear);
        hide(ui, c.info, !info);
        let best_path_locked = self.input.best_path_count() > 0 && self.input.best_path_has_text();
        if zone_hit {
            select = false;
            info = false;
        }
        let (mut hide_set, mut hide_best) = (false, false);
        if waypoints_full
            || waypoint_end
            || self.view_mode == 0
            || waypoint_marker
            || best_path_locked
        {
            hide_set = true;
            hide_best = true;
        } else if info {
            hide_set = true;
        }
        hide(ui, c.set_waypoint, hide_set);
        hide(ui, c.best_path, hide_best);
        hide(ui, c.jump_gate, !jump);
        hide(ui, c.select_object, !select);
        ui.services.play_or_rewind_ui_sound_slot(9);
    }

    /// `Update`'s tools close (squared distance of the ray point from the
    /// click over 0.005) and drag (a press arms it; with the left button
    /// held and no transition it starts past 4 pixels and pans the map).
    /// True when the items need placing again.
    fn follow_cursor(&mut self, ui: &mut Ui, id: NodeId) -> bool {
        if self.object_tools_shown
            && let Some(ray) = self.cursor_ray_point(ui, id)
        {
            let dx = (f64::from(ray[0]) - f64::from(self.click_ray_pos[0])) as f32;
            let dy = (f64::from(ray[1]) - f64::from(self.click_ray_pos[1])) as f32;
            if f64::from(dy) * f64::from(dy) + f64::from(dx) * f64::from(dx)
                > f64::from(TOOLS_CLOSE_DIST2)
            {
                self.hide_object_tools(ui);
            }
        }
        if !self.mouse_down {
            return false;
        }
        let (mx, my) = ui.cursor;
        if !self.transition && ui.services.mouse_buttons() & 1 != 0 {
            if !self.dragging && (self.drag_mouse.1 - my).abs() + (self.drag_mouse.0 - mx).abs() > 4
            {
                self.dragging = true;
            }
        } else {
            self.mouse_down = false;
            self.dragging = false;
        }
        if !self.dragging {
            return false;
        }
        self.map
            .drag(mx - self.drag_mouse.0, self.drag_mouse.1 - my);
        self.map.set_map_mesh_transform(self.view_mode, 1.0);
        self.drag_mouse = (mx, my);
        self.place_grid_labels(ui);
        true
    }

    /// `SetProperty`'s zoom buttons (`nn_navmap_input.cpp:500`), the tools
    /// hidden: from the universe into the clicked star's system (sound 8);
    /// in a system a zoom on the click; zoomed in (and not dragging) back
    /// out to the whole system over 1.5 s (sound 7).
    fn zoom_button(&mut self, ui: &mut Ui) {
        self.hide_object_tools(ui);
        if self.view_mode == 0 {
            let Some(index) = self.map.item_at(self.click_map_pos, false) else {
                return;
            };
            let item = &self.map.items[index];
            if item.kind != 0 && item.kind != 1 {
                return;
            }
            self.current_system = item.system;
            self.start_view_switch(ui, 1);
            return;
        }
        if self.view_mode == 1 {
            self.zoom_to_click(ui, self.click_u, self.click_v);
            return;
        }
        if self.view_mode != 2 || self.dragging {
            return;
        }
        self.hide_object_tools(ui);
        self.map.zoom_out();
        self.transition = true;
        ui.hide_tooltip();
        ui.services.play_or_rewind_ui_sound_slot(7);
    }

    /// `SetProperty`'s jump gate button (`nn_navmap_input.cpp:442`), the
    /// tools hidden, in a system: the system the clicked item leads to (a
    /// star's own, a waypoint's target object's, the star under a
    /// best-path stop) becomes the pending one.
    fn jump_gate_button(&mut self, ui: &mut Ui) {
        self.hide_object_tools(ui);
        if !matches!(self.view_mode, 1 | 2) {
            return;
        }
        let Some(index) = self.map.item_at(self.click_map_pos, false) else {
            return;
        };
        let item = &self.map.items[index];
        if item.kind == 0 && item.system != 0 {
            self.pending_system = Some(item.system);
            return;
        }
        if item.kind == 3 {
            let record = usize::try_from(item.ordinal - 1)
                .ok()
                .and_then(|i| self.input.waypoints.get(i));
            if let Some(record) = record
                && record.object_id != 0
                && let Some(target) = self
                    .map
                    .items
                    .iter()
                    .find(|t| t.shown && t.id == record.object_id)
            {
                if target.system != 0 {
                    self.pending_system = Some(target.system);
                }
                return;
            }
        }
        if item.kind != 4 {
            return;
        }
        if let Some(under) = self.map.item_at(self.click_map_pos, true) {
            let under = &self.map.items[under];
            if under.kind == 0 && under.system != 0 {
                self.pending_system = Some(under.system);
            }
        }
    }

    /// `SetProperty`'s objective rows (`nn_navmap_input.cpp:541`): the
    /// system of the clicked row's best-path stop or waypoint becomes the
    /// pending one.
    fn objective_row(&mut self, row: usize) {
        let index = self.objective_first_row + i32::try_from(row).unwrap_or(0);
        if self.best_path_objectives {
            let system = usize::try_from(index)
                .ok()
                .and_then(|i| self.input.route_systems.get(i))
                .copied()
                .unwrap_or(0);
            self.pending_system = (system != 0).then_some(system);
            return;
        }
        if let Some(waypoint) = usize::try_from(index)
            .ok()
            .and_then(|i| self.input.waypoints.get(i))
        {
            self.pending_system = Some(waypoint.system);
        }
    }

    /// The visit map's flags of an item's id: a system object's or a
    /// system's (`GetPlayerVisitFlags`).
    fn visit_flags(&self, id: u32) -> u8 {
        let objects = self
            .input
            .system
            .as_ref()
            .and_then(|s| s.objects.iter().position(|o| o.id == id))
            .and_then(|i| self.input.object_visits.get(i).copied());
        let systems = || {
            self.input
                .universe
                .as_ref()
                .and_then(|u| u.systems.iter().position(|s| s.id == id))
                .and_then(|i| self.input.universe_visits.get(i).copied())
        };
        objects.or_else(systems).unwrap_or(0)
    }

    /// `ObjectBaseId`: the base of the open system's object `id`, 0 for
    /// none.
    fn object_base_id(&self, id: u32) -> u32 {
        self.input
            .system
            .as_ref()
            .and_then(|s| s.objects.iter().find(|o| o.id == id))
            .map_or(0, |o| o.base)
    }

    /// `ShowItemInfoCard`: the item's visit bits and shown flag from the
    /// visit map, then its card (its name, its info, the visit bits and
    /// its base).
    fn show_item_info_card(&mut self, ui: &mut Ui, id: NodeId, index: usize) {
        let flags = self.visit_flags(self.map.items[index].id);
        let item = &mut self.map.items[index];
        if item.id != 0 {
            item.visit |= flags;
            item.shown = item.visit & 1 != 0;
        }
        let (name, info, visit, object) =
            (item.strid_name, item.ids_info, flags | item.visit, item.id);
        let base = self.object_base_id(object);
        self.show_info_card(ui, id, name, info, visit, base);
    }

    /// `ShowInfoCard` (`nn_navmap_input.cpp`): nothing without a name and
    /// an info. The card shows with its close button in filter mode 6
    /// (the mode before kept), the faction labels and the object tools
    /// hidden; its text is built at once, or once the client has drawn
    /// the base's goods the infocard map asks for.
    fn show_info_card(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        ids_name: i32,
        ids_info: i32,
        visit: u8,
        base_id: u32,
    ) {
        if ids_name == 0 && ids_info == 0 {
            return;
        }
        let wanted = self
            .input
            .infocard_map
            .as_ref()
            .and_then(|m| m.get(&ids_info.cast_unsigned()))
            .filter(|_| ids_info != 0 && base_id != 0)
            .map(|e| super::help::GoodsWanted::of(e, visit))
            .unwrap_or_default();
        if wanted.any() {
            self.info_pending = Some((ids_name, ids_info, visit, base_id));
            ui.request(crate::client::ClientRequest::NavMapInfoGoods {
                window: id,
                base_id,
                wanted,
            });
        } else {
            self.info_pending = None;
            self.fill_info_card(ui, ids_name, ids_info, visit, &[]);
        }
        let c = self.c.clone();
        for control in [c.info_card, c.close_infocard_button, c.close_infocard_text] {
            if let Some(n) = control.and_then(|i| ui.node_mut(i)) {
                n.flags |= 3;
            }
        }
        self.filter_mode_before_info_card = self.statics.filter_mode;
        self.set_filter_mode(ui, 6);
        for label in c.faction_labels {
            hide(ui, label, true);
        }
        self.hide_object_tools(ui);
    }

    /// `ShowInfoCard`'s text: the name in capitals and a line break in
    /// style 0xf64, then style 0x9ca4, the info and, from the infocard
    /// map, the base's goods and the extra infocard (visit bit 1).
    fn fill_info_card(
        &self,
        ui: &mut Ui,
        ids_name: i32,
        ids_info: i32,
        visit: u8,
        goods: &[super::help::GoodsSection],
    ) {
        let mut card = RenderDisplayList::new();
        card.push(RdlNode::Style(INFO_TITLE_STYLE));
        let catalogs = ui.catalogs.clone();
        if ids_name != 0 {
            let mut name = char_upper(&ids_text(
                catalogs.as_deref(),
                ids_name.cast_unsigned(),
                SCRATCH_CAPACITY,
            ));
            name.push(u16::from(b'\n'));
            append_text_maybe_markup(&mut card, &name, false);
        }
        card.push(RdlNode::Style(super::help::CARD_STYLE));
        if ids_info != 0 {
            if let Some(c) = catalogs.as_deref() {
                let _ = neuron_client::text::rdl::load_ids(&mut card, c, ids_info.cast_unsigned());
            }
            let entry = self
                .input
                .infocard_map
                .as_ref()
                .and_then(|m| m.get(&ids_info.cast_unsigned()))
                .copied();
            if let Some(entry) = entry {
                super::help::NnHelp::append_goods(ui, &mut card, goods);
                if visit & super::help::VISIT_EXTRA != 0 && entry.extra_ids != 0 {
                    let paragraph: Vec<u16> = super::help::EMPTY_PARAGRAPH.encode_utf16().collect();
                    append_text_maybe_markup(&mut card, &paragraph, false);
                    if let Some(c) = catalogs.as_deref() {
                        let _ = neuron_client::text::rdl::load_ids(
                            &mut card,
                            c,
                            entry.extra_ids.cast_unsigned(),
                        );
                    }
                }
            }
        }
        if let Some(info) = self.c.info_card {
            ui.with_widget(info, (), |w, ui| {
                if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                    r.clear_content();
                    r.append_content(&card);
                    r.base.set_scroll_origin(ui, 0, 0);
                }
            });
        }
    }

    /// `SetProperty`'s info tool: the item at the click (markers left
    /// out), else the zone there.
    fn info_button(&mut self, ui: &mut Ui, id: NodeId) {
        if let Some(index) = self.map.item_at(self.click_map_pos, true) {
            self.show_item_info_card(ui, id, index);
            return;
        }
        let _ = self.show_zone_info_card(ui, id);
    }

    /// `ShowZoneInfoCard`: the zone with an infocard the player knows at
    /// the last click (in system units), its card (its name, its info,
    /// the visit map's flags joined to its own, no base); false for none.
    fn show_zone_info_card(&mut self, ui: &mut Ui, id: NodeId) -> bool {
        let inv = 1.0 / f64::from(self.map.system_scale);
        let c = self.click_map_pos;
        let at = [
            (inv * f64::from(c[0])) as f32,
            (inv * f64::from(c[1])) as f32,
            (inv * f64::from(c[2])) as f32,
        ];
        let Some(zones) = self.input.zones.clone() else {
            return false;
        };
        let Some(index) = zones.zone_at(at, false, true, false, &self.input.zone_visits) else {
            return false;
        };
        let zone = &zones.zones[index];
        let visit = self.input.zone_visits.get(index).copied().unwrap_or(0) | zone.visit;
        self.show_info_card(ui, id, zone.ids_name, zone.ids_info, visit, 0);
        true
    }

    /// `Update`'s hover tip (`nn_navmap_update.cpp:1515`): unless the
    /// tooltip was fed this frame or the legend, info card or base list
    /// shows, the name of the item under the cursor, keyed by the item, at
    /// the mouse ray dropped by 0.03 (where the tip already is when it
    /// shows the same name); none without a name. In a system without an
    /// item there, the smallest named zone the player knows under the
    /// cursor, keyed by the zone; before the zones, a member of the
    /// player's group, by name.
    fn hover_tip(&mut self, ui: &mut Ui, id: NodeId) {
        use neuron_client::ui::controls::tooltip::ToolTip;
        use neuron_client::ui::services::{HoverKey, ToolTipHover};
        let tip = ui.tooltip.and_then(|t| ui.widget::<ToolTip>(t));
        if tip.is_some_and(|t| t.fed_this_frame) || matches!(self.statics.filter_mode, 4 | 6 | 7) {
            return;
        }
        let camera = ui.camera;
        let Some(pos) = self
            .map
            .map_point_under_cursor(&camera, ui.cursor, self.view_mode)
        else {
            return;
        };
        let mut caption = None;
        let (ids, part) = if let Some(index) = self.map.item_at(pos, false) {
            (
                self.map.items[index].strid_name,
                u32::try_from(index).unwrap_or(u32::MAX),
            )
        } else if let Some(member) = (self.view_mode != 0)
            .then(|| self.map.group_member_at(pos))
            .flatten()
        {
            if member.name.is_none() {
                return;
            }
            caption.clone_from(&member.name);
            (0, GROUP_KEY | (member.vibe.cast_unsigned() & 0x3fff_ffff))
        } else if self.view_mode != 0 {
            // Map units back to system units (the inverse scale a float).
            let inv = (1.0 / f64::from(self.map.system_scale)) as f32;
            let at = [
                (f64::from(pos[0]) * f64::from(inv)) as f32,
                (f64::from(inv) * f64::from(pos[1])) as f32,
                (f64::from(inv) * f64::from(pos[2])) as f32,
            ];
            let Some(zones) = self.input.zones.as_deref() else {
                return;
            };
            let Some(zone) = zones.zone_at(at, true, false, false, &self.input.zone_visits) else {
                return;
            };
            (
                zones.zones[zone].ids_name,
                ZONE_KEY | u32::try_from(zone).unwrap_or(0),
            )
        } else {
            return;
        };
        let mut record = ToolTipHover::default();
        record.reset();
        record.ids_alt = ids;
        record.caption = caption;
        record.key = HoverKey::Part(id, part);
        let ray = ui.mouse_ray();
        record.world_pos = v(
            ray.x,
            (f64::from(ray.y) - f64::from(HOVER_DROP)) as f32,
            ray.z,
        );
        record.half_extents = Vector::ZERO;
        record.live = true;
        if record.ids_alt == 0 && record.caption.is_none() {
            return;
        }
        if let Some(current) = ui
            .tooltip
            .and_then(|t| ui.widget::<ToolTip>(t))
            .map(ToolTip::read_hover)
            && current.ids_alt == record.ids_alt
        {
            record.world_pos = current.world_pos;
        }
        ui.feed_tooltip_hover(&record);
    }

    /// `SetProperty`'s select tool (`nn_navmap_input.cpp:411`), the tools
    /// hidden, in a system: the first waypoint's or best-path stop's
    /// marker selects it on the HUD's waypoint (another marker nothing);
    /// any other item is targeted (the select-target command 0x1c).
    fn select_object_button(&mut self, ui: &mut Ui) {
        self.hide_object_tools(ui);
        if !matches!(self.view_mode, 1 | 2) {
            return;
        }
        let Some(index) = self.map.item_at(self.click_map_pos, false) else {
            return;
        };
        let item = &self.map.items[index];
        match item.kind {
            3 | 4 => {
                if item.variant == 1 {
                    self.pending_waypoints.push((item.kind == 3, 0));
                }
            }
            _ => self.pending_select = Some(item.id),
        }
    }

    /// `RefreshBaseList`: the fifteen rows from the first row, shown with
    /// their base and system names or hidden past the end; the scroll bar
    /// only past fifteen rows (its range the extra rows plus 2).
    fn refresh_base_list(&mut self, ui: &mut Ui) {
        let c = self.c.clone();
        let empty = NavMapBaseList::default();
        let list = self.base_list.as_ref().unwrap_or(&empty);
        let count = i32::try_from(list.entries.len()).unwrap_or(i32::MAX);
        for row in 0..15 {
            let index = self.base_list_first_row + i32::try_from(row).unwrap_or(0);
            let (base, system) = (c.base_texts[row], c.base_system_texts[row]);
            let Some(entry) = usize::try_from(index)
                .ok()
                .filter(|_| index < count)
                .and_then(|i| list.entries.get(i))
            else {
                for control in [base, system] {
                    if let Some(n) = control.and_then(|i| ui.node_mut(i)) {
                        n.flags &= 0xfc;
                    }
                }
                continue;
            };
            for control in [base, system] {
                if let Some(n) = control.and_then(|i| ui.node_mut(i)) {
                    n.flags |= 3;
                }
            }
            prop(
                ui,
                base,
                Property::SetText(Some(&list.base_names[entry.base_index])),
            );
            prop(
                ui,
                system,
                Property::SetText(Some(&list.system_names[entry.system_index])),
            );
        }
        let extra = count - 15;
        if extra <= 0 {
            prop(ui, c.base_list_scroll, Property::Inactive(true));
            if let Some(n) = c.base_list_scroll.and_then(|i| ui.node_mut(i)) {
                n.flags &= 0xfd;
            }
            return;
        }
        prop(ui, c.base_list_scroll, Property::Inactive(false));
        if let Some(n) = c.base_list_scroll.and_then(|i| ui.node_mut(i)) {
            n.flags |= 2;
        }
        prop(ui, c.base_list_scroll, Property::ScrollRange(0, extra + 2));
    }

    /// `Draw`'s colours of the base list (`nn_navmap_draw.cpp:966-1065`): a
    /// shown row idle, or the pulse with the cursor on its base or its
    /// system; the sorted column's title amber, the other idle or the pulse
    /// under the cursor.
    fn colour_base_list(&self, ui: &mut Ui) {
        let ray = cursor_ray_inline(ui);
        let hit = |ui: &mut Ui, node: NodeId| {
            ui.with_widget(node, false, |w, ui| w.hit_test(ui, node, ray))
        };
        let c = &self.c;
        for (base, system) in c.base_texts.into_iter().zip(c.base_system_texts) {
            let (Some(b), Some(s)) = (base, system) else {
                continue;
            };
            if !shown(ui, base) || !shown(ui, system) {
                continue;
            }
            let colour = if hit(ui, b) || hit(ui, s) {
                ui.pulse.blend()
            } else {
                palette::IDLE
            };
            for control in [base, system] {
                prop(ui, control, Property::Colour(colour.to_le_bytes(), true));
            }
        }
        for (title, sorted) in [
            (c.base_title, self.base_list_by_base),
            (c.system_title, !self.base_list_by_base),
        ] {
            let Some(t) = title.filter(|_| shown(ui, title)) else {
                continue;
            };
            let colour = if sorted {
                palette::AMBER
            } else if hit(ui, t) {
                ui.pulse.blend()
            } else {
                palette::IDLE
            };
            prop(ui, title, Property::Colour(colour.to_le_bytes(), true));
        }
    }

    /// `SetProperty`'s base list filter: the list built (asked of the
    /// client once; its rows show when it comes), shown, filter mode 7.
    fn base_list_filter(&mut self, ui: &mut Ui, id: NodeId) {
        if !self.base_list_asked {
            self.base_list_asked = true;
            ui.request(crate::client::ClientRequest::NavMapBaseList(id));
        }
        self.refresh_base_list(ui);
        self.set_filter_mode(ui, 7);
    }

    /// `SetProperty`'s base row (`nn_navmap_input.cpp:558`): the physical
    /// filter, the row's system open with its name, and a zoom on the base
    /// once its items are built (the reference zooms at once; here the
    /// system's objects may come from the client a frame later).
    fn base_row(&mut self, ui: &mut Ui, row: usize) {
        let index = self.base_list_first_row + i32::try_from(row).unwrap_or(0);
        let Some(entry) = self
            .base_list
            .as_ref()
            .and_then(|l| usize::try_from(index).ok().and_then(|i| l.entries.get(i)))
            .copied()
        else {
            return;
        };
        self.set_filter_mode(ui, 0);
        self.current_system = entry.system;
        self.show_system_name(ui, entry.system);
        self.map.zoom_scale = 1.0;
        self.view_switch = false;
        self.transition = false;
        self.requested_pos = Some(entry.pos);
        self.enter_system_view(ui);
    }

    /// `RefreshMissionZones` (`nn_navmap_panels.cpp:515`): the shading
    /// recounted, the zone ids of every best-path record's 'Z' tokens; in a
    /// system view out of a transition the mission filter shows only with
    /// zones, and the mission mode falls back to the physical one without.
    fn refresh_mission_zones(&mut self, ui: &mut Ui) {
        use game_sim::protocol::fmtstr::{FmtValue, TAG_ZONE_ID};
        self.map.force_shade_recheck();
        self.mission_zone_ids = self
            .input
            .route
            .as_ref()
            .map(|r| {
                r.waypoints
                    .iter()
                    .flat_map(|w| w.marker.values.iter())
                    .filter_map(|v| match v {
                        FmtValue::Value { tag, value, .. } if *tag == TAG_ZONE_ID => Some(*value),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        if self.view_mode != 0 && !self.transition {
            let none = self.mission_zone_ids.is_empty();
            hide(ui, self.c.mission_filter, none);
            if none && self.statics.filter_mode == 3 {
                self.set_filter_mode(ui, 0);
            }
        }
    }

    /// `RefreshWaypointButtons`: "clear all" hidden without a waypoint or
    /// while the objectives follow the best path, then the objectives
    /// again (the jump links are the universe view's, and the tools work
    /// in a system).
    fn refresh_waypoint_buttons(&mut self, ui: &mut Ui) {
        let hide_all = self.input.waypoints.is_empty() || self.best_path_objectives;
        hide(ui, self.c.clear_all_button, hide_all);
        hide(ui, self.c.clear_all_text, hide_all);
        self.refresh_objectives(ui);
        // `BuildJumpLinks`, which the universe view alone has.
        if self.view_mode == 0
            && let Some(universe) = self.input.universe.clone()
        {
            let on_path = self.link_ends();
            self.map
                .build_jump_links(&universe, &self.input.universe_visits, &on_path);
        }
    }

    /// The clicked item's place for a waypoint or a route (an item that is
    /// not a marker moves the click onto it), with its id.
    fn click_target(&mut self) -> u32 {
        if let Some(index) = self.map.item_at(self.click_map_pos, false) {
            let item = &self.map.items[index];
            if item.kind != 3 && item.kind != 4 {
                self.click_map_pos = item.position;
                return item.id;
            }
        }
        0
    }

    /// `SetProperty`'s set-waypoint tool (`nn_navmap_input.cpp:230`):
    /// nothing while the best path shows its text; else a waypoint at the
    /// clicked item or point of the open system (the client's list, and
    /// the map's copy at once, as the reference's list is the map's),
    /// sound 10, the tools hidden, the objectives on the waypoints.
    fn set_waypoint_button(&mut self, ui: &mut Ui) {
        if self.input.best_path_has_text() {
            return;
        }
        let _ = self.click_target();
        let inv = 1.0 / f64::from(self.map.system_scale);
        let c = self.click_map_pos;
        let pos = Vector::new(
            (f64::from(c[0]) * inv) as f32,
            (f64::from(c[1]) * inv) as f32,
            (f64::from(c[2]) * inv) as f32,
        );
        let system = self.current_system;
        ui.request(crate::client::ClientRequest::NavMapAddWaypoint { pos, system });
        let max_id = self
            .input
            .waypoints
            .iter()
            .map(|w| w.auto_id)
            .fold(0, i32::max);
        if self.input.waypoints.len() < crate::best_path::MAX_PLAYER_WAYPOINTS
            && usize::try_from(max_id).is_ok_and(|m| m < crate::best_path::MAX_PLAYER_WAYPOINTS)
        {
            let system_name_ids = if system == self.input.player_system {
                Some(self.input.player_system_name_ids)
            } else {
                self.input
                    .universe
                    .as_ref()
                    .and_then(|u| u.system(system))
                    .map(|s| s.strid_name)
            };
            self.input.waypoints.push(NavMapWaypoint {
                auto_id: max_id + 1,
                position: pos,
                system,
                system_name_ids,
                object_id: 0,
            });
        }
        ui.services.play_or_rewind_ui_sound_slot(10);
        self.hide_object_tools(ui);
        if self.best_path_objectives {
            self.best_path_objectives = false;
            self.objective_first_row = 0;
        }
        self.refresh_waypoint_buttons(ui);
    }

    /// `SetProperty`'s best-path tool (`nn_navmap_input.cpp:259`): a route
    /// asked of the server from the player (at the player's system's
    /// scale) to the clicked item (its id the tag) or point; sound 10, the
    /// tools hidden.
    fn best_path_button(&mut self, ui: &mut Ui) {
        let tag = self.click_target();
        let saved = self.map.system_scale;
        let player_scale = self.input.player_system_nav_map_scale.unwrap_or(1.0);
        self.map.system_scale = player_scale;
        let (player_pos, _) = self.map.player_map_position(&self.input.place);
        self.map.system_scale = saved;
        let inv_saved = 1.0 / f64::from(saved);
        let c = self.click_map_pos;
        let to = Vector::new(
            (inv_saved * f64::from(c[0])) as f32,
            (inv_saved * f64::from(c[1])) as f32,
            (inv_saved * f64::from(c[2])) as f32,
        );
        let inv_player = 1.0 / f64::from(player_scale);
        let from = Vector::new(
            (f64::from(player_pos[0]) * inv_player) as f32,
            (f64::from(player_pos[1]) * inv_player) as f32,
            (f64::from(player_pos[2]) * inv_player) as f32,
        );
        ui.request(crate::client::ClientRequest::NavMapRequestBestPath {
            from,
            to,
            tag,
            system: self.current_system,
            player_system: self.input.player_system,
        });
        ui.services.play_or_rewind_ui_sound_slot(10);
        self.hide_object_tools(ui);
        self.refresh_waypoint_buttons(ui);
    }

    /// `SetProperty`'s clear-waypoint tool (`nn_navmap_input.cpp:299`):
    /// the clicked waypoint marker's waypoint removed (the first row back
    /// to 0 when it was at or above it) with sound 10; the tools hidden,
    /// the objectives on the best path once no waypoint is left.
    fn clear_waypoint_button(&mut self, ui: &mut Ui) {
        if let Some(item) = self.map.item_at(self.click_map_pos, false)
            && self.map.items[item].kind == 3
        {
            let count = self.input.waypoints.len();
            if let Some(slot) = (0..count)
                .find(|&i| self.map.waypoint_items.get(i).copied().flatten() == Some(item))
            {
                let index = i32::try_from(slot).unwrap_or(i32::MAX);
                if index <= self.objective_first_row {
                    self.objective_first_row = 0;
                }
                ui.request(crate::client::ClientRequest::NavMapRemoveWaypoint(index));
                self.input.waypoints.remove(slot);
                ui.services.play_or_rewind_ui_sound_slot(10);
            }
        }
        self.hide_object_tools(ui);
        if self.input.waypoints.is_empty() {
            self.best_path_objectives = true;
        }
        self.refresh_waypoint_buttons(ui);
    }

    /// `SetProperty`'s "clear all" button: the objectives on the best
    /// path, every waypoint removed.
    fn clear_all_waypoints(&mut self, ui: &mut Ui) {
        self.best_path_objectives = true;
        ui.request(crate::client::ClientRequest::NavMapResetWaypoints);
        self.input.waypoints.clear();
        self.refresh_waypoint_buttons(ui);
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

    /// `RefreshMissionInfo` (`nn_navmap_panels.cpp:229-280`): without a
    /// route (`G_BestPaths` empty) no abort button and a blank title and
    /// text; with one, the route's title and text, and the abort button
    /// unless the route's kind is 7 or 8.
    fn refresh_mission_info(&mut self, ui: &mut Ui) {
        let c = self.c.clone();
        let Some(route) = self.input.route.clone() else {
            hide(ui, c.abort_button, true);
            hide(ui, c.abort_text, true);
            let blank = wide(" ");
            prop(ui, c.info_title, Property::SetText(Some(&blank)));
            if let Some(n) = c.info_text.and_then(|i| ui.node_mut(i)) {
                n.flags &= 0xfd;
            }
            set_info_text(ui, c.info_text, &blank);
            return;
        };
        let title = fmt_sprintf(ui, &route.title, SCRATCH_CAPACITY);
        prop(ui, c.info_title, Property::SetText(Some(&title)));
        let text = fmt_sprintf(ui, &route.text, SCRATCH_CAPACITY);
        if let Some(n) = c.info_text.and_then(|i| ui.node_mut(i)) {
            n.flags |= 2;
        }
        set_info_text(ui, c.info_text, &text);
        let hide_abort = matches!(route.field_50, 7 | 8);
        hide(ui, c.abort_button, hide_abort);
        hide(ui, c.abort_text, hide_abort);
    }

    /// `AskAbortMission` (`nn_navmap_input.cpp:1061-1092`): the abort
    /// button goes; with a route its title and the question replace the
    /// info text, with "yes" and "no".
    fn ask_abort_mission(&mut self, ui: &mut Ui) {
        let c = self.c.clone();
        hide(ui, c.abort_button, true);
        hide(ui, c.abort_text, true);
        let Some(route) = self.input.route.as_ref() else {
            return;
        };
        let mut text = fmt_sprintf(ui, &route.title, SCRATCH_CAPACITY);
        text.push(u16::from(b'\n'));
        let question = if self.input.multiplayer {
            IDS_ABORT_QUESTION_MULTIPLAYER
        } else {
            IDS_ABORT_QUESTION
        };
        if let Some(catalogs) = ui.catalogs.as_deref() {
            let mut buffer = vec![0u16; SCRATCH_CAPACITY];
            let n = catalogs.string_with_card_fallback_into(question, &mut buffer);
            text.extend(buffer[..n].iter().take_while(|&&u| u != 0));
        }
        if let Some(n) = c.info_text.and_then(|i| ui.node_mut(i)) {
            n.flags |= 2;
        }
        set_info_text(ui, c.info_text, &text);
        self.hide_abort_answers(ui, false);
    }

    /// The abort question's "yes" and "no", hidden or shown.
    fn hide_abort_answers(&self, ui: &mut Ui, hidden: bool) {
        for control in [
            self.c.abort_yes_button,
            self.c.abort_yes_text,
            self.c.abort_no_button,
            self.c.abort_no_text,
        ] {
            hide(ui, control, hidden);
        }
    }

    /// `ConfirmAbortMission` (`nn_navmap_input.cpp:1094-1135`): the
    /// question and the objective rows blanked; then, with a route of a
    /// kind other than 7 and 8, the server and the story star hear of the
    /// abort and the map goes, as its continue button does in the briefing
    /// and as its close button does elsewhere.
    fn confirm_abort_mission(&mut self, ui: &mut Ui, id: NodeId) {
        let c = self.c.clone();
        self.hide_abort_answers(ui, true);
        set_info_text(ui, c.info_text, &[]);
        if let Some(n) = c.info_text.and_then(|i| ui.node_mut(i)) {
            n.flags &= 0xfd;
        }
        for text in c.objective_texts {
            prop(ui, text, Property::SetText(Some(&[])));
        }
        prop(ui, c.objective_scroll, Property::Inactive(true));
        let Some(kind) = self.input.route.as_ref().map(|r| r.field_50) else {
            return;
        };
        if matches!(kind, 7 | 8) {
            return;
        }
        ui.request(crate::client::ClientRequest::NavMapAbortMission(u32::from(
            kind,
        )));
        if self.input.briefing {
            self.continue_briefing(ui, id);
        } else {
            ui.lend(id, self, super::main_button::on_modal_open);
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
                if !self.mission_zone_ids.is_empty()
                    && let Some(n) = c.mission_filter.and_then(|i| ui.node_mut(i))
                {
                    n.flags |= 3;
                }
            }
        }
        self.statics.filter_mode = mode;
        self.keep_statics();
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

    /// `InitialShow`: the map's resources, the system view of the requested
    /// system (`G_NavMapRequestedSystem`, consumed) or else the player's,
    /// and its name, the filter row hidden,
    /// then the update.
    fn initial_show(&mut self, ui: &mut Ui, id: NodeId) {
        if self.initial_show_done {
            return;
        }
        self.initial_show_done = true;
        self.map.load_resources(ui);
        let c = self.c.clone();
        if self.view_mode != 0 {
            // The requested system (consumed: the client hears which system
            // the map shows), else the player's.
            let (name_ids, hidden) = if let Some((system, info)) = self.input.requested {
                self.current_system = system;
                self.requested_pos = self.input.requested_pos;
                (info.name_ids, info.hidden)
            } else {
                self.current_system = self.input.player_system;
                (
                    self.input.player_system_name_ids,
                    self.input.player_system_hidden,
                )
            };
            ui.request(crate::client::ClientRequest::NavMapShows(
                self.current_system,
            ));
            self.drawn_once = false;
            self.system_view_pending = true;
            if self.current_system == 0 || hidden {
                prop(
                    ui,
                    c.system_name,
                    Property::Other(0x1e, IDS_HIDDEN_SYSTEM as usize, 0),
                );
            } else {
                let catalogs = ui.catalogs.clone();
                let name = ids_text(catalogs.as_deref(), name_ids.cast_unsigned(), 0x1000);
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
            self.slide_side_panels(ui, any);
        }
    }

    /// `SlideSidePanels(open)`: sound 5, and the two side windows
    /// and every panel control between its off-screen place and its own.
    fn slide_side_panels(&mut self, ui: &mut Ui, open: bool) {
        if open == self.side_panels_open {
            return;
        }
        ui.services.play_or_rewind_ui_sound_slot(5);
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
    /// `NeuroNetNavMap::HitTest`: `WinControl`'s and, while the side panels
    /// are open, a box over each of them.
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        if base::hit_test(ui, id, &self.control, ray) {
            return true;
        }
        if !self.side_panels_open {
            return false;
        }
        let mesh = self.control.mesh.as_ref();
        let transform = mesh.map_or(Transform::IDENTITY, |m| m.transform());
        [0.54, -0.536].into_iter().any(|x| {
            let mut panel = transform;
            panel.translation.x = fadd(panel.translation.x, x);
            ray_hits_box(v(0.19, 0.28, 0.0), &panel, ray)
        })
    }
    /// `NeuroNetNavMap::SetPosition`: `WinControl::SetPosition`, then
    /// `Field_0x3c8`, the position moved by (0.2, -0.25), whose depth the
    /// labels take.
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
        self.map.label_depth = position.z;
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
        let briefing = self.input.briefing;
        ui.lend(id, self, |ui| made = Controls::create(ui, id, briefing));
        self.ask_for_group(ui);
        // The briefing's event 0xf (`RegisterEvent`).
        if briefing {
            ui.services.register_event(id, 0xf);
        }
        // The map's own pick box, set after the side panels.
        self.control.half_extents = v(0.35, 0.33, 0.0);
        self.c = made;
        let c = self.c.clone();
        // "Clear all waypoints" hides without waypoints or in best-path mode.
        let hide_clear_all = self.input.waypoint_count() == 0 || self.best_path_objectives;
        hide(ui, c.clear_all_button, hide_clear_all);
        hide(ui, c.clear_all_text, hide_clear_all);
        self.refresh_objectives(ui);
        // BuildJumpLinks: the universe view's only.
        self.hide_object_tools(ui);
        self.refresh_mission_info(ui);
        self.refresh_objectives(ui);
        // A best path forces the mission filter; the info-card modes do not
        // survive a reopen.
        if self.input.best_path_count() > 0 {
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
        // The map no longer shows a system: the client's objects go back to
        // the player's system.
        if self.initial_show_done && self.view_mode != 0 {
            ui.request(crate::client::ClientRequest::NavMapShows(0));
        }
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: the map's items' (their labels' font pages),
    /// `Event::Handler`'s (the briefing's event) and `WinControl`'s.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        self.map.clear_items(ui);
        if self.input.briefing {
            ui.services.unregister_event(id, 0xf);
        }
        base::on_delete(ui, id, &mut self.control);
    }
    /// `NeuroNetNavMap::SetProperty` (`nn_navmap_input.cpp:126`): the
    /// objective rows' hover (0x2C, 0x2D), the two scroll bars (0x3E) and
    /// the clicks (0x26), none of them while the side panels slide.
    /// Nothing reaches `WinControl`'s.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::FromChild {
                msg: msg @ (0x2c | 0x2d),
                from,
                ..
            } => {
                let row = self.c.objectives.iter().position(|&o| o == Some(from));
                if row.is_some() {
                    if msg == 0x2c {
                        self.hovered_objective = row;
                    } else if self.hovered_objective == row {
                        self.hovered_objective = None;
                    }
                }
                0
            }
            Property::ScrollChanged(from, value) if self.c.objective_scroll == Some(from) => {
                self.objective_first_row = value;
                self.refresh_objectives(ui);
                1
            }
            Property::ScrollChanged(from, value) if self.c.base_list_scroll == Some(from) => {
                self.base_list_first_row = value;
                self.refresh_base_list(ui);
                1
            }
            // Nothing below while the side panels slide.
            Property::FromChild { msg: 0x26, .. } if self.mover.is_active() => 0,
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.continue_button == Some(from) => {
                self.continue_briefing(ui, id);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.close_button == Some(from) => {
                // The bar closes the window, which must be in its node.
                ui.lend(id, self, super::main_button::on_modal_open);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.label_button == Some(from) => {
                self.statics.show_labels = !self.statics.show_labels;
                self.keep_statics();
                let on = usize::from(self.statics.show_labels);
                prop(ui, self.c.label_button, Property::Other(0xc, on, 0));
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.universe_button == Some(from) => {
                if !self.transition {
                    self.start_view_switch(ui, 0);
                }
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.ship_button == Some(from) => {
                self.pending_system = Some(self.input.player_system);
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.in_zoom == Some(from) || self.c.out_zoom == Some(from) => {
                self.zoom_button(ui);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.jump_gate == Some(from) => {
                self.jump_gate_button(ui);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if [
                self.c.physical_filter,
                self.c.political_filter,
                self.c.patrol_filter,
                self.c.mission_filter,
                self.c.legend_filter,
                self.c.mineable_filter,
            ]
            .contains(&Some(from)) =>
            {
                let c = &self.c;
                let mode = if c.physical_filter == Some(from) {
                    0
                } else if c.political_filter == Some(from) {
                    1
                } else if c.patrol_filter == Some(from) {
                    2
                } else if c.mission_filter == Some(from) {
                    3
                } else if c.legend_filter == Some(from) {
                    4
                } else {
                    5
                };
                self.set_filter_mode(ui, mode);
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if [
                self.c.all_filter,
                self.c.hostile_filter,
                self.c.friendly_filter,
            ]
            .contains(&Some(from)) =>
            {
                // The zone filter, then the three check boxes.
                let c = self.c.clone();
                self.statics.zone_filter = if c.all_filter == Some(from) {
                    0
                } else if c.hostile_filter == Some(from) {
                    1
                } else {
                    2
                };
                self.keep_statics();
                let f = self.statics.zone_filter;
                prop(
                    ui,
                    c.all_filter,
                    Property::Other(0xc, usize::from(f == 0), 0),
                );
                prop(
                    ui,
                    c.hostile_filter,
                    Property::Other(0xc, usize::from(f == 1), 0),
                );
                prop(
                    ui,
                    c.friendly_filter,
                    Property::Other(0xc, usize::from(f == 2), 0),
                );
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.base_list_filter == Some(from) => {
                self.base_list_filter(ui, id);
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.base_title == Some(from) || self.c.system_title == Some(from) => {
                let by_base = self.c.base_title == Some(from);
                self.base_list_by_base = by_base;
                if let Some(list) = self.base_list.as_mut() {
                    sort_base_list(list, by_base);
                }
                self.refresh_base_list(ui);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.base_texts.contains(&Some(from))
                || self.c.base_system_texts.contains(&Some(from)) =>
            {
                if let Some(row) = (0..15).find(|&r| {
                    self.c.base_texts[r] == Some(from) || self.c.base_system_texts[r] == Some(from)
                }) {
                    self.base_row(ui, row);
                }
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.select_object == Some(from) => {
                self.select_object_button(ui);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.info == Some(from) => {
                self.info_button(ui, id);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.abort_button == Some(from) => {
                self.ask_abort_mission(ui);
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.abort_yes_button == Some(from) => {
                self.confirm_abort_mission(ui, id);
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.abort_no_button == Some(from) => {
                self.hide_abort_answers(ui, true);
                self.refresh_mission_info(ui);
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.close_infocard_button == Some(from) => {
                self.set_filter_mode(ui, self.filter_mode_before_info_card);
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.set_waypoint == Some(from) => {
                self.set_waypoint_button(ui);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.best_path == Some(from) => {
                self.best_path_button(ui);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.clear_waypoint == Some(from) => {
                self.clear_waypoint_button(ui);
                1
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.clear_all_button == Some(from) => {
                self.clear_all_waypoints(ui);
                0
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.c.objectives.contains(&Some(from)) => {
                if let Some(row) = self.c.objectives.iter().position(|&o| o == Some(from)) {
                    self.objective_row(row);
                }
                1
            }
            _ => 0,
        }
    }
    /// `NeuroNetNavMap::Update`: `Win3D`'s update, the slide, the side
    /// panels and the ship button (shown unless the player's own system is
    /// open or a transition runs); the system view built the first frame
    /// after a draw; the map's camera (`ScreenRect`); the player's marker
    /// and the waypoint markers following the client, with the objective
    /// rows; the blink; and the items placed again when one moved. The
    /// cursor's tools, the drag, the transitions and the hover tips are
    /// D1170's.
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
        // The first frame after a draw builds the system view.
        if self.system_view_pending && self.drawn_once {
            self.system_view_pending = false;
            let hidden = Self::hidden_system(self.current_system);
            self.map.build_system_items(ui, &self.input, hidden);
            self.map.add_player_marker(
                ui,
                &self.input,
                &self.input.place,
                self.view_mode,
                self.current_system,
            );
            self.place_items(ui);
            // A requested point, scaled into the map, is zoomed on.
            if let Some(pos) = self.requested_pos.take() {
                self.zoom_on(ui, pos);
            }
        }
        self.open_pending_system(ui);
        let here = self.input.group.iter();
        let here = here.filter(|m| m.system == self.current_system);
        self.map.set_group(ui, here.cloned().collect());
        self.build_entered_system(ui);
        self.hover_tip(ui, id);
        let mut rebuild = self.follow_cursor(ui, id);
        let camera = ui.camera;
        self.map.update_camera(&camera);
        if self.view_mode != 0 {
            // The player's marker follows the player.
            if let Some(index) = self.map.player_item {
                let (pos, heading) = self.map.player_map_position(&self.input.place);
                let item = &mut self.map.items[index];
                if item.position != pos || item.heading != heading {
                    item.position = pos;
                    item.heading = heading;
                    rebuild = true;
                }
            }
            if self
                .map
                .refresh_waypoint_items(ui, &self.input, self.current_system)
            {
                rebuild = true;
            }
            if std::mem::take(&mut self.map.path_changed) {
                self.refresh_mission_zones(ui);
            }
            self.follow_objectives(ui);
        } else {
            self.map.animate_items(ui.frame_time);
            rebuild = true;
        }
        self.map.advance_blink(ui.frame_time);
        self.show_no_best_path(ui);
        // The group's positions, every 30 s (`Update`'s end).
        let poll = ui.frame_time + f64::from(self.group_poll_timer);
        self.group_poll_timer = poll as f32;
        if poll > f64::from(GROUP_POLL_SECONDS) {
            self.group_poll_timer = (poll - f64::from(GROUP_POLL_SECONDS)) as f32;
            self.ask_for_group(ui);
        }
        if self.transition && self.advance_transition(ui, ui.frame_time) {
            rebuild = true;
        }
        if rebuild {
            self.place_items(ui);
        }
    }
    /// `NeuroNetNavMap::Draw` (`nn_navmap_draw.cpp:619`): the side panels'
    /// shown controls, the briefing's three, the objective rows and their
    /// wire joins; a flush while the panels slide (or shut with the
    /// "clear all" button up); `WinControl::DrawStaticMesh`, the
    /// `navmap_background.cmp` frame; the map under its camera (`map`)
    /// and its labels; then over them the shown tools, the grid letters
    /// and numbers, in filter mode 7 the base list's rows, scroll bar and
    /// titles, and in mode 4 the legend's labels, else (outside 6 and 7)
    /// the system's name. The window's other children are not drawn.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        let _ = id;
        let c = self.c.clone();
        let draw_shown = |ui: &mut Ui, host: &mut dyn DrawHost, control: Option<NodeId>| {
            if let Some(control) = control
                && shown(ui, Some(control))
            {
                ui.draw_node(control, host);
            }
        };
        for control in [
            c.right_window,
            c.left_window,
            c.info_title,
            c.info_text,
            c.clear_all_button,
            c.clear_all_text,
            c.abort_button,
            c.abort_text,
            c.abort_yes_button,
            c.abort_yes_text,
            c.abort_no_button,
            c.abort_no_text,
            c.objective_scroll,
        ] {
            draw_shown(ui, host, control);
        }
        if self.input.briefing {
            for control in [c.mission_briefing_text, c.continue_button, c.continue_text]
                .into_iter()
                .flatten()
            {
                ui.draw_node(control, host);
            }
        }
        // The hovered row comes last, over the others and their texts.
        let hovered = self.hovered_objective.filter(|&row| row < 3);
        for index in 0..3 {
            if hovered != Some(index) {
                draw_shown(ui, host, c.objectives[index]);
            }
            draw_shown(ui, host, c.objective_texts[index]);
        }
        if let Some(row) = hovered {
            draw_shown(ui, host, c.objectives[row]);
        }
        let rows: Vec<NodeId> = c.objectives.iter().flatten().copied().collect();
        neuron_client::ui::controls::wire::join_column(ui, &rows);
        if self.mover.is_active() || (!self.side_panels_open && shown(ui, c.clear_all_button)) {
            host.flush_before_overlay();
        }
        base::draw_static_mesh(&self.control, host);
        // The zones' shading reads the open system's zones this frame.
        self.map.zone_shade = self
            .input
            .zones
            .clone()
            .map(|zones| map::shading::ShadeInput {
                zones,
                visits: self.input.zone_visits.clone(),
                feels: self.input.zone_feels.clone(),
                filter_mode: self.statics.filter_mode,
                zone_filter: self.statics.zone_filter,
                mission_zones: self.mission_zone_ids.clone(),
                show_all: false,
                frame_time: ui.frame_time,
            });
        self.map.route_input = map::routes::RouteInput {
            waypoints: self.input.waypoints.len(),
            best_path: self.input.route.as_ref().map_or(0, |r| r.waypoints.len()),
            player_system_shown: self.input.player_system == self.current_system,
        };
        self.map.draw(
            ui,
            host,
            self.statics.filter_mode,
            self.view_mode,
            self.transition,
            self.drawn_once,
            self.input.target_id,
        );
        // A view switch fades the zoomed map in by the ease.
        if self.view_switch {
            self.map.draw_switch_fade(host, self.map.transition_ease);
        }
        if self.view_mode != 0 && self.statics.show_labels {
            self.map.draw_labels(
                ui,
                host,
                self.statics.filter_mode,
                self.view_mode,
                self.transition,
            );
        }
        if shown(ui, c.option_bridge) {
            host.flush_before_overlay();
        }
        self.drawn_once = true;
        let tools = [
            c.universe_button,
            c.label_button,
            c.ship_button,
            c.close_button,
            c.debug_text,
            c.no_best_path_text,
            c.physical_filter,
            c.legend_filter,
            c.base_list_filter,
            c.political_filter,
            c.faction_labels[0],
            c.faction_labels[1],
            c.faction_labels[2],
            c.faction_labels[3],
            c.patrol_filter,
            c.mission_filter,
            c.mineable_filter,
            c.filter_title,
            c.all_filter,
            c.hostile_filter,
            c.friendly_filter,
            c.in_zoom,
            c.out_zoom,
            c.info,
            c.clear_waypoint,
            c.option_bridge,
            c.set_waypoint,
            c.best_path,
            c.jump_gate,
            c.select_object,
            c.info_card,
            c.close_infocard_button,
            c.close_infocard_text,
        ];
        for control in tools
            .into_iter()
            .chain(c.grid_letters)
            .chain(c.grid_numbers)
        {
            draw_shown(ui, host, control);
        }
        let mode = self.statics.filter_mode;
        if mode == 7 {
            self.colour_base_list(ui);
            for (base, system) in c.base_texts.into_iter().zip(c.base_system_texts) {
                if shown(ui, base) && shown(ui, system) {
                    draw_shown(ui, host, base);
                    draw_shown(ui, host, system);
                }
            }
            draw_shown(ui, host, c.base_list_scroll);
            draw_shown(ui, host, c.base_title);
            draw_shown(ui, host, c.system_title);
        }
        if mode == 4 {
            for label in c.legend_labels.into_iter().flatten() {
                ui.draw_node(label, host);
            }
        } else if mode != 6 && mode != 7 {
            draw_shown(ui, host, c.system_name);
        }
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        self.map_mouse_event(ui, id, event)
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
                    // best path's 'Z' tokens).
                    let none = self.mission_zone_ids.is_empty();
                    hide(ui, c.mission_filter, none);
                    if none && self.statics.filter_mode == 3 {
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

impl NeuroNetNavMap {
    /// `RequestMissionBriefingContinue()` and `Slot23(0xEF02)`.
    fn continue_briefing(&mut self, ui: &mut Ui, id: NodeId) {
        ui.request(crate::client::ClientRequest::MissionBriefingContinue);
        let _ = self.broadcast(ui, id, 0xef02, 0, 0);
    }
}

/// `NeuroNetNavMap::OnEvent`: in the briefing, 0xf continues it
/// (`RequestMissionBriefingContinue`, the window closed) and is taken;
/// anything else is not.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> bool {
    ui.with_widget(id, false, |w, ui| {
        let Some(map) = w.as_any_mut().downcast_mut::<NeuroNetNavMap>() else {
            return false;
        };
        if msg != 0xf || !map.input.briefing {
            return false;
        }
        map.continue_briefing(ui, id);
        true
    })
}

/// The client's state for the open navigation maps, each frame, as the
/// reference's map reads its globals: the input, each map keeping its
/// briefing mode.
/// The open map's select-target command since the last call: the object
/// its select tool targets.
pub fn take_selection(ui: &mut Ui) -> Option<u32> {
    let maps: Vec<NodeId> = ui
        .registered()
        .filter(|&id| ui.widget::<NeuroNetNavMap>(id).is_some())
        .collect();
    maps.into_iter()
        .find_map(|id| ui.widget_mut::<NeuroNetNavMap>(id)?.pending_select.take())
}

/// The open map's waypoint selections since the last call, in order:
/// (a player waypoint, the index).
pub fn take_waypoint_selections(ui: &mut Ui) -> Vec<(bool, i32)> {
    let maps: Vec<NodeId> = ui
        .registered()
        .filter(|&id| ui.widget::<NeuroNetNavMap>(id).is_some())
        .collect();
    maps.into_iter()
        .flat_map(|id| {
            ui.widget_mut::<NeuroNetNavMap>(id)
                .map(|m| std::mem::take(&mut m.pending_waypoints))
                .unwrap_or_default()
        })
        .collect()
}

/// The client's base list for the map `id` (`BuildBaseList`): kept, and
/// its rows shown.
pub fn set_base_list(ui: &mut Ui, id: NodeId, list: NavMapBaseList) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(m) = w.as_any_mut().downcast_mut::<NeuroNetNavMap>() {
            m.base_list = Some(list);
            m.base_list_by_base = true;
            m.refresh_base_list(ui);
        }
    });
}

/// The client's goods for the map `id`'s pending info card
/// (`NnHelpAppendBaseGoods`): its text built with them.
pub fn set_info_goods(ui: &mut Ui, id: NodeId, sections: Vec<super::help::GoodsSection>) {
    ui.with_widget(id, (), |w, ui| {
        if let Some(m) = w.as_any_mut().downcast_mut::<NeuroNetNavMap>()
            && let Some((name, info, visit, _)) = m.info_pending.take()
        {
            m.fill_info_card(ui, name, info, visit, &sections);
        }
    });
}

pub fn refresh_input(ui: &mut Ui, input: &NavMapInput) {
    let maps: Vec<NodeId> = ui
        .registered()
        .filter(|&id| ui.widget::<NeuroNetNavMap>(id).is_some())
        .collect();
    for id in maps {
        if let Some(map) = ui.widget_mut::<NeuroNetNavMap>(id) {
            let briefing = map.input.briefing;
            map.input = NavMapInput {
                briefing,
                ..input.clone()
            };
        }
    }
}

/// `WINFACTORY<NeuroNetNavMap>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || {
        Box::new(NeuroNetNavMap::new(
            NavMapInput::default(),
            SharedNavMapStatics::default(),
        ))
    });
}

/// `WinFactoryCreate("NeuroNetNavMap", "NeuroNetNavMap", parent, 0)` with
/// what the window reads of the client (`input`) and the file statics it
/// starts from (`statics`): the bar makes it under the panel's button. Its
/// stars draw from `rand`, the client thread's CRT state.
pub fn make(
    ui: &mut Ui,
    parent: NodeId,
    input: NavMapInput,
    statics: &SharedNavMapStatics,
    rand: &neuron_core::rng::SharedCrtState,
) -> Option<NodeId> {
    let mut window = NeuroNetNavMap::new(input, Rc::clone(statics));
    window.map.link_rand(rand);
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

    use crate::best_path::BestPathWaypoint;
    use game_sim::protocol::fmtstr::FmtStr;

    #[test]
    fn the_grid_steps_round_as_the_reference_stores_them() {
        // x = i * 0.07f - 0.279f in double, stored as a float.
        let x = |i: u8| (f64::from(i) * f64::from(0.07f32) - f64::from(0.279f32)) as f32;
        assert_eq!(x(0).to_bits(), 0xbe8e_d917);
        assert_eq!(fadd(PANEL_BASE_B, -0.516).to_bits(), 0xbdc2_8f58);
        assert_eq!(fadd(PANEL_BASE_B, -0.547).to_bits(), 0xbe01_0624);
    }

    use crate::oracle::tree::node_text;
    use neuron_client::ui::widescreen::Surface;
    use neuron_core::catalog::{TextCatalog, TextCatalogs};

    const NEW_YORK: i32 = 20;
    const STOP_MARKER: u32 = 900;
    const OTHER_MARKER: u32 = 901;
    const TITLE: u32 = 902;
    const TEXT: u32 = 903;

    /// An interface with the strings the rows read, as the game data has
    /// them (ids 0x331c has no string there), and the synthetic ones.
    fn strings_ui() -> Ui {
        let mut ui = Ui::new(Surface::new(1024, 768));
        let mut catalog = TextCatalog::new();
        let mut add = |ids: u32, text: &str| {
            catalog
                .add_string(u16::try_from(ids).unwrap(), wide(text))
                .unwrap();
        };
        add(IDS_WAYPOINT, "Player Waypoint %d");
        add(IDS_WAYPOINT_SYSTEM, "%s System");
        add(IDS_STOP, "OBJECTIVE %d\n");
        add(IDS_SECTOR, "Sector %s%s");
        for n in 0..9 {
            add(IDS_SECTOR_ROW + n, &(n + 1).to_string());
            add(
                IDS_SECTOR_COLUMN + n,
                &char::from(b'A' + u8::try_from(n).unwrap()).to_string(),
            );
        }
        add(NEW_YORK.cast_unsigned(), "New York");
        add(STOP_MARKER, "Dock at %s0");
        add(OTHER_MARKER, "Destroy the %s0");
        add(TITLE, "Mission %s0");
        add(TEXT, "Go to %s0.");
        add(IDS_ABORT_QUESTION, "Abort it?");
        add(IDS_ABORT_QUESTION_MULTIPLAYER, "Leave it?");
        add(10, "Manhattan");
        add(11, "convoy");
        let mut catalogs = TextCatalogs::new();
        catalogs.register(Some(catalog));
        ui.catalogs = Some(std::rc::Rc::new(catalogs));
        ui
    }

    fn marker(mad_lib: u32, string: u32) -> FmtStr {
        let mut f = FmtStr::new(mad_lib);
        f.append_string(string);
        f
    }

    fn record(mad_lib: u32, state: u32) -> BestPathWaypoint {
        BestPathWaypoint {
            marker: marker(mad_lib, if mad_lib == STOP_MARKER { 10 } else { 11 }),
            state,
        }
    }

    fn route(states: &[u32], text: u32) -> BestPath {
        BestPath {
            waypoints: states
                .iter()
                .map(|&s| {
                    record(
                        if s & 0xf == 0xa {
                            STOP_MARKER
                        } else {
                            OTHER_MARKER
                        },
                        s,
                    )
                })
                .collect(),
            title: marker(TITLE, 10),
            text: marker(text, 10),
            field_50: 3,
        }
    }

    fn waypoints() -> Vec<NavMapWaypoint> {
        vec![
            NavMapWaypoint {
                auto_id: 1,
                position: v(0.0, 0.0, 0.0),
                system: 0,
                system_name_ids: Some(NEW_YORK),
                object_id: 0,
            },
            NavMapWaypoint {
                auto_id: 2,
                position: v(-70_000.0, 5.0, -50_000.0),
                system: 0,
                system_name_ids: None,
                object_id: 0,
            },
            NavMapWaypoint {
                auto_id: 5,
                position: v(150_000.0, 0.0, -200_000.0),
                system: 0,
                system_name_ids: Some(NEW_YORK),
                object_id: 0,
            },
            NavMapWaypoint {
                auto_id: 6,
                position: v(-33_333.0, 0.0, -2700.0),
                system: 0,
                system_name_ids: None,
                object_id: 0,
            },
        ]
    }

    fn texts(rows: &ObjectiveRows) -> Vec<String> {
        rows.texts
            .iter()
            .map(|t| String::from_utf16_lossy(t))
            .collect()
    }

    #[test]
    fn the_sector_bands_stop_only_below_a_bound() {
        assert_eq!(crate::hud::caption::sector_band(-100_000.0), 0);
        assert_eq!(crate::hud::caption::sector_band(-99_999.0), 1);
        assert_eq!(crate::hud::caption::sector_band(0.0), 4);
        assert_eq!(crate::hud::caption::sector_band(33_335.0), 5);
        assert_eq!(crate::hud::caption::sector_band(1.0e9), 8);
        assert_eq!(crate::hud::caption::sector_band(f32::NAN), 8);
    }

    #[test]
    fn the_waypoint_rows_name_the_id_the_system_and_the_sector() {
        let ui = strings_ui();
        let input = NavMapInput {
            player_system_nav_map_scale: Some(0.5),
            waypoints: waypoints(),
            ..NavMapInput::default()
        };
        let rows = objective_rows(&ui, &input, false, 0);
        // The sector scales by the player's system's scale: (0, 2700) is
        // row 5, column E; (-35000, -22300) row 4, column C; (75000,
        // -97300) row 2, column G.
        assert_eq!(
            texts(&rows),
            [
                "Player Waypoint 1\nNew York System\nSector 5E",
                "Player Waypoint 2\nSector 4C",
                "Player Waypoint 5\nNew York System\nSector 2G",
            ]
        );
        assert!(rows.idle_colour);
        assert_eq!((rows.listed, rows.first_row), (4, 0));
        // From the second row; without a system the scale is 1: (-33333,
        // 0) is row 5, column D (equal steps on).
        let input = NavMapInput {
            player_system_nav_map_scale: None,
            ..input
        };
        let rows = objective_rows(&ui, &input, false, 3);
        assert_eq!(texts(&rows), ["Player Waypoint 6\nSector 5D"]);
        // A first row past the end goes back to 0 before the rows.
        let rows = objective_rows(&ui, &input, false, 4);
        assert_eq!((rows.texts.len(), rows.first_row), (3, 0));
    }

    #[test]
    fn the_best_path_rows_number_the_stops_and_skip_kind_9() {
        let ui = strings_ui();
        let input = NavMapInput {
            route: Some(route(&[0x1a, 9, 3, 0xa, 0xa], TEXT)),
            waypoints: waypoints(),
            ..NavMapInput::default()
        };
        let rows = objective_rows(&ui, &input, true, 0);
        assert_eq!(
            texts(&rows),
            [
                "OBJECTIVE 1\nDock at Manhattan",
                "Destroy the convoy",
                "OBJECTIVE 2\nDock at Manhattan",
            ]
        );
        assert!(!rows.idle_colour);
        assert_eq!((rows.listed, rows.first_row), (4, 0));
        // The rows before the first only advance the stop number; kind 9
        // is not counted (the first row indexes the records).
        let rows = objective_rows(&ui, &input, true, 2);
        assert_eq!(
            texts(&rows),
            [
                "Destroy the convoy",
                "OBJECTIVE 2\nDock at Manhattan",
                "OBJECTIVE 3\nDock at Manhattan",
            ]
        );
        // A first row past the listed records goes back to 0 after them.
        let rows = objective_rows(&ui, &input, true, 4);
        assert_eq!((rows.texts.len(), rows.listed, rows.first_row), (1, 4, 0));
        // No route: nothing listed.
        let rows = objective_rows(&ui, &NavMapInput::default(), true, 0);
        assert_eq!((rows.texts.len(), rows.listed), (0, 0));
    }

    fn window(ui: &mut Ui, input: NavMapInput) -> NodeId {
        ui.create(
            Box::new(NeuroNetNavMap::new(input, SharedNavMapStatics::default())),
            Some(CLASS_NAME),
            None,
            &mut Payload::None,
        )
        .expect("the window")
    }

    fn map(ui: &Ui, id: NodeId) -> (Controls, bool) {
        let w = ui.node(id).and_then(|n| n.widget()).unwrap();
        let m = w.as_any().downcast_ref::<NeuroNetNavMap>().unwrap();
        (m.c.clone(), m.best_path_objectives)
    }

    fn row_states(ui: &Ui, c: &Controls) -> Vec<(bool, bool, Option<String>)> {
        (0..3)
            .map(|row| {
                let text = c.objective_texts[row];
                (
                    shown(ui, text),
                    shown(ui, c.objectives[row]),
                    text.and_then(|t| node_text(ui, t))
                        .map(String::from_utf16_lossy),
                )
            })
            .collect()
    }

    #[test]
    fn create_lists_the_best_path_and_its_title() {
        let mut ui = strings_ui();
        let id = window(
            &mut ui,
            NavMapInput {
                route: Some(route(&[0xa, 3], TEXT)),
                ..NavMapInput::default()
            },
        );
        let (c, best_path) = map(&ui, id);
        assert!(best_path);
        let rows = row_states(&ui, &c);
        assert_eq!(
            rows[..2],
            [
                (true, true, Some("OBJECTIVE 1\nDock at Manhattan".into())),
                (true, true, Some("Destroy the convoy".into())),
            ]
        );
        assert!(!rows[2].0 && !rows[2].1);
        let title = c.info_title.and_then(|t| node_text(&ui, t)).unwrap();
        assert_eq!(String::from_utf16_lossy(title), "Mission Manhattan");
        assert!(shown(&ui, c.abort_button) && shown(&ui, c.abort_text));
        assert!(!shown(&ui, c.clear_all_button));
        // A best path forces the mission filter.
        let w = ui.node(id).and_then(|n| n.widget()).unwrap();
        let m = w.as_any().downcast_ref::<NeuroNetNavMap>().unwrap();
        assert_eq!(m.statics.filter_mode, 3);
    }

    /// `InitialShow` opens on the requested system (`G_NavMapRequestedSystem`)
    /// with its name, and tells the client which system it shows; without
    /// a request it opens on the player's.
    #[test]
    fn the_first_show_opens_on_the_requested_system() {
        let shows = |ui: &mut Ui| {
            let mut shown = Vec::new();
            ui.drain_requests(&mut |_, r| {
                if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                    && let crate::client::ClientRequest::NavMapShows(system) = *r
                {
                    shown.push(system);
                }
            });
            shown
        };
        let name = |ui: &Ui, id: NodeId| {
            let (c, _) = map(ui, id);
            c.system_name
                .and_then(|t| node_text(ui, t))
                .map(String::from_utf16_lossy)
        };
        let mut ui = strings_ui();
        let requested = window(
            &mut ui,
            NavMapInput {
                player_system: 7,
                player_system_name_ids: 0,
                requested: Some((
                    9,
                    NavMapSystemInfo {
                        name_ids: NEW_YORK,
                        hidden: false,
                    },
                )),
                ..NavMapInput::default()
            },
        );
        let _ = ui.send_broadcast(requested, 0xef01, 0, 0);
        let m = ui
            .node(requested)
            .and_then(|n| n.widget())
            .and_then(|w| w.as_any().downcast_ref::<NeuroNetNavMap>())
            .unwrap();
        assert_eq!(m.current_system, 9);
        assert_eq!(name(&ui, requested).as_deref(), Some("NEW YORK"));
        assert_eq!(shows(&mut ui), [9]);

        let mut ui = strings_ui();
        let player = window(
            &mut ui,
            NavMapInput {
                player_system: 7,
                player_system_name_ids: NEW_YORK,
                ..NavMapInput::default()
            },
        );
        let _ = ui.send_broadcast(player, 0xef01, 0, 0);
        assert_eq!(shows(&mut ui), [7]);
    }

    /// A requested point (`G_NavMapRequestedPos`) is zoomed on once the
    /// system view is built: a 1.5 s run that ends in view 2 with the
    /// point at the centre and the zoom 43/5 of the system view's.
    #[test]
    fn a_requested_point_is_zoomed_on() {
        let mut ui = strings_ui();
        let id = window(
            &mut ui,
            NavMapInput {
                player_system: 7,
                requested: Some((9, NavMapSystemInfo::default())),
                requested_pos: Some([0.0; 3]),
                ..NavMapInput::default()
            },
        );
        let _ = ui.send_broadcast(id, 0xef01, 0, 0);
        // The requested point a quarter of the map right of the centre.
        let extent = {
            let m = ui
                .node(id)
                .and_then(|n| n.widget())
                .and_then(|w| w.as_any().downcast_ref::<NeuroNetNavMap>())
                .unwrap();
            m.map.map_extent_x
        };
        {
            let m = ui
                .node_mut(id)
                .and_then(|n| n.widget_mut())
                .and_then(|w| w.as_any_mut().downcast_mut::<NeuroNetNavMap>())
                .unwrap();
            m.requested_pos = Some([extent * 0.5, 0.0, 0.0]);
            m.drawn_once = true;
        }
        ui.update_all(1.0 / 30.0);
        let state = |ui: &Ui| {
            let m = ui
                .node(id)
                .and_then(|n| n.widget())
                .and_then(|w| w.as_any().downcast_ref::<NeuroNetNavMap>())
                .unwrap();
            (
                m.transition,
                m.view_mode,
                m.map.pan_offset,
                m.map.zoom_scale,
            )
        };
        let (running, view, _, _) = state(&ui);
        assert!(running && view == 1, "the zoom runs from the system view");
        for _ in 0..60 {
            ui.update_all(1.0 / 30.0);
        }
        let (running, view, pan, zoom) = state(&ui);
        assert!(!running && view == 2, "the zoom ended in view 2");
        // u = 0.75: the pan moves the point to the centre, a quarter of
        // the map's 0.468 to the left.
        assert!((pan[0] - -0.117).abs() < 1e-6, "pan {pan:?}");
        assert!(pan[1].abs() < 1e-6 && pan[2] == 0.0, "pan {pan:?}");
        assert!((zoom - 8.6).abs() < 1e-5, "zoom {zoom}");
    }

    fn nav(ui: &Ui, id: NodeId) -> &NeuroNetNavMap {
        ui.widget::<NeuroNetNavMap>(id).expect("the map")
    }

    fn nav_mut(ui: &mut Ui, id: NodeId) -> &mut NeuroNetNavMap {
        ui.widget_mut::<NeuroNetNavMap>(id).expect("the map")
    }

    /// The universe of two visited systems joined both ways.
    fn switch_input() -> NavMapInput {
        let system = |id: u32, goto: u32| NavMapUniverseSystem {
            id,
            pos: [f32::from(u8::try_from(id).unwrap()) * 5.0, 7.5],
            visit: 1,
            ids_info: 0,
            strid_name: 10,
            hidden: false,
            connections: vec![(goto, 0x100 + id, 1)],
        };
        NavMapInput {
            player_system: 1,
            player_system_name_ids: 10,
            system: Some(std::rc::Rc::new(NavMapSystem {
                system: 1,
                nav_map_scale: 1.0,
                objects: Vec::new(),
            })),
            universe: Some(std::rc::Rc::new(NavMapUniverse {
                systems: vec![system(1, 2), system(2, 1)],
            })),
            universe_visits: vec![0; 4],
            ..NavMapInput::default()
        }
    }

    fn click(ui: &mut Ui, id: NodeId, button: Option<NodeId>) {
        let _ = ui.property(
            id,
            Property::FromChild {
                msg: 0x26,
                from: button.expect("made"),
                value: 0,
            },
        );
    }

    fn run(ui: &mut Ui, frames: usize) {
        for _ in 0..frames {
            ui.update_all(1.0 / 30.0);
        }
    }

    /// `~FNavMapItem`: an item's label gives its font pages back when the
    /// map changes its view and when the window goes.
    #[test]
    fn the_items_labels_give_their_font_pages_back() {
        use crate::test_fonts::{free_pages, paged_text};
        let (mut ui, _) = super::map::tests::ui_with(&[]);
        let id = window(&mut ui, switch_input());
        let _ = ui.send_broadcast(id, 0xef01, 0, 0);
        nav_mut(&mut ui, id).drawn_once = true;
        run(&mut ui, 1);
        let label = paged_text(&mut ui);
        nav_mut(&mut ui, id).map.items[0].label = Some(label);
        assert_eq!(free_pages(&ui), 0);
        let universe = nav(&ui, id).c.universe_button;
        click(&mut ui, id, universe);
        run(&mut ui, 13);
        assert_eq!(nav(&ui, id).view_mode, 0);
        assert_eq!(free_pages(&ui), 1, "the system view's label");

        let labels = [paged_text(&mut ui), paged_text(&mut ui)];
        let free = free_pages(&ui);
        for (item, label) in nav_mut(&mut ui, id).map.items.iter_mut().zip(labels) {
            item.label = Some(label);
        }
        let _ = ui.send_broadcast(id, 0xef02, 0, 0);
        assert!(!ui.contains(id));
        assert_eq!(free_pages(&ui), free + 2, "the window's");
    }

    /// The universe button fades the system's texts out over 0.4 s, then
    /// the universe view comes with a star per system and their link, its
    /// faction labels shown and the grid hidden, and fades back in; the
    /// ship button switches back into the player's system the same way.
    #[test]
    fn the_universe_button_switches_to_the_universe_and_the_ship_button_back() {
        let (mut ui, _) = super::map::tests::ui_with(&[]);
        let id = window(&mut ui, switch_input());
        let _ = ui.send_broadcast(id, 0xef01, 0, 0);
        nav_mut(&mut ui, id).drawn_once = true;
        run(&mut ui, 1);
        let c = nav(&ui, id).c.clone();
        assert_eq!(nav(&ui, id).view_mode, 1);
        click(&mut ui, id, c.universe_button);
        let m = nav(&ui, id);
        assert!(m.transition && m.view_switch && m.map.transition_view == 0);
        // Halfway the texts are half faded and nothing moved.
        run(&mut ui, 6);
        let m = nav(&ui, id);
        assert_eq!(m.view_mode, 1);
        assert!(m.map.transition_ease > 0.4 && m.map.transition_ease < 1.0);
        run(&mut ui, 7);
        let m = nav(&ui, id);
        assert_eq!(m.view_mode, 0, "the universe after the fade out");
        assert!(m.transition && m.view_switch, "and it fades back in");
        let stars = m.map.items.iter().filter(|i| i.kind == 0).count();
        assert_eq!(stars, 2);
        assert_eq!(m.map.jump_links.len(), 1);
        assert!(m.map.jump_links[0].both_ways);
        assert!(shown(&ui, c.faction_labels[0]));
        assert!(!shown(&ui, c.grid_letters[0]));
        assert!(!shown(&ui, c.universe_button));
        run(&mut ui, 13);
        let m = nav(&ui, id);
        assert!(!m.transition && !m.view_switch);
        assert!(
            shown(&ui, c.ship_button),
            "the ship button out of the player's system"
        );

        // The ship button asks for the player's system: its star zooms in.
        click(&mut ui, id, c.ship_button);
        run(&mut ui, 1);
        let m = nav(&ui, id);
        assert!(m.transition && m.view_switch && m.map.transition_view == 1);
        run(&mut ui, 12);
        let m = nav(&ui, id);
        assert_eq!(m.view_mode, 1, "the system after the fade out");
        assert!(m.map.jump_links.is_empty());
        assert!(m.map.player_item.is_some(), "the system's items were built");
        assert!(shown(&ui, c.universe_button));
        assert!(!shown(&ui, c.faction_labels[0]));
        assert!(shown(&ui, c.grid_letters[0]));
        run(&mut ui, 14);
        let m = nav(&ui, id);
        assert!(!m.transition && m.pending_system.is_none());
    }

    /// From a system straight into another one: the items wait for the
    /// client's objects of the new system.
    #[test]
    fn a_pending_system_waits_for_its_objects() {
        let (mut ui, _) = super::map::tests::ui_with(&[]);
        let id = window(&mut ui, switch_input());
        let _ = ui.send_broadcast(id, 0xef01, 0, 0);
        nav_mut(&mut ui, id).drawn_once = true;
        run(&mut ui, 1);
        let mut requests = Vec::new();
        ui.drain_requests(&mut |_, r| requests.push(r));
        nav_mut(&mut ui, id).pending_system = Some(2);
        run(&mut ui, 1);
        let m = nav(&ui, id);
        assert_eq!((m.view_mode, m.current_system), (1, 2));
        assert!(m.system_items_pending && m.map.player_item.is_none());
        let mut shows = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                && let crate::client::ClientRequest::NavMapShows(s) = *r
            {
                shows.push(s);
            }
        });
        assert_eq!(shows, [2]);
        let mut input = switch_input();
        input.system = Some(std::rc::Rc::new(NavMapSystem {
            system: 2,
            nav_map_scale: 1.0,
            objects: Vec::new(),
        }));
        refresh_input(&mut ui, &input);
        run(&mut ui, 1);
        let m = nav(&ui, id);
        assert!(!m.system_items_pending && m.map.player_item.is_some());
        let player = m.map.player_item.unwrap();
        assert!(!m.map.items[player].shown, "the player is elsewhere");
    }

    /// The player's system with a jump gate to system 2 at its centre.
    fn gate_input() -> NavMapInput {
        let mut input = switch_input();
        input.system = Some(std::rc::Rc::new(NavMapSystem {
            system: 1,
            nav_map_scale: 1.0,
            objects: vec![NavMapObject {
                id: 0x4444,
                object_type: 0x40,
                solar_radius: 2000.0,
                shape_name: b"NAV_jumpgate".to_vec(),
                visit: 1,
                goto: 2,
                ..NavMapObject::default()
            }],
        }));
        input
    }

    /// A shown system map with the cursor on the centre of its frame.
    fn centred_map(input: NavMapInput) -> (Ui, NodeId, Controls) {
        let (mut ui, _) = super::map::tests::ui_with(&[]);
        let id = window(&mut ui, input);
        let _ = ui.send_broadcast(id, 0xef01, 0, 0);
        nav_mut(&mut ui, id).drawn_once = true;
        run(&mut ui, 1);
        let m = nav(&ui, id);
        let (min, size) = (m.map.screen_rect_min, m.map.screen_rect_size);
        let c = m.c.clone();
        assert!(size[0] > 0.0 && size[1] > 0.0, "the map has its frame");
        ui.cursor = (
            (min[0] + size[0] * 0.5) as i32,
            (min[1] + size[1] * 0.5) as i32,
        );
        (ui, id, c)
    }

    fn release(ui: &mut Ui, id: NodeId) {
        let event = MouseButton {
            index: 0,
            action: neuron_client::ui::message::ButtonAction::Up,
        };
        let _ = ui.mouse_event(id, event);
    }

    /// A click on the jump gate opens the tools there with the jump (and
    /// no zoom); the jump makes the gate's system the pending one, which
    /// the next update opens.
    #[test]
    fn a_click_on_a_jump_gate_offers_the_jump_to_its_system() {
        let (mut ui, id, c) = centred_map(gate_input());
        release(&mut ui, id);
        let m = nav(&ui, id);
        assert!(m.object_tools_shown, "the tools opened");
        assert!(m.click_map_pos[0].abs() < 2000.0 && m.click_map_pos[2].abs() < 2000.0);
        assert!(shown(&ui, c.option_bridge));
        assert!(shown(&ui, c.jump_gate));
        assert!(!shown(&ui, c.in_zoom), "the jump replaces the zoom");
        assert!(shown(&ui, c.info));
        assert!(
            shown(&ui, c.select_object),
            "in the player's system, in space"
        );
        assert!(
            !shown(&ui, c.set_waypoint),
            "an object has its info instead"
        );
        click(&mut ui, id, c.jump_gate);
        let m = nav(&ui, id);
        assert_eq!(m.pending_system, Some(2));
        assert!(!m.object_tools_shown && !shown(&ui, c.jump_gate));
        run(&mut ui, 1);
        assert_eq!(nav(&ui, id).current_system, 2);
    }

    /// A click on empty map offers the zoom; it zooms in on the click, and
    /// zoomed in the zoom button zooms back out to the system view.
    #[test]
    fn the_zoom_buttons_zoom_in_on_the_click_and_back_out() {
        let (mut ui, id, c) = centred_map(switch_input());
        release(&mut ui, id);
        assert!(shown(&ui, c.in_zoom) && !shown(&ui, c.jump_gate));
        assert!(!shown(&ui, c.info) && shown(&ui, c.set_waypoint));
        click(&mut ui, id, c.in_zoom);
        assert!(nav(&ui, id).transition);
        run(&mut ui, 50);
        let m = nav(&ui, id);
        assert_eq!(m.view_mode, 2);
        assert!((m.map.zoom_scale - 8.6).abs() < 1e-4);
        release(&mut ui, id);
        assert!(shown(&ui, c.out_zoom), "zoomed in, the out zoom");
        click(&mut ui, id, c.out_zoom);
        let m = nav(&ui, id);
        assert!(m.transition && m.map.transition_view == 1);
        run(&mut ui, 50);
        let m = nav(&ui, id);
        assert_eq!(m.view_mode, 1);
        assert!(
            (m.map.zoom_scale - 1.0).abs() < 1e-5,
            "zoom {}",
            m.map.zoom_scale
        );
        assert!(m.map.pan_offset.iter().all(|p| p.abs() < 1e-6));
    }

    /// The tools close once the cursor moves away from where they opened.
    #[test]
    fn the_tools_close_when_the_cursor_moves_away() {
        let (mut ui, id, c) = centred_map(switch_input());
        release(&mut ui, id);
        run(&mut ui, 1);
        assert!(nav(&ui, id).object_tools_shown, "a still cursor keeps them");
        // Off the frame the ray point is unknown: they stay.
        let size = nav(&ui, id).map.screen_rect_size;
        let centre = ui.cursor;
        ui.cursor.0 += size[0] as i32;
        run(&mut ui, 1);
        assert!(nav(&ui, id).object_tools_shown);
        // Back on the frame, away from where they opened (the squared
        // distance over 0.005).
        ui.cursor = centre;
        let ray = nav(&ui, id)
            .cursor_ray_point(&ui, id)
            .expect("on the frame");
        nav_mut(&mut ui, id).click_ray_pos = [ray[0] - 0.08, ray[1], 0.0];
        run(&mut ui, 1);
        assert!(!nav(&ui, id).object_tools_shown);
        assert!(!shown(&ui, c.in_zoom));
    }

    /// An objective row's click opens the system of its waypoint.
    #[test]
    fn an_objective_row_opens_its_waypoints_system() {
        let mut input = switch_input();
        input.waypoints = vec![NavMapWaypoint {
            auto_id: 1,
            system: 2,
            ..NavMapWaypoint::default()
        }];
        let (mut ui, id, c) = centred_map(input);
        nav_mut(&mut ui, id).best_path_objectives = false;
        // Not while the side panels slide.
        click(&mut ui, id, c.objectives[0]);
        assert_eq!(nav(&ui, id).pending_system, None);
        run(&mut ui, 60);
        click(&mut ui, id, c.objectives[0]);
        assert_eq!(nav(&ui, id).pending_system, Some(2));
    }

    fn nav_requests(ui: &mut Ui) -> Vec<crate::client::ClientRequest> {
        let mut out = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<crate::client::ClientRequest>() {
                out.push(*r);
            }
        });
        out
    }

    /// The set-waypoint tool asks the client for a waypoint at the click
    /// in the open system and shows it at once: the objectives follow the
    /// waypoints and "clear all" shows. Its marker's clear tool removes it,
    /// and the objectives go back to the best path.
    #[test]
    fn a_waypoint_is_set_at_the_click_and_cleared_on_its_marker() {
        // The player away from the centre (its marker is found first).
        let mut input = switch_input();
        input.place.last_position = Vector::new(50_000.0, 0.0, 50_000.0);
        let (mut ui, id, c) = centred_map(input);
        run(&mut ui, 60);
        release(&mut ui, id);
        let _ = nav_requests(&mut ui);
        click(&mut ui, id, c.set_waypoint);
        let requests = nav_requests(&mut ui);
        let Some(crate::client::ClientRequest::NavMapAddWaypoint { pos, system }) =
            requests.first()
        else {
            panic!("no waypoint asked: {requests:?}");
        };
        assert_eq!(*system, 1);
        assert!(
            pos.x.abs() < 2000.0 && pos.z.abs() < 2000.0,
            "at the click {pos:?}"
        );
        let m = nav(&ui, id);
        assert_eq!(m.input.waypoints.len(), 1);
        assert_eq!(m.input.waypoints[0].auto_id, 1);
        assert!(!m.best_path_objectives && !m.object_tools_shown);
        assert!(shown(&ui, c.clear_all_button));

        // Its marker under the cursor (once the side panels have slid
        // open): the clear tool removes it.
        run(&mut ui, 60);
        release(&mut ui, id);
        assert!(
            shown(&ui, c.clear_waypoint),
            "the route's end offers its clear"
        );
        assert!(!shown(&ui, c.set_waypoint), "not on a marker");
        click(&mut ui, id, c.clear_waypoint);
        assert_eq!(
            nav_requests(&mut ui),
            [crate::client::ClientRequest::NavMapRemoveWaypoint(0)]
        );
        let m = nav(&ui, id);
        assert!(m.input.waypoints.is_empty() && m.best_path_objectives);
        assert!(!shown(&ui, c.clear_all_button));
    }

    /// The best-path tool asks the server for a route from the player to
    /// the clicked object, tagged with its id.
    #[test]
    fn the_best_path_tool_asks_for_a_route_to_the_clicked_object() {
        let (mut ui, id, c) = centred_map(gate_input());
        release(&mut ui, id);
        assert!(shown(&ui, c.best_path));
        let _ = nav_requests(&mut ui);
        click(&mut ui, id, c.best_path);
        assert_eq!(
            nav_requests(&mut ui),
            [crate::client::ClientRequest::NavMapRequestBestPath {
                from: Vector::ZERO,
                to: Vector::ZERO,
                tag: 0x4444,
                system: 1,
                player_system: 1,
            }]
        );
        assert!(!nav(&ui, id).object_tools_shown);
    }

    /// "Clear all" removes every waypoint and puts the objectives back on
    /// the best path.
    #[test]
    fn clear_all_removes_every_waypoint() {
        let mut input = switch_input();
        input.waypoints = vec![NavMapWaypoint {
            auto_id: 1,
            system: 1,
            ..NavMapWaypoint::default()
        }];
        let (mut ui, id, c) = centred_map(input);
        run(&mut ui, 60);
        let _ = nav_requests(&mut ui);
        click(&mut ui, id, c.clear_all_button);
        assert_eq!(
            nav_requests(&mut ui),
            [crate::client::ClientRequest::NavMapResetWaypoints]
        );
        let m = nav(&ui, id);
        assert!(m.input.waypoints.is_empty() && m.best_path_objectives);
        assert!(!shown(&ui, c.clear_all_button));
    }

    /// PT249: "Clear all waypoints" in the universe view gives the links
    /// between the waypoints' systems their plain colour at once, and the
    /// player's marker on its star is not turned with the ship.
    #[test]
    fn the_universe_forgets_the_waypoints_links_with_them() {
        let mut input = switch_input();
        input.waypoints = vec![NavMapWaypoint {
            auto_id: 1,
            system: 2,
            ..NavMapWaypoint::default()
        }];
        input.place.last_orientation = neuron_core::math::Matrix::from_rows([
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
        ]);
        let (mut ui, _) = super::map::tests::ui_with(&[]);
        let id = window(&mut ui, input);
        let _ = ui.send_broadcast(id, 0xef01, 0, 0);
        nav_mut(&mut ui, id).drawn_once = true;
        // The side panels are in place.
        run(&mut ui, 14);
        let heading = |ui: &Ui| {
            let map = &nav(ui, id).map;
            map.items[map.player_item.expect("the marker")].heading
        };
        let link = |ui: &Ui| nav(ui, id).map.jump_links[0].kind;
        assert!((heading(&ui) - 90.0).abs() < 1e-3 || (heading(&ui) - 270.0).abs() < 1e-3);
        let c = nav(&ui, id).c.clone();
        click(&mut ui, id, c.universe_button);
        run(&mut ui, 26);
        assert_eq!(nav(&ui, id).view_mode, 0);
        assert_eq!(heading(&ui), 0.0);
        assert_eq!(link(&ui), 1);
        click(&mut ui, id, c.clear_all_button);
        assert_eq!(link(&ui), 0);
    }

    fn card_text(ui: &Ui, c: &Controls) -> String {
        rich_text(ui, c.info_card)
    }

    fn rich_text(ui: &Ui, id: Option<NodeId>) -> String {
        let r = ui
            .widget::<RichTextWin>(id.expect("made"))
            .expect("the text");
        r.content
            .nodes
            .iter()
            .filter_map(|n| match n {
                RdlNode::Text(t) | RdlNode::TextPtr(t) => Some(String::from_utf16_lossy(t)),
                RdlNode::Paragraph => Some("\n".to_owned()),
                _ => None,
            })
            .collect()
    }

    /// The info tool shows the clicked object's card (its name in capitals
    /// over its info) in filter mode 6 with the tools hidden; its close
    /// button gives the filter mode back.
    #[test]
    fn the_info_tool_shows_the_objects_card_and_its_close_button_closes_it() {
        let mut input = gate_input();
        let mut system = (**input.system.as_ref().unwrap()).clone();
        system.objects[0].ids_name = 10;
        system.objects[0].ids_info = 11;
        input.system = Some(std::rc::Rc::new(system));
        let (mut ui, id, c) = centred_map(input);
        ui.catalogs.clone_from(&strings_ui().catalogs);
        run(&mut ui, 60);
        release(&mut ui, id);
        assert!(shown(&ui, c.info));
        click(&mut ui, id, c.info);
        let m = nav(&ui, id);
        assert_eq!(m.statics.filter_mode, 6);
        assert_eq!(m.filter_mode_before_info_card, 0);
        assert!(!m.object_tools_shown);
        assert!(shown(&ui, c.info_card) && shown(&ui, c.close_infocard_button));
        let text = card_text(&ui, &c);
        assert!(text.starts_with("MANHATTAN"), "{text:?}");
        assert!(text.contains("convoy"), "{text:?}");
        click(&mut ui, id, c.close_infocard_button);
        assert_eq!(nav(&ui, id).statics.filter_mode, 0);
        assert!(!shown(&ui, c.info_card));
    }

    /// A base's card asks the client for the goods its infocard map entry
    /// and visit bits want, and is built once they come.
    #[test]
    fn a_bases_card_waits_for_its_goods() {
        let mut input = gate_input();
        let mut system = (**input.system.as_ref().unwrap()).clone();
        system.objects[0].ids_name = 10;
        system.objects[0].ids_info = 11;
        system.objects[0].base = 0x5555;
        system.objects[0].visit = 1 | 4;
        input.system = Some(std::rc::Rc::new(system));
        let mut map = std::collections::BTreeMap::new();
        map.insert(
            11,
            super::super::help::InfocardMapEntry {
                extra_ids: 0,
                equipment: 1,
                commodities: 1,
                ships: 1,
            },
        );
        input.infocard_map = Some(std::rc::Rc::new(map));
        let (mut ui, id, c) = centred_map(input);
        ui.catalogs.clone_from(&strings_ui().catalogs);
        run(&mut ui, 60);
        release(&mut ui, id);
        let _ = nav_requests(&mut ui);
        click(&mut ui, id, c.info);
        let requests = nav_requests(&mut ui);
        assert_eq!(
            requests,
            [crate::client::ClientRequest::NavMapInfoGoods {
                window: id,
                base_id: 0x5555,
                wanted: super::super::help::GoodsWanted {
                    commodities: true,
                    equipment: false,
                    ships: false,
                },
            }]
        );
        assert!(nav(&ui, id).info_pending.is_some());
        set_info_goods(
            &mut ui,
            id,
            vec![super::super::help::GoodsSection {
                title: 10,
                lines: Vec::new(),
            }],
        );
        assert!(nav(&ui, id).info_pending.is_none());
        let text = card_text(&ui, &c);
        assert!(
            text.contains("convoy") && text.matches("Manhattan").count() == 1,
            "{text:?}"
        );
    }

    fn w16(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// `BuildBaseList` names every system it is given and lists their
    /// visited bases with a listed name, sorted by base name; by system,
    /// the system names first.
    #[test]
    fn the_base_list_lists_the_visited_bases_by_name() {
        let systems = [
            BaseListSystem {
                id: 1,
                name: w16("Zeta"),
                bases: vec![
                    ([1.0, 0.0, 2.0], 100, 1),
                    ([0.0; 3], 101, 0),
                    ([0.0; 3], 0, 1),
                ],
            },
            BaseListSystem {
                id: 2,
                name: w16("Alpha"),
                bases: vec![([0.0; 3], 102, 1)],
            },
        ];
        let names = |ids: i32| {
            w16(if ids == 100 {
                "beta base"
            } else {
                "Gamma Base"
            })
        };
        let mut list = build_base_list(&systems, &names);
        assert_eq!(list.system_names, [w16("Zeta"), w16("Alpha")]);
        let rows = |list: &NavMapBaseList| -> Vec<(u32, String)> {
            list.entries
                .iter()
                .map(|e| {
                    (
                        e.system,
                        String::from_utf16_lossy(&list.base_names[e.base_index]),
                    )
                })
                .collect()
        };
        assert_eq!(
            rows(&list),
            [(1, "beta base".to_owned()), (2, "Gamma Base".to_owned())]
        );
        assert_eq!(list.entries[0].pos, [1.0, 0.0, 2.0]);
        sort_base_list(&mut list, false);
        assert_eq!(
            rows(&list),
            [(2, "Gamma Base".to_owned()), (1, "beta base".to_owned())]
        );
    }

    /// The base list's colours: the row under the cursor pulses, by its base
    /// or its system name; the sorted column's title is amber, the other
    /// pulses under the cursor.
    #[test]
    fn the_base_list_lights_the_row_and_marks_the_sorted_column() {
        let (mut ui, id, c) = centred_map(gate_input());
        run(&mut ui, 60);
        click(&mut ui, id, c.base_list_filter);
        let entry = |base_index| NavMapBaseEntry {
            system: 1,
            pos: [0.0; 3],
            base_index,
            system_index: 0,
        };
        let list = NavMapBaseList {
            entries: vec![entry(0), entry(1)],
            base_names: vec![w16("Manhattan"), w16("Newark")],
            system_names: vec![w16("New York")],
        };
        set_base_list(&mut ui, id, list);
        // Half way, where the pulse is neither idle nor amber.
        ui.pulse.reset();
        let pulse = ui.pulse.blend();
        assert!(pulse != palette::IDLE && pulse != palette::AMBER);
        let colour = |ui: &Ui, node: Option<NodeId>| {
            let text = ui.widget::<TextControlWidget>(node.unwrap()).unwrap();
            assert!(text.text.colour_override);
            u32::from_le_bytes(text.text.override_colour)
        };
        let look = |ui: &mut Ui, over: Option<NodeId>| {
            // The cursor on the middle of the text's box, or away from
            // everything.
            ui.cursor = over.map_or((0, 0), |n| {
                let place = ui.node(n).unwrap().position;
                let text = &ui.widget::<TextControlWidget>(n).unwrap().text;
                let offset = text.control.offset;
                let middle = Vector::new(
                    place.x + offset.x + text.width * 0.5,
                    place.y + offset.y - text.height * 0.5,
                    place.z + offset.z,
                );
                let (x, y, _) = ui.camera.project(middle).expect("before the camera");
                (x as i32, y as i32)
            });
            ui.with_widget(id, (), |w, ui| {
                let map = w.as_any_mut().downcast_mut::<NeuroNetNavMap>().unwrap();
                map.colour_base_list(ui);
            });
            [
                c.base_texts[0],
                c.base_system_texts[0],
                c.base_texts[1],
                c.base_title,
                c.system_title,
            ]
            .map(|n| colour(ui, n))
        };
        let (idle, amber) = (palette::IDLE, palette::AMBER);
        assert_eq!(look(&mut ui, None), [idle, idle, idle, amber, idle]);
        let row = [pulse, pulse, idle, amber, idle];
        assert_eq!(look(&mut ui, c.base_texts[0]), row);
        assert_eq!(look(&mut ui, c.base_system_texts[0]), row);
        let title = [idle, idle, idle, amber, pulse];
        assert_eq!(look(&mut ui, c.system_title), title);
        // The sorted column stays amber under the cursor too.
        assert_eq!(look(&mut ui, c.base_title), [idle, idle, idle, amber, idle]);
        click(&mut ui, id, c.system_title);
        assert_eq!(look(&mut ui, None), [idle, idle, idle, idle, amber]);
    }

    /// PT208: the base list's scroll bar takes the rows along while its
    /// arrow is held, to the last one it has.
    #[test]
    fn a_held_scroll_arrow_takes_the_bases_along() {
        use neuron_client::ui::controls::scroll::UiScroll;
        let (mut ui, id, c) = centred_map(gate_input());
        run(&mut ui, 60);
        click(&mut ui, id, c.base_list_filter);
        let entry = |base_index| NavMapBaseEntry {
            system: 1,
            pos: [0.0; 3],
            base_index,
            system_index: 0,
        };
        let list = NavMapBaseList {
            entries: (0..20).map(entry).collect(),
            base_names: (0..20).map(|i| w16(&format!("Base {i}"))).collect(),
            system_names: vec![w16("New York")],
        };
        set_base_list(&mut ui, id, list);
        let bar = c.base_list_scroll.expect("the bar");
        assert!(shown(&ui, Some(bar)));
        let hold = ui.widget_mut::<UiScroll>(bar).unwrap();
        (hold.drag_part, hold.repeat_timer) = (1, -0.1);
        let first = |ui: &Ui| {
            let text = node_text(ui, c.base_texts[0].unwrap());
            text.map(String::from_utf16_lossy).unwrap_or_default()
        };
        assert_eq!(first(&ui), "Base 0");
        for row in 1..=5 {
            ui.draw_all(&mut neuron_client::ui::tree::QuadHost::default());
            assert_eq!(first(&ui), format!("Base {row}"));
        }
    }

    /// The base list filter asks the client for the list once and shows
    /// it in filter mode 7; a row opens its system and zooms on its base.
    #[test]
    fn a_base_row_opens_its_system_and_zooms_on_the_base() {
        let (mut ui, id, c) = centred_map(gate_input());
        run(&mut ui, 60);
        let _ = nav_requests(&mut ui);
        click(&mut ui, id, c.base_list_filter);
        assert_eq!(
            nav_requests(&mut ui),
            [crate::client::ClientRequest::NavMapBaseList(id)]
        );
        assert_eq!(nav(&ui, id).statics.filter_mode, 7);
        assert!(!shown(&ui, c.base_texts[0]), "no rows before the list");
        let list = NavMapBaseList {
            entries: vec![NavMapBaseEntry {
                system: 1,
                pos: [28_000.0, 0.0, 0.0],
                base_index: 0,
                system_index: 0,
            }],
            base_names: vec![w16("Manhattan")],
            system_names: vec![w16("New York")],
        };
        set_base_list(&mut ui, id, list);
        assert!(shown(&ui, c.base_texts[0]) && shown(&ui, c.base_system_texts[0]));
        assert!(!shown(&ui, c.base_texts[1]));
        assert_eq!(
            node_text(&ui, c.base_texts[0].unwrap())
                .map(String::from_utf16_lossy)
                .as_deref(),
            Some("Manhattan")
        );
        // A second filter click asks nothing more.
        click(&mut ui, id, c.base_list_filter);
        assert!(nav_requests(&mut ui).is_empty());
        click(&mut ui, id, c.base_texts[0]);
        let m = nav(&ui, id);
        assert_eq!(m.statics.filter_mode, 0);
        assert_eq!((m.current_system, m.view_mode), (1, 1));
        assert!(
            m.transition && m.requested_pos.is_none(),
            "the zoom on the base runs"
        );
        run(&mut ui, 50);
        let m = nav(&ui, id);
        assert_eq!(m.view_mode, 2);
        // The base a quarter of the extent right of the centre.
        assert!(
            (m.map.pan_offset[0] - -0.0585).abs() < 1e-5,
            "{:?}",
            m.map.pan_offset
        );
    }

    /// The select tool on an object queues the select-target command for
    /// it; on the route's first waypoint marker, the HUD waypoint's
    /// selection of waypoint 0.
    #[test]
    fn the_select_tool_targets_the_object_or_selects_the_first_waypoint() {
        let (mut ui, id, c) = centred_map(gate_input());
        run(&mut ui, 60);
        release(&mut ui, id);
        assert!(shown(&ui, c.select_object));
        click(&mut ui, id, c.select_object);
        assert!(!nav(&ui, id).object_tools_shown);
        assert_eq!(take_selection(&mut ui), Some(0x4444));
        assert_eq!(take_selection(&mut ui), None, "taken once");
        assert!(take_waypoint_selections(&mut ui).is_empty());

        // A waypoint at the centre: its marker (number 1) is found first.
        let mut input = switch_input();
        input.place.last_position = Vector::new(50_000.0, 0.0, 50_000.0);
        input.waypoints = vec![NavMapWaypoint {
            auto_id: 1,
            system: 1,
            ..NavMapWaypoint::default()
        }];
        let (mut ui, id, c) = centred_map(input);
        run(&mut ui, 60);
        release(&mut ui, id);
        assert!(shown(&ui, c.select_object), "waypoint 1 is selectable");
        click(&mut ui, id, c.select_object);
        assert_eq!(take_waypoint_selections(&mut ui), [(true, 0)]);
        assert_eq!(take_selection(&mut ui), None);
    }

    /// A tooltip that keeps what it is fed.
    #[derive(Default)]
    struct Tip {
        hovers: Vec<neuron_client::ui::services::ToolTipHover>,
    }

    impl Widget for Tip {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
        fn tooltip_hover(
            &mut self,
            _ui: &mut Ui,
            _id: NodeId,
            hover: &neuron_client::ui::services::ToolTipHover,
        ) {
            self.hovers.push(hover.clone());
        }
    }

    /// Over an object the map feeds the tooltip its name, keyed by the
    /// item, below the mouse ray; none over empty map or in the base list.
    #[test]
    fn the_hover_tip_names_the_object_under_the_cursor() {
        let mut input = gate_input();
        let mut system = (**input.system.as_ref().unwrap()).clone();
        system.objects[0].ids_name = 10;
        input.system = Some(std::rc::Rc::new(system));
        let (mut ui, id, _) = centred_map(input);
        let tip = ui.alloc(Some(Box::new(Tip::default())));
        ui.tooltip = Some(tip);
        let ray = ui.camera.mouse_ray(ui.cursor.0, ui.cursor.1);
        ui.set_mouse_ray(ray);
        run(&mut ui, 1);
        let hovers = std::mem::take(&mut ui.widget_mut::<Tip>(tip).unwrap().hovers);
        let last = hovers.last().expect("a tip fed");
        assert_eq!(last.ids_alt, 10);
        assert!(last.live);
        assert!(matches!(
            last.key,
            neuron_client::ui::services::HoverKey::Part(n, _) if n == id
        ));
        assert!((last.world_pos.y - (ray.y - 0.03)).abs() < 1e-6);
        // Off the gate: nothing.
        ui.cursor.0 += (nav(&ui, id).map.screen_rect_size[0] * 0.3) as i32;
        run(&mut ui, 1);
        assert!(ui.widget::<Tip>(tip).unwrap().hovers.is_empty());
    }

    /// The server's block: the first record as often as its count says, no
    /// further than the block reaches.
    #[test]
    fn the_group_block_gives_its_first_record_for_each_member() {
        let mut data = 2i32.to_le_bytes().to_vec();
        for record in 0..2u32 {
            for v in [1.0f32, 2.0, 3.0] {
                data.extend_from_slice(&(v + record as f32).to_le_bytes());
            }
            for v in [record, 7, 9 + record] {
                data.extend_from_slice(&v.to_le_bytes());
            }
        }
        let first = GroupPosition {
            position: [1.0, 2.0, 3.0],
            base: 0,
            system: 7,
            vibe: 9,
        };
        assert_eq!(group_positions(&data), [first, first]);
        data[0] = 200;
        assert_eq!(group_positions(&data).len(), 2);
        assert!(group_positions(&[0; 4]).is_empty());
        assert!(group_positions(&data[..10]).is_empty());
        assert!(!group_place_kept([127.0, -127.0, 0.0]));
        assert!(group_place_kept([0.0, 0.0, 128.0]));
    }

    /// On a remote server the map asks where the group is as it opens and
    /// every 30 s, and names the member under the cursor.
    #[test]
    fn the_map_asks_for_the_group_and_names_its_members() {
        use crate::client::ClientRequest::NavMapGroupPositions;
        let mut input = gate_input();
        input.system = Some(std::rc::Rc::new(NavMapSystem {
            objects: Vec::new(),
            ..(**input.system.as_ref().unwrap()).clone()
        }));
        // The player's own marker, which goes first, is elsewhere.
        input.place.last_position = v(60000.0, 0.0, 60000.0);
        input.multiplayer = true;
        input.group = vec![GroupMember {
            position: [0.0; 3],
            system: input.player_system,
            vibe: 5,
            name: Some(wide("Rosa")),
        }];
        let (mut ui, id, _) = centred_map(input.clone());
        let asked = |ui: &mut Ui| {
            let requests = nav_requests(ui);
            requests
                .iter()
                .filter(|r| **r == NavMapGroupPositions)
                .count()
        };
        assert_eq!(asked(&mut ui), 1, "as it opens");
        let tip = ui.alloc(Some(Box::new(Tip::default())));
        ui.tooltip = Some(tip);
        run(&mut ui, 1);
        let hovers = std::mem::take(&mut ui.widget_mut::<Tip>(tip).unwrap().hovers);
        let last = hovers.last().expect("a tip fed");
        assert_eq!(last.caption, Some(wide("Rosa")));
        assert_eq!(asked(&mut ui), 0);
        nav_mut(&mut ui, id).group_poll_timer = 29.9999;
        run(&mut ui, 1);
        assert_eq!(asked(&mut ui), 1, "after 30 s");
        input.multiplayer = false;
        let (mut ui, _, _) = centred_map(input);
        assert_eq!(asked(&mut ui), 0, "not in single player");
    }

    /// A sphere zone at `pos` of `radius`, with its names, properties and
    /// visit byte.
    fn zone(
        nickname: u32,
        pos: [f32; 3],
        radius: f32,
        names: (i32, i32),
        props: u32,
        visit: u8,
    ) -> game_sim::data::zone::Zone {
        let mut z = game_sim::data::zone::Zone::new(1);
        z.nickname = nickname;
        z.pos = Vector::new(pos[0], pos[1], pos[2]);
        z.shape = game_sim::data::zone::ZoneShape::Sphere;
        z.size = Vector::new(radius, radius, radius);
        z.ids_name = names.0;
        z.ids_info = names.1;
        z.property_flags = props;
        z.visit = visit;
        z
    }

    /// The zones with their tree, as the client builds them.
    fn zones_of(list: Vec<game_sim::data::zone::Zone>) -> NavMapZones {
        use game_sim::data::spatial::{BspPartition, SpatialEntry, SpatialPartition};
        let mut tree = SpatialPartition::Bsp(BspPartition::default());
        for (index, z) in list.iter().enumerate() {
            tree.add(SpatialEntry {
                object: u32::try_from(index + 1).unwrap(),
                position: z.pos,
                radius: z.radius(),
            });
        }
        NavMapZones {
            system: 1,
            zones: list,
            tree,
        }
    }

    /// `NavMapZoneAt` keeps the smallest known zone holding the point,
    /// with a name or an infocard as asked; the info card's zones also need
    /// visit bit 3.
    #[test]
    fn the_smallest_known_zone_holding_the_point_is_found() {
        let zones = zones_of(vec![
            zone(1, [0.0; 3], 20_000.0, (10, 11), 0, 1 | 8),
            zone(2, [0.0; 3], 5_000.0, (12, 0), 0, 1),
            zone(3, [0.0; 3], 1_000.0, (13, 14), 0, 0),
            zone(4, [50_000.0, 0.0, 0.0], 1_000.0, (15, 16), 0, 1 | 8),
        ]);
        let none = [0u8; 4];
        assert_eq!(zones.zone_at([0.0; 3], true, false, false, &none), Some(1));
        assert_eq!(zones.zone_at([0.0; 3], false, true, false, &none), Some(0));
        // The visit map's bit makes zone 3 known.
        assert_eq!(
            zones.zone_at([0.0; 3], true, false, false, &[0, 0, 1, 0]),
            Some(2)
        );
        assert_eq!(zones.zone_at([0.0; 3], true, false, true, &none), Some(2));
        assert_eq!(
            zones.zone_at([30_000.0, 0.0, 0.0], true, false, false, &none),
            None
        );
    }

    /// `BuildMapZones`: the 0x8000 zones, then the classed ones by class,
    /// then the 0x30000 ones.
    #[test]
    fn the_map_zones_come_in_three_passes() {
        let zones = zones_of(vec![
            zone(1, [0.0; 3], 1.0, (0, 0), 0x10000, 1),
            zone(2, [0.0; 3], 1.0, (0, 0), 0x0100, 1),
            zone(3, [0.0; 3], 1.0, (0, 0), 0x8000, 1),
            zone(4, [0.0; 3], 1.0, (0, 0), 0x0040, 1),
            zone(5, [0.0; 3], 1.0, (0, 0), 0, 1),
        ]);
        assert_eq!(super::map::build_map_zones(&zones), [2, 3, 1, 0]);
    }

    /// A zone under the cursor: its name for the tip, the info tool for its
    /// infocard, and its card.
    #[test]
    fn a_zone_has_its_tip_tool_and_card() {
        let mut input = switch_input();
        input.place.last_position = Vector::new(50_000.0, 0.0, 50_000.0);
        input.zones = Some(std::rc::Rc::new(zones_of(vec![zone(
            0x77,
            [0.0; 3],
            20_000.0,
            (10, 11),
            0,
            1 | 8,
        )])));
        input.zone_visits = vec![0];
        let (mut ui, id, c) = centred_map(input);
        ui.catalogs.clone_from(&strings_ui().catalogs);
        let tip = ui.alloc(Some(Box::new(Tip::default())));
        ui.tooltip = Some(tip);
        run(&mut ui, 60);
        let hovers = std::mem::take(&mut ui.widget_mut::<Tip>(tip).unwrap().hovers);
        assert_eq!(hovers.last().map(|h| h.ids_alt), Some(10));
        release(&mut ui, id);
        assert!(shown(&ui, c.info), "the zone's info");
        assert!(!shown(&ui, c.select_object) && !shown(&ui, c.jump_gate));
        click(&mut ui, id, c.info);
        assert_eq!(nav(&ui, id).statics.filter_mode, 6);
        let text = card_text(&ui, &c);
        assert!(
            text.starts_with("MANHATTAN") && text.contains("convoy"),
            "{text:?}"
        );
    }

    /// The filter buttons set their modes; the political sub-filters set the
    /// zone filter and their check boxes.
    #[test]
    fn the_filter_buttons_set_the_modes_and_the_zone_filter() {
        let (mut ui, id, c) = centred_map(switch_input());
        run(&mut ui, 60);
        for (button, mode) in [
            (c.political_filter, 1),
            (c.patrol_filter, 2),
            (c.mission_filter, 3),
            (c.legend_filter, 4),
            (c.mineable_filter, 5),
            (c.physical_filter, 0),
        ] {
            click(&mut ui, id, button);
            assert_eq!(nav(&ui, id).statics.filter_mode, mode);
        }
        click(&mut ui, id, c.political_filter);
        click(&mut ui, id, c.hostile_filter);
        assert_eq!(nav(&ui, id).statics.zone_filter, 1);
        click(&mut ui, id, c.friendly_filter);
        assert_eq!(nav(&ui, id).statics.zone_filter, 2);
        click(&mut ui, id, c.all_filter);
        assert_eq!(nav(&ui, id).statics.zone_filter, 0);
    }

    /// PT209: the filter, the zone filter and the labels' switch are the
    /// client's, not the window's: the next map starts from them. The info
    /// card's and the base list's modes are not kept.
    #[test]
    fn the_next_map_starts_from_the_last_ones_filters() {
        let (mut ui, _) = super::map::tests::ui_with(&[]);
        let shared = SharedNavMapStatics::default();
        let mut open = |clicks: &[fn(&Controls) -> Option<NodeId>]| {
            let map = NeuroNetNavMap::new(switch_input(), Rc::clone(&shared));
            let id = ui
                .create(Box::new(map), Some(CLASS_NAME), None, &mut Payload::None)
                .expect("the window");
            let _ = ui.send_broadcast(id, 0xef01, 0, 0);
            run(&mut ui, 60);
            let m = nav(&ui, id);
            let (at_first, c) = (m.statics, m.c.clone());
            for button in clicks {
                click(&mut ui, id, button(&c));
            }
            let _ = ui.send_broadcast(id, 0xef02, 0, 0);
            assert!(!ui.contains(id));
            (
                at_first.filter_mode,
                at_first.zone_filter,
                at_first.show_labels,
            )
        };
        let chosen = open(&[
            |c| c.political_filter,
            |c| c.hostile_filter,
            |c| c.label_button,
        ]);
        assert_eq!(chosen, (0, 0, true));
        assert_eq!(
            open(&[|c| c.legend_filter, |c| c.label_button]),
            (1, 1, false)
        );
        assert_eq!(open(&[|c| c.base_list_filter]), (4, 1, true));
        assert_eq!(open(&[]), (0, 1, true));
    }

    /// PT209: the objective list's bar moves its rows, and the row under
    /// the cursor is known until the cursor leaves it.
    #[test]
    fn the_objective_rows_follow_their_bar_and_the_cursor() {
        let mut input = switch_input();
        input.waypoints = (1..=5)
            .map(|auto_id| NavMapWaypoint {
                auto_id,
                ..NavMapWaypoint::default()
            })
            .collect();
        let (mut ui, id, c) = centred_map(input);
        ui.catalogs.clone_from(&strings_ui().catalogs);
        run(&mut ui, 60);
        let bar = c.objective_scroll.expect("the bar");
        assert_eq!(ui.property(id, Property::ScrollChanged(bar, 2)), 1);
        assert_eq!(nav(&ui, id).objective_first_row, 2);
        let first = row_states(&ui, &c)[0].2.clone().unwrap_or_default();
        assert!(first.contains('3'), "{first:?}");
        let mut cursor = |msg: i32, row: usize| {
            let from = c.objectives[row].unwrap();
            let _ = ui.property(
                id,
                Property::FromChild {
                    msg,
                    from,
                    value: 0,
                },
            );
            nav(&ui, id).hovered_objective
        };
        assert_eq!(cursor(0x2c, 0), Some(0));
        assert_eq!(cursor(0x2c, 1), Some(1));
        assert_eq!(cursor(0x2d, 0), Some(1), "another row's");
        assert_eq!(cursor(0x2d, 1), None);
    }

    /// PT209: no click counts while the side panels slide, the briefing's
    /// Continue included.
    #[test]
    fn no_click_counts_while_the_side_panels_slide() {
        let mut input = switch_input();
        input.briefing = true;
        let (mut ui, id, c) = centred_map(input);
        run(&mut ui, 60);
        nav_mut(&mut ui, id).mover.start(1.0);
        for button in [c.legend_filter, c.label_button, c.continue_button] {
            click(&mut ui, id, button);
        }
        assert!(ui.contains(id), "Continue closed the map");
        let statics = nav(&ui, id).statics;
        assert_eq!((statics.filter_mode, statics.show_labels), (0, true));
    }

    /// A best-path record naming a zone makes it a mission zone: the
    /// mission filter shows, and the mission mode's shading takes it; a
    /// route without zones hides the filter and drops the mission mode.
    #[test]
    fn the_best_paths_zones_are_the_mission_zones() {
        use game_sim::protocol::fmtstr::{FmtValue, TAG_ZONE_ID};
        let mut input = switch_input();
        let mut route = route(&[0xa], 0);
        route.waypoints[0].marker.values.push(FmtValue::Value {
            tag: TAG_ZONE_ID,
            flags: 0,
            value: 0x99,
        });
        input.route = Some(route);
        let (mut ui, id, c) = centred_map(input);
        run(&mut ui, 2);
        assert_eq!(nav(&ui, id).mission_zone_ids, [0x99]);
        assert!(shown(&ui, c.mission_filter));
        click(&mut ui, id, c.mission_filter);
        // (Not while the side panels slide.)
        run(&mut ui, 60);
        click(&mut ui, id, c.mission_filter);
        assert_eq!(nav(&ui, id).statics.filter_mode, 3);
        // A new route without zones: the filter goes and the mode falls back.
        let mut input = switch_input();
        input.route = Some(route_with_stop_elsewhere());
        refresh_input(&mut ui, &input);
        run(&mut ui, 1);
        let m = nav(&ui, id);
        assert!(m.mission_zone_ids.is_empty());
        assert!(!shown(&ui, c.mission_filter));
        assert_eq!(m.statics.filter_mode, 0);
    }

    /// A route of two stops (no zone token): its second stop's marker is
    /// new, which is a change of the best path.
    fn route_with_stop_elsewhere() -> BestPath {
        route(&[0xa, 0xa], 0)
    }

    fn continues(ui: &mut Ui) -> usize {
        let mut n = 0;
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                && matches!(*r, crate::client::ClientRequest::MissionBriefingContinue)
            {
                n += 1;
            }
        });
        n
    }

    /// In the briefing the map has no close button but the briefing's text
    /// and its continue button and caption; the button's click asks the
    /// briefing to continue and closes the map.
    #[test]
    fn the_briefing_map_continues_on_its_button() {
        let mut ui = strings_ui();
        let briefing = NavMapInput {
            briefing: true,
            ..NavMapInput::default()
        };
        let id = window(&mut ui, briefing.clone());
        let (c, _) = map(&ui, id);
        let name =
            |ui: &Ui, n: Option<NodeId>| ui.node(n.expect("made")).map(|n| n.name().to_vec());
        assert_eq!(
            name(&ui, c.mission_briefing_text).as_deref(),
            Some(&b"MissionBriefingText"[..])
        );
        assert_eq!(
            name(&ui, c.continue_button).as_deref(),
            Some(&b"NavMapContinueButton"[..])
        );
        assert_eq!(
            name(&ui, c.continue_text).as_deref(),
            Some(&b"NavMapContinueText"[..])
        );
        let flags = ui.node(c.close_button.unwrap()).unwrap().flags;
        assert_eq!(flags & 3, 0, "no close button");
        let answer = ui.property(
            id,
            Property::FromChild {
                msg: 0x26,
                from: c.continue_button.unwrap(),
                value: 0,
            },
        );
        assert_eq!(answer, 1);
        assert_eq!(continues(&mut ui), 1);
        assert!(ui.node(id).is_none(), "closed");

        // Event 0xf continues it too; outside the briefing it is not taken.
        let id = window(&mut ui, briefing);
        assert!(on_event(&mut ui, id, 0xf));
        assert_eq!(continues(&mut ui), 1);
        assert!(ui.node(id).is_none());
        let id = window(&mut ui, NavMapInput::default());
        let (c, _) = map(&ui, id);
        assert!(c.continue_button.is_none());
        assert!(!on_event(&mut ui, id, 0xf));
        assert_eq!(continues(&mut ui), 0);
    }

    #[test]
    fn a_route_of_kind_7_or_8_hides_the_abort_button() {
        for (kind, hidden) in [(7, true), (8, true), (9, false)] {
            let mut ui = strings_ui();
            let mut r = route(&[], TEXT);
            r.field_50 = kind;
            let id = window(
                &mut ui,
                NavMapInput {
                    route: Some(r),
                    ..NavMapInput::default()
                },
            );
            let (c, _) = map(&ui, id);
            assert_eq!(shown(&ui, c.abort_button), !hidden, "kind {kind}");
            // A route without records lists nothing but has its title.
            assert!(row_states(&ui, &c).iter().all(|r| !r.0 && !r.1));
            let title = c.info_title.and_then(|t| node_text(&ui, t)).unwrap();
            assert_eq!(String::from_utf16_lossy(title), "Mission Manhattan");
        }
    }

    /// The mission's title and text, and the shown abort controls (the
    /// button, "yes", "no").
    fn abort_state(ui: &Ui, c: &Controls) -> (String, [bool; 3]) {
        (
            rich_text(ui, c.info_text),
            [c.abort_button, c.abort_yes_button, c.abort_no_button].map(|b| shown(ui, b)),
        )
    }

    /// The abort button asks with the mission's title; "no" brings the
    /// mission's text and the button back; "yes" tells the client which
    /// kind of mission goes and blanks the panel.
    #[test]
    fn the_abort_button_asks_before_the_mission_is_aborted() {
        for (multiplayer, question) in [(false, "Abort it?"), (true, "Leave it?")] {
            let mut ui = strings_ui();
            let input = NavMapInput {
                route: Some(route(&[0xa], TEXT)),
                multiplayer,
                ..NavMapInput::default()
            };
            let id = window(&mut ui, input);
            let (c, _) = map(&ui, id);
            let before = abort_state(&ui, &c);
            assert_eq!(before, ("Go to Manhattan.".into(), [true, false, false]));
            let _ = nav_requests(&mut ui);

            click(&mut ui, id, c.abort_button);
            let asked = (
                format!("Mission Manhattan\n{question}"),
                [false, true, true],
            );
            assert_eq!(abort_state(&ui, &c), asked);
            click(&mut ui, id, c.abort_no_button);
            assert_eq!(abort_state(&ui, &c), before);
            assert_eq!(nav_requests(&mut ui), []);

            click(&mut ui, id, c.abort_button);
            click(&mut ui, id, c.abort_yes_button);
            assert_eq!(
                nav_requests(&mut ui),
                [crate::client::ClientRequest::NavMapAbortMission(3)]
            );
            assert_eq!(abort_state(&ui, &c), (String::new(), [false; 3]));
            let row = row_states(&ui, &c).swap_remove(0);
            assert_eq!(row.2.as_deref(), Some(""));
        }
    }

    /// In the briefing "yes" also continues the briefing and closes the
    /// map.
    #[test]
    fn an_abort_in_the_briefing_ends_it() {
        let mut ui = strings_ui();
        let input = NavMapInput {
            route: Some(route(&[0xa], TEXT)),
            briefing: true,
            ..NavMapInput::default()
        };
        let id = window(&mut ui, input);
        let (c, _) = map(&ui, id);
        let _ = nav_requests(&mut ui);
        click(&mut ui, id, c.abort_button);
        click(&mut ui, id, c.abort_yes_button);
        assert_eq!(
            nav_requests(&mut ui),
            [
                crate::client::ClientRequest::NavMapAbortMission(3),
                crate::client::ClientRequest::MissionBriefingContinue,
            ]
        );
        assert!(ui.node(id).is_none(), "closed");
    }

    fn update(ui: &mut Ui, id: NodeId) {
        ui.with_widget(id, (), |w, ui| w.update(ui, id));
    }

    #[test]
    fn update_follows_the_waypoints_without_a_best_path_text() {
        let mut ui = strings_ui();
        // A route whose text has mad-lib 1 (no text) and two waypoints:
        // `Create` lists the route, the first update the waypoints.
        let id = window(
            &mut ui,
            NavMapInput {
                route: Some(route(&[0xa], 1)),
                waypoints: waypoints()[..2].to_vec(),
                ..NavMapInput::default()
            },
        );
        let (c, _) = map(&ui, id);
        assert_eq!(
            row_states(&ui, &c)[0].2.as_deref(),
            Some("OBJECTIVE 1\nDock at Manhattan")
        );
        assert!(!shown(&ui, c.clear_all_button));
        update(&mut ui, id);
        let (c, best_path) = map(&ui, id);
        assert!(!best_path);
        let rows = row_states(&ui, &c);
        assert_eq!(
            rows[0].2.as_deref(),
            Some("Player Waypoint 1\nNew York System\nSector 5E")
        );
        assert!(rows[1].0 && rows[1].1 && !rows[2].0 && !rows[2].1);
        assert!(shown(&ui, c.clear_all_button) && shown(&ui, c.clear_all_text));

        // With a best path text the rows stay on the route.
        let mut ui = strings_ui();
        let id = window(
            &mut ui,
            NavMapInput {
                route: Some(route(&[0xa], TEXT)),
                waypoints: waypoints()[..2].to_vec(),
                ..NavMapInput::default()
            },
        );
        update(&mut ui, id);
        let (c, best_path) = map(&ui, id);
        assert!(best_path);
        assert!(!shown(&ui, c.clear_all_button));
        assert_eq!(
            row_states(&ui, &c)[0].2.as_deref(),
            Some("OBJECTIVE 1\nDock at Manhattan")
        );
    }

    /// The open map reads the client's route each frame
    /// ([`refresh_input`]), keeping its briefing mode; a changed route
    /// (`G_bNavMapRouteChanged`, raised by `BestPathObjectivesChanged`)
    /// lists the new route's records at the next update, and an unchanged
    /// count leaves the rows as they are.
    #[test]
    fn a_changed_route_refreshes_the_rows() {
        let mut ui = strings_ui();
        let id = window(
            &mut ui,
            NavMapInput {
                briefing: true,
                route: Some(route(&[0xa], TEXT)),
                ..NavMapInput::default()
            },
        );
        let first = |ui: &Ui| {
            let (c, _) = map(ui, id);
            row_states(ui, &c)[0].2.clone()
        };
        assert_eq!(
            first(&ui).as_deref(),
            Some("OBJECTIVE 1\nDock at Manhattan")
        );
        // The first update's new waypoint count lists the rows once.
        update(&mut ui, id);
        // The client's route changes without a raise: the rows stay.
        let mut input = NavMapInput {
            route: Some(route(&[3], TEXT)),
            ..NavMapInput::default()
        };
        refresh_input(&mut ui, &input);
        update(&mut ui, id);
        assert_eq!(
            first(&ui).as_deref(),
            Some("OBJECTIVE 1\nDock at Manhattan")
        );
        let w = ui.node(id).and_then(|n| n.widget()).unwrap();
        assert!(
            w.as_any()
                .downcast_ref::<NeuroNetNavMap>()
                .unwrap()
                .input
                .briefing,
            "the map keeps its briefing mode"
        );
        // Raised: the new route's records.
        input.route_generation = 1;
        refresh_input(&mut ui, &input);
        update(&mut ui, id);
        assert_eq!(first(&ui).as_deref(), Some("Destroy the convoy"));
    }

    /// PT156: an answer of the server without a path shows the "no best
    /// path" text for 8 s; one with a path, and one from before the map
    /// opened, show nothing.
    #[test]
    fn a_missing_best_path_is_told_for_eight_seconds() {
        let mut ui = strings_ui();
        let mut input = NavMapInput {
            best_path_answer: (4, 1),
            ..NavMapInput::default()
        };
        let id = window(&mut ui, input.clone());
        let _ = ui.send_broadcast(id, 0xef01, 0, 0);
        ui.frame_time = 1.0;
        let mut told = |ui: &mut Ui, answer| {
            input.best_path_answer = answer;
            refresh_input(ui, &input);
            update(ui, id);
            shown(ui, map(ui, id).0.no_best_path_text)
        };
        assert!(!told(&mut ui, (4, 1)), "an answer before the map");
        assert!(!told(&mut ui, (5, 0)), "a path");
        for second in 1..8 {
            assert!(told(&mut ui, (6, 1)), "{second}");
        }
        assert!(!told(&mut ui, (6, 1)), "after 8 s");
        assert!(told(&mut ui, (7, 1)), "and again");
    }

    /// The interface's sound slots as they are asked for.
    #[derive(Default)]
    struct Slots(std::rc::Rc<std::cell::RefCell<Vec<u32>>>);

    impl neuron_client::ui::services::UiServices for Slots {
        fn play_or_rewind_ui_sound_slot(&mut self, slot: u32) {
            self.0.borrow_mut().push(slot);
        }
    }

    /// PT158: the side panels slide with their sound (slot 5), and take the
    /// clicks on them while they are open.
    #[test]
    fn the_side_panels_sound_and_take_their_clicks() {
        let mut ui = strings_ui();
        ui.mesh_loader = super::map::tests::ui_with(&[]).0.mesh_loader;
        let slots = Slots::default();
        let played = slots.0.clone();
        ui.services = Box::new(slots);
        let input = NavMapInput {
            route: Some(route(&[0xa, 3], TEXT)),
            ..NavMapInput::default()
        };
        let id = window(&mut ui, input);
        ui.set_position(id, v(0.0, 0.0, -1.0));
        let hit = |ui: &mut Ui, x: f32| {
            let mesh = ui.win_control(id).unwrap().mesh.as_ref().unwrap();
            let at = mesh.transform().translation;
            let ray = v(at.x + x, at.y + 0.1, at.z);
            ui.with_widget(id, false, |w, ui| w.hit_test(ui, id, ray))
        };
        assert!(hit(&mut ui, 0.2), "the map's own box");
        assert!(!hit(&mut ui, 0.5) && !hit(&mut ui, -0.5));
        let _ = ui.send_broadcast(id, 0xef01, 0, 0);
        for _ in 0..3 {
            update(&mut ui, id);
        }
        assert!(nav(&ui, id).side_panels_open);
        assert_eq!(*played.borrow(), [5], "once as they open");
        assert!(hit(&mut ui, 0.5) && hit(&mut ui, -0.5));
        assert!(!hit(&mut ui, 0.8) && !hit(&mut ui, -0.8));
    }

    /// PT158: the object tools' meshes are drawn at 1.7 times their size.
    #[test]
    fn the_object_tools_are_enlarged() {
        let (mut ui, _) = super::map::tests::ui_with(&[]);
        let id = window(&mut ui, NavMapInput::default());
        let c = nav(&ui, id).c.clone();
        let size = |b: Option<NodeId>| {
            let mesh = ui.win_control(b.unwrap()).unwrap().mesh.as_ref().unwrap();
            mesh.transform().rotation.m[0][0]
        };
        let tools = [
            c.in_zoom,
            c.out_zoom,
            c.set_waypoint,
            c.best_path,
            c.jump_gate,
            c.select_object,
            c.info,
            c.clear_waypoint,
        ];
        for tool in tools {
            assert_eq!(size(tool), 1.7);
        }
        assert_eq!(size(c.universe_button), 1.0);
    }

    #[test]
    fn the_statics_start_on_the_physical_map_with_labels() {
        let s = NavMapStatics::default();
        assert_eq!((s.filter_mode, s.zone_filter, s.show_labels), (0, 0, true));
    }
}
