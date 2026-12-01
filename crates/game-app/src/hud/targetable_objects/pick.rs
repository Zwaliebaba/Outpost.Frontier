//! `HudTargetableObjects`' pick (`hud_targetable_objects.cpp`):
//! `PickUnderCursor`, `PickRayTarget`, `FindPickableNearCursor` and
//! `FindHostileContactNearCursor`, over the scene the rebuild reads
//! ([`super::contacts::ContactScene`]).
//!
//! The camera ray the pick resolves is the one `Render` cast at its cursor
//! (`RayHit`): the C++ casts it again at the click's cursor (D1283).

use neuron_core::math::Vector;

use super::contacts::{
    ContactRecord, ContactScene, ContactState, Parent, RAY_RADII, TYPE_UNTARGETABLE,
    cursor_in_bracket, distance_sq_zyx, rebuild_contacts, round,
};
use crate::player_target::SUBOBJ_ID_NONE;

/// The radar range assumed without a scanner (`kDefaultRadarRange`).
const DEFAULT_RADAR_RANGE: f32 = 2500.0;
/// `FindPickableNearCursor`'s first best distance.
const PICKABLE_FAR: f32 = 1.0e20;
/// `FindPickableNearCursor`'s reach.
const PICKABLE_REACH: f32 = 11000.0;
/// `FindHostileContactNearCursor`'s slack on the squared radius.
const HOSTILE_SLACK: f32 = 0.003;
/// The type bit of a hostile contact the pick assists to (a ship's).
const TYPE_HOSTILE_SHIP: u32 = 0x1_0000;
/// The type bits a ray object is picked by at any distance.
const TYPE_ANY_DISTANCE: u32 = 7;

/// The waypoint the `Render` draw found under the cursor
/// (`G_HudHoverRecord`): one of the two records, or a contact's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HoverRecord {
    Waypoint,
    BestPath,
    Contact(ContactRecord),
}

/// What the draw leaves the pick: an object id it forces
/// (`G_HudPickOverrideId`, 0 for none: an off-screen arrow under the
/// cursor) and the hovered waypoint record (a waypoint arrow under it),
/// written by [`super::reticle`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PickHover {
    pub override_id: u32,
    pub record: Option<HoverRecord>,
}

/// A waypoint the pick selects (`HudWaypointSelectPlayerWaypoint(0)`,
/// `HudWaypointSelectBestPath(0)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavSelect {
    PlayerWaypoint,
    BestPath,
}

/// What `PickUnderCursor` leaves: its answer, `PickId`, `PickSubObjId`,
/// the waypoint it selected (not quiet only), and whether the hostile
/// contact took over ("Used Hostile Pick Assistance!").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickResult {
    pub picked: bool,
    pub id: u32,
    pub sub_obj_id: u16,
    pub nav_select: Option<NavSelect>,
    pub hostile_assist: bool,
}

impl PickResult {
    fn none() -> Self {
        Self {
            picked: false,
            id: 0,
            sub_obj_id: SUBOBJ_ID_NONE,
            nav_select: None,
            hostile_assist: false,
        }
    }
}

/// `PickUnderCursor(quiet)`: nothing without the player's ship; a forced
/// id; a hovered waypoint (selected unless quiet, the answer "not
/// quiet"); else the contacts rebuilt at the cursor, and the nav
/// waypoint's bracket, else the best path's, under the cursor wins unless
/// a hot contact's bracket is not larger; else the hot contact (a solar's
/// known parent for it); else the camera ray's object ([`pick_ray_target`])
/// or the nearest pickable solar near the cursor
/// ([`find_pickable_near_cursor`]); then a hostile contact under the cursor
/// ([`find_hostile_contact_near_cursor`]) nearer the camera takes over.
pub fn pick_under_cursor(
    state: &mut ContactState,
    scene: &ContactScene,
    hover: &PickHover,
    cursor: (i32, i32),
    quiet: bool,
) -> PickResult {
    let mut out = PickResult::none();
    if !scene.player.is_some_and(|p| p.ship) {
        return out;
    }
    if hover.override_id != 0 {
        out.id = hover.override_id;
        out.picked = true;
        return out;
    }
    let hovered = |nav: HoverRecord, mark: fn(&ContactRecord) -> bool| match hover.record {
        Some(HoverRecord::Contact(r)) => mark(&r),
        Some(h) => h == nav,
        None => false,
    };
    for (nav, mark, select) in [
        (
            HoverRecord::Waypoint,
            (|r: &ContactRecord| r.is_waypoint) as fn(&ContactRecord) -> bool,
            NavSelect::PlayerWaypoint,
        ),
        (
            HoverRecord::BestPath,
            |r: &ContactRecord| r.is_best_path,
            NavSelect::BestPath,
        ),
    ] {
        if hovered(nav, mark) {
            if !quiet {
                out.nav_select = Some(select);
                out.picked = true;
            }
            return out;
        }
    }

    rebuild_contacts(state, scene, cursor);
    let in_bracket =
        |r: &ContactRecord| r.on_screen && cursor_in_bracket(r.screen, r.screen_radius, cursor);
    let record = if in_bracket(&state.waypoint) {
        Some((state.waypoint, NavSelect::PlayerWaypoint))
    } else if in_bracket(&state.best_path) {
        Some((state.best_path, NavSelect::BestPath))
    } else {
        None
    };
    if let Some((record, select)) = record
        && (state.hot_index < 0 || state.hot_screen_radius > record.screen_radius)
    {
        if !quiet {
            out.nav_select = Some(select);
        }
        out.picked = !quiet;
        return out;
    }

    if let Some(index) = state.hot()
        && let Some(Some(hot)) = scene.scans.get(index)
    {
        out.id = match hot.parent {
            Parent::Known { id, .. } => id,
            Parent::None | Parent::Unknown => hot.id,
        };
        out.picked = out.id != 0;
        return out;
    }

    (out.id, out.sub_obj_id) = pick_ray_target(scene);
    // The squared distance a hostile contact has to beat: with a ray pick
    // FLT_MAX squared, stored as +inf; with the nearest pickable solar its
    // squared distance from the camera (summed z, x, y); with neither the
    // argument's dword read as a float (the smallest denormal or +0).
    let mut limit = f32::from_bits(u32::from(quiet));
    if out.id != 0 {
        limit = f32::INFINITY;
    } else if let Some(near) = find_pickable_near_cursor(scene, cursor) {
        out.id = near.id;
        let dx = f64::from(near.position.x) - f64::from(scene.camera_position.x);
        let dy = f64::from(near.position.y) - f64::from(scene.camera_position.y);
        let dz = f64::from(near.position.z) - f64::from(scene.camera_position.z);
        limit = round(dz * dz + dx * dx + dy * dy);
    }
    if let Some(index) = find_hostile_contact_near_cursor(scene, state, cursor)
        && let Some(Some(hostile)) = scene.scans.get(index)
        && distance_sq_zyx(hostile.position, scene.camera_position) < f64::from(limit)
    {
        out.id = hostile.id;
        out.hostile_assist = true;
    }
    out.picked = out.id != 0;
    out
}

/// `PickRayTarget(hit)`: the camera ray's object's id and sub-object.
/// With the player's ship, a `CSimple` under the ray: with a radar range
/// under 2500, its surface must lie within it; in range and not of the
/// type bits 0x20004000, its id, at once with any of the type bits 7, else
/// within 45 of its radii. An equipped object in range then gives its
/// sub-object (a solar with a known parent the parent's id), the root
/// reported as none.
#[must_use]
pub fn pick_ray_target(scene: &ContactScene) -> (u32, u16) {
    let mut id = 0;
    let mut sub = SUBOBJ_ID_NONE;
    let Some(player) = scene.player.filter(|p| p.ship) else {
        return (id, sub);
    };
    let Some(ray) = scene.ray.filter(|r| r.simple) else {
        return (id, sub);
    };
    let range = scene.radar_range.unwrap_or(DEFAULT_RADAR_RANGE);
    let mut out_of_range = false;
    if range < DEFAULT_RADAR_RANGE {
        let offset = Vector::new(
            round(f64::from(ray.center.x) - f64::from(player.position.x)),
            round(f64::from(ray.center.y) - f64::from(player.position.y)),
            round(f64::from(ray.center.z) - f64::from(player.position.z)),
        );
        let (x, y, z) = (
            f64::from(offset.x),
            f64::from(offset.y),
            f64::from(offset.z),
        );
        let length = (y * y + z * z + x * x).sqrt();
        if (length - f64::from(ray.radius)).abs() > f64::from(range) {
            out_of_range = true;
        }
    }
    if !out_of_range && ray.type_bits & TYPE_UNTARGETABLE == 0 {
        if ray.type_bits & TYPE_ANY_DISTANCE != 0 {
            id = ray.id;
        } else {
            let ratio = distance_sq_zyx(ray.center, player.position).sqrt() / f64::from(ray.radius);
            if ratio < RAY_RADII {
                id = ray.id;
            }
        }
    }
    if !ray.equipped || out_of_range {
        return (id, sub);
    }
    if let Parent::Known { id: parent, .. } = ray.parent {
        id = parent;
    }
    sub = ray.sub_obj_id;
    if sub == game_sim::equip::SUBOBJ_ID_ROOT {
        sub = SUBOBJ_ID_NONE;
    }
    (id, sub)
}

/// `FindPickableNearCursor`: the nearest of the client's solars with the
/// type bit 0x80 on screen whose doubled bracket holds the cursor, when
/// nearer than 11000.
#[must_use]
pub fn find_pickable_near_cursor(
    scene: &ContactScene,
    cursor: (i32, i32),
) -> Option<&super::contacts::Pickable> {
    let mut best = None;
    let mut best_distance = PICKABLE_FAR;
    for pickable in &scene.pickables {
        let Some((screen, radius)) = pickable.projection.on_screen() else {
            continue;
        };
        let doubled = round(f64::from(radius) + f64::from(radius));
        if !cursor_in_bracket(screen, doubled, cursor) {
            continue;
        }
        let distance = pickable.projection.distance;
        if distance < best_distance {
            best_distance = distance;
            best = Some(pickable);
        }
    }
    if best_distance < PICKABLE_REACH {
        best
    } else {
        None
    }
}

/// `FindHostileContactNearCursor`: with the player, the scan entry whose
/// record is on screen, of the type bit 0x10000, hostile, and whose
/// circle (in fractions of the surface's width) holds the cursor within
/// 0.003, nearest the player. The scan list and the record vector are
/// walked by one index, as the C++ does (a skipped scan entry pairs the
/// later objects with the next records); an index past the records,
/// which the C++ reads past the vector's end, is passed over.
#[must_use]
pub fn find_hostile_contact_near_cursor(
    scene: &ContactScene,
    state: &ContactState,
    (cx, cy): (i32, i32),
) -> Option<usize> {
    scene.player?;
    let mut best = None;
    let mut best_distance = f32::MAX;
    let width = f64::from(scene.surface.width);
    let height = f64::from(scene.surface.height);
    let half_width = round(width * 0.5);
    let frac_x = round((f64::from(cx) - f64::from(half_width)) / width);
    let half_height = round(height * 0.5);
    let frac_y = round((f64::from(cy) - f64::from(half_height)) / height);
    for (index, entry) in scene.scans.iter().enumerate() {
        let Some(object) = entry else { continue };
        let Some(record) = state.contacts.get(index) else {
            continue;
        };
        if !record.on_screen || record.type_flags & TYPE_HOSTILE_SHIP == 0 || !object.hostile {
            continue;
        }
        let dx = f64::from(frac_x) - (f64::from(record.screen.x) - f64::from(half_width)) / width;
        let dy = f64::from(frac_y) - (f64::from(record.screen.y) - f64::from(half_height)) / height;
        let radius = f64::from(record.screen_radius) / width;
        if (radius * radius + f64::from(HOSTILE_SLACK)).partial_cmp(&(dy * dy + dx * dx))
            != Some(std::cmp::Ordering::Greater)
        {
            continue;
        }
        if record.distance < best_distance {
            best = Some(index);
            best_distance = record.distance;
        }
    }
    best
}

#[cfg(test)]
mod tests;
