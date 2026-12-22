//! What the player's ship's AI reports to its client in single player
//! (`IObjAffect::slot_6c`, PT88), end to end on the original data
//! (`outdir/`, decision O15): from the behaviour the client's frame runs
//! (`game_app::space_frame::simulate`) to the line asked of the voice queue.
//! The trade lane's cut is in `player_lane.rs`.

#[path = "support/flight.rs"]
mod flight;

use flight::{AT, Flight};
use game_app::objects::ClientObjectKind;
use game_app::session::Session;
use game_app::space_state::speak_ship_reports;
use game_logic::fuses;
use game_sim::ai::behavior::{DirectiveOp, DockOp};
use game_sim::ai::state_graph::GraphType;
use game_sim::equip::SUBOBJ_ID_NONE;
use game_sim::object::world::ShipSpawn;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};

/// The behaviour interface the client gives its player's ship
/// (`FClientShipGameobj::Slot170`).
fn give_behavior(f: &mut Flight) {
    let ship = f.ship;
    let world = f.session.world();
    let graph = world.data().state_graphs.find(b"Player", GraphType::Leader);
    assert!(world.create_behavior_interface(ship, graph));
}

/// The lines asked for in `frames` frames, each with its frame.
fn lines(f: &mut Flight, frames: u32) -> Vec<(u32, u32)> {
    let mut said = Vec::new();
    for frame in 0..frames {
        f.frame();
        speak_ship_reports(&mut f.link.receiver, f.session.world());
        let voices = std::mem::take(&mut f.link.receiver.player.nn_voice_requests);
        said.extend(voices.into_iter().map(|(line, _)| (frame, line)));
    }
    said
}

/// `RecomputeApproach`: a dock ten kilometres away or more is refused, one
/// nearer is flown to.
#[test]
fn a_dock_out_of_reach_is_spoken_of_once() {
    let Some(mut f) = Flight::start("dock-far", AT) else {
        return;
    };
    give_behavior(&mut f);
    let ring_id = create_id(b"he01_Trade_Lane_Ring_30");
    let ship = f.ship;
    let world = f.session.world();
    let ring = world.find(ring_id).expect("the ring");
    let at = world.get(ring).unwrap().engine.position;
    let dock = DirectiveOp::Dock(DockOp {
        dock_object: ring_id,
        ..DockOp::default()
    });
    for (up, expected) in [
        (9_900.0, vec![]),
        (10_100.0, vec![create_id(b"nnv_dock_too_far")]),
    ] {
        let world = f.session.world();
        world.submit_directive(ship, &DirectiveOp::Cancel);
        let from = Vector::new(at.x, at.y + up, at.z);
        world.beam_object(ship, from, Matrix::IDENTITY);
        assert_eq!(world.submit_directive(ship, &dock), 1);
        let said = lines(&mut f, 60);
        println!("{up} m away: {said:?}");
        let said: Vec<u32> = said.into_iter().map(|l| l.1).collect();
        assert_eq!(said, expected, "{up} m away");
    }
}

/// `SyncFormationLeader`: the leader burns its death fuse, and the player's
/// ship reports its formation lost in each tick until the leader is gone, as
/// the reference's does; the voice queue takes a line it holds only once.
#[test]
fn a_dying_leaders_formation_is_spoken_of() {
    let Some(mut f) = Flight::start("leader-dies", AT) else {
        return;
    };
    give_behavior(&mut f);
    let (ship, he01) = (f.ship, f.he01);
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(AT.x + 200.0, AT.y, AT.z),
        Matrix::IDENTITY,
    );
    let cx = f.session.host().cx();
    let leader = cx.world.spawn_ship(he01, &spawn).expect("the leader");
    let _ = cx.logic.objects.entry(cx.world, leader);
    let offset = Vector::new(50.0, 0.0, 0.0);
    assert_eq!(
        cx.world
            .update_formation_state(leader, Some(leader), Vector::ZERO),
        0
    );
    assert_eq!(
        cx.world.update_formation_state(ship, Some(leader), offset),
        0
    );
    f.register(leader, ClientObjectKind::Ship);
    assert_eq!(lines(&mut f, 30), [], "in formation");
    // The death fuse a destroyed ship with last words burns
    // (`EqObj::destroy`): it is dying, not yet gone.
    let mut cx = f.session.host().cx();
    let fuse = fuses::death_comm_fuse();
    assert!(fuses::light_fuse(
        &mut cx,
        leader,
        0,
        fuse,
        SUBOBJ_ID_NONE,
        0.0,
        1.0
    ));
    let said = lines(&mut f, 60);
    println!("{said:?}");
    let line = create_id(b"nnv_formation_lost");
    assert!(said.iter().all(|l| l.1 == line), "no other line");
    assert_eq!(said.first().map(|l| l.0), Some(0));
    let last = said.last().unwrap().0;
    assert_eq!(said.len() as u32, last + 1, "each tick");
    assert!((25..=31).contains(&last), "for the fuse's second: {last}");
}
