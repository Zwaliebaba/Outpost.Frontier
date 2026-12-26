//! The client's weapons (`cli_projectile_fx.cpp`, the launcher part; work
//! package P5.6): a ship's fire request (`CliShipFireWeapons`), the
//! launchers' fire slots (`FCliLauncherFx` and `FCliGunFx`: `TryFire`,
//! `FireBarrelAim`, `FireDirect`), the muzzle flash, and the bolts an
//! unguided gun launches (`CliLauncherFireProjectiles`).
//!
//! A bolt is game-sim's bullet (decision O61): the client makes it with
//! [`World::create_bullet`] in the session's world (the shared one in
//! single player, record 0002 point 5), registers it as a client object
//! with its handle, and activates its beam (`CliBeamActivateEffects`) and
//! its `const_effect` (`FClientProjectileGameobj` slot 92). The world's beam
//! pass and collisions move and end it; [`WeaponsFx::sweep`] lets go of the
//! client object and its effects once the world has.
//!
//! The sounds: the dry-fire sound of the player's own launcher from the
//! cockpit, one fire sound per one-shot sound for the launchers that
//! fired together (`FCliLauncherFx::PlayFireSound`), and the player's
//! ship's answer to a shot refused in cruise, in a trade lane or cloaked
//! ([`FireFailed`]).
//!
//! Left out: the muzzle's fire animation, which moves nothing in the
//! reference (D1409).

use std::collections::BTreeMap;

use game_sim::equip::launcher::{Barrel, FireResult};
use game_sim::equip::{EquipKind, SubObjId};
use game_sim::object::world::ProjectileSpawn;
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::common::FireWeapon;
use neuron_client::audio::client::SourceKey;
use neuron_client::render::effects::set::{EffectHost, EffectId};
use neuron_core::math::{Matrix, Transform, Vector};

use crate::cli_arch::CliArchDb;
use crate::effect_arch::EffectArchDb;
use crate::effect_spawn::{
    BeamActivated, BeamActivation, Companion, EffectList, Placement, SpawnOptions, activate_beam,
    create_one_shot, play_muzzle_flash,
};
use crate::objects::{ClientObject, ClientObjectKind, ClientObjects, GameobjKey};
use crate::space_effects::{ObjectEffects, SpaceEffects};

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// One bolt as `CliLauncherFireProjectiles` made it, the oracle's `bolt`
/// record (`OracleOnBoltFired`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoltRecord {
    /// The barrel.
    pub barrel: u32,
    /// The shooter's id (`CreateParms::OwnerId`).
    pub owner: u32,
    /// The bolt looks along its barrel (the player's own launcher).
    pub look: bool,
    /// The launch record's position.
    pub position: Vector,
    /// Its orientation.
    pub orientation: Matrix,
    /// Its velocity.
    pub velocity: Vector,
    /// The beam's progress denominator, -1 without a beam.
    pub denom: f32,
}

/// One launcher's client state (`FCliLauncherFx`): the muzzle flash it
/// keeps (+0x28) and its sounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LauncherFx {
    /// `MuzzleEffect`.
    pub muzzle: Option<EffectId>,
    /// +0x14 the launcher companion's `dry_fire_sound`, when the sounds
    /// know it (acquired).
    pub dry_fire_sound: Option<u32>,
    /// +0x18 the munition companion's `one_shot_sound`, when the sounds
    /// know it (acquired).
    pub one_shot_sound: Option<u32>,
    /// The fire voice (a 3D source), made on the first fire sound.
    pub fire_voice: Option<SourceKey>,
    /// +0x40 a gun's turret voice, looping on the gun's root.
    pub turret_voice: Option<SourceKey>,
    /// The gun companion's `turret_sound` (+0x84) the voice plays.
    pub turret_sound: Option<u32>,
    /// `EquipDestroying` has come.
    pub destroyed: bool,
}

/// One client bolt (`FClientBeamGameobj` over the world's bullet).
#[derive(Clone, Debug, PartialEq)]
pub struct ClientBolt {
    /// Its client object.
    pub key: GameobjKey,
    /// The world's bullet.
    pub handle: ObjHandle,
    /// The beam (`BeamAlloc`, +0xd0) and its companion (+0xc0).
    pub beam: BeamActivated,
    /// The `const_effect` one-shot's companion (+0xb0).
    pub one_shot: Option<Companion>,
    /// +0xac the `const_effect`'s pending delay, below 0 for none.
    pub const_effect_delay: f32,
    /// The effect list (+0x28).
    pub effects: EffectList,
    /// Its engine instance, world pose and velocity at the last sweep that
    /// saw it alive: where its effects freeze when the world let go of it
    /// before the sweep (the C++ kills them while the object still is).
    pub last: Option<(i32, Transform, Vector)>,
}

/// The data the client's weapons read, loaded once (the effect archetypes
/// of `[Data] effects`, the companions of `[Data] equipment` and the debris
/// archetypes of `[Data] debris`).
#[derive(Clone, Debug, Default)]
pub struct WeaponData {
    /// The effect archetypes.
    pub effects: std::rc::Rc<EffectArchDb>,
    /// The launchers' and projectiles' companions.
    pub cli: std::rc::Rc<CliArchDb>,
    /// The debris archetypes (`[Data] debris`) the explosions draw from.
    pub debris: std::rc::Rc<crate::debris_arch::DebrisArchDb>,
    /// The client's fuses (`ClientFuseDB`, the `[Data] fuses` files).
    pub fuses: std::rc::Rc<crate::client_fuse::ClientFuseDb>,
    /// The light archetypes' companions (`[Light]` in `[Data] equipment`).
    pub lights: std::rc::Rc<crate::equip_light::LightArchDb>,
    /// The light animations (`fx\lightanim.ini`, `LightAnimationLoad`).
    pub light_anims: std::rc::Rc<crate::game_light::LightAnimDb>,
    /// The solar, asteroid, ship and equipment archetypes' level of detail
    /// companions.
    pub lods: std::rc::Rc<crate::arch_lod::ArchLodDb>,
}

/// What a fire reads and changes.
pub struct FireCx<'a> {
    /// The session's world.
    pub world: &'a mut World,
    /// The client's objects.
    pub objects: &'a mut ClientObjects,
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a EffectArchDb,
    /// The launchers' and projectiles' client companions.
    pub cli: &'a CliArchDb,
    /// The engine's particle system.
    pub fx: &'a mut dyn crate::fx_host::FxHost,
    /// The `[EFFECTS]` and `PARTICLES` options.
    pub options: SpawnOptions,
    /// The player's ship (`GetPlayerObjRW`).
    pub player: Option<ObjHandle>,
    /// `GetPlayerConnectionId`.
    pub player_id: u32,
    /// `IsFirstPersonCameraCurrent`: the cockpit camera is the active one.
    pub first_person: bool,
    /// `SinglePlayer()`.
    pub single_player: bool,
    /// The player's equipment list (`G_PlayerEquipDescList`), which the
    /// player's shots take their rounds out of.
    pub player_state: Option<&'a mut crate::receiver::PlayerState>,
}

/// The client's launchers and bolts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeaponsFx {
    /// The launchers' state, by host and equipment id. The reference makes
    /// one when the equipment connects; here on its first use, which holds
    /// the same state (no muzzle flash).
    pub launchers: BTreeMap<(ObjHandle, SubObjId), LauncherFx>,
    /// The disabled launchers' sparks ([`WeaponsFx::update_sparks`]).
    pub sparks: BTreeMap<(ObjHandle, SubObjId), Companion>,
    /// The live bolts, in firing order.
    pub bolts: Vec<ClientBolt>,
    /// The bolts made, when the oracle keeps them.
    pub records: Option<Vec<BoltRecord>>,
    /// The player's ship's refused shots.
    pub fire_failed: FireFailed,
}

/// `FClientShipGameobj`'s answer to a refused shot (slot 0x1d0,
/// `client_gameobj.cpp:3603`), a part of the player's ship's client object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FireFailed {
    /// The ship it belongs to.
    ship: Option<ObjHandle>,
    /// +0x148 the sound's archetype, taken with the first answer.
    acquired: Option<u32>,
    /// +0x14c the sound's source, kept from its first play on.
    source: Option<SourceKey>,
    /// +0x150 the time until the next answer.
    delay: f32,
}

impl FireFailed {
    /// Slot 0x1d0: silent until the delay has run down; then
    /// `FIRE_FAILED_SOUND` plays for the first time (`PlayClientSoundArch`:
    /// a flat source with a random pitch, kept when it started), starts
    /// over while it is heard, or starts again as it is; and the delay is
    /// `FIRE_FAILED_DELAY`.
    fn answer(&mut self, cx: &mut FireCx<'_>, ship: ObjHandle) {
        self.follow(Some(ship), cx.fx);
        if self.delay > 0.0 || self.delay.is_nan() {
            return;
        }
        let general = &cx.world.data().constants.general;
        let sound = general.fire_failed_sound.0;
        self.delay = general.fire_failed_delay;
        if let Some(source) = self.source {
            if cx.fx.is_active(source) {
                cx.fx.set_start_offset(source, 0);
            } else {
                let _ = cx.fx.start(source, sound, 0);
            }
            return;
        }
        if self.acquired.is_none() && cx.fx.preload(sound) {
            self.acquired = Some(sound);
        }
        if self.acquired.is_none() {
            return;
        }
        let Some(source) = cx.fx.create_source_2d() else {
            return;
        };
        let pitch = cx.fx.random_pitch(sound);
        cx.fx.set_pitch(source, pitch);
        if cx.fx.start(source, sound, 0) {
            self.source = Some(source);
        } else {
            let _ = cx.fx.release(source);
        }
    }

    /// The ship's update: the delay runs down by `dt` while above 0.
    fn update(&mut self, dt: f32) {
        if self.delay > 0.0 {
            self.delay = (f64::from(self.delay) - f64::from(dt)) as f32;
        }
    }

    /// Another ship, or none, is the player's: the old one's object lets go
    /// of its sound (`~FClientShipGameobj`), a new one starts afresh.
    fn follow(&mut self, ship: Option<ObjHandle>, fx: &mut dyn crate::fx_host::FxHost) {
        if self.ship == ship {
            return;
        }
        if let Some(sound) = self.acquired {
            fx.release_arch(sound);
        }
        if let Some(source) = self.source {
            fx.stop(source);
            let _ = fx.release(source);
        }
        *self = Self {
            ship,
            ..Self::default()
        };
    }
}

/// `StarSysNoteTargetChange(ship)` (`star_sys.cpp:1226`), after a shot: the
/// battle music is called for when the shooter is the player's ship and its
/// target is hostile to it.
fn note_target_change(cx: &mut FireCx<'_>, h: ObjHandle) {
    if cx.player != Some(h) {
        return;
    }
    let target = cx.world.get(h).and_then(|o| o.as_ship()?.target);
    if let Some(target) = target
        && crate::hud::contact_list::source::attitude_class(cx.world, target, Some(h)) == -1
        && let Some(player) = cx.player_state.as_deref_mut()
    {
        player.battle_noted = true;
    }
}

/// The parts of a launcher a fire reads.
struct LauncherInfo {
    /// The equipment archetype (the companion's key).
    arch: u32,
    /// A gun (`CEGun`).
    gun: bool,
    /// The projectile: its archetype, `force_gun_ori` and `seeker`.
    projectile: Option<(u32, bool, u32)>,
    /// Barrel 0 (`GetBarrelInfo(0)`).
    barrel0: Option<Barrel>,
    /// `IsActive`.
    active: bool,
    /// `IsDestroyed`.
    destroyed: bool,
}

fn launcher_info(world: &World, h: ObjHandle, id: SubObjId) -> Option<LauncherInfo> {
    let equip = world.get(h)?.equipped.as_deref()?.equipment.by_id(id)?;
    let (launcher, gun) = match &equip.kind {
        EquipKind::Gun(g) => (&g.launcher, true),
        EquipKind::MineDropper(l) | EquipKind::CmDropper(l) => (l, false),
        _ => return None,
    };
    Some(LauncherInfo {
        arch: equip.arch_id,
        gun,
        projectile: launcher
            .projectile
            .map(|p| (p.nickname, p.force_gun_ori, p.seeker)),
        barrel0: launcher.barrels.first().copied(),
        active: equip.active,
        destroyed: equip.is_destroyed(),
    })
}

/// The ship's voice line for a launcher that is lost.
fn destroyed_line(world: &World, h: ObjHandle, id: SubObjId) -> Option<&'static [u8]> {
    let equip = world.get(h)?.equipped.as_deref()?.equipment.by_id(id)?;
    let gun = match &equip.kind {
        EquipKind::MineDropper(_) => return Some(b"mine_dropper_destroyed"),
        EquipKind::CmDropper(_) => return Some(b"countermeasure_dropper_destroyed"),
        EquipKind::Gun(g) => g,
        _ => return None,
    };
    let arch = world.data().archetypes.equipment.get(&equip.arch_id);
    let turret = arch.is_some_and(|a| {
        use game_sim::data::archetype::equipment::EquipmentKind;
        matches!(&a.kind, EquipmentKind::Gun(g) if g.auto_turret)
    });
    Some(if turret {
        b"turret_destroyed"
    } else if gun.launcher.projectile.is_some_and(|p| p.seeker != 0) {
        b"launcher_destroyed"
    } else {
        b"gun_destroyed"
    })
}

/// The launcher's client state, made on its first use with its sounds
/// (`CliLauncherFxBaseFill`): the launcher companion's `dry_fire_sound`,
/// then the munition companion's `one_shot_sound`, each looked up and
/// acquired when named.
fn launcher_state<'s>(
    launchers: &'s mut BTreeMap<(ObjHandle, SubObjId), LauncherFx>,
    cx: &mut FireCx<'_>,
    h: ObjHandle,
    id: SubObjId,
) -> &'s mut LauncherFx {
    make_launcher_state(launchers, cx.world, cx.cli, cx.fx, h, id)
}

/// [`launcher_state`] over the pieces it reads. A gun's state also makes
/// its turret voice (`CliGunEquipFxConstruct`): with a `turret_sound`
/// named, the archetype preloaded (its answer not read), then a looping 3D
/// source posed on the gun's root with an identity frame.
fn make_launcher_state<'s>(
    launchers: &'s mut BTreeMap<(ObjHandle, SubObjId), LauncherFx>,
    world: &World,
    cli: &CliArchDb,
    fx: &mut dyn crate::fx_host::FxHost,
    h: ObjHandle,
    id: SubObjId,
) -> &'s mut LauncherFx {
    launchers.entry((h, id)).or_insert_with(|| {
        let info = launcher_info(world, h, id);
        let acquire = |fx: &mut dyn crate::fx_host::FxHost, sound: u32| {
            (sound != 0 && fx.preload(sound)).then_some(sound)
        };
        let companion = info.as_ref().and_then(|i| cx_launcher(cli, i.arch));
        let dry = companion.map_or(0, |c| c.dry_fire_sound);
        let dry_fire_sound = acquire(fx, dry);
        let one_shot = info
            .as_ref()
            .and_then(|i| i.projectile)
            .and_then(|(nickname, _, _)| cli.projectile(nickname))
            .map_or(0, |c| c.one_shot_sound);
        let one_shot_sound = acquire(fx, one_shot);
        let mut state = LauncherFx {
            dry_fire_sound,
            one_shot_sound,
            destroyed: info.as_ref().is_some_and(|i| i.destroyed),
            ..LauncherFx::default()
        };
        let turret = companion.and_then(|c| c.turret_sound).unwrap_or(0);
        if info.as_ref().is_some_and(|i| i.gun) && turret != 0 {
            fx.preload(turret);
            if let Some(voice) = fx.create_source_3d() {
                fx.set_looping(voice, true);
                let root = world
                    .get(h)
                    .and_then(|o| o.equipped.as_deref())
                    .and_then(|eq| eq.equipment.by_id(id))
                    .and_then(|e| e.attached.as_ref())
                    .and_then(|a| a.attachment.as_ref())
                    .and_then(game_sim::equip::Attachment::root_instance);
                fx.set_pose(voice, root, &Transform::IDENTITY.to_words());
                state.turret_voice = Some(voice);
                state.turret_sound = Some(turret);
            }
        }
        state
    })
}

/// `~FCliLauncherFx` of a launcher's state (and the turret voice, which
/// the reference leaves, D1414).
fn end_launcher_state(
    state: LauncherFx,
    effects: &mut SpaceEffects,
    fx: &mut dyn crate::fx_host::FxHost,
) {
    if let Some(voice) = state.fire_voice {
        fx.stop(voice);
        fx.release(voice);
    }
    if let Some(muzzle) = state.muzzle {
        if let Some(p) = effects.particles.get_mut(muzzle) {
            p.base.attach(None, -1, Transform::IDENTITY);
        }
        let mut companion = Companion {
            particle: Some(muzzle),
            ..Companion::default()
        };
        companion.arm_stop(effects, &crate::space_effects::FreeStanding, fx);
        companion.clear(effects, fx);
    }
    for sound in [state.one_shot_sound, state.dry_fire_sound]
        .into_iter()
        .flatten()
    {
        fx.release_arch(sound);
    }
    if let Some(voice) = state.turret_voice {
        fx.stop(voice);
        fx.release(voice);
    }
}

/// The launcher companion of an archetype.
fn cx_launcher(cli: &CliArchDb, arch: u32) -> Option<&crate::cli_arch::LauncherCompanion> {
    cli.launcher(arch)
}

/// The effects' host over the client's objects and the world.
/// The effect host of a bolt's end: the objects' host, except that a
/// bolt the world already let go of answers for itself at its last pose
/// (its watch alive, its instance's transform and velocity those of its
/// last sweep), so that its effects freeze where it was.
struct GoneBolt<'h> {
    inner: &'h dyn EffectHost,
    watch: u32,
    last: Option<(i32, Transform, Vector)>,
}

impl EffectHost for GoneBolt<'_> {
    fn instance_transform(&self, instance: i32) -> Transform {
        match self.last {
            Some((i, t, _)) if i == instance => t,
            _ => self.inner.instance_transform(instance),
        }
    }
    fn instance_velocity(&self, instance: i32) -> Option<Vector> {
        match self.last {
            Some((i, _, v)) if i == instance => Some(v),
            _ => self.inner.instance_velocity(instance),
        }
    }
    fn watched(&self, watch: u32) -> bool {
        (self.last.is_some() && watch == self.watch) || self.inner.watched(watch)
    }
    fn hides_particles(&self, watch: u32, world: Vector) -> bool {
        self.inner.hides_particles(watch, world)
    }
    fn lod_blend(&self, type_id: usize, distance: f32) -> Option<f32> {
        self.inner.lod_blend(type_id, distance)
    }
}

fn host<'b>(objects: &'b ClientObjects, world: &'b World) -> ObjectEffects<'b> {
    ObjectEffects {
        objects,
        view: world,
        lod: None,
        fields: None,
    }
}

/// An object's watch (its client object's key), 0 for an object the
/// client does not know.
fn watch_of(objects: &ClientObjects, world: &World, h: ObjHandle) -> Option<u32> {
    let kind = world.get(h)?.kind;
    objects.find_by_handle(kind, h).map(|(k, _)| k.watch())
}

impl WeaponsFx {
    /// `CliShipFireWeapons(ids, target, player_id)` of the object `h`: the
    /// message for the server when the shot is the local player's and any
    /// launcher fired at the target.
    ///
    /// The local player's shot (`player_id` -1 or the connection's): each
    /// listed launcher (every active launcher without a list) fires at the
    /// target unless there is none or its projectile has `force_gun_ori`
    /// (`TryFire`; the ids that fired go to the server), otherwise along
    /// its barrels (`FireBarrelAim`, which sends its own message). Another
    /// player's shot: each listed launcher fires directly (`FireDirect`),
    /// outside single player at the point the first unguided gun turns
    /// into world space through its lock target.
    pub fn fire_weapons(
        &mut self,
        cx: &mut FireCx<'_>,
        h: ObjHandle,
        ids: &[SubObjId],
        target: Option<Vector>,
        player_id: i32,
    ) -> Vec<FireWeapon> {
        let mut out = Vec::new();
        let Some(object_id) = cx.world.get(h).map(|o| o.simple.id) else {
            return out;
        };
        let local = player_id == -1 || i64::from(player_id) == i64::from(cx.player_id);
        // The launchers that fired, at most ten, for their fire sounds.
        let mut fired: Vec<SubObjId> = Vec::new();
        let mut remember = |id: SubObjId| {
            if fired.len() < 10 {
                fired.push(id);
            }
        };
        if local {
            let mut fired_ids = Vec::new();
            let list: Vec<(SubObjId, bool)> = if ids.is_empty() {
                Self::launcher_ids(cx.world, h)
                    .into_iter()
                    .filter(|&id| launcher_info(cx.world, h, id).is_some_and(|l| l.active))
                    .map(|id| (id, true))
                    .collect()
            } else {
                ids.iter().map(|&id| (id, false)).collect()
            };
            for (id, _) in list {
                let Some(info) = launcher_info(cx.world, h, id) else {
                    continue;
                };
                let forced = info.projectile.is_some_and(|(_, force, _)| force);
                match target {
                    Some(t) if !forced => {
                        if self.try_fire(cx, h, id, t) {
                            fired_ids.push(id);
                            remember(id);
                        }
                    }
                    _ => {
                        if let Some(m) = self.fire_barrel_aim(cx, h, id) {
                            out.push(m);
                            remember(id);
                        }
                    }
                }
            }
            if !fired_ids.is_empty() {
                let t = target.unwrap_or(Vector::new(f32::MAX, f32::MAX, f32::MAX));
                // After the messages the launchers fired along their
                // barrels sent themselves.
                out.push(FireWeapon {
                    object_id,
                    target: FireWeapon::target_from([t.x, t.y, t.z]),
                    hardpoints: fired_ids,
                });
            }
            self.play_fire_sounds(cx, h, &fired);
            return out;
        }
        let Some(sent) = target else {
            return out;
        };
        let mut aim = sent;
        let mut lead_aimed = false;
        for &id in ids {
            let Some(info) = launcher_info(cx.world, h, id) else {
                continue;
            };
            remember(id);
            if cx.single_player {
                self.fire_direct(cx, h, id, if lead_aimed { aim } else { sent });
                continue;
            }
            if lead_aimed {
                self.fire_direct(cx, h, id, aim);
            } else if info.gun && info.projectile.is_some_and(|(_, _, seeker)| seeker == 0) {
                if let Some(t) = cx
                    .world
                    .gun_target(h, id)
                    .and_then(|(t, _)| t)
                    .and_then(|t| cx.world.get(t))
                {
                    let frame = Transform::new(t.engine.orientation, t.engine.position);
                    aim = neuron_core::math::transform_xform(&frame, sent);
                }
                lead_aimed = true;
                self.fire_direct(cx, h, id, aim);
            } else {
                self.fire_direct(cx, h, id, sent);
            }
        }
        self.play_fire_sounds(cx, h, &fired);
        out
    }

    /// The fire sounds of `CliShipFireWeapons`: each remembered launcher,
    /// in order, gathers the later ones with the same one-shot sound id
    /// (`OneShotSoundId`: the link's id, 0 without a sound or link), whose
    /// projectiles per fire and barrel-0 world positions add up and which
    /// drop out; the summed position over the summed count is where it
    /// plays the sound for all of them (`PlayFireSound`).
    fn play_fire_sounds(&mut self, cx: &mut FireCx<'_>, h: ObjHandle, fired: &[SubObjId]) {
        let mut fired: Vec<Option<SubObjId>> = fired.iter().copied().map(Some).collect();
        for i in 0..fired.len() {
            let Some(id) = fired[i] else {
                continue;
            };
            let per_fire = |world: &World, id| {
                world
                    .launcher_projectiles_per_fire(h, id)
                    .map_or(0, |n| i32::try_from(n).unwrap_or(i32::MAX))
            };
            let barrel =
                |world: &World, id| world.launcher_barrel_pos(h, id, 0).unwrap_or(Vector::ZERO);
            let mut shots = per_fire(cx.world, id);
            let mut pos = barrel(cx.world, id);
            let sound = self.one_shot_sound_id(cx, h, id);
            for slot in fired.iter_mut().skip(i + 1) {
                let Some(other) = *slot else {
                    continue;
                };
                if self.one_shot_sound_id(cx, h, other) != sound {
                    continue;
                }
                shots += per_fire(cx.world, other);
                let p = barrel(cx.world, other);
                *slot = None;
                pos = Vector::new(
                    r(e(pos.x) + e(p.x)),
                    r(e(pos.y) + e(p.y)),
                    r(e(pos.z) + e(p.z)),
                );
            }
            let scale = 1.0 / f64::from(shots);
            let pos = Vector::new(
                r(e(pos.x) * scale),
                r(e(pos.y) * scale),
                r(e(pos.z) * scale),
            );
            self.play_fire_sound(cx, h, id, pos, shots);
        }
    }

    /// `FCliLauncherFx::OneShotSoundId`: the one-shot sound's link's id, 0
    /// without a one-shot sound or a link.
    fn one_shot_sound_id(&mut self, cx: &mut FireCx<'_>, h: ObjHandle, id: SubObjId) -> u32 {
        let state = launcher_state(&mut self.launchers, cx, h, id);
        state
            .one_shot_sound
            .and_then(|s| cx.fx.linked_id(s))
            .unwrap_or(0)
    }

    /// `FCliLauncherFx::PlayFireSound(pos, shots)`: with a one-shot sound,
    /// the fire voice (made on first use) at `pos`, attenuated by the
    /// archetype's attenuation times the extra shots, at the archetype's
    /// random pitch; an idle voice starts, a playing one is rewound.
    fn play_fire_sound(
        &mut self,
        cx: &mut FireCx<'_>,
        h: ObjHandle,
        id: SubObjId,
        pos: Vector,
        shots: i32,
    ) {
        let state = launcher_state(&mut self.launchers, cx, h, id);
        let Some(sound) = state.one_shot_sound else {
            return;
        };
        if state.fire_voice.is_none() {
            state.fire_voice = cx.fx.create_source_3d();
        }
        let Some(voice) = state.fire_voice else {
            return;
        };
        cx.fx.set_world_position(voice, pos.to_words());
        let attenuation = cx
            .fx
            .arch_attenuation(sound)
            .wrapping_mul(shots.wrapping_sub(1))
            .wrapping_neg();
        cx.fx.set_attenuation(voice, attenuation as f32);
        let pitch = cx.fx.random_pitch(sound);
        cx.fx.set_pitch(voice, pitch);
        if cx.fx.is_active(voice) {
            cx.fx.set_start_offset(voice, 0);
        } else {
            cx.fx.start(voice, sound, 0);
        }
    }

    /// The object's launchers in equipment order (the equip-FX list, which
    /// a destroyed one has left).
    fn launcher_ids(world: &World, h: ObjHandle) -> Vec<SubObjId> {
        world
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .map(|eq| {
                eq.equipment
                    .iter()
                    .filter(|e| {
                        !e.is_destroyed()
                            && matches!(
                                e.kind,
                                EquipKind::Gun(_)
                                    | EquipKind::MineDropper(_)
                                    | EquipKind::CmDropper(_)
                            )
                    })
                    .map(|e| e.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `FCliLauncherFx::TryFire` (slot 3; `FCliGunFx`'s adds the bolts):
    /// `CELauncher::Fire` at the target; when it fires, the muzzle flash,
    /// `ConsumeFireResources`, and an unguided gun's bolts.
    pub fn try_fire(
        &mut self,
        cx: &mut FireCx<'_>,
        h: ObjHandle,
        id: SubObjId,
        target: Vector,
    ) -> bool {
        let Some(result) = cx.world.launcher_fire(h, id, target) else {
            return false;
        };
        if result == FireResult::NoAmmo {
            // The player's own launcher seen from the cockpit plays its
            // dry-fire sound (`PlayClientSoundArch`, no key, no handle).
            let dry = launcher_state(&mut self.launchers, cx, h, id).dry_fire_sound;
            if cx.player == Some(h)
                && cx.first_person
                && let Some(dry) = dry
            {
                cx.fx.play_2d(dry);
            }
            return false;
        }
        if result != FireResult::Ok {
            if matches!(
                result,
                FireResult::Cruise | FireResult::Tradelane | FireResult::OwnerBlocked
            ) && cx.player == Some(h)
            {
                self.fire_failed.answer(cx, h);
            }
            return false;
        }
        self.play_muzzle(cx, h, id);
        cx.world.launcher_consume_fire_resources(h, id);
        // The player's ship firing a munition that requires ammo takes the
        // per-fire rounds out of its list's first item of the munition
        // (`FindPlayerNonMissionEquipbaseline`, `RemovePlayerEquipbaseline`).
        if cx.player == Some(h)
            && let Some(munition) = cx
                .world
                .launcher_projectile(h, id)
                .filter(|p| p.requires_ammo)
            && let Some(state) = cx.player_state.as_deref_mut()
            && let Some(item) = crate::receiver::player_equipment::first_non_mission(
                &state.equipment,
                munition.nickname,
            )
            .map(|e| e.id)
        {
            let per_fire = cx
                .world
                .launcher_projectiles_per_fire(h, id)
                .and_then(|n| i32::try_from(n).ok())
                .unwrap_or(0);
            let _ = state.remove_equipment(item, per_fire);
        }
        note_target_change(cx, h);
        if launcher_info(cx.world, h, id)
            .is_some_and(|l| l.gun && l.projectile.is_some_and(|(_, _, seeker)| seeker == 0))
        {
            self.fire_projectiles(cx, h, id, target);
        }
        true
    }

    /// The launchers' states follow the equipment (`Slot170`'s equip-FX
    /// rebuild at an object's creation, and a wrapper's `Update` answering
    /// false once its equipment is gone): every launcher of a registered
    /// ship or solar gets its state, and a state whose launcher or object is
    /// gone, or whose launcher's end was announced
    /// ([`Self::destroyed_events`], after which the wrapper has no
    /// equipment), is ended (`~FCliLauncherFx`: the fire voice stopped and
    /// released, the muzzle effect detached, killed and released, the
    /// sound archetypes released; the turret voice stopped and released,
    /// D1414).
    pub fn sync_launchers(
        &mut self,
        world: &World,
        objects: &ClientObjects,
        effects: &mut SpaceEffects,
        cli: &CliArchDb,
        fx: &mut dyn crate::fx_host::FxHost,
    ) {
        for (_, object) in objects.iter() {
            if !matches!(
                object.kind,
                ClientObjectKind::Ship | ClientObjectKind::Solar
            ) {
                continue;
            }
            let Some(h) = object.handle else {
                continue;
            };
            for id in Self::launcher_ids(world, h) {
                make_launcher_state(&mut self.launchers, world, cli, fx, h, id);
            }
        }
        let gone: Vec<_> = self
            .launchers
            .iter()
            .filter(|(k, state)| state.destroyed || launcher_info(world, k.0, k.1).is_none())
            .map(|(&k, _)| k)
            .collect();
        for key in gone {
            if let Some(state) = self.launchers.remove(&key) {
                end_launcher_state(state, effects, fx);
            }
        }
    }

    /// The launchers' and the player's ship's part of the space state's end
    /// (`~FCliLauncherFx`, `~FClientShipGameobj`): their objects went, the
    /// world may have the equipment still.
    pub fn end(&mut self, effects: &mut SpaceEffects, fx: &mut dyn crate::fx_host::FxHost) {
        for state in std::mem::take(&mut self.launchers).into_values() {
            end_launcher_state(state, effects, fx);
        }
        for mut sparks in std::mem::take(&mut self.sparks).into_values() {
            sparks.clear(effects, fx);
        }
        self.fire_failed.follow(None, fx);
    }

    /// The server's reap handed an object over to the client (O64): its
    /// launchers keep their wrappers under its new handle, as its other
    /// equipment does ([`crate::equip_fx`]), and the player's ship its
    /// answer to a refused shot.
    pub fn follow_hand_over(&mut self, old: ObjHandle, new: ObjHandle) {
        fn moved<T>(map: &mut BTreeMap<(ObjHandle, SubObjId), T>, old: ObjHandle, new: ObjHandle) {
            let ids: Vec<_> = map.keys().filter(|k| k.0 == old).map(|k| k.1).collect();
            for id in ids {
                if let Some(state) = map.remove(&(old, id)) {
                    map.insert((new, id), state);
                }
            }
        }
        moved(&mut self.launchers, old, new);
        moved(&mut self.sparks, old, new);
        if self.fire_failed.ship == Some(old) {
            self.fire_failed.ship = Some(new);
        }
    }

    /// The launchers' per-frame update (`FCliGunFx::Update`): a gun's
    /// turret voice starts its sound while `IsJointInMotion` answers true,
    /// and is otherwise stopped and posed on no instance. (The sparks of a
    /// disabled launcher are [`WeaponsFx::update_sparks`].)
    pub fn update_launchers(&mut self, world: &World, fx: &mut dyn crate::fx_host::FxHost) {
        for (&(h, id), state) in &mut self.launchers {
            let Some(voice) = state.turret_voice else {
                continue;
            };
            let moving = world
                .get(h)
                .and_then(|o| o.equipped.as_deref())
                .and_then(|eq| eq.equipment.by_id(id))
                .and_then(|e| match &e.kind {
                    EquipKind::Gun(g) => Some(g.is_joint_in_motion()),
                    _ => None,
                });
            match moving {
                None => {}
                Some(true) => {
                    fx.start(voice, state.turret_sound.unwrap_or(0), 0);
                }
                Some(false) => {
                    fx.stop(voice);
                    fx.set_pose(voice, None, &Transform::IDENTITY.to_words());
                }
            }
        }
    }

    /// `EquipDestroying` of a launcher, once (PT182): the live player's line
    /// (`FCliGunFx::notify`: an automatic turret, a launcher of seeking
    /// munitions or a gun; `FCliMineDropperFx`, `FCliCmDropperFx`), a gun's
    /// turret voice stopped and its sound let go, and the muzzle flash
    /// killed (`DropOnDestroying`). Its animation moves nothing (D1409).
    pub fn destroyed_events(&mut self, cx: &mut crate::equip_fx::EquipFxCx<'_>) {
        for (&(h, id), state) in &mut self.launchers {
            if state.destroyed || !launcher_info(cx.world, h, id).is_some_and(|i| i.destroyed) {
                continue;
            }
            state.destroyed = true;
            if crate::equip_fx::host_is_live_player(cx, h)
                && let Some(line) = destroyed_line(cx.world, h, id)
            {
                cx.voices.push((neuron_core::id::create_id(line), false));
            }
            if let Some(voice) = state.turret_voice {
                cx.fx.stop(voice);
                cx.fx.set_pose(voice, None, &Transform::IDENTITY.to_words());
                if let Some(sound) = state.turret_sound {
                    cx.fx.release_arch(sound);
                }
            }
            if let Some(muzzle) = state.muzzle.take() {
                let host = host(cx.objects, cx.world);
                crate::effect_spawn::end_muzzle_flash(cx.effects, muzzle, cx.options, &host, cx.fx);
            }
        }
    }

    /// `FCliLauncherFx::Update`'s part outside single player: a connected
    /// launcher that is disabled sparks (`multi_sparks02` on its root, in
    /// the host's effect list, started again once it has run out); the
    /// sparks of one that works again, or is gone, leave the list.
    pub fn update_sparks(&mut self, cx: &mut crate::equip_fx::EquipFxCx<'_>) {
        let arch = neuron_core::id::create_id(b"multi_sparks02");
        let hosts: BTreeMap<ObjHandle, u32> = cx
            .objects
            .iter()
            .filter_map(|(k, o)| o.handle.map(|h| (h, k.watch())))
            .collect();
        for &(h, id) in self.launchers.keys() {
            let offline = cx.world.get(h).and_then(|o| o.equipped.as_deref());
            let offline = offline.is_some_and(|eq| eq.weapons_offline);
            let disabled = crate::equip_fx::item(cx.world, h, id)
                .filter(|e| e.is_connected() && !e.is_destroyed() && e.is_disabled(offline));
            let (Some(e), Some(&watch)) = (disabled, hosts.get(&h)) else {
                continue;
            };
            let sparks = self.sparks.get(&(h, id));
            if sparks.is_some_and(|c| c.alive(cx.effects, &*cx.fx)) {
                continue;
            }
            let root = e.attached.as_ref().and_then(|a| a.attachment.as_ref());
            let root = root.and_then(game_sim::equip::Attachment::root_instance);
            let root = root.map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1));
            let made = crate::equip_fx::spawn_on_host(cx, arch, watch, root, Transform::IDENTITY);
            if let Some(companion) = made
                && let Some(mut old) = self.sparks.insert((h, id), companion)
            {
                old.clear(cx.effects, cx.fx);
            }
        }
        let over: Vec<(ObjHandle, SubObjId)> = self
            .sparks
            .keys()
            .filter(|&&(h, id)| {
                let offline = cx.world.get(h).and_then(|o| o.equipped.as_deref());
                let offline = offline.is_some_and(|eq| eq.weapons_offline);
                !crate::equip_fx::item(cx.world, h, id).is_some_and(|e| {
                    e.is_connected() && !e.is_destroyed() && e.is_disabled(offline)
                })
            })
            .copied()
            .collect();
        for key in over {
            let mut companion = self.sparks.remove(&key).unwrap_or_default();
            let host = crate::space_effects::ObjectEffects {
                objects: cx.objects,
                view: cx.world,
                lod: None,
                fields: None,
            };
            let fx = &mut *cx.fx;
            if let Some(&watch) = hosts.get(&key.0) {
                cx.effects.with_object_list(watch, |effects, list| {
                    list.remove(&mut companion, effects, &host, fx)
                });
            }
            companion.clear(cx.effects, fx);
        }
    }

    /// `FCliLauncherFx::FireBarrelAim` (slot 4): the barrels' average
    /// position plus their average direction scaled to 1e10 over its
    /// length, fired at with `TryFire`; a shot goes to the server alone.
    pub fn fire_barrel_aim(
        &mut self,
        cx: &mut FireCx<'_>,
        h: ObjHandle,
        id: SubObjId,
    ) -> Option<FireWeapon> {
        let (pos, dir) = cx
            .world
            .launcher_barrel_average(h, id)
            .unwrap_or((Vector::ZERO, Vector::ZERO));
        let length = ((e(dir.y) * e(dir.y) + e(dir.z) * e(dir.z)) + e(dir.x) * e(dir.x)).sqrt();
        let scale = 1.0e10 / length;
        let d = Vector::new(
            r(e(dir.x) * scale),
            r(e(dir.y) * scale),
            r(e(dir.z) * scale),
        );
        let aim = Vector::new(
            r(e(pos.x) + e(d.x)),
            r(e(pos.y) + e(d.y)),
            r(e(pos.z) + e(d.z)),
        );
        if !self.try_fire(cx, h, id, aim) {
            return None;
        }
        let object_id = cx.world.get(h).map_or(0, |o| o.simple.id);
        Some(FireWeapon {
            object_id,
            target: FireWeapon::target_from([aim.x, aim.y, aim.z]),
            hardpoints: vec![id],
        })
    }

    /// `FCliGunFx::FireDirect` (slot 5; the launcher's has no bolts and no
    /// target point): the muzzle flash, `ConsumeFireResources` outside
    /// single player, a gun's target point when the host has an owning
    /// player, and an unguided gun's bolts.
    pub fn fire_direct(&mut self, cx: &mut FireCx<'_>, h: ObjHandle, id: SubObjId, target: Vector) {
        let Some(info) = launcher_info(cx.world, h, id) else {
            return;
        };
        self.play_muzzle(cx, h, id);
        if !cx.single_player {
            cx.world.launcher_consume_fire_resources(h, id);
        }
        note_target_change(cx, h);
        if !info.gun {
            return;
        }
        let owner = cx
            .world
            .get(h)
            .map_or(cx.player_id, |o| o.simple.owner_player);
        if owner != 0 {
            cx.world.gun_set_target_point(h, id, target);
        }
        if info.projectile.is_some_and(|(_, _, seeker)| seeker == 0) {
            self.fire_projectiles(cx, h, id, target);
        }
    }

    /// `CliLauncherPlayMuzzleFx`'s particle flash: the launcher's companion
    /// `flash_particle_name` at barrel 0, replacing the previous one. From
    /// the cockpit camera the player's own launcher makes a light instead
    /// ([`Self::muzzle_light`]).
    fn play_muzzle(&mut self, cx: &mut FireCx<'_>, h: ObjHandle, id: SubObjId) {
        let Some(info) = launcher_info(cx.world, h, id) else {
            return;
        };
        if info.destroyed {
            return;
        }
        // From the cockpit, the player's own launcher flashes a light, not
        // its particle.
        if cx.first_person && cx.player == Some(h) {
            self.muzzle_light(cx, h, id, info.arch);
            return;
        }
        let flash = cx.cli.launcher(info.arch).map_or(0, |c| c.flash_particle);
        let Some(watch) = watch_of(cx.objects, cx.world, h) else {
            return;
        };
        let barrel = info.barrel0.map_or(
            crate::effect_spawn::Barrel {
                engine_index: -1,
                local: Transform::IDENTITY,
            },
            |b| crate::effect_spawn::Barrel {
                engine_index: b.instance.map_or(-1, engine_index),
                local: Transform::new(b.orientation, b.position),
            },
        );
        let state = launcher_state(&mut self.launchers, cx, h, id);
        let host = host(cx.objects, cx.world);
        play_muzzle_flash(
            cx.effects,
            cx.db,
            &mut state.muzzle,
            flash != 0,
            cx.db.find(flash),
            watch,
            barrel,
            cx.options,
            &host,
            cx.fx,
        );
    }

    /// `CliLauncherPlayMuzzleFx` from the cockpit for the player's own
    /// launcher: with the gun's `light_anim` defined, a white point light
    /// at barrel 0's muzzle (`GetBarrelPosWS(0)`) with the `flash_radius`,
    /// drifting with the ship's velocity and running the animation, which
    /// ends it; the creation's reference dropped. An unknown animation is
    /// reported.
    #[allow(clippy::unused_self)]
    fn muzzle_light(&mut self, cx: &mut FireCx<'_>, h: ObjHandle, id: SubObjId, arch: u32) {
        let Some(companion) = cx.cli.launcher(arch) else {
            return;
        };
        if companion.light_anim.is_empty() {
            return;
        }
        let Some(anims) = cx.effects.light_anims.clone() else {
            return;
        };
        let Some(index) = anims.find(&companion.light_anim) else {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                &format!(
                    "Client\\Space\\CliLauncher.cpp(320) : *** WARNING: light animation ({}) is not defined",
                    String::from_utf8_lossy(&companion.light_anim)
                ),
            );
            return;
        };
        let barrel = cx
            .world
            .launcher_barrel_pos(h, id, 0)
            .unwrap_or(Vector::ZERO);
        let lights = &mut cx.effects.game_lights;
        let light = lights.create_point(barrel.to_words(), [0xff; 3], companion.flash_radius);
        lights.set_velocity(light, cx.world.velocity(h).to_words());
        if !lights.attach_anim(light, &anims.anims[index], 1.0, 1.0, 0.0) {
            lights.disable(light);
        }
        lights.release(light);
    }

    /// `CliLauncherFireProjectiles`: per barrel of `ComputeLaunchInfo` a
    /// bolt in the world (id 0, the shooter's id, the barrel's pose and
    /// velocity), registered as a client object; its beam activated along
    /// its barrel for the player's own launcher (the barrel's velocity
    /// toward the target), along the launch velocity otherwise; then its
    /// `const_effect`.
    pub fn fire_projectiles(
        &mut self,
        cx: &mut FireCx<'_>,
        h: ObjHandle,
        id: SubObjId,
        target: Vector,
    ) {
        let Some(info) = launcher_info(cx.world, h, id) else {
            return;
        };
        let Some((munition, _, _)) = info.projectile else {
            return;
        };
        let Some(shooter) = cx.world.get(h) else {
            return;
        };
        let (owner_id, system) = (shooter.simple.id, shooter.simple.system);
        let Some(system) = system else {
            return;
        };
        let companion = cx.cli.projectile(munition).cloned().unwrap_or_default();
        let shots = cx.world.launcher_launch_info(h, id, target);
        let own = cx.player == Some(h);
        for (barrel, shot) in shots.iter().enumerate() {
            let spawn = ProjectileSpawn {
                archetype: munition,
                owner: owner_id,
                position: shot.pos,
                orientation: shot.orient,
                velocity: shot.velocity,
                target: None,
                angular_velocity: Vector::ZERO,
            };
            let Ok(bullet) = cx.world.create_bullet(system, &spawn) else {
                continue;
            };
            let look = if own {
                pos_and_velocity_one_barrel(cx.world, h, id, barrel, target).map(|(_, v)| v)
            } else {
                None
            };
            let key = cx.objects.register(
                ClientObject {
                    id: 0,
                    kind: ClientObjectKind::Beam,
                    archetype: munition,
                    handle: Some(bullet),
                    remote_physics: false,
                },
                &*cx.world,
            );
            let mut bolt = ClientBolt {
                key,
                handle: bullet,
                beam: BeamActivated::default(),
                one_shot: None,
                const_effect_delay: -1.0,
                effects: EffectList::default(),
                last: None,
            };
            let engine = cx
                .world
                .get(bullet)
                .and_then(|o| o.engine.instance)
                .map_or(-1, engine_index);
            if let Some(arch) = (companion.const_effect != 0)
                .then(|| cx.db.find(companion.const_effect))
                .flatten()
            {
                let orientation = cx
                    .world
                    .get(bullet)
                    .map_or(Matrix::IDENTITY, |o| o.engine.orientation);
                // `OwnerVelocityLength`: `sqrtf(x*x + y*y + z*z)`, the sum
                // rounded to the float `sqrtf` takes.
                let speed = {
                    let v = cx.world.velocity(bullet);
                    let sum = r((e(v.x) * e(v.x) + e(v.y) * e(v.y)) + e(v.z) * e(v.z));
                    r(e(sum).sqrt())
                };
                let host = host(cx.objects, cx.world);
                bolt.beam = activate_beam(
                    cx.effects,
                    cx.db,
                    arch,
                    BeamActivation {
                        owner: key.watch(),
                        engine_index: engine,
                        look: look.map(|dir| (dir, orientation)),
                        speed,
                    },
                    &mut bolt.effects,
                    &host,
                    cx.fx,
                );
                // Slot 92: the `const_effect` at once, or armed when its
                // delay is other than exactly 0 (a NaN arms it).
                let delay = companion.const_effect_delay;
                if delay == 0.0 {
                    bolt.one_shot = create_one_shot(
                        cx.effects,
                        cx.db,
                        arch,
                        Placement::Attached {
                            owner: Some(key.watch()),
                            engine_index: engine,
                            local: Transform::IDENTITY,
                        },
                        Some(&mut bolt.effects),
                        cx.options,
                        true,
                        &host,
                        cx.fx,
                    )
                    .flatten();
                } else {
                    bolt.const_effect_delay = delay;
                }
            }
            if let Some(records) = self.records.as_mut() {
                let denom = bolt
                    .beam
                    .beam_alloc
                    .and_then(|b| cx.effects.beams.get(b))
                    .map_or(-1.0, |b| b.state.progress_denom);
                records.push(BoltRecord {
                    barrel: barrel as u32,
                    owner: owner_id,
                    look: look.is_some(),
                    position: shot.pos,
                    orientation: shot.orient,
                    velocity: shot.velocity,
                    denom,
                });
            }
            self.bolts.push(bolt);
        }
    }

    /// The bolt `shot` struck something (`FClientBeamGameobj::Slot194`'s
    /// `BeamEffectSetHitFlags`): its beam then ends with it in the frame's
    /// [`Self::sweep`]. The beam of a bolt that struck nothing fades over
    /// 0.3 s where it was.
    pub fn mark_hit(&self, shot: ObjHandle, on_player: bool, effects: &mut SpaceEffects) {
        let beam = self
            .bolts
            .iter()
            .find(|b| b.handle == shot)
            .and_then(|b| b.beam.beam_alloc)
            .and_then(|id| effects.beams.get_mut(id));
        if let Some(beam) = beam {
            beam.set_hit_flags(true, on_player);
        }
    }

    /// Each frame after the world's: a bolt's pending `const_effect` counts
    /// down by `dt` and starts at or below 0 (`FClientProjectileGameobj::
    /// update`); a bolt the world no longer has lets go of its client
    /// object and its effects (the gameobj's destruction: the one-shot's
    /// companion out of the list, the list cleared, the beam released).
    ///
    /// The handles of the bullets a hit ended come back: the world still
    /// has them, and without a client object nothing updates them again, so
    /// the caller marks them done (`Slot1b0`'s `Slot15c(true)`, PT104).
    #[allow(clippy::too_many_arguments)]
    pub fn sweep(
        &mut self,
        world: &World,
        objects: &mut ClientObjects,
        effects: &mut SpaceEffects,
        db: &EffectArchDb,
        cli: &CliArchDb,
        options: SpawnOptions,
        fx: &mut dyn crate::fx_host::FxHost,
        dt: f32,
    ) -> Vec<ObjHandle> {
        self.sync_launchers(world, objects, effects, cli, fx);
        self.update_launchers(world, fx);
        self.fire_failed.update(dt);
        let mut spent = Vec::new();
        let mut live = Vec::with_capacity(self.bolts.len());
        for mut bolt in std::mem::take(&mut self.bolts) {
            // A bolt is over once the world ends it or its projectile is
            // dead: a hit's `end_bullet` (`Slot1b0`, in the frame's
            // collision pass) or its lifetime, which the reference's
            // client acts on in that frame, before the world reaps the
            // object (PT47: the trail was killed a frame late). So is one
            // whose client object went with its system at a jump
            // (`ClientObjDb_ClearExcept`), which the world may have still
            // (PT126).
            let known = objects.get(bolt.key).is_some();
            let alive = known
                && world.get(bolt.handle).is_some_and(|o| {
                    !o.dead
                        && match &o.data {
                            game_sim::object::KindData::Beam(b) => b.projectile.is_alive(),
                            _ => true,
                        }
                });
            if let Some(o) = world.get(bolt.handle) {
                bolt.last = o.engine.instance.map(|i| {
                    (
                        engine_index(i),
                        Transform::new(o.engine.orientation, o.engine.position),
                        world.velocity(bolt.handle),
                    )
                });
            }
            if alive {
                if bolt.const_effect_delay >= 0.0 {
                    bolt.const_effect_delay = r(e(bolt.const_effect_delay) - e(dt));
                    if bolt.const_effect_delay <= 0.0 {
                        bolt.const_effect_delay = -1.0;
                        let munition = objects.get(bolt.key).map_or(0, |o| o.archetype);
                        let effect = cli.projectile(munition).map_or(0, |c| c.const_effect);
                        if let Some(arch) = (effect != 0).then(|| db.find(effect)).flatten() {
                            let engine = world
                                .get(bolt.handle)
                                .and_then(|o| o.engine.instance)
                                .map_or(-1, engine_index);
                            let host = host(objects, world);
                            bolt.one_shot = create_one_shot(
                                effects,
                                db,
                                arch,
                                Placement::Attached {
                                    owner: Some(bolt.key.watch()),
                                    engine_index: engine,
                                    local: Transform::IDENTITY,
                                },
                                Some(&mut bolt.effects),
                                options,
                                true,
                                &host,
                                fx,
                            )
                            .flatten();
                        }
                    }
                }
                live.push(bolt);
                continue;
            }
            let inner = host(objects, world);
            let gone = GoneBolt {
                inner: &inner,
                watch: bolt.key.watch(),
                last: bolt
                    .last
                    .filter(|_| !known || world.get(bolt.handle).is_none()),
            };
            let host: &dyn EffectHost = &gone;
            if let Some(c) = bolt.one_shot.as_mut() {
                bolt.effects.remove(c, effects, host, fx);
            }
            bolt.effects.clear(None, effects, host, fx);
            bolt.beam.companion.clear(effects, fx);
            if let Some(b) = bolt.beam.beam_alloc.take() {
                effects.beams.release(b, fx);
            }
            objects.unregister(bolt.key);
            if world.get(bolt.handle).is_some_and(|o| !o.dead) {
                spent.push(bolt.handle);
            }
        }
        self.bolts = live;
        spent
    }
}

/// Where the oracle's `fire` command shoots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FireAim {
    /// This far ahead of the ship (its -Z), as `DoFire`.
    Ahead(u32),
    /// Where the ship's target is, 1000 ahead without one: the port's only
    /// (Gate G6.2).
    Target,
}

/// The oracle's `fire` command (`DoFire`): the ship's `fire` record and a
/// `gun` record per gun (the equipment traverser's order), then
/// `CliShipFireWeapons` without a list at the point `at` names, as the
/// local player; the records' lines, the bolts' last, and the messages for
/// the server.
pub fn oracle_fire(
    weapons: &mut WeaponsFx,
    cx: &mut FireCx<'_>,
    ship: ObjHandle,
    at: FireAim,
    frame: u32,
) -> (Vec<String>, Vec<FireWeapon>) {
    use crate::oracle::effects::{FireGun, FireShip, bolt_line, fire_line, gun_line};
    let mut lines = Vec::new();
    let Some(o) = cx.world.get(ship) else {
        return (lines, Vec::new());
    };
    let (m, pos) = (o.engine.orientation.m, o.engine.position);
    let ahead = |distance: u32| {
        let d = f64::from(distance);
        Vector::new(
            r(e(pos.x) - e(m[0][2]) * d),
            r(e(pos.y) - e(m[1][2]) * d),
            r(e(pos.z) - e(m[2][2]) * d),
        )
    };
    let aim = match at {
        FireAim::Ahead(distance) => ahead(distance),
        FireAim::Target => o
            .as_ship()
            .and_then(|s| s.target)
            .and_then(|t| cx.world.get(t))
            .map_or_else(|| ahead(1000), |t| t.engine.position),
    };
    let record = FireShip {
        id: o.simple.id,
        position: pos,
        orientation: o.engine.orientation,
        velocity: cx.world.velocity(ship),
        angular_velocity: angular_velocity(cx.world, ship),
        aim,
    };
    lines.push(fire_line(frame, &record));
    let guns: Vec<FireGun> = o
        .equipped
        .as_deref()
        .map(|eq| {
            eq.equipment
                .traverse(game_sim::equip::types::GUN, false)
                .into_iter()
                .filter_map(|s| eq.equipment.get(s))
                .filter_map(|equip| {
                    let EquipKind::Gun(g) = &equip.kind else {
                        return None;
                    };
                    let lc = game_sim::equip::launcher::LaunchContext {
                        destroyed: equip.is_destroyed(),
                        barrel_frames: g
                            .launcher
                            .barrels
                            .iter()
                            .map(|b| cx.world.instance_frame(b.instance))
                            .collect(),
                        ..Default::default()
                    };
                    Some(FireGun {
                        id: u32::from(equip.id),
                        active: equip.active,
                        yaw: g.yaw.current,
                        pitch: g.pitch.current,
                        barrel_pos: lc.barrel_pos(&g.launcher.barrels, 0),
                        barrel_dir: lc.barrel_dir(&g.launcher.barrels, 0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    lines.extend(guns.iter().map(|g| gun_line(frame, g)));
    let kept = weapons.records.replace(Vec::new());
    let player_id = cx.player_id.cast_signed();
    let messages = weapons.fire_weapons(cx, ship, &[], Some(aim), player_id);
    let made = std::mem::replace(&mut weapons.records, kept).unwrap_or_default();
    lines.extend(made.iter().map(|b| bolt_line(frame, b)));
    (lines, messages)
}

/// The `bolt` lines of the bolts made since the last call, stamped with
/// `frame`, the frame they were made in (`OracleOnBoltFired` writes each
/// as `CliLauncherFireProjectiles` makes it, the NPCs' and the server's
/// relayed fire included). The first call starts the keeping.
pub fn take_bolt_lines(weapons: &mut WeaponsFx, frame: u32) -> Vec<String> {
    let made = weapons.records.replace(Vec::new()).unwrap_or_default();
    made.iter()
        .map(|b| crate::oracle::effects::bolt_line(frame, b))
        .collect()
}

/// `CObject::get_angular_velocity`: with a body, its object-space angular
/// velocity turned by the orientation (`TransformMatrix`); zero without.
fn angular_velocity(world: &World, h: ObjHandle) -> Vector {
    let Some((system, body)) = world.body(h) else {
        return Vector::ZERO;
    };
    let (Some(physics), Some(o)) = (world.physics(system), world.get(h)) else {
        return Vector::ZERO;
    };
    neuron_core::math::transform_matrix(&o.engine.orientation, physics.angular_velocity_os(body))
}

/// `CELauncher::ComputeProjectilePosAndVelocity_OneBarrel` of a launcher:
/// the barrel's muzzle in world space and the muzzle velocity toward the
/// target, without the owner's velocity. The barrels' frames come from
/// the world's scene, as game-sim's launch context reads them.
fn pos_and_velocity_one_barrel(
    world: &World,
    h: ObjHandle,
    id: SubObjId,
    barrel: usize,
    target: Vector,
) -> Option<(Vector, Vector)> {
    let equip = world.get(h)?.equipped.as_deref()?.equipment.by_id(id)?;
    let launcher = match &equip.kind {
        EquipKind::Gun(g) => &g.launcher,
        EquipKind::MineDropper(l) | EquipKind::CmDropper(l) => l,
        _ => return None,
    };
    let cx = game_sim::equip::launcher::LaunchContext {
        destroyed: equip.is_destroyed(),
        barrel_frames: launcher
            .barrels
            .iter()
            .map(|b| world.instance_frame(b.instance))
            .collect(),
        ..Default::default()
    };
    Some(launcher.projectile_pos_and_velocity(&cx, barrel, target))
}

/// An engine instance as the effects' `i32` index.
fn engine_index(instance: neuron_core::scene::InstanceId) -> i32 {
    i32::try_from(instance.index()).unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use neuron_core::math::{Matrix, Vector};

    use super::{BoltRecord, WeaponsFx, take_bolt_lines};

    fn bolt(owner: u32) -> BoltRecord {
        BoltRecord {
            barrel: 1,
            owner,
            look: false,
            position: Vector::new(1.0, 2.0, 3.0),
            orientation: Matrix::IDENTITY,
            velocity: Vector::ZERO,
            denom: -1.0,
        }
    }

    /// Every bolt is kept once the oracle has asked, and each comes out
    /// once, at the frame it is taken with, in the order it was made.
    #[test]
    fn the_kept_bolts_come_out_once_at_their_frame() {
        let mut weapons = WeaponsFx::default();
        assert!(take_bolt_lines(&mut weapons, 1).is_empty());
        assert!(
            weapons.records.is_some(),
            "the first call starts the keeping"
        );
        let records = weapons.records.as_mut().unwrap_or_else(|| unreachable!());
        records.push(bolt(7));
        records.push(bolt(9));
        let lines = take_bolt_lines(&mut weapons, 12);
        assert_eq!(lines.len(), 2);
        assert!(
            lines[0].starts_with(r#"{"frame":12,"rec":"bolt","barrel":1,"owner":7,"#),
            "{}",
            lines[0]
        );
        assert!(lines[1].contains(r#""owner":9,"#), "{}", lines[1]);
        assert!(take_bolt_lines(&mut weapons, 13).is_empty(), "taken once");
    }
}
