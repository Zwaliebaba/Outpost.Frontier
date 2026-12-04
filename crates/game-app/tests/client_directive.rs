//! `SendServerSetDirective` (IClient slot 100) on the single-player
//! client over the original data (`outdir/`, decision O15): the server's
//! directive for the player's ship (a mission's `Act_PobjIdle`, a follow, a
//! cancel) reaches the ship's behaviour manager on the shared world, as
//! `client_iclient_space.cpp:1771-1874` sets it.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::ClientReceiver;
use game_sim::ai::state_graph::GraphType;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::protocol::to_client::{Directive, SetDirective};
use game_sim::protocol::{ServerMessage, ToClient};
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

fn send(r: &mut ClientReceiver, world: &mut World, directive: Directive) {
    r.deliver(
        Some(world),
        1,
        ToClient::Server(ServerMessage::SetDirective(SetDirective { directive })),
    );
}

#[test]
fn the_servers_directive_reaches_the_players_ship() {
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
    world.get_mut(ship).expect("ship").simple.owner_player = 1;
    // The ship's slot 92: its behaviour interface for the Player graph.
    let graph = world.data().state_graphs.find(b"Player", GraphType::Leader);
    assert!(world.create_behavior_interface(ship, graph));
    let mut r = ClientReceiver::new(true);
    r.player.character_id = id;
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
    let directive = |w: &World| {
        w.behavior_manager(ship)
            .map(|m| m.state.directive)
            .expect("the manager")
    };

    // Kind 5, `Act_PobjIdle`: the idle directive {1, 0, 6}.
    send(
        &mut r,
        &mut world,
        Directive {
            field_00: 5,
            ..Directive::default()
        },
    );
    assert_eq!(directive(&world), [1, 0, 6]);

    // Kind 3, a follow: {1, 0, 0x11}.
    send(
        &mut r,
        &mut world,
        Directive {
            field_00: 3,
            field_28: id,
            field_2c: 100.0,
            ..Directive::default()
        },
    );
    assert_eq!(directive(&world), [1, 0, 0x11]);

    // Kind 0, a cancel: {0, 0, 0} (the cancel clears the type).
    send(&mut r, &mut world, Directive::default());
    assert_eq!(directive(&world), [0, 0, 0]);

    // The proxy logged each call.
    let lines = r.log.take().map(|mut l| l.take_lines()).unwrap_or_default();
    let calls = lines
        .iter()
        .filter(|l| l.contains("\"SendServerSetDirective\""))
        .count();
    assert_eq!(calls, 3, "{lines:#?}");
}
