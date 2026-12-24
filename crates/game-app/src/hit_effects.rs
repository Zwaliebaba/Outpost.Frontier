//! The client's effects of a munition's hit (`FClientGameobj::Slot1a4`,
//! `client_gameobj.cpp`; work package P5.6): what the object a bullet or a
//! missile struck shows and plays, run by the space frame after the
//! collision pass that found the hit ([`crate::space_frame::process_collisions`]).
//!
//! - **Who shows them** ([`slot_1a4`]): a beam or a counter-measure
//!   nothing; a missile or a mine only for a bullet's hit; a solar of type
//!   bits `& 0xf` nothing; an equipped object's shield is struck through
//!   its shield's effects (`CliShieldEquipFxMunitionHit`), which are not
//!   ported yet; everything else the object's own.
//! - **The surface hit**: the record of the object's `surface_hit_effects`
//!   for the munition's hull damage (`PickRecordByDistance`: the record
//!   before the first whose threshold is above it, the last when none is;
//!   one of its live effects drawn with `rand()`), its visual attached to
//!   the object at the point (`SpawnSurfaceHitEffect`) and its sound from
//!   the object's voices (`Slot1b4`: the voice of the shooter for that
//!   sound, else an idle one, else a new one; the sound's random pitch).
//! - **The splash**: one of the munition's `munition_hit_effect`s drawn
//!   with `rand()` (`PickLiveEffect`), a one-shot attached to the object at
//!   the point, turned along the munition's velocity reflected on the
//!   surface (`SpawnSplashHitEffect`), when its effect type is within the
//!   performance options.
//!
//! The draws come in the C++'s order: the record, the sound's pitch, the
//! live effect.

use std::collections::BTreeMap;

use game_sim::equip::SubObjId;
use game_sim::object::{ObjHandle, ObjectKind, World};
use neuron_client::audio::client::SourceKey;
use neuron_core::math::{Matrix, Transform, Vector};

use crate::cli_arch::CliArchDb;
use crate::effect_arch::{EffectArch, EffectArchDb};
use crate::effect_spawn::{Companion, Placement, SpawnOptions, create_one_shot};
use crate::objects::{ClientObjects, GameobjKey};
use crate::space_effects::{ObjectEffects, SpaceEffects};

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// A munition's hit the collision pass found: the object struck and its
/// sub-object, the munition's archetype, its owner, the contact point,
/// the surface normal toward the munition and the munition's velocity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MunitionHit {
    /// The munition itself.
    pub shot: ObjHandle,
    /// The object struck.
    pub target: ObjHandle,
    /// Its sub-object.
    pub target_sub: SubObjId,
    /// The munition's archetype.
    pub munition: u32,
    /// The shot's owner (`CProjectile::OwnerId`).
    pub owner: u32,
    /// The munition is a bullet (`IsBeamMunition`).
    pub beam: bool,
    /// The contact point.
    pub point: Vector,
    /// The surface normal, toward the munition.
    pub normal: Vector,
    /// The munition's velocity.
    pub velocity: Vector,
}

impl MunitionHit {
    /// The surface hit `SpawnSurfaceHitEffect` takes for it: keyed by the
    /// shot's owner.
    #[must_use]
    pub fn surface(&self) -> SurfaceHit {
        SurfaceHit {
            target: self.target,
            source: self.owner,
            point: self.point,
            normal: self.normal,
        }
    }
}

/// A collision the pass found for the struck side's `Slot1a0`: the object
/// told and its sub-object, the other object, the contact point and the
/// normal on that side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CollisionHit {
    /// The object told.
    pub target: ObjHandle,
    /// Its sub-object.
    pub target_sub: SubObjId,
    /// The object it collided with.
    pub other: ObjHandle,
    /// The contact point.
    pub point: Vector,
    /// The contact normal on this side.
    pub normal: Vector,
}

/// What `SpawnSurfaceHitEffect(source, effect, point, normal)` places: on
/// the struck object, keyed by the source's id for its voice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceHit {
    /// The struck object.
    pub target: ObjHandle,
    /// The source id its voice plays for.
    pub source: u32,
    /// The point.
    pub point: Vector,
    /// The normal.
    pub normal: Vector,
}

/// One of an object's voices (`FGameobjSound`): the source it plays for
/// and the 3D source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameobjVoice {
    /// The source id it plays for.
    pub source_id: u32,
    /// The 3D source.
    pub source: SourceKey,
    /// The sound archetype it plays.
    pub sound: u32,
}

/// The objects' voices (`FClientGameobj`'s sound pool), by client record.
#[derive(Clone, Debug, Default)]
pub struct HitEffects {
    /// Each object's voices, in the order they were made.
    pub voices: BTreeMap<GameobjKey, Vec<GameobjVoice>>,
    /// Each ship's `+0x18c` hit bits (`FClientShipGameobj::Slot1a4`):
    /// bit 0 a hull hit, bit 1 a shield hit, until the HUD camera watching
    /// it takes them (`HudCameraUpdateShake`).
    pub ship_hits: BTreeMap<game_sim::object::ObjHandle, u8>,
    /// Each object's three surface hits (`FClientGameobj::HitEffects`):
    /// a new one takes a slot from the oldest, and the object's end stops
    /// the rest ([`HitEffects::prune_surface`]).
    pub surface: BTreeMap<GameobjKey, [Option<Companion>; SURFACE_SLOTS]>,
    /// The field rocks that kill on contact and met a ship in the pass,
    /// with the contact's point (`Slot1b0`), for the space frame
    /// ([`crate::destruction::Destruction::explode_field_rock`]). No shipped
    /// field has such a rock.
    pub rock_bursts: Vec<(GameobjKey, Vector)>,
}

/// A field's rock with `instant_kill` (`FCliMedAsteroidGameobj`'s
/// `bWatchListed`, which `ApplyEvent` takes from the marker).
#[must_use]
pub fn kills_on_contact(o: &game_sim::object::Object) -> bool {
    matches!(&o.data, game_sim::object::KindData::Asteroid(a) if a.instant_kill)
}

/// `kHitEffectSlotCount`.
const SURFACE_SLOTS: usize = 3;

/// `kHitEffectReplaceCeiling`: a slot is replaced only for a run time
/// left strictly below it.
const SURFACE_REPLACE_CEILING: f32 = 100.0;

impl HitEffects {
    /// The server's reap handed an object over to the client (O64): its
    /// bits follow it from `old` to `new`.
    pub fn follow_hand_over(
        &mut self,
        old: game_sim::object::ObjHandle,
        new: game_sim::object::ObjHandle,
    ) {
        if let Some(bits) = self.ship_hits.remove(&old) {
            self.ship_hits.insert(new, bits);
        }
    }

    /// The bits `ship` holds for the shake, cleared
    /// (`HudCameraUpdateShake`'s reads of bits 0 and 1).
    pub fn take_ship_hits(
        &mut self,
        ship: game_sim::object::ObjHandle,
    ) -> crate::space_camera_third::ShakeHits {
        let bits = self.ship_hits.remove(&ship).unwrap_or(0);
        crate::space_camera_third::ShakeHits {
            hull: bits & 1 != 0,
            shield: bits & 2 != 0,
            ..crate::space_camera_third::ShakeHits::default()
        }
    }
}

/// What a hit reads and changes.
pub struct HitCx<'a> {
    /// The session's world.
    pub world: &'a World,
    /// The client's objects.
    pub objects: &'a ClientObjects,
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a EffectArchDb,
    /// The projectiles' companions.
    pub cli: &'a CliArchDb,
    /// The engine's particle system and the client's sounds.
    pub fx: &'a mut dyn crate::fx_host::FxHost,
    /// The `[EFFECTS]` and `PARTICLES` options.
    pub options: SpawnOptions,
    /// The client's `rand()`.
    pub rng: &'a mut neuron_core::rng::CrtRand,
    /// The player's ship (`GetPlayerObjRW`), whose own hits follow the
    /// two options below.
    pub player: Option<ObjHandle>,
    /// `SURFACE_HIT_EFFECTS` (option 0x38, on by default).
    pub surface_hits: bool,
    /// `SPLASH_HIT_EFFECTS` (option 0x39, off by default).
    pub splash_hits: bool,
    /// The dynamic asteroids' effect lists, which take the splashes on
    /// them.
    pub rock_effects: &'a mut RockEffects,
}

/// Each dynamic asteroid's effect list and the companion of its own effect
/// (`FCliDynamicAsteroidGameobj`'s `EffectList` and `Companion`), by the
/// rock's world object.
pub type RockEffects =
    std::collections::BTreeMap<ObjHandle, (crate::effect_spawn::EffectList, Companion)>;

/// `kGameOptSurfaceHitEffects`, "SURFACE_HIT_EFFECTS".
pub const OPT_SURFACE_HIT_EFFECTS: u32 = 0x38;
/// `kGameOptSplashHitEffects`, "SPLASH_HIT_EFFECTS".
pub const OPT_SPLASH_HIT_EFFECTS: u32 = 0x39;

/// `SubObjectID::IsShieldEquipID`: `[0xfff0, 0xffff)`.
fn is_shield_equip_id(id: SubObjId) -> bool {
    (0xfff0..0xffff).contains(&id)
}

/// `rand() * n >> 15` with the sign fix (`ActivateDistanceRecord`,
/// `PickLiveEffect`): an index below `n`.
fn pick_index(rng: &mut neuron_core::rng::CrtRand, n: usize) -> usize {
    let n = i32::try_from(n).unwrap_or(i32::MAX);
    let raw = rng.rand().wrapping_mul(n);
    let pick = raw.wrapping_add((raw >> 31) & 0x7fff) >> 15;
    usize::try_from(pick).unwrap_or(0)
}

/// The live effects of a list of ids: those the effect archetypes know,
/// in order (`ApplyDistanceRecord`, `FCliMunition`'s load).
fn live<'d>(db: &'d EffectArchDb, ids: &[u32]) -> Vec<&'d EffectArch> {
    ids.iter().filter_map(|&id| db.find(id)).collect()
}

impl HitEffects {
    /// `FClientGameobj::Slot1a4` and its overrides for `hit`.
    pub fn slot_1a4(&mut self, hit: &MunitionHit, cx: &mut HitCx<'_>) {
        let Some(o) = cx.world.get(hit.target) else {
            return;
        };
        match o.kind {
            ObjectKind::Beam | ObjectKind::CounterMeasure => return,
            ObjectKind::Guided | ObjectKind::Mine if !hit.beam => return,
            ObjectKind::Solar if o.simple.type_bits & 0xf != 0 => return,
            _ => {}
        }
        // A dynamic asteroid has no record here (D1729), but its hit is
        // `FClientGameobj::Slot1a4`'s: the picks, then the splash in the
        // rock's own list. No shipped one has surface effects.
        if o.kind == ObjectKind::DynamicAsteroid {
            let hull_damage = munition_hull_damage(cx.world, hit.munition);
            let records = surface_records(cx.world, hit.target);
            let _ = pick_record(&records, hull_damage, cx.db, cx.rng);
            munition_splash(None, hit, cx);
            return;
        }
        let Some((key, _)) = cx.objects.find_by_handle(o.kind, hit.target) else {
            return;
        };
        // `FClientShipGameobj::Slot1a4`, after the equipped object's: a
        // hit on a shield item sets the ship's bit 1, any other bit 0.
        if o.kind == ObjectKind::Ship {
            let bit = if is_shield_equip_id(hit.target_sub) {
                2
            } else {
                1
            };
            *self.ship_hits.entry(hit.target).or_default() |= bit;
        }
        // `FClientEquippedObj::Slot1a4`: a hit on a shield sub-object
        // whose item is a shield goes to its wrapper
        // (`CliShieldEquipFxMunitionHit`); any other takes the hull's path.
        if is_shield_equip_id(hit.target_sub)
            && let Some(dominant) = dominant_generator(o, hit.target_sub)
        {
            self.shield_hit(key, hit, dominant, cx);
            return;
        }
        // `CliObjPickDistanceRecord` over the hull damage.
        let hull_damage = munition_hull_damage(cx.world, hit.munition);
        let records = surface_records(cx.world, hit.target);
        let surface = pick_record(&records, hull_damage, cx.db, cx.rng);
        self.spawn_surface_hit(key, &hit.surface(), surface, cx);
        munition_splash(Some(key), hit, cx);
    }

    /// `FClientGameobj::Slot1a0` and its overrides for `hit` (the struck
    /// side of a collision):
    /// - a projectile (`FClientProjectileGameobj`) and a solar of type bits
    ///   0 to 3 show nothing;
    /// - a field's rock that kills on contact goes off at the contact when
    ///   a ship meets it (`FCliMedAsteroidGameobj::Slot1a0`), and shows no
    ///   surface hit;
    /// - a shield sub-object whose item is a shield takes the shield's
    ///   path (`CliShieldEquipFxCollisionHit`);
    /// - any other the hull's: the surface record for
    ///   `CalcCollisionDamage(|point|, own mass, other's mass)` as the
    ///   reference passes them, keyed by the other's id.
    pub fn slot_1a0(&mut self, hit: &CollisionHit, cx: &mut HitCx<'_>) {
        let Some(o) = cx.world.get(hit.target) else {
            return;
        };
        match o.kind {
            ObjectKind::Beam
            | ObjectKind::Guided
            | ObjectKind::Mine
            | ObjectKind::CounterMeasure => return,
            ObjectKind::Solar if o.simple.type_bits & 0xf != 0 => return,
            _ => {}
        }
        let Some((key, _)) = cx.objects.find_by_handle(o.kind, hit.target) else {
            return;
        };
        let Some(other) = cx.world.get(hit.other) else {
            return;
        };
        if kills_on_contact(o) && other.kind == ObjectKind::Ship {
            self.rock_bursts.push((key, hit.point));
            return;
        }
        let other_id = other.simple.id;
        let surface = SurfaceHit {
            target: hit.target,
            source: other_id,
            point: hit.point,
            normal: hit.normal,
        };
        if is_shield_equip_id(hit.target_sub)
            && let Some(dominant) = dominant_generator(o, hit.target_sub)
        {
            self.shield_collision(key, &surface, hit.other, dominant, cx);
            return;
        }
        // `sqrtf(x*x + y*y + z*z)` of the contact's first vector, as the
        // reference takes it.
        let p = hit.point;
        let speed = r(((e(p.x) * e(p.x) + e(p.y) * e(p.y)) + e(p.z) * e(p.z)).sqrt());
        let other_mass = cx.world.mass(hit.other);
        let own_mass = cx.world.mass(hit.target);
        let factor = cx.world.data().constants.general.collision_damage_factor;
        let damage = calc_collision_damage(factor, speed, own_mass, other_mass);
        let records = surface_records(cx.world, hit.target);
        let effect = pick_record(&records, damage, cx.db, cx.rng);
        self.spawn_surface_hit(key, &surface, effect, cx);
    }

    /// `FCliShieldEquipFx::OnCollisionHit`: nothing without a dominant
    /// generator's companion; else its `shield_hit_effects` record for the
    /// other's mass times `COLLISION_DAMAGE_FACTOR` times the two
    /// velocities' difference, as a surface hit keyed by the other's id.
    fn shield_collision(
        &mut self,
        key: GameobjKey,
        surface: &SurfaceHit,
        other: ObjHandle,
        generator: Option<u32>,
        cx: &mut HitCx<'_>,
    ) {
        let Some(records) = shield_records(cx.cli, generator) else {
            return;
        };
        let own = cx.world.velocity(surface.target);
        let theirs = cx.world.velocity(other);
        let dz = r(e(theirs.z) - e(own.z));
        let dy = r(e(theirs.y) - e(own.y));
        let dx = r(e(theirs.x) - e(own.x));
        let speed = r(((e(dx) * e(dx) + e(dy) * e(dy)) + e(dz) * e(dz)).sqrt());
        let factor = cx.world.data().constants.general.collision_damage_factor;
        let damage = r(e(cx.world.mass(other)) * e(factor) * e(speed));
        let effect = pick_record(&records, damage, cx.db, cx.rng);
        self.spawn_surface_hit(key, surface, effect, cx);
    }

    /// `FCliShieldEquipFx::OnMunitionHit`: nothing without a dominant
    /// generator's companion; else its `shield_hit_effects` record for the
    /// munition's `hull_damage * HULL_DAMAGE_FACTOR + energy_damage`
    /// (`PickShieldHitEffect`, one `rand()` for a record with live effects)
    /// as a surface hit, then the munition's live splash pick, as the
    /// hull's path makes them.
    fn shield_hit(
        &mut self,
        key: GameobjKey,
        hit: &MunitionHit,
        generator: Option<u32>,
        cx: &mut HitCx<'_>,
    ) {
        let Some(records) = shield_records(cx.cli, generator) else {
            return;
        };
        let (hull, energy) = munition_damages(cx.world, hit.munition);
        let factor = cx.world.data().constants.shield.hull_damage_factor;
        let damage = r(e(hull) * e(factor) + e(energy));
        let surface = pick_record(&records, damage, cx.db, cx.rng);
        self.spawn_surface_hit(key, &hit.surface(), surface, cx);
        munition_splash(Some(key), hit, cx);
    }

    /// `SpawnSurfaceHitEffect(owner, effect, point, normal)`: the visual
    /// attached to the object at the point, turned along the normal, then
    /// the sound from the object's voices (`Slot1b4`).
    fn spawn_surface_hit(
        &mut self,
        key: GameobjKey,
        hit: &SurfaceHit,
        effect: Option<EffectArch>,
        cx: &mut HitCx<'_>,
    ) {
        // The player's ship shows none of this while SURFACE_HIT_EFFECTS
        // is off.
        if cx.player == Some(hit.target) && !cx.surface_hits {
            return;
        }
        let Some(arch) = effect else {
            return;
        };
        if arch.vis_effect.is_some()
            && let Some(o) = cx.world.get(hit.target)
        {
            let visual = EffectArch {
                snd_effect: None,
                ..arch.clone()
            };
            let normal = neuron_core::math::inverse_rotate(&object_frame(o), hit.normal);
            if let Some(effect) = attach_at(Some(key), hit, &visual, normal, true, false, cx) {
                self.keep_surface(key, effect, cx);
            }
        }
        if let Some(sound) = arch.snd_effect {
            self.slot_1b4(key, hit.source, sound, hit.point, cx);
        }
    }

    /// `FClientGameobj::Slot1b4(source, sound, point)`: nothing for a
    /// sound without a level-of-detail link; otherwise the object's voice
    /// for the source and that sound, else its first idle voice (taken over
    /// for the source), else a new one posed on its instance; the voice
    /// goes to the point, takes the sound's random pitch and plays (a
    /// playing voice is rewound).
    fn slot_1b4(
        &mut self,
        key: GameobjKey,
        source_id: u32,
        sound: u32,
        point: Vector,
        cx: &mut HitCx<'_>,
    ) {
        let Some(linked) = cx.fx.linked_id(sound) else {
            return;
        };
        let voices = self.voices.entry(key).or_default();
        let mut voice = voices
            .iter()
            .find(|v| v.source_id == source_id && cx.fx.linked_id(v.sound) == Some(linked))
            .map(|v| v.source);
        if voice.is_none()
            && let Some(v) = voices.iter_mut().find(|v| !cx.fx.is_active(v.source))
        {
            v.source_id = source_id;
            v.sound = sound;
            voice = Some(v.source);
        }
        if voice.is_none() {
            let Some(source) = cx.fx.create_source_3d() else {
                return;
            };
            let attach = cx
                .objects
                .get(key)
                .and_then(|o| o.handle)
                .and_then(|h| cx.world.get(h))
                .and_then(|o| o.engine.instance);
            cx.fx
                .set_pose(source, attach, &Transform::IDENTITY.to_words());
            voices.push(GameobjVoice {
                source_id,
                source,
                sound,
            });
            voice = Some(source);
        }
        let Some(voice) = voice else {
            return;
        };
        cx.fx.set_world_position(voice, point.to_words());
        let pitch = cx.fx.random_pitch(sound);
        cx.fx.set_pitch(voice, pitch);
        if cx.fx.is_active(voice) {
            cx.fx.set_start_offset(voice, 0);
        } else {
            let _ = cx.fx.start(voice, sound, 0);
        }
    }

    /// `SpawnSurfaceHitEffect`'s slot for the started `effect`: the first
    /// empty or dying one, else the one whose run time left is lowest
    /// below [`SURFACE_REPLACE_CEILING`], else the first; its old effect is
    /// wiped, stopped and released, so an object never shows more than
    /// [`SURFACE_SLOTS`] of them.
    fn keep_surface(&mut self, key: GameobjKey, effect: Companion, cx: &mut HitCx<'_>) {
        let slots = self.surface.entry(key).or_default();
        let particle = |slot: &Option<Companion>| {
            slot.as_ref()
                .and_then(|c| c.particle)
                .and_then(|id| cx.effects.particles.get(id))
        };
        let mut chosen = 0;
        let mut best = SURFACE_REPLACE_CEILING;
        for (i, slot) in slots.iter().enumerate() {
            let Some(p) = particle(slot) else {
                chosen = i;
                break;
            };
            if p.base.dead() {
                chosen = i;
                break;
            }
            if p.run_time < best {
                best = p.run_time;
                chosen = i;
            }
        }
        if let Some(mut old) = slots[chosen].take() {
            let host = ObjectEffects {
                objects: cx.objects,
                view: cx.world,
                lod: None,
                fields: None,
            };
            // `ParticleEffectCleanupParticleFx` first: what it shows is gone
            // at once and does not run out (PT134).
            let old_particle = old.particle.and_then(|id| cx.effects.particles.get_mut(id));
            if let Some(p) = old_particle {
                p.cleanup_particle_fx(cx.fx);
            }
            old.arm_stop(cx.effects, &host, cx.fx);
            old.clear(cx.effects, cx.fx);
        }
        slots[chosen] = Some(effect);
    }

    /// `~FClientGameobj`'s three hit effects: those of an object no longer
    /// in the client's records are stopped and released. One whose object
    /// the world removed first is put in the world where the last walk saw
    /// it before its stop's freeze (D1416).
    pub fn prune_surface(
        &mut self,
        objects: &ClientObjects,
        view: &dyn crate::objects::ObjectView,
        effects: &mut SpaceEffects,
        fx: &mut dyn crate::fx_host::FxHost,
    ) {
        let gone: Vec<GameobjKey> = self
            .surface
            .keys()
            .copied()
            .filter(|k| objects.get(*k).is_none())
            .collect();
        let host = ObjectEffects {
            objects,
            view,
            lod: None,
            fields: None,
        };
        for key in gone {
            let Some(slots) = self.surface.remove(&key) else {
                continue;
            };
            for mut effect in slots.into_iter().flatten() {
                if let Some(p) = effect.particle.and_then(|id| effects.particles.get_mut(id))
                    && !p.base.watching(&host)
                {
                    p.base.detach_at_last_world();
                }
                effect.arm_stop(effects, &host, fx);
                effect.clear(effects, fx);
            }
        }
    }

    /// `~FClientGameobj`'s voices: those of an object no longer in the
    /// client's records are stopped, where they are heard, and released.
    pub fn prune(&mut self, objects: &ClientObjects, fx: &mut dyn crate::fx_host::FxHost) {
        self.voices.retain(|key, voices| {
            if objects.get(*key).is_some() {
                return true;
            }
            for v in voices.drain(..) {
                fx.stop(v.source);
                let _ = fx.release(v.source);
            }
            false
        });
    }
}

/// `SpawnSplashHitEffect(effect, point, normal, velocity)`: the munition's
/// velocity reflected on the surface (`2 (N.I) N - I` of the incoming
/// `I = -v`), when the effect's type is within the performance options.
fn spawn_splash_hit(
    key: Option<GameobjKey>,
    hit: &MunitionHit,
    effect: Option<&EffectArch>,
    cx: &mut HitCx<'_>,
) {
    // The player's ship shows none of this while SPLASH_HIT_EFFECTS is
    // off (its default).
    if cx.player == Some(hit.target) && !cx.splash_hits {
        return;
    }
    let Some(arch) = effect else {
        return;
    };
    let within = cx.effects.types.get(arch.effect_type).is_some_and(|t| {
        let perf = cx.effects.walk.generic_effect_perf;
        perf <= t.priority
    });
    if !within {
        return;
    }
    // The object-space normal against the negated WORLD velocity, as the
    // reference does (its object-space velocity is never read).
    let Some(o) = cx.world.get(hit.target) else {
        return;
    };
    let frame = object_frame(o);
    let n = neuron_core::math::inverse_rotate(&frame, hit.normal);
    let incoming = Vector::new(-hit.velocity.x, -hit.velocity.y, -hit.velocity.z);
    let scale = r((e(n.z) * e(incoming.z) + e(n.y) * e(incoming.y) + e(n.x) * e(incoming.x)) * 2.0);
    let direction = Vector::new(
        r(e(n.x) * e(scale) - e(incoming.x)),
        r(e(n.y) * e(scale) - e(incoming.y)),
        r(e(n.z) * e(scale) - e(incoming.z)),
    );
    let _ = attach_at(key, &hit.surface(), arch, direction, false, true, cx);
}

/// The struck object's transform (`CObject::get_transform`).
fn object_frame(o: &game_sim::object::Object) -> Transform {
    Transform::new(o.engine.orientation, o.engine.position)
}

/// A one-shot of `arch` attached to the struck object at the hit point
/// in its frame, turned by `BuildHitEffectTransform` along the
/// object-space `direction`; with `keep`, the started effect is returned
/// with its references for the object's slots; with `in_list`, it goes
/// into the object's effect list (the splash) as well. Without a key the
/// object is a dynamic asteroid, which its effects watch by its instance
/// ([`crate::space_effects::rock_watch`]).
fn attach_at(
    key: Option<GameobjKey>,
    hit: &SurfaceHit,
    arch: &EffectArch,
    direction: Vector,
    keep: bool,
    in_list: bool,
    cx: &mut HitCx<'_>,
) -> Option<Companion> {
    let o = cx.world.get(hit.target)?;
    let frame = object_frame(o);
    let local_point = neuron_core::math::inverse_transform(&frame, hit.point);
    let local = build_hit_effect_transform(o.engine.orientation, direction, local_point);
    let engine_index = o
        .engine
        .instance
        .map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1));
    let host = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    let placement = Placement::Attached {
        owner: key.map_or_else(
            || crate::space_effects::rock_watch(engine_index),
            |key| Some(key.watch()),
        ),
        engine_index,
        local,
    };
    let (db, options, fx) = (cx.db, cx.options, &mut *cx.fx);
    // The surface hit's effect is attached on its own and kept in the
    // object's hit slots (`SpawnSurfaceHitEffect`'s `ParticleEffectAttach`).
    if !in_list {
        return create_one_shot(
            cx.effects, db, arch, placement, None, options, keep, &host, fx,
        )
        .flatten();
    }
    // The splash: `CliCreateEffectOneShot(arch, this, ...)`, into the
    // struck object's effect list, which its draw sweeps
    // (`GameobjSweepEffectList`).
    let Some(key) = key else {
        let (list, _) = cx.rock_effects.entry(hit.target).or_default();
        return create_one_shot(
            cx.effects,
            db,
            arch,
            placement,
            Some(list),
            options,
            keep,
            &host,
            fx,
        )
        .flatten();
    };
    cx.effects
        .with_object_list(key.watch(), |effects, list| {
            create_one_shot(
                effects,
                db,
                arch,
                placement,
                Some(list),
                options,
                keep,
                &host,
                fx,
            )
        })
        .flatten()
}

/// `BuildHitEffectTransform`: `GetDirectionMatrix` on the object's world
/// orientation with a zero translation, aimed at the object-space
/// `direction`; its columns taken as 0, −2, 1; the object-space point as
/// the translation.
fn build_hit_effect_transform(
    orientation: Matrix,
    direction: Vector,
    local_point: Vector,
) -> Transform {
    let basis = Transform::new(orientation, Vector::default());
    let f = neuron_core::math::direction_matrix(&basis, direction).m;
    let rows = [0, 1, 2].map(|i| [f[i][0], -f[i][2], f[i][1]]);
    Transform::new(Matrix::from_rows(rows), local_point)
}

/// The munition archetype's `hull_damage`, 0 for an unknown one.
fn munition_hull_damage(world: &World, munition: u32) -> f32 {
    match world
        .data()
        .archetypes
        .equipment
        .get(&munition)
        .map(|e| &e.kind)
    {
        Some(game_sim::data::archetype::equipment::EquipmentKind::Munition(m)) => m.hull_damage,
        _ => 0.0,
    }
}

/// `EquippedObjFindEquipFx` and the shield test of `FClientEquippedObj`'s
/// slots: for a shield item at `sub`, its dominant generator (`None` for
/// none); `None` for no shield item there, which takes the hull's path.
/// A destroyed item has none either: `FClientEquip::notify`'s
/// `EquipDestroying` cleared its wrapper's equipment, so the lookup finds
/// no wrapper (as after `FClientEquippedObj::Slot1b0`, the explosion).
fn dominant_generator(o: &game_sim::object::Object, sub: SubObjId) -> Option<Option<u32>> {
    o.equipped
        .as_deref()
        .and_then(|eq| eq.equipment.by_id(sub))
        .filter(|e| e.type_bits == game_sim::equip::types::SHIELD && !e.destroyed)
        .map(|e| match &e.kind {
            game_sim::equip::EquipKind::Shield(s) => s.dominant.map(|(id, _)| id),
            _ => None,
        })
}

/// `CliShieldGenCompanion`'s `shield_hit_effects`: `None` without a
/// generator or its companion.
fn shield_records(
    cli: &crate::cli_arch::CliArchDb,
    generator: Option<u32>,
) -> Option<Vec<(f32, Vec<u32>)>> {
    match cli.equipment(generator?) {
        Some(crate::cli_arch::EqCompanion::ShieldGenerator { hit_effects, .. }) => {
            Some(hit_effects.clone())
        }
        _ => None,
    }
}

/// `Collision::CalcCollisionDamage(damage_factor, max_speed,
/// actual_speed)`: `COLLISION_DAMAGE_FACTOR * damage_factor`, scaled by
/// `actual / max` when `max` is above `actual`.
fn calc_collision_damage(
    factor: f32,
    damage_factor: f32,
    max_speed: f32,
    actual_speed: f32,
) -> f32 {
    let scaled = e(factor) * e(damage_factor);
    if max_speed > actual_speed {
        r(scaled * (e(actual_speed) / e(max_speed)))
    } else {
        r(scaled * 1.0)
    }
}

/// `CliMunitionPickLiveEffect` on the munition's companion (one `rand()`
/// for a companion with live hit effects), then `SpawnSplashHitEffect`.
fn munition_splash(key: Option<GameobjKey>, hit: &MunitionHit, cx: &mut HitCx<'_>) {
    let splash = munition_splash_pick(hit, cx);
    spawn_splash_hit(key, hit, splash.as_ref(), cx);
}

/// `CliMunitionPickLiveEffect`: one of the munition's live hit effects,
/// one `rand()` when it has any.
fn munition_splash_pick(hit: &MunitionHit, cx: &mut HitCx<'_>) -> Option<EffectArch> {
    let ids = cx
        .cli
        .projectile(hit.munition)
        .and_then(|c| c.hit_effects.clone())
        .unwrap_or_default();
    let lives = live(cx.db, &ids);
    (!lives.is_empty()).then(|| lives[pick_index(cx.rng, lives.len())].clone())
}

/// A munition archetype's `hull_damage` and `energy_damage`, 0 for none.
fn munition_damages(world: &World, munition: u32) -> (f32, f32) {
    match world
        .data()
        .archetypes
        .equipment
        .get(&munition)
        .map(|e| &e.kind)
    {
        Some(game_sim::data::archetype::equipment::EquipmentKind::Munition(m)) => {
            (m.hull_damage, m.energy_damage)
        }
        _ => (0.0, 0.0),
    }
}

/// The struck object's archetype's `surface_hit_effects` records
/// (`CompanionOfObjectArchetype`: the companion of whatever archetype the
/// object holds). A plain object, such as a part a shatter cut off (opened
/// on its owner's archetype), takes them from the table that archetype is
/// in: the C++ reads the archetype, not the object's class.
#[must_use]
pub fn surface_records(world: &World, h: ObjHandle) -> Vec<(f32, Vec<u32>)> {
    let Some(o) = world.get(h) else {
        return Vec::new();
    };
    let a = &world.data().archetypes;
    let id = &o.archetype;
    let ship = || a.ships.get(id).map(|s| &s.eq_obj.root);
    let solar = || a.solars.get(id).map(|s| &s.eq_obj.root);
    let asteroid = || a.asteroids.get(id).map(|s| &s.root);
    let dynamic = || a.dynamic_asteroids.get(id);
    let equipment = || a.equipment.get(id).map(|e| &e.root);
    let root = match o.kind {
        ObjectKind::Ship => ship(),
        ObjectKind::Solar => solar(),
        ObjectKind::Asteroid => asteroid(),
        ObjectKind::DynamicAsteroid => dynamic(),
        ObjectKind::Object => ship()
            .or_else(solar)
            .or_else(asteroid)
            .or_else(dynamic)
            .or_else(equipment),
        _ => equipment(),
    };
    root.map(|r| r.surface_hit_effects.clone())
        .unwrap_or_default()
}

/// `PickRecordByDistance(records, distance)`: the record before the first
/// whose threshold is above `distance` (none when that is the first), the
/// last when none is; then one of its live effects drawn with `rand()`
/// (`ActivateDistanceRecord`), none for a record without one.
fn pick_record(
    records: &[(f32, Vec<u32>)],
    distance: f32,
    db: &EffectArchDb,
    rng: &mut neuron_core::rng::CrtRand,
) -> Option<EffectArch> {
    let index = match records
        .iter()
        .position(|(threshold, _)| distance < *threshold)
    {
        Some(0) => return None,
        Some(i) => i - 1,
        None => records.len().checked_sub(1)?,
    };
    let lives = live(db, &records[index].1);
    if lives.is_empty() {
        return None;
    }
    Some(lives[pick_index(rng, lives.len())].clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PT202: a hit still heard on an object that goes is cut off, as
    /// `~FClientGameobj` stops its sounds before it releases them.
    #[test]
    fn a_gone_objects_hit_sounds_are_cut_off() {
        use crate::audio::SoundSources;
        let mut objects = ClientObjects::default();
        let mut add = |id| {
            objects.register(
                crate::objects::ClientObject {
                    id,
                    kind: crate::objects::ClientObjectKind::Ship,
                    archetype: 0,
                    handle: None,
                    remote_physics: false,
                },
                &(),
            )
        };
        let (stays, goes) = (add(1), add(2));
        let mut fx = crate::fx_host::Hosts {
            particles: neuron_client::render::effects::host::NoParticles,
            sounds: crate::fx_host::RecordingSounds {
                known: vec![7],
                ..Default::default()
            },
        };
        let mut hits = HitEffects::default();
        let mut sources = Vec::new();
        for key in [stays, goes] {
            let source = fx.create_source_3d().expect("a source");
            assert!(fx.start(source, 7, 0));
            hits.voices.insert(
                key,
                vec![GameobjVoice {
                    source_id: 9,
                    source,
                    sound: 7,
                }],
            );
            sources.push(source);
        }
        objects.unregister(goes);
        hits.prune(&objects, &mut fx);
        assert!(fx.is_active(sources[0]), "the other's plays on");
        assert!(!fx.is_active(sources[1]));
        assert_eq!(fx.sounds.calls.last().map(String::as_str), Some("stop 1"));
        assert_eq!(fx.sounds.sources[1].0, 0, "released");
        assert_eq!(hits.voices.len(), 1);
    }

    #[test]
    fn the_record_pick_follows_the_thresholds() {
        let records = [(0.0, vec![1]), (150.0, vec![2]), (300.0, vec![3])];
        let at = |d: f32| records.iter().position(|(t, _)| d < *t);
        assert_eq!(at(-1.0), Some(0), "below the first: none");
        assert_eq!(at(100.0), Some(1), "the first record");
        assert_eq!(at(1000.0), None, "beyond all: the last");
    }

    #[test]
    fn the_index_pick_stays_below_the_count() {
        let mut rng = neuron_core::rng::CrtRand::default();
        for _ in 0..100 {
            assert!(pick_index(&mut rng, 3) < 3);
        }
        assert!(is_shield_equip_id(0xfff0) && !is_shield_equip_id(0xffff));
    }
}
