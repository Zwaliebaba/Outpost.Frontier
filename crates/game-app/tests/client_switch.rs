//! The jump slots of the single-player client over the original data
//! (`outdir/`, decision O15; work package P5.6, D1425).
//!
//! - `an_airlock_arrival_puts_the_ship_at_the_pose`: `SendServerSystemSwitchIn`
//!   without the jump type bits brings the client's ship in through the
//!   airlock (`CShip::airlock_in` on the shared world's ship): it stands at
//!   the arrival position, and the call is logged as the C++ proxy logs it.
//! - `a_switch_out_without_the_ship_only_logs`: the switch out of a ship
//!   the client does not know logs the call and changes nothing.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::ClientReceiver;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::protocol::ToClient;
use game_sim::protocol::to_client::{SystemSwitchIn, SystemSwitchOut};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn world() -> Option<(World, u32)> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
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
    Some((world, system))
}

#[test]
fn an_airlock_arrival_puts_the_ship_at_the_pose() {
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::new(0.0, 0.0, 0.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("the ship");
    let id = world.get(ship).expect("ship").simple.id;
    let mut r = ClientReceiver::new(true);
    r.objects.physics_active = true;
    r.objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: 0,
            handle: Some(ship),
            remote_physics: false,
        },
        &world,
    );
    let arrival = SystemSwitchIn {
        field_00: id,
        field_04: 0,
        position: [1000.0, -50.0, 250.0],
        orientation: [1.0, 0.0, 0.0, 0.0],
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(arrival.into()));
    let at = world.get(ship).expect("ship").engine.position;
    assert_eq!(at, Vector::new(1000.0, -50.0, 250.0));
    let lines = r
        .log
        .as_ref()
        .map(|l| l.lines().to_vec())
        .unwrap_or_default();
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].contains(r#""slot":58,"m":"SendServerSystemSwitchIn""#),
        "{}",
        lines[0]
    );
    assert!(r.unported_effects.is_empty(), "{:?}", r.unported_effects);
}

#[test]
fn a_switch_out_without_the_ship_only_logs() {
    let mut r = ClientReceiver::new(true);
    let out = SystemSwitchOut {
        field_00: 0x44,
        field_04: 0x55,
    };
    r.deliver(None, 1, ToClient::Server(out.into()));
    let lines = r
        .log
        .as_ref()
        .map(|l| l.lines().to_vec())
        .unwrap_or_default();
    assert_eq!(
        lines,
        [
            r#"{"frame":0,"seq":1,"slot":57,"m":"SendServerSystemSwitchOut","a":{"ClientId":1,"Info":"4400000055000000"}}"#
        ]
    );
    assert_eq!(r.player.pending_jump_system, 0);
    assert!(r.unported.is_empty() && r.unported_effects.is_empty());
}
