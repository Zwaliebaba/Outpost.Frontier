//! `HudTargetableObjects::Render`'s aim: the camera ray under the cursor
//! (`CameraRayPick`, `CameraRayPickTo`), the lead markers
//! (`CollectLeadMarkers`) and the aim point (`UpdateAimPoint`), which the
//! HUD camera's next update gives every gun and fires at
//! ([`crate::hud_camera::update_fire`]).
//!
//! The lead markers' crosses are [`super::draw::draw_lead_cross`]'s; the
//! fire attitude `UpdateAimPoint` latches is the cursor's
//! ([`super::cursor`]).

use game_sim::object::{ObjHandle, World};
use neuron_client::ui::camera::Camera;
use neuron_client::ui::widescreen::Surface;
use neuron_core::math::Vector;

use crate::hud::contact_list::source::attitude_class;
use crate::objects::{ClientObjectKind, ClientObjects};

/// `FindRayCollisions`' hit buffer.
const RAY_HITS: usize = 8;

/// `CameraRayPick`'s ray length.
const RAY_LENGTH: f64 = 1.0e7;

/// The type bits a ray object needs to count (`UpdateAimPoint`).
const RAY_TYPE_BITS: u32 = 0x107f_fdff;

/// The lead markers' cursor radii (squared screen fractions).
const MARKER_RADIUS_TARGET: f32 = 0.003;
const MARKER_RADIUS: f32 = 0.002;

/// A marker this near the cursor puts the aim on its lead position.
const MARKER_SNAP: f32 = 0.001;

/// The reach without a gun range (`0x501502f9`).
const NO_GUN_RANGE: f32 = 1.0e10;

/// `f32` of an `f64` (a store to a `float`, T11).
#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

fn e(v: f32) -> f64 {
    f64::from(v)
}

/// `FCameraRayHit`: the root object hit, the hit part's engine instance
/// (`part_to_inst`, the object's own instance for an unmapped part), the
/// point and its distance from the camera; no object for no hit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CameraRayHit {
    pub object: Option<ObjHandle>,
    pub instance: Option<neuron_core::scene::InstanceId>,
    pub point: Vector,
    pub distance: f32,
}

/// `CameraRayPickTo(camera, to, ignore, skip_cloaked)`: the first of at
/// most eight hits from the camera to `to` in the active system that is not
/// `ignore`, not a shield part and, with `skip_cloaked`, not on a ship
/// cloaked to at least 1. The answer is the root of the object hit
/// ([`World::root_object`]) with the part it hit.
#[must_use]
pub fn camera_ray_pick_to(
    world: &World,
    camera: &Camera,
    system: u32,
    to: Vector,
    ignore: Option<ObjHandle>,
    skip_cloaked: bool,
) -> CameraRayHit {
    let from = camera.world_pos;
    let Some(physics) = world.physics(system) else {
        return CameraRayHit::default();
    };
    for hit in physics.find_ray_collisions(from, to, RAY_HITS) {
        let h = ObjHandle::from_key(hit.user_key);
        let root = world.root_of_key(hit.user_key);
        if Some(h) == ignore || Some(root) == ignore {
            continue;
        }
        if world.get(root).is_none() {
            continue;
        }
        if world.get(h).is_some_and(|o| o.is_shield_part(hit.part_id)) {
            continue;
        }
        let cloaked = |o: &game_sim::object::Object| {
            o.is(game_sim::object::class::SHIP)
                && o.as_equipped().is_some_and(|q| q.cloak_percent >= 1.0)
        };
        if skip_cloaked && world.get(root).is_some_and(cloaked) {
            continue;
        }
        let dx = e(hit.point.x) - e(from.x);
        let dy = e(hit.point.y) - e(from.y);
        let dz = e(hit.point.z) - e(from.z);
        let instance = world.instance_of_key(hit.user_key, hit.part_id);
        return CameraRayHit {
            object: Some(root),
            instance,
            point: hit.point,
            distance: r((dz * dz + dy * dy + dx * dx).sqrt()),
        };
    }
    CameraRayHit::default()
}

/// `CameraRayPick(camera, x, y, ignore, skip_cloaked)`: the screen point
/// unprojected, stretched to 1e7 from the camera.
#[must_use]
pub fn camera_ray_pick(
    world: &World,
    camera: &Camera,
    system: u32,
    (x, y): (f32, f32),
    ignore: Option<ObjHandle>,
    skip_cloaked: bool,
) -> CameraRayHit {
    let d = camera.unproject(x, y);
    let length = (e(d.y) * e(d.y) + e(d.z) * e(d.z) + e(d.x) * e(d.x)).sqrt();
    let scale = RAY_LENGTH / length;
    let d = Vector::new(r(e(d.x) * scale), r(e(d.y) * scale), r(e(d.z) * scale));
    let from = camera.world_pos;
    let to = Vector::new(
        r(e(d.x) + e(from.x)),
        r(e(d.y) + e(from.y)),
        r(e(d.z) + e(from.z)),
    );
    camera_ray_pick_to(world, camera, system, to, ignore, skip_cloaked)
}

/// `FHudLeadMarker`: the object, its lead position and that projected.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeadMarker {
    pub target: ObjHandle,
    pub lead_world: Vector,
    pub lead_screen: Vector,
}

/// `CollectLeadMarkers`: every object of client bucket 9 with collisions
/// on, projected inside the surface without a clamp, that the player's
/// ship has a lead position on (`get_tgt_lead_fire_pos`), with that
/// position projected through the listener camera. None without the
/// player's ship.
pub fn collect_lead_markers(
    world: &mut World,
    ship: Option<ObjHandle>,
    camera: &Camera,
    surface: Surface,
    objects: &ClientObjects,
) -> Vec<LeadMarker> {
    let mut out = Vec::new();
    let Some(ship) = ship.filter(|&h| {
        world
            .get(h)
            .is_some_and(|o| o.is(game_sim::object::class::SHIP))
    }) else {
        return out;
    };
    let last_column = (surface.width - 1) as f32;
    let last_row = (surface.height - 1) as f32;
    let handles: Vec<ObjHandle> = objects
        .bucket(ClientObjectKind::DynamicAsteroid)
        .filter_map(|(_, o)| o.handle)
        .collect();
    for h in handles {
        let Some(o) = world.get(h) else { continue };
        let collides = o.physical.body.is_some_and(|b| {
            world
                .physics(o.physical.system)
                .is_some_and(|p| p.collision_state(b))
        });
        if !collides {
            continue;
        }
        let Some((x, y, _)) = camera.project(o.engine.position) else {
            continue;
        };
        if x < 0.0 || e(x) > e(last_column) || y < 0.0 || e(y) > e(last_row) {
            continue;
        }
        let Some(lead) = world.ship_lead_fire_position_at(ship, h) else {
            continue;
        };
        let lead_screen = camera
            .project(lead)
            .map_or(Vector::ZERO, |(x, y, z)| Vector::new(x, y, z));
        out.push(LeadMarker {
            target: h,
            lead_world: lead,
            lead_screen,
        });
    }
    out
}

/// The cursor ray (unprojected, normalised summing y, z, x) out to `reach`
/// from the camera.
#[must_use]
pub fn along_cursor(camera: &Camera, (cx, cy): (i32, i32), reach: f64) -> Vector {
    #[allow(clippy::cast_precision_loss)]
    let d = camera.unproject(cx as f32, cy as f32);
    let inv = 1.0 / (e(d.y) * e(d.y) + e(d.z) * e(d.z) + e(d.x) * e(d.x)).sqrt();
    let direction = Vector::new(r(e(d.x) * inv), r(e(d.y) * inv), r(e(d.z) * inv));
    let s = Vector::new(
        r(e(direction.x) * reach),
        r(e(direction.y) * reach),
        r(e(direction.z) * reach),
    );
    let from = camera.world_pos;
    Vector::new(
        r(e(s.x) + e(from.x)),
        r(e(s.y) + e(from.y)),
        r(e(s.z) + e(from.z)),
    )
}

/// What `UpdateAimPoint` reads besides the world.
#[derive(Clone, Copy, Debug)]
pub struct AimFrame<'a> {
    /// The player's object.
    pub player: Option<ObjHandle>,
    /// The listener camera.
    pub camera: &'a Camera,
    pub surface: Surface,
    /// `GetClientSoftwareCursor`.
    pub cursor: (i32, i32),
    /// Auto-aim set to 5 (options 0x35 > 0 and 0x36 == 5).
    pub auto_aim_5: bool,
    /// The client's object database (the ray object's client object).
    pub objects: &'a ClientObjects,
}

/// `UpdateAimPoint`: `None` without the player (the aim stays). The ray
/// object counts when it is a simple moving slower than 5 with any of the
/// type bits 0x107ffdff. The lead marker nearest the camera whose screen
/// point lies within the cursor's radius (0.003 for the player's target,
/// else 0.002, against the squared screen fraction) and nearer than the
/// counted ray hit wins: within 0.001 of the cursor (unless auto-aim is 5)
/// the aim is its lead position, otherwise the cursor ray out to its
/// distance. Without one, the cursor ray out to the farthest active gun's
/// range (1e10 without), or to the counted ray hit when that is nearer.
pub fn update_aim_point(
    world: &mut World,
    frame: &AimFrame<'_>,
    markers: &[LeadMarker],
    ray: &CameraRayHit,
) -> Option<Vector> {
    update_aim(world, frame, markers, ray).map(|(point, _)| point)
}

/// [`update_aim_point`] with the fire attitude it leaves: cleared to 0,
/// then the counted ray object's attitude class towards the player when
/// its client object is known; a winning marker latches it with its
/// object's attitude class.
pub fn update_aim(
    world: &mut World,
    frame: &AimFrame<'_>,
    markers: &[LeadMarker],
    ray: &CameraRayHit,
) -> Option<(Vector, super::cursor::FireAttitude)> {
    let player = frame.player.filter(|&h| world.get(h).is_some())?;
    let mut fire = super::cursor::FireAttitude::default();
    let target_id = world
        .inspect(player)
        .and_then(|i| i.ship)
        .and_then(|s| s.target)
        .and_then(|t| world.get(t))
        .map_or(0, |o| o.simple.id);
    let ray_used = ray.object.is_some_and(|h| {
        let Some(o) = world.get(h) else { return false };
        if !o.is(game_sim::object::class::SIMPLE) {
            return false;
        }
        let v = world.velocity(h);
        let speed_sq = e(v.x) * e(v.x) + e(v.y) * e(v.y) + e(v.z) * e(v.z);
        let type_bits = world.inspect(h).map_or(0, |i| i.type_bits);
        speed_sq < 25.0 && type_bits & RAY_TYPE_BITS != 0
    });
    if ray_used
        && let Some(h) = ray.object
        && let Some(id) = world.get(h).map(|o| o.simple.id)
        && frame.objects.find(id, 0).is_some()
    {
        fire.attitude = attitude_class(world, h, Some(player));
    }
    let camera = frame.camera;
    let (cx, cy) = frame.cursor;
    let width = f64::from(frame.surface.width);
    let height = f64::from(frame.surface.height);
    let half_width = r(width * 0.5);
    let frac_x = r((f64::from(cx) - e(half_width)) / width);
    let half_height = r(height * 0.5);
    let frac_y = r((f64::from(cy) - e(half_height)) / height);
    let mut best_screen = f32::MAX;
    let mut best_depth = if ray_used {
        r(e(ray.distance) * e(ray.distance))
    } else {
        f32::MAX
    };
    let mut best: Option<&LeadMarker> = None;
    let mut best_attitude = 0;
    let cam_pos = camera.world_pos;
    for marker in markers {
        let Some(id) = world.get(marker.target).map(|o| o.simple.id) else {
            continue;
        };
        let radius = if id == target_id {
            MARKER_RADIUS_TARGET
        } else {
            MARKER_RADIUS
        };
        let dx = e(frac_x) - (e(marker.lead_screen.x) - e(half_width)) / width;
        let dy = e(frac_y) - (e(marker.lead_screen.y) - e(half_height)) / height;
        let screen_sq = dy * dy + dx * dx;
        if screen_sq.partial_cmp(&e(radius)) != Some(std::cmp::Ordering::Less) {
            continue;
        }
        let off = Vector::new(
            r(e(marker.lead_world.x) - e(cam_pos.x)),
            r(e(marker.lead_world.y) - e(cam_pos.y)),
            r(e(marker.lead_world.z) - e(cam_pos.z)),
        );
        let depth_sq = e(off.z) * e(off.z) + e(off.y) * e(off.y) + e(off.x) * e(off.x);
        if depth_sq.partial_cmp(&e(best_depth)) != Some(std::cmp::Ordering::Less) {
            continue;
        }
        best_screen = r(screen_sq);
        best_depth = r(depth_sq);
        best = Some(marker);
        best_attitude = attitude_class(world, marker.target, Some(player));
    }
    let out = |reach: f64| along_cursor(camera, frame.cursor, reach);
    if let Some(best) = best {
        fire = super::cursor::FireAttitude {
            latched: true,
            attitude: best_attitude,
        };
        if !frame.auto_aim_5 && best_screen < MARKER_SNAP {
            return Some((best.lead_world, fire));
        }
        let dx = e(best.lead_world.x) - e(cam_pos.x);
        let dy = e(best.lead_world.y) - e(cam_pos.y);
        let dz = e(best.lead_world.z) - e(cam_pos.z);
        return Some((out((dz * dz + dy * dy + dx * dx).sqrt()), fire));
    }
    let gun_range = world
        .get(player)
        .filter(|o| o.is(game_sim::object::class::SHIP))
        .map(|_| ())
        .and_then(|()| world.farthest_active_gun_range(player))
        .unwrap_or(NO_GUN_RANGE);
    let reach = if ray_used && ray.distance < gun_range {
        ray.distance
    } else {
        gun_range
    };
    Some((out(e(reach)), fire))
}

#[cfg(test)]
mod tests;
