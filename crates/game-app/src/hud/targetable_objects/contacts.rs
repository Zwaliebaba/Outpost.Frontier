//! `HudTargetableObjects::RebuildContacts` (`hud_targetable_objects.cpp`):
//! the nav waypoint's and the best path's records, one record per object
//! of the player's scan list, the hot contact (the bracket under the
//! cursor) and, without one, the object the camera ray hit.
//!
//! The rebuild reads the frame's scene once ([`ContactScene::read`], where
//! the C++ calls into the objects as it goes): the scan list, each object
//! projected through the listener camera (`ProjectContact`), the ray's
//! object, the client's solars the pick may fall back on and the two
//! waypoints. The rebuild itself ([`rebuild_contacts`]) and the pick
//! ([`super::pick`]) work on that reading, so the pick of a click (`OnEvent`
//! 6, which the C++ runs from the input dispatch) reads the scene the last
//! `Render` read (D1283).
//!
//! The client keeps no player waypoint and no best path yet: [`NavInputs`]
//! is empty, and the two records stay invalid until the waypoints feed it.

use std::cmp::Ordering;

use game_sim::object::{KindData, ObjHandle, World, class};
use neuron_client::ui::camera::Camera;
use neuron_client::ui::widescreen::Surface;
use neuron_core::math::Vector;

use super::aim::CameraRayHit;
use super::targeting::{Projection, project_contact_writes};
use crate::hud::known::is_watched_type;
use crate::objects::{ClientObjectKind, ClientObjects};

/// The radius a waypoint without an object is projected with.
pub const NAV_RADIUS: f32 = 40.0;
/// The smallest bracket a waypoint record keeps.
pub const NAV_MIN_SCREEN_RADIUS: f32 = 30.0;
/// The hot radius the rebuild starts from.
const HOT_RADIUS_START: f32 = 1.0e8;
/// The ray's object counts within 45 of its radii.
pub(super) const RAY_RADII: f64 = 45.0;
/// The type bits never bracketed or picked.
pub(super) const TYPE_UNTARGETABLE: u32 = 0x2000_4000;
/// A waypoint record's type (`get_type` of a waypoint).
const TYPE_WAYPOINT: u32 = 0x200;

/// `f32` of an `f64` (a store to a `float`, T11).
#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

fn e(v: f32) -> f64 {
    f64::from(v)
}

/// `FHudContactRecord`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ContactRecord {
    /// `get_position` (a waypoint's point).
    pub world: Vector,
    /// The bracket's centre and radius on screen, and the distance to the
    /// player (`ProjectContact`).
    pub screen: Vector,
    pub screen_radius: f32,
    pub distance: f32,
    /// `get_id`; a waypoint's object, 0 for none.
    pub object_id: u32,
    /// `get_type`.
    pub type_flags: u32,
    pub on_screen: bool,
    /// +0x2f.
    pub valid: bool,
    /// The cursor's contact (or the ray's).
    pub hot: bool,
    /// The client object's +0xa8 byte (`bWatchListed`).
    pub watch_listed: bool,
    /// A player's ship (`CShip::bIsPlayer`).
    pub player_ship: bool,
    /// +0x31: the nav waypoint's object, or the nav waypoint's record.
    pub is_waypoint: bool,
    /// +0x30: the best path's object, or the best path's record.
    pub is_best_path: bool,
}

impl ContactRecord {
    /// The constructor's waypoint record (zeroed, valid, type 0x200).
    fn nav(is_waypoint: bool) -> Self {
        Self {
            valid: true,
            type_flags: TYPE_WAYPOINT,
            is_waypoint,
            is_best_path: !is_waypoint,
            ..Self::default()
        }
    }
}

/// A solar's parent (`GetParentNickname`, then `ClientObjDb_FindObject(id,
/// 2)`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Parent {
    /// Not a solar, or a solar without a parent.
    #[default]
    None,
    /// A parent the client's solars do not hold.
    Unknown,
    /// A known parent: its id, and whether its object is a solar (class
    /// 0x303; false without an object).
    Known { id: u32, solar: bool },
}

/// One object of the scan list as the rebuild reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScanObject {
    /// `get_id`.
    pub id: u32,
    /// `get_position`.
    pub position: Vector,
    /// `get_type`; `None` where the call fails (no `CSimple`).
    pub type_bits: Option<u32>,
    /// A ship (class 0x503) of a player.
    pub player_ship: bool,
    /// The client object's watch flag.
    pub watch_listed: bool,
    /// `ProjectContact` of its centre of mass with its physical radius.
    pub projection: Projection,
    /// Its parent, for a solar.
    pub parent: Parent,
    /// `GetAttitudeClass(player, object) == -1`.
    pub hostile: bool,
}

/// The camera ray's object (`RayHit.Object`, the root object hit).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RayObject {
    /// `CSimple::Id`.
    pub id: u32,
    /// A `CSimple` (class & 3).
    pub simple: bool,
    /// A `CEqObj` (class & 0x103).
    pub equipped: bool,
    /// `CSimple::TypeBits`.
    pub type_bits: u32,
    /// `get_physical_radius_r`: the radius and the centre.
    pub radius: f32,
    pub center: Vector,
    /// Its parent, for a solar.
    pub parent: Parent,
    /// `CEqObj::inst_to_subobj_id` of the hit's instance.
    pub sub_obj_id: u16,
}

/// A client solar the pick may fall back on (`FindPickableNearCursor`):
/// a `CSimple` with the type bit 0x80.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pickable {
    pub id: u32,
    /// `get_position`.
    pub position: Vector,
    /// `ProjectContact` of its centre of mass with its physical radius.
    pub projection: Projection,
}

/// A waypoint as a record takes it: its point, its object (0 for none)
/// and the point projected.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NavTarget {
    pub world: Vector,
    pub object_id: u32,
    pub projection: Projection,
}

/// The player's first waypoint (`GetPlayerWaypointbaseline(0)`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerWaypoint {
    /// `SystemId`.
    pub system_id: u32,
    /// `Pos`.
    pub position: Vector,
    /// `ObjectId`, 0 for none.
    pub object_id: u32,
}

/// The first waypoint of the first route (`BestPathGetWaypoint(0)`) as
/// its resolvers answer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BestPathWaypoint {
    /// `BestPathWaypointResolvePosition`: the position and the system.
    pub resolved: Option<(Vector, u32)>,
    /// `BestPathWaypointResolveObject`'s id, 0 for none.
    pub object_id: u32,
}

/// The waypoints the rebuild reads: the player's (`GetPlayerWaypointCount`,
/// `GetPlayerWaypoint`) and the best path's (`BestPathGetWaypointCount`,
/// `BestPathGetWaypoint`, `None` for a null waypoint). Empty until the
/// client keeps them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavInputs {
    pub player_waypoints: Vec<PlayerWaypoint>,
    pub best_path: Vec<Option<BestPathWaypoint>>,
}

/// The player's object (`GetPlayerObjRW`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScenePlayer {
    /// A ship (class 0x503).
    pub ship: bool,
    /// `get_position`.
    pub position: Vector,
}

/// What the rebuild and the pick read of the frame's scene.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContactScene {
    pub player: Option<ScenePlayer>,
    /// The scanner's scan list (`Scanner->Scans`), in order; `None` for an
    /// entry whose object is gone (a null watcher).
    pub scans: Vec<Option<ScanObject>>,
    /// The nav waypoint and the best path's, when in the player's system.
    pub waypoint: Option<NavTarget>,
    pub best_path: Option<NavTarget>,
    /// The camera ray's object.
    pub ray: Option<RayObject>,
    /// The client's solars with the type bit 0x80, in link order.
    pub pickables: Vec<Pickable>,
    /// `Scanner->GetRadarRange()`; `None` without a scanner.
    pub radar_range: Option<f32>,
    /// The listener camera's position (`GetPosition`).
    pub camera_position: Vector,
    pub surface: Surface,
}

/// A solar's parent through the client's solars.
fn parent_of(world: &World, objects: &ClientObjects, h: ObjHandle) -> Parent {
    let Some(o) = world.get(h) else {
        return Parent::None;
    };
    if !o.is(class::SOLAR) {
        return Parent::None;
    }
    let KindData::Solar(s) = &o.data else {
        return Parent::None;
    };
    if s.parent_nickname == 0 {
        return Parent::None;
    }
    match objects.find(s.parent_nickname, ClientObjectKind::Solar.bucket()) {
        None => Parent::Unknown,
        Some((_, parent)) => Parent::Known {
            id: parent.id,
            solar: parent
                .handle
                .and_then(|p| world.get(p))
                .is_some_and(|p| p.is(class::SOLAR)),
        },
    }
}

impl ContactScene {
    /// The scene of the frame: the player's ship `ship`, its first
    /// scanner's scan list, the camera ray's object `ray`, the client's
    /// solars and the waypoints of `nav` in the ship's system, projected
    /// through the listener camera.
    #[allow(clippy::too_many_arguments)]
    pub fn read(
        world: &mut World,
        ship: Option<ObjHandle>,
        listener: &Camera,
        surface: Surface,
        objects: &ClientObjects,
        nav: &NavInputs,
        ray: &CameraRayHit,
    ) -> Self {
        let mut scene = Self {
            camera_position: listener.world_pos,
            surface,
            ..Self::default()
        };
        let Some(ship) = ship.filter(|&h| world.get(h).is_some()) else {
            return scene;
        };
        let o = world.get(ship).expect("checked");
        let player_pos = o.engine.position;
        let player_system = o.simple.system.unwrap_or(0);
        scene.player = Some(ScenePlayer {
            ship: o.is(class::SHIP),
            position: player_pos,
        });
        let scanner = o
            .as_equipped()
            .and_then(|e| e.equipment.first(game_sim::equip::types::SCANNER))
            .map(|s| {
                let scans = match &s.kind {
                    game_sim::equip::EquipKind::Scanner(sc) => sc.scans.clone(),
                    _ => Vec::new(),
                };
                (s.id, scans)
            });
        let project = |world: &mut World, h: ObjHandle| {
            let center = world.center_of_mass(h);
            let (radius, _) = world.object_radius_r(h);
            project_contact_writes(listener, surface, center, radius, player_pos)
        };
        if let Some((id, scans)) = scanner {
            scene.radar_range = world.radar_range(ship, id);
            for h in scans {
                let Some(o) = world.get(h) else {
                    scene.scans.push(None);
                    continue;
                };
                let id = o.simple.id;
                let position = o.engine.position;
                let type_bits = o.is(class::SIMPLE).then_some(o.simple.type_bits);
                let player_ship = o.is(class::SHIP) && o.as_ship().is_some_and(|s| s.is_player);
                let parent = parent_of(world, objects, h);
                let hostile =
                    crate::hud::contact_list::source::attitude_class(world, h, Some(ship)) == -1;
                let projection = project(world, h);
                scene.scans.push(Some(ScanObject {
                    id,
                    position,
                    type_bits,
                    player_ship,
                    watch_listed: type_bits.is_some_and(is_watched_type)
                        && objects.watch_listed.contains(&id),
                    projection,
                    parent,
                    hostile,
                }));
            }
        }
        // The nav waypoint: on an object the client knows, that object's
        // position and radius.
        if let Some(w) = nav.player_waypoints.first()
            && w.system_id == player_system
        {
            let object = (w.object_id != 0)
                .then(|| objects.find(w.object_id, 0))
                .flatten()
                .and_then(|(_, c)| c.handle)
                .and_then(|h| world.get(h))
                .map(|o| (o.engine.position, o.engine.radius));
            let (position, radius, object_id) = match object {
                Some((p, radius)) => (p, radius, w.object_id),
                None => (w.position, NAV_RADIUS, 0),
            };
            scene.waypoint = Some(NavTarget {
                world: position,
                object_id,
                projection: project_contact_writes(listener, surface, position, radius, player_pos),
            });
        }
        if let Some(Some(w)) = nav.best_path.first()
            && let Some((position, system)) = w.resolved
            && system == player_system
        {
            scene.best_path = Some(NavTarget {
                world: position,
                object_id: w.object_id,
                projection: project_contact_writes(
                    listener, surface, position, NAV_RADIUS, player_pos,
                ),
            });
        }
        // The ray's object.
        if let Some(h) = ray.object
            && let Some(o) = world.get(h)
        {
            let simple = o.is(class::SIMPLE);
            let equipped = o.is(class::EQ_OBJ);
            let id = o.simple.id;
            let type_bits = o.simple.type_bits;
            let parent = parent_of(world, objects, h);
            let sub_obj_id = if equipped {
                world.inst_to_sub_obj_id(h, ray.instance)
            } else {
                0
            };
            let (radius, center) = world.object_radius_r(h);
            scene.ray = Some(RayObject {
                id,
                simple,
                equipped,
                type_bits,
                radius,
                center,
                parent,
                sub_obj_id,
            });
        }
        // The client's solars a click may fall back on.
        let solars: Vec<ObjHandle> = objects
            .bucket(ClientObjectKind::Solar)
            .filter_map(|(_, c)| c.handle)
            .collect();
        for h in solars {
            let Some(o) = world.get(h) else { continue };
            if !o.is(class::SIMPLE) || o.simple.type_bits & 0x80 == 0 {
                continue;
            }
            let id = o.simple.id;
            let position = o.engine.position;
            let projection = project(world, h);
            scene.pickables.push(Pickable {
                id,
                position,
                projection,
            });
        }
        scene
    }
}

/// The rebuild's state across frames (the records and the hot contact).
#[derive(Clone, Debug, PartialEq)]
pub struct ContactState {
    /// `WaypointRecord`, `BestPathRecord`.
    pub waypoint: ContactRecord,
    pub best_path: ContactRecord,
    /// `Contacts`: one record per scanned object that is still there.
    pub contacts: Vec<ContactRecord>,
    /// `HotIndex`: the hot contact's index in the scan list, -1 for none.
    pub hot_index: i32,
    /// `HotScreenRadius`.
    pub hot_screen_radius: f32,
    /// `RayObject`: the ray's object (or its parent) the rebuild fell back
    /// on, by id.
    pub ray_object: Option<u32>,
}

impl Default for ContactState {
    /// The constructor's: both waypoint records valid with type 0x200, the
    /// hot index and radius 0 (the port's start, which the rebuild writes
    /// before any read).
    fn default() -> Self {
        Self {
            waypoint: ContactRecord::nav(true),
            best_path: ContactRecord::nav(false),
            contacts: Vec::new(),
            hot_index: 0,
            hot_screen_radius: 0.0,
            ray_object: None,
        }
    }
}

impl ContactState {
    /// The hot index as a scan index.
    #[must_use]
    pub fn hot(&self) -> Option<usize> {
        usize::try_from(self.hot_index).ok()
    }

    /// The scan index doubles as the vector index (the C++ does the same,
    /// though a skipped entry leaves the two out of step). An index past
    /// the vector's end, where the C++ writes past it, marks nothing.
    fn mark_hot(&mut self, index: usize) {
        if let Some(record) = self.contacts.get_mut(index) {
            record.hot = true;
        }
    }
}

/// The cursor inside the bracket box, edges included; each edge fails when
/// unordered.
#[must_use]
pub fn cursor_in_bracket(screen: Vector, radius: f32, (cx, cy): (i32, i32)) -> bool {
    let mx = f64::from(cx);
    let my = f64::from(cy);
    mx >= e(screen.x) - e(radius)
        && mx <= e(radius) + e(screen.x)
        && my >= e(screen.y) - e(radius)
        && my <= e(radius) + e(screen.y)
}

/// A waypoint record rebuilt: invalid and off screen without a waypoint;
/// else its point, its object and what `ProjectContact` writes into it
/// (off screen the clamped point and the last radius stay), the radius
/// raised to 30.
fn rebuild_nav(record: &mut ContactRecord, target: Option<&NavTarget>) {
    record.on_screen = false;
    record.valid = false;
    record.object_id = 0;
    let Some(t) = target else {
        return;
    };
    record.object_id = t.object_id;
    record.world = t.world;
    record.valid = true;
    if let Some(point) = t.projection.point {
        record.screen = point;
    }
    if let Some(radius) = t.projection.screen_radius {
        record.screen_radius = radius;
    }
    record.distance = t.projection.distance;
    record.on_screen = t.projection.on_screen().is_some();
    if record.screen_radius < NAV_MIN_SCREEN_RADIUS {
        record.screen_radius = NAV_MIN_SCREEN_RADIUS;
    }
}

/// The hot contact's choice for a bracket holding the cursor: with a
/// candidate a larger (or unordered) radius takes it; then any radius but
/// an equal one does; an equal radius goes to the one not farther away.
/// The C++'s three tests, in its order: in effect the later contact wins
/// unless its radius equals the candidate's and it is farther.
#[must_use]
pub fn takes_hot(
    has_hot: bool,
    radius: f32,
    distance: f32,
    hot_radius: f32,
    hot_distance: f32,
) -> bool {
    if has_hot && radius.partial_cmp(&hot_radius) != Some(Ordering::Less) && radius != hot_radius {
        return true;
    }
    if radius != hot_radius {
        return true;
    }
    distance.partial_cmp(&hot_distance) != Some(Ordering::Greater)
}

/// `RebuildContacts` at the cursor `cursor`: the two waypoint records, a
/// record per scanned object (filled only with the player's ship: its
/// position, its waypoint marks, id, type and player flag; the type bits
/// 0x20004000 stop there with the type unset; then its watch flag and its
/// projection), the hot contact among the brackets holding the cursor
/// ([`takes_hot`]), marked; without one, the camera ray's object when it
/// is a `CSimple` not of the type bits 0x20004000 within 45 of its radii
/// (a solar with a known parent standing for the parent, an unknown parent
/// for itself, a known parent that is no solar for nothing), remembered
/// and its scan entry made hot.
pub fn rebuild_contacts(state: &mut ContactState, scene: &ContactScene, cursor: (i32, i32)) {
    state.contacts.clear();
    let player_ship = scene.player.is_some_and(|p| p.ship);
    rebuild_nav(&mut state.waypoint, scene.waypoint.as_ref());
    rebuild_nav(&mut state.best_path, scene.best_path.as_ref());

    let mut has_hot = false;
    let mut hot_distance = 0.0_f32;
    state.hot_screen_radius = HOT_RADIUS_START;
    state.hot_index = -1;
    state.ray_object = None;
    for (index, entry) in scene.scans.iter().enumerate() {
        let Some(object) = entry else { continue };
        let mut record = ContactRecord {
            valid: true,
            ..ContactRecord::default()
        };
        if !player_ship {
            state.contacts.push(record);
            continue;
        }
        record.world = object.position;
        record.is_best_path = state.best_path.valid && object.id == state.best_path.object_id;
        record.is_waypoint = state.waypoint.valid && object.id == state.waypoint.object_id;
        record.object_id = object.id;
        let Some(type_bits) = object.type_bits else {
            state.contacts.push(record);
            continue;
        };
        record.player_ship = object.player_ship;
        if type_bits & TYPE_UNTARGETABLE != 0 {
            state.contacts.push(record);
            continue;
        }
        record.watch_listed = object.watch_listed;
        record.type_flags = type_bits;
        record.distance = object.projection.distance;
        let Some((screen, radius)) = object.projection.on_screen() else {
            record.on_screen = false;
            state.contacts.push(record);
            continue;
        };
        record.screen = screen;
        record.screen_radius = radius;
        record.on_screen = true;
        state.contacts.push(record);
        if !cursor_in_bracket(screen, radius, cursor) {
            continue;
        }
        let distance = object.projection.distance;
        if takes_hot(
            has_hot,
            radius,
            distance,
            state.hot_screen_radius,
            hot_distance,
        ) {
            state.hot_index = i32::try_from(index).unwrap_or(i32::MAX);
            has_hot = true;
            hot_distance = distance;
            state.hot_screen_radius = radius;
        }
    }
    if let Some(index) = state.hot() {
        state.mark_hot(index);
        return;
    }
    ray_fallback(state, scene);
}

/// `RebuildContacts`' tail: the camera ray's object, when nothing is
/// bracketed under the cursor.
fn ray_fallback(state: &mut ContactState, scene: &ContactScene) {
    let Some(player) = scene.player.filter(|p| p.ship) else {
        return;
    };
    let Some(ray) = scene.ray else { return };
    if !ray.simple || ray.type_bits & TYPE_UNTARGETABLE != 0 {
        return;
    }
    let dx = e(ray.center.x) - e(player.position.x);
    let dy = e(ray.center.y) - e(player.position.y);
    let dz = e(ray.center.z) - e(player.position.z);
    let ratio = (dx * dx + dz * dz + dy * dy).sqrt() / e(ray.radius);
    if ratio.partial_cmp(&RAY_RADII) != Some(Ordering::Less) {
        return;
    }
    let pick = match ray.parent {
        Parent::None | Parent::Unknown => ray.id,
        Parent::Known { solar: false, .. } => return,
        Parent::Known { id, solar: true } => id,
    };
    state.ray_object = Some(pick);
    let found = scene
        .scans
        .iter()
        .position(|s| s.is_some_and(|s| s.id == pick));
    if let Some(index) = found {
        state.hot_index = i32::try_from(index).unwrap_or(i32::MAX);
        state.mark_hot(index);
    }
}

/// The squared distance from `b` to `a` in `f64`, summed z, y, x (the
/// pick's camera distances).
#[must_use]
pub(super) fn distance_sq_zyx(a: Vector, b: Vector) -> f64 {
    let dx = e(a.x) - e(b.x);
    let dy = e(a.y) - e(b.y);
    let dz = e(a.z) - e(b.z);
    dz * dz + dy * dy + dx * dx
}

/// [`r`] for the pick.
pub(super) fn round(v: f64) -> f32 {
    r(v)
}

#[cfg(test)]
mod tests;
