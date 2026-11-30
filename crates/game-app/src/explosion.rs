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
//! The shatter (`Shatter`, `CollectChildPieces`) and the innards debris
//! (`SpawnInnardsDebris`) make debris objects (`client_debris.cpp`), which
//! are not ported yet: [`ExplodeAction::update`] reports them (D1410).

use game_sim::data::archetype::misc::Explosion;
use game_sim::object::{ObjHandle, World};
use neuron_client::render::effects::host::ParticleHost;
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
    pub objects: &'a ClientObjects,
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a EffectArchDb,
    /// The engine's particle system.
    pub fx: &'a mut dyn ParticleHost,
    /// The `[EFFECTS]` and `PARTICLES` options.
    pub options: SpawnOptions,
    /// The player's ship (`GetPlayerObjRW`).
    pub player: Option<ObjHandle>,
    /// The client's `rand()`.
    pub rng: &'a mut CrtRand,
}

/// What an update asks of its caller beside the effects it started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExplodeOutcome {
    /// The action goes on (its lifetime is still above 0, or NaN).
    pub running: bool,
    /// The object is finished (the game object's slot 87, `process` other
    /// than none, once the lifetime ran out).
    pub finish_owner: bool,
    /// `process` is shatter: the object breaks into debris (not ported,
    /// D1410).
    pub shatter: bool,
    /// The innards debris is due (not ported, D1410).
    pub innards_debris: bool,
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
                objects: cx.objects,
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
        }
        if self.lifetime_ended_this_tick() {
            out.finish_owner = self.arch.process != 2;
            out.shatter = self.arch.process == 0;
        }
        out.running = !at_most(self.lifetime, 0.0);
        out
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
