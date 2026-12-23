//! The running lights over the original data (`outdir/`, decision O15;
//! P5.4b, `crate::equip_light`).
//!
//! - `a_fighters_active_lights_are_seeded_and_blink`: the `[Light]`
//!   companions load with `inherit` (`SlowSmallBlue` from `SmallBlue`, a
//!   two-second period); a he_fighter's active lights (its headlight and
//!   four running lights; the docking lights are off) are activated in
//!   the equipment's order, each on the instance its hardpoint was found
//!   on with two draws of the client's `rand()`, and their blink runs.
//! - `a_docking_light_comes_and_goes_with_its_switch`: the docking lights
//!   switched on in the world draw there, at the switch, and join the
//!   lights; switched off they go; without the client's object nothing is
//!   drawn (PT145).
//! - `a_remote_servers_switch_lights_the_docking_lights`: the same from
//!   the message of a remote server, for any ship, the player's own too.
//! - `a_mission_solars_lights_are_seeded_when_it_is_announced`: so are
//!   those of a solar the server announces.
//!
//! Without the data they print a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::equip_light::{EquipLight, LightArchDb};
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects, GameobjKey};
use game_app::receiver::ClientReceiver;
use game_sim::data::archetype::equipment::EquipmentKind;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::equip::types;
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, SolarSpawn, WorldConfig};
use game_sim::object::{Command, ObjHandle};
use game_sim::protocol::ToClient;
use game_sim::protocol::common::ActivateEquip;
use game_sim::protocol::records::CreateObject;
use game_sim::protocol::to_client::CreateSolar;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::rng::CrtRand;
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A single-player world over the original data with `system` loaded.
fn world_in(config: &DataConfig, system: &[u8]) -> (World, u32) {
    let root = outdir();
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), config, None);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(system);
    world.load_system(system);
    (world, system)
}

#[test]
fn a_fighters_active_lights_are_seeded_and_blink() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let db = LightArchDb::from_config(&source, &config);
    let blue = db.records[&create_id(b"SlowSmallBlue")];
    assert_eq!(blue.avg_delay, 2.0, "its own");
    assert_eq!(blue.blink_duration, 3.0);
    let small_blue = db.records[&create_id(b"SmallBlue")];
    assert_eq!(blue.color, small_blue.color, "inherited");
    assert_ne!(blue.color, [0.0; 3]);
    let special = db.records[&create_id(b"LargeWhiteSpecial")];
    assert_eq!(
        special.glow_color, [1.0; 3],
        "glow_color before color stays"
    );
    assert_eq!(special.bulb_size, 0.7);

    let (mut world, system) = world_in(&config, b"fp7");
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(3000.0, 0.0, 3000.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("he_fighter spawns");
    let mut objects = ClientObjects::default();
    let key = objects.register(
        ClientObject {
            id: world.get(ship).expect("the ship").simple.id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"he_fighter"),
            handle: Some(ship),
            remote_physics: false,
        },
        &world,
    );
    let before = objects.rand.clone();
    let count = objects.activate_lights(&mut world, ship, key);
    let seeds = objects.light_seeds[&key].clone();
    let archs: Vec<u32> = seeds.iter().map(|s| s.arch).collect();
    assert_eq!(count, 5, "{archs:?}");
    assert_eq!(archs[0], create_id(b"LargeWhiteSpecial"));
    assert!(archs[1..].iter().all(|&a| a == create_id(b"SlowSmallBlue")));
    assert!(
        seeds.iter().all(|s| s.instance.is_some()),
        "each on its part"
    );
    let mut expected = before;
    for s in &seeds {
        assert_eq!(s.period_rand, expected.rand());
        assert_eq!(s.phase_rand, expected.rand());
    }
    assert_eq!(objects.rand, expected, "two draws a light");

    let mut light = EquipLight::new(key, seeds[1], db.records[&seeds[1].arch]);
    assert!(light.blink_rate > 0.0, "a running light blinks");
    let phases: Vec<f32> = (0..90)
        .map(|_| {
            light.tick(1.0 / 30.0);
            light.blink_brightness
        })
        .collect();
    assert!(phases.iter().any(|&b| b > 0.5) && phases.iter().all(|&b| (0.0..=1.0).contains(&b)));
    let steady = EquipLight::new(key, seeds[0], db.records[&seeds[0].arch]);
    assert_eq!(steady.blink_rate, 0.0, "the headlight does not blink");
    objects.unregister(key);
    assert!(
        !objects.light_seeds.contains_key(&key),
        "its lights go with it"
    );
}

/// A he_fighter in the li_p loadout, which has two docking lights.
fn fighter(world: &mut World, system: u32, x: f32) -> ObjHandle {
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(x, 0.0, 3000.0),
        Matrix::IDENTITY,
    );
    world.spawn_ship(system, &spawn).expect("he_fighter spawns")
}

fn register(objects: &mut ClientObjects, world: &World, h: ObjHandle) -> GameobjKey {
    objects.register(
        ClientObject {
            id: world.get(h).expect("the ship").simple.id,
            kind: ClientObjectKind::Ship,
            archetype: create_id(b"he_fighter"),
            handle: Some(h),
            remote_physics: false,
        },
        world,
    )
}

/// The docking lights of `h` (`CELightEquip`'s `bDockingLight`), in the
/// equipment's order.
fn docking_lights(world: &World, h: ObjHandle) -> Vec<u16> {
    let eq = world.get(h).and_then(|o| o.equipped.as_deref()).unwrap();
    let archs = &world.data().archetypes.equipment;
    eq.equipment
        .traverse(types::LIGHT, false)
        .into_iter()
        .filter_map(|slot| eq.equipment.get(slot))
        .filter(|e| {
            matches!(
                archs[&e.arch_id].kind,
                EquipmentKind::Light {
                    docking_light: true,
                    ..
                }
            )
        })
        .map(|e| e.id)
        .collect()
}

#[test]
fn a_docking_light_comes_and_goes_with_its_switch() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let (mut world, system) = world_in(&config, b"fp7");
    let ship = fighter(&mut world, system, 3000.0);
    let docking = docking_lights(&world, ship);
    assert_eq!(docking.len(), 2);
    let mut objects = ClientObjects::default();
    // Single player: one `rand()` for the world and the client.
    objects.rand.link(&world.rng().share());
    let switch = |world: &mut World, on: bool| {
        for &id in &docking {
            let _ = world.command(ship, Command::ActivateEquip(id, on));
        }
    };

    // The client doesn't have the ship yet.
    let mut expected = CrtRand::with_seed(77);
    world.rng().seed(77);
    switch(&mut world, true);
    switch(&mut world, false);
    assert_eq!(*world.rng(), expected);

    let key = register(&mut objects, &world, ship);
    let count = objects.activate_lights(&mut world, ship, key);
    for _ in 0..2 * count {
        let _ = expected.rand();
    }
    let running = objects.light_seeds[&key].clone();
    assert_eq!(running.len(), 5, "the docking lights are off");

    // On: two draws a light inside the switch, before anything else draws.
    switch(&mut world, true);
    let draws: Vec<[i32; 2]> = (0..2).map(|_| [expected.rand(), expected.rand()]).collect();
    assert_eq!(*world.rng(), expected, "drawn by the switch");
    switch(&mut world, true);
    objects.follow_lights(&mut world);
    assert_eq!(*world.rng(), expected, "a light that is on stays as it is");
    let seeds = objects.light_seeds[&key].clone();
    assert_eq!(seeds[..5], running[..]);
    for ((seed, &id), draw) in seeds[5..].iter().zip(&docking).zip(&draws) {
        assert_eq!(seed.equip, id);
        assert_eq!([seed.period_rand, seed.phase_rand], *draw);
        assert!(seed.instance.is_some(), "on its part");
    }
    let db = LightArchDb::from_config(&Host::new(root.join("data")), &config);
    let red = EquipLight::new(key, seeds[5], db.records[&seeds[5].arch]);
    assert!(red.arch.color[0] > red.arch.color[1] && red.blink_rate > 0.0);

    // Off: gone, with nothing drawn.
    switch(&mut world, false);
    objects.follow_lights(&mut world);
    assert_eq!(objects.light_seeds[&key], running);
    assert_eq!(*world.rng(), expected);

    // Off and on again between two frames: a new light, not the old one.
    switch(&mut world, true);
    objects.follow_lights(&mut world);
    let first = objects.light_seeds[&key].clone();
    switch(&mut world, false);
    switch(&mut world, true);
    objects.follow_lights(&mut world);
    let second = objects.light_seeds[&key].clone();
    assert_eq!((first.len(), second.len()), (7, 7));
    assert_ne!(first[5], second[5]);

    // The client left the system: its wrappers are gone, the ship is not.
    objects.clear_except(&[]);
    world.keep_client_lights(None);
    assert!(objects.light_seeds.is_empty());
    world.rng().seed(77);
    switch(&mut world, false);
    switch(&mut world, true);
    assert_eq!(*world.rng(), CrtRand::with_seed(77));
    assert!(world.take_light_switches().is_empty());
}

#[test]
fn a_remote_servers_switch_lights_the_docking_lights() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let (mut world, system) = world_in(&config, b"fp7");
    let own = fighter(&mut world, system, 3000.0);
    let other = fighter(&mut world, system, 3500.0);
    let mut receiver = ClientReceiver::new(false);
    receiver.single_player = false;
    receiver.player.character_id = world.get(own).unwrap().simple.id;
    for ship in [own, other] {
        let key = register(&mut receiver.objects, &world, ship);
        assert_eq!(receiver.objects.activate_lights(&mut world, ship, key), 5);
        let object_id = world.get(ship).unwrap().simple.id;
        for (active, lights) in [(1, 7), (0, 5)] {
            for equip_id in docking_lights(&world, ship) {
                let message = ActivateEquip {
                    object_id,
                    equip_id,
                    active,
                };
                receiver.deliver(Some(&mut world), 1, ToClient::Common(message.into()));
            }
            receiver.objects.follow_lights(&mut world);
            assert_eq!(receiver.objects.light_seeds[&key].len(), lights);
        }
    }
}

/// `FClientSolarGameobj::Slot170` makes the equipment wrappers of a solar
/// the server announces (`SendServerCreateSolar`) as a ship's are made:
/// Mission 7's battleship `sluthammer1` has five active lights, so ten
/// draws.
#[test]
fn a_mission_solars_lights_are_seeded_when_it_is_announced() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let (mut world, system) = world_in(&config, b"fr09");
    let archetype = create_id(b"MSN_d_r_battleship");
    let id = create_id(b"sluthammer1");
    let spawn = SolarSpawn {
        archetype,
        loadout: create_id(b"MSN07_Veilborn_Dornmark_Battleship"),
        nickname: id,
        position: Vector::new(-22187.0, 150.0, -18508.0),
        dynamic: true,
        ..SolarSpawn::default()
    };
    let _ = world.spawn_solar(system, &spawn).expect("the battleship");
    let mut receiver = ClientReceiver::new(true);
    let mut expected = receiver.objects.rand.clone();
    let message = CreateSolar {
        object: CreateObject {
            obj_id: id,
            archetype: world.data().archetypes.large_to_small(archetype),
            ..CreateObject::default()
        },
        ..CreateSolar::default()
    };
    receiver.deliver(Some(&mut world), 1, ToClient::Server(message.into()));
    let (key, _) = receiver.objects.find(id, 0).expect("registered");
    let seeds = &receiver.objects.light_seeds[&key];
    assert_eq!(seeds.len(), 5);
    for s in seeds {
        assert_eq!(s.period_rand, expected.rand());
        assert_eq!(s.phase_rand, expected.rand());
    }
    assert_eq!(receiver.objects.rand, expected, "two draws a light");
}
