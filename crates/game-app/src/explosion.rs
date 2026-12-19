//! The client's explosions (`Action_Explode`, `client_explosion.cpp`;
//! work package P5.6): an exploding object's action over its lifetime.
//!
//! - **Its start** ([`ExplodeAction::create`]): the lifetime drawn between
//!   the archetype's two (`rand()`); with an impulse, a push away from the
//!   blast for the player's ship (unless it is the one exploding) and every
//!   client object of buckets 10 and 9 whose centre of mass the blast's
//!   radius reaches; with damage, the HUD damage indicator's flash toward
//!   the blast when it reaches the player's ship (the caller's, since the
//!   HUD is P5.7's); then a first update with no time passed.
//! - **Each update** ([`ExplodeAction::update`]): every effect whose delay
//!   was reached (or, with a negative delay, every effect once the
//!   lifetime ran out) starts as a world one-shot at the blast point with
//!   the object's orientation and velocity. Once the lifetime ran out the
//!   object is finished unless `process` is none, and a shatter breaks it
//!   up.
//!
//! - **The debris** (decision O63): a shatter's pieces are the world's
//!   (`World::collect_shatter_pieces`), each made debris
//!   ([`crate::debris::DebrisObject`]) with a record drawn by weight
//!   (`PickExplosionDebrisArch`), given a sphere body when it has none, and
//!   flung from the object's centre of mass; the innards are `[Simple]`
//!   objects spawned around the blast. The outcome hands the debris to the
//!   caller.

use game_sim::data::archetype::misc::Explosion;
use game_sim::object::{ObjHandle, World};
use neuron_core::math::{Transform, Vector};
use neuron_core::rng::CrtRand;

use crate::effect_arch::EffectArchDb;
use crate::effect_spawn::{Placement, SpawnOptions, create_one_shot};
use crate::objects::{ClientObjectKind, ClientObjects};
use crate::space_effects::{ObjectEffects, SpaceEffects};

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// `a <= b`, false when either is NaN (the reference's ordered tests,
/// negated where it jumps on the unordered case).
fn at_most<T: PartialOrd>(a: T, b: T) -> bool {
    a <= b
}

/// `a < b`, false when either is NaN.
fn below<T: PartialOrd>(a: T, b: T) -> bool {
    a < b
}

/// `kRandScale`, 1/32768.
const RAND_SCALE: f32 = 3.051_757_8e-5;

/// `GRandTwoPi`: 2 pi rounded through a float.
const RAND_TWO_PI: f64 = 6.283_185_482_025_146_5;

/// `random_on_unit_sphere` (`Common/common_misc.cpp:500`): two draws
/// stored as floats; `cos(theta) = 2 u1 - 1`, clamped below on the
/// unrounded value and above on the stored one; `phi = u2 * 2 pi`.
#[must_use]
pub fn random_on_unit_sphere(rng: &mut CrtRand) -> Vector {
    let u1 = r(f64::from(rng.rand()) * e(RAND_SCALE));
    let u2 = r(f64::from(rng.rand()) * e(RAND_SCALE));
    let cos_raw = e(u1) + e(u1) - 1.0;
    let mut cos_theta = r(cos_raw);
    if cos_raw < -1.0 {
        cos_theta = -1.0;
    }
    if cos_theta > 1.0 {
        cos_theta = 1.0;
    }
    let theta = e(cos_theta).acos();
    let phi = e(u2) * RAND_TWO_PI;
    let sin_theta = theta.sin();
    Vector::new(
        r(phi.sin() * sin_theta),
        r(theta.cos()),
        r(phi.cos() * sin_theta),
    )
}

/// What an explosion reads and changes.
pub struct ExplodeCx<'a> {
    /// The session's world.
    pub world: &'a mut World,
    /// The client's objects.
    pub objects: &'a mut ClientObjects,
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a EffectArchDb,
    /// The engine's particle system.
    pub fx: &'a mut dyn crate::fx_host::FxHost,
    /// The `[EFFECTS]` and `PARTICLES` options.
    pub options: SpawnOptions,
    /// The player's ship (`GetPlayerObjRW`).
    pub player: Option<ObjHandle>,
    /// The client's `rand()`.
    pub rng: &'a mut CrtRand,
    /// The debris archetypes (`[Data] debris`); `None` makes no debris.
    pub debris: Option<&'a crate::debris_arch::DebrisArchDb>,
}

/// What an update asks of its caller beside the effects it started.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExplodeOutcome {
    /// The action goes on (its lifetime is still above 0, or NaN).
    pub running: bool,
    /// The object is finished (the game object's slot 87, `process` other
    /// than none, once the lifetime ran out).
    pub finish_owner: bool,
    /// `process` is shatter: the object broke into debris (`Shatter`).
    pub shatter: bool,
    /// The innards debris was spawned (`SpawnInnardsDebris`).
    pub innards_debris: bool,
    /// The debris this update made, for the caller to run.
    pub debris: Vec<crate::debris::DebrisObject>,
    /// What `Shatter` found, for the oracle's port-only `shatter` record.
    pub shatter_note: Option<ShatterNote>,
}

/// What a `Shatter` found: the owner's id, its items still connected (a
/// mount on a live attachment) as it began, the pieces `CollectChildPieces`
/// gave and those of them with a radius above 0, which became debris.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShatterNote {
    /// The owner's id.
    pub id: u32,
    /// Its items connected as the shatter began.
    pub connected: usize,
    /// The pieces collected.
    pub pieces: usize,
    /// The pieces with a radius above 0.
    pub with_radius: usize,
    /// Each piece's instance name, archetype and radius, in the order
    /// collected.
    pub parts: Vec<(Vec<u8>, u32, f32)>,
}

/// `Action_Explode`.
#[derive(Clone, Debug, PartialEq)]
pub struct ExplodeAction {
    /// +0x08 the explosion archetype.
    pub arch: Explosion,
    /// +0x0c the exploding object.
    pub owner: ObjHandle,
    /// +0x10 the blast point.
    pub position: Vector,
    /// +0x18 the time left.
    pub lifetime: f32,
    /// +0x20 the time run, -1 before the first update.
    pub elapsed: f32,
    /// +0x24 the time run before the last update, -1 before it.
    pub prev_elapsed: f32,
}

impl ExplodeAction {
    /// `Action_Explode::Create(arch, owner, pos)`: the action with its
    /// drawn lifetime, the impulses, then the first update (`dt` 0). The
    /// point the HUD damage indicator flashes toward when the blast
    /// reaches the player's ship (`FlashTowardsPoint`) comes back with the
    /// first update's outcome.
    pub fn create(
        arch: &Explosion,
        owner: ObjHandle,
        position: Vector,
        cx: &mut ExplodeCx<'_>,
        owner_done: bool,
    ) -> (Self, Option<Vector>, ExplodeOutcome) {
        let lifetime = r(f64::from(cx.rng.rand())
            * e(RAND_SCALE)
            * (e(arch.lifetime_max) - e(arch.lifetime))
            + e(arch.lifetime));
        let mut action = Self {
            arch: arch.clone(),
            owner,
            position,
            lifetime,
            elapsed: -1.0,
            prev_elapsed: -1.0,
        };
        let owner_id = cx.world.get(owner).map(|o| o.simple.id);
        let player_id = cx.player.and_then(|p| cx.world.get(p)).map(|o| o.simple.id);
        let player_is_other = cx.player.is_some() && player_id != owner_id;
        if arch.impulse > 0.0 {
            if player_is_other && let Some(p) = cx.player {
                action.apply_impulse(cx, p);
            }
            for bucket in [10, 9] {
                let Some(kind) = ClientObjectKind::from_bucket(bucket) else {
                    continue;
                };
                let targets: Vec<ObjHandle> = cx
                    .objects
                    .bucket(kind)
                    .filter_map(|(_, o)| o.handle)
                    .collect();
                for t in targets {
                    action.apply_impulse(cx, t);
                }
            }
        }
        let mut flash = None;
        if (arch.hull_damage > 0.0 || arch.energy_damage > 0.0)
            && player_is_other
            && let Some(p) = cx.player
        {
            let (radius, center) = cx.world.physical_radius_r(p);
            let reach = r(e(radius) + e(arch.radius));
            let dx = r(e(position.x) - e(center.x));
            let dy = r(e(position.y) - e(center.y));
            let dz = r(e(position.z) - e(center.z));
            if e(reach) * e(reach) > (e(dx) * e(dx) + e(dz) * e(dz)) + e(dy) * e(dy) {
                flash = Some(position);
            }
        }
        let outcome = action.update(0.0, cx, owner_done);
        (action, flash, outcome)
    }

    /// `LifetimeEndedThisTick`: the lifetime is at or below 0 and this is
    /// the first update or it was above 0 before it.
    fn lifetime_ended_this_tick(&self) -> bool {
        if !at_most(self.lifetime, 0.0) {
            return false;
        }
        if self.prev_elapsed == -1.0 {
            return true;
        }
        r(e(self.elapsed) - e(self.prev_elapsed) + e(self.lifetime)) > 0.0
    }

    /// `DelayReachedThisTick(delay)`: a delay below 0 (or NaN) waits for
    /// the lifetime's end; otherwise the delay falls in this update.
    fn delay_reached_this_tick(&self, delay: f32) -> bool {
        if !at_most(0.0, delay) {
            return self.lifetime_ended_this_tick();
        }
        if !below(self.prev_elapsed, delay) {
            return false;
        }
        self.elapsed >= delay
    }

    /// `Action_Explode::update(dt)`; nothing when the object is done
    /// (`owner_done`, the game object's slot 86).
    pub fn update(&mut self, dt: f32, cx: &mut ExplodeCx<'_>, owner_done: bool) -> ExplodeOutcome {
        let mut out = ExplodeOutcome::default();
        if owner_done {
            return out;
        }
        self.prev_elapsed = self.elapsed;
        self.elapsed = if self.elapsed == -1.0 {
            dt
        } else {
            r(e(dt) + e(self.elapsed))
        };
        self.lifetime = r(e(self.lifetime) - e(dt));
        for effect in self.arch.effects.clone() {
            if !self.delay_reached_this_tick(effect.strength) {
                continue;
            }
            let (orientation, velocity) = cx
                .world
                .get(self.owner)
                .map_or((neuron_core::math::Matrix::IDENTITY, Vector::ZERO), |o| {
                    (o.engine.orientation, cx.world.velocity(self.owner))
                });
            if effect.fx == 0 {
                continue;
            }
            let Some(arch) = cx.db.find(effect.fx) else {
                continue;
            };
            let host = ObjectEffects {
                objects: &*cx.objects,
                view: &*cx.world,
                lod: None,
                fields: None,
            };
            let _ = create_one_shot(
                cx.effects,
                cx.db,
                arch,
                Placement::World {
                    local: Transform::new(orientation, self.position),
                    velocity,
                },
                None,
                cx.options,
                false,
                &host,
                cx.fx,
            );
        }
        if self.arch.innards_debris_num > 0.0
            && self.delay_reached_this_tick(self.arch.innards_debris_start_time)
        {
            out.innards_debris = true;
            self.spawn_innards_debris(cx, &mut out);
        }
        if self.lifetime_ended_this_tick() {
            out.finish_owner = self.arch.process != 2;
            if self.arch.process == 0 {
                out.shatter = true;
                self.shatter(cx, &mut out);
            }
        }
        out.running = !at_most(self.lifetime, 0.0);
        out
    }

    /// The debris parts of the context.
    fn debris_cx<'b>(cx: &'b mut ExplodeCx<'_>) -> crate::debris::DebrisCx<'b> {
        crate::debris::DebrisCx {
            world: cx.world,
            objects: cx.objects,
            effects: cx.effects,
            db: cx.db,
            fx: cx.fx,
            options: cx.options,
            rng: cx.rng,
        }
    }

    /// `Shatter`: each piece of the object's instance tree, at most
    /// `num_child_pieces` (`CollectChildPieces`, the world's): a piece
    /// without a radius is released; else, with a debris record drawn by
    /// weight, it gets a sphere body when it has none (in the object's
    /// collision group), becomes debris, carries the object's velocity, is
    /// flung from the object's centre of mass by `debris_impulse` with a
    /// random scatter of a quarter of it, and spun at random.
    fn shatter(&self, cx: &mut ExplodeCx<'_>, out: &mut ExplodeOutcome) {
        {
            let o = cx.world.get(self.owner);
            let v = cx.world.velocity(self.owner);
            let p = cx.world.center_of_mass(self.owner);
            game_sim::pt10_range(
                12420,
                12500,
                &format!(
                    "explodeowner shatter id={} arch={} pos=({:.2},{:.2},{:.2}) vel=({:.4},{:.4},{:.4}) group={:?}",
                    o.map_or(0, |o| o.simple.id),
                    o.map_or(0, |o| o.archetype),
                    p.x,
                    p.y,
                    p.z,
                    v.x,
                    v.y,
                    v.z,
                    String::from_utf8_lossy(&cx.world.collision_group(self.owner)),
                ),
            );
        }
        let Some(db) = cx.debris else {
            return;
        };
        let connected = cx
            .world
            .get(self.owner)
            .and_then(|o| o.equipped.as_deref())
            .map_or(0, |eq| {
                eq.equipment
                    .iter()
                    .filter(|e| e.mount.as_ref().is_some_and(|m| m.connected))
                    .count()
            });
        let id = cx.world.get(self.owner).map_or(0, |o| o.simple.id);
        let pieces = cx
            .world
            .collect_shatter_pieces(self.owner, self.arch.num_child_pieces);
        let mut note = ShatterNote {
            id,
            connected,
            pieces: pieces.len(),
            with_radius: 0,
            parts: pieces
                .iter()
                .map(|&p| {
                    let instance = cx.world.get(p).and_then(|o| o.engine.instance);
                    let name = cx
                        .world
                        .scene()
                        .instance_name(instance)
                        .0
                        .unwrap_or_default()
                        .to_vec();
                    let arch = cx.world.get(p).map_or(0, |o| o.archetype);
                    (name, arch, cx.world.object_radius_r(p).0)
                })
                .collect(),
        };
        let group = cx.world.collision_group(self.owner);
        for piece in pieces {
            if !below(0.0, cx.world.object_radius_r(piece).0) {
                cx.world.destroy(piece, 0);
                continue;
            }
            note.with_radius += 1;
            let arch = pick_debris_arch(&self.arch.debris_types, db, cx.rng);
            cx.world.build_piece_sphere(piece, &group);
            let mut debris =
                crate::debris::DebrisObject::for_object(piece, &arch, &mut Self::debris_cx(cx));
            debris.split_from(self.owner, cx.world);
            let owner_center = cx.world.center_of_mass(self.owner);
            let owner_velocity = cx.world.velocity(self.owner);
            let piece_center = cx.world.center_of_mass(piece);
            let mut d = Vector::new(
                r(e(piece_center.x) - e(owner_center.x)),
                r(e(piece_center.y) - e(owner_center.y)),
                r(e(piece_center.z) - e(owner_center.z)),
            );
            let distance = (e(d.y) * e(d.y) + e(d.z) * e(d.z) + e(d.x) * e(d.x)).sqrt();
            if distance < 0.0001 {
                d = random_on_unit_sphere(cx.rng);
            }
            let impulse = self.arch.debris_impulse;
            let length = r((e(d.y) * e(d.y) + e(d.z) * e(d.z) + e(d.x) * e(d.x)).sqrt());
            let scale = r(e(impulse) / e(length));
            d = Vector::new(
                r(e(d.x) * e(scale)),
                r(e(d.y) * e(scale)),
                r(e(d.z) * e(scale)),
            );
            let scatter =
                game_sim::object::csys::random_inside_sphere(r(e(impulse) * 0.25), cx.rng);
            d = Vector::new(
                r(e(d.x) + e(scatter.x)),
                r(e(d.y) + e(scatter.y)),
                r(e(d.z) + e(scatter.z)),
            );
            let v0 = cx.world.velocity(piece);
            cx.world.add_to_velocity(piece, owner_velocity);
            let v1 = cx.world.velocity(piece);
            if cx.world.body(piece).is_some() {
                cx.world.linear_impulse(piece, d, 1.0);
            }
            let v2 = cx.world.velocity(piece);
            game_sim::pt10_range(
                11989,
                12500,
                &format!(
                    "piece {piece:?} arch={} radius={:.3} mass={:.3} owner_v=({:.2},{:.2},{:.2}) d=({:.2},{:.2},{:.2}) v0=({:.2},{:.2},{:.2}) v1=({:.2},{:.2},{:.2}) v2=({:.2},{:.2},{:.2})",
                    cx.world.get(piece).map_or(0, |o| o.archetype),
                    cx.world.object_radius_r(piece).0,
                    cx.world.mass(piece),
                    owner_velocity.x,
                    owner_velocity.y,
                    owner_velocity.z,
                    d.x,
                    d.y,
                    d.z,
                    v0.x,
                    v0.y,
                    v0.z,
                    v1.x,
                    v1.y,
                    v1.z,
                    v2.x,
                    v2.y,
                    v2.z
                ),
            );
            let spin = game_sim::object::csys::random_inside_sphere(2.0, cx.rng);
            cx.world.add_to_angular_velocity_os(piece, spin);
            out.debris.push(debris);
        }
        out.shatter_note = Some(note);
    }

    /// `SpawnInnardsDebris`: `innards_debris_num` pieces, each a drawn
    /// `innards_debris_object` at a random point inside the spawn radius
    /// (`innards_debris_radius` when above 0, else the object's radius)
    /// around the blast, in the object's collision group, flung along its
    /// offset at up to twice `debris_impulse` plus the object's velocity,
    /// and spun at random. No objects listed is reported and makes none.
    fn spawn_innards_debris(&self, cx: &mut ExplodeCx<'_>, out: &mut ExplodeOutcome) {
        {
            let o = cx.world.get(self.owner);
            let v = cx.world.velocity(self.owner);
            let p = cx.world.center_of_mass(self.owner);
            game_sim::pt10_range(
                12420,
                12500,
                &format!(
                    "explodeowner innards id={} arch={} pos=({:.2},{:.2},{:.2}) vel=({:.4},{:.4},{:.4}) group={:?}",
                    o.map_or(0, |o| o.simple.id),
                    o.map_or(0, |o| o.archetype),
                    p.x,
                    p.y,
                    p.z,
                    v.x,
                    v.y,
                    v.z,
                    String::from_utf8_lossy(&cx.world.collision_group(self.owner)),
                ),
            );
        }
        let Some(db) = cx.debris else {
            return;
        };
        let mut spawn_radius = cx.world.object_radius_r(self.owner).0;
        if self.arch.innards_debris_radius > 0.0 {
            spawn_radius = self.arch.innards_debris_radius;
        }
        let objects = self.arch.innards_debris_objects.clone();
        let count = i32::try_from(objects.len()).unwrap_or(i32::MAX);
        if count <= 0 || !below(0.0, self.arch.innards_debris_num) {
            return;
        }
        // `StarSysGetActiveSystemId()`: the system the owner is in (a
        // plain object, a piece, has no `CSimple` system of its own).
        let Some(system) = cx.world.get(self.owner).map(|o| o.physical.system) else {
            return;
        };
        let group = cx.world.collision_group(self.owner);
        let mut spawned = 0i32;
        loop {
            let pick = (cx.rng.rand().wrapping_mul(count)) / 32768;
            let offset = game_sim::object::csys::random_inside_sphere(spawn_radius, cx.rng);
            let at = Vector::new(
                r(e(offset.x) + e(self.position.x)),
                r(e(offset.y) + e(self.position.y)),
                r(e(offset.z) + e(self.position.z)),
            );
            let simple = usize::try_from(pick)
                .ok()
                .and_then(|i| objects.get(i))
                .copied()
                .unwrap_or(0);
            let arch = pick_debris_arch(&self.arch.debris_types, db, cx.rng);
            if let Some(debris) = crate::debris::DebrisObject::from_simple(
                system,
                simple,
                &arch,
                at,
                &mut Self::debris_cx(cx),
            ) {
                cx.world.set_collision_group(debris.handle, &group);
                let speed2 = r(e(self.arch.debris_impulse) + e(self.arch.debris_impulse));
                let length = (e(offset.y) * e(offset.y)
                    + e(offset.z) * e(offset.z)
                    + e(offset.x) * e(offset.x))
                .sqrt();
                let scale = r(f64::from(cx.rng.rand()) * e(RAND_SCALE) * e(speed2) / length);
                let owner_velocity = cx.world.velocity(self.owner);
                let v = Vector::new(
                    r(e(r(e(offset.x) * e(scale))) + e(owner_velocity.x)),
                    r(e(r(e(offset.y) * e(scale))) + e(owner_velocity.y)),
                    r(e(r(e(offset.z) * e(scale))) + e(owner_velocity.z)),
                );
                cx.world.add_to_velocity(debris.handle, v);
                let spin = game_sim::object::csys::random_inside_sphere(5.0, cx.rng);
                cx.world.add_to_angular_velocity_os(debris.handle, spin);
                out.debris.push(debris);
            }
            spawned += 1;
            if !below(spawned as f32, self.arch.innards_debris_num) {
                break;
            }
        }
    }

    /// `ApplyImpulse(target)`: a target whose centre of mass lies strictly
    /// inside the blast's radius is pushed away from the blast point (a
    /// random direction from exactly on it) by the impulse, at the blast
    /// point, when it has a body.
    fn apply_impulse(&self, cx: &mut ExplodeCx<'_>, target: ObjHandle) {
        if cx.world.get(target).is_none() {
            return;
        }
        let center = cx.world.center_of_mass(target);
        let radius = self.arch.radius;
        let dx = r(e(center.x) - e(self.position.x));
        let dy = r(e(center.y) - e(self.position.y));
        let dz = r(e(center.z) - e(self.position.z));
        if !below(
            (e(dz) * e(dz) + e(dy) * e(dy)) + e(dx) * e(dx),
            e(radius) * e(radius),
        ) {
            return;
        }
        let length_sq = r((e(dz) * e(dz) + e(dy) * e(dy)) + e(dx) * e(dx));
        let direction = if length_sq == 0.0 {
            random_on_unit_sphere(cx.rng)
        } else {
            let inv = r(1.0 / e(length_sq).sqrt());
            Vector::new(r(e(dx) * e(inv)), r(e(dy) * e(inv)), r(e(dz) * e(inv)))
        };
        let impulse = self.arch.impulse;
        let push = Vector::new(
            r(e(direction.x) * e(impulse)),
            r(e(direction.y) * e(impulse)),
            r(e(direction.z) * e(impulse)),
        );
        if cx.world.body(target).is_some() {
            cx.world.add_impulse_at_point(target, push, self.position);
        }
    }
}

/// `PickExplosionDebrisArch(types)`: a roll in [0, 1) against the running
/// sum of the weights (on the x87, so in double); the first entry the roll
/// falls below is looked up, a miss or a roll past the end taking the
/// default record.
fn pick_debris_arch(
    types: &[game_sim::data::archetype::misc::ExplosionDebris],
    db: &crate::debris_arch::DebrisArchDb,
    rng: &mut CrtRand,
) -> crate::debris_arch::DebrisArch {
    let roll = r(f64::from(rng.rand()) * e(RAND_SCALE));
    let mut sum = 0.0f64;
    for t in types {
        sum += e(t.count);
        if e(roll) < sum {
            return db.find(t.debris).copied().unwrap_or(db.default);
        }
    }
    db.default
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare() -> ExplodeAction {
        ExplodeAction {
            arch: Explosion::new(1),
            owner: ObjHandle::from_key(0),
            position: Vector::ZERO,
            lifetime: 1.0,
            elapsed: -1.0,
            prev_elapsed: -1.0,
        }
    }

    #[test]
    fn the_delays_fall_in_one_tick_each() {
        let mut a = bare();
        // First tick at 0: a delay of 0 is reached, 0.5 not yet.
        a.prev_elapsed = -1.0;
        a.elapsed = 0.0;
        assert!(a.delay_reached_this_tick(0.0));
        assert!(!a.delay_reached_this_tick(0.5));
        // From 0.4 to 0.6: 0.5 falls in it, 0.0 does not again.
        a.prev_elapsed = 0.4;
        a.elapsed = 0.6;
        assert!(a.delay_reached_this_tick(0.5));
        assert!(!a.delay_reached_this_tick(0.0));
        // A negative delay waits for the lifetime's end.
        a.lifetime = 0.1;
        assert!(!a.delay_reached_this_tick(-1.0));
        a.lifetime = -0.1;
        assert!(a.delay_reached_this_tick(-1.0), "ended in this tick");
        a.prev_elapsed = 0.6;
        a.elapsed = 0.8;
        a.lifetime = -0.3;
        assert!(!a.delay_reached_this_tick(-1.0), "ended before it");
    }

    #[test]
    fn a_nan_delay_takes_the_lifetime_test() {
        let mut a = bare();
        a.prev_elapsed = -1.0;
        a.elapsed = 0.0;
        a.lifetime = 0.0;
        assert!(a.delay_reached_this_tick(f32::NAN));
    }

    #[test]
    fn the_unit_sphere_point_is_on_the_sphere() {
        let mut rng = CrtRand::default();
        for _ in 0..50 {
            let v = random_on_unit_sphere(&mut rng);
            let len = (e(v.x) * e(v.x) + e(v.y) * e(v.y) + e(v.z) * e(v.z)).sqrt();
            assert!((len - 1.0).abs() < 1e-5, "{v:?}");
        }
    }
}
