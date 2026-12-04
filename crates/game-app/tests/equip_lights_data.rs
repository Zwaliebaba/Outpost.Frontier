//! The running lights over the original data (`outdir/`, decision O15;
//! P5.4b, `crate::equip_light`).
//!
//! - `a_fighters_active_lights_are_seeded_and_blink`: the `[Light]`
//!   companions load with `inherit` (`SlowSmallBlue` from `SmallBlue`, a
//!   two-second period); a he_fighter's active lights (its headlight and
//!   four running lights; the docking lights are off) are activated in
//!   the equipment's order, each on the instance its hardpoint was found
//!   on with two draws of the client's `rand()`, and their blink runs.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::equip_light::{EquipLight, LightArchDb};
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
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

    let mut data = GameData::new();
    data.load(&source, &config, None);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    world.load_system(system);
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
    let count = objects.activate_lights(&world, ship, key);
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
