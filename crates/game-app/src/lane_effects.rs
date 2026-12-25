//! The trade lanes' effects made (`tradelane_fx.cpp`'s
//! `CliCreateEffectOneShotOn` and `CliCreateEffectWorldOneShotOn` calls,
//! `TlPlayerCameraOneShot`, `TlNotifyGlowScale` and the companions' stops;
//! D1726). The lane runtime ([`crate::tradelane::TradeLanes`]) runs where
//! the effects are not at hand (the server's deliveries, the detach tick),
//! so it keeps its calls ([`LaneEffect`]) and the space frame makes them
//! here, in order, after the detach tick. The companions the reference
//! keeps on the ship (`+0x164`, and the player's tunnel, `+0x174`) and on
//! the node (`+0x30`) are kept here; whether they are alive is handed back
//! to the runtime at the start of the next space frame
//! ([`LaneEffects::note_alive`]).

use std::collections::BTreeMap;

use game_sim::object::World;
use neuron_core::math::{Matrix, Transform, Vector};

use crate::audio::SoundSources;
use crate::camera_particles::{CameraFlashes, world_one_shot as world_one_shot_camera};
use crate::effect_arch::EffectArchDb;
use crate::effect_spawn::{
    Companion, EffectFactory, Placement, SpawnOptions, create_one_shot, create_one_shot_with,
};
use crate::fx_host::FxHost;
use crate::objects::{ClientObjects, GameobjKey};
use crate::space_effects::{ObjectEffects, SpaceEffects};
use crate::tradelane::{LaneEffect, TradeLanes};

/// What making the lanes' effects reads and writes.
pub struct LaneFxCx<'a> {
    /// The shared world.
    pub world: &'a World,
    /// The client's objects.
    pub objects: &'a ClientObjects,
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a EffectArchDb,
    /// The engine's particle system and the client's sounds.
    pub fx: &'a mut dyn FxHost,
    /// The `[EFFECTS]` and `PARTICLES` options.
    pub options: SpawnOptions,
    /// The camera-particles flashes.
    pub flashes: &'a mut CameraFlashes,
    /// The listener camera: its key and position.
    pub camera: Option<(u32, Vector)>,
}

/// The lanes' companions: each ship's lane effect, each node's ring
/// effect and the player's tunnel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaneEffects {
    lanes: BTreeMap<GameobjKey, Companion>,
    rings: BTreeMap<usize, Companion>,
    tunnel: Option<Companion>,
}

impl LaneEffects {
    /// The companions' `CreateEffectCompanionAlive` handed to the runtime:
    /// a ring or lane effect that ended is no longer alive.
    pub fn note_alive(
        &self,
        lanes: &mut TradeLanes,
        effects: &SpaceEffects,
        sounds: &dyn SoundSources,
    ) {
        lanes.note_alive(
            |r| self.rings.get(&r).is_some_and(|c| c.alive(effects, sounds)),
            |s| self.lanes.get(&s).is_some_and(|c| c.alive(effects, sounds)),
        );
    }

    /// The space state's end, after the client's objects: what the lanes
    /// still hold, stopped and released (`TradeLaneShutdown`'s nodes and the
    /// ships that were in a lane).
    pub fn end(&mut self, cx: &mut LaneFxCx<'_>) {
        let lanes = std::mem::take(&mut self.lanes).into_values();
        let rings = std::mem::take(&mut self.rings).into_values();
        for mut companion in lanes.chain(rings).chain(self.tunnel.take()) {
            stop_and_clear(cx, &mut companion);
        }
    }

    /// The lanes' calls, made in order.
    pub fn play(&mut self, requests: Vec<LaneEffect>, cx: &mut LaneFxCx<'_>) {
        for request in requests {
            match request {
                LaneEffect::OnShip { ship, effect } => {
                    let _ = on_object(cx, ship, effect, Transform::IDENTITY, false);
                }
                LaneEffect::ShipTravel { ship, effect } => {
                    if let Some(made) = on_object(cx, ship, effect, Transform::IDENTITY, true)
                        && let Some(mut old) = self.lanes.insert(ship, made)
                    {
                        old.clear(cx.effects, cx.fx);
                    }
                }
                LaneEffect::PlayerTravel {
                    ship,
                    effect,
                    local,
                } => {
                    let made = one_shot_on(
                        cx,
                        EffectFactory::Tunnel,
                        ship,
                        effect,
                        Some(-1),
                        local,
                        true,
                    );
                    if let Some(made) = made
                        && let Some(mut old) = self.tunnel.replace(made)
                    {
                        old.clear(cx.effects, cx.fx);
                    }
                }
                LaneEffect::World { effect, at } => world_one_shot(cx, effect, at),
                LaneEffect::Camera { ship, effect } => camera_one_shot(cx, ship, effect),
                LaneEffect::ShipOff { ship, tunnel } => {
                    if tunnel && let Some(mut tunnel) = self.tunnel.take() {
                        stop_and_clear(cx, &mut tunnel);
                    }
                    if let Some(mut lane) = self.lanes.remove(&ship) {
                        ship_off(cx, ship, &mut lane);
                    }
                }
                LaneEffect::RingActive {
                    node,
                    ring,
                    effect,
                    local,
                } => {
                    let at = Transform::new(Matrix::IDENTITY, local);
                    if let Some(made) = on_object(cx, ring, effect, at, true)
                        && let Some(mut old) = self.rings.insert(node, made)
                    {
                        stop_and_clear(cx, &mut old);
                    }
                }
                LaneEffect::RingGlow { node, glow } => {
                    use neuron_client::render::effects::set::SpaceEffect;
                    let particle = self.rings.get(&node).and_then(|c| c.particle);
                    if let Some(p) = particle.and_then(|id| cx.effects.particles.get_mut(id)) {
                        p.set_intensity(glow, &mut *cx.fx);
                    }
                }
                LaneEffect::RingOff { node } => {
                    if let Some(mut ring) = self.rings.remove(&node) {
                        stop_and_clear(cx, &mut ring);
                    }
                }
            }
        }
    }
}

/// `CliCreateEffectOneShotOn` with the standard factory on the object's
/// engine index at `local`, into its effect list; the companion when
/// `want` and something started.
fn on_object(
    cx: &mut LaneFxCx<'_>,
    key: GameobjKey,
    effect: u32,
    local: Transform,
    want: bool,
) -> Option<Companion> {
    one_shot_on(cx, EffectFactory::Standard, key, effect, None, local, want)
}

/// `CliCreateEffectOneShotOn` with `factory` for the object, at
/// `engine_index` or else the object's own.
fn one_shot_on(
    cx: &mut LaneFxCx<'_>,
    factory: EffectFactory,
    key: GameobjKey,
    effect: u32,
    engine_index: Option<i32>,
    local: Transform,
    want: bool,
) -> Option<Companion> {
    let arch = cx.db.find(effect)?;
    let h = cx.objects.get(key)?.handle?;
    let engine_index = engine_index.unwrap_or_else(|| {
        cx.world
            .get(h)
            .and_then(|o| o.engine.instance)
            .map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1))
    });
    let host = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    let watch = key.watch();
    let (db, options, fx) = (cx.db, cx.options, &mut *cx.fx);
    cx.effects
        .with_object_list(watch, |effects, list| {
            create_one_shot_with(
                factory,
                effects,
                db,
                arch,
                Placement::Attached {
                    owner: Some(watch),
                    engine_index,
                    local,
                },
                Some(list),
                options,
                want,
                &host,
                fx,
            )
        })
        .flatten()
}

/// `CliCreateEffectWorldOneShotOn` with the standard factory at `at`
/// (identity orientation, zero velocity), no companion.
fn world_one_shot(cx: &mut LaneFxCx<'_>, effect: u32, at: Vector) {
    let Some(arch) = cx.db.find(effect) else {
        return;
    };
    let host = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    let _ = create_one_shot(
        cx.effects,
        cx.db,
        arch,
        Placement::World {
            local: Transform::new(Matrix::IDENTITY, at),
            velocity: Vector::ZERO,
        },
        None,
        cx.options,
        false,
        &host,
        cx.fx,
    );
}

/// `TlPlayerCameraOneShot`: the camera-particles factory at `(0, 0,
/// -radius)` of the ship's physical radius
/// ([`crate::camera_particles::world_one_shot`]).
fn camera_one_shot(cx: &mut LaneFxCx<'_>, ship: GameobjKey, effect: u32) {
    let radius = cx
        .objects
        .get(ship)
        .and_then(|o| o.handle)
        .map_or(0.0, |h| cx.world.physical_radius_r(h).0);
    let at = Vector::new(0.0, 0.0, -radius);
    world_one_shot_camera(effect, at, cx.db, cx.options, cx.flashes, cx.camera, cx.fx);
}

/// The ship's lane companion off its effect list when alive
/// (`CliEffectListRemove`, which stops and clears it); else released.
fn ship_off(cx: &mut LaneFxCx<'_>, ship: GameobjKey, lane: &mut Companion) {
    if !lane.alive(cx.effects, &*cx.fx) {
        lane.clear(cx.effects, cx.fx);
        return;
    }
    let host = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    let fx = &mut *cx.fx;
    let removed = cx.effects.with_object_list(ship.watch(), |effects, list| {
        list.remove(lane, effects, &host, fx)
    });
    if !removed {
        lane.clear(cx.effects, cx.fx);
    }
}

/// `TlCompanionStopAndClear`.
fn stop_and_clear(cx: &mut LaneFxCx<'_>, companion: &mut Companion) {
    let host = ObjectEffects {
        objects: cx.objects,
        view: cx.world,
        lod: None,
        fields: None,
    };
    companion.arm_stop(cx.effects, &host, cx.fx);
    companion.clear(cx.effects, cx.fx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx_host::no_fx;
    use crate::tradelane::tests::{rings, ship, world};

    /// One particle effect archetype, `gun_fx`.
    fn db() -> (EffectArchDb, u32) {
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
        let id = db.effects.values().next().expect("the effect").nickname_id;
        (db, id)
    }

    /// The ring's effect is made on the ring into the node's companion and
    /// stopped by the node's end; the ship's lane effect is made into its
    /// companion and taken off its list by `ShipOff`; an effect id the
    /// archetypes lack makes nothing.
    #[test]
    fn the_lanes_calls_make_and_stop_their_companions() {
        let (db, effect) = db();
        let mut world = world();
        let mut objects = ClientObjects::default();
        let [(a, _), _, _] = rings(&mut world, &mut objects);
        let (s, _) = ship(&mut world, &mut objects, 11, 100.0);
        let mut effects = SpaceEffects::default();
        let mut fx = no_fx();
        let mut flashes = CameraFlashes::default();
        let mut lane_fx = LaneEffects::default();
        let mut cx = LaneFxCx {
            world: &world,
            objects: &objects,
            effects: &mut effects,
            db: &db,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            flashes: &mut flashes,
            camera: None,
        };
        lane_fx.play(
            vec![
                LaneEffect::RingActive {
                    node: 0,
                    ring: a,
                    effect,
                    local: Vector::new(0.0, 0.0, 10.0),
                },
                LaneEffect::RingGlow { node: 0, glow: 0.5 },
                LaneEffect::ShipTravel { ship: s, effect },
                LaneEffect::OnShip {
                    ship: s,
                    effect: 0x7777,
                },
            ],
            &mut cx,
        );
        let ring = lane_fx.rings[&0].particle.expect("the ring's particle");
        let lane = lane_fx.lanes[&s].particle.expect("the lane's particle");
        assert_eq!(
            cx.effects.particles.get(ring).unwrap().base.watch,
            Some(a.watch())
        );
        assert_eq!(
            cx.effects.particles.get(lane).unwrap().base.watch,
            Some(s.watch())
        );
        let mut lanes = TradeLanes::default();
        lane_fx.note_alive(&mut lanes, cx.effects, &*cx.fx);
        lane_fx.play(
            vec![
                LaneEffect::RingOff { node: 0 },
                LaneEffect::ShipOff {
                    ship: s,
                    tunnel: false,
                },
            ],
            &mut cx,
        );
        assert!(lane_fx.rings.is_empty() && lane_fx.lanes.is_empty());
        assert!(
            cx.effects
                .particles
                .get(ring)
                .is_none_or(|p| p.base.flags & 2 != 0),
            "the ring's effect is killed"
        );
        // The player's tunnel: the tunnel factory's particle, without an
        // instance, until the ship's effects go off with it.
        let local = Transform::new(Matrix::IDENTITY, Vector::new(1.0, 2.0, 3.0));
        lane_fx.play(
            vec![LaneEffect::PlayerTravel {
                ship: s,
                effect,
                local,
            }],
            &mut cx,
        );
        let id = lane_fx
            .tunnel
            .as_ref()
            .and_then(|t| t.particle)
            .expect("the tunnel's particle");
        let tunnel = cx.effects.particles.get(id).expect("in the set");
        assert_eq!(
            (tunnel.base.watch, tunnel.base.local),
            (Some(s.watch()), local)
        );
        let off = |tunnel| vec![LaneEffect::ShipOff { ship: s, tunnel }];
        lane_fx.play(off(false), &mut cx);
        assert!(lane_fx.tunnel.is_some(), "another ship's exit leaves it");
        lane_fx.play(off(true), &mut cx);
        assert!(lane_fx.tunnel.is_none());
        assert!(
            cx.effects
                .particles
                .get(id)
                .is_none_or(|p| p.base.flags & 2 != 0),
            "the tunnel is stopped"
        );
    }

    /// The tunnel's sound has no place (`CreateClientSoundSource`), where
    /// the other lane effects' are positioned.
    #[test]
    fn the_tunnels_sound_has_no_place() {
        use crate::effect_spawn::{EffectFactory, Placement, create_one_shot_with};
        let text =
            b"[Effect]\nnickname = wind\neffect_type = EFT_WEAPON_PROJ\nsnd_effect = tl_wind_int\n";
        let mut reader = neuron_core::ini::IniReader::new();
        assert!(reader.open_memory(text));
        let mut db = EffectArchDb::default();
        db.read(
            &mut reader,
            &|_| true,
            &mut game_sim::data::string_cache::StringCache::new(),
        );
        let arch = db.effects.values().next().expect("the effect").clone();
        let world = world();
        let objects = ClientObjects::default();
        let host = ObjectEffects {
            objects: &objects,
            view: &world,
            lod: None,
            fields: None,
        };
        let calls = |factory| {
            let mut fx = crate::fx_host::Hosts {
                particles: neuron_client::render::effects::host::NoParticles,
                sounds: crate::fx_host::RecordingSounds {
                    known: arch.snd_effect.into_iter().collect(),
                    ..Default::default()
                },
            };
            let made = create_one_shot_with(
                factory,
                &mut SpaceEffects::default(),
                &db,
                &arch,
                Placement::Attached {
                    owner: None,
                    engine_index: -1,
                    local: Transform::IDENTITY,
                },
                None,
                SpawnOptions {
                    effects: true,
                    particles: true,
                },
                true,
                &host,
                &mut fx,
            );
            assert!(made.flatten().is_some_and(|c| c.sound.is_some()));
            fx.sounds.calls.iter().any(|c| c.starts_with("2d "))
        };
        assert!(calls(EffectFactory::Tunnel));
        assert!(!calls(EffectFactory::Standard));
    }

    /// The player's splash names only a sound (`basic_tl_player_splash`):
    /// it plays without a place and without the flash, and nothing but the
    /// playing list keeps its source.
    #[test]
    fn the_players_splash_plays_its_sound() {
        let text = b"[Effect]\nnickname = splash\neffect_type = EFT_LANE_SHIP\nsnd_effect = coll\n";
        let mut reader = neuron_core::ini::IniReader::new();
        assert!(reader.open_memory(text));
        let mut db = EffectArchDb::default();
        db.read(
            &mut reader,
            &|_| true,
            &mut game_sim::data::string_cache::StringCache::new(),
        );
        let arch = db.effects.values().next().expect("the effect");
        let (effect, sound) = (arch.nickname_id, arch.snd_effect.expect("its sound"));
        let mut world = world();
        let mut objects = ClientObjects::default();
        let (s, _) = ship(&mut world, &mut objects, 11, 100.0);
        let splash = |effects, particles| {
            let mut fx = crate::fx_host::Hosts {
                particles: neuron_client::render::effects::host::NoParticles,
                sounds: crate::fx_host::RecordingSounds {
                    known: vec![sound],
                    ..Default::default()
                },
            };
            let mut flashes = CameraFlashes::default();
            LaneEffects::default().play(
                vec![LaneEffect::Camera { ship: s, effect }],
                &mut LaneFxCx {
                    world: &world,
                    objects: &objects,
                    effects: &mut SpaceEffects::default(),
                    db: &db,
                    fx: &mut fx,
                    options: SpawnOptions { effects, particles },
                    flashes: &mut flashes,
                    camera: None,
                },
            );
            assert!(flashes.flashes.is_empty(), "it names no visual effect");
            (fx.sounds.calls, fx.sounds.sources)
        };
        // The PARTICLES option is the flash's alone.
        for particles in [true, false] {
            let (calls, sources) = splash(true, particles);
            assert_eq!(calls, ["2d 0".to_owned(), format!("start 0 {sound:#x} 0")]);
            assert_eq!(sources, [(0, -1, true, false)], "its reference is given up");
        }
        assert!(splash(false, true).0.is_empty(), "without [EFFECTS]");
    }
}
