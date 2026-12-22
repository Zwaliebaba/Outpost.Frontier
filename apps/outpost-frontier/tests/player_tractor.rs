//! The player's tractor in single player, end to end, on the original data
//! (`outdir/`, decision O15): the arm that holds its loot long enough says
//! so in the ship's equipment pass, which only the client's frame runs
//! (`game_app::space_frame::simulate`); the server's tractor wrapper
//! (`SrvTractor::notify`) hears it from the shared ship and takes the loot
//! into the hold.

use std::path::PathBuf;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::{ClientLink, ClientReceiver};
use game_app::session::{Session, tick_local_server};
use game_app::space_frame::{FrameHits, simulate};
use game_logic::startup::LocalStartupInfo;
use game_logic::{ship as server_ship, world as server_world};
use game_sim::equip::types;
use game_sim::object::World;
use game_sim::object::world::{LootSpawn, ShipSpawn};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use outpost_frontier::local_server::{RealClock, start_local_server};

const FRAME: f32 = 1.0 / 30.0;

/// The player's connection (the loopback's first).
const PLAYER: u32 = 1;

#[test]
fn the_players_tractor_takes_loot_into_the_hold() {
    let outdir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    if !outdir.join("OutpostFrontier.ini").exists() {
        println!("outdir/ is missing: no loot");
        return;
    }
    let user = std::env::temp_dir().join(format!("outpost-player-tractor-{}", std::process::id()));
    let info = LocalStartupInfo {
        install_dir: outdir,
        user_data: user.clone(),
        seed: 0x4f52_4143,
    };
    let (mut session, client) =
        start_local_server(&info, RealClock::Fixed).expect("the server starts on outdir");
    let mut link = ClientLink::new(client, ClientReceiver::new(false));
    for _ in 0..2 {
        tick_local_server(Some(&mut session), false, FRAME, |s| {
            link.deliver_all(Some(s.world()));
        });
    }

    let he01 = create_id(b"he01");
    let host = session.host();
    let _ = host.world.load_system_solars(he01);
    let mut cx = host.cx();
    server_world::load(&mut cx, he01);
    let mut spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(15000.0, 3000.0, -25000.0),
        Matrix::IDENTITY,
    );
    spawn.owner_player = PLAYER;
    let player = cx.world.spawn_ship(he01, &spawn).expect("the ship");
    let player_id = cx.world.get(player).unwrap().simple.id;
    {
        let slot = cx.logic.players.get_mut(PLAYER).expect("the player's slot");
        slot.client_id = PLAYER;
        slot.system_id = he01;
        slot.ship_object_id = player_id;
    }
    server_world::add_player(&mut cx, he01, PLAYER);
    server_ship::rebuild_server_equip(&mut cx, player);
    let food = create_id(b"commodity_luxury_food");
    let loot = cx
        .world
        .spawn_loot(
            he01,
            &LootSpawn {
                archetype: create_id(b"lootcrate_red"),
                contents: food,
                units: 5,
                contents_hit_pts: 100.0,
                position: Vector::new(15000.0, 3000.0, -24950.0),
                hit_pts: -1.0,
                orientation: Matrix::IDENTITY,
                ..LootSpawn::default()
            },
        )
        .expect("the loot");
    let _ = cx.logic.objects.entry(cx.world, loot);
    let world = &session.host().world;
    for (h, kind) in [
        (player, ClientObjectKind::Ship),
        (loot, ClientObjectKind::Loot),
    ] {
        let o = world.get(h).unwrap();
        let object = ClientObject {
            id: o.simple.id,
            kind,
            archetype: o.archetype,
            handle: Some(h),
            remote_physics: false,
        };
        let _ = link.receiver.objects.register(object, world);
    }
    link.receiver.player.character_id = player_id;

    let equipment = |w: &World| {
        let eq = w.get(player).and_then(|o| o.equipped.as_deref());
        eq.map(|e| {
            (
                e.equipment.first(types::TRACTOR).map(|t| t.id),
                e.equipment.iter().filter(|e| e.arch_id == food).count(),
            )
        })
        .expect("the ship's equipment")
    };
    let (tractor, held) = equipment(session.world_ref());
    assert_eq!(held, 0);
    assert_eq!(
        session
            .world()
            .tractor_add_target(player, tractor.expect("a tractor"), loot),
        game_sim::equip::misc::TractorFailure::Ok
    );
    let mut hits = FrameHits::default();
    let mut frames = 0;
    while equipment(session.world_ref()).1 == 0 && frames < 600 {
        frames += 1;
        tick_local_server(Some(&mut session), false, FRAME, |s| {
            link.deliver_all(Some(s.world()));
        });
        let sent = simulate(
            session.world(),
            &link.receiver.objects,
            he01,
            PLAYER,
            FRAME,
            &mut hits,
        );
        for message in sent {
            assert!(link.send(message));
        }
    }
    assert_eq!(
        equipment(session.world_ref()).1,
        1,
        "the food is in the hold after {frames} frames"
    );
    let _ = std::fs::remove_dir_all(user);
}
