//! The client's own projectiles (decision O61, owner 2026-11-30): the beam
//! weapons' bolts the client fires itself (`CliLauncherFireProjectiles`,
//! `cli_projectile_fx.cpp`; work package P5.6), which the server never
//! sees. They live in this store, registered in [`ClientObjects`] without a
//! world handle, and move and age with game-sim's ported `CProjectile` and
//! `CBeam` code ([`BeamData`]); the shared world stays untouched, and
//! multiplayer reuses the store.

use game_sim::object::projectile::{BeamData, Projectile, itoa_radix24};
use neuron_client::render::effects::host::ParticleHost;
use neuron_client::render::effects::set::EffectHost;
use neuron_core::math::{Matrix, Vector};

use crate::effect_arch::{EffectArch, EffectArchDb};
use crate::effect_spawn::{BeamActivated, BeamActivation, EffectList, activate_beam};
use crate::objects::{ClientObject, ClientObjectKind, ClientObjects, GameobjKey, ObjectView};
use crate::space_effects::SpaceEffects;

/// One barrel's launch (`ProjLaunchInfo`, from `CELauncher::ComputeLaunchInfo`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaunchInfo {
    /// The muzzle position.
    pub position: Vector,
    /// The projectile's orientation.
    pub orientation: Matrix,
    /// Its velocity.
    pub velocity: Vector,
    /// The player's own launcher looks along this barrel's velocity
    /// (`ComputeProjectilePosAndVelocity_OneBarrel`); `None` for any other
    /// launcher, which looks along `velocity` without the look flag.
    pub look: Option<Vector>,
}

/// What a launcher fires (`CELauncher` +0x4c, the projectile archetype).
#[derive(Clone, Copy, Debug)]
pub struct Munition<'a> {
    /// The munition archetype's id.
    pub archetype: u32,
    /// Its `lifetime` and `owner_safe_time`.
    pub projectile: game_sim::data::archetype::equipment::Projectile,
    /// Its client companion's `const_effect`, resolved (`None`: the name is
    /// empty and no beam is made).
    pub const_effect: Option<&'a EffectArch>,
}

/// One client bolt (`FClientBeamGameobj` over its `CBeam`).
#[derive(Clone, Debug, PartialEq)]
pub struct ClientBolt {
    /// Its registration in the client's objects.
    pub key: GameobjKey,
    /// `CBeam`'s state, moved and aged by game-sim.
    pub beam: BeamData,
    /// The world position (`CObject` +0x2c).
    pub position: Vector,
    /// The orientation.
    pub orientation: Matrix,
    /// The beam effect and its companion.
    pub fx: BeamActivated,
    /// The beam's transform relative to the bolt, as activated (the look
    /// rotation, no translation).
    pub beam_local: neuron_core::math::Transform,
    /// The bolt's effect list.
    pub effects: EffectList,
}

impl ClientBolt {
    /// The beam on the bolt. `FClientBeamGameobj` has an engine instance the
    /// beam is attached to, which the scene moves with the `CBeam`; a client
    /// bolt here has none, so the beam's transform is re-based on the bolt's
    /// pose instead (the bolt's transform times the beam's own), which is
    /// what the instance's transform would give.
    fn place_beam(&self, effects: &mut SpaceEffects) {
        let Some(b) = self.fx.beam_alloc.and_then(|id| effects.beams.get_mut(id)) else {
            return;
        };
        let pose = neuron_core::math::Transform::new(self.orientation, self.position);
        b.base.local = neuron_core::math::mul_transform(&pose, &self.beam_local);
    }
}

/// The client's bolts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientProjectiles {
    /// The live bolts, in firing order.
    pub bolts: Vec<ClientBolt>,
}

impl ClientProjectiles {
    /// `CliLauncherFireProjectiles`: per barrel a bolt (`CProjectile::init`
    /// with id 0, the owner's id, the barrel's pose and velocity), its beam
    /// activated along its look, then registered.
    #[allow(clippy::too_many_arguments)]
    pub fn fire(
        &mut self,
        barrels: &[LaunchInfo],
        munition: Munition<'_>,
        owner_id: u32,
        objects: &mut ClientObjects,
        view: &dyn ObjectView,
        effects: &mut SpaceEffects,
        db: &EffectArchDb,
        host: &dyn EffectHost,
        fx: &mut dyn ParticleHost,
    ) {
        for info in barrels {
            let beam = BeamData {
                projectile: Projectile::new(
                    owner_id,
                    munition.projectile.lifetime,
                    munition.projectile.owner_safe_time,
                ),
                munition: munition.archetype,
                collision_group: itoa_radix24(owner_id),
                velocity: info.velocity,
                ..BeamData::default()
            };
            let key = objects.register(
                ClientObject {
                    id: 0,
                    kind: ClientObjectKind::Beam,
                    archetype: munition.archetype,
                    handle: None,
                    remote_physics: false,
                },
                view,
            );
            let mut list = EffectList::default();
            let activated = munition
                .const_effect
                .map_or_else(BeamActivated::default, |arch| {
                    let (look_dir, use_look) = match info.look {
                        Some(dir) => (dir, true),
                        None => (info.velocity, false),
                    };
                    activate_beam(
                        effects,
                        db,
                        arch,
                        BeamActivation {
                            owner: 0,
                            engine_index: -1,
                            look: use_look.then_some((look_dir, info.orientation)),
                            speed: speed_of(info.velocity),
                        },
                        &mut list,
                        host,
                        fx,
                    )
                });
            let beam_local = activated
                .beam_alloc
                .and_then(|id| effects.beams.get(id))
                .map_or(neuron_core::math::Transform::IDENTITY, |b| b.base.local);
            let bolt = ClientBolt {
                key,
                beam,
                position: info.position,
                orientation: info.orientation,
                fx: activated,
                beam_local,
                effects: list,
            };
            bolt.place_beam(effects);
            self.bolts.push(bolt);
        }
    }

    /// One client step: each bolt's `CProjectile::update` (its lifetime;
    /// the collision group cleared when the owner-safe time ends) and
    /// `CBeam::move`; a bolt whose lifetime ran out leaves the client's
    /// objects, its effects stopped and released.
    pub fn tick(
        &mut self,
        dt: f32,
        objects: &mut ClientObjects,
        effects: &mut SpaceEffects,
        host: &dyn EffectHost,
        fx: &mut dyn ParticleHost,
    ) {
        for bolt in &mut self.bolts {
            if bolt.beam.projectile.update(dt) {
                bolt.beam.collision_group.clear();
            }
            bolt.beam.advance(dt, &mut bolt.position);
            bolt.place_beam(effects);
        }
        let (live, dead): (Vec<_>, Vec<_>) = std::mem::take(&mut self.bolts)
            .into_iter()
            .partition(|b| b.beam.projectile.is_alive());
        self.bolts = live;
        for mut bolt in dead {
            bolt.effects.clear(None, effects, host, fx);
            bolt.fx.companion.arm_stop(effects, host, fx);
            bolt.fx.companion.clear(effects, fx);
            if let Some(id) = bolt.fx.beam_alloc.take() {
                effects.beams.release(id, fx);
            }
            objects.unregister(bolt.key);
        }
    }
}

/// The velocity's length, as `get_velocity` then its magnitude in the
/// reference's x87 (stored once).
#[allow(clippy::cast_possible_truncation)]
fn speed_of(v: Vector) -> f32 {
    let (x, y, z) = (f64::from(v.x), f64::from(v.y), f64::from(v.z));
    ((x * x + y * y) + z * z).sqrt() as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use game_sim::data::archetype::equipment::Projectile as ProjArch;
    use neuron_client::render::effects::host::NoParticles;
    use neuron_core::math::Transform;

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

    fn munition(lifetime: f32, owner_safe_time: f32) -> ProjArch {
        ProjArch {
            lifetime,
            owner_safe_time,
            requires_ammo: false,
            force_gun_ori: false,
            loot_appearance: None,
        }
    }

    fn barrel(x: f32) -> LaunchInfo {
        LaunchInfo {
            position: Vector::new(x, 0.0, 0.0),
            orientation: Matrix::IDENTITY,
            velocity: Vector::new(0.0, 0.0, -100.0),
            look: None,
        }
    }

    #[test]
    fn bolts_fly_age_and_leave_the_client_objects() {
        let mut store = ClientProjectiles::default();
        let mut objects = ClientObjects::default();
        let mut effects = SpaceEffects::default();
        let db = EffectArchDb::default();
        store.fire(
            &[barrel(-1.0), barrel(1.0)],
            Munition {
                archetype: 77,
                projectile: munition(0.25, 0.1),
                const_effect: None,
            },
            9,
            &mut objects,
            &(),
            &mut effects,
            &db,
            &Alive,
            &mut NoParticles,
        );
        assert_eq!(store.bolts.len(), 2);
        assert_eq!(objects.len(), 2, "registered without a world handle");
        assert_eq!(store.bolts[0].beam.collision_group, itoa_radix24(9));
        store.tick(0.125, &mut objects, &mut effects, &Alive, &mut NoParticles);
        let b = &store.bolts[1];
        assert_eq!(b.position, Vector::new(1.0, 0.0, -12.5), "CBeam::move");
        assert!(
            b.beam.collision_group.is_empty(),
            "the owner-safe time ran out"
        );
        store.tick(0.125, &mut objects, &mut effects, &Alive, &mut NoParticles);
        assert_eq!(store.bolts.len(), 2, "a lifetime of exactly 0 still lives");
        store.tick(0.125, &mut objects, &mut effects, &Alive, &mut NoParticles);
        assert!(store.bolts.is_empty());
        assert!(objects.is_empty());
    }

    #[test]
    fn the_beam_rides_its_bolt_and_goes_with_it() {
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
        let mut store = ClientProjectiles::default();
        let mut objects = ClientObjects::default();
        let mut effects = SpaceEffects {
            beam_texture: Some(1),
            ..SpaceEffects::default()
        };
        store.fire(
            &[barrel(3.0)],
            Munition {
                archetype: 77,
                projectile: munition(0.2, 0.0),
                const_effect: Some(&arch),
            },
            9,
            &mut objects,
            &(),
            &mut effects,
            &db,
            &Alive,
            &mut NoParticles,
        );
        let id = store.bolts[0].fx.beam_alloc.expect("a beam");
        let at = |effects: &SpaceEffects| effects.beams.get(id).map(|b| b.base.local.translation);
        assert_eq!(at(&effects), Some(Vector::new(3.0, 0.0, 0.0)));
        store.tick(0.125, &mut objects, &mut effects, &Alive, &mut NoParticles);
        assert_eq!(at(&effects), Some(Vector::new(3.0, 0.0, -12.5)));
        store.tick(0.125, &mut objects, &mut effects, &Alive, &mut NoParticles);
        assert!(store.bolts.is_empty());
        // Killed and let go by the bolt: only the bucket's link holds it
        // while it fades (a beam's kill starts its fade, at most 0.3 s).
        let b = effects.beams.get(id).expect("fading");
        assert_eq!(b.base.ref_count, 1);
        assert!(b.state.lifetime >= 0.0, "fading");
    }
}
