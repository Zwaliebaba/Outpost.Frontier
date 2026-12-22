//! PT39 end to end: in single player the player's ship follows an NPC
//! leader near `he01_Trade_Lane_Ring_30` on the original data (`outdir/`,
//! decision O15), with `DirectiveFollowOp` (a formation member's follower
//! behaviour hears the lane the same way). The leader enters the lane 30
//! to 31 as the server makes it (`Ship::go_tradelane`'s request,
//! `StarSystem::notify_go_tradelane`); the player's client hears
//! `SendCommonGoTradeLane` and its follow behaviour the type-4 event; the
//! client's frame (`game_app::space_frame::simulate`) runs that behaviour,
//! which takes the lane too, and sends the server its `GoTradelane`; the
//! in-process server (`LocalSession`) raises `TradelaneEnter` for the
//! player's ship on the controller bus, which Mission 1A's
//! `tle_player_ring30` (`Cnd_TLEntered = Player, he01_Trade_Lane_Ring_30,
//! he01_Trade_Lane_Ring_31`) waits for.

#[path = "support/flight.rs"]
mod flight;

use std::cell::RefCell;
use std::path::PathBuf;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::{ClientLink, ClientReceiver};
use game_app::session::{Session, tick_local_server};
use game_app::space_frame::{FrameHits, LocalPlayer, simulate};
use game_logic::events::ControllerMessage;
use game_logic::startup::LocalStartupInfo;
use game_logic::{dock, world as server_world};
use game_sim::ai::behavior::{DirectiveOp, FollowOp, ids};
use game_sim::ai::state_graph::GraphType;
use game_sim::equip::EquipKind;
use game_sim::object::world::{ServerRequest, ShipSpawn};
use game_sim::object::{ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use outpost_frontier::local_server::{RealClock, start_local_server};

const FRAME: f32 = 1.0 / 30.0;

/// The player's connection (the loopback's first).
const PLAYER: u32 = 1;

thread_local! {
    /// `TradelaneEnter` (ship, entrance, exit, system) as the bus delivers it.
    static ENTERED: RefCell<Vec<(u32, u32, u32, u32)>> = const { RefCell::new(Vec::new()) };
    /// The ships of `TradelaneExit`, as the bus delivers it: once for each
    /// controller.
    static LEFT: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

fn outdir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn ring(world: &World, n: u32) -> (ObjHandle, u32) {
    let id = create_id(format!("he01_Trade_Lane_Ring_{n}").as_bytes());
    (world.find(id).expect("the ring"), id)
}

/// `at` moved by `dx` along x and `dy` along y.
fn near(at: Vector, dx: f32, dy: f32) -> Vector {
    Vector::new(at.x + dx, at.y + dy, at.z)
}

fn id(world: &World, h: ObjHandle) -> u32 {
    world.get(h).unwrap().simple.id
}

#[test]
fn the_player_following_a_lane_entering_leader_enters_the_lane_on_the_server() {
    if !outdir().join("OutpostFrontier.ini").exists() {
        println!("outdir/ is missing: no lane to follow into");
        return;
    }
    let user = std::env::temp_dir().join(format!("outpost-player-lane-{}", std::process::id()));
    let info = LocalStartupInfo {
        install_dir: outdir(),
        user_data: user.clone(),
        seed: 0x4f52_4143,
    };
    let (mut session, client) =
        start_local_server(&info, RealClock::Fixed).expect("the server starts on outdir");
    let mut link = ClientLink::new(client, ClientReceiver::new(false));
    session.host().logic.deliver_hook = Some(|_, _, _, message| {
        if let ControllerMessage::TradelaneEnter {
            ship,
            entrance,
            exit,
            system,
        } = message
        {
            ENTERED.with(|e| e.borrow_mut().push((*ship, *entrance, *exit, *system)));
        }
        if let ControllerMessage::TradelaneExit { ship, .. } = message {
            LEFT.with(|l| l.borrow_mut().push(*ship));
        }
    });
    // The connection and its answer.
    for _ in 0..2 {
        tick_local_server(Some(&mut session), false, FRAME, |s| {
            link.deliver_all(Some(s.world()));
        });
    }

    let he01 = create_id(b"he01");
    let host = session.host();
    // The client loads the system's solars into the shared world before
    // the server's `load` (single player).
    let _ = host.world.load_system_solars(he01);
    let (r30, r30_id) = ring(&host.world, 30);
    let (r31, r31_id) = ring(&host.world, 31);
    let at = host.world.get(r30).unwrap().engine.position;
    let mut cx = host.cx();
    server_world::load(&mut cx, he01);
    let spawn = |at: Vector, owner: u32| {
        let mut s = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            at,
            Matrix::IDENTITY,
        );
        s.owner_player = owner;
        s
    };
    // The leader beside the ring, the player close behind it, both inside
    // the ring's radius, so that the follower commits to the lane at once.
    let leader = cx
        .world
        .spawn_ship(he01, &spawn(near(at, 0.0, 30.0), 0))
        .expect("the leader");
    let player = cx
        .world
        .spawn_ship(he01, &spawn(near(at, 30.0, 30.0), PLAYER))
        .expect("the player's ship");
    let (leader_id, player_id) = (id(cx.world, leader), id(cx.world, player));
    {
        let slot = cx.logic.players.get_mut(PLAYER).expect("the player's slot");
        slot.client_id = PLAYER;
        slot.system_id = he01;
        slot.ship_object_id = player_id;
    }
    server_world::add_player(&mut cx, he01, PLAYER);
    // The player's ship follows the leader (`DirectiveFollowOp`, as a
    // formation member's autopilot does), a few metres off its side.
    let lead = cx
        .world
        .data()
        .state_graphs
        .find(b"FIGHTER", GraphType::Leader);
    assert_eq!(cx.world.submit_state(leader, lead, None), 0);
    assert_eq!(cx.world.submit_state(player, lead, None), 0);
    let follow = FollowOp {
        target: leader_id,
        offset: Vector::new(30.0, 0.0, 0.0),
        ..FollowOp::default()
    };
    assert_eq!(
        cx.world
            .submit_directive(player, &DirectiveOp::Follow(follow)),
        1
    );
    assert_eq!(
        cx.world.behavior_manager(player).unwrap().state.behavior,
        ids::FOLLOW
    );

    // The client's objects (`ClientObjDb`): the player's ship, the leader
    // and the rings, each on the shared world's object.
    let world = &session.host().world;
    let objects = &mut link.receiver.objects;
    for (h, kind) in [
        (player, ClientObjectKind::Ship),
        (leader, ClientObjectKind::Ship),
        (r30, ClientObjectKind::Solar),
        (r31, ClientObjectKind::Solar),
    ] {
        let o = world.get(h).unwrap();
        let object = ClientObject {
            id: o.simple.id,
            kind,
            archetype: o.archetype,
            handle: Some(h),
            remote_physics: false,
        };
        let _ = objects.register(object, world);
    }
    link.receiver.player.character_id = player_id;
    ENTERED.with(|e| e.borrow_mut().clear());

    // The leader takes the lane as its behaviour does on the server
    // (`Ship::go_tradelane`: the lane action, then the server's part).
    let mut cx = session.host().cx();
    assert_eq!(
        cx.world
            .go_tradelane(leader, Some(r30), Some(r31), false, 0.0),
        0
    );
    dock::server_requests(
        &mut cx,
        vec![ServerRequest::GoTradeLane {
            ship: leader,
            entrance: r30_id,
            exit: r31_id,
            fast_exit: false,
            speed: 0.0,
        }],
    );

    // Only the client's frame takes the player's ship into the lane.
    assert!(!session.world_ref().is_using_tradelane(player));
    let mut hits = FrameHits::default();
    let player_entered = (player_id, r30_id, r31_id, he01);
    for _ in 0..30 {
        tick_local_server(Some(&mut session), false, FRAME, |s| {
            link.deliver_all(Some(s.world()));
        });
        let sent = simulate(
            session.world(),
            &link.receiver.objects,
            he01,
            LocalPlayer {
                connection: PLAYER,
                ship: player_id,
                collisions_suppressed: false,
            },
            FRAME,
            &mut hits,
        );
        for message in sent {
            assert!(link.send(message));
        }
        if ENTERED.with(|e| e.borrow().contains(&player_entered)) {
            break;
        }
    }
    let entered = ENTERED.with(|e| e.borrow().clone());
    println!("TradelaneEnter on the bus: {entered:?}");
    assert!(
        entered.contains(&(leader_id, r30_id, r31_id, he01)),
        "the leader's entry: {entered:?}"
    );
    assert!(
        entered.contains(&player_entered),
        "the player's entry (PT39): {entered:?}"
    );
    assert!(session.world_ref().is_using_tradelane(player));

    // The ride ends in the client's physics step (D731), and the server
    // hears of it once for each ship.
    let mut frames = 0;
    let mut stops = Vec::new();
    while frames < 1200 {
        frames += 1;
        tick_local_server(Some(&mut session), false, FRAME, |s| {
            link.deliver_all(Some(s.world()));
        });
        let left = LEFT.with(|l| std::mem::take(&mut *l.borrow_mut()));
        for ship in [leader_id, player_id] {
            if left.contains(&ship) {
                stops.push((ship, frames));
            }
        }
        let sent = simulate(
            session.world(),
            &link.receiver.objects,
            he01,
            LocalPlayer {
                connection: PLAYER,
                ship: player_id,
                ..LocalPlayer::default()
            },
            FRAME,
            &mut hits,
        );
        session.serve_world_requests();
        for message in sent {
            assert!(link.send(message));
        }
    }
    println!("TradelaneExit on the bus (ship, frame): {stops:?}");
    let count = |ship: u32| stops.iter().filter(|s| s.0 == ship).count();
    assert_eq!((count(leader_id), count(player_id)), (1, 1));
    let _ = std::fs::remove_dir_all(user);
}

/// A ring whose shield fails while the player rides towards it throws them out of
/// the lane past half way, and the ship reports it once to its client
/// (`slot_6c(1, 0)`, whose line is `nnvoice_trade_lane_disrupted`).
#[test]
fn a_cut_lane_is_reported_once() {
    let Some(mut f) = flight::Flight::start("lane-cut", flight::AT) else {
        return;
    };
    let ship = f.ship;
    let world = f.session.world();
    let ((r30, _), (r31, _)) = (ring(world, 30), ring(world, 31));
    let at = world.get(r30).unwrap().engine.position;
    world.beam_object(ship, near(at, 0.0, 30.0), Matrix::IDENTITY);
    assert_eq!(
        world.go_tradelane(ship, Some(r30), Some(r31), false, 0.0),
        0
    );
    let mut reports = Vec::new();
    for frame in 0..1200 {
        if frame == 60 {
            assert!(reports.is_empty() && f.session.world_ref().is_using_tradelane(ship));
            // Its shield is down (`World::ring_health`).
            let ring = f.session.world().get_mut(r31).unwrap();
            let equipped = ring.equipped.as_deref_mut().unwrap();
            for item in equipped.equipment.iter_mut() {
                if matches!(item.kind, EquipKind::Shield(_)) {
                    item.active = false;
                }
            }
        }
        f.frame();
        for report in f.session.world().take_ship_reports(ship) {
            reports.push((frame, report));
        }
    }
    println!("{reports:?}");
    assert_eq!(reports.iter().map(|r| r.1).collect::<Vec<_>>(), [1]);
    assert!(!f.session.world_ref().is_using_tradelane(ship));
}
