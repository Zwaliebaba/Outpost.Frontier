//! `SendServerLand` (`IClientImpl::SendServerLand`,
//! `client_iclient_space.cpp:1199-1236`) on ships of the original data
//! (`outdir/`, decision O15) in the shared single-player world: at a dock,
//! the player's ship enters the dock's docking-point base and any other
//! ship is owned by the client's connection (`SetOwnerPlayer`).
//!
//! Without the data each prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::ClientReceiver;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::ToClient;
use game_sim::protocol::to_client::{CharacterRecord, Land};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A single-player world over `outdir/` with he01 loaded and three
/// fighters in it, none owned.
fn world() -> Option<(World, [ObjHandle; 3])> {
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
    let mut ships = Vec::new();
    for x in [15000.0, 14000.0, 13000.0] {
        let spawn = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            Vector::new(x, 3000.0, -25000.0),
            Matrix::IDENTITY,
        );
        ships.push(world.spawn_ship(he01, &spawn).ok()?);
    }
    Some((world, [ships[0], ships[1], ships[2]]))
}

/// The receiver with the three registered, the first the player's.
fn receiver(world: &World, ships: &[ObjHandle; 3]) -> (ClientReceiver, [u32; 3]) {
    let mut r = ClientReceiver::new(false);
    r.login.connection_id = 1;
    r.login.selected = Some(CharacterRecord {
        base_id: 7,
        location_id: 9,
        ..CharacterRecord::default()
    });
    r.objects.physics_active = true;
    let ids = ships.map(|h| world.get(h).unwrap().simple.id);
    for (&h, &id) in ships.iter().zip(&ids) {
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
    r.player.character_id = ids[0];
    (r, ids)
}

#[test]
fn a_land_at_a_dock_enters_its_base_or_owns_the_ship() {
    let Some((mut world, ships)) = world() else {
        println!("notice: outdir/ has no data; nothing landed");
        return;
    };
    // The third fighter stands in for the dock: its docking point's base.
    world
        .get_mut(ships[2])
        .unwrap()
        .equipped
        .as_deref_mut()
        .expect("a ship is a CEqObj")
        .docking_point_base = 0x1234_5678;
    let (mut r, ids) = receiver(&world, &ships);
    let land = |r: &mut ClientReceiver, world: &mut World, ship: u32| {
        let m = Land {
            field_00: ship,
            field_04: ids[2],
            field_08: 0xabd2_2f43,
        };
        r.deliver(Some(world), 1, ToClient::Server(m.into()));
    };

    // Another ship: owned by the connection, the player's base unchanged.
    assert_eq!(world.get(ships[1]).unwrap().simple.owner_player, 0);
    land(&mut r, &mut world, ids[1]);
    assert_eq!(world.get(ships[1]).unwrap().simple.owner_player, 1);
    assert_eq!(r.player.space_next_state, 0);
    assert_eq!(r.login.selected.as_ref().unwrap().base_id, 7);

    // The player's ship: EnterBaseFromDock with the dock's base, not the
    // message's; its owner is not touched.
    land(&mut r, &mut world, ids[0]);
    let selected = r.login.selected.as_ref().unwrap();
    assert_eq!((selected.base_id, selected.location_id), (0x1234_5678, 0));
    assert_eq!(r.player.space_next_state, 4);
    assert_eq!(r.player.pending_land_base, 0);
    assert_eq!(world.get(ships[0]).unwrap().simple.owner_player, 0);
}

/// `SetPlayerBaseIdbaseline(base)` also makes the base's system the
/// player's (`character_select_equip.cpp:468`): landing the player's ship
/// at a he01 base after NEW GAME's opening (another system) moves the
/// record's system to he01, which the client's physics then steps once in
/// space again (PT9: without it nothing in he01 moved after the launch).
#[test]
fn a_land_at_a_base_makes_its_system_the_players() {
    let Some((mut world, ships)) = world() else {
        println!("notice: outdir/ has no data; nothing landed");
        return;
    };
    let base = create_id(b"he01_01_Base");
    world
        .get_mut(ships[2])
        .unwrap()
        .equipped
        .as_deref_mut()
        .expect("a ship is a CEqObj")
        .docking_point_base = base;
    let (mut r, ids) = receiver(&world, &ships);
    let opening = 0x8266_8c8b;
    r.login.selected.as_mut().unwrap().system_id = opening;
    let m = Land {
        field_00: ids[0],
        field_04: ids[2],
        field_08: 0,
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(m.into()));
    let selected = r.login.selected.as_ref().unwrap();
    assert_eq!(selected.base_id, base);
    assert_eq!(selected.system_id, create_id(b"he01"));
}
