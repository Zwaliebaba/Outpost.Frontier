//! From how far a planet is marked on the map (`HudCameraScanVisits`,
//! `space_camera_game.cpp:579-768`) on the original data (`outdir/`,
//! decision O15): within seven of its radii of its surface.
//!
//! Without the data it prints a notice.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use game_app::hud::visits::VisitScan;
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{KindData, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

#[test]
fn a_planet_is_discovered_within_seven_radii() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was discovered");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let world_config = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world =
        World::new(Arc::new(data), world_config).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he02");
    world.load_system(system);
    world.load_system_solars(system);
    // Planet California Minor, 2562.5 m with its atmosphere.
    let california = create_id(b"he02_02");
    let mut objects = ClientObjects::default();
    let mut at = None;
    for h in world.objects_in(system) {
        let o = world.get(h).expect("the solar");
        let KindData::Solar(_) = &o.data else {
            continue;
        };
        if o.simple.id == california {
            at = Some(o.engine.position);
        }
        let object = ClientObject {
            id: o.simple.id,
            kind: ClientObjectKind::Solar,
            archetype: 0,
            handle: Some(h),
            remote_physics: false,
        };
        objects.register(object, &world);
    }
    objects.rebuild_spatial(&world);
    let at = at.expect("the planet");
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(0.0, 90000.0, 0.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("the ship");
    let reach = 2562.5 * 8.0;
    for (distance, found) in [(reach + 10.0, false), (reach - 10.0, true)] {
        let place = Vector::new(at.x, at.y + distance, at.z);
        world.beam_object(ship, place, Matrix::IDENTITY);
        let mut visited = BTreeMap::new();
        VisitScan::default().update(1.0, false, &mut world, &objects, Some(ship), &mut visited);
        assert_eq!(visited.contains_key(&california), found, "{distance} m");
    }
}
