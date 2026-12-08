//! `SendServerLaunch` (`IClientImpl::SendServerLaunch`,
//! `client_iclient_space.cpp:1237-1281`) from a dock on the original data
//! (`outdir/`, decision O15) in the shared single-player world: the
//! player's ship launches from the dock (`LaunchFromDock`'s
//! `CShip::launch`), whose `LaunchAction` holds it on the ring's launch path
//! (PT18); another ship's launch, or a launch into open space, starts none.
//!
//! Without the data each prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::ClientReceiver;
use game_app::space_camera_script::SpaceCameraRequest;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::ToClient;
use game_sim::protocol::to_client::Launch;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A single-player world over `outdir/` with he01 and its solars loaded, two fighters
/// near Manhattan's docking ring and the ring.
fn world() -> Option<(World, [ObjHandle; 2], ObjHandle)> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let world_config = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world =
        World::new(Arc::new(data), world_config).with_assets(Assets::new(root.join("data")));
    let he01 = create_id(b"he01");
    world.load_system(he01);
    world.load_system_solars(he01);
    let ring = world.find(create_id(b"Dock_Ring_he01_01"))?;
    let mut ships = Vec::new();
    for x in [-33000.0, -32000.0] {
        let spawn = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            Vector::new(x, 3000.0, -28000.0),
            Matrix::IDENTITY,
        );
        ships.push(world.spawn_ship(he01, &spawn).ok()?);
    }
    Some((world, [ships[0], ships[1]], ring))
}

/// The receiver with the two ships and the ring registered, the first ship
/// the player's.
fn receiver(world: &World, ships: &[ObjHandle; 2], ring: ObjHandle) -> (ClientReceiver, [u32; 3]) {
    let mut r = ClientReceiver::new(false);
    r.login.connection_id = 1;
    r.objects.physics_active = true;
    let ship_ids = ships.map(|h| world.get(h).unwrap().simple.id);
    for (&h, &id) in ships.iter().zip(&ship_ids) {
        r.objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Ship,
                archetype: create_id(b"he_fighter"),
                handle: Some(h),
                remote_physics: false,
            },
            world,
        );
    }
    let ring_id = world.get(ring).unwrap().simple.id;
    r.objects.register(
        ClientObject {
            id: ring_id,
            kind: ClientObjectKind::Solar,
            archetype: create_id(b"dock_ring"),
            handle: Some(ring),
            remote_physics: false,
        },
        world,
    );
    r.player.character_id = ship_ids[0];
    (r, [ship_ids[0], ship_ids[1], ring_id])
}

fn launch(r: &mut ClientReceiver, world: &mut World, ship: u32, dock: u32) {
    launch_at(r, world, ship, dock, 1);
}

fn launch_at(r: &mut ClientReceiver, world: &mut World, ship: u32, dock: u32, index: u32) {
    let m = Launch {
        field_00: ship,
        field_04: dock,
        field_08: index,
        position: [-33366.5, 3.1, -28720.2],
        orientation: [1.0, 0.0, 0.0, 0.0],
    };
    r.deliver(Some(world), 1, ToClient::Server(m.into()));
}

#[test]
fn the_players_launch_from_a_ring_starts_its_launch_action() {
    let Some((mut world, ships, ring)) = world() else {
        println!("notice: outdir/ has no data; nothing launched");
        return;
    };
    let (mut r, ids) = receiver(&world, &ships, ring);
    assert_eq!(ids[2], 2_971_375_616, "Dock_Ring_he01_01's id");

    // Another ship's launch from the ring: LaunchFromDock returns at once.
    launch(&mut r, &mut world, ids[1], ids[2]);
    assert!(!world.is_launching(ships[1]));
    assert!(r.player.launch_acknowledged);
    assert!(
        r.player.space_scripts.is_empty(),
        "no camera for another ship"
    );

    // A launch into open space only places the ship.
    r.player.launch_acknowledged = false;
    launch(&mut r, &mut world, ids[0], 0);
    assert!(!world.is_launching(ships[0]));
    assert!(r.player.launch_placement.take().is_some());
    assert!(r.player.launch_acknowledged);

    // The player's launch from the ring: CShip::launch with the ring as
    // the base, its launch point 1 (a ring's), and no beam in single
    // player (the server placed the ship).
    r.player.launch_acknowledged = false;
    launch(&mut r, &mut world, ids[0], ids[2]);
    let action = world.launch_state(ships[0]).expect("the launch action");
    assert_eq!(action.base, ids[2]);
    assert_eq!(action.launch_type, 1);
    assert!(r.player.launch_placement.is_none());
    assert!(r.player.launch_acknowledged);
    // Its camera: the docking camera at the ring's launch camera of the
    // launch point's letter, `HPLaunchCamB` (D2039).
    let frame = world
        .hardpoint_world(ring, b"HPLaunchCamB")
        .expect("the ring's HPLaunchCamB");
    assert_eq!(
        r.player.space_scripts,
        [SpaceCameraRequest::Docking(frame.0, frame.1)]
    );
}

/// A launch point without its launch camera falls back to the docking
/// camera of the same letter: the ring has `HPLaunchCamB` and
/// `HPDockCamA` only, so launch point 0 takes `HPDockCamA`; a letter with
/// neither asks for the player's camera.
#[test]
fn a_launch_point_without_a_launch_camera_takes_its_dock_camera() {
    let Some((mut world, ships, ring)) = world() else {
        println!("notice: outdir/ has no data; nothing launched");
        return;
    };
    let (mut r, ids) = receiver(&world, &ships, ring);
    assert!(world.hardpoint_world(ring, b"HPLaunchCamA").is_none());
    let frame = world
        .hardpoint_world(ring, b"HPDockCamA")
        .expect("the ring's HPDockCamA");
    launch_at(&mut r, &mut world, ids[0], ids[2], 0);
    assert_eq!(
        std::mem::take(&mut r.player.space_scripts),
        [SpaceCameraRequest::Docking(frame.0, frame.1)]
    );
    launch_at(&mut r, &mut world, ids[0], ids[2], 2);
    assert_eq!(
        r.player.space_scripts,
        [SpaceCameraRequest::Mode(b"player")]
    );
}
