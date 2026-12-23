//! The client's dynamic asteroids (`FCliDynamicAsteroid`,
//! `cli_asteroid_dynamic.cpp`; work package P5.8, PT75): each
//! `[DynamicAsteroids]` section of a client asteroid field keeps a few small
//! free rocks about the camera. Every frame (`CliDynamicAsteroidUpdate`) a
//! rock beyond the recycle distance is placed again on a sphere about a
//! point ahead of the camera: two `rand()` for the point
//! (`random_on_unit_sphere`) and six for its new velocity and spin
//! (`FCliDynamicAsteroidGameobj::Place`), all from the client's shared
//! sequence (D1421), so the rocks keep that sequence in step with the
//! reference's.
//!
//! The rocks are bodies of the shared world, as the reference's are of its
//! one `PhySys`. A shot rock is gone until it is placed again
//! ([`DynamicAsteroidManager::deactivate`]), and the player's shot may give
//! loot ([`DynamicAsteroidManager::roll_loot`]); its sound and light are
//! not made here (D1729).

use game_sim::data::asteroid_field::LootableZoneEntry;
use game_sim::data::universe::Universe;
use game_sim::data::zone::Zone;
use game_sim::data::zone::exclusion::{AsteroidExclusionZoneMgr, ExcludeObjectType};
use game_sim::object::{ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Transform, Vector};
use neuron_core::num::trunc_to_i32_via_i64;
use neuron_core::rng::CrtRand;

use super::asteroid_field::DynamicAsteroids;

/// `kRandScale`, 1/32768.
const RAND_SCALE: f32 = 3.051_757_8e-5;
/// `kRandScale2`, 1/16384.
const RAND_SCALE2: f32 = 6.103_515_6e-5;
/// `kVisibleAlpha`: the alpha above which a rock counts as visible.
pub const VISIBLE_ALPHA: f32 = 0.005;
/// `kSpawnImmersion`: the zone immersion the spawn point must exceed.
const SPAWN_IMMERSION: f32 = 0.001;
/// `kFarFactor`: the recycle distance's factor on the squared radius.
const FAR_FACTOR: f32 = 1.05;
/// `kFadeFactor`: the fade band's factor on the squared radius.
const FADE_FACTOR: f32 = 0.35;

/// A value stored to a `float`.
#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// One slot's rock (`FCliDynamicAsteroidGameobj`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynamicRock {
    /// Its object in the world.
    pub handle: ObjHandle,
    /// `bPlaced`: at a valid position.
    pub placed: bool,
    /// `bActive`.
    pub active: bool,
    /// `Alpha`, the fade at the edge of the placement sphere.
    pub alpha: f32,
}

/// One `[DynamicAsteroids]` section's manager (`FCliDynamicAsteroid`).
#[derive(Clone, Debug, PartialEq)]
pub struct DynamicAsteroidManager {
    /// What the section read.
    pub params: DynamicAsteroids,
    /// The archetype (`Archetype::GetDynamicAsteroid`), when it exists.
    pub archetype: Option<u32>,
    /// The archetype's model and material files for the rocks' mesh
    /// (`CliDynamicAsteroidSetDetail`'s `IRenderableMesh` copy at level 0);
    /// `None` without an archetype.
    pub model: Option<neuron_client::engine::field_mesh::FieldMeshRock>,
    /// The rocks' mesh: `None` until the first drawn frame makes it, then
    /// `Some(None)` when the model had no mesh.
    pub mesh: Option<Option<neuron_client::engine::field_mesh::FieldMeshId>>,
    /// `DetailScale`: `(1 - d) * 0.5 + d` of the asteroid detail.
    pub detail_scale: f32,
    /// `InvDetailScale`: one over it.
    pub inv_detail_scale: f32,
    /// `CameraPos`: the camera's position at the last draw, where the loot
    /// roll looks for the loot's zone.
    pub camera_pos: Vector,
    /// The zone the spawn point must be in: the last `zone` the system
    /// has, else the field's.
    pub zone: Option<Zone>,
    /// The slots (`SlotPtrs`); `None` until the first update, and again
    /// while `DYN_ASTEROIDS` is off.
    pub slots: Option<Vec<Option<DynamicRock>>>,
    /// `bSpawnAllowed`.
    pub spawn_allowed: bool,
    /// `bAnyVisible`.
    pub any_visible: bool,
    /// The `dynast` record's note of the last update.
    pub note: Option<DynastNote>,
    /// The rocks the last update placed, in order: each drops its old
    /// effect and takes the archetype companion's `particle_effect`
    /// (`CliDynamicAsteroidUpdate`'s `CliEffectListRemove` and
    /// `CliCreateEffectOneShot`), which the caller makes. Each with where
    /// it was before: its old effect stays there.
    pub placed: Vec<RockPose>,
    /// The rocks released since the caller last took them, with where they
    /// were: their effects stay there.
    pub released: Vec<RockPose>,
}

/// A rock and where its engine instance was, with its velocity, before the
/// update placed it again or released it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RockPose {
    pub handle: ObjHandle,
    pub frame: Transform,
    pub velocity: Vector,
}

impl RockPose {
    /// The rock `handle` as it is in `world`.
    #[must_use]
    pub fn of(world: &World, handle: ObjHandle) -> Self {
        let instance = world.get(handle).and_then(|o| o.engine.instance);
        RockPose {
            handle,
            frame: world.scene().instance_transform(instance),
            velocity: world.velocity(handle),
        }
    }

    /// The `particles` still on the rock's instance left in the world here
    /// (`EffectFreezeToWorld`, which the reference runs before it moves the
    /// rock).
    pub fn leave(
        &self,
        particles: impl IntoIterator<Item = neuron_client::render::effects::set::EffectId>,
        effects: &mut crate::space_effects::SpaceEffects,
    ) {
        for id in particles {
            if let Some(p) = effects.particles.get_mut(id) {
                p.base.freeze_at(&self.frame, self.velocity);
            }
        }
    }
}

/// One manager as its update finds it, for the `dynast` record (neb1
/// f364): its zone, the spawn centre, whether spawning is allowed, the
/// frame time and, slot by slot, each rock's flags (1 placed, 2 active),
/// position and velocity (`None` for an empty slot).
#[derive(Clone, Debug, PartialEq)]
pub struct DynastNote {
    pub zone: u32,
    pub centre: [f32; 3],
    pub spawn: bool,
    pub dt: f32,
    pub rocks: Vec<Option<RockNote>>,
    /// The `dynplace` records of the update's placements, in order.
    pub places: Vec<DynplaceNote>,
    /// The port-only `dyncontact` trace (neb1 f296): each slot's collision
    /// radius (`upper_limit_radius`, -1 for an empty slot) and the contacts
    /// the last physics step listed for the rocks.
    pub radii: Vec<f32>,
    pub contacts: Vec<ContactNote>,
}

/// An object kind's name for the `dyncontact` trace.
fn kind_name(kind: game_sim::object::ObjectKind) -> &'static str {
    use game_sim::object::ObjectKind as K;
    match kind {
        K::Ship => "ship",
        K::Solar => "solar",
        K::Asteroid => "asteroid",
        K::DynamicAsteroid => "dynamic_asteroid",
        _ => "other",
    }
}

/// One contact of a rock for the port-only `dyncontact` trace: the slot,
/// the other object's key, the point, the normal (toward the first object)
/// and the relative velocity at the contact.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactNote {
    pub slot: usize,
    pub other: u64,
    /// The other object's kind (`Debug` name, empty when the world does not
    /// know the key), game id (`CSimple` +0xb0) and archetype id.
    pub other_kind: &'static str,
    pub other_id: u32,
    pub other_archetype: u32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub relative: [f32; 3],
}

/// One rock in a [`DynastNote`]: its flags (1 placed, 2 active), position
/// and velocity, then its core's pending speed change, rotation speed and
/// pending rotation speed change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RockNote {
    pub flags: u8,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub speed_change: [f32; 3],
    pub rot_speed: [f32; 3],
    pub rot_speed_change: [f32; 3],
}

/// One `Place` for the `dynplace` record (neb1 f296): the place, the
/// target velocity, the velocity read, the angular read and the angular
/// target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynplaceNote {
    pub at: [f32; 3],
    pub target: [f32; 3],
    pub current: [f32; 3],
    pub ang_current: [f32; 3],
    pub ang_target: [f32; 3],
}

/// What a frame's update reads of the client.
pub struct DynamicFrame<'a> {
    /// The active camera's position (slot 3).
    pub camera_pos: [f32; 3],
    /// The active camera's orientation, row-major (slot 4).
    pub camera_orientation: [f32; 9],
    /// The player's ship is in a trade lane.
    pub player_in_lane: bool,
    /// The active system.
    pub system: u32,
    /// The field's exclusion manager.
    pub exclusion: Option<&'a AsteroidExclusionZoneMgr>,
    /// The frame's time (read only by the `dynast` record).
    pub dt: f32,
}

impl DynamicAsteroidManager {
    /// `CliDynamicAsteroidConstruct`, the detail scale and
    /// `CliDynamicAsteroidParseIni` of `params` at the asteroid detail
    /// `detail`, its zone resolved in `system` (`Universe::get_zone`, the
    /// last one found; none found, `field_zone`).
    #[must_use]
    pub fn new(
        params: DynamicAsteroids,
        detail: f32,
        world: &World,
        universe: &Universe,
        system: u32,
        field_zone: u32,
    ) -> Self {
        let d = f64::from(detail);
        let scale = (1.0 - d) * 0.5 + d;
        let detail_scale = r(scale);
        let archetype = params
            .asteroid
            .as_deref()
            .map(create_id)
            .filter(|id| world.data().archetypes.dynamic_asteroids.contains_key(id));
        let in_system = |id: u32| {
            universe
                .zones
                .get(&id)
                .filter(|z| z.system == system)
                .cloned()
        };
        let zone = params
            .zones
            .iter()
            .rev()
            .find_map(|n| in_system(create_id(n)))
            .or_else(|| universe.zones.get(&field_zone).cloned());
        let model = archetype.and_then(|id| {
            let root = world.data().archetypes.dynamic_asteroids.get(&id)?;
            let strings = world.strings();
            Some(neuron_client::engine::field_mesh::FieldMeshRock {
                path: strings.get(root.da_archetype).to_vec(),
                materials: root
                    .material_paths
                    .iter()
                    .map(|(path, _)| strings.get(*path).to_vec())
                    .filter(|p| !p.is_empty())
                    .collect(),
                orient: neuron_core::math::Matrix::IDENTITY,
                offset: Vector::ZERO,
            })
        });
        DynamicAsteroidManager {
            params,
            archetype,
            model,
            mesh: None,
            detail_scale,
            // One over the unrounded scale.
            inv_detail_scale: r(1.0 / scale),
            camera_pos: Vector::ZERO,
            zone,
            slots: None,
            spawn_allowed: false,
            any_visible: false,
            note: None,
            placed: Vec::new(),
            released: Vec::new(),
        }
    }

    /// `CliAsteroidApplyDetail`'s part for a dynamic manager, when the
    /// `Asteroids` option is applied after the load: the slots' rocks
    /// released (`CliDynamicAsteroidReleaseSlots`; without a world, as in
    /// multiplayer, the slots are dropped), the detail scale taken from
    /// `detail`, and a new array of empty slots at its count.
    pub fn apply_detail(&mut self, detail: f32, world: Option<&mut World>) {
        match world {
            Some(world) => self.release(world),
            None => self.slots = None,
        }
        // `(1 - d) * 0.5 + d`, the `1 - d` stored as a float first, which
        // the load does not.
        let d = f64::from(detail);
        self.detail_scale = r(f64::from(r(1.0 - d)) * 0.5 + d);
        self.inv_detail_scale = r(1.0 / f64::from(self.detail_scale));
        self.slots = Some(vec![None; self.slot_count()]);
    }

    /// `ftol(CountIni * DetailScale + 0.5)`.
    #[must_use]
    pub fn slot_count(&self) -> usize {
        let count =
            trunc_to_i32_via_i64(f64::from(self.params.count) * f64::from(self.detail_scale) + 0.5);
        usize::try_from(count).unwrap_or(0)
    }

    /// `Slot1b0`'s first steps for the rock `handle`: not active any more,
    /// its collisions off, until the update places it again. False for a
    /// rock of another manager or one that is not active.
    pub fn deactivate(&mut self, handle: ObjHandle, world: &mut World) -> bool {
        let Some(rock) = self
            .slots
            .iter_mut()
            .flatten()
            .flatten()
            .find(|rock| rock.handle == handle && rock.active)
        else {
            return false;
        };
        rock.active = false;
        world.set_collisions(handle, false);
        true
    }

    /// The loot roll of a rock the player shot
    /// (`FCliDynamicAsteroidGameobj::Slot194`): one `rand()` against one
    /// over the difficulty, then one for the count between the loot's
    /// least and most, scaled by one over the detail scale. The count, or
    /// `None` for no loot.
    pub fn roll_loot(&self, loot: &LootableZoneEntry, rand: &mut CrtRand) -> Option<i32> {
        let roll = f64::from(rand.rand()) * f64::from(RAND_SCALE);
        let chance = 1.0 / f64::from(loot.dynamic_loot_difficulty);
        // Only an ordered "greater" goes on.
        if chance.partial_cmp(&roll) != Some(std::cmp::Ordering::Greater) {
            return None;
        }
        #[allow(clippy::cast_precision_loss)]
        let min = loot.dynamic_loot_count_min as f32;
        let range = r(f64::from(loot.dynamic_loot_count_max) - f64::from(min));
        let scaled = f64::from(rand.rand())
            * f64::from(self.inv_detail_scale)
            * f64::from(range)
            * f64::from(RAND_SCALE)
            + f64::from(min)
            + 0.5;
        Some(trunc_to_i32_via_i64(scaled))
    }

    /// Every rock released (`CliDynamicAsteroidReleaseSlots`, the array
    /// freed as `DYN_ASTEROIDS` off does). A rock the world has lost already
    /// (single player's server unloads the system before the client leaves
    /// it) has no pose to note.
    pub fn release(&mut self, world: &mut World) {
        for rock in self.slots.take().into_iter().flatten().flatten() {
            if world.get(rock.handle).is_none() {
                continue;
            }
            self.released.push(RockPose::of(world, rock.handle));
            world.release_dynamic_asteroid(rock.handle);
        }
    }

    /// `CliDynamicAsteroidUpdate(camera, dt, exclusion)` with
    /// `DYN_ASTEROIDS` on (`enabled`); the time is not read.
    pub fn update(
        &mut self,
        enabled: bool,
        frame: &DynamicFrame<'_>,
        world: &mut World,
        rand: &mut CrtRand,
    ) {
        self.placed.clear();
        if !enabled {
            self.release(world);
            return;
        }
        if self.slots.is_none() {
            self.slots = Some(vec![None; self.slot_count()]);
        }
        // The spawn centre: the camera plus its view axis (the third
        // column) times -PlacementRadiusInner.
        let o = &frame.camera_orientation;
        let neg_inner = -f64::from(self.params.placement_radius_inner);
        let offset = [o[2], o[5], o[8]].map(|c| r(f64::from(c) * neg_inner));
        let p = frame.camera_pos;
        let centre = Vector::new(
            r(f64::from(offset[0]) + f64::from(p[0])),
            r(f64::from(offset[1]) + f64::from(p[1])),
            r(f64::from(offset[2]) + f64::from(p[2])),
        );
        self.spawn_allowed = if frame.player_in_lane {
            false
        } else if let Some(z) = &self.zone {
            z.immersion(centre) > f64::from(SPAWN_IMMERSION)
        } else {
            true
        };
        if self.spawn_allowed
            && let Some(mgr) = frame.exclusion
        {
            let mut unused = 0.0;
            self.spawn_allowed =
                !mgr.is_excluded(centre, ExcludeObjectType::DynamicAsteroid, &mut unused);
        }
        // The `dynast` record's note: the rocks as this update finds them.
        self.note = Some(DynastNote {
            zone: self.zone.as_ref().map_or(0, |z| z.nickname),
            centre: [centre.x, centre.y, centre.z],
            spawn: self.spawn_allowed,
            dt: frame.dt,
            rocks: self
                .slots
                .iter()
                .flatten()
                .map(|slot| {
                    slot.map(|rock| {
                        let pos = world
                            .get(rock.handle)
                            .map_or(Vector::ZERO, |o| o.engine.position);
                        let vel = world.velocity(rock.handle);
                        let rot = world.angular_velocity_os(rock.handle);
                        let (speed_change, rot_speed_change) =
                            world.oracle_core_changes(rock.handle);
                        RockNote {
                            flags: u8::from(rock.placed) | (u8::from(rock.active) << 1),
                            position: [pos.x, pos.y, pos.z],
                            velocity: [vel.x, vel.y, vel.z],
                            speed_change,
                            rot_speed: [rot.x, rot.y, rot.z],
                            rot_speed_change,
                        }
                    })
                })
                .collect(),
            radii: Vec::new(),
            contacts: Vec::new(),
            places: Vec::new(),
        });
        self.trace_contacts(world);
        let radius = f64::from(self.params.placement_radius);
        let radius_sq = radius * radius;
        let far_sq = f64::from(FAR_FACTOR) * radius_sq;
        let fade_sq = radius_sq * f64::from(FADE_FACTOR);
        let band_start = far_sq - fade_sq;
        self.any_visible = false;
        let count = self.slots.as_ref().map_or(0, Vec::len);
        for index in 0..count {
            let mut dist_sq = 0.0_f32;
            let mut fade = false;
            if let Some(Some(rock)) = self.slot_mut(index)
                && rock.placed
            {
                let pos = world
                    .get(rock.handle)
                    .map_or(Vector::ZERO, |o| o.engine.position);
                let dx = r(f64::from(pos.x) - f64::from(centre.x));
                let dy = r(f64::from(pos.y) - f64::from(centre.y));
                let dz = r(f64::from(pos.z) - f64::from(centre.z));
                dist_sq = r(
                    (f64::from(dz) * f64::from(dz) + f64::from(dy) * f64::from(dy))
                        + f64::from(dx) * f64::from(dx),
                );
                if f64::from(dist_sq) > far_sq {
                    rock.placed = false;
                } else {
                    fade = true;
                }
            }
            if fade {
                let Some(Some(rock)) = self.slot_mut(index) else {
                    continue;
                };
                if !rock.active {
                    continue;
                }
                let mut alpha = 1.0;
                if f64::from(dist_sq) > band_start {
                    alpha = (far_sq - f64::from(dist_sq)) / fade_sq;
                }
                rock.alpha = r(alpha);
                if alpha > f64::from(VISIBLE_ALPHA) {
                    self.any_visible = true;
                }
                continue;
            }
            if !self.spawn_allowed {
                if let Some(slot) = self.slot_mut(index)
                    && let Some(rock) = slot.take()
                {
                    self.released.push(RockPose::of(world, rock.handle));
                    world.release_dynamic_asteroid(rock.handle);
                }
                continue;
            }
            if matches!(self.slot_mut(index), Some(None)) {
                let made = self
                    .archetype
                    .and_then(|a| world.spawn_dynamic_asteroid(frame.system, a).ok());
                if let (Some(slot), Some(handle)) = (self.slot_mut(index), made) {
                    *slot = Some(DynamicRock {
                        handle,
                        placed: false,
                        active: false,
                        alpha: 0.0,
                    });
                }
            }
            let Some(Some(rock)) = self.slot_mut(index).copied() else {
                // `dynamic asteroid not created`: the reference goes on
                // through a null pointer; nothing is placed here.
                continue;
            };
            // A random point on the placement sphere about the centre.
            let unit = crate::explosion::random_on_unit_sphere(rand);
            let place_radius = f64::from(self.params.placement_radius);
            let at = Vector::new(
                r(place_radius * f64::from(unit.x) + f64::from(centre.x)),
                r(place_radius * f64::from(unit.y) + f64::from(centre.y)),
                r(place_radius * f64::from(unit.z) + f64::from(centre.z)),
            );
            let was = RockPose::of(world, rock.handle);
            world.set_collisions(rock.handle, false);
            let placed = place(
                world,
                rock.handle,
                at,
                self.params.max_velocity,
                self.params.max_angular_velocity,
                rand,
            );
            if let Some(note) = self.note.as_mut() {
                note.places.push(placed);
            }
            self.placed.push(was);
            world.set_collisions(rock.handle, true);
            if let Some(Some(rock)) = self.slot_mut(index) {
                rock.placed = true;
                rock.active = true;
            }
            self.any_visible = true;
        }
    }

    /// The port-only `dyncontact` trace: each slot's collision radius and
    /// the contacts of the last physics step that name a rock.
    fn trace_contacts(&mut self, world: &World) {
        let Some(note) = self.note.as_mut() else {
            return;
        };
        let slots = self.slots.as_deref().unwrap_or_default();
        for (slot, rock) in slots.iter().enumerate() {
            let Some(rock) = rock else {
                note.radii.push(-1.0);
                continue;
            };
            let Some((system, body)) = world.body(rock.handle) else {
                note.radii.push(-1.0);
                continue;
            };
            let Some(physics) = world.physics(system) else {
                note.radii.push(-1.0);
                continue;
            };
            note.radii
                .push(physics.core(body).map_or(-1.0, |c| c.upper_limit_radius));
            let key = rock.handle.to_key();
            for ev in physics.collisions() {
                let (other, sign) = if ev.object_a == key {
                    (ev.object_b, 1.0)
                } else if ev.object_b == key {
                    (ev.object_a, -1.0)
                } else {
                    continue;
                };
                let n = ev.surface_normal;
                let v = ev.relative_velocity;
                let owner = world.get(game_sim::object::ObjHandle::from_key(other));
                note.contacts.push(ContactNote {
                    slot,
                    other,
                    other_kind: owner.map_or("", |o| kind_name(o.kind)),
                    other_id: owner.map_or(0, |o| o.simple.id),
                    other_archetype: owner.map_or(0, |o| o.archetype),
                    point: [ev.point.x, ev.point.y, ev.point.z],
                    normal: [n.x * sign, n.y * sign, n.z * sign],
                    relative: [v.x * sign, v.y * sign, v.z * sign],
                });
            }
        }
    }

    fn slot_mut(&mut self, index: usize) -> Option<&mut Option<DynamicRock>> {
        self.slots.as_mut()?.get_mut(index)
    }
}

/// `FCliDynamicAsteroidGameobj::Place(pos, max_velocity,
/// max_angular_velocity)`: beamed to `at` at rest with no turn (its
/// rotation since the last PSI kept for its rotation axis), then the
/// velocity and the object-space spin made the random targets (three
/// `rand()` each) through the differences from the current ones. Returns
/// what the `dynplace` record writes.
pub fn place(
    world: &mut World,
    h: ObjHandle,
    at: Vector,
    max_velocity: f32,
    max_angular_velocity: f32,
    rand: &mut CrtRand,
) -> DynplaceNote {
    // `PhySys::BeamR(object, pos, identity, true)`.
    world.beam_object_r(h, at, Matrix::IDENTITY, true);
    let unit = |rand: &mut CrtRand| r(f64::from(rand.rand()) * f64::from(RAND_SCALE2) - 1.0);
    let x = unit(rand);
    let y = unit(rand);
    let z = unit(rand);
    // Each squared, negated unless the value is above 0.
    let signed = |v: f32| {
        let sq = r(f64::from(v) * f64::from(v));
        if v > 0.0 { sq } else { -sq }
    };
    let m = f64::from(max_velocity);
    let target = Vector::new(
        r(f64::from(signed(x)) * m),
        r(f64::from(signed(y)) * m),
        r(f64::from(signed(z)) * m),
    );
    let current = world.velocity(h);
    let delta = Vector::new(
        r(f64::from(target.x) - f64::from(current.x)),
        r(f64::from(target.y) - f64::from(current.y)),
        r(f64::from(target.z) - f64::from(current.z)),
    );
    world.add_to_velocity(h, delta);
    let ang_current = world.angular_velocity_os(h);
    let ma = f64::from(max_angular_velocity);
    let r1 = r(f64::from(rand.rand()) * f64::from(RAND_SCALE));
    let r2_scaled = r(f64::from(rand.rand()) * f64::from(RAND_SCALE) * ma);
    let ang_x = r((f64::from(r2_scaled) + f64::from(r2_scaled)) - ma);
    let r1_scaled = r(f64::from(r1) * ma);
    let ang_y = r((f64::from(r1_scaled) + f64::from(r1_scaled)) - ma);
    let ang_z = r(f64::from(rand.rand()) * ma * f64::from(RAND_SCALE2) - ma);
    let ang_delta = Vector::new(
        r(f64::from(ang_x) - f64::from(ang_current.x)),
        r(f64::from(ang_y) - f64::from(ang_current.y)),
        r(f64::from(ang_z) - f64::from(ang_current.z)),
    );
    world.add_to_angular_velocity_os(h, ang_delta);
    DynplaceNote {
        at: [at.x, at.y, at.z],
        target: [target.x, target.y, target.z],
        current: [current.x, current.y, current.z],
        ang_current: [ang_current.x, ang_current.y, ang_current.z],
        ang_target: [ang_x, ang_y, ang_z],
    }
}

/// `ASTEROIDS`.
pub const OPT_ASTEROIDS: u32 = 0x21;
/// `[OBJECTS]`.
pub const OPT_OBJECTS: u32 = 0x1b;
/// `DYN_ASTEROIDS`.
pub const OPT_DYN_ASTEROIDS: u32 = 0x22;
/// `[EFFECTS]`.
pub const OPT_EFFECTS: u32 = 0x25;
/// `ASTEROID_EXT`.
pub const OPT_ASTEROID_EXT: u32 = 0x2c;

/// The game options the fields' update reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AsteroidOptions {
    /// `ASTEROIDS` (0x21).
    pub asteroids: bool,
    /// `[OBJECTS]` (0x1b).
    pub objects: bool,
    /// `DYN_ASTEROIDS` (0x22).
    pub dynamic: bool,
    /// `[EFFECTS]` (0x25).
    pub effects: bool,
    /// `ASTEROID_EXT` (0x2c).
    pub asteroid_ext: i32,
}

impl Default for AsteroidOptions {
    fn default() -> Self {
        AsteroidOptions {
            asteroids: true,
            objects: true,
            dynamic: true,
            effects: true,
            asteroid_ext: 2,
        }
    }
}

/// What the fields' update reads of the frame besides the options.
pub struct FieldsFrame {
    /// The active camera's position and orientation (row-major).
    pub camera_pos: [f32; 3],
    pub camera_orientation: [f32; 9],
    /// The active camera's hard cut (`+0xbc`).
    pub cut: bool,
    /// The frame's time.
    pub dt: f32,
    /// The player's ship is in a trade lane.
    pub player_in_lane: bool,
    /// The active system.
    pub system: u32,
}

/// `CliAsteroidUpdateFields(camera, dt)`'s dynamic asteroids: with
/// `ASTEROIDS` on, each field in order (`CliAsteroidUpdate`) advances its
/// exclusion timer and, above 0.5 or on a camera cut, sorts its exclusion
/// zones about the camera; then with `[OBJECTS]` on, after the common
/// field's cube events (not ported here), each of its managers updates.
pub fn update_fields(
    fields: &mut [super::billboards::ClientAsteroidField],
    options: AsteroidOptions,
    frame: &FieldsFrame,
    world: &mut World,
    rand: &mut CrtRand,
) {
    if !options.asteroids {
        return;
    }
    let p = frame.camera_pos;
    let camera = Vector::new(p[0], p[1], p[2]);
    for field in fields {
        field.exclusion_timer = r(f64::from(field.exclusion_timer) + f64::from(frame.dt));
        if field.exclusion_timer > 0.5 || frame.cut {
            field.exclusion_timer = 0.0;
            if let Some(mgr) = field.exclusion.as_mut() {
                mgr.sort(camera);
            }
        }
        if !options.objects {
            continue;
        }
        let dynamic_frame = DynamicFrame {
            camera_pos: frame.camera_pos,
            camera_orientation: frame.camera_orientation,
            player_in_lane: frame.player_in_lane,
            system: frame.system,
            exclusion: field.exclusion.as_ref(),
            dt: frame.dt,
        };
        for manager in &mut field.dynamic {
            manager.update(options.dynamic, &dynamic_frame, world, rand);
        }
    }
}

/// `CliAsteroidTickFields(camera)`'s billboards, in the space draw: with
/// `ASTEROIDS` on, each field in order whose file has billboards, with
/// `ASTEROID_EXT` above 1, `[EFFECTS]` on and the camera near its zone
/// (`BillboardNearCamera`), places its rocks (`BillboardDraw`'s draws,
/// [`super::billboards::BillboardBlock::place_rocks`]). `zone_of` gives a
/// field's zone. The ambient pass, the cubes and the draw itself are not
/// made here (D1724).
pub fn place_billboards(
    fields: &mut [super::billboards::ClientAsteroidField],
    options: AsteroidOptions,
    frame: &FieldsFrame,
    zone_of: &dyn Fn(u32) -> Option<Zone>,
    rand: &mut CrtRand,
) {
    for field in fields.iter_mut() {
        if let Some(block) = field.billboards.as_mut() {
            block.placed = false;
            block.gate = if options.asteroids {
                super::billboards::GATE_NOT_RUN
            } else {
                super::billboards::GATE_ASTEROIDS_OFF
            };
        }
    }
    if !options.asteroids {
        return;
    }
    for field in fields {
        let zone = zone_of(field.zone);
        let Some(block) = field.billboards.as_mut() else {
            continue;
        };
        block.zone_distance = zone.as_ref().map_or(-1.0, |z| {
            let d = [z.pos.x, z.pos.y, z.pos.z]
                .iter()
                .zip(frame.camera_pos)
                .map(|(c, p)| f64::from(p) - f64::from(*c))
                .map(|d| d * d)
                .sum::<f64>();
            d.sqrt() as f32
        });
        if options.asteroid_ext <= 1 {
            block.gate = super::billboards::GATE_ASTEROID_EXT;
            continue;
        }
        if !options.effects {
            block.gate = super::billboards::GATE_EFFECTS_OFF;
            continue;
        }
        if !block.near_camera(zone.as_ref(), frame.camera_pos) {
            block.gate = super::billboards::GATE_FAR;
            continue;
        }
        let has_shape = block.params.shape.is_some();
        // `BillboardDraw`: the frame faces the camera first, then the
        // rocks are placed, hidden and faded (the zone, the field's
        // exclusion manager).
        let o = &frame.camera_orientation;
        block.right = super::billboard_draw::face_camera(&mut block.up, [-o[2], -o[5], -o[8]]);
        block.place_and_fade(
            frame.camera_pos,
            &frame.camera_orientation,
            frame.cut,
            has_shape,
            zone.as_ref(),
            field.exclusion.as_ref(),
            rand,
        );
        block.placed = true;
        block.gate = super::billboards::GATE_PLACED;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manager(inv_detail_scale: f32) -> DynamicAsteroidManager {
        DynamicAsteroidManager {
            params: DynamicAsteroids::default(),
            archetype: None,
            model: None,
            mesh: None,
            detail_scale: 1.0 / inv_detail_scale,
            inv_detail_scale,
            camera_pos: Vector::ZERO,
            zone: None,
            slots: None,
            spawn_allowed: false,
            any_visible: false,
            note: None,
            placed: Vec::new(),
            released: Vec::new(),
        }
    }

    /// The roll draws once when it fails and twice when it gives loot; the
    /// count lies between the loot's least and most, more with fewer rocks.
    #[test]
    fn the_loot_roll_draws_the_chance_then_the_count() {
        let loot = LootableZoneEntry {
            dynamic_loot_count_min: 2,
            dynamic_loot_count_max: 6,
            dynamic_loot_difficulty: 4,
            ..LootableZoneEntry::default()
        };
        let (one, two) = (manager(1.0), manager(2.0));
        let (mut given, mut most) = (0, 0);
        // Spread out: neighbouring seeds' first draws are nearly equal.
        for seed in (0u32..400).map(|i| i.wrapping_mul(0x9e37_79b1)) {
            let mut rand = CrtRand::with_seed(seed);
            let mut expected = CrtRand::with_seed(seed);
            let chance = expected.rand();
            let count = one.roll_loot(&loot, &mut rand);
            if chance < 8192 {
                let draw = f64::from(expected.rand()) / 32768.0;
                #[allow(clippy::cast_possible_truncation)]
                let want = (draw * 4.0 + 2.5) as i32;
                assert_eq!(count, Some(want), "seed {seed}");
                assert!((2..=6).contains(&want));
                given += 1;
                let twice = two
                    .roll_loot(&loot, &mut CrtRand::with_seed(seed))
                    .expect("loot");
                assert!(twice >= want);
                most = most.max(twice);
            } else {
                assert_eq!(count, None, "seed {seed}");
            }
            assert_eq!(rand.rand(), expected.rand(), "the draws of seed {seed}");
        }
        assert!((60..140).contains(&given), "{given} of 400 at one in four");
        assert!(most > 6, "{most}");
    }

    /// A rock shot goes out of play with its collisions off, once: a second
    /// hit of the same frame finds it inactive. Another manager's rock is
    /// left alone.
    #[test]
    fn a_rock_is_put_out_of_play_once() {
        use game_sim::data::archetype::eq_obj::Ship;
        use game_sim::data::config::GameData;
        use game_sim::object::world::{ShipSpawn, WorldConfig};
        // Any object with a body stands for the rock.
        let mut data = GameData::default();
        let ship = Ship::new(&mut data.strings);
        data.archetypes.ships.insert(0x1234, ship);
        let mut world = World::new(std::sync::Arc::new(data), WorldConfig::default());
        world.load_system(7);
        let spawn = ShipSpawn::new(0x1234, 0, Vector::ZERO, Matrix::IDENTITY);
        let handle = world.spawn_ship(7, &spawn).expect("the object");
        world.set_collisions(handle, true);
        let collides = |world: &World| {
            let body = world.get(handle).and_then(|o| o.physical.body);
            world
                .physics(7)
                .zip(body)
                .is_some_and(|(p, b)| p.collision_state(b))
        };
        let mut other = manager(1.0);
        let mut own = manager(1.0);
        own.slots = Some(vec![Some(DynamicRock {
            handle,
            placed: true,
            active: true,
            alpha: 1.0,
        })]);
        assert!(!other.deactivate(handle, &mut world));
        assert!(collides(&world));
        assert!(own.deactivate(handle, &mut world));
        assert!(!collides(&world));
        assert!(!own.deactivate(handle, &mut world), "the second hit");
        let rock = own.slots.as_ref().and_then(|s| s[0]).expect("the rock");
        assert!(rock.placed && !rock.active);
    }
}
