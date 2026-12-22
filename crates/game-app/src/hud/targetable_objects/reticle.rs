//! `HudTargetableObjects::Render`'s marks (`hud_targetable_objects.cpp`):
//! `DrawContactMarkers` (the contacts' brackets and the lead markers of
//! the contacts the ship may lead), `DrawTargetReticle` (the waypoints'
//! diamonds and arrows, every scanned contact's edge arrow, the target's
//! reticle, the other players' name label places), `DrawOnScreenTarget`
//! (the reticle's corner, waypoint and hat tiles, its health and shield
//! bars, the range read-out, the captions' places and the target's lead
//! marker), `DrawOffScreenContact` (the edge arrows with their tiles, the
//! off-screen target's bars and the arrows' cursor pick),
//! `DrawWaypointArrow` and `HudIsWaypointObjectId`.
//!
//! The draw records its calls into a [`DrawList`] (D1284) and leaves the
//! pick the hovered record and the forced id ([`PickHover`]).
//!
//! The target's caption and toughness strings are [`super::labels`]'.
//! Not drawn yet: the other players' name labels (their places are kept;
//! P6.1).

#![allow(clippy::neg_cmp_op_on_partial_ord)]

use game_sim::object::ObjHandle;
use neuron_client::ui::camera::Camera;
use neuron_client::ui::pulse::palette;
use neuron_client::ui::services::MontageTile;
use neuron_client::ui::tree::{NodeId, Property, Ui};
use neuron_core::math::{Matrix, Transform, Vector, inverse_transform, mul_transform};

use super::aim::LeadMarker;
use super::contacts::{ContactRecord, ContactState, NavInputs};
use super::draw::{
    BarPlane, Captions, DrawList, LabelText, MeshRect, arrow_orientation, arrow_roll, blend_state,
    cursor_over, draw_bars, draw_contact_bracket, draw_waypoint_marker, e, edge_point, flat_state,
    r,
};
use super::labels::{CaptionString, LabelObject, TargetLabels};
use super::looks::{LookScene, ObjectLook};
use super::pick::{HoverRecord, PickHover};
use super::targeting::{Targeting, draw_range_label, reticle_label_point};
use crate::hud::caption::CaptionSystem;

/// The select pulse's length (`DrawOnScreenTarget`).
const SELECT_PULSE_SECONDS: f32 = 0.3;
/// The lock sound the select pulse plays on its first frame.
const LOCK_SOUND: u32 = 0x24;
/// The type bit of a waypoint.
const TYPE_WAYPOINT: u32 = 0x200;
/// The ship type bits.
const TYPE_SHIPS: u32 = 0x7f_0000;
/// The edge arrows' background bytes.
const ARROW_BACKGROUND: [u8; 3] = [0x0c, 0x3e, 0x7a];
/// A player ship nearer than this gets its name label.
const NAME_LABEL_RANGE: f32 = 3000.0;

/// The `ButtonMontage` tiles the draw reads (`FindButtonMontageTile`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tiles {
    pub current_target_corner: Option<MontageTile>,
    pub current_target_hat: Option<MontageTile>,
    pub waypoint_target: Option<MontageTile>,
    pub waypoint_arrow: Option<MontageTile>,
    pub loot_arrow: Option<MontageTile>,
    pub ns_target_arrow: Option<MontageTile>,
    pub ns_target_hat: Option<MontageTile>,
    pub player_arrow: Option<MontageTile>,
    pub current_target_arrow: Option<MontageTile>,
    pub current_target_arrow_outline: Option<MontageTile>,
    pub current_target_arrow_hat: Option<MontageTile>,
    pub ns_arrow_background: Option<MontageTile>,
    pub loot_arrow_background: Option<MontageTile>,
    pub waypoint_arrow_background: Option<MontageTile>,
    pub player_arrow_background: Option<MontageTile>,
}

impl Tiles {
    /// The constructor's lookups, in its order.
    pub fn find(ui: &mut Ui) -> Self {
        let mut f = |name: &[u8]| ui.montage_tile(name);
        Self {
            current_target_corner: f(b"CurrentTargetCorner"),
            current_target_hat: f(b"CurrentTargetHat"),
            waypoint_target: f(b"WaypointTarget"),
            waypoint_arrow: f(b"WaypointArrow"),
            loot_arrow: f(b"LootArrow"),
            ns_target_arrow: f(b"NSTargetArrow"),
            ns_target_hat: f(b"NSTargetHat"),
            player_arrow: f(b"PlayerArrow"),
            current_target_arrow: f(b"CurrentTargetArrow"),
            current_target_arrow_outline: f(b"CurrentTargetArrowOutline"),
            current_target_arrow_hat: f(b"CurrentTargetArrowHat"),
            ns_arrow_background: f(b"NSArrowBackground"),
            loot_arrow_background: f(b"LootArrowBackground"),
            waypoint_arrow_background: f(b"WaypointArrowBackground"),
            player_arrow_background: f(b"PlayerArrowBackground"),
        }
    }
}

/// The meshes' boxes the bars and labels read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Boxes {
    /// `HealthBarRect`, `ShieldBarRect` (the off-screen target's bars).
    pub health_bar: MeshRect,
    pub shield_bar: MeshRect,
    /// `ReticleRect` (its top is the reticle's height).
    pub reticle: MeshRect,
    /// `ReticleHealthRect`, `ReticleShieldsRect`.
    pub reticle_health: MeshRect,
    pub reticle_shields: MeshRect,
    /// `WaypointReticleWidth`, `WaypointReticleHeight`.
    pub waypoint_reticle_width: f32,
    pub waypoint_reticle_height: f32,
}

/// What the marks read of the frame.
pub struct MarkFrame<'a> {
    pub scene: &'a LookScene,
    /// The scan entries' objects (parallel to `scene.scans`).
    pub handles: &'a [Option<ObjHandle>],
    pub contacts: &'a ContactState,
    pub nav: &'a NavInputs,
    /// The comm's watched speakers (`HudCommIsWatchedObjectId`).
    pub comm_watched: [u32; 2],
    /// The listener camera's world transform.
    pub listener: Transform,
    pub cursor: (i32, i32),
    /// `GetClientFrameTimeCapped`.
    pub frame_time: f64,
    /// What the caption and the toughness read of the ship's target.
    pub target_label: Option<&'a LabelObject>,
    /// The system the caption's location line names.
    pub system: Option<CaptionSystem>,
}

/// What the marks write.
pub struct MarkOut<'a> {
    pub list: &'a mut DrawList,
    pub state: &'a mut Targeting,
    pub hover: &'a mut PickHover,
    pub leads: &'a mut Vec<LeadMarker>,
    pub tiles: &'a Tiles,
    pub boxes: &'a Boxes,
    /// The strings the labels draw and the caption's cache.
    pub captions: &'a mut Captions,
    pub labels: &'a mut TargetLabels,
}

/// The FCOMP triple: all three components equal (ordered).
fn same_position(a: Vector, b: Vector) -> bool {
    a.x == b.x && a.y == b.y && a.z == b.z
}

/// `HUD_Waypoint::IsWaypointAt(pos)`: the HUD waypoint's object within 2
/// on each axis (dx unrounded, dy and dz stored as floats).
fn is_waypoint_at(hud_waypoint: Option<Vector>, pos: Vector) -> bool {
    let Some(w) = hud_waypoint else { return false };
    let dx = e(w.x) - e(pos.x);
    let dy = r(e(w.y) - e(pos.y));
    let dz = r(e(w.z) - e(pos.z));
    dx.abs() < 2.0 && e(dy).abs() < 2.0 && e(dz).abs() < 2.0
}

/// `HudIsWaypointObjectId(id)`: the player's first waypoint lies on the
/// HUD waypoint or names the object; else the best path's first point
/// resolves onto the HUD waypoint or to the object.
#[must_use]
pub fn is_waypoint_object_id(nav: &NavInputs, hud_waypoint: Option<Vector>, id: u32) -> bool {
    if let Some(w) = nav.player_waypoints.first() {
        if is_waypoint_at(hud_waypoint, w.position) {
            return true;
        }
        if w.object_id != 0 && w.object_id == id {
            return true;
        }
    }
    let Some(point) = nav.best_path.first() else {
        return false;
    };
    let Some(point) = point else { return false };
    if let Some((position, _)) = point.resolved
        && is_waypoint_at(hud_waypoint, position)
    {
        return true;
    }
    point.object_id != 0 && point.object_id == id
}

fn with_alpha(colour: u32, alpha: u8) -> [u8; 4] {
    let mut b = colour.to_le_bytes();
    b[3] = alpha;
    b
}

/// `DrawContactMarkers`: with a scanner and the player's ship, the flat 2D
/// state, then every scan entry's record that has type bits and is neither
/// the ship's target nor the best path's object: its colour (cyan, the
/// reputation colour with the player in the ship bucket, white for type
/// 0x10000000; the hot contact pulsed unless picking is blocked, any other
/// faded with distance), its bracket (types 0x107f0000, the best path's
/// object and watch-listed objects), and for an on-screen contact the
/// ship may lead (a hostile ship, a missile targeting the player, type
/// 0x4000000) a lead marker.
pub fn draw_contact_markers(
    ui: &Ui,
    frame: &MarkFrame<'_>,
    out: &mut MarkOut<'_>,
    pick_blocked: bool,
) {
    let scene = frame.scene;
    if !scene.scanner || scene.player.is_none() || !scene.player_ship {
        return;
    }
    let target_id = scene.target.as_ref().map_or(0, |(_, t)| t.id);
    flat_state(out.list);
    for (index, entry) in scene.scans.iter().enumerate() {
        let (Some(look), Some(Some(h))) = (entry, frame.handles.get(index)) else {
            continue;
        };
        // The scan index doubles as the record's (D1300).
        let Some(record) = frame.contacts.contacts.get(index) else {
            continue;
        };
        if record.type_flags == 0 || look.id == target_id || record.is_best_path {
            continue;
        }
        let mut colour = palette::IDLE;
        let mut hostile = false;
        if let Some(rep) = look.reputation {
            colour = rep;
            hostile = look.hostile;
        }
        let type_flags = record.type_flags;
        let white = type_flags & 0x1000_0000 != 0;
        if white {
            colour = 0xffff_ffff;
        }
        let mut rgba = colour.to_le_bytes();
        if record.hot {
            if !pick_blocked {
                rgba = ui.pulse.blend_from(colour).to_le_bytes();
            }
        } else {
            // One of HUD_Comm's watched objects is amber.
            if crate::hud::comm::is_watched_object_id(frame.comm_watched, look.id) {
                rgba = palette::AMBER.to_le_bytes();
            }
            let mut fade = e(1.25_f32) - e(record.distance) * e(0.0004_f32);
            if white {
                fade *= e(0.5_f32);
            }
            fade = fade.clamp(0.0, 1.0);
            let alpha = neuron_core::num::trunc_to_i32(f64::from(rgba[3]) * fade);
            rgba[3] = alpha as u8;
        }
        if type_flags & 0x107f_0000 != 0 || record.is_best_path || record.watch_listed {
            draw_contact_bracket(out.list, record, rgba, hostile, record.watch_listed);
        }
        if !record.on_screen {
            continue;
        }
        let leads = if type_flags & TYPE_SHIPS != 0 {
            hostile
        } else if type_flags & 0x100_0000 != 0 {
            look.targets_player
        } else {
            type_flags & 0x400_0000 != 0
        };
        if !leads {
            continue;
        }
        if let Some((lead_world, lead_screen)) = look.lead {
            out.leads.push(LeadMarker {
                target: *h,
                lead_world,
                lead_screen,
            });
        }
    }
}

/// `DrawWaypointArrow(record)`: the waypoint's direction from the listener
/// camera, the arrow where it leaves the view (0.945 of the edges), its
/// background and violet arrow at 0.06 with both tiles; the cursor within
/// its pick radius makes the record the hover pick.
fn draw_waypoint_arrow(
    cam: &Camera,
    frame: &MarkFrame<'_>,
    out: &mut MarkOut<'_>,
    record: &ContactRecord,
    which: HoverRecord,
) {
    let local = inverse_transform(&frame.listener, record.world);
    let point = edge_point(cam, local, 0.945, 0.945);
    if out.tiles.waypoint_arrow.is_some() && out.tiles.waypoint_arrow_background.is_some() {
        let background = [
            ARROW_BACKGROUND[0],
            ARROW_BACKGROUND[1],
            ARROW_BACKGROUND[2],
            0xff,
        ];
        out.list.tile(
            out.tiles.waypoint_arrow_background,
            point,
            background,
            0.06,
            0,
            0.0,
        );
        out.list.tile(
            out.tiles.waypoint_arrow,
            point,
            palette::ORANGE.to_le_bytes(),
            0.06,
            0,
            0.0,
        );
    }
    if cursor_over(cam, point, 0.027_33, frame.cursor) {
        out.hover.record = Some(which);
        out.hover.override_id = 0;
    }
}

/// `DrawTargetReticle`: the range text shown for the draws and the forced
/// pick cleared; without a scanner or a player the text hidden again and
/// nothing more; without a player ship nothing more. The ship's target
/// restarts the select pulse when it changes and may sit on either
/// waypoint. The waypoints not targeted get their diamond and caption on
/// screen or their arrow off it; every scan entry's contact its edge arrow
/// off screen, the reticle when it is the target (not a waypoint), and a
/// player's ship within 3000 its name label. A target the scan
/// did not draw gets a fresh record, drawn on or off screen. The text is
/// hidden at the end.
pub fn draw_target_reticle(
    ui: &mut Ui,
    label: NodeId,
    frame: &MarkFrame<'_>,
    out: &mut MarkOut<'_>,
) {
    ui.property(label, Property::Hidden(false));
    out.hover.override_id = 0;
    let scene = frame.scene;
    if !scene.scanner || scene.player.is_none() {
        ui.property(label, Property::Hidden(true));
        return;
    }
    if !scene.player_ship {
        return;
    }
    let contacts = frame.contacts;
    let mut target_id = 0;
    let mut waypoint_done = false;
    let mut target_best_path = false;
    let mut target_seen = false;
    let mut target_waypoint = false;
    match &scene.target {
        Some((_, t)) => {
            target_id = t.id;
            if out.state.last_target_id != t.id {
                out.state.select_pulse = 0.0;
                out.state.last_target_id = t.id;
            }
            if contacts.waypoint.valid && same_position(t.position, contacts.waypoint.world) {
                waypoint_done = true;
                target_seen = true;
                target_waypoint = true;
            }
            if contacts.best_path.valid && same_position(t.position, contacts.best_path.world) {
                target_best_path = true;
                target_seen = true;
                target_waypoint = true;
            }
        }
        None => out.state.last_target_id = 0,
    }
    let cam = ui.camera;
    for (record, done, text, which) in [
        (
            &contacts.waypoint,
            waypoint_done,
            LabelText::Waypoint,
            HoverRecord::Waypoint,
        ),
        (
            &contacts.best_path,
            target_best_path,
            LabelText::BestPath,
            HoverRecord::BestPath,
        ),
    ] {
        if done || !record.valid {
            continue;
        }
        if record.on_screen {
            draw_waypoint_marker(out.list, record, palette::ORANGE.to_le_bytes());
            let y = e(record.screen.y) - e(record.screen_radius) * 1.1;
            let point = reticle_label_point(&cam, e(record.screen.x), y);
            ui.property(label, Property::Position(point));
            out.list.label(text, point);
        } else {
            draw_waypoint_arrow(&cam, frame, out, record, which);
        }
    }
    for (index, entry) in scene.scans.iter().enumerate() {
        let (Some(look), Some(Some(h))) = (entry, frame.handles.get(index)) else {
            continue;
        };
        let Some(record) = contacts.contacts.get(index) else {
            continue;
        };
        let is_target = look.id == target_id;
        if is_target {
            target_seen = true;
        }
        if !record.on_screen {
            draw_off_screen_contact(&cam, frame, out, look, record, is_target);
            continue;
        }
        if is_target {
            if !target_waypoint {
                draw_on_screen_target(ui, label, frame, out, *h, look, record);
            }
            continue;
        }
        if !record.player_ship || !(record.distance < NAME_LABEL_RANGE) {
            continue;
        }
        let y = e(record.screen.y) - e(record.screen_radius) - e(2.0_f32);
        let point = reticle_label_point(&cam, e(record.screen.x), y);
        if !look.ship {
            continue;
        }
        ui.property(label, Property::Position(point));
        if let Some(pilot) = scene.pilots.get(&look.id) {
            out.labels.name_label(ui, out.captions, look.id, pilot);
            out.list.label(LabelText::PlayerName(look.id), point);
        }
    }
    if target_seen && !target_waypoint {
        ui.property(label, Property::Hidden(true));
        return;
    }
    let Some((h, look)) = scene.target.as_ref() else {
        ui.property(label, Property::Hidden(true));
        return;
    };
    let mut record = ContactRecord {
        valid: true,
        type_flags: look.type_bits.unwrap_or(0),
        world: look.position,
        player_ship: look.player_ship,
        ..ContactRecord::default()
    };
    if record.type_flags & 0x107f_fdff != 0 {
        record.watch_listed = look.watch_listed;
    }
    let on_screen = look.projection.on_screen();
    if let Some((screen, radius)) = on_screen {
        record.screen = screen;
        record.screen_radius = radius;
    }
    record.distance = look.projection.distance;
    record.is_best_path =
        contacts.best_path.valid && same_position(look.position, contacts.best_path.world);
    record.is_waypoint =
        contacts.waypoint.valid && same_position(look.position, contacts.waypoint.world);
    if on_screen.is_some() {
        draw_on_screen_target(ui, label, frame, out, *h, look, &record);
    } else {
        draw_off_screen_contact(&cam, frame, out, look, &record, true);
    }
    ui.property(label, Property::Hidden(true));
}

/// `DrawOnScreenTarget(object, record)`: a ship-typed record needs a ship
/// with an affiliation; the HUD waypoint's object counts as a waypoint.
/// The reticle's scale follows the bracket (eased in from 0.25 by the
/// select pulse, which also grows the corner and hat offsets; its lock
/// sound on the first frame); violet for a waypoint or the best path's
/// object, else the marker colour. A non-waypoint gets the four corner
/// tiles, a waypoint the waypoint tile faded by its distance from the
/// centre; a watch-listed or best-path non-waypoint the hat. The health
/// and shield bars under the reticle's transform (a waypoint's 0.003 right
/// and 0.04 down); a waypoint record's range and caption, else the range
/// below the centre, the caption above it ([`TargetLabels::update_caption`];
/// the best path's caption higher still) and a ship's toughness
/// ([`TargetLabels::update_toughness`]); a record of no type bits in
/// 0xfdff the ship's lead marker on it.
#[allow(clippy::too_many_lines)]
fn draw_on_screen_target(
    ui: &mut Ui,
    label: NodeId,
    frame: &MarkFrame<'_>,
    out: &mut MarkOut<'_>,
    h: ObjHandle,
    look: &ObjectLook,
    record: &ContactRecord,
) {
    let mut type_bits = record.type_flags;
    if !look.passes_ship_gate(type_bits) {
        return;
    }
    let waypoint_object = is_waypoint_object_id(frame.nav, frame.scene.hud_waypoint, look.id);
    if waypoint_object {
        type_bits = TYPE_WAYPOINT;
    }
    let hat = record.watch_listed || record.is_best_path;
    let mut scale = r(1.0 - (1.0 - e(record.screen_radius) / e(100.0_f32)) * 0.25);
    let (mut corner, mut hat_offset) = (Vector::new(0.08, 0.05, 0.0), Vector::new(0.091, 0.0, 0.0));
    let state = &mut *out.state;
    if state.select_pulse < SELECT_PULSE_SECONDS {
        if state.select_pulse == 0.0 {
            ui.services.play_or_rewind_ui_sound_slot(LOCK_SOUND);
        }
        let pulse = frame.frame_time + e(state.select_pulse);
        state.select_pulse = r(pulse);
        let fraction = pulse / e(SELECT_PULSE_SECONDS);
        if fraction < 1.0 {
            if scale > 0.25 {
                scale = r((e(scale) - e(0.25_f32)) * fraction + e(0.25_f32));
            }
            let zero = r(e(0.0_f32) * fraction);
            corner = Vector::new(r(e(0.08_f32) * fraction), r(e(0.05_f32) * fraction), zero);
            hat_offset = Vector::new(r(fraction * e(0.091_f32)), zero, zero);
        }
    }
    let cam = ui.camera;
    let p = reticle_label_point(&cam, e(record.screen.x), e(record.screen.y));
    let mut reticle = Transform::new(neuron_core::math::scale(&Matrix::IDENTITY, scale), p);
    let waypoint = type_bits & TYPE_WAYPOINT != 0;
    let mut colour = if waypoint || record.is_best_path {
        palette::ORANGE
    } else {
        look.marker_colour()
    };
    let watched = crate::hud::comm::is_watched_object_id(frame.comm_watched, look.id);
    if watched {
        colour = palette::AMBER;
    }
    let rgba = colour.to_le_bytes();
    let sub = |a: f32, b: f32| r(e(a) - e(b));
    let add = |a: f32, b: f32| r(e(a) + e(b));
    if !waypoint {
        if out.tiles.current_target_corner.is_some() {
            let tile = out.tiles.current_target_corner;
            let size = r(e(scale) * e(0.04_f32));
            let neg_x = -corner.x;
            let top_right = Vector::new(add(corner.x, p.x), add(corner.y, p.y), add(corner.z, p.z));
            out.list.tile(tile, top_right, rgba, size, 1, 0.0);
            let bottom_left =
                Vector::new(sub(p.x, corner.x), sub(p.y, corner.y), sub(p.z, corner.z));
            out.list.tile(tile, bottom_left, rgba, size, 2, 0.0);
            let top_left = Vector::new(add(p.x, neg_x), add(p.y, corner.y), add(p.z, corner.z));
            out.list.tile(tile, top_left, rgba, size, 0, 0.0);
            let bottom_right = Vector::new(sub(p.x, neg_x), sub(p.y, corner.y), sub(p.z, corner.z));
            out.list.tile(tile, bottom_right, rgba, size, 3, 0.0);
        }
    } else if out.tiles.waypoint_target.is_some() {
        let size = r(e(scale) * e(0.25_f32));
        let mut fade = (e(p.y) * e(p.y) + e(p.x) * e(p.x)) * e(4.0_f32) - e(0.01_f32);
        fade *= e(3.448_28_f32);
        fade = fade.clamp(0.0, 1.0);
        let alpha = neuron_core::num::trunc_to_i32((1.0 - fade) * 150.0 + fade * e(255.0_f32));
        out.list.tile(
            out.tiles.waypoint_target,
            p,
            with_alpha(colour, alpha as u8),
            size,
            0,
            0.0,
        );
    }
    if hat && !waypoint {
        let left = Vector::new(
            sub(p.x, hat_offset.x),
            sub(p.y, hat_offset.y),
            sub(p.z, hat_offset.z),
        );
        out.list
            .tile(out.tiles.current_target_hat, left, rgba, 0.04, 0, 0.0);
        let right = Vector::new(
            add(hat_offset.x, p.x),
            add(hat_offset.y, p.y),
            add(hat_offset.z, p.z),
        );
        out.list
            .tile(out.tiles.current_target_hat, right, rgba, 0.04, 1, 0.0);
    }
    if waypoint {
        reticle.translation.x = r(e(reticle.translation.x) + e(0.003_f32));
        reticle.translation.y = r(e(reticle.translation.y) - e(0.04_f32));
    }
    let modelview = mul_transform(&reticle, &cam.world_transform());
    draw_bars(
        out.list,
        modelview,
        BarPlane::Xy,
        out.boxes.reticle_health,
        out.boxes.reticle_shields,
        &look.bars,
    );
    let height = e(out.boxes.reticle.top);
    let width = e(out.boxes.reticle.width);
    let at_y = |y: f64| Vector::new(p.x, r(y), p.z);
    let distance = neuron_core::num::trunc_to_i32(e(record.distance));
    if record.type_flags & TYPE_WAYPOINT != 0 {
        let range = at_y(height * e(0.4_f32) * e(scale) + e(p.y));
        draw_range_label(ui, label, 0.0, distance, range);
        out.list.label(LabelText::Range, range);
        let caption = at_y(height * e(0.8_f32) * e(scale) + e(p.y));
        ui.property(label, Property::Position(caption));
        let text = if record.is_waypoint {
            LabelText::Waypoint
        } else {
            LabelText::BestPath
        };
        out.list.label(text, caption);
        return;
    }
    let range = at_y((height * e(0.5_f32) - height * 0.1) * e(scale) + e(p.y));
    draw_range_label(ui, label, look.radius, distance, range);
    out.list.label(LabelText::Range, range);
    let target_label = frame.target_label.filter(|o| o.id == look.id);
    if look.simple {
        let mut caption = LabelText::TargetName;
        if let Some(o) = target_label {
            let which =
                out.labels
                    .update_caption(ui, out.captions, o, frame.system, frame.frame_time);
            if which == CaptionString::Info {
                caption = LabelText::TargetInfo;
            }
        }
        let mut y = r((height * 0.05 + height * e(0.5_f32)) * e(scale) + e(p.y));
        if waypoint_object {
            y = r(e(y) + e(0.03_f32));
        }
        let point = Vector::new(p.x, y, p.z);
        ui.property(label, Property::Position(point));
        out.list.label(caption, point);
        if record.is_best_path {
            let y = if waypoint_object {
                r(height * e(scale) + e(p.y))
            } else {
                r((height * 0.2 + height * e(0.5_f32)) * e(scale) + e(p.y))
            };
            let point = Vector::new(p.x, y, p.z);
            ui.property(label, Property::Position(point));
            out.list.label(LabelText::BestPath, point);
        }
    }
    if look.ship {
        if let Some(o) = target_label {
            out.labels.update_toughness(ui, out.captions, o.toughness);
        }
        let y = r((height * e(0.5_f32) - height * 0.16) * e(scale) + e(p.y));
        let x = r((width * e(0.5_f32) - width * 0.13) * e(scale) + e(p.x));
        let point = Vector::new(x, y, p.z);
        ui.property(label, Property::Position(point));
        out.list.label(LabelText::Toughness, point);
    }
    if record.type_flags & 0xfdff == 0
        && let Some((lead_world, lead_screen)) = look.lead
    {
        out.leads.push(LeadMarker {
            target: h,
            lead_world,
            lead_screen,
        });
    }
}

/// `DrawOffScreenContact(object, record, is_target)`: a ship-typed record
/// needs a ship with an affiliation. A contact that is not the target
/// shows only with the hat, as a player's ship or when hostile (attitude
/// at or below -0.6), never for a planet, docking ring, jump gate or
/// waypoint record; the target (a waypoint when the HUD waypoint points at
/// it) restarts its select pulse. The alpha fades a non-target from 500
/// (loot) or 1500 out; the arrow sits where the direction leaves the view
/// (0.89 of the side edge, 0.855 of the top or bottom), turned by its roll
/// (none for a waypoint). A non-target's arrow tiles (loot, player or NS);
/// a waypoint's pair, whose cursor pick makes the record the hover pick;
/// the target's hat and arrow tiles and its bars; a non-target's hat. The
/// cursor over a non-target's arrow forces its pick.
#[allow(clippy::too_many_lines)]
fn draw_off_screen_contact(
    cam: &Camera,
    frame: &MarkFrame<'_>,
    out: &mut MarkOut<'_>,
    look: &ObjectLook,
    record: &ContactRecord,
    is_target: bool,
) {
    let type_flags = record.type_flags;
    if !look.passes_ship_gate(type_flags) {
        return;
    }
    let loot = (type_flags >> 28) & 1 != 0;
    let docking_ring = (type_flags >> 5) & 1 != 0;
    let jump_gate = (type_flags >> 6) & 1 != 0;
    let player_ship = record.player_ship;
    let planet = (type_flags >> 1) & 1 != 0;
    let watched = crate::hud::comm::is_watched_object_id(frame.comm_watched, look.id);
    let hat = record.watch_listed || record.is_best_path;
    let mut waypoint = (type_flags >> 9) & 1 != 0;
    let attitude = if frame.scene.player.is_some() {
        look.attitude
    } else {
        0.0
    };
    if is_target {
        if is_waypoint_object_id(frame.nav, frame.scene.hud_waypoint, look.id) {
            waypoint = true;
        }
        out.state.select_pulse = 0.0;
    } else {
        if !hat && !player_ship && !(attitude <= -0.6) {
            return;
        }
        if planet || docking_ring || jump_gate || record.is_best_path || record.is_waypoint {
            return;
        }
    }
    let mut fade = 1.0;
    if !is_target {
        let start: f32 = if loot { 500.0 } else { 1500.0 };
        if record.distance > start {
            fade = 1.0 - (e(record.distance) - e(start)) * 0.001;
        }
    }
    fade = fade.clamp(0.0, 1.0);
    let alpha = neuron_core::num::trunc_to_i32(fade * e(255.0_f32)) as u8;
    let background = [
        ARROW_BACKGROUND[0],
        ARROW_BACKGROUND[1],
        ARROW_BACKGROUND[2],
        alpha,
    ];
    blend_state(out.list);
    let mut colour = if waypoint {
        palette::ORANGE
    } else {
        look.marker_colour()
    };
    if watched {
        colour = palette::AMBER;
    }
    let rgba = with_alpha(colour, alpha);
    let orientation = arrow_orientation(look.local);
    let point = edge_point(cam, look.local, 0.89, 0.855);
    let roll = if waypoint {
        0.0
    } else {
        arrow_roll(&orientation)
    };
    let angle = r(e(roll) + e(std::f32::consts::PI) - e(std::f32::consts::FRAC_PI_4));
    let tiles = out.tiles;
    let pair =
        |list: &mut DrawList, back: Option<MontageTile>, front: Option<MontageTile>, size: f32| {
            list.tile(back, point, background, size, 0, angle);
            list.tile(front, point, rgba, size, 0, angle);
        };
    if !is_target {
        let mut player_tiles = false;
        if loot {
            if tiles.loot_arrow.is_some() && tiles.loot_arrow_background.is_some() {
                pair(
                    out.list,
                    tiles.loot_arrow_background,
                    tiles.loot_arrow,
                    0.05,
                );
            }
            player_tiles = player_ship;
        } else if waypoint {
            player_tiles = player_ship;
        } else if player_ship {
            player_tiles = true;
        } else if tiles.ns_target_arrow.is_some() && tiles.ns_arrow_background.is_some() {
            pair(
                out.list,
                tiles.ns_arrow_background,
                tiles.ns_target_arrow,
                0.05,
            );
        }
        if player_tiles && tiles.player_arrow.is_some() && tiles.player_arrow_background.is_some() {
            pair(
                out.list,
                tiles.player_arrow_background,
                tiles.player_arrow,
                0.05,
            );
        }
    }
    if waypoint {
        if tiles.waypoint_arrow.is_some() && tiles.waypoint_arrow_background.is_some() {
            let size = if is_target { 0.1 } else { 0.05 };
            out.list.tile(
                tiles.waypoint_arrow_background,
                point,
                background,
                size,
                0,
                0.0,
            );
            out.list
                .tile(tiles.waypoint_arrow, point, rgba, size, 0, 0.0);
            if cursor_over(cam, point, 0.027_33, frame.cursor) {
                out.hover.record = Some(HoverRecord::Contact(*record));
                out.hover.override_id = 0;
            }
        }
        if is_target {
            return;
        }
    } else if is_target {
        if tiles.current_target_arrow.is_some()
            && tiles.current_target_arrow_outline.is_some()
            && tiles.player_arrow.is_some()
            && tiles.current_target_arrow_hat.is_some()
        {
            if hat {
                out.list
                    .tile(tiles.current_target_arrow_hat, point, rgba, 0.1, 0, angle);
            }
            let second = if player_ship {
                out.list
                    .tile(tiles.player_arrow, point, background, 0.1, 0, angle);
                tiles.player_arrow
            } else {
                out.list
                    .tile(tiles.current_target_arrow, point, background, 0.1, 0, angle);
                tiles.current_target_arrow_outline
            };
            out.list.tile(second, point, rgba, 0.1, 0, angle);
        }
        let arrow = Transform::new(orientation, point);
        let modelview = mul_transform(&arrow, &ui_camera_world(cam));
        draw_bars(
            out.list,
            modelview,
            BarPlane::Xz,
            out.boxes.health_bar,
            out.boxes.shield_bar,
            &look.bars,
        );
        return;
    } else if hat && tiles.ns_target_hat.is_some() {
        out.list
            .tile(tiles.ns_target_hat, point, rgba, 0.05, 0, angle);
    }
    if cursor_over(cam, point, 0.03, frame.cursor) {
        out.hover.override_id = record.object_id;
        out.hover.record = None;
    }
}

/// The Win3D camera's world transform (`Win3DGetCamera()->World`).
fn ui_camera_world(cam: &Camera) -> Transform {
    cam.world_transform()
}

#[cfg(test)]
mod tests;
