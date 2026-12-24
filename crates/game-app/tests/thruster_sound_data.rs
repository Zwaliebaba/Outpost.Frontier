//! The sound of a ship's thrusters on the original data (`outdir/`,
//! decision O15): it plays while they push, at their mounts and as loud as
//! they push, inside the player's cockpit without a place, and ends with
//! the ship (`CliThrusterSound`, `menu_sound_arch.cpp`).
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::fx_host::{Hosts, RecordingSounds};
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::player_behavior::PlayerShip;
use game_app::space_frame::{LocalPlayer, simulate};
use game_app::thruster_sound::{ThrusterCx, ThrusterSounds};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use neuron_client::render::effects::host::{FxCreateError, FxHandle, ParticleHost, ParticleVis};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// No particle system.
struct Particles;

impl ParticleHost for Particles {
    fn create(&mut self, _: &ParticleVis) -> Result<FxHandle, FxCreateError> {
        Ok(FxHandle(1))
    }
    fn cleanup(&mut self, _: FxHandle) {}
    fn release_vis(&mut self, _: &ParticleVis) {}
    fn dispatch(&mut self, _: FxHandle, _: u32) {}
    fn finished(&mut self, _: FxHandle, _: u32) -> bool {
        false
    }
    fn set_intensity(&mut self, _: FxHandle, _: f32) {}
    fn set_lod(&mut self, _: FxHandle, _: f32) {}
    fn place(&mut self, _: FxHandle, _: &[f32; 12]) {}
    fn compose(&mut self, _: FxHandle) {}
    fn update(&mut self, _: FxHandle, _: f32) {}
    fn draw(&mut self, _: FxHandle) {}
    fn report(&mut self, _: String) {}
}

const DT: f32 = 1.0 / 30.0;

#[test]
fn the_afterburner_is_heard_while_it_pushes() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was heard");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let k = data.constants.thruster.clone();
    let (exterior, interior) = (k.exterior_sound_name.0, k.interior_sound_name.0);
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
    let mut fx = Hosts {
        particles: Particles,
        sounds: RecordingSounds {
            known: vec![exterior, interior],
            ..RecordingSounds::default()
        },
    };
    let mut sounds = ThrusterSounds::default();
    // One frame: the ships' updates, the physics, the sound's velocity.
    // What the sounds were told, and which of the two plays.
    let mut frame = |world: &mut World, objects: &ClientObjects, first_person: bool| {
        fx.sounds.calls.clear();
        sounds.update(&mut ThrusterCx {
            world,
            objects,
            fx: &mut fx,
            player_id: id,
            connection: 1,
            first_person,
        });
        let _ = simulate(world, objects, he01, player, DT, &mut Default::default());
        sounds.follow(world, &mut fx);
        let playing: Vec<bool> = fx.sounds.sources.iter().map(|s| s.0 > 0 && s.2).collect();
        (fx.sounds.calls.clone(), playing)
    };
    let burn = |world: &mut World, on: bool| {
        PlayerShip {
            world,
            ship: Some(fighter),
        }
        .afterburner(on);
    };
    let start = |source: usize, id: u32| format!("start {source} {id:#x} 0");
    let starts = |calls: &[String]| -> Vec<String> {
        let started = calls.iter().filter(|c| c.starts_with("start"));
        started.cloned().collect()
    };

    // The ship has a thruster: its sound is made, coned, and silent.
    let (calls, playing) = frame(&mut world, &objects, false);
    assert!(
        calls.contains(&"cone 0 60 220 -10".to_string()),
        "{calls:?}"
    );
    assert_eq!(playing, [false, false]);

    // It pushes from the next physics step on, and the update after hears it.
    burn(&mut world, true);
    let (_, playing) = frame(&mut world, &objects, false);
    assert_eq!(playing, [false, false]);
    let (calls, playing) = frame(&mut world, &objects, false);
    assert_eq!(starts(&calls), [start(0, exterior)]);
    assert_eq!(playing, [true, false]);
    // At the thruster's mount, behind the ship's middle (which looks along
    // -z), at the force's volume and with the ship's velocity.
    let place = calls.iter().find(|c| c.starts_with("world 0")).unwrap();
    let z = place.trim_end_matches(']').rsplit(", ").next().unwrap();
    assert!((1.0..15.0).contains(&z.parse::<f32>().unwrap()), "{place}");
    let force = world.get(fighter).unwrap().equipped.as_deref().unwrap();
    let force = force
        .equipment
        .iter()
        .find_map(|e| match &e.kind {
            game_sim::equip::EquipKind::Thruster(t) => Some(t.max_force),
            _ => None,
        })
        .unwrap();
    assert!(force > k.max_volume_force, "{force}");
    assert!(calls.contains(&"attenuation 0 0".to_string()), "{calls:?}");
    let v = world.velocity(fighter).to_words();
    assert!(v[2] < 0.0);
    assert!(calls.contains(&format!("velocity 0 {v:?}")), "{calls:?}");
    // Its cone opens straight behind the ship, wherever the ship turns.
    assert!(
        calls.contains(&"direction 0 [0.0, 0.0, 1.0]".to_string()),
        "{calls:?}"
    );
    world.add_to_angular_velocity_os(fighter, Vector::new(0.0, 6.0, 0.0));
    let (calls, playing) = frame(&mut world, &objects, false);
    let behind = world.get(fighter).unwrap().engine.orientation.m;
    let behind = [behind[0][2], behind[1][2], behind[2][2]];
    assert!(behind[0] > 0.1, "{behind:?}");
    assert!(
        calls.contains(&format!("direction 0 {behind:?}")),
        "{calls:?}"
    );
    assert!(starts(&calls).is_empty(), "it plays on");
    assert_eq!(playing, [true, false]);

    // Into the cockpit: the outer sound stops, the inner one starts with the
    // next update. And back.
    let (_, playing) = frame(&mut world, &objects, true);
    assert_eq!(playing, [false, false]);
    let (calls, playing) = frame(&mut world, &objects, true);
    assert_eq!(starts(&calls), [start(1, interior)]);
    assert_eq!(playing, [false, true]);
    assert_eq!(frame(&mut world, &objects, true).1, [false, true]);
    assert_eq!(frame(&mut world, &objects, false).1, [false, false]);
    assert_eq!(frame(&mut world, &objects, false).1, [true, false]);

    // Off: silent with the next update.
    burn(&mut world, false);
    assert_eq!(frame(&mut world, &objects, false).1, [false, false]);

    // The ship goes with its afterburner on: so does its sound.
    burn(&mut world, true);
    frame(&mut world, &objects, false);
    assert_eq!(frame(&mut world, &objects, false).1, [true, false]);
    let (calls, _) = frame(&mut world, &ClientObjects::default(), false);
    assert!(calls.contains(&"stop 0".to_string()), "{calls:?}");
    assert!(calls.contains(&format!("release {exterior:#x}")));
    assert!(fx.sounds.sources.iter().all(|s| s.0 == 0), "released");
}
