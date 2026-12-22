//! The client's effect spawns (`CliCreateEffectOneShot`,
//! `CliCreateEffectWorldOneShot`, `particle_effect.cpp`) and the
//! companions and per-object effect lists they fill (`cli_projectile_fx.cpp`;
//! work package P5.6).
//!
//! A spawn makes up to three parts from an [`EffectArch`]: a particle effect
//! (the `PARTICLES` option and a named visual effect), a sound (`snd_effect`)
//! and a light (`lgt_radius` above 0). The companion
//! (`{arch, sound, particle, light}`) holds a reference to each part; an
//! owner's list holds companions for the effects attached to it.
//!
//! The light is a game light ([`crate::game_light`]): a point light of the
//! archetype's colour and radius, with its `lgt_effect` animation, which
//! lives in the frame's light list until the animation ends.

use neuron_client::audio::client::SourceKey;
use neuron_client::render::effects::host::{ParticleHost, ParticleVis};
use neuron_client::render::effects::particle::{ParticleArch, ParticleEffect, start_particle};
use neuron_client::render::effects::set::{EffectHost, EffectId};
use neuron_core::math::{Transform, Vector};

use crate::audio::SoundSources;
use crate::effect_arch::{EffectArch, EffectArchDb, VisEffectArch};
use crate::fx_host::FxHost;
use crate::game_light::GameLightId;
use crate::space_effects::{SpaceEffects, walk_frame};

/// The game options a spawn reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpawnOptions {
    /// `[EFFECTS]` (`kGameOptEffectsGroup`).
    pub effects: bool,
    /// `PARTICLES` (`kGameOptParticles`).
    pub particles: bool,
}

/// A spawn's companion (`{arch, sound, particle, light}`, 0x10 bytes): a
/// reference to each part it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Companion {
    /// +0x00 the archetype's nickname id; `None` once cleared.
    pub arch: Option<u32>,
    /// +0x04 the sound (a 3D source of the client's sounds).
    pub sound: Option<SourceKey>,
    /// +0x08 the particle effect.
    pub particle: Option<EffectId>,
    /// +0x08 when the slot holds a beam instead (the beam weapons'
    /// companion, `CliBeamActivateEffects`): at most one of the two is set.
    pub beam: Option<EffectId>,
    /// +0x0c the game light.
    pub light: Option<GameLightId>,
}

impl Companion {
    /// `CreateEffectCompanionAlive`: a particle that is not dead, a sound
    /// that is playing, or a light with no animation bound (as the
    /// reference tests `Anim.Keys`, an animating light does not count).
    #[must_use]
    pub fn alive(&self, effects: &SpaceEffects, sounds: &dyn SoundSources) -> bool {
        let particle = self
            .particle
            .and_then(|id| effects.particles.get(id))
            .map(|p| p.base.flags);
        let beam = self
            .beam
            .and_then(|id| effects.beams.get(id))
            .map(|b| b.base.flags);
        particle.or(beam).is_some_and(|flags| flags & 2 == 0)
            || self.sound.is_some_and(|s| sounds.is_active(s))
            || self
                .light
                .and_then(|id| effects.game_lights.get(id))
                .is_some_and(|l| !l.animating())
    }

    /// A copy with its own references (`CliEffectListCopyPayload`).
    #[must_use]
    pub fn copy(&self, effects: &mut SpaceEffects, sounds: &mut dyn SoundSources) -> Self {
        if let Some(id) = self.particle {
            effects.particles.add_ref(id);
        }
        if let Some(id) = self.beam {
            effects.beams.add_ref(id);
        }
        if let Some(s) = self.sound {
            sounds.add_ref(s);
        }
        if let Some(id) = self.light {
            effects.game_lights.add_ref(id);
        }
        *self
    }

    /// `CliEffectCompanionArmStop`: the effect killed (its slot 1, a
    /// particle's or a beam's), the sound detached
    /// (`SetPose(-1, identity)`) and stopped, and the light's animation
    /// unbound and the light disabled.
    pub fn arm_stop(&self, effects: &mut SpaceEffects, host: &dyn EffectHost, fx: &mut dyn FxHost) {
        if let Some(id) = self.particle {
            let SpaceEffects {
                particles,
                types,
                walk,
                beam_texture,
                ..
            } = effects;
            let frame = walk_frame(types, *walk, beam_texture.is_some(), true, host);
            particles.kill(id, &frame, fx);
        }
        if let Some(id) = self.beam {
            let SpaceEffects {
                beams,
                types,
                walk,
                beam_texture,
                ..
            } = effects;
            let frame = walk_frame(types, *walk, beam_texture.is_some(), true, host);
            beams.kill(id, &frame, fx);
        }
        if let Some(s) = self.sound {
            fx.set_pose(s, None, &Transform::IDENTITY.to_words());
            fx.stop(s);
        }
        if let Some(id) = self.light {
            effects.game_lights.anim_detach(id);
            effects.game_lights.disable(id);
        }
    }

    /// `CliEffectCompanionClear`: each reference released, the companion
    /// emptied.
    pub fn clear(&mut self, effects: &mut SpaceEffects, fx: &mut dyn FxHost) {
        if let Some(id) = self.particle.take() {
            effects.particles.release(id, fx);
        }
        if let Some(id) = self.beam.take() {
            effects.beams.release(id, fx);
        }
        if let Some(s) = self.sound.take() {
            fx.release(s);
        }
        if let Some(id) = self.light.take() {
            effects.game_lights.release(id);
        }
        self.arch = None;
    }
}

/// An owner's effect list (`FGameobjEffectListStorage`, the object's
/// +0x28): its companions, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EffectList {
    /// The nodes' companions, in list order.
    pub nodes: Vec<Companion>,
}

impl EffectList {
    /// `CliEffectListInsert`: a copy of `companion`, with its references,
    /// at the tail.
    pub fn insert(
        &mut self,
        companion: &Companion,
        effects: &mut SpaceEffects,
        sounds: &mut dyn SoundSources,
    ) {
        let copy = companion.copy(effects, sounds);
        self.nodes.push(copy);
    }

    /// Each node's particle that watches no object (a dynamic asteroid's,
    /// D1729) taken off its instance. Such a particle never follows its
    /// instance (`EffectGetWorldTransform` reads it only for a live watch)
    /// and sits at its local frame; its kill's `EffectFreezeToWorld`, which
    /// the reference makes on the object it watches, would find none
    /// (D1404), so the caller detaches it before a remove or clear.
    pub fn detach_unwatched(&self, effects: &mut SpaceEffects) {
        for node in &self.nodes {
            if let Some(p) = node.particle.and_then(|id| effects.particles.get_mut(id))
                && p.base.watch.is_none()
            {
                p.base.instance = -1;
            }
        }
    }

    /// `CliEffectListRemove`: the first node holding the same parts has its
    /// references released (the node itself stays, emptied), then
    /// `companion` is stopped and cleared. False when no node matches.
    pub fn remove(
        &mut self,
        companion: &mut Companion,
        effects: &mut SpaceEffects,
        host: &dyn EffectHost,
        fx: &mut dyn FxHost,
    ) -> bool {
        let Some(node) = self.nodes.iter_mut().find(|n| {
            n.particle == companion.particle
                && n.beam == companion.beam
                && n.sound == companion.sound
                && n.light == companion.light
        }) else {
            return false;
        };
        node.clear(effects, fx);
        companion.arm_stop(effects, host, fx);
        companion.clear(effects, fx);
        true
    }

    /// `CliEffectListClear`: every node whose archetype is `filter` (every
    /// node without one) stopped and cleared, then every node erased.
    pub fn clear(
        &mut self,
        filter: Option<u32>,
        effects: &mut SpaceEffects,
        host: &dyn EffectHost,
        fx: &mut dyn FxHost,
    ) {
        for node in &mut self.nodes {
            if filter.is_some() && (node.arch.is_none() || node.arch != filter) {
                continue;
            }
            node.arm_stop(effects, host, fx);
            node.clear(effects, fx);
        }
        for mut node in std::mem::take(&mut self.nodes) {
            node.clear(effects, fx);
        }
    }
}

/// Where [`EffectList::detach_part`] moves a detached part's live effects:
/// the new owner's list and its watch.
pub struct NewOwner<'a> {
    /// The new owner's effect list.
    pub list: &'a mut EffectList,
    /// The new owner (the particle's owner watcher).
    pub watch: u32,
}

impl EffectList {
    /// `CliEffectListDetachPart`: every node whose particle is attached to
    /// `part` or one of its descendants (`is_descendant(part, instance)`)
    /// leaves the list. With a new owner, one still alive (not dead) goes
    /// to the end of the new owner's list and follows the new owner;
    /// every other is stopped and released. The node's instance is its
    /// particle's, else its sound's attach handle; a node with neither, or
    /// attached to no instance (-1), stays (a light-only node, whose
    /// instance the reference reads from address 0x40, stays too).
    pub fn detach_part(
        &mut self,
        part: i32,
        mut new_owner: Option<NewOwner<'_>>,
        is_descendant: &dyn Fn(i32, i32) -> bool,
        effects: &mut SpaceEffects,
        host: &dyn EffectHost,
        fx: &mut dyn FxHost,
    ) {
        let mut kept = Vec::with_capacity(self.nodes.len());
        for mut node in std::mem::take(&mut self.nodes) {
            let instance = match node.particle {
                Some(id) => effects.particles.get(id).map(|p| p.base.instance),
                None => node.sound.map(|s| fx.attach_handle(s)),
            };
            let Some(instance) = instance else {
                kept.push(node);
                continue;
            };
            if instance == -1 || !is_descendant(part, instance) {
                kept.push(node);
                continue;
            }
            let moved = match new_owner.as_mut() {
                Some(owner) if node.alive(effects, fx) => {
                    owner.list.insert(&node, effects, fx);
                    if let Some(p) = node.particle.and_then(|id| effects.particles.get_mut(id)) {
                        p.base.watch = Some(owner.watch);
                    }
                    true
                }
                _ => false,
            };
            if !moved {
                node.arm_stop(effects, host, fx);
                node.clear(effects, fx);
            }
            node.clear(effects, fx);
        }
        self.nodes = kept;
    }
}

impl EffectList {
    /// `CliEffectListDetachPart(list, root, none)` for a group whose parts
    /// go in place (`FClientEquippedObj::notify(8)`, before
    /// `DetachInstanceInPlace`): every node whose particle (else sound) is
    /// attached to one of `parts` leaves the list, stopped and released.
    /// The parts are gone from the port's scene by now, so a particle is
    /// first put in the world at the pose its part had (`parts` carries
    /// each part's world transform), where the reference's stop freezes it
    /// (`EffectFreezeToWorld`); there it runs out.
    pub fn stop_on_parts(
        &mut self,
        parts: &[(i32, Transform)],
        effects: &mut SpaceEffects,
        host: &dyn EffectHost,
        fx: &mut dyn FxHost,
    ) {
        let frame_of = |instance: i32| {
            parts
                .iter()
                .find(|(i, _)| *i == instance)
                .map(|(_, frame)| *frame)
        };
        let mut kept = Vec::with_capacity(self.nodes.len());
        for mut node in std::mem::take(&mut self.nodes) {
            let instance = match node.particle {
                Some(id) => effects.particles.get(id).map(|p| p.base.instance),
                None => node.sound.map(|s| fx.attach_handle(s)),
            };
            let Some(frame) = instance.filter(|&i| i != -1).and_then(frame_of) else {
                kept.push(node);
                continue;
            };
            if let Some(p) = node.particle.and_then(|id| effects.particles.get_mut(id)) {
                let world = neuron_core::math::mul_transform(&frame, &p.base.local);
                p.base.last_world = Some(world);
                p.base.detach_at_last_world();
            }
            node.arm_stop(effects, host, fx);
            node.clear(effects, fx);
        }
        self.nodes = kept;
    }
}

/// How a beam weapon's projectile places its beam
/// (`CliBeamActivateEffects`'s arguments and the projectile's state).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeamActivation {
    /// The projectile (the beam's watch).
    pub owner: u32,
    /// Its engine instance (`get_index`).
    pub engine_index: i32,
    /// With a look direction: the direction and the projectile's
    /// orientation; `None` places the beam along the projectile.
    pub look: Option<(Vector, neuron_core::math::Matrix)>,
    /// The projectile's speed (`get_velocity`'s length).
    pub speed: f32,
}

/// What [`activate_beam`] made: the projectile's own reference to its beam
/// (`BeamAlloc`, +0xd0) and its companion (+0xc0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BeamActivated {
    /// `BeamAlloc`: the beam made, kept even when its start failed.
    pub beam_alloc: Option<EffectId>,
    /// The companion, holding the started beam.
    pub companion: Companion,
}

/// `CliBeamActivateEffects` once the projectile's `const_effect` named
/// `arch`: a beam when the archetype's `vis_beam` has a name, placed on
/// the projectile (along its look direction when given: the projectile's
/// orientation transposed, times `LookMatrix(direction)`), started, its
/// progress set from the projectile's speed; a failed start releases the
/// companion's reference. The owner's list gets the companion.
#[allow(clippy::too_many_arguments)]
pub fn activate_beam(
    effects: &mut SpaceEffects,
    db: &EffectArchDb,
    arch: &EffectArch,
    place: BeamActivation,
    list: &mut EffectList,
    host: &dyn EffectHost,
    fx: &mut dyn FxHost,
) -> BeamActivated {
    use neuron_client::render::effects::beam::{BeamEffect, BeamStart, start_beam};
    use neuron_core::math::{Matrix, look_matrix, mul_matrix};
    let rotation = match place.look {
        None => Matrix::IDENTITY,
        Some((dir, orientation)) => {
            let o = orientation.m;
            let transposed = Matrix::from_rows([
                [o[0][0], o[1][0], o[2][0]],
                [o[0][1], o[1][1], o[2][1]],
                [o[0][2], o[1][2], o[2][2]],
            ]);
            mul_matrix(&transposed, &look_matrix(dir))
        }
    };
    let local = Transform::new(rotation, Vector::new(0.0, 0.0, 0.0));
    let mut out = BeamActivated::default();
    let vis = arch.vis_beam.as_deref().and_then(|n| db.beam(n));
    if vis.is_some_and(|b| !b.nickname.is_empty()) {
        let mut beam = BeamEffect::new(0);
        beam.state.flags =
            ((u8::from(place.look.is_some()) << 3 ^ beam.state.flags) & 8) ^ beam.state.flags;
        let id = effects.beams.insert(beam);
        out.beam_alloc = Some(id);
        effects.beams.add_ref(id);
        out.companion.beam = Some(id);
    }
    if let Some(id) = out.companion.beam {
        if let Some(b) = effects.beams.get_mut(id) {
            b.base.attach(Some(place.owner), place.engine_index, local);
        }
        let started = {
            let SpaceEffects {
                beams,
                types,
                walk,
                beam_texture,
                ..
            } = &mut *effects;
            let frame = walk_frame(types, *walk, beam_texture.is_some(), true, host);
            start_beam(beams, id, vis.map(|b| b.shape()), &frame, |b| b)
        };
        if started == BeamStart::Started {
            if let Some(b) = out.beam_alloc.and_then(|a| effects.beams.get_mut(a)) {
                b.set_progress_from_speed(place.speed);
            }
        } else {
            effects.beams.release(id, fx);
            out.companion.beam = None;
        }
    }
    list.insert(&out.companion, effects, fx);
    out
}

/// A launcher's barrel 0 as the muzzle flash reads it
/// (`CELauncher::GetBarrelInfo(0)`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Barrel {
    /// Its engine part, -1 for none.
    pub engine_index: i32,
    /// Its orientation and position on the part.
    pub local: Transform,
}

/// `CliLauncherPlayMuzzleFx`'s particle flash (outside the cockpit view of
/// the player's own ship, whose light flash is the light part, D1406):
/// with a `one_shot_effect` named, the launcher's previous muzzle effect
/// (`muzzle`, +0x28) is cleaned up, killed and released; then, when the
/// barrel has a part, a new particle effect attached to the launcher's
/// host at the barrel is started from `arch` (the name's archetype, which
/// the reference does not test), and kept in `muzzle` when it starts.
#[allow(clippy::too_many_arguments)]
pub fn play_muzzle_flash(
    effects: &mut SpaceEffects,
    db: &EffectArchDb,
    muzzle: &mut Option<EffectId>,
    one_shot_named: bool,
    arch: Option<&EffectArch>,
    host_watch: u32,
    barrel: Barrel,
    options: SpawnOptions,
    host: &dyn EffectHost,
    fx: &mut dyn ParticleHost,
) {
    if !one_shot_named {
        return;
    }
    if let Some(prior) = muzzle.take() {
        if let Some(p) = effects.particles.get_mut(prior) {
            p.cleanup_particle_fx(fx);
        }
        let SpaceEffects {
            particles,
            types,
            walk,
            beam_texture,
            ..
        } = &mut *effects;
        let frame = walk_frame(
            types,
            *walk,
            beam_texture.is_some(),
            options.particles,
            host,
        );
        particles.kill(prior, &frame, fx);
        particles.release(prior, fx);
    }
    if barrel.engine_index == -1 {
        return;
    }
    let mut effect = ParticleEffect::new(0);
    effect
        .base
        .attach(Some(host_watch), barrel.engine_index, barrel.local);
    let id = effects.particles.insert(effect);
    *muzzle = Some(id);
    let started = {
        let SpaceEffects {
            particles,
            types,
            walk,
            beam_texture,
            ..
        } = &mut *effects;
        let frame = walk_frame(
            types,
            *walk,
            beam_texture.is_some(),
            options.particles,
            host,
        );
        let parch = arch.map(|a| particle_arch(db, a));
        start_particle(particles, id, parch.as_ref(), &frame, fx, |p| p)
    };
    if !started {
        effects.particles.release(id, fx);
        *muzzle = None;
    }
}

/// The particle system's view of a visual effect.
pub(crate) fn particle_vis(vis: &VisEffectArch) -> ParticleVis {
    ParticleVis {
        nickname: vis.nickname.clone(),
        effect_crc: vis.effect_crc,
        particlefx: vis.particlefx.clone(),
        textures: vis.textures.clone(),
    }
}

/// The archetype as the particle effect's `Start` reads it.
#[must_use]
pub fn particle_arch(db: &EffectArchDb, arch: &EffectArch) -> ParticleArch {
    let vis = |name: &Option<Vec<u8>>| {
        name.as_deref()
            .and_then(|n| db.vis_effect(n))
            .map(particle_vis)
    };
    ParticleArch {
        effect_type: arch.effect_type,
        vis_effect: vis(&arch.vis_effect),
        vis_generic: vis(&arch.vis_generic),
    }
}

/// The factory's slot 0 condition: the `PARTICLES` option and a visual
/// effect with a name.
fn wants_particle(db: &EffectArchDb, arch: &EffectArch, options: SpawnOptions) -> bool {
    options.particles
        && arch
            .vis_effect
            .as_deref()
            .and_then(|n| db.vis_effect(n))
            .is_some_and(|v| !v.nickname.is_empty())
}

/// Where a spawn's particle and sound go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    /// `CliCreateEffectOneShot`: attached to an owner's engine instance
    /// (`EffectAttach(owner, engine_index, local)`); `owner` is the watched
    /// object.
    Attached {
        /// The owner's watch (`None`: no owner).
        owner: Option<u32>,
        /// The engine instance, -1 for none.
        engine_index: i32,
        /// The transform relative to it.
        local: Transform,
    },
    /// `CliCreateEffectWorldOneShot`: free in the world at `local`, with a
    /// velocity for its light, its sound and its particle (`Pad4C`), which
    /// the walk moves by it.
    World {
        /// The world transform.
        local: Transform,
        /// The parts' velocity.
        velocity: Vector,
    },
}

/// The factory that makes a spawn's parts (`FCliEffectFactory`); every
/// one makes the same light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectFactory {
    /// `FStandardCliEffectFactory`: a particle effect and a 3D source.
    Standard,
    /// `FTunnelCliEffectFactory`: the particle that follows the camera and
    /// a source without a place.
    Tunnel,
}

/// [`create_one_shot_with`] the standard factory.
#[allow(clippy::too_many_arguments)]
pub fn create_one_shot(
    effects: &mut SpaceEffects,
    db: &EffectArchDb,
    arch: &EffectArch,
    placement: Placement,
    list: Option<&mut EffectList>,
    options: SpawnOptions,
    want_companion: bool,
    host: &dyn EffectHost,
    fx: &mut dyn FxHost,
) -> Option<Option<Companion>> {
    create_one_shot_with(
        EffectFactory::Standard,
        effects,
        db,
        arch,
        placement,
        list,
        options,
        want_companion,
        host,
        fx,
    )
}

/// `CliCreateEffectOneShotOn` and `CliCreateEffectWorldOneShotOn` with
/// `factory`: the parts made, placed and started; nothing when the
/// `[EFFECTS]` option is off, or when no part is alive after the start.
/// Otherwise the answer is the companion (with its references) when
/// `want_companion`, and the owner's list gets one too.
///
/// The sound part, for an archetype whose `snd_effect` the sounds know: the
/// factory's source, attached with `SetPose(engine_index, local)` or placed in the
/// world (slot 35 at the translation, then `SetVelocity`), set looping by
/// the archetype's flag bit 0 and started; one that does not start is
/// released.
#[allow(clippy::too_many_arguments)]
pub fn create_one_shot_with(
    factory: EffectFactory,
    effects: &mut SpaceEffects,
    db: &EffectArchDb,
    arch: &EffectArch,
    placement: Placement,
    list: Option<&mut EffectList>,
    options: SpawnOptions,
    want_companion: bool,
    host: &dyn EffectHost,
    fx: &mut dyn FxHost,
) -> Option<Option<Companion>> {
    if !options.effects {
        return None;
    }
    let mut particle = None;
    let make_particle = wants_particle(db, arch, options);
    let mut sound = arch.snd_effect.and_then(|_| match factory {
        EffectFactory::Standard => fx.create_source_3d(),
        EffectFactory::Tunnel => fx.create_source_2d(),
    });
    // The factory's slot 2 for `lgt_radius` above 0, placed as the
    // particle is: at the instance (`CliExplosionAttachLocalXform`) or in
    // the world with the velocity (`GameLightSetFreeMotionOffset`).
    let mut light = (arch.lgt_radius > 0.0).then(|| effects.game_lights.create());
    if let Some(l) = light {
        match placement {
            Placement::Attached {
                engine_index,
                local,
                ..
            } => effects
                .game_lights
                .attach_local(l, engine_index, local, host),
            Placement::World { local, velocity } => {
                effects
                    .game_lights
                    .place_world(l, local, velocity.to_words());
            }
        }
    }
    if let Some(s) = sound {
        match placement {
            Placement::Attached {
                engine_index,
                local,
                ..
            } => {
                let attach = u32::try_from(engine_index)
                    .ok()
                    .map(neuron_core::scene::InstanceId::from_index);
                fx.set_pose(s, attach, &local.to_words());
            }
            Placement::World { local, velocity } => {
                fx.set_world_position(s, local.translation.to_words());
                fx.set_velocity(s, velocity.to_words());
            }
        }
    }
    if make_particle {
        let mut effect = match factory {
            EffectFactory::Standard => ParticleEffect::new(0),
            EffectFactory::Tunnel => ParticleEffect::new_tunnel(),
        };
        match placement {
            Placement::Attached {
                owner,
                engine_index,
                local,
            } => effect.base.attach(owner, engine_index, local),
            Placement::World { local, velocity } => {
                effect.base.local = local;
                effect.base.velocity = velocity;
            }
        }
        let id = effects.particles.insert(effect);
        let started = {
            let SpaceEffects {
                particles,
                types,
                walk,
                beam_texture,
                ..
            } = &mut *effects;
            let frame = walk_frame(
                types,
                *walk,
                beam_texture.is_some(),
                options.particles,
                host,
            );
            let parch = particle_arch(db, arch);
            start_particle(particles, id, Some(&parch), &frame, fx, |p| p)
        };
        if started {
            particle = Some(id);
        } else {
            effects.particles.release(id, fx);
        }
    }
    if let Some(s) = sound {
        fx.set_looping(s, arch.flags & 1 != 0);
        if !arch.snd_effect.is_some_and(|id| fx.start(s, id, 0)) {
            fx.release(s);
            sound = None;
        }
    }
    if let (
        Some(s),
        Placement::Attached {
            owner,
            engine_index,
            ..
        },
    ) = (sound, placement)
        && let Ok(instance) = u32::try_from(engine_index)
    {
        effects.sound_frames.note(instance, owner, s);
    }
    if let Some(l) = light {
        light = start_light(effects, arch, l);
    }
    let mut local = Companion {
        arch: Some(arch.nickname_id),
        sound,
        particle,
        beam: None,
        light,
    };
    if !local.alive(effects, fx) {
        local.clear(effects, fx);
        return None;
    }
    let out = want_companion.then(|| local.copy(effects, fx));
    if let Some(list) = list {
        list.insert(&local, effects, fx);
    }
    local.clear(effects, fx);
    Some(out)
}

/// The spawn's light started: a point light (type 1 with bit 0) of the
/// archetype's colour and radius, enabled, with the `lgt_effect` animation
/// bound (`lgt_range_scale` its intensity scale, `lgt_time_scale` its time
/// scale) when the animations have it; `None` when it does not enable.
fn start_light(
    effects: &mut SpaceEffects,
    arch: &EffectArch,
    l: GameLightId,
) -> Option<GameLightId> {
    if let Some(g) = effects.game_lights.get_mut(l) {
        g.light.set_type(1, true);
        let [r, g_, b, _] = arch.lgt_color;
        g.light.set_color_bytes([r, g_, b]);
        g.light.set_radius(arch.lgt_radius);
    }
    if !effects.game_lights.enable(l) {
        effects.game_lights.release(l);
        return None;
    }
    if !arch.lgt_effect.is_empty()
        && let Some(anims) = effects.light_anims.clone()
        && let Some(index) = anims.find(&arch.lgt_effect)
    {
        effects.game_lights.attach_anim(
            l,
            &anims.anims[index],
            arch.lgt_range_scale,
            arch.lgt_time_scale,
            0.0,
        );
    }
    Some(l)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx_host::no_fx;
    use neuron_client::render::effects::host::NoParticles;

    fn db() -> (EffectArchDb, EffectArch) {
        let text = b"[VisEffect]\nnickname = gun_ale\neffect_crc = 1234\nparticlefx = fx\\gun.ale\n\
                     [Effect]\nnickname = gun_fx\neffect_type = EFT_WEAPON_PROJ\nvis_effect = gun_ale\n";
        let mut reader = neuron_core::ini::IniReader::new();
        assert!(reader.open_memory(text));
        let mut db = EffectArchDb::default();
        db.read(
            &mut reader,
            &|_| false,
            &mut game_sim::data::string_cache::StringCache::new(),
        );
        let arch = db.effects.values().next().cloned().expect("the effect");
        (db, arch)
    }

    /// Every watched object lives, every instance at the origin.
    struct Alive;
    impl EffectHost for Alive {
        fn instance_transform(&self, _instance: i32) -> Transform {
            Transform::IDENTITY
        }
        fn instance_velocity(&self, _instance: i32) -> Option<Vector> {
            None
        }
        fn watched(&self, _watch: u32) -> bool {
            true
        }
    }

    const ON: SpawnOptions = SpawnOptions {
        effects: true,
        particles: true,
    };

    #[test]
    fn a_spawn_makes_a_linked_particle_its_list_and_companion_hold() {
        let (db, arch) = db();
        let mut effects = SpaceEffects::default();
        let mut list = EffectList::default();
        let placement = Placement::Attached {
            owner: Some(7),
            engine_index: 3,
            local: Transform::IDENTITY,
        };
        let out = create_one_shot(
            &mut effects,
            &db,
            &arch,
            placement,
            Some(&mut list),
            ON,
            true,
            &Alive,
            &mut no_fx(),
        )
        .expect("made");
        let companion = out.expect("the companion");
        let id = companion.particle.expect("a particle");
        let p = effects.particles.get(id).expect("live");
        // The bucket's link, the list's node and the companion.
        assert_eq!(p.base.ref_count, 3);
        assert!(p.base.linked);
        assert_eq!(p.base.watch, Some(7));
        assert_eq!(list.nodes.len(), 1);
        assert_eq!(list.nodes[0].particle, Some(id));
    }

    /// `CliCreateEffectWorldOneShot`: the particle takes the velocity
    /// (`Pad4C`), by which the walk moves it.
    #[test]
    fn a_particle_in_the_world_takes_the_velocity() {
        let (db, arch) = db();
        let mut effects = SpaceEffects::default();
        let placement = Placement::World {
            local: Transform::new(
                neuron_core::math::Matrix::IDENTITY,
                Vector::new(5.0, 6.0, 7.0),
            ),
            velocity: Vector::new(0.0, 14.0, -2.0),
        };
        let companion = create_one_shot(
            &mut effects,
            &db,
            &arch,
            placement,
            None,
            ON,
            true,
            &Alive,
            &mut no_fx(),
        )
        .expect("made")
        .expect("the companion");
        let base = &effects
            .particles
            .get(companion.particle.expect("a particle"))
            .expect("live")
            .base;
        assert_eq!(base.instance, -1);
        assert_eq!(base.local.translation, Vector::new(5.0, 6.0, 7.0));
        assert_eq!(base.velocity, Vector::new(0.0, 14.0, -2.0));
    }

    /// D1729's rocks: a particle on an instance with no watched object is
    /// removed without `EffectFreezeToWorld`'s panic once detached
    /// (port-neb1's run 50182687549 panicked at the first re-placement).
    #[test]
    fn an_unwatched_particle_is_removed_once_detached() {
        struct Gone;
        impl EffectHost for Gone {
            fn instance_transform(&self, _instance: i32) -> Transform {
                Transform::IDENTITY
            }
            fn instance_velocity(&self, _instance: i32) -> Option<Vector> {
                None
            }
            fn watched(&self, _watch: u32) -> bool {
                false
            }
        }
        let (db, arch) = db();
        let mut effects = SpaceEffects::default();
        let mut list = EffectList::default();
        let placement = Placement::Attached {
            owner: None,
            engine_index: 3,
            local: Transform::IDENTITY,
        };
        let mut companion = create_one_shot(
            &mut effects,
            &db,
            &arch,
            placement,
            Some(&mut list),
            ON,
            true,
            &Gone,
            &mut no_fx(),
        )
        .expect("made")
        .expect("the companion");
        let id = companion.particle.expect("a particle");
        assert_eq!(effects.particles.get(id).expect("live").base.instance, 3);
        list.detach_unwatched(&mut effects);
        assert_eq!(effects.particles.get(id).expect("live").base.instance, -1);
        assert!(list.remove(&mut companion, &mut effects, &Gone, &mut no_fx()));
    }

    /// Without the detach, the kill's freeze finds no object (D1404).
    #[test]
    #[should_panic(expected = "EffectFreezeToWorld")]
    fn an_unwatched_particle_on_an_instance_cannot_be_frozen() {
        struct Gone;
        impl EffectHost for Gone {
            fn instance_transform(&self, _instance: i32) -> Transform {
                Transform::IDENTITY
            }
            fn instance_velocity(&self, _instance: i32) -> Option<Vector> {
                None
            }
            fn watched(&self, _watch: u32) -> bool {
                false
            }
        }
        let (db, arch) = db();
        let mut effects = SpaceEffects::default();
        let mut list = EffectList::default();
        let placement = Placement::Attached {
            owner: None,
            engine_index: 3,
            local: Transform::IDENTITY,
        };
        let mut companion = create_one_shot(
            &mut effects,
            &db,
            &arch,
            placement,
            Some(&mut list),
            ON,
            true,
            &Gone,
            &mut no_fx(),
        )
        .expect("made")
        .expect("the companion");
        let _ = list.remove(&mut companion, &mut effects, &Gone, &mut no_fx());
    }

    /// A light-only archetype: radius 40, orange, with `lgt_effect` when
    /// `anim`.
    fn light_arch(anim: bool) -> EffectArch {
        EffectArch {
            nickname_id: 9,
            lgt_radius: 40.0,
            lgt_color: [255, 128, 0, 255],
            lgt_effect: if anim { b"flash".to_vec() } else { Vec::new() },
            ..EffectArch::default()
        }
    }

    fn light_effects() -> SpaceEffects {
        SpaceEffects {
            light_anims: Some(std::rc::Rc::new(crate::game_light::LightAnimDb::load(
            b"lightanim.ini",
            b"[LightAnim]\nname = flash\nframe = 0, 255, 255, 255, 1\nframe = 1, 0, 0, 0, 0.5\n"
                .to_vec(),
        ))),
            ..SpaceEffects::default()
        }
    }

    #[test]
    fn a_steady_light_lives_in_its_companion_and_the_list_puts_it_out() {
        let (db, _) = db();
        let arch = light_arch(false);
        let mut effects = light_effects();
        let mut list = EffectList::default();
        let mut local = Transform::IDENTITY;
        local.translation = Vector::new(1.0, 2.0, 3.0);
        let placement = Placement::Attached {
            owner: Some(7),
            engine_index: 3,
            local,
        };
        let companion = create_one_shot(
            &mut effects,
            &db,
            &arch,
            placement,
            Some(&mut list),
            ON,
            true,
            &Alive,
            &mut no_fx(),
        )
        .expect("made")
        .expect("the companion");
        let id = companion.light.expect("a light");
        let light = effects.game_lights.get(id).expect("live");
        // The list's, the node's and the companion's references.
        assert_eq!(light.refs, 3);
        assert!(light.light.enabled());
        assert_eq!(light.light.position, [1.0, 2.0, 3.0]);
        assert_eq!(light.light.d3d.range, 40.0);
        assert_eq!(light.light.d3d.diffuse[1], 128.0 / 255.0);
        assert!(companion.alive(&effects, &no_fx()));
        assert_eq!(effects.game_lights.enabled_lights().len(), 1);
        list.clear(None, &mut effects, &Alive, &mut no_fx());
        assert!(effects.game_lights.enabled_lights().is_empty());
        assert_eq!(effects.game_lights.get(id).expect("held").refs, 1);
        let mut companion = companion;
        companion.clear(&mut effects, &mut no_fx());
        assert!(effects.game_lights.is_empty());
    }

    #[test]
    fn an_animated_light_alone_makes_no_companion_but_burns_out_in_the_list() {
        let (db, _) = db();
        let arch = light_arch(true);
        let mut effects = light_effects();
        let placement = Placement::World {
            local: Transform::IDENTITY,
            velocity: Vector::new(2.0, 0.0, 0.0),
        };
        let made = create_one_shot(
            &mut effects,
            &db,
            &arch,
            placement,
            None,
            ON,
            true,
            &Alive,
            &mut no_fx(),
        );
        // An animating light does not keep the spawn alive.
        assert!(made.is_none());
        assert_eq!(effects.game_lights.enabled_lights().len(), 1);
        effects.game_lights.tick_all(0.5, &Alive);
        let lights = effects.game_lights.enabled_lights();
        assert_eq!(lights[0].position, [1.0, 0.0, 0.0]);
        // Halfway through: range 40 * 0.75.
        assert_eq!(lights[0].d3d.range, 30.0);
        effects.game_lights.tick_all(0.6, &Alive);
        assert!(effects.game_lights.is_empty());
    }

    #[test]
    fn options_and_missing_looks_make_nothing() {
        let (db, arch) = db();
        let mut effects = SpaceEffects::default();
        let world = Placement::World {
            local: Transform::IDENTITY,
            velocity: Vector::new(0.0, 0.0, 0.0),
        };
        let off = SpawnOptions {
            effects: false,
            particles: true,
        };
        assert!(
            create_one_shot(
                &mut effects,
                &db,
                &arch,
                world,
                None,
                off,
                true,
                &Alive,
                &mut no_fx(),
            )
            .is_none()
        );
        let no_particles = SpawnOptions {
            effects: true,
            particles: false,
        };
        assert!(
            create_one_shot(
                &mut effects,
                &db,
                &arch,
                world,
                None,
                no_particles,
                true,
                &Alive,
                &mut no_fx(),
            )
            .is_none(),
            "no part would live (sound and light not ported, D1406)"
        );
        let mut bare = arch.clone();
        bare.vis_effect = None;
        assert!(
            create_one_shot(
                &mut effects,
                &db,
                &bare,
                world,
                None,
                ON,
                true,
                &Alive,
                &mut no_fx(),
            )
            .is_none()
        );
        assert_eq!(effects.live(), 0, "nothing was left behind");
    }

    #[test]
    fn the_list_stops_and_releases_its_nodes() {
        let (db, arch) = db();
        let mut effects = SpaceEffects::default();
        let mut list = EffectList::default();
        let placement = Placement::Attached {
            owner: None,
            engine_index: -1,
            local: Transform::IDENTITY,
        };
        let mut companion = create_one_shot(
            &mut effects,
            &db,
            &arch,
            placement,
            Some(&mut list),
            ON,
            true,
            &Alive,
            &mut no_fx(),
        )
        .flatten()
        .expect("the companion");
        let id = companion.particle.expect("a particle");
        assert!(list.remove(&mut companion, &mut effects, &Alive, &mut no_fx()));
        assert_eq!(companion, Companion::default());
        // Killed (dead, frozen); only the bucket's link holds it now.
        let p = effects.particles.get(id).expect("still linked");
        assert_eq!(p.base.ref_count, 1);
        list.clear(None, &mut effects, &Alive, &mut no_fx());
        assert!(list.nodes.is_empty());
    }
    #[test]
    fn a_detached_part_hands_its_live_effects_to_the_new_owner() {
        let (db, arch) = db();
        let mut effects = SpaceEffects::default();
        let mut list = EffectList::default();
        let make = |effects: &mut SpaceEffects, list: &mut EffectList, instance: i32| {
            create_one_shot(
                effects,
                &db,
                &arch,
                Placement::Attached {
                    owner: Some(1),
                    engine_index: instance,
                    local: Transform::IDENTITY,
                },
                Some(list),
                ON,
                false,
                &Alive,
                &mut no_fx(),
            )
            .expect("made");
        };
        // Instance 5 is the part, 6 its child, 9 elsewhere.
        make(&mut effects, &mut list, 5);
        make(&mut effects, &mut list, 6);
        make(&mut effects, &mut list, 9);
        let under = |part: i32, i: i32| part == 5 && (i == 5 || i == 6);
        let mut debris = EffectList::default();
        list.detach_part(
            5,
            Some(NewOwner {
                list: &mut debris,
                watch: 42,
            }),
            &under,
            &mut effects,
            &Alive,
            &mut no_fx(),
        );
        assert_eq!(list.nodes.len(), 1, "the effect elsewhere stays");
        assert_eq!(debris.nodes.len(), 2);
        for n in &debris.nodes {
            let p = effects
                .particles
                .get(n.particle.expect("particle"))
                .expect("live");
            assert_eq!(p.base.watch, Some(42));
            // The bucket's link and the new node.
            assert_eq!(p.base.ref_count, 2);
        }
        // Without a new owner the part's effects are stopped and released.
        let mut other = EffectList::default();
        make(&mut effects, &mut other, 5);
        other.detach_part(5, None, &under, &mut effects, &Alive, &mut no_fx());
        assert!(other.nodes.is_empty());
    }

    #[test]
    fn a_beam_companion_holds_and_releases_its_beam() {
        use neuron_client::render::effects::beam::{BEAM_EFFECT_TYPE, BeamEffect};
        let mut effects = SpaceEffects::default();
        let id = effects.beams.insert(BeamEffect::new(BEAM_EFFECT_TYPE));
        let companion = Companion {
            arch: Some(1),
            sound: None,
            particle: None,
            beam: Some(id),
            light: None,
        };
        assert!(companion.alive(&effects, &no_fx()));
        let mut copy = companion.copy(&mut effects, &mut no_fx());
        assert_eq!(effects.beams.get(id).map(|b| b.base.ref_count), Some(2));
        copy.arm_stop(&mut effects, &Alive, &mut no_fx());
        copy.clear(&mut effects, &mut no_fx());
        assert_eq!(copy, Companion::default());
        // The caller's reference and the kill's link remain.
        assert!(effects.beams.get(id).is_some());
    }

    use crate::fx_host::RecordingSounds as Sounds;

    fn sound_arch(looping: bool) -> EffectArch {
        EffectArch {
            nickname_id: 9,
            snd_effect: Some(neuron_core::id::create_id(b"boom_snd")),
            flags: u8::from(looping),
            ..EffectArch::default()
        }
    }

    fn hosts(known: bool) -> crate::fx_host::Hosts<NoParticles, Sounds> {
        crate::fx_host::Hosts {
            particles: NoParticles,
            sounds: Sounds {
                known: if known {
                    vec![neuron_core::id::create_id(b"boom_snd")]
                } else {
                    Vec::new()
                },
                ..Sounds::default()
            },
        }
    }

    const OPTIONS: SpawnOptions = SpawnOptions {
        effects: true,
        particles: true,
    };

    #[test]
    fn an_attached_sound_lives_in_the_companion_and_the_list() {
        let db = EffectArchDb::default();
        let arch = sound_arch(true);
        let mut effects = SpaceEffects::default();
        let mut fx = hosts(true);
        let mut list = EffectList::default();
        let local = Transform::new(
            neuron_core::math::Matrix::IDENTITY,
            Vector::new(1.0, 2.0, 3.0),
        );
        let companion = create_one_shot(
            &mut effects,
            &db,
            &arch,
            Placement::Attached {
                owner: Some(4),
                engine_index: 6,
                local,
            },
            Some(&mut list),
            OPTIONS,
            true,
            &Alive,
            &mut fx,
        )
        .expect("a sound-only spawn lives")
        .expect("the companion");
        assert!(companion.sound.is_some(), "the sound part");
        assert_eq!(companion.particle, None);
        assert_eq!(
            effects.sound_frames.attached.get(&6),
            Some(&(Some(4), vec![SourceKey(0)])),
            "instance 6 is followed"
        );
        // The spawn's own reference went; the companion's and the list's
        // remain. Looping by the flag, attached to instance 6.
        assert_eq!(fx.sounds.sources[0], (2, 6, true, true));
        assert_eq!(
            fx.sounds.calls,
            ["pose 0 6 [1.0, 2.0, 3.0]", "start 0 0xa2cb7c4a 0"]
        );
        assert_eq!(list.nodes.len(), 1);
        assert!(companion.alive(&effects, &fx));

        // Detaching part 6's subtree from the list finds the node by the
        // sound's attach handle; without a new owner it is stopped.
        list.detach_part(6, None, &|p, i| p == i, &mut effects, &Alive, &mut fx);
        assert!(list.nodes.is_empty());
        assert_eq!(
            fx.sounds.calls[2..],
            ["pose 0 -1 [0.0, 0.0, 0.0]", "stop 0"]
        );
        assert_eq!(fx.sounds.sources[0].0, 1, "the companion's reference");
        assert!(!companion.alive(&effects, &fx));
        let mut companion = companion;
        companion.clear(&mut effects, &mut fx);
        assert_eq!(fx.sounds.sources[0].0, 0);
        assert_eq!(companion, Companion::default());
    }

    #[test]
    fn a_group_gone_in_place_stops_the_effects_on_its_parts_only() {
        let db = EffectArchDb::default();
        let arch = sound_arch(true);
        let mut effects = SpaceEffects::default();
        let mut fx = hosts(true);
        let mut list = EffectList::default();
        let local = Transform::new(
            neuron_core::math::Matrix::IDENTITY,
            Vector::new(1.0, 2.0, 3.0),
        );
        for engine_index in [6, 9] {
            let _ = create_one_shot(
                &mut effects,
                &db,
                &arch,
                Placement::Attached {
                    owner: Some(4),
                    engine_index,
                    local,
                },
                Some(&mut list),
                OPTIONS,
                true,
                &Alive,
                &mut fx,
            );
        }
        assert_eq!(list.nodes.len(), 2);
        // `notify(8)` for a group of parts 6 and 7: the node on 6 is
        // stopped and released, the one on 9 stays.
        let parts = [(6, Transform::IDENTITY), (7, Transform::IDENTITY)];
        list.stop_on_parts(&parts, &mut effects, &Alive, &mut fx);
        assert_eq!(list.nodes.len(), 1);
        let left = list.nodes[0].sound.map(|s| fx.attach_handle(s));
        assert_eq!(left, Some(9));
        assert!(
            fx.sounds.calls.iter().any(|c| c == "stop 0"),
            "{:?}",
            fx.sounds.calls
        );
    }

    #[test]
    fn an_attached_sound_follows_its_instance_while_it_plays() {
        let db = EffectArchDb::default();
        let arch = sound_arch(false);
        let mut effects = SpaceEffects::default();
        let mut fx = hosts(true);
        let place = Placement::Attached {
            owner: Some(4),
            engine_index: 6,
            local: Transform::IDENTITY,
        };
        let companion = create_one_shot(
            &mut effects,
            &db,
            &arch,
            place,
            None,
            OPTIONS,
            true,
            &Alive,
            &mut fx,
        )
        .flatten()
        .expect("the companion");
        fx.sounds.calls.clear();
        let frame = |i: u32, owner: Option<u32>| {
            assert_eq!((i, owner), (6, Some(4)));
            Some((
                [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 8.0, 0.0, 0.0],
                [0.0, 0.0, 2.0],
            ))
        };
        effects.sound_frames.update(&mut fx, &frame);
        assert_eq!(fx.sounds.calls, ["frame 6 Some((8.0, 2.0))"]);
        // The owner gone: the instance is forgotten.
        effects.sound_frames.update(&mut fx, &|_, _| None);
        assert_eq!(fx.sounds.calls[1], "frame 6 None");
        assert!(effects.sound_frames.attached.is_empty());
        // Noted again, then stopped: no source plays, it is forgotten.
        effects
            .sound_frames
            .note(6, Some(4), companion.sound.expect("the sound"));
        companion.arm_stop(&mut effects, &Alive, &mut fx);
        effects.sound_frames.update(&mut fx, &frame);
        assert_eq!(
            fx.sounds.calls.last().map(String::as_str),
            Some("frame 6 None")
        );
        assert!(effects.sound_frames.attached.is_empty());
    }

    #[test]
    fn a_gone_objects_effect_list_is_cleared() {
        let db = EffectArchDb::default();
        let arch = sound_arch(true);
        let mut effects = SpaceEffects::default();
        let mut fx = hosts(true);
        let place = Placement::Attached {
            owner: Some(4),
            engine_index: 6,
            local: Transform::IDENTITY,
        };
        let made = effects.with_object_list(4, |effects, list| {
            create_one_shot(
                effects,
                &db,
                &arch,
                place,
                Some(list),
                OPTIONS,
                false,
                &Alive,
                &mut fx,
            )
        });
        assert_eq!(made, Some(None));
        assert_eq!(effects.object_lists.get(&4).map(|l| l.nodes.len()), Some(1));
        // The list's reference keeps the looping sound.
        assert_eq!(fx.sounds.sources[0].0, 1);
        // A live object keeps its list.
        effects.prune_object_lists(&|w| w == 4, &Alive, &mut fx);
        assert!(effects.object_lists.contains_key(&4));
        // Once it is gone the list is cleared: the sound stopped and released.
        effects.prune_object_lists(&|_| false, &Alive, &mut fx);
        assert!(effects.object_lists.is_empty());
        assert_eq!(fx.sounds.sources[0].0, 0);
        assert!(fx.sounds.calls.contains(&"stop 0".to_string()));
    }

    #[test]
    fn a_world_sound_takes_the_position_and_velocity() {
        let db = EffectArchDb::default();
        let arch = sound_arch(false);
        let mut effects = SpaceEffects::default();
        let mut fx = hosts(true);
        let made = create_one_shot(
            &mut effects,
            &db,
            &arch,
            Placement::World {
                local: Transform::new(
                    neuron_core::math::Matrix::IDENTITY,
                    Vector::new(5.0, 6.0, 7.0),
                ),
                velocity: Vector::new(0.0, 0.0, -9.0),
            },
            None,
            OPTIONS,
            false,
            &Alive,
            &mut fx,
        );
        assert_eq!(made, Some(None), "made, no companion asked for");
        assert_eq!(
            fx.sounds.calls,
            [
                "world 0 [5.0, 6.0, 7.0]",
                "velocity 0 [0.0, 0.0, -9.0]",
                "start 0 0xa2cb7c4a 0"
            ]
        );
        // Not looping; the spawn's reference released, nothing holds it.
        assert_eq!(fx.sounds.sources[0], (0, -1, true, false));
    }

    #[test]
    fn a_sound_that_does_not_start_is_released() {
        let db = EffectArchDb::default();
        let arch = sound_arch(false);
        let mut effects = SpaceEffects::default();
        let mut fx = hosts(false);
        let made = create_one_shot(
            &mut effects,
            &db,
            &arch,
            Placement::World {
                local: Transform::IDENTITY,
                velocity: Vector::ZERO,
            },
            None,
            OPTIONS,
            true,
            &Alive,
            &mut fx,
        );
        assert_eq!(made, None, "no part lives");
        assert_eq!(fx.sounds.sources[0].0, 0);
        // The effects option off makes no source at all.
        let mut fx = hosts(true);
        let off = SpawnOptions {
            effects: false,
            particles: true,
        };
        let placement = Placement::World {
            local: Transform::IDENTITY,
            velocity: Vector::ZERO,
        };
        let made = create_one_shot(
            &mut effects,
            &db,
            &arch,
            placement,
            None,
            off,
            true,
            &Alive,
            &mut fx,
        );
        assert_eq!(made, None);
        assert!(fx.sounds.sources.is_empty());
    }

    #[test]
    fn a_beam_weapon_starts_its_beam_with_the_speed_and_keeps_it_on_failure() {
        let text = b"[BeamSpear]\nnickname = spear\n\
                     [Effect]\nnickname = laser_fx\neffect_type = EFT_WEAPON_PROJ\nvis_beam = spear\n";
        let mut reader = neuron_core::ini::IniReader::new();
        assert!(reader.open_memory(text));
        let mut db = EffectArchDb::default();
        db.read(
            &mut reader,
            &|_| false,
            &mut game_sim::data::string_cache::StringCache::new(),
        );
        let arch = db.effects.values().next().cloned().expect("the effect");
        let place = BeamActivation {
            owner: 7,
            engine_index: 3,
            look: None,
            speed: 950.0,
        };
        let mut effects = SpaceEffects {
            beam_texture: Some(1),
            ..SpaceEffects::default()
        };
        let mut list = EffectList::default();
        let out = activate_beam(
            &mut effects,
            &db,
            &arch,
            place,
            &mut list,
            &Alive,
            &mut no_fx(),
        );
        let id = out.companion.beam.expect("started");
        assert_eq!(out.beam_alloc, Some(id));
        let b = effects.beams.get(id).expect("live");
        // BeamAlloc, the companion, the bucket's link and the list's node.
        assert_eq!(b.base.ref_count, 4);
        assert_eq!(b.base.watch, Some(7));
        // Every shape float defaults to 1.0: (1 + 1 + 7.5) / 950.
        assert_eq!(b.state.progress_denom, (9.5f64 / 950.0) as f32);
        assert_eq!(list.nodes[0].beam, Some(id));

        // Without the beam texture the start fails: the companion lets go,
        // BeamAlloc and the link keep it.
        let mut effects = SpaceEffects::default();
        let mut list = EffectList::default();
        let out = activate_beam(
            &mut effects,
            &db,
            &arch,
            place,
            &mut list,
            &Alive,
            &mut no_fx(),
        );
        assert_eq!(out.companion.beam, None);
        let id = out.beam_alloc.expect("made");
        assert_eq!(effects.beams.get(id).map(|b| b.base.ref_count), Some(2));
        assert_eq!(list.nodes[0].beam, None);
    }

    #[test]
    fn a_muzzle_flash_replaces_the_previous_one() {
        let (db, arch) = db();
        let mut effects = SpaceEffects::default();
        let mut muzzle = None;
        let barrel = Barrel {
            engine_index: 4,
            local: Transform::IDENTITY,
        };
        let fire = |effects: &mut SpaceEffects, muzzle: &mut Option<EffectId>, b: Barrel| {
            play_muzzle_flash(
                effects,
                &db,
                muzzle,
                true,
                Some(&arch),
                9,
                b,
                ON,
                &Alive,
                &mut no_fx(),
            );
        };
        fire(&mut effects, &mut muzzle, barrel);
        let first = muzzle.expect("the flash");
        let p = effects.particles.get(first).expect("live");
        // The launcher's reference and the bucket's link.
        assert_eq!(p.base.ref_count, 2);
        assert_eq!((p.base.watch, p.base.instance), (Some(9), 4));
        fire(&mut effects, &mut muzzle, barrel);
        let second = muzzle.expect("the next flash");
        assert_ne!(first, second);
        // The first was killed and let go: only its link holds it, dead.
        if let Some(p) = effects.particles.get(first) {
            assert_eq!(p.base.ref_count, 1);
            assert!(p.base.dead());
        }
        // A barrel without a part ends after the previous flash goes.
        fire(
            &mut effects,
            &mut muzzle,
            Barrel {
                engine_index: -1,
                local: Transform::IDENTITY,
            },
        );
        assert_eq!(muzzle, None);
    }
}
