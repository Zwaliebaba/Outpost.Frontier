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
//! The particle part is ported. The sound and light parts are not yet: a
//! spawn whose only parts would be those makes nothing (D1406).

use neuron_client::render::effects::host::{ParticleHost, ParticleVis};
use neuron_client::render::effects::particle::{ParticleArch, ParticleEffect, start_particle};
use neuron_client::render::effects::set::EffectId;
use neuron_core::math::{Transform, Vector};

use crate::effect_arch::{EffectArch, EffectArchDb, VisEffectArch};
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
    /// +0x08 the particle effect.
    pub particle: Option<EffectId>,
}

impl Companion {
    /// `CreateEffectCompanionAlive`: a particle that is not dead (the sound
    /// and light parts are not ported, D1406).
    #[must_use]
    pub fn alive(&self, effects: &SpaceEffects) -> bool {
        self.particle
            .and_then(|id| effects.particles.get(id))
            .is_some_and(|p| p.base.flags & 2 == 0)
    }

    /// A copy with its own references (`CliEffectListCopyPayload`).
    #[must_use]
    pub fn copy(&self, effects: &mut SpaceEffects) -> Self {
        if let Some(id) = self.particle {
            effects.particles.add_ref(id);
        }
        *self
    }

    /// `CliEffectCompanionArmStop`: the particle killed (its slot 1).
    pub fn arm_stop(&self, effects: &mut SpaceEffects, fx: &mut dyn ParticleHost) {
        if let Some(id) = self.particle {
            let SpaceEffects {
                particles,
                types,
                walk,
                beam_texture,
                ..
            } = effects;
            let frame = walk_frame(types, *walk, beam_texture.is_some(), true);
            particles.kill(id, &frame, fx);
        }
    }

    /// `CliEffectCompanionClear`: each reference released, the companion
    /// emptied.
    pub fn clear(&mut self, effects: &mut SpaceEffects, fx: &mut dyn ParticleHost) {
        if let Some(id) = self.particle.take() {
            effects.particles.release(id, fx);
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
    pub fn insert(&mut self, companion: &Companion, effects: &mut SpaceEffects) {
        let copy = companion.copy(effects);
        self.nodes.push(copy);
    }

    /// `CliEffectListRemove`: the first node holding the same parts has its
    /// references released (the node itself stays, emptied), then
    /// `companion` is stopped and cleared. False when no node matches.
    pub fn remove(
        &mut self,
        companion: &mut Companion,
        effects: &mut SpaceEffects,
        fx: &mut dyn ParticleHost,
    ) -> bool {
        let Some(node) = self
            .nodes
            .iter_mut()
            .find(|n| n.particle == companion.particle)
        else {
            return false;
        };
        node.clear(effects, fx);
        companion.arm_stop(effects, fx);
        companion.clear(effects, fx);
        true
    }

    /// `CliEffectListClear`: every node whose archetype is `filter` (every
    /// node without one) stopped and cleared, then every node erased.
    pub fn clear(
        &mut self,
        filter: Option<u32>,
        effects: &mut SpaceEffects,
        fx: &mut dyn ParticleHost,
    ) {
        for node in &mut self.nodes {
            if filter.is_some() && (node.arch.is_none() || node.arch != filter) {
                continue;
            }
            node.arm_stop(effects, fx);
            node.clear(effects, fx);
        }
        for mut node in std::mem::take(&mut self.nodes) {
            node.clear(effects, fx);
        }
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

/// Where a spawn's particle goes.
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
    /// velocity for its sound.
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
#[allow(clippy::too_many_arguments)]
pub fn create_one_shot(
    effects: &mut SpaceEffects,
    db: &EffectArchDb,
    arch: &EffectArch,
    placement: Placement,
    list: Option<&mut EffectList>,
    options: SpawnOptions,
    want_companion: bool,
    fx: &mut dyn ParticleHost,
) -> Option<Option<Companion>> {
    if !options.effects {
        return None;
    }
    let mut particle = None;
    if wants_particle(db, arch, options) {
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
            let frame = walk_frame(types, *walk, beam_texture.is_some(), options.particles);
            let parch = particle_arch(db, arch);
            start_particle(particles, id, Some(&parch), &frame, fx, |p| p)
        };
        if started {
            particle = Some(id);
        } else {
            effects.particles.release(id, fx);
        }
    }
    let mut local = Companion {
        arch: Some(arch.nickname_id),
        particle,
    };
    if !local.alive(effects) {
        local.clear(effects, fx);
        return None;
    }
    let out = want_companion.then(|| local.copy(effects));
    if let Some(list) = list {
        list.insert(&local, effects);
    }
    local.clear(effects, fx);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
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
            &mut NoParticles,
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
                &mut NoParticles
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
                &mut NoParticles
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
                &mut NoParticles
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
            &mut NoParticles,
        )
        .flatten()
        .expect("the companion");
        let id = companion.particle.expect("a particle");
        assert!(list.remove(&mut companion, &mut effects, &mut NoParticles));
        assert_eq!(companion, Companion::default());
        // Killed (dead, frozen); only the bucket's link holds it now.
        let p = effects.particles.get(id).expect("still linked");
        assert_eq!(p.base.ref_count, 1);
        list.clear(None, &mut effects, &mut NoParticles);
        assert!(list.nodes.is_empty());
    }
}
