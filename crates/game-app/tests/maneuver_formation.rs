//! `HUD_Maneuvers`'s formation request over the original data (`outdir/`,
//! decision O15): `RequestManeuver(0xa, false)` watches the target, or the
//! target's formation leader, sends `IServer::RequestEvent` (type 1, through
//! `FClientShipGameobj::slot_5c`) with the bar as the ship's callback, and
//! sends nothing more while it waits; `OnResult` takes the answer
//! (`hud_maneuvers.cpp:524-542`, `:931-964`), through
//! `maneuver_input::apply`.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::hud::maneuver_input::{BarState, HudRequestSlot, ManeuverCommand, apply};
use game_sim::ai::state_graph::GraphType;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::ClientMessage;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

struct Run {
    world: World,
    system: u32,
    ship: ObjHandle,
}

impl Run {
    fn new() -> Option<Self> {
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
        let mut spawn = ShipSpawn::new(
            create_id(b"ge_fighter"),
            create_id(b"msn_playerloadout"),
            Vector::new(0.0, 0.0, 0.0),
            Matrix::IDENTITY,
        );
        spawn.owner_player = 1;
        let ship = world.spawn_ship(system, &spawn).expect("the ship");
        let graph = world.data().state_graphs.find(b"Player", GraphType::Leader);
        assert!(world.create_behavior_interface(ship, graph));
        let _ = world.with_behavior_manager(ship, |m, w| {
            m.set_current_behavior(w, ship, 0x13, true, None)
        });
        Some(Self {
            world,
            system,
            ship,
        })
    }

    fn npc(&mut self, z: f32) -> ObjHandle {
        let spawn = ShipSpawn::new(
            create_id(b"ge_fighter"),
            create_id(b"msn_playerloadout"),
            Vector::new(0.0, 0.0, z),
            Matrix::IDENTITY,
        );
        self.world.spawn_ship(self.system, &spawn).expect("the npc")
    }

    fn id(&self, h: ObjHandle) -> u32 {
        self.world.get(h).expect("the object").simple.id
    }

    fn apply(
        &mut self,
        bar: &mut BarState,
        slot: &mut HudRequestSlot,
        commands: &[ManeuverCommand],
    ) -> Vec<ClientMessage> {
        apply(
            &mut self.world,
            Some(self.ship),
            bar,
            commands,
            0.0,
            1.0 / 30.0,
            &mut Vec::new(),
            slot,
        )
    }

    fn behavior(&self) -> i32 {
        self.world
            .behavior_manager(self.ship)
            .map_or(-1, |m| m.state.behavior)
    }
}

/// The request names the target, makes the bar the ship's callback and
/// waits: a second press sends only `SetManeuver`. Without a target
/// nothing is sent.
#[test]
fn the_formation_request_asks_the_server_once() {
    let Some(mut run) = Run::new() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let mut bar = BarState::default();
    let mut slot = HudRequestSlot::default();
    let request = [ManeuverCommand::Request(0xa)];
    assert!(run.apply(&mut bar, &mut slot, &request).is_empty());
    assert_eq!((bar.formation_state, slot.pending), (0, false));

    let npc = run.npc(200.0);
    let npc_id = run.id(npc);
    let ship_id = run.id(run.ship);
    let _ = game_app::player_target::set_target(&mut run.world, run.ship, Some(npc), 0xffff);
    let out = run.apply(&mut bar, &mut slot, &request);
    let [ClientMessage::RequestEvent(e)] = out.as_slice() else {
        panic!("{out:?}");
    };
    assert_eq!(
        (e.event_type, e.arg1, e.arg2, e.arg3, e.field_10),
        (1, ship_id, npc_id, 0, 0)
    );
    assert_eq!(bar.formation_state, 1);
    assert_eq!(bar.formation_target, Some(npc_id));
    assert!(slot.pending);

    // Waiting: `break` to the maneuver packet, no second request.
    let out = run.apply(&mut bar, &mut slot, &request);
    let [ClientMessage::SetManeuver(m)] = out.as_slice() else {
        panic!("{out:?}");
    };
    assert_eq!(
        (m.field_00, m.object_id, m.field_08),
        (ship_id, npc_id, 0xa)
    );
    assert!(slot.pending);
}

/// The Formation button (`ActivateManeuver`): the manager takes the
/// behaviour, so the bar voices it and sends the request.
#[test]
fn the_formation_button_sends_the_request() {
    let Some(mut run) = Run::new() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let npc = run.npc(200.0);
    let npc_id = run.id(npc);
    let _ = game_app::player_target::set_target(&mut run.world, run.ship, Some(npc), 0xffff);
    let mut bar = BarState {
        behavior_ids: vec![0x13, 2, 7, 0xa],
        names: vec![
            b"FreeFlight".to_vec(),
            b"Goto".to_vec(),
            b"Dock".to_vec(),
            b"Formation".to_vec(),
        ],
        ..BarState::default()
    };
    let mut slot = HudRequestSlot::default();
    let mut voices = Vec::new();
    let out = apply(
        &mut run.world,
        Some(run.ship),
        &mut bar,
        &[ManeuverCommand::Activate(3)],
        0.0,
        1.0 / 30.0,
        &mut voices,
        &mut slot,
    );
    let [ClientMessage::RequestEvent(e)] = out.as_slice() else {
        panic!("{out:?}");
    };
    assert_eq!(e.arg2, npc_id);
    assert_eq!(voices, [(create_id(b"Formation"), false)]);
    assert!(slot.pending);
}

/// A target in a formation: the request asks to join its leader's.
#[test]
fn the_request_names_the_targets_formation_leader() {
    let Some(mut run) = Run::new() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let leader = run.npc(300.0);
    let wing = run.npc(200.0);
    assert_eq!(
        run.world
            .update_formation_state(wing, Some(leader), Vector::new(30.0, 0.0, 0.0)),
        0
    );
    run.world.step(run.system, 1.0 / 30.0);
    let leader_id = run.id(leader);
    let _ = game_app::player_target::set_target(&mut run.world, run.ship, Some(wing), 0xffff);
    let mut bar = BarState::default();
    let mut slot = HudRequestSlot::default();
    let out = run.apply(&mut bar, &mut slot, &[ManeuverCommand::Request(0xa)]);
    let [ClientMessage::RequestEvent(e)] = out.as_slice() else {
        panic!("{out:?}");
    };
    assert_eq!(e.arg2, leader_id);
    assert_eq!(bar.formation_target, Some(leader_id));
}

/// `OnResult`: joined (0) sets state 2 and the formation directive (the
/// accepted request's `SetManeuver`); together already (-1) only state 2;
/// another refusal state 3 and free flight; an answer of another type is
/// not the bar's. The callback answers once (`hear`).
#[test]
fn the_answer_sets_the_formation_state() {
    let Some(mut run) = Run::new() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let npc = run.npc(200.0);
    let npc_id = run.id(npc);
    let _ = game_app::player_target::set_target(&mut run.world, run.ship, Some(npc), 0xffff);
    let mut bar = BarState::default();
    let mut slot = HudRequestSlot::default();
    let _ = run.apply(&mut bar, &mut slot, &[ManeuverCommand::Request(0xa)]);
    assert!(slot.pending);

    // Another type: heard (the callback is dropped), not acted on.
    assert!(slot.hear(0, 4, -1));
    assert!(!slot.hear(1, 0, 0), "the callback answers once");
    assert!(run.apply(&mut bar, &mut slot, &[]).is_empty());
    assert_eq!(bar.formation_state, 1);

    // Together already.
    slot.pending = true;
    assert!(slot.hear(1, -1, 0));
    assert!(run.apply(&mut bar, &mut slot, &[]).is_empty());
    assert_eq!(bar.formation_state, 2);

    // Joined: the formation directive with its `SetManeuver`.
    slot.pending = true;
    assert!(slot.hear(1, 0, 0));
    let out = run.apply(&mut bar, &mut slot, &[]);
    let [ClientMessage::SetManeuver(m)] = out.as_slice() else {
        panic!("{out:?}");
    };
    assert_eq!((m.object_id, m.field_08), (npc_id, 0xa));
    assert_eq!(bar.formation_state, 2);
    assert_eq!(run.behavior(), 10, "the formation behaviour");

    // Refused (no free slot): state 3 and free flight.
    slot.pending = true;
    assert!(slot.hear(1, -5, 0));
    let out = run.apply(&mut bar, &mut slot, &[]);
    let [ClientMessage::SetManeuver(m)] = out.as_slice() else {
        panic!("{out:?}");
    };
    assert_eq!(m.field_08, u32::MAX);
    assert_eq!(bar.formation_state, 3);
    assert_eq!(run.behavior(), 0x13);
    assert!(!slot.pending);
}
