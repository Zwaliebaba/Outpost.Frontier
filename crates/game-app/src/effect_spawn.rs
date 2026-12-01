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
//! The particle and sound parts are ported. The light part is not yet: a
//! spawn whose only part would be the light makes nothing (D1406).

use neuron_client::audio::client::SourceKey;
use neuron_client::render::effects::host::{ParticleHost, ParticleVis};
use neuron_client::render::effects::particle::{ParticleArch, ParticleEffect, start_particle};
use neuron_client::render::effects::set::{EffectHost, EffectId};
use neuron_core::math::{Transform, Vector};

use crate::audio::SoundSources;
use crate::effect_arch::{EffectArch, EffectArchDb, VisEffectArch};
use crate::fx_host::FxHost;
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
}

impl Companion {
    /// `CreateEffectCompanionAlive`: a particle that is not dead, or a
    /// sound that is playing (the light part is not ported, D1406).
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
        *self
    }

    /// `CliEffectCompanionArmStop`: the effect killed (its slot 1, a
    /// particle's or a beam's), and the sound detached
    /// (`SetPose(-1, identity)`) and stopped.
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
    /// attached to no instance (-1), stays. (The light part is not ported,
    /// D1406.)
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
fn particle_vis(vis: &VisEffectArch) -> ParticleVis {
    ParticleVis {
        nickname: vis.nickname.clone(),
        effect_crc: vis.effect_crc,
        particlefx: vis.particlefx.clone(),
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
    /// velocity for its sound (and, in the reference, its particle's
    /// `Pad4C`, which nothing ported reads).
    World {
        /// The world transform.
        local: Transform,
        /// The sound's velocity.
        velocity: Vector,
    },
}

/// `CliCreateEffectOneShotOn` and `CliCreateEffectWorldOneShotOn` with the
/// standard factory: the parts made, placed and started; nothing when the
/// `[EFFECTS]` option is off, or when no part is alive after the start.
/// Otherwise the answer is the companion (with its references) when
/// `want_companion`, and the owner's list gets one too.
///
/// The sound part, for an archetype whose `snd_effect` the sounds know: a
/// 3D source, attached with `SetPose(engine_index, local)` or placed in the
/// world (slot 35 at the translation, then `SetVelocity`), set looping by
/// the archetype's flag bit 0 and started; one that does not start is
/// released.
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
    if !options.effects {
        return None;
    }
    let mut particle = None;
    let make_particle = wants_particle(db, arch, options);
    let mut sound = arch.snd_effect.and_then(|_| fx.create_source_3d());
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
        let mut effect = ParticleEffect::new(0);
        match placement {
            Placement::Attached {
                owner,
                engine_index,
                local,
            } => effect.base.attach(owner, engine_index, local),
            Placement::World { local, .. } => effect.base.local = local,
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
    let mut local = Companion {
        arch: Some(arch.nickname_id),
        sound,
        particle,
        beam: None,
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

    /// Sound sources that keep what they are told.
    #[derive(Default)]
    struct Sounds {
        /// Each source's references, attach, playing state and looping.
        sources: Vec<(i32, i32, bool, bool)>,
        /// The sounds that start (by id).
        known: Vec<u32>,
        calls: Vec<String>,
    }

    impl SoundSources for Sounds {
        fn create_source_3d(&mut self) -> Option<SourceKey> {
            self.sources.push((1, -1, false, false));
            Some(SourceKey(
                u32::try_from(self.sources.len() - 1).expect("few"),
            ))
        }
        fn set_pose(
            &mut self,
            s: SourceKey,
            attach: Option<neuron_core::scene::InstanceId>,
            local: &[f32; 12],
        ) {
            let attach = attach.map_or(-1, |i| i32::try_from(i.index()).expect("small"));
            self.sources[s.0 as usize].1 = attach;
            self.calls
                .push(format!("pose {} {attach} {:?}", s.0, &local[9..]));
        }
        fn set_world_position(&mut self, s: SourceKey, world: [f32; 3]) {
            self.calls.push(format!("world {} {world:?}", s.0));
        }
        fn set_velocity(&mut self, s: SourceKey, velocity: [f32; 3]) {
            self.calls.push(format!("velocity {} {velocity:?}", s.0));
        }
        fn set_looping(&mut self, s: SourceKey, looping: bool) {
            self.sources[s.0 as usize].3 = looping;
        }
        fn start(&mut self, s: SourceKey, id: u32, extra: i32) -> bool {
            assert_eq!(extra, 0);
            let ok = self.known.contains(&id);
            self.sources[s.0 as usize].2 = ok;
            ok
        }
        fn is_active(&self, s: SourceKey) -> bool {
            let (refs, _, playing, _) = self.sources[s.0 as usize];
            refs > 0 && playing
        }
        fn stop(&mut self, s: SourceKey) {
            self.sources[s.0 as usize].2 = false;
            self.calls.push(format!("stop {}", s.0));
        }
        fn add_ref(&mut self, s: SourceKey) {
            self.sources[s.0 as usize].0 += 1;
        }
        fn set_instance_frame(
            &mut self,
            instance: neuron_core::scene::InstanceId,
            frame: Option<([f32; 12], [f32; 3])>,
        ) {
            self.calls.push(format!(
                "frame {} {:?}",
                instance.index(),
                frame.map(|(t, v)| (t[9], v[2]))
            ));
        }
        fn release(&mut self, s: SourceKey) -> i32 {
            self.sources[s.0 as usize].0 -= 1;
            self.sources[s.0 as usize].0
        }
        fn attach_handle(&self, s: SourceKey) -> i32 {
            self.sources[s.0 as usize].1
        }
    }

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
        assert_eq!(fx.sounds.calls, ["pose 0 6 [1.0, 2.0, 3.0]"]);
        assert_eq!(list.nodes.len(), 1);
        assert!(companion.alive(&effects, &fx));

        // Detaching part 6's subtree from the list finds the node by the
        // sound's attach handle; without a new owner it is stopped.
        list.detach_part(6, None, &|p, i| p == i, &mut effects, &Alive, &mut fx);
        assert!(list.nodes.is_empty());
        assert_eq!(
            fx.sounds.calls[1..],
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
            ["world 0 [5.0, 6.0, 7.0]", "velocity 0 [0.0, 0.0, -9.0]"]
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
