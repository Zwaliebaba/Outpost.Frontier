//! Gate G3's scripted test client (design/migration-plan.md, owner
//! 2026-11-25): the real `OutpostServer` on the original data (`outdir/`)
//! over QUIC on 127.0.0.1, and a `QuicClient` (`neuron-client`, a
//! dev-only dependency of this package) speaking game-sim's multiplayer
//! messages. Two clients each go through the handshake and the client id,
//! the message of the day, the login with a new account, a new character
//! from `newcharacter.ini`'s first faction, its selection, the base it
//! starts in, leaving it, the ship's reservation and the launch from the
//! base's docking ring. Then the first client is told of the second's ship
//! (`CREATESHIP`) and receives its object updates (`UPDATEOBJECT`) as the
//! second client flies it: until Content's population (P3.6) puts NPC ships
//! in space, another player's ship is the only object the server replicates
//! to a fresh player. The second client then flies and fights (P3.10a): a
//! shot of its equipment, the thrusters, the cruise, a trade lane's start
//! and end at he01's rings 16 and 17, and a dock request at the ring it
//! launched from, which Content answers; the first client hears the shot
//! (`FIREWEAPON`), the thrusters (`ACTIVATETHRUSTERS`), the cruise
//! (`ACTIVATECRUISE`) and the lane (`GOTRADELANE`, `STOPTRADELANE`).
//! Before that the two players trade (P3.10b): the second asks the first,
//! the first starts the trade, the second offers a shield battery and
//! money, the first money, both accept, and each client hears the end of
//! the trade (`PLAYER_TRADE`) and its new cash (`SETCASH`). The console's
//! `status`, `kick` and `quit` end the run.
//!
//! The data is the committed `outdir/`, as the other data tests of the
//! workspace read it; the test returns early with a notice when it is
//! missing.

mod support;

use std::process::Command;
use std::time::{Duration, Instant};

use game_sim::protocol::ToClient;
use game_sim::protocol::common::{
    ActivateCruise, ActivateThrusters, CommonMessage, FireWeapon, GoTradeLane, StopTradeLane,
};
use game_sim::protocol::to_client::ServerMessage;
use game_sim::protocol::to_server::RequestEvent;
use neuron_core::id::create_id;
use neuron_core::net::transport::{Transport, TransportEvent};

use support::{
    Pilot, STEP_WAIT, Server, data_root, expect, fresh_dir, join, save_files, send, send_common,
    start_server, start_server_with_console, trade, update_ship,
};

const ACCOUNTS: [&str; 2] = [
    "0f1e2d3c-4b5a6978-8796a5b4-c3d2e1f0",
    "1f2e3d4c-5b6a7988-97a6b5c4-d3e2f1a0",
];

#[test]
fn scripted_clients_log_in_create_characters_launch_and_see_each_other() {
    if data_root("Gate G3's scripted client").is_none() {
        return;
    }
    let dir = fresh_dir("g3");
    let mut server = start_server(&dir, "");
    let (address, fingerprint) = server.ready();

    let mut first = join(address, &fingerprint, ACCOUNTS[0], "Gate Three", 1);
    let mut second = join(address, &fingerprint, ACCOUNTS[1], "Gate Four", 2);

    // Each client is told of the other's ship once it is in range...
    let other = second.ship;
    expect(
        &mut first.client,
        &mut first.seen,
        "the second ship's create",
        |m| match m {
            ToClient::Server(ServerMessage::CreateShip(c)) if c.object.obj_id == other => Some(()),
            _ => None,
        },
    );
    // ...and receives its updates as the other client flies it.
    let position = second.position;
    let deadline = Instant::now() + STEP_WAIT;
    let mut time = 1.0;
    let mut moved = None;
    while moved.is_none() && Instant::now() < deadline {
        time += 0.1;
        update_ship(
            &mut second,
            [position[0] + time * 10.0, position[1], position[2]],
            time,
        );
        std::thread::sleep(Duration::from_millis(100));
        while let Some(event) = first.client.poll() {
            if let TransportEvent::Message { message, .. } = event {
                if let ToClient::Common(CommonMessage::UpdateObject(u)) = &message.0
                    && u.object_id == other
                {
                    moved = Some(u.position);
                }
                first.seen.push(message.0);
            }
        }
        while second.client.poll().is_some() {}
    }
    let moved = moved.expect("the first client receives the second ship's updates");
    assert!(moved[0] > position[0], "{moved:?} after {position:?}");
    while second.client.poll().is_some() {}

    trade(&mut first, &mut second);
    flight_and_combat(&mut first, &mut second, moved);

    // The console sees both players, then saves them and stops.
    server.command("status");
    let players = server.wait_for("Player Count: ", STEP_WAIT);
    assert_eq!(players, "2");
    server.command("kick #2");
    server.wait_for("Client 2 kicked.", STEP_WAIT);
    server.quit();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The second pilot's flight and combat requests (P3.10a) and what the
/// first pilot hears of them: the shot of its mounted equipment ahead of
/// it (the guns among them fire), the thrusters on and off, the cruise on
/// and off, he01's lane from ring 16 to 17 entered and left, and a dock
/// request at its launch ring, which the requester hears answered.
fn flight_and_combat(first: &mut Pilot, second: &mut Pilot, at: [f32; 3]) {
    let ship = second.ship;
    send_common(
        &mut second.client,
        FireWeapon {
            object_id: ship,
            target: FireWeapon::target_from([at[0], at[1], at[2] - 1000.0]),
            hardpoints: second.equipped.clone(),
        },
    );
    let fired = expect(
        &mut first.client,
        &mut first.seen,
        "FIREWEAPON",
        |m| match m {
            ToClient::Common(CommonMessage::FireWeapon(f)) if f.object_id == ship => {
                Some(f.hardpoints.clone())
            }
            _ => None,
        },
    );
    assert!(!fired.is_empty(), "the guns that fired");

    for active in [1, 0] {
        send_common(
            &mut second.client,
            ActivateThrusters {
                object_id: ship,
                active,
            },
        );
        let heard = expect(
            &mut first.client,
            &mut first.seen,
            "ACTIVATETHRUSTERS",
            |m| match m {
                ToClient::Common(CommonMessage::ActivateThrusters(t)) if t.object_id == ship => {
                    Some(t.active)
                }
                _ => None,
            },
        );
        assert_eq!(heard, active);
    }
    for active in [1, 0] {
        send_common(
            &mut second.client,
            ActivateCruise {
                object_id: ship,
                active,
                field_05: 0,
            },
        );
        let heard = expect(
            &mut first.client,
            &mut first.seen,
            "ACTIVATECRUISE",
            |m| match m {
                ToClient::Common(CommonMessage::ActivateCruise(c)) if c.object_id == ship => {
                    Some(c.active)
                }
                _ => None,
            },
        );
        assert_eq!(heard, active);
    }

    let (ring16, ring17) = (
        create_id(b"he01_Trade_Lane_Ring_16"),
        create_id(b"he01_Trade_Lane_Ring_17"),
    );
    send_common(
        &mut second.client,
        GoTradeLane {
            object_id: ship,
            tradelane_ring1: ring16,
            tradelane_ring2: ring17,
            field_0c: 0,
        },
    );
    let lane = expect(
        &mut first.client,
        &mut first.seen,
        "GOTRADELANE",
        |m| match m {
            ToClient::Common(CommonMessage::GoTradeLane(g)) if g.object_id == ship => {
                Some((g.tradelane_ring1, g.tradelane_ring2))
            }
            _ => None,
        },
    );
    assert_eq!(lane, (ring16, ring17));
    send_common(
        &mut second.client,
        StopTradeLane {
            ship_id: ship,
            tradelane_ring1: ring16,
            tradelane_ring2: ring17,
        },
    );
    expect(
        &mut first.client,
        &mut first.seen,
        "STOPTRADELANE",
        |m| match m {
            ToClient::Common(CommonMessage::StopTradeLane(s)) if s.ship_id == ship => Some(()),
            _ => None,
        },
    );

    // The dock request at the launch ring (type 0, the dock flag set):
    // Content's SpaceSupport answers the requester.
    send(
        &mut second.client,
        RequestEvent {
            event_type: 0,
            arg1: ship,
            arg2: second.ring,
            arg3: 0,
            field_10: 1,
        },
    );
    let answer = expect(
        &mut second.client,
        &mut second.seen,
        "REQUEST_RETURNED",
        |m| match m {
            ToClient::Server(ServerMessage::RequestReturned(r)) if r.object_id == ship => {
                Some(r.request_type)
            }
            _ => None,
        },
    );
    assert_eq!(answer, 0, "the dock's answer");
}

/// An interrupt (SIGINT, as Ctrl-C sends) stops the server as `quit` does:
/// the players are logged out and saved, the server reports its stop and
/// exits normally.
#[cfg(unix)]
#[test]
fn an_interrupt_stops_the_server_as_quit_does() {
    stops_as_quit_does("interrupt", |server| {
        let sent = Command::new("kill")
            .arg("-INT")
            .arg(server.child.id().to_string())
            .status()
            .expect("kill runs");
        assert!(sent.success());
    });
}

/// The server's window closed with a player in space (PT141): Windows
/// ends the process as soon as the handler of the close returns, so it
/// may not return before the players are saved.
#[cfg(windows)]
#[test]
fn the_closed_window_stops_the_server_as_quit_does() {
    stops_as_quit_does("close", |server| {
        // Without /F it asks the window to close, as its X does.
        let sent = Command::new("taskkill")
            .args(["/PID", &server.child.id().to_string()])
            .status()
            .expect("taskkill runs");
        assert!(sent.success());
    });
}

/// A server with a player in space is stopped by `stop`: it logs the
/// player out, writes the character's file and ends well.
fn stops_as_quit_does(name: &str, stop: impl FnOnce(&Server)) {
    if data_root("the interrupt test").is_none() {
        return;
    }
    let dir = fresh_dir(name);
    let mut server = start_server_with_console(&dir, "");
    let (address, fingerprint) = server.ready();
    let pilot = join(address, &fingerprint, ACCOUNTS[0], "Gate Five", 1);
    // The launch's autosave goes, so that a file is the stop's.
    let saves = save_files(&dir.join("user"));
    assert_eq!(saves.len(), 1, "{saves:?}");
    std::fs::remove_file(&saves[0]).unwrap();
    stop(&server);
    server.wait_for("LOG: Logout on account", STEP_WAIT);
    server.ended();
    assert_eq!(save_files(&dir.join("user")), saves, "the character's file");
    drop(pilot);
    let _ = std::fs::remove_dir_all(&dir);
}
