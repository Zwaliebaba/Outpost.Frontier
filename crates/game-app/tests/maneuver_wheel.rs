//! `HUD_Maneuvers::OnEvent`'s mouse wheel (event 4, `GetClientMouseWheel`)
//! over the original data (`outdir/`, decision O15): each notch steps the
//! player's throttle by 0.2 toward the wheel's sign, clamped to 0 and 1
//! (`hud_maneuvers.cpp:470-490`), through `maneuver_input::apply`.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::hud::maneuver_input::{BarState, ManeuverCommand, apply};
use game_app::player_behavior::{PlayerFlight, PlayerShip};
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
fn the_wheel_steps_the_throttle_by_a_fifth() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    world.load_system(system);
    // A player's ship (`is_player`, from the owner): free flight takes its
    // player's throttle.
    let mut spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::new(0.0, 0.0, 0.0),
        Matrix::IDENTITY,
    );
    spawn.owner_player = 1;
    let ship = world.spawn_ship(system, &spawn).expect("the ship");
    let graph = world.data().state_graphs.find(b"Player", GraphType::Leader);
    assert!(world.create_behavior_interface(ship, graph));
    for _ in 0..30 {
        world.step(system, 1.0 / 30.0);
    }
    // Free flight (0x13), the behaviour that takes the player's throttle.
    let _ = world.with_behavior_manager(ship, |m, w| {
        m.set_current_behavior(w, ship, 0x13, true, None)
    });
    assert_eq!(
        world.behavior_manager(ship).map(|m| m.state.behavior),
        Some(0x13)
    );
    let mut bar = BarState::default();
    let mut throttle = |world: &mut World, wheel: i32| {
        let _ = apply(
            world,
            Some(ship),
            &mut bar,
            &[ManeuverCommand::ThrottleStep(wheel)],
            0.0,
            1.0 / 30.0,
            &mut Vec::new(),
            &mut Default::default(),
        );
        // The behaviour takes the throttle at its tick.
        for _ in 0..2 {
            world.step(system, 1.0 / 30.0);
        }
        PlayerFlight::default().last_throttle(&PlayerShip {
            world,
            ship: Some(ship),
        })
    };
    // Up from 0 in fifths (the float sums), clamped at 1; a zero delta
    // changes nothing; down in fifths, clamped at 0.
    let start = throttle(&mut world, 0);
    assert_eq!(start, 0.0);
    let mut up = Vec::new();
    for _ in 0..6 {
        up.push(throttle(&mut world, 1));
    }
    assert!((up[0] - 0.2).abs() < 1e-6, "{up:?}");
    assert!((up[3] - 0.8).abs() < 1e-6, "{up:?}");
    assert_eq!(up[5], 1.0, "{up:?}");
    assert_eq!(throttle(&mut world, 0), 1.0);
    let down = throttle(&mut world, -3);
    assert!((down - 0.8).abs() < 1e-6, "{down}");
    for _ in 0..5 {
        throttle(&mut world, -1);
    }
    assert_eq!(throttle(&mut world, -1), 0.0);
}
