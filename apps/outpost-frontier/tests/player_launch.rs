//! The ends of the player's launch and jump-in in single player, end to end,
//! on the original data (`outdir/`, decision O15): the player's ship leaves
//! `Dock_Ring_he01_01` by the launch action its own update runs, which is
//! the client's (`game_app::space_frame::simulate`); the client's ship
//! object tells the server (`FClientShipGameobj::slot_70`,
//! `IServer::LaunchComplete`), whose `Ship::slot_70` lifts the launch
//! invincibility and raises the controller message that the missions'
//! `Cnd_LaunchComplete = Player` wait for. A jump-in's end goes the same way
//! (`slot_74`, `IServer::JumpInComplete`).

use std::cell::RefCell;
use std::path::PathBuf;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::{ClientLink, ClientReceiver};
use game_app::session::{Session, tick_local_server};
use game_app::space_frame::{FrameHits, LocalPlayer, simulate};
use game_logic::events::ControllerMessage;
use game_logic::startup::LocalStartupInfo;
use game_logic::{ship as server_ship, world as server_world};
use game_sim::object::world::ShipSpawn;
use game_sim::protocol::{ToClient, ToServer};
use neuron_core::id::create_id;
use neuron_core::math::Matrix;
use neuron_core::net::transport::Transport;
use outpost_frontier::local_server::{RealClock, start_local_server};

const FRAME: f32 = 1.0 / 30.0;

/// The player's connection (the loopback's first).
const PLAYER: u32 = 1;

thread_local! {
    /// `LaunchComplete` (base, ship) as the bus delivers it, once for each
    /// controller.
    static COMPLETED: RefCell<Vec<(u32, u32)>> = const { RefCell::new(Vec::new()) };
    /// `JumpInComplete` (system, ship), the same.
    static ARRIVED: RefCell<Vec<(u32, u32)>> = const { RefCell::new(Vec::new()) };
}

/// The server's ticks and the client's frames until `done`.
fn frames<S, T>(session: &mut S, link: &mut ClientLink<T>, done: &dyn Fn() -> bool)
where
    S: Session,
    T: Transport<Outgoing = ToServer, Incoming = ToClient>,
{
    let mut hits = FrameHits::default();
    let he01 = create_id(b"he01");
    for _ in 0..600 {
        tick_local_server(Some(session), false, FRAME, |s| {
            link.deliver_all(Some(s.world()));
        });
        let objects = &link.receiver.objects;
        let me = LocalPlayer {
            connection: PLAYER,
            ship: link.receiver.player.character_id,
            ..LocalPlayer::default()
        };
        let sent = simulate(session.world(), objects, he01, me, FRAME, &mut hits);
        for message in sent {
            assert!(link.send(message));
        }
        if done() {
            break;
        }
    }
}

#[test]
fn the_players_launch_and_jump_in_end_on_the_server() {
    let outdir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    if !outdir.join("OutpostFrontier.ini").exists() {
        println!("outdir/ is missing: no launch");
        return;
    }
    let user = std::env::temp_dir().join(format!("outpost-player-launch-{}", std::process::id()));
    let info = LocalStartupInfo {
        install_dir: outdir,
        user_data: user.clone(),
        seed: 0x4f52_4143,
    };
    let (mut session, client) =
        start_local_server(&info, RealClock::Fixed).expect("the server starts on outdir");
    let mut link = ClientLink::new(client, ClientReceiver::new(false));
    session.host().logic.deliver_hook = Some(|_, _, _, message| match message {
        ControllerMessage::LaunchComplete { id, ship } => {
            COMPLETED.with(|c| c.borrow_mut().push((*id, *ship)));
        }
        ControllerMessage::JumpInComplete { arg, ship } => {
            ARRIVED.with(|a| a.borrow_mut().push((*arg, *ship)));
        }
        _ => {}
    });
    for _ in 0..2 {
        tick_local_server(Some(&mut session), false, FRAME, |s| {
            link.deliver_all(Some(s.world()));
        });
    }

    let he01 = create_id(b"he01");
    let ring_id = create_id(b"Dock_Ring_he01_01");
    let host = session.host();
    let _ = host.world.load_system_solars(he01);
    let ring = host.world.find(ring_id).expect("the ring");
    let at = host.world.get(ring).unwrap().engine.position;
    let mut cx = host.cx();
    server_world::load(&mut cx, he01);
    let mut spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        at,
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
    // The server's launch out of a base protects the ship until it is out.
    server_ship::apply_launch_invincibility(&mut cx, player);
    let world = &session.host().world;
    for (h, kind) in [
        (player, ClientObjectKind::Ship),
        (ring, ClientObjectKind::Solar),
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
    COMPLETED.with(|c| c.borrow_mut().clear());

    // `LaunchFromDock`: the ring's launch point.
    session.world().launch(player, ring, 1);
    assert!(session.world_ref().is_launching(player));
    frames(&mut session, &mut link, &|| {
        COMPLETED.with(|c| !c.borrow().is_empty())
    });
    assert!(!session.world_ref().is_launching(player), "the launch ends");
    let mut completed = COMPLETED.with(|c| c.borrow().clone());
    completed.dedup();
    assert_eq!(completed, [(ring_id, player_id)], "on the controller bus");
    let mut cx = session.host().cx();
    let state = server_ship::ship_state(&mut cx, player).expect("the server's ship");
    assert!(!state.launch_invincibility, "the ship can be hit again");

    // The arrival of a jump (`SendServerSystemSwitchIn`'s jump-in).
    let (at, orientation) = {
        let o = session.world_ref().get(player).unwrap();
        (o.engine.position, o.engine.orientation)
    };
    session.world().jump_in(player, at, orientation, 0.5);
    frames(&mut session, &mut link, &|| {
        ARRIVED.with(|a| !a.borrow().is_empty())
    });
    let mut arrived = ARRIVED.with(|a| a.borrow().clone());
    arrived.dedup();
    assert_eq!(arrived, [(he01, player_id)], "on the controller bus");
    let _ = std::fs::remove_dir_all(user);
}
