//! The keys "engine kill" (Z) and "cruise" (Shift+W) one after the other
//! over the original data (`outdir/`, decision O15): the cruise brings the
//! engine back whole. Its first command is the throttle
//! (`CShip::set_throttle`, `common_cship.cpp:2132`), which switches an
//! inactive engine on through `CEEngine::Activate`, with its controller.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::hud::maneuver_input::{BarState, ManeuverCommand, apply};
use game_sim::ai::state_graph::GraphType;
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
fn cruise_after_an_engine_kill_flies() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player: true,
        server_physics: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    world.load_system(system);
    let mut spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::ZERO,
        Matrix::IDENTITY,
    );
    spawn.owner_player = 1;
    let ship = world.spawn_ship(system, &spawn).expect("the ship");
    let graph = world.data().state_graphs.find(b"Player", GraphType::Leader);
    assert!(world.create_behavior_interface(ship, graph));
    let _ = world.with_behavior_manager(ship, |m, w| {
        m.set_current_behavior(w, ship, 0x13, true, None)
    });
    let mut bar = BarState::default();
    // The key, then `seconds` of flight; the speed at the end.
    let mut press = |world: &mut World, command: ManeuverCommand, seconds: usize| {
        let _ = apply(
            world,
            Some(ship),
            &mut bar,
            &[command],
            0.0,
            1.0 / 30.0,
            &mut Vec::new(),
            &mut Default::default(),
        );
        for _ in 0..seconds * 30 {
            world.step(system, 1.0 / 30.0);
        }
        let v = world.velocity(ship);
        (v.x * v.x + v.y * v.y + v.z * v.z).sqrt()
    };
    let flying = press(&mut world, ManeuverCommand::ThrottleStep(1), 10);
    let killed = press(&mut world, ManeuverCommand::ToggleEngine, 10);
    let cruising = press(&mut world, ManeuverCommand::ToggleCruise, 20);
    assert!(flying > 10.0, "the engine pushes: {flying} m/s");
    println!("# {flying} m/s, {killed} after the engine kill, {cruising} in cruise");
    assert!(cruising > 200.0, "the cruise flies: {cruising} m/s");
}
