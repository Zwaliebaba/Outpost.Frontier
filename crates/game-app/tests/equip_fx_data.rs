//! The equipment items' effects on ships of the original data (`outdir/`,
//! decision O15; work package P5.6).
//!
//! - `the_items_effects_follow_the_equipment`: the player's mission
//!   ge_fighter (`msn_playerloadout`) carries `contrail01`, an attached-FX
//!   item with `use_throttle`, on its contrail hardpoints. Each wrapper
//!   starts `li_contrail` on its hardpoint into the fighter's effect list, and the frame's update sets
//!   the effect's intensity to the throttle. The Liberty cruiser
//!   (`li_n_li_cruiser`) carries `sfx_rumble_cruiser`, an internal-FX item:
//!   its wrapper starts a looping voice on the cruiser playing
//!   `rumble_cruiser`. When the ships go (the world first, as in single
//!   player), the wrappers end: the voice is stopped and released, and the
//!   fighter's list, cleared, lets go of the effects (D1416).
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::cli_arch::CliArchDb;
use game_app::effect_arch::EffectArchDb;
use game_app::effect_spawn::SpawnOptions;
use game_app::equip_fx::{EquipFx, EquipFxCx, EquipFxWrapper};
use game_app::fx_host::{Hosts, RecordingSounds};
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects, ObjectView};
use game_app::space_effects::SpaceEffects;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::equip::EquipKind;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{Command, ObjHandle, World};
use neuron_client::render::effects::host::{FxCreateError, FxHandle, ParticleHost, ParticleVis};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::scene::InstanceId;
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A particle system that makes every effect and keeps the intensities and
/// the effects told to stop emitting.
#[derive(Default)]
struct Particles {
    made: usize,
    intensities: Vec<f32>,
    stopped: Vec<FxHandle>,
}

impl ParticleHost for Particles {
    fn create(&mut self, _: &ParticleVis) -> Result<FxHandle, FxCreateError> {
        self.made += 1;
        Ok(FxHandle(self.made))
    }
    fn cleanup(&mut self, _: FxHandle) {}
    fn release_vis(&mut self, _: &ParticleVis) {}
    fn dispatch(&mut self, fx: FxHandle, message: u32) {
        if message == 1 {
            self.stopped.push(fx);
        }
    }
    fn finished(&mut self, _: FxHandle, _: u32) -> bool {
        false
    }
    fn set_intensity(&mut self, _: FxHandle, value: f32) {
        self.intensities.push(value);
    }
    fn set_lod(&mut self, _: FxHandle, _: f32) {}
    fn place(&mut self, _: FxHandle, _: &[f32; 12]) {}
    fn compose(&mut self, _: FxHandle) {}
    fn update(&mut self, _: FxHandle, _: f32) {}
    fn draw(&mut self, _: FxHandle) {}
    fn report(&mut self, _: String) {}
}

fn ship(world: &mut World, arch: &[u8], loadout: &[u8], x: f32) -> ObjHandle {
    let spawn = ShipSpawn::new(
        create_id(arch),
        create_id(loadout),
        Vector::new(x, 0.0, 0.0),
        Matrix::IDENTITY,
    );
    world
        .spawn_ship(create_id(b"he01"), &spawn)
        .expect("the ship")
}

#[test]
fn the_items_effects_follow_the_equipment() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let fighter = ship(&mut world, b"ge_fighter", b"msn_playerloadout", 0.0);
    let cruiser = ship(&mut world, b"li_cruiser", b"li_n_li_cruiser", 2000.0);
    let mut objects = ClientObjects::default();
    let mut keys = Vec::new();
    for (h, arch) in [
        (fighter, b"ge_fighter".as_slice()),
        (cruiser, b"li_cruiser"),
    ] {
        let id = world.get(h).expect("ship").simple.id;
        keys.push(objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: create_id(arch),
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        ));
    }
    if let Some(s) = world.get_mut(fighter).and_then(|o| o.as_ship_mut()) {
        s.flight.throttle = 0.75;
    }
    let rumble = create_id(b"rumble_cruiser");
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds {
            known: vec![rumble],
            ..Default::default()
        },
    };
    let mut effects = SpaceEffects::default();
    let mut equip = EquipFx::default();
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    let run = |equip: &mut EquipFx,
               world: &World,
               objects: &ClientObjects,
               effects: &mut SpaceEffects,
               fx: &mut Hosts<Particles, RecordingSounds>| {
        let mut cx = EquipFxCx {
            world,
            objects,
            effects,
            db: &db,
            cli: &cli,
            options,
            fx,
            dt: 1.0 / 30.0,
            player_id: 0,
            voices: &mut Vec::new(),
            audio: 0,
        };
        equip.sync(&mut cx);
        equip.update(&mut cx);
    };
    run(&mut equip, &world, &objects, &mut effects, &mut fx);

    let contrail = equip
        .wrappers
        .iter()
        .find_map(|(&(h, _), w)| match w {
            EquipFxWrapper::AttachedFx { companion, host } if h == fighter => {
                Some((*companion, *host))
            }
            _ => None,
        })
        .expect("the contrail's wrapper");
    let (companion, host) = contrail;
    let companion = companion.expect("the contrail started");
    assert_eq!(host, keys[0].watch());
    assert!(companion.particle.is_some());
    // Each contrail's and the thruster's effect is in the fighter's list.
    let attached = equip
        .wrappers
        .iter()
        .filter(|((h, _), w)| {
            *h == fighter
                && matches!(
                    w,
                    EquipFxWrapper::AttachedFx {
                        companion: Some(_),
                        ..
                    } | EquipFxWrapper::Thruster {
                        companion: Some(_),
                        ..
                    }
                )
        })
        .count();
    assert!(attached >= 1);
    // The engine's exhausts (`FCliEngineEquipFx`): one slot per nozzle,
    // each with its flame started on the nozzle's part.
    let exhausts: Vec<_> = equip
        .wrappers
        .iter()
        .filter_map(|((h, _), w)| match w {
            EquipFxWrapper::Engine { nozzles, .. } if *h == fighter => Some(nozzles.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(!exhausts.is_empty(), "the fighter's engine has its nozzles");
    // The engines' sounds (`CliEngineSoundInit`, D1433): an emitter only for
    // a cue the sounds know (here the cruiser's `rumble_cruiser`).
    let emitters: Vec<_> = equip
        .wrappers
        .values()
        .filter_map(|w| match w {
            EquipFxWrapper::Engine { sounds, .. } => Some(sounds.emitters),
            _ => None,
        })
        .flatten()
        .flatten()
        .collect();
    assert!(
        !emitters.is_empty() && emitters.iter().all(|&(_, id)| id == rumble),
        "{emitters:?}"
    );
    // Started at the creation, then stopped by the frame's update: the
    // ships stand still (the rumble plays only above 0.001).
    for (s, id) in &emitters {
        let start = format!("start {} {id:#x} 0", s.0);
        assert!(fx.sounds.calls.contains(&start), "{:?}", fx.sounds.calls);
        assert!(!fx.sounds.sources[s.0 as usize].2, "the rumble stopped");
    }
    assert!(
        exhausts.iter().all(|n| n.flame.is_some()),
        "each nozzle's flame started: {exhausts:?}"
    );
    let exhaust_effects: usize = exhausts
        .iter()
        .map(|n| usize::from(n.flame.is_some()) + usize::from(n.cruise.is_some()))
        .sum();
    assert!(exhaust_effects > 0);
    // The nozzles' flame and cruise effects are kept in their slots alone,
    // in no list (`FCliEngineEquipFx`'s `ParticleEffectCreate`).
    assert_eq!(
        effects.object_lists.get(&host).map(|l| l.nodes.len()),
        Some(attached),
        "the fighter's list holds each attached effect, not the nozzles'"
    );
    // The particle-system effect is made at the effect's first walk
    // (`ParticleEffectCreateParticleFxNodes`), so the first update's
    // `SetIntensity` reaches nothing; with it made, the next update sets
    // the throttle.
    assert!(fx.particles.intensities.is_empty());
    let particle = companion.particle.expect("a particle");
    effects.particles.get_mut(particle).expect("live").fx = Some(FxHandle(99));
    run(&mut equip, &world, &objects, &mut effects, &mut fx);
    assert_eq!(fx.particles.intensities.last(), Some(&0.75), "the throttle");

    let voice = equip
        .wrappers
        .iter()
        .find_map(|(&(h, _), w)| match w {
            EquipFxWrapper::InternalFx { voice } if h == cruiser => *voice,
            _ => None,
        })
        .expect("the rumble's voice");
    let (refs, attach, playing, looping) = fx.sounds.sources[voice.0 as usize];
    assert_eq!((refs, playing, looping), (1, true, true));
    assert_ne!(attach, -1, "posed on the cruiser");
    assert!(
        fx.sounds
            .calls
            .contains(&format!("start {} {rumble:#x} 0", voice.0))
    );

    // The ships go, the world first: the wrappers end.
    world.destroy(fighter, 0);
    world.destroy(cruiser, 0);
    world.reap();
    run(&mut equip, &world, &objects, &mut effects, &mut fx);
    assert!(equip.wrappers.is_empty());
    assert_eq!(fx.sounds.sources[voice.0 as usize].0, 0, "released");
    // The fighter's list still holds the effects until the gone object's
    // list is cleared, which detaches them from its vanished instances
    // (D1416) before stopping them.
    assert_eq!(
        effects.object_lists.get(&host).map(|l| l.nodes.len()),
        Some(attached)
    );
    let host_view = game_app::space_effects::ObjectEffects {
        objects: &objects,
        view: &world,
        lod: None,
        fields: None,
    };
    effects.prune_object_lists(&|_| false, &host_view, &mut fx);
    assert!(effects.object_lists.is_empty());
}

/// The mission fighter's thruster (`ge_s_thruster_01`) starts its exhaust
/// (`gf_ge_s_thruster_01`) on `hpthrust`, found under the thruster's root
/// (`FindHardpoint_PS`). Activating the thruster sets the exhaust's
/// intensity to 1, deactivating it to 0 (the frame's edges, D1417).
#[test]
fn the_thrusters_exhaust_follows_its_activation() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let fighter = ship(&mut world, b"ge_fighter", b"msn_playerloadout", 0.0);
    let mut objects = ClientObjects::default();
    let id = world.get(fighter).expect("ship").simple.id;
    objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"ge_fighter"),
            handle: Some(fighter),
            remote_physics: false,
        },
        &world,
    );
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds::default(),
    };
    let mut effects = SpaceEffects::default();
    let mut equip = EquipFx::default();
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    let mut voices = Vec::new();
    let mut run = |world: &World,
                   effects: &mut SpaceEffects,
                   fx: &mut Hosts<Particles, RecordingSounds>,
                   voices: &mut Vec<(u32, bool)>| {
        let mut cx = EquipFxCx {
            world,
            objects: &objects,
            effects,
            db: &db,
            cli: &cli,
            options,
            fx,
            dt: 1.0 / 30.0,
            player_id: id,
            voices,
            audio: 0,
        };
        equip.sync(&mut cx);
        equip.update(&mut cx);
        equip.wrappers.iter().find_map(|(&(_, item), w)| match w {
            EquipFxWrapper::Thruster { companion, .. } => Some((item, *companion)),
            _ => None,
        })
    };
    let (item, companion) =
        run(&world, &mut effects, &mut fx, &mut voices).expect("the thruster's wrapper");
    let particle = companion
        .and_then(|c| c.particle)
        .expect("the exhaust started on hpthrust");
    // As if the effect's first walk made its particle-system effect.
    effects.particles.get_mut(particle).expect("live").fx = Some(FxHandle(7));
    let set_active = |world: &mut World, on: bool| {
        if let Some(e) = world
            .get_mut(fighter)
            .and_then(|o| o.equipped.as_deref_mut())
            .and_then(|eq| eq.equipment.by_id_mut(item))
        {
            e.active = on;
        }
    };
    let was = world
        .get(fighter)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| eq.equipment.by_id(item))
        .is_some_and(|e| e.active);
    set_active(&mut world, !was);
    run(&world, &mut effects, &mut fx, &mut voices);
    let expect = if was { 0.0 } else { 1.0 };
    assert_eq!(fx.particles.intensities.last(), Some(&expect));
    set_active(&mut world, was);
    run(&world, &mut effects, &mut fx, &mut voices);
    assert_eq!(fx.particles.intensities.last(), Some(&(1.0 - expect)));
    // No edge, no call.
    let calls = fx.particles.intensities.len();
    run(&world, &mut effects, &mut fx, &mut voices);
    assert_eq!(fx.particles.intensities.len(), calls);
    assert!(voices.is_empty());
    // `EquipDestroying`: the exhaust leaves the host, and the live player
    // hears of it, once.
    assert!(fx.particles.stopped.is_empty());
    if let Some(e) = world
        .get_mut(fighter)
        .and_then(|o| o.equipped.as_deref_mut())
        .and_then(|eq| eq.equipment.by_id_mut(item))
    {
        e.destroy();
    }
    for _ in 0..2 {
        let left = run(&world, &mut effects, &mut fx, &mut voices);
        assert_eq!(left, Some((item, None)), "no exhaust");
        assert_eq!(voices, [(create_id(b"thruster_destroyed"), false)]);
        assert_eq!(fx.particles.stopped, [FxHandle(7)], "the exhaust is out");
    }
}

/// D1417: the player's thruster that runs dry switches itself off
/// (`Event_0xF`, `FClientShipGameobj::slot_54(false)`) and stays off while
/// the power comes back, until the player asks for it again.
#[test]
fn a_starved_thruster_stays_off_until_it_is_asked_for() {
    use game_app::player_behavior::PlayerShip;
    use game_app::space_frame::{LocalPlayer, simulate};
    use game_sim::equip::types;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was flown");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let he01 = create_id(b"he01");
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(he01);
    let mut spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::new(0.0, 0.0, 0.0),
        Matrix::IDENTITY,
    );
    spawn.owner_player = 1;
    let fighter = world.spawn_ship(he01, &spawn).expect("the ship");
    let id = world.get(fighter).expect("ship").simple.id;
    let mut objects = ClientObjects::default();
    objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"ge_fighter"),
            handle: Some(fighter),
            remote_physics: false,
        },
        &world,
    );
    let player = LocalPlayer {
        connection: 1,
        ship: id,
        ..LocalPlayer::default()
    };
    // The thruster's flag and the ship's thrust power after a frame.
    let frame = |world: &mut World| {
        let dt = 1.0 / 30.0;
        let _ = simulate(world, &objects, he01, player, dt, &mut Default::default());
        let o = world.get(fighter).expect("the ship");
        let on = o
            .as_equipped()
            .and_then(|eq| eq.equipment.first(types::THRUSTER))
            .expect("a thruster")
            .is_active();
        (on, o.as_ship().expect("a ship").flight.thrust_power)
    };
    let (on, full) = frame(&mut world);
    assert!(!on);
    for burn in 0..2 {
        PlayerShip {
            world: &mut world,
            ship: Some(fighter),
        }
        .afterburner(true);
        let mut left = full;
        let dry = (0..3000).find(|_| {
            let (on, power) = frame(&mut world);
            left = power;
            !on
        });
        assert!(dry.is_some_and(|n| n > 0), "burn {burn}: {dry:?}, {left}");
        // The power comes back; the thruster does not take it.
        for _ in 0..60 {
            let (on, power) = frame(&mut world);
            assert!(!on, "burn {burn}");
            assert!(power > left, "{power} after {left}");
            left = power;
        }
    }
}

/// D1437/D1438: the cloak's wrapper (`FCliCloakEquipFx`). The Veilborn
/// Helion fighter (`MSN11_Veilborn_Helion_Light_Fighter`) carries
/// `cloak_fighter` (`no_cloakeffect01` both ways). Engaging the cloak (the
/// item's `Activating` edge) starts its `cloakout_fx` on the fighter, into
/// the fighter's effect list. Disengaging it (`Deactivating`) starts its
/// `cloakin_fx` free in the world. No edge starts nothing.
#[test]
fn the_cloaks_effects_follow_its_activation() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let fighter = ship(
        &mut world,
        b"he_fighter",
        b"MSN11_Veilborn_Helion_Light_Fighter",
        0.0,
    );
    let mut objects = ClientObjects::default();
    let id = world.get(fighter).expect("ship").simple.id;
    let key = objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"he_fighter"),
            handle: Some(fighter),
            remote_physics: false,
        },
        &world,
    );
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds::default(),
    };
    let mut effects = SpaceEffects::default();
    let mut equip = EquipFx::default();
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    let mut run =
        |world: &World, effects: &mut SpaceEffects, fx: &mut Hosts<Particles, RecordingSounds>| {
            let mut cx = EquipFxCx {
                world,
                objects: &objects,
                effects,
                db: &db,
                cli: &cli,
                options,
                fx,
                dt: 1.0 / 30.0,
                player_id: 0,
                voices: &mut Vec::new(),
                audio: 0,
            };
            equip.sync(&mut cx);
            equip.update(&mut cx);
            equip.wrappers.iter().find_map(|(&(_, item), w)| match w {
                EquipFxWrapper::Cloak { .. } => Some(item),
                _ => None,
            })
        };
    let item = run(&world, &mut effects, &mut fx).expect("the cloak's wrapper");
    let set_active = |world: &mut World, on: bool| {
        if let Some(e) = world
            .get_mut(fighter)
            .and_then(|o| o.equipped.as_deref_mut())
            .and_then(|eq| eq.equipment.by_id_mut(item))
        {
            e.active = on;
        }
    };
    let count = |effects: &SpaceEffects| effects.particles.iter().count();
    let listed = |effects: &SpaceEffects| {
        effects
            .object_lists
            .get(&key.watch())
            .map_or(0, |l| l.nodes.len())
    };
    set_active(&mut world, false);
    run(&world, &mut effects, &mut fx);
    let (before, before_listed) = (count(&effects), listed(&effects));
    // Engaging: the cloak-out effect on the fighter, in its list.
    set_active(&mut world, true);
    run(&world, &mut effects, &mut fx);
    assert_eq!(count(&effects), before + 1, "cloakout_fx started");
    assert_eq!(listed(&effects), before_listed + 1, "on the fighter's list");
    // No edge, no effect.
    run(&world, &mut effects, &mut fx);
    assert_eq!(count(&effects), before + 1);
    // Disengaging: the cloak-in effect free in the world.
    set_active(&mut world, false);
    run(&world, &mut effects, &mut fx);
    assert_eq!(count(&effects), before + 2, "cloakin_fx started");
    assert_eq!(listed(&effects), before_listed + 1, "not on the list");
}

/// D1438: `FCliCloakEquipFx::notify` runs inside each switch, so cloaks
/// switched in one frame start their effects in the switches' order, each
/// ahead of the last in its type's list. The opening's
/// `fp7_attacker_recloak` cloaks its attackers 1, 3 and 2.
#[test]
fn cloaks_switched_in_one_frame_start_their_effects_in_the_switches_order() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let mut objects = ClientObjects::default();
    let ships = [0.0, 100.0, 200.0].map(|x| {
        let h = ship(
            &mut world,
            b"he_fighter",
            b"MSN11_Veilborn_Helion_Light_Fighter",
            x,
        );
        let key = objects.register(
            ClientObject {
                id: world.get(h).expect("ship").simple.id,
                kind: ClientObjectKind::Ship,
                archetype: create_id(b"he_fighter"),
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
        let cloak = world
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .and_then(|eq| {
                eq.equipment
                    .iter()
                    .find(|e| matches!(e.kind, EquipKind::Cloak(_)))
                    .map(|e| e.id)
            })
            .expect("the cloak");
        (h, key.watch(), cloak)
    });
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds::default(),
    };
    let mut effects = SpaceEffects::default();
    let mut equip = EquipFx::default();
    let mut run = |world: &World, effects: &mut SpaceEffects| {
        let mut cx = EquipFxCx {
            world,
            objects: &objects,
            effects,
            db: &db,
            cli: &cli,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            fx: &mut fx,
            dt: 1.0 / 30.0,
            player_id: 0,
            voices: &mut Vec::new(),
            audio: 0,
        };
        equip.sync(&mut cx);
        equip.update(&mut cx);
    };
    // A device is made active: it is switched off first.
    let mut switch = |on: bool, order: [usize; 3], effects: &mut SpaceEffects| {
        for i in order {
            let (h, _, cloak) = ships[i];
            let _ = world.command(h, Command::ActivateEquip(cloak, on));
        }
        run(&world, effects);
    };
    switch(true, [0, 1, 2], &mut effects);
    switch(false, [0, 1, 2], &mut effects);
    let before: Vec<_> = effects.particles.iter().map(|(id, _)| id).collect();
    switch(true, [0, 2, 1], &mut effects);
    let started: Vec<_> = effects
        .particles
        .iter()
        .find(|(id, _)| !before.contains(id))
        .map(|(_, e)| e.base.type_id)
        .into_iter()
        .flat_map(|ty| effects.particles.bucket(ty).iter().copied())
        .filter(|id| !before.contains(id))
        .filter_map(|id| effects.particles.get(id)?.base.watch)
        .map(|w| ships.iter().position(|s| s.1 == w))
        .collect();
    assert_eq!(started, [Some(1), Some(2), Some(0)]);
}

/// `FCliEngineEquipFx::notify(EquipDestroying)` as the frame sees it: the
/// player's engine, destroyed (the single-player server marks it as its
/// entry is written), loses every nozzle's flame and cruise effect, and
/// the live player hears `engine_destroyed` once; a second frame does
/// nothing more.
#[test]
fn a_destroyed_engine_puts_out_its_exhausts_and_voices_it() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let fighter = ship(&mut world, b"ge_fighter", b"msn_playerloadout", 0.0);
    let id = world.get(fighter).expect("ship").simple.id;
    let mut objects = ClientObjects::default();
    objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"ge_fighter"),
            handle: Some(fighter),
            remote_physics: false,
        },
        &world,
    );
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds::default(),
    };
    let mut effects = SpaceEffects::default();
    let mut equip = EquipFx::default();
    let mut voices = Vec::new();
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    let mut run = |world: &World,
                   effects: &mut SpaceEffects,
                   fx: &mut Hosts<Particles, RecordingSounds>,
                   voices: &mut Vec<(u32, bool)>| {
        let mut cx = EquipFxCx {
            world,
            objects: &objects,
            effects,
            db: &db,
            cli: &cli,
            options,
            fx,
            dt: 1.0 / 30.0,
            player_id: id,
            voices,
            audio: 0,
        };
        equip.sync(&mut cx);
        equip.update(&mut cx);
        equip.wrappers.iter().find_map(|(&(_, item), w)| match w {
            EquipFxWrapper::Engine { nozzles, .. } => Some((item, nozzles.len())),
            _ => None,
        })
    };
    let (engine, slots) = run(&world, &mut effects, &mut fx, &mut voices).expect("the engine");
    assert!(slots > 0, "its nozzles have their effects");
    let live = effects.particles.iter().count();
    assert!(live > 0);
    world
        .get_mut(fighter)
        .and_then(|o| o.equipped.as_deref_mut())
        .and_then(|eq| eq.equipment.by_id_mut(engine))
        .expect("the engine item")
        .destroy();
    let (_, slots) = run(&world, &mut effects, &mut fx, &mut voices).expect("the wrapper stays");
    assert_eq!(slots, 0, "every nozzle's effects went");
    assert_eq!(voices, [(create_id(b"engine_destroyed"), false)]);
    run(&world, &mut effects, &mut fx, &mut voices);
    assert_eq!(voices.len(), 1, "once");
}

/// `EquipDestroying` of the launchers (PT182): the live player hears one
/// line for each kind, once; a gun's muzzle flash and turret sound end. A
/// ship that is not the player's says nothing.
#[test]
fn a_lost_launcher_is_voiced_and_lets_go_of_its_effects() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    // The first gun with `auto_turret`, which the fighter's loadout lacks.
    let turret = data
        .archetypes
        .equipment
        .iter()
        .find(|(_, a)| {
            use game_sim::data::archetype::equipment::EquipmentKind;
            matches!(&a.kind, EquipmentKind::Gun(g) if g.auto_turret)
        })
        .map(|(&id, _)| id)
        .expect("an automatic turret");
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    // King's ship of Mission 2 (guns, a missile launcher, a counter-measure
    // dropper) and Juni's of Mission 5 (a mine dropper).
    let ships = [
        ship(&mut world, b"he_fighter", b"MSN02_King", 0.0),
        ship(&mut world, b"ge_fighter", b"MSN05_Juni", 500.0),
    ];
    let mut objects = ClientObjects::default();
    for h in ships {
        let o = world.get(h).expect("ship");
        let object = ClientObject {
            id: o.simple.id,
            kind: ClientObjectKind::Ship,
            archetype: o.archetype,
            handle: Some(h),
            remote_physics: false,
        };
        objects.register(object, &world);
    }
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds::default(),
    };
    let mut effects = SpaceEffects::default();
    let mut weapons = game_app::weapons_fx::WeaponsFx::default();
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    let lines = |world: &World,
                 weapons: &mut game_app::weapons_fx::WeaponsFx,
                 effects: &mut SpaceEffects,
                 fx: &mut Hosts<Particles, RecordingSounds>,
                 player: ObjHandle| {
        weapons.sync_launchers(world, &objects, effects, &cli, fx);
        let mut voices = Vec::new();
        weapons.destroyed_events(&mut EquipFxCx {
            world,
            objects: &objects,
            effects,
            db: &db,
            cli: &cli,
            options,
            fx,
            dt: 1.0 / 30.0,
            player_id: world.get(player).expect("ship").simple.id,
            voices: &mut voices,
            audio: 0,
        });
        voices.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
    };
    let destroy = |world: &mut World, h: ObjHandle, mask: u32, seeking: Option<bool>| {
        use game_sim::equip::EquipKind;
        let eq = world.get_mut(h).unwrap().equipped.as_deref_mut().unwrap();
        let slot = eq.equipment.traverse(mask, false).into_iter().find(|&s| {
            let e = eq.equipment.get(s).unwrap();
            !e.is_destroyed()
                && match (&e.kind, seeking) {
                    (EquipKind::Gun(g), Some(want)) => g
                        .launcher
                        .projectile
                        .is_some_and(|p| (p.seeker != 0) == want),
                    _ => true,
                }
        });
        let item = eq.equipment.get_mut(slot.expect("the item")).unwrap();
        item.destroy();
        item.id
    };
    use game_sim::equip::types;
    let [king, juni] = ships;
    assert!(lines(&world, &mut weapons, &mut effects, &mut fx, king).is_empty());

    // A gun with a flash at its barrel.
    let gun = destroy(&mut world, king, types::GUN, Some(false));
    let flash = effects
        .particles
        .insert(neuron_client::render::effects::particle::ParticleEffect::new(0));
    let state = weapons.launchers.get_mut(&(king, gun)).unwrap();
    state.muzzle = Some(flash);
    let said = lines(&world, &mut weapons, &mut effects, &mut fx, king);
    assert_eq!(said, [create_id(b"gun_destroyed")]);
    assert_eq!(weapons.launchers[&(king, gun)].muzzle, None);
    // Killed, it lives on in its bucket until the next walk.
    let flash = effects.particles.get(flash);
    assert!(flash.is_none_or(|f| f.base.dead()), "the flash is out");
    assert!(lines(&world, &mut weapons, &mut effects, &mut fx, king).is_empty());

    for (h, mask, seeking, line) in [
        (king, types::GUN, Some(true), &b"launcher_destroyed"[..]),
        (
            king,
            types::CM_DROPPER,
            None,
            b"countermeasure_dropper_destroyed",
        ),
        (juni, types::MINE_DROPPER, None, b"mine_dropper_destroyed"),
    ] {
        destroy(&mut world, h, mask, seeking);
        let said = lines(&world, &mut weapons, &mut effects, &mut fx, h);
        assert_eq!(said, [create_id(line)]);
    }
    // An automatic turret, by its archetype.
    {
        let eq = world
            .get_mut(king)
            .unwrap()
            .equipped
            .as_deref_mut()
            .unwrap();
        let slot = eq.equipment.traverse(types::GUN, false).into_iter();
        let slot = slot.last().expect("a gun");
        eq.equipment.get_mut(slot).unwrap().arch_id = turret;
    }
    let id = {
        let eq = world.get(king).unwrap().equipped.as_deref().unwrap();
        let slot = eq.equipment.traverse(types::GUN, false).pop().unwrap();
        eq.equipment.get(slot).unwrap().id
    };
    let eq = world
        .get_mut(king)
        .unwrap()
        .equipped
        .as_deref_mut()
        .unwrap();
    eq.equipment.by_id_mut(id).unwrap().destroy();
    let said = lines(&world, &mut weapons, &mut effects, &mut fx, king);
    assert_eq!(said, [create_id(b"turret_destroyed")]);

    // Another ship's gun is not the player's.
    destroy(&mut world, juni, types::GUN, Some(false));
    assert!(lines(&world, &mut weapons, &mut effects, &mut fx, king).is_empty());
}

/// `FClientShipGameobj::PlayCargoJettisonSound`: a jettison's cargo sound
/// (`SND_CARGO_JETTISONED`, `cargo_jettison`) starts on the owner's ship at
/// its `HP_bay_surface` (`ge_fighter`'s `HpBayDoor01`), in its own frame,
/// into its effect list; an owner the client does not have plays nothing.
#[test]
fn a_jettison_plays_the_cargo_sound_at_the_bay() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let fighter = ship(&mut world, b"ge_fighter", b"", 0.0);
    let id = world.get(fighter).expect("ship").simple.id;
    let instance = world.get(fighter).and_then(|o| o.engine.instance);
    let bay = world
        .find_hardpoint_ps(instance, b"HpBayDoor01")
        .map(|(_, t)| t.translation)
        .expect("the fighter's bay hardpoint");
    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"ge_fighter"),
            handle: Some(fighter),
            remote_physics: false,
        },
        &world,
    );
    let sound = create_id(b"cargo_jettison");
    assert_eq!(world.data().constants.general.snd_cargo_jettisoned.0, sound);
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds {
            known: vec![sound],
            ..Default::default()
        },
    };
    let mut effects = SpaceEffects::default();
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    let play = |owner, effects: &mut SpaceEffects, fx: &mut Hosts<Particles, RecordingSounds>| {
        game_app::space_state::cargo_jettison_sound(
            &world, &objects, effects, &db, fx, options, owner,
        );
    };
    play(id + 1000, &mut effects, &mut fx);
    assert!(fx.sounds.calls.is_empty(), "no owner, no sound");
    play(id, &mut effects, &mut fx);
    let attach = instance.map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1));
    assert_eq!(
        fx.sounds.calls,
        [
            format!("pose 0 {attach} {:?}", [bay.x, bay.y, bay.z]),
            format!("start 0 {sound:#x} 0"),
        ]
    );
    assert!(fx.sounds.sources[0].2, "playing");
    assert_eq!(
        effects
            .object_lists
            .get(&key.watch())
            .map(|l| l.nodes.len()),
        Some(1),
        "in the ship's effect list"
    );
}

/// A ship that leaves its system (`StarSystem::remove_ship`: in transit,
/// kept by the server) is announced with a type 0 `SendServerDestroyObject`
/// the world does not hold: the client's game object alone goes
/// (`Slot15c(true)`). `~FClientGameobj` clears its effect list while its
/// instances stand, so each of its equipment's effects (contrails, the
/// thruster, the engine's exhausts) is killed and frozen to the world at
/// its pose, far from the origin, and runs out there; the record goes, its
/// wrappers end, and the world's ship stays. While the ship flies, each of
/// its parts answers its velocity, its equipment's too, which an effect
/// frozen to the world drifts on with.
#[test]
fn a_ship_leaving_its_system_lets_its_trails_run_out_in_the_world() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let wc = WorldConfig {
        single_player: true,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let x = 5000.0;
    let fighter = ship(&mut world, b"ge_fighter", b"msn_playerloadout", x);
    let id = world.get(fighter).expect("ship").simple.id;
    let mut receiver = game_app::receiver::ClientReceiver::new(true);
    receiver.objects.physics_active = true;
    let key = receiver.objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"ge_fighter"),
            handle: Some(fighter),
            remote_physics: false,
        },
        &world,
    );
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds::default(),
    };
    let mut effects = SpaceEffects::default();
    let mut equip = EquipFx::default();
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    let sync = |equip: &mut EquipFx,
                world: &World,
                objects: &ClientObjects,
                effects: &mut SpaceEffects,
                fx: &mut Hosts<Particles, RecordingSounds>| {
        let mut cx = EquipFxCx {
            world,
            objects,
            effects,
            db: &db,
            cli: &cli,
            options,
            fx,
            dt: 1.0 / 30.0,
            player_id: 0,
            voices: &mut Vec::new(),
            audio: 0,
        };
        equip.sync(&mut cx);
    };
    sync(&mut equip, &world, &receiver.objects, &mut effects, &mut fx);
    let listed = effects
        .object_lists
        .get(&key.watch())
        .map_or(0, |l| l.nodes.len());
    assert!(listed > 0, "the fighter's equipment started its effects");
    assert!(effects.particles.iter().all(|(_, p)| p.base.instance != -1));
    world.add_to_velocity(fighter, Vector::new(150.0, -73.0, 202.0));
    world.step(create_id(b"he01"), 1.0 / 30.0);
    let velocity = world.velocity(fighter);
    assert!(velocity.x > 100.0, "the ship flies: {velocity:?}");
    let mut parts = 0;
    for (_, p) in effects.particles.iter() {
        let instance = InstanceId::from_index(u32::try_from(p.base.instance).expect("set"));
        assert_eq!(world.instance_object_velocity(instance), Some(velocity));
        parts += usize::from(world.object_of_instance(instance).is_none());
    }
    assert!(parts > 0, "effects on parts, not on the root alone");

    // The server's `remove_ship`: in transit, announced with type 0.
    let _ = world.leave_system(fighter).expect("in transit");
    receiver.deliver(
        Some(&mut world),
        1,
        game_sim::protocol::ToClient::Server(
            game_sim::protocol::to_client::DestroyObject {
                object_id: id,
                field_04: 0,
            }
            .into(),
        ),
    );
    assert_eq!(receiver.vanished, [key]);
    assert!(receiver.deaths.is_empty());

    let mut rng = neuron_core::rng::CrtRand::default();
    let mut destruction = game_app::destruction::Destruction::default();
    for key in std::mem::take(&mut receiver.vanished) {
        let mut cx = game_app::destruction::DestructionCx {
            world: &mut world,
            objects: &mut receiver.objects,
            effects: &mut effects,
            db: &db,
            fx: &mut fx,
            options,
            player: None,
            rng: &mut rng,
        };
        destruction.vanish(key, cx.objects);
        // The frame still draws the ship with its effects: only the reap
        // after it takes the record and stops them.
        assert!(cx.objects.is_done(key) && cx.objects.find(id, 0).is_some());
        assert!(
            cx.effects
                .particles
                .iter()
                .all(|(_, p)| p.base.instance != -1)
        );
        destruction.reap(&mut cx);
    }
    assert!(receiver.objects.find(id, 0).is_none(), "the record went");
    assert!(world.get(fighter).is_some(), "the server's ship stays");
    sync(&mut equip, &world, &receiver.objects, &mut effects, &mut fx);
    assert!(
        equip.wrappers.keys().all(|&(h, _)| h != fighter),
        "the wrappers ended"
    );
    // Each effect still in the set is dead and stands in the world where
    // it was, beside the ship 5 km out.
    let left: Vec<_> = effects.particles.iter().map(|(_, p)| p).collect();
    assert!(!left.is_empty());
    for p in left {
        assert_eq!(p.base.instance, -1, "frozen to the world");
        assert_ne!(p.base.flags & 2, 0, "dead");
        assert!(
            (p.base.local.translation.x - x).abs() < 50.0,
            "at its world pose: {:?}",
            p.base.local.translation
        );
    }
}

/// PT62, decision O64: a ship the server destroys and hands over to the
/// single-player client keeps its equipment effects under its new handle,
/// as the reference's client object keeps them through its death; they
/// are not made again for the dead ship, whose items are no longer
/// attached (a thruster's hardpoint would not be found: the port-only
/// `Thruster hardpoint not found: hpthrust` at M01A's `com_prepcockpit`,
/// where `Act_Destroy` removes `fauxP1`). Once the client lets the ship
/// go, they end.
#[test]
fn a_handed_over_ships_effects_follow_it() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let wc = WorldConfig {
        single_player: true,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let fighter = ship(&mut world, b"ge_fighter", b"msn_playerloadout", 0.0);
    let id = world.get(fighter).expect("ship").simple.id;
    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"ge_fighter"),
            handle: Some(fighter),
            remote_physics: false,
        },
        &world,
    );
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds::default(),
    };
    let mut effects = SpaceEffects::default();
    let mut equip = EquipFx::default();
    let run = |equip: &mut EquipFx,
               world: &World,
               objects: &ClientObjects,
               effects: &mut SpaceEffects,
               fx: &mut Hosts<Particles, RecordingSounds>| {
        let mut cx = EquipFxCx {
            world,
            objects,
            effects,
            db: &db,
            cli: &cli,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            fx,
            dt: 1.0 / 30.0,
            player_id: 0,
            voices: &mut Vec::new(),
            audio: 0,
        };
        equip.sync(&mut cx);
        equip.update(&mut cx);
    };
    run(&mut equip, &world, &objects, &mut effects, &mut fx);
    let before: Vec<_> = equip.wrappers.keys().map(|&(_, item)| item).collect();
    assert!(!before.is_empty(), "the fighter's items have their effects");
    assert!(
        equip.wrappers.values().any(|w| matches!(
            w,
            EquipFxWrapper::Thruster {
                companion: Some(_),
                ..
            }
        )),
        "its thruster's exhaust started"
    );
    let made = fx.particles.made;

    // The server destroys it and the reap hands it to the client; the
    // client still names the old handle this frame.
    world.hold_for_client(fighter);
    world.destroy(fighter, 0);
    world.reap();
    let held = world.held_handle(id).expect("held for the client");
    run(&mut equip, &world, &objects, &mut effects, &mut fx);
    let after: Vec<_> = equip.wrappers.keys().collect();
    assert!(
        after.iter().all(|&&(h, _)| h == held),
        "the wrappers are under the held handle: {after:?}"
    );
    assert_eq!(
        after.iter().map(|&&(_, item)| item).collect::<Vec<_>>(),
        before,
        "the same items' wrappers"
    );
    assert!(
        equip.wrappers.values().any(|w| matches!(
            w,
            EquipFxWrapper::Thruster {
                companion: Some(_),
                ..
            }
        )),
        "the thruster's exhaust goes on"
    );
    assert_eq!(fx.particles.made, made, "nothing is made again");

    // The client points its object at the held handle: nothing changes.
    objects.get_mut(key).expect("the fighter").handle = Some(held);
    run(&mut equip, &world, &objects, &mut effects, &mut fx);
    assert_eq!(equip.wrappers.len(), before.len());
    assert_eq!(fx.particles.made, made);

    // Released, the wrappers end.
    assert!(world.release_held(held));
    run(&mut equip, &world, &objects, &mut effects, &mut fx);
    assert!(equip.wrappers.is_empty(), "{:?}", equip.wrappers.keys());
}

/// `FCliShieldEquipFx` (o1d f2466, a lane ring's shield drained): the
/// player's fighter's shield wrapper acquires its dominant generator's
/// collapse and rebuilt sounds. Its shield going offline (the item's
/// `offline_end_time` moving on, D1417) voices `nnv_shield_failed` for the
/// live player and plays the collapse sound at the shield's world
/// position (`CliShieldPlayAt`, a positioned key that draws the random
/// pitch); coming back online plays the rebuilt sound there and voices
/// `shield_restored`. Switched off and on, as the cargo bay's doors do, it
/// voices `shield_deactivated` and `shield_activated`. Its generator's end
/// voices `shield_destroyed`. A frame without a change plays nothing.
#[test]
fn a_shield_going_offline_plays_its_collapse_sound() {
    use game_app::cli_arch::EqCompanion;
    use game_sim::equip::EquipKind;
    use game_sim::equip::shield::ShieldStatus;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let fighter = ship(&mut world, b"ge_fighter", b"msn_playerloadout", 0.0);
    let id = world.get(fighter).expect("ship").simple.id;
    let mut objects = ClientObjects::default();
    objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"ge_fighter"),
            handle: Some(fighter),
            remote_physics: false,
        },
        &world,
    );
    let (shield, generator) = world
        .get(fighter)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| {
            eq.equipment.iter().find_map(|e| match &e.kind {
                EquipKind::Shield(s) => Some((e.id, s.dominant.map(|(g, _)| g))),
                _ => None,
            })
        })
        .expect("the fighter's shield");
    let Some(EqCompanion::ShieldGenerator {
        collapse_sound,
        rebuilt_sound,
        ..
    }) = generator.and_then(|g| cli.equipment(g))
    else {
        panic!("the generator's companion");
    };
    let (collapse, rebuilt) = (*collapse_sound, *rebuilt_sound);
    assert_ne!(collapse, 0, "a collapse sound is named");
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds {
            known: vec![collapse, rebuilt],
            ..Default::default()
        },
    };
    let mut effects = SpaceEffects::default();
    let mut equip = EquipFx::default();
    let mut voices = Vec::new();
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    /// Who asks the wrappers: the frame's update, a delivered damage list,
    /// the local server's pump.
    enum Hear {
        Frame,
        Delivery,
        Pump,
    }
    let mut run = |world: &World,
                   hear: Hear,
                   effects: &mut SpaceEffects,
                   fx: &mut Hosts<Particles, RecordingSounds>,
                   voices: &mut Vec<(u32, bool)>| {
        let mut cx = EquipFxCx {
            world,
            objects: &objects,
            effects,
            db: &db,
            cli: &cli,
            options,
            fx,
            dt: 1.0 / 30.0,
            player_id: id,
            voices,
            audio: 0,
        };
        match hear {
            Hear::Frame => {
                equip.sync(&mut cx);
                equip.update(&mut cx);
            }
            Hear::Delivery => equip.hear_damage(Some(fighter), &mut cx),
            Hear::Pump => equip.hear_damage(None, &mut cx),
        }
    };
    run(&world, Hear::Frame, &mut effects, &mut fx, &mut voices);
    assert!(
        fx.sounds.calls.contains(&format!("preload {collapse:#x}")),
        "the collapse sound is acquired"
    );
    let plays = |fx: &Hosts<Particles, RecordingSounds>| {
        fx.sounds
            .calls
            .iter()
            .filter(|c| c.starts_with("play "))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert!(plays(&fx).is_empty(), "nothing before an edge");
    assert!(voices.is_empty());

    let status = ShieldStatus {
        active: true,
        disabled: false,
        destroyed: false,
        attached: true,
    };
    fn shield_of(
        world: &mut World,
        fighter: ObjHandle,
        shield: game_sim::equip::SubObjId,
    ) -> &mut game_sim::equip::shield::Shield {
        match &mut world
            .get_mut(fighter)
            .and_then(|o| o.equipped.as_deref_mut())
            .and_then(|eq| eq.equipment.by_id_mut(shield))
            .expect("the shield item")
            .kind
        {
            EquipKind::Shield(s) => s,
            _ => unreachable!(),
        }
    }
    let mut events = Vec::new();
    {
        let s = shield_of(&mut world, fighter, shield);
        assert!(s.online, "the shield starts online");
        s.set_hit_points(0.0, status, 10.0, &mut events);
        assert!(!s.online);
    }
    // Shot empty in the local server's pump: heard there, not in the
    // frame's update after the server's draws (dr1 f307).
    run(&world, Hear::Pump, &mut effects, &mut fx, &mut voices);
    assert_eq!(voices, [(create_id(b"nnv_shield_failed"), false)]);
    let played = plays(&fx);
    assert_eq!(played.len(), 1, "{played:?}");
    assert!(
        played[0].starts_with(&format!("play {collapse:#x} at ")),
        "{played:?}"
    );
    run(&world, Hear::Frame, &mut effects, &mut fx, &mut voices);
    assert_eq!(plays(&fx).len(), 1, "once");
    assert_eq!(voices.len(), 1, "once");

    {
        let s = shield_of(&mut world, fighter, shield);
        s.hit_pts = s.max_hit_pts;
        s.update(status, 1.0e6, &mut events);
        assert!(s.online, "rebuilt");
    }
    run(&world, Hear::Frame, &mut effects, &mut fx, &mut voices);
    let played = plays(&fx);
    if rebuilt != 0 {
        assert_eq!(played.len(), 2, "{played:?}");
        assert!(
            played[1].starts_with(&format!("play {rebuilt:#x} at ")),
            "{played:?}"
        );
    }
    assert_eq!(voices[1..], [(create_id(b"shield_restored"), false)]);

    // The cargo bay opens and closes.
    voices.clear();
    world.step(create_id(b"he01"), 1.0 / 30.0);
    // The clock past the first collapse's rebuild time.
    shield_of(&mut world, fighter, shield).offline_end_time = 0.0;
    run(&world, Hear::Frame, &mut effects, &mut fx, &mut voices);
    for (open, line) in [
        (true, b"shield_deactivated".as_slice()),
        (false, b"shield_activated".as_slice()),
    ] {
        if open {
            world.open_bay(fighter);
        } else {
            world.close_bay(fighter);
        }
        run(&world, Hear::Frame, &mut effects, &mut fx, &mut voices);
        assert_eq!(voices, [(create_id(line), false)], "open {open}");
        voices.clear();
        run(&world, Hear::Frame, &mut effects, &mut fx, &mut voices);
        assert!(voices.is_empty(), "once");
    }

    // The generator destroyed by a damage list (o1d f4019): the shield
    // goes offline with it, heard inside the delivery and once. The
    // collapse sound is the lost generator's, which the wrapper acquired;
    // its particle needs a generator the shield still has.
    let generator_item = world
        .get(fighter)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| {
            eq.equipment
                .iter()
                .find(|e| matches!(e.kind, EquipKind::ShieldGenerator(_)))
                .map(|e| e.id)
        })
        .expect("the generator item");
    let mut list = game_sim::object::damage::DamageList::default();
    list.add_damage_entry(generator_item, 0.0, game_sim::equip::Fate::Destroyed);
    let (before, made) = (plays(&fx).len(), effects.live());
    let _ = world.client_destroy_equipment(fighter, &list);
    run(&world, Hear::Delivery, &mut effects, &mut fx, &mut voices);
    let played = plays(&fx);
    assert_eq!(played.len(), before + 1, "{played:?}");
    assert!(
        played[before].starts_with(&format!("play {collapse:#x} at ")),
        "{played:?}"
    );
    assert_eq!(effects.live(), made, "no particle without a generator");
    // `CEShieldGenerator::Destroy`: out of its shield first, then its end.
    assert_eq!(
        voices,
        [
            (create_id(b"nnv_shield_failed"), false),
            (create_id(b"shield_destroyed"), false)
        ]
    );
    run(&world, Hear::Frame, &mut effects, &mut fx, &mut voices);
    assert_eq!(
        plays(&fx).len(),
        before + 1,
        "the frame does not hear it again"
    );
    assert_eq!(voices.len(), 2, "once");
}

/// PT42's open item: the ships' companions name their `pilot_mesh`
/// (`FCliShip` +0x64), `generic_pilot`, a `[Simple]` the archetypes hold.
#[test]
fn the_ships_name_their_pilot_mesh() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was read");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let cli = CliArchDb::from_config(&data_root, &config);
    let pilot = create_id(b"generic_pilot");
    for ship in [b"he_fighter".as_slice(), b"he_elite", b"li_elite2"] {
        assert_eq!(cli.ship_pilot(create_id(ship)), Some(pilot));
    }
    assert!(
        data.archetypes.simples.contains_key(&pilot),
        "generic_pilot is a [Simple]"
    );
}

/// PT118, `CliEngineSetCruiseState(1)`: a disrupted cruise starts the
/// engine's `cruise_disrupt_effect` once on each of its nozzles
/// (`ge_lf_engine_01`, King's in Mission 1), and nothing more while the
/// disruption lasts.
#[test]
fn a_disrupted_cruise_sparks_at_every_nozzle() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let fighter = ship(&mut world, b"he_fighter", b"MSN01a_King", 0.0);
    let o = world.get(fighter).expect("ship");
    let id = o.simple.id;
    let nozzles = o
        .as_equipped()
        .and_then(|eq| eq.equipment.first(game_sim::equip::types::ENGINE))
        .and_then(|e| match &e.kind {
            EquipKind::Engine(e) => Some(e.nozzles.iter().filter(|n| n.sub_obj_id != 0).count()),
            _ => None,
        })
        .expect("the engine");
    assert!(nozzles > 0);
    let mut objects = ClientObjects::default();
    objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"he_fighter"),
            handle: Some(fighter),
            remote_physics: false,
        },
        &world,
    );
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds::default(),
    };
    let mut effects = SpaceEffects::default();
    let mut equip = EquipFx::default();
    let mut voices = Vec::new();
    let options = SpawnOptions {
        effects: true,
        particles: true,
    };
    let mut run = |world: &World| {
        let mut cx = EquipFxCx {
            world,
            objects: &objects,
            effects: &mut effects,
            db: &db,
            cli: &cli,
            options,
            fx: &mut fx,
            dt: 1.0 / 30.0,
            player_id: 0,
            voices: &mut voices,
            audio: 0,
        };
        equip.sync(&mut cx);
        equip.update(&mut cx);
        effects.particles.iter().count()
    };
    let cruise = |world: &mut World, engage: bool| {
        let instant = true;
        let _ = world.command(fighter, Command::EngageCruise { engage, instant });
    };
    let idle = run(&world);
    cruise(&mut world, true);
    assert_eq!(run(&world), idle, "cruising makes no new effect");
    cruise(&mut world, false);
    assert_eq!(run(&world), idle + nozzles, "one on each nozzle");
    assert_eq!(run(&world), idle + nozzles, "once");
}

/// PT133: the bounty hunters' heavy fighter loses the wing that carries one
/// of its two exhaust nozzles, a contrail and running lights. They end
/// while the wing is still in place (`CEquip::NotifyArchGroupDestroyed`
/// from `destroy_equipment`), so the piece that then comes off takes none
/// of them along; those of the other parts stay.
#[test]
fn a_wing_shot_off_takes_no_light_contrail_or_flame_along() {
    use game_sim::equip::{Fate, SubObjId};
    use game_sim::object::damage::DamageList;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    world.load_system(create_id(b"he01"));
    let h = ship(&mut world, b"bh_elite", b"gd_bh_bh_elite_loadout01", 0.0);
    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id: world.get(h).expect("ship").simple.id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"bh_elite"),
            handle: Some(h),
            remote_physics: false,
        },
        &world,
    );
    objects.activate_lights(&mut world, h, key);
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds::default(),
    };
    let mut effects = SpaceEffects::default();
    let mut equip = EquipFx::default();
    macro_rules! cx {
        () => {
            EquipFxCx {
                world: &world,
                objects: &objects,
                effects: &mut effects,
                db: &db,
                cli: &cli,
                options: SpawnOptions {
                    effects: true,
                    particles: true,
                },
                fx: &mut fx,
                dt: 1.0 / 30.0,
                player_id: 0,
                voices: &mut Vec::new(),
                audio: 0,
            }
        };
    }
    equip.sync(&mut cx!());
    // The live contrails' items and the nozzles' groups.
    let shown = |equip: &EquipFx| -> (Vec<SubObjId>, Vec<SubObjId>) {
        let (mut trails, mut nozzles) = (Vec::new(), Vec::new());
        for (&(_, id), w) in &equip.wrappers {
            match w {
                EquipFxWrapper::AttachedFx {
                    companion: Some(_), ..
                } => trails.push(id),
                EquipFxWrapper::Engine { nozzles: n, .. } => {
                    nozzles.extend(n.iter().map(|n| n.sub_obj_id));
                }
                _ => {}
            }
        }
        (trails, nozzles)
    };
    // Where each light's or contrail's hardpoint is.
    let part_of = |world: &World, id: SubObjId| {
        let eq = world.get(h).and_then(|o| o.equipped.as_deref()).unwrap();
        let mount = eq.equipment.by_id(id).and_then(|e| e.mount.clone());
        world.inst_to_sub_obj_id(h, mount.and_then(|m| m.instance))
    };
    let (trails, nozzles) = shown(&equip);
    let group = *nozzles
        .iter()
        .find(|&&g| neuron_core::id::sub_object::is_arch_group_id(g))
        .expect("a nozzle on a part that comes off");
    assert_eq!(nozzles.len(), 2);
    let other_trails: Vec<_> = trails
        .iter()
        .copied()
        .filter(|&t| part_of(&world, t) != group)
        .collect();
    assert_eq!(other_trails.len() + 1, trails.len());
    let lights = |objects: &ClientObjects| -> Vec<SubObjId> {
        objects.light_seeds[&key].iter().map(|s| s.equip).collect()
    };
    let before = lights(&objects);
    let other_lights: Vec<_> = before
        .iter()
        .copied()
        .filter(|&l| part_of(&world, l) != group)
        .collect();
    assert!(!other_lights.is_empty() && other_lights.len() < before.len());
    // The removed one's node stays in the list, emptied.
    let in_list = |effects: &SpaceEffects| {
        let nodes = &effects.object_lists[&key.watch()].nodes;
        nodes.iter().filter(|n| n.particle.is_some()).count()
    };
    let listed = in_list(&effects);

    let mut list = DamageList::default();
    list.add_damage_entry(group, 0.0, Fate::Separated);
    let _ = world.client_destroy_equipment(h, &list);
    objects.sweep_lights(&world, key);
    equip.hear_damage(Some(h), &mut cx!());
    let (trails, nozzles) = shown(&equip);
    assert_eq!(trails, other_trails);
    assert_eq!(nozzles.len(), 1, "one flame left");
    assert!(!nozzles.contains(&group));
    assert_eq!(lights(&objects), other_lights);
    assert_eq!(in_list(&effects), listed - 1, "the contrail left the list");
    let (separations, _) = world.client_destroy_groups(h, &list);
    assert_eq!(separations.len(), 1, "then the wing comes off");
}

/// PT182 (`FCliGunFx`, `FCliMineDropperFx` and `FCliCmDropperFx::notify`):
/// each weapon the player loses is announced once by its kind; a loss of
/// another ship, or of a dead player's, is not.
#[test]
fn a_lost_weapon_of_the_player_is_announced_by_its_kind() {
    use game_sim::equip::EquipKind;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was made");
        return;
    };
    let data_root = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&data_root, &config, None);
    let db = EffectArchDb::from_config(&data_root, &config, &|_| true, &mut data.strings);
    let cli = CliArchDb::from_config(&data_root, &config);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let data = Arc::new(data);
    let mut fx = Hosts {
        particles: Particles::default(),
        sounds: RecordingSounds::default(),
    };
    for (mine, alive) in [(true, true), (false, true), (true, false)] {
        let mut world =
            World::new(Arc::clone(&data), wc).with_assets(Assets::new(root.join("data")));
        world.load_system(create_id(b"he01"));
        let h = ship(&mut world, b"or_elite", b"MSN13_Playership", 0.0);
        let id = world.get(h).expect("ship").simple.id;
        let mut objects = ClientObjects::default();
        objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: create_id(b"or_elite"),
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
        let mut effects = SpaceEffects::default();
        let mut equip = EquipFx::default();
        let mut weapons = game_app::weapons_fx::WeaponsFx::default();
        // The frame's order (`space_state::sweep_weapons`), so that a second
        // voice for the same loss would be heard.
        let mut hear = |world: &World| {
            let mut voices = Vec::new();
            weapons.sync_launchers(world, &objects, &mut effects, &cli, &mut fx);
            let mut cx = EquipFxCx {
                world,
                objects: &objects,
                effects: &mut effects,
                db: &db,
                cli: &cli,
                options: SpawnOptions {
                    effects: true,
                    particles: true,
                },
                fx: &mut fx,
                dt: 1.0 / 30.0,
                player_id: if mine { id } else { id + 1 },
                voices: &mut voices,
                audio: 0,
            };
            weapons.destroyed_events(&mut cx);
            equip.sync(&mut cx);
            equip.hear_damage(Some(h), &mut cx);
            equip.update(&mut cx);
            (voices, weapons.launchers.len())
        };
        let (voices, mut held) = hear(&world);
        assert!(voices.is_empty() && held > 0);
        if !alive {
            world.get_mut(h).expect("ship").simple.hit_pts = 0.0;
        }
        let mut kinds = std::collections::BTreeSet::new();
        let launchers: Vec<_> = world
            .get(h)
            .and_then(|o| o.equipped.as_deref())
            .expect("its equipment")
            .equipment
            .iter()
            .filter_map(|e| {
                let line = match &e.kind {
                    EquipKind::MineDropper(_) => "mine_dropper_destroyed",
                    EquipKind::CmDropper(_) => "countermeasure_dropper_destroyed",
                    EquipKind::Gun(g) if g.auto_turret => "turret_destroyed",
                    EquipKind::Gun(g) => match g.launcher.projectile?.seeker {
                        0 => "gun_destroyed",
                        _ => "launcher_destroyed",
                    },
                    _ => return None,
                };
                Some((e.id, line))
            })
            .collect();
        for (item, line) in launchers {
            kinds.insert(line);
            world
                .get_mut(h)
                .and_then(|o| o.equipped.as_deref_mut())
                .and_then(|eq| eq.equipment.by_id_mut(item))
                .expect("the item")
                .destroy();
            let (heard, _) = hear(&world);
            let expected = [(create_id(line.as_bytes()), false)];
            let expected = if mine && alive { &expected[..] } else { &[] };
            assert_eq!(heard, expected, "{line}, mine {mine}, alive {alive}");
            // Once, and the weapon's client state goes with it.
            held -= 1;
            assert_eq!(hear(&world), (Vec::new(), held));
        }
        println!("{kinds:?}");
        assert!(kinds.len() >= 4, "{kinds:?}");
    }
}
