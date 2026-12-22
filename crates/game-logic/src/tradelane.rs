//! The trade lanes on the server (work package P3.3, decision record 0007):
//! the server's `Ship::go_tradelane` and `stop_tradelane`
//! (`Server/server_gameobject.cpp:6076-6137`) around game-sim's
//! `LaneAction` (`object::world::lane_action`).
//!
//! - **The request.** An NPC's dock behaviour asks for the lane at the
//!   ring (`Ship::slot_5c` type 2, [`crate::dock::request`]), which the
//!   bus hears as `TradelaneRequest`. Content's SpaceSupport answers it
//!   in its switch (`Content/TradelaneRequests.cpp`,
//!   [`crate::content::tradelane_requests`]; moved there with P3.6a).
//! - **The hand-off.** The behaviour, at the ring's mount, sends the ship
//!   into the lane (`IObjAffect::go_tradelane`): the world makes the
//!   action at once and the server's part follows the behaviour tick as a
//!   [`ServerRequest::GoTradeLane`] ([`ai_go_tradelane`], D730), which
//!   tells the players who see the ship, the bus and the other NPC ships'
//!   behaviours ([`crate::replication::notify_go_tradelane`]).
//! - **The end.** The action, at its end, calls `stop_tradelane` on the
//!   ship ([`ServerRequest::StopTradeLane`], in single player inside the
//!   physics step, on the multiplayer server after it, D731):
//!   the players, the bus and the NPC ships' behaviours hear it
//!   ([`crate::replication::stop_tradelane`]), the ship's own instant
//!   trade-lane behaviour among them, which ends its directive and
//!   cancels the request.
//!
//! [`go_tradelane`] and [`stop_tradelane`] are the server's own calls of
//! the two `Ship` functions on a ship it knows.

use game_sim::object::world::ServerRequest;
use game_sim::object::{ObjHandle, ObjectKind};

use crate::server::Cx;

/// The ship's system (`OwnerSystem`), none for an object in transit.
fn owner_system(cx: &Cx<'_>, h: ObjHandle) -> Option<u32> {
    cx.world.get(h).and_then(|o| o.simple.system)
}

fn is_ship(cx: &Cx<'_>, h: ObjHandle) -> bool {
    cx.world.get(h).is_some_and(|o| o.kind == ObjectKind::Ship)
}

fn id_of(cx: &Cx<'_>, h: Option<ObjHandle>) -> u32 {
    h.and_then(|h| cx.world.get(h)).map_or(0, |o| o.simple.id)
}

/// `Ship::go_tradelane(Entrance, Exit, bFastExit, Speed)`: `CShip::
/// go_tradelane` with the ship as the traveller (-5 when it fails), then
/// the ship's system's `notify_go_tradelane` with the rings' ids (0 for no
/// exit ring); 0. -3 for an object that is not a ship
/// (`GameObject::go_tradelane`).
pub fn go_tradelane(
    cx: &mut Cx<'_>,
    ship: ObjHandle,
    entrance: Option<ObjHandle>,
    exit: Option<ObjHandle>,
    fast_exit: bool,
    speed: f32,
) -> i32 {
    if !is_ship(cx, ship) {
        return -3;
    }
    let ids = (id_of(cx, entrance), id_of(cx, exit));
    note_go(cx, ship, ids.0, ids.1, fast_exit, speed);
    if cx
        .world
        .go_tradelane(ship, entrance, exit, fast_exit, speed)
        != 0
    {
        return -5;
    }
    let entrance = id_of(cx, entrance);
    let exit = id_of(cx, exit);
    notify_go(cx, ship, entrance, exit, fast_exit, speed);
    0
}

/// `Ship::stop_tradelane`: `CShip::stop_tradelane`, then the rings the
/// action reports (`get_tradelane_exit_ring`, which reads the current
/// leg's first ring, and `get_tradelane_entrance_ring`) to the ship's
/// system's `notify_stop_tradelane`; 0. -3 for an object that is not a
/// ship.
pub fn stop_tradelane(cx: &mut Cx<'_>, ship: ObjHandle) -> i32 {
    if !is_ship(cx, ship) {
        return -3;
    }
    note_stop(cx, ship);
    cx.world.stop_tradelane(ship);
    let exit = cx.world.tradelane_exit_ring(ship);
    let entrance = cx.world.tradelane_entrance_ring(ship);
    notify_stop(cx, ship, entrance, exit);
    0
}

/// The server's part of the AI's `go_tradelane`
/// ([`ServerRequest::GoTradeLane`]): the world made the action.
pub fn ai_go_tradelane(
    cx: &mut Cx<'_>,
    ship: ObjHandle,
    entrance: u32,
    exit: u32,
    fast_exit: bool,
    speed: f32,
) {
    if !is_players(cx, ship) {
        note_go(cx, ship, entrance, exit, fast_exit, speed);
    }
    notify_go(cx, ship, entrance, exit, fast_exit, speed);
}

/// The server's part of `stop_tradelane` on a ship the world stopped
/// ([`ServerRequest::StopTradeLane`]).
pub fn ai_stop_tradelane(cx: &mut Cx<'_>, ship: ObjHandle, entrance: u32, exit: u32) {
    if !is_players(cx, ship) {
        note_stop(cx, ship);
    }
    notify_stop(cx, ship, entrance, exit);
}

/// Whether a player owns the ship. Its lane calls are its client's
/// (`FClientShipGameobj`), which reach the server as `IServer::GoTradelane`
/// and `StopTradelane`: they notify the system without the server's
/// `Ship::go_tradelane` or `stop_tradelane`, so `OnAffect` is not called.
fn is_players(cx: &Cx<'_>, ship: ObjHandle) -> bool {
    cx.world
        .get(ship)
        .is_some_and(|o| o.simple.owner_player != 0)
}

/// Oracle instrumentation: `OnAffect(GoTradeLane)` as `Ship::go_tradelane`
/// begins (the AI's own call's server part comes after its tick, D730).
fn note_go(
    cx: &mut Cx<'_>,
    ship: ObjHandle,
    entrance: u32,
    exit: u32,
    fast_exit: bool,
    speed: f32,
) {
    use crate::affect_trace::{GO_TRADELANE, id_value, note};
    let values = vec![id_value(entrance), id_value(exit), speed];
    note(cx, ship, GO_TRADELANE, i32::from(fast_exit), Some(values));
}

/// Oracle instrumentation: `OnAffect(StopTradeLane)` as
/// `Ship::stop_tradelane` begins.
fn note_stop(cx: &mut Cx<'_>, ship: ObjHandle) {
    crate::affect_trace::note(cx, ship, crate::affect_trace::STOP_TRADELANE, 0, None);
}

/// A `LaneAction`'s stop: `Ship::stop_tradelane`'s notice, then the
/// action's `set_throttle(1)` (`LaneAction::stop`,
/// `common_laneaction.cpp:134-137`), over whatever the behaviours that
/// heard the notice set (a directive's next behaviour leaves 0, o1d f2890).
fn lane_action_stop(cx: &mut Cx<'_>, ship: ObjHandle, entrance: u32, exit: u32) {
    if !is_players(cx, ship) {
        note_stop(cx, ship);
    }
    notify_stop(cx, ship, entrance, exit);
    if cx.world.get(ship).is_some() {
        let _ = cx
            .world
            .command(ship, game_sim::object::Command::SetThrottle(1.0));
    }
}

fn notify_go(
    cx: &mut Cx<'_>,
    ship: ObjHandle,
    entrance: u32,
    exit: u32,
    fast_exit: bool,
    speed: f32,
) {
    let Some(system) = owner_system(cx, ship) else {
        return;
    };
    let id = id_of(cx, Some(ship));
    crate::replication::notify_go_tradelane(cx, system, id, entrance, exit, fast_exit, speed);
}

fn notify_stop(cx: &mut Cx<'_>, ship: ObjHandle, entrance: u32, exit: u32) {
    let Some(system) = owner_system(cx, ship) else {
        return;
    };
    let id = id_of(cx, Some(ship));
    crate::replication::stop_tradelane(cx, system, id, entrance, exit);
}

/// The AI's trade-lane requests of the server, in the order the world
/// queued them ([`crate::dock::server_requests`]).
pub fn server_request(cx: &mut Cx<'_>, request: ServerRequest) {
    match request {
        ServerRequest::GoTradeLane {
            ship,
            entrance,
            exit,
            fast_exit,
            speed,
        } => ai_go_tradelane(cx, ship, entrance, exit, fast_exit, speed),
        ServerRequest::StopTradeLane {
            ship,
            entrance,
            exit,
            restore_throttle,
        } => {
            if restore_throttle {
                lane_action_stop(cx, ship, entrance, exit);
            } else {
                ai_stop_tradelane(cx, ship, entrance, exit);
            }
        }
        _ => {}
    }
}
