//! The jump slots of the single-player client over the original data
//! (`outdir/`, decision O15; work package P5.6, D1425).
//!
//! - `an_airlock_arrival_puts_the_ship_at_the_pose`: `SendServerSystemSwitchIn`
//!   without the jump type bits brings the client's ship in through the
//!   airlock (`CShip::airlock_in` on the shared world's ship): it stands at
//!   the arrival position, and the call is logged as the C++ proxy logs it.
//! - `a_switch_out_without_the_ship_only_logs`: the switch out of a ship
//!   the client does not know logs the call and changes nothing.
//! - `a_leaders_jump_leaves_the_following_player_the_gate`: a ship that
//!   jumps is handed to this connection with control exclusion 1 until it
//!   is in the tunnel, and the player behind its leader keeps the gate.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::objects::{ClientObject, ClientObjectKind};
use game_app::receiver::ClientReceiver;
use game_app::space_frame::{LocalPlayer, simulate};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::to_client::{SystemSwitchIn, SystemSwitchOut};
use game_sim::protocol::{CommonMessage, ToClient, ToServer};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

/// The player's connection; no test here has a ship of the player's.
const PLAYER: LocalPlayer = LocalPlayer {
    connection: 1,
    ship: 0,
    collisions_suppressed: false,
};

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn world() -> Option<(World, u32)> {
    world_with(false)
}

/// The test world, with single player's hand-over of objects to the client
/// (O64) on or off.
fn world_with(client_hand_over: bool) -> Option<(World, u32)> {
    client_world(true, client_hand_over)
}

/// The test world, shared with the local server or a remote client's own.
fn client_world(single_player: bool, client_hand_over: bool) -> Option<(World, u32)> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player,
        server_physics: false,
        client_hand_over,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    world.load_system(system);
    Some((world, system))
}

/// The frame's end of a landed ship `id`: it is marked done, stays in the
/// client's records for the draw, and goes in the reap after it.
fn reap_landed(
    r: &mut ClientReceiver,
    world: &mut World,
    id: u32,
    landed: &[(game_app::objects::GameobjKey, ObjHandle)],
) {
    let mut destruction = game_app::destruction::Destruction::default();
    for &(key, h) in landed {
        destruction.landed(key, h, &mut r.objects);
        assert!(r.objects.is_done(key) && r.objects.get(key).is_some());
    }
    let mut rng = neuron_core::rng::CrtRand::default();
    destruction.reap(&mut game_app::destruction::DestructionCx {
        world,
        objects: &mut r.objects,
        effects: &mut game_app::space_effects::SpaceEffects::default(),
        db: &Default::default(),
        fx: &mut game_app::fx_host::no_fx(),
        options: game_app::effect_spawn::SpawnOptions {
            effects: true,
            particles: true,
        },
        player: None,
        rng: &mut rng,
    });
    assert!(r.objects.find(id, 1).is_none(), "reaped after the draw");
}

#[test]
fn an_airlock_arrival_puts_the_ship_at_the_pose() {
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
    let mut r = ClientReceiver::new(true);
    r.objects.physics_active = true;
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
    let arrival = SystemSwitchIn {
        field_00: id,
        field_04: 0,
        position: [1000.0, -50.0, 250.0],
        orientation: [1.0, 0.0, 0.0, 0.0],
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(arrival.into()));
    let at = world.get(ship).expect("ship").engine.position;
    assert_eq!(at, Vector::new(1000.0, -50.0, 250.0));
    let lines = r
        .log
        .as_ref()
        .map(|l| l.lines().to_vec())
        .unwrap_or_default();
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].contains(r#""slot":58,"m":"SendServerSystemSwitchIn""#),
        "{}",
        lines[0]
    );
    assert!(r.unported_effects.is_empty(), "{:?}", r.unported_effects);
}

#[test]
fn a_switch_out_without_the_ship_only_logs() {
    let mut r = ClientReceiver::new(true);
    let out = SystemSwitchOut {
        field_00: 0x44,
        field_04: 0x55,
    };
    r.deliver(None, 1, ToClient::Server(out.into()));
    let lines = r
        .log
        .as_ref()
        .map(|l| l.lines().to_vec())
        .unwrap_or_default();
    assert_eq!(
        lines,
        [
            r#"{"frame":0,"seq":1,"slot":57,"m":"SendServerSystemSwitchOut","a":{"ClientId":1,"Info":"4400000055000000"}}"#
        ]
    );
    assert_eq!(r.player.pending_jump_system, 0);
    assert!(r.unported.is_empty() && r.unported_effects.is_empty());
}

/// `SendServerSystemSwitchOut`'s event 3 to the player's behaviour manager
/// (D1425): the leader of his formation jumps, and he keeps the gate to
/// follow through; another ship's jump tells him nothing of it.
///
/// The event clears the player's guns' targets. His client tells a remote
/// server itself and leaves nothing for the server of single player, which
/// would tell the player.
#[test]
fn a_leaders_jump_leaves_the_following_player_the_gate() {
    for single_player in [true, false] {
        leaders_jump(single_player);
    }
}

fn leaders_jump(single_player: bool) {
    use game_app::jump::JUMP_TYPE_BITS;
    use game_sim::ai::state_graph::GraphType;
    let Some((mut world, system)) = client_world(single_player, false) else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let gate = world.load_system_solars(system).into_iter().find(|&h| {
        let gate = world.get(h);
        gate.is_some_and(|o| o.simple.type_bits & JUMP_TYPE_BITS != 0)
    });
    let gate = gate.expect("a jump gate");
    let mut ships = [0.0, 200.0, 400.0].map(|x| {
        let spawn = ShipSpawn::new(
            create_id(b"ge_fighter"),
            create_id(b"msn_playerloadout"),
            Vector::new(x, 0.0, 0.0),
            Matrix::IDENTITY,
        );
        world.spawn_ship(system, &spawn).expect("the ship")
    });
    let [player, leader, other] = &mut ships;
    let (player, leader, other) = (*player, *leader, *other);
    world
        .get_mut(player)
        .and_then(|o| o.as_ship_mut())
        .expect("the player")
        .is_player = true;
    let graph = world.data().state_graphs.find(b"Player", GraphType::Leader);
    assert!(world.create_behavior_interface(player, graph));
    let id = |world: &World, h: ObjHandle| world.get(h).expect("it is there").simple.id;
    let mut r = ClientReceiver::new(single_player);
    r.objects.physics_active = true;
    let kinds = [
        (gate, ClientObjectKind::Solar),
        (player, ClientObjectKind::Ship),
        (leader, ClientObjectKind::Ship),
        (other, ClientObjectKind::Ship),
    ];
    for (h, kind) in kinds {
        r.objects.register(
            ClientObject {
                id: id(&world, h),
                kind,
                archetype: 0,
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
    }
    r.player.character_id = id(&world, player);
    r.login.connection_id = PLAYER.connection;
    let follow = game_sim::ai::world::AiCommand::SetFormationLeader(Some(leader));
    let _ = game_sim::ai::world::AiWorld::command(&mut world, player, follow);
    let kept = |world: &World| {
        let manager = world.behavior_manager(player).expect("the manager");
        manager.state.sys.formation.value_b0
    };
    let guns: Vec<u16> = {
        let eq = world.get(player).and_then(|o| o.as_equipped());
        let eq = &eq.expect("its equipment").equipment;
        eq.traverse(game_sim::equip::types::GUN, false)
            .into_iter()
            .filter_map(|slot| eq.get(slot).map(|gun| gun.id))
            .collect()
    };
    assert!(!guns.is_empty());
    for (ship, gate_kept) in [(other, None), (leader, Some(id(&world, gate)))] {
        let out = SystemSwitchOut {
            field_00: id(&world, ship),
            field_04: id(&world, gate),
        };
        for &gun in &guns {
            assert!(world.gun_set_target(player, gun, Some(gate), 0));
        }
        let _ = world.take_server_requests();
        r.deliver(Some(&mut world), 1, ToClient::Server(out.into()));
        assert_eq!(kept(&world), gate_kept);
        // The ship that goes is this connection's from now on, with control
        // exclusion 1 (`SetOwnerPlayer`, `set_control_exclusion(1)`); the
        // player's own is as it was.
        let held = |world: &World, h: ObjHandle| {
            let o = world.get(h).expect("it is there");
            let exclusion = o.as_equipped().expect("its equipment").control_exclusion;
            (o.simple.owner_player, exclusion)
        };
        assert_eq!(held(&world, ship), (PLAYER.connection, 1));
        assert_eq!(held(&world, player), (0, 0));
        // The client's frame updates it as one of its own from here: its
        // jump-out action runs on, and nothing of its is asked of the
        // server in the player's name.
        assert!(world.jump_out_state(ship).is_some());
        let requests =
            game_app::space_frame::update_all(&mut world, &r.objects, PLAYER.connection, 0.01);
        assert!(requests.droppers.is_empty() && requests.voices.is_empty());
        assert!(world.jump_out_state(ship).is_some());
        // In the tunnel the shared world's ship is the server's again
        // (`SetJumpState(2)` in single player).
        if single_player {
            world.mark_jumped_out(ship);
            assert_eq!(held(&world, ship), (0, 0));
        }
        for &gun in &guns {
            assert!(!world.gun_set_target(player, gun, None, 0), "cleared");
        }
        assert!(world.take_server_requests().is_empty(), "none is left");
        let told: Vec<u16> = std::mem::take(&mut r.outbox)
            .into_iter()
            .filter_map(|m| match m {
                ToServer::Common(CommonMessage::SetTarget(t)) => {
                    assert_eq!((t.object_id, t.target_id), (id(&world, player), 0));
                    Some(t.sub_obj_id)
                }
                _ => None,
            })
            .collect();
        assert_eq!(told, if single_player { vec![] } else { guns.clone() });
    }
}

/// `a_jump_through_a_gate_switches_the_ship_to_its_system`: the player's
/// ship leaves through one of Cinderwell's jump gates. The jump takes the
/// gate's `jumpeffect.ini` timings, reaches the switch with the gate's
/// destination, waits there for the server's jump-in order, and the
/// switch moves the ship into the destination system.
#[test]
fn a_jump_through_a_gate_switches_the_ship_to_its_system() {
    use game_app::jump::{JUMP_TYPE_BITS, JumpStep, load_jump_effects, switch_system};
    use game_sim::object::KindData;
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let gate = world.load_system_solars(system).into_iter().find(|&h| {
        world.get(h).is_some_and(|o| {
            o.simple.type_bits & JUMP_TYPE_BITS != 0
                && matches!(&o.data, KindData::Solar(s) if s.dest_system != 0)
        })
    });
    let Some(gate) = gate else {
        panic!("Cinderwell has a jump gate");
    };
    let (gate_id, dest) = {
        let o = world.get(gate).expect("gate");
        let KindData::Solar(s) = &o.data else {
            unreachable!()
        };
        (o.simple.id, s.dest_system)
    };
    let spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::new(0.0, 0.0, 0.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("the ship");
    let id = world.get(ship).expect("ship").simple.id;
    // The player's own ship (owner 1, the connection the frame passes),
    // whose actions the single-player client updates.
    world.get_mut(ship).expect("ship").simple.owner_player = 1;
    let mut r = ClientReceiver::new(false);
    r.player.character_id = id;
    r.objects.physics_active = true;
    r.jumps.descs = load_jump_effects(&Host::new(outdir().join("data")), b"fx\\jumpeffect.ini");
    assert!(!r.jumps.descs.is_empty(), "the jump effects load");
    for (oid, kind, h) in [
        (id, ClientObjectKind::Ship, ship),
        (gate_id, ClientObjectKind::Solar, gate),
    ] {
        r.objects.register(
            ClientObject {
                id: oid,
                kind,
                archetype: 0,
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
    }
    let out = SystemSwitchOut {
        field_00: id,
        field_04: gate_id,
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(out.into()));
    let jump = r.jumps.ships.get(&id).copied().expect("the jump began");
    assert_eq!((jump.state, jump.dest_system), (1, dest));
    println!(
        "jump out {} s, tunnel {} s",
        jump.jump_out_time, jump.jump_out_tunnel_time
    );
    // `Action_JumpOut`: over the jump-out time the ship moves into the
    // gate's jump-out frame, then the action is done.
    let frame = world
        .jump_out_frame(gate)
        .expect("the gate's jump-out hardpoint");
    assert!(world.jump_out_state(ship).is_some(), "the jump-out action");
    let frames = (jump.jump_out_time * 30.0) as u32 + 10;
    for _ in 0..frames {
        let _ = simulate(
            &mut world,
            &r.objects,
            system,
            PLAYER,
            1.0 / 30.0,
            &mut Default::default(),
        );
    }
    let at = world.get(ship).expect("ship").engine.position;
    let dist = |a: Vector, b: Vector| {
        let d = |p: f32, q: f32| f64::from(p) - f64::from(q);
        (d(a.x, b.x).powi(2) + d(a.y, b.y).powi(2) + d(a.z, b.z).powi(2)).sqrt()
    };
    let path = dist(Vector::new(0.0, 0.0, 0.0), frame.0);
    let gap = dist(at, frame.0);
    println!("{path:.0} m to the gate's frame, {gap:.1} m short at the end");
    // Past the duration the action ends without a last beam, so the last
    // eased step stops just short of the frame.
    assert!(gap < path * 0.001, "the ship ends at the gate's frame");
    assert!(
        world.jump_out_state(ship).is_none(),
        "the done action is removed"
    );
    let handle = |q: u32| (q == id).then_some(ship);
    let mut steps = Vec::new();
    for _ in 0..30 * 20 {
        let mut rand = r.objects.rand.clone();
        steps.extend(r.jumps.update(&mut rand, 1.0 / 30.0, id, &[id], &handle));
        r.objects.rand = rand;
    }
    assert_eq!(
        steps,
        [
            JumpStep::PlayerCamera,
            JumpStep::DropTarget { ship: id },
            JumpStep::Effect(game_app::jump::JumpFx::Enter {
                ship: id,
                effect: 0
            }),
            JumpStep::EnterTunnel { ship },
            JumpStep::FadeOut,
            JumpStep::PendingSystem(dest),
            JumpStep::FadeIn
        ]
    );
    assert_eq!(
        r.jumps.ships[&id].state, 3,
        "it waits for the jump-in order"
    );
    assert!(switch_system(&mut world, ship, dest, |w| w.load_system(dest)));
    assert_eq!(world.get(ship).expect("ship").physical.system, dest);
}

/// D1290: `SendServerLand` with a dock on the player's ship. The base
/// becomes the player's (`EnterBaseFromDock`); the ship's `Action_Land`
/// runs it into the station and, once its 3 s run is over, asks for the
/// dock's base (`SetPendingLandBase`), which the space state takes.
#[test]
fn the_players_ship_lands_at_a_dock_and_asks_for_its_base() {
    use game_sim::protocol::to_client::Land;
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let dock = world
        .load_system_solars(system)
        .into_iter()
        .find(|&h| {
            world
                .get(h)
                .and_then(|o| o.as_equipped())
                .is_some_and(|e| e.docking_point_base != 0)
                && world.launch_pos(h, 0).0
        })
        .expect("a docking station");
    let base = world
        .get(dock)
        .and_then(|o| o.as_equipped())
        .map(|e| e.docking_point_base)
        .expect("its base");
    let (_, at, _) = world.launch_pos(dock, 0);
    let spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::new(at.x + 300.0, at.y, at.z),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("the ship");
    let id = world.get(ship).expect("ship").simple.id;
    let dock_id = world.get(dock).expect("dock").simple.id;
    let mut r = ClientReceiver::new(true);
    r.objects.physics_active = true;
    r.player.character_id = id;
    for (oid, kind, h) in [
        (id, ClientObjectKind::Ship, ship),
        (dock_id, ClientObjectKind::Solar, dock),
    ] {
        r.objects.register(
            ClientObject {
                id: oid,
                kind,
                archetype: 0,
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
    }
    let land = Land {
        field_00: id,
        field_04: dock_id,
        field_08: base,
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(land.into()));
    assert_eq!(r.lands, [(id, true)]);
    assert!(world.land_state(ship).is_some(), "Action_Land on the ship");
    // The docking camera on the dock's HPDockCamA, its 3 s sequence armed.
    let frame = r
        .docking_camera
        .take()
        .expect("the docking camera asked for");
    let (cam_at, _) = frame.expect("the dock's HPDockCamA");
    let mut app = game_app::space_state::SpaceApp::new(Default::default(), system);
    let _ = app.cameras.switch_mode(b"player");
    app.apply_camera_installs(&mut world, Some(ship));
    app.request_docking_camera(&mut world, Some(ship), frame, 3.0);
    assert_eq!(
        app.cameras.active(),
        Some(game_app::space_camera::SpaceCameraMode::Docking)
    );
    assert_eq!(
        app.cameras
            .camera(game_app::space_camera::SpaceCameraMode::Docking)
            .camera
            .world_pos,
        cam_at
    );
    assert!(app.docking.fade_pending);
    // Its attach holds the ship (PT118): no more steering or strafing from
    // the keys, once for each time the camera comes.
    let steer = |world: &mut World| {
        let _ = world.with_behavior_manager(ship, |m, w| {
            m.update_current_behavior_direction(w, ship, Vector::new(0.0, 1.0, 0.0));
        });
    };
    let steered = |world: &mut World| {
        let direction = world.with_behavior_manager(ship, |m, _| m.state.last_direction);
        direction.expect("its behaviour manager") != Vector::ZERO
    };
    steer(&mut world);
    assert!(steered(&mut world));
    game_app::space_state::docking_attach(&mut app, &mut world, Some(ship));
    assert!(!steered(&mut world), "the camera's attach stops it");
    steer(&mut world);
    game_app::space_state::docking_attach(&mut app, &mut world, Some(ship));
    assert!(steered(&mut world), "not without the camera coming again");
    assert!(
        app.script_effects
            .contains(&game_app::space_camera_script::ScriptEffect::Letterbox {
                target: 1.0,
                speed: 3.0
            }),
        "the bars in"
    );
    let mut frames = 0;
    while r.player.pending_land_base == 0 && frames < 200 {
        world.step(system, 1.0 / 30.0);
        let landed = game_app::space_state::update_lands(&mut r, &mut world, 1.0 / 30.0);
        assert!(landed.is_empty(), "the player's ship stays");
        frames += 1;
    }
    assert_eq!(r.player.pending_land_base, base, "after {frames} frames");
    assert!(
        r.lands.is_empty() && world.land_state(ship).is_none(),
        "the action went"
    );
    assert!(r.objects.find(id, 1).is_some(), "the player's ship stays");
}

/// D2043: the server's unload of the system the player's ship docks out
/// of comes before the client's `SendServerLand`, and in single player the
/// world hands the ship and its dock over to the client there (O64), as the
/// reference's unload deletes only the server's wrappers. The land follows
/// the held handles: `Action_Land` runs on the ship in the unloaded
/// system's physics, which stays, and asks for the dock's base after its
/// 3 s run, not at once. The client's teardown lets go of both
/// and the physics world goes with them.
#[test]
fn a_land_after_the_unload_runs_on_the_handed_over_ship_and_dock() {
    use game_sim::protocol::to_client::Land;
    let Some((mut world, system)) = world_with(true) else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let ring = create_id(b"he01_02_dock_ring");
    world.load_system_solars_where(system, |s| s.nickname == ring);
    let dock = world.find(ring).expect("he01_02_dock_ring spawns");
    let base = world
        .get(dock)
        .and_then(|o| o.as_equipped())
        .map(|e| e.docking_point_base)
        .expect("its base");
    let (_, at, _) = world.launch_pos(dock, 0);
    let spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::new(at.x + 300.0, at.y, at.z),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("the ship");
    let id = world.get(ship).expect("ship").simple.id;
    let mut r = ClientReceiver::new(true);
    r.objects.physics_active = true;
    r.player.character_id = id;
    for (oid, kind, h) in [
        (id, ClientObjectKind::Ship, ship),
        (ring, ClientObjectKind::Solar, dock),
    ] {
        r.objects.register(
            ClientObject {
                id: oid,
                kind,
                archetype: 0,
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
    }
    // The server's landing: the ship and the dock marked for the client,
    // then the system unloaded.
    world.hold_for_client(ship);
    world.hold_for_client(dock);
    world.unload_system(system);
    let held = world.held_handle(id).expect("the ship is held");
    let land = Land {
        field_00: id,
        field_04: ring,
        field_08: base,
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(land.into()));
    assert_eq!(r.lands, [(id, true)]);
    assert_eq!(
        r.objects.find(id, 1).and_then(|(_, o)| o.handle),
        Some(held),
        "the record follows the held ship"
    );
    assert!(world.land_state(held).is_some(), "Action_Land on the ship");
    assert!(
        matches!(r.docking_camera, Some(Some(_))),
        "the docking camera on the held dock's HPDockCamA"
    );
    assert_eq!(r.player.pending_land_base, 0, "not at once");
    let mut frames = 0;
    while r.player.pending_land_base == 0 && frames < 200 {
        world.step_physics(system, 1.0 / 30.0);
        let landed = game_app::space_state::update_lands(&mut r, &mut world, 1.0 / 30.0);
        assert!(landed.is_empty(), "the player's ship stays");
        frames += 1;
    }
    assert_eq!(r.player.pending_land_base, base);
    // 1/30 s steps summed in `f32` reach 3.0 on the 90th or the 91st.
    assert!((90..=91).contains(&frames), "after the 3 s run: {frames}");
    world.release_all_held();
    assert!(world.get(held).is_none());
    assert!(world.physics(system).is_none());
}

/// D1290: another ship's landing at a dock ends (here at once: the first
/// docking station of the system has no `docking_camera`) and the ship
/// leaves the client's records (`Slot15c(true)` and the frame's reap), its collisions
/// off; the player's request is not touched and no camera is asked for.
#[test]
fn another_ships_landing_ends_with_it_reaped() {
    another_ship_lands(true);
}

/// The same on a remote server, whose client's world is its own: the landed
/// ship goes from it with the record.
#[test]
fn another_ships_landing_ends_it_in_a_remote_clients_world() {
    another_ship_lands(false);
}

fn another_ship_lands(single_player: bool) {
    use game_sim::protocol::to_client::Land;
    let Some((mut world, system)) = client_world(single_player, false) else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let dock = world
        .load_system_solars(system)
        .into_iter()
        .find(|&h| {
            world
                .get(h)
                .and_then(|o| o.as_equipped())
                .is_some_and(|e| e.docking_point_base != 0)
                && world.launch_pos(h, 0).0
        })
        .expect("a docking station");
    let base = world
        .get(dock)
        .and_then(|o| o.as_equipped())
        .map(|e| e.docking_point_base)
        .expect("its base");
    let (_, at, _) = world.launch_pos(dock, 0);
    let spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::new(at.x + 300.0, at.y, at.z),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("the ship");
    let id = world.get(ship).expect("ship").simple.id;
    let dock_id = world.get(dock).expect("dock").simple.id;
    let mut r = ClientReceiver::new(single_player);
    r.objects.physics_active = true;
    for (oid, kind, h) in [
        (id, ClientObjectKind::Ship, ship),
        (dock_id, ClientObjectKind::Solar, dock),
    ] {
        r.objects.register(
            ClientObject {
                id: oid,
                kind,
                archetype: 0,
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
    }
    let land = Land {
        field_00: id,
        field_04: dock_id,
        field_08: base,
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(land.into()));
    assert_eq!(r.lands, [(id, false)]);
    assert!(r.docking_camera.is_none(), "no camera for another ship");
    let mut frames = 0;
    let mut landed = Vec::new();
    while landed.is_empty() && frames < 200 {
        world.step(system, 1.0 / 30.0);
        landed = game_app::space_state::update_lands(&mut r, &mut world, 1.0 / 30.0);
        frames += 1;
    }
    reap_landed(&mut r, &mut world, id, &landed);
    let ended = world.get(ship).is_none_or(|o| o.dead);
    assert_eq!(ended, !single_player, "the server ends a shared ship");
    assert_eq!(r.player.pending_land_base, 0);
    assert!(r.lands.is_empty() && world.land_state(ship).is_none());
}

/// D1292: the player's dock behaviour asks for a port (its pending request
/// on the shared world's manager); the server's answer reaches the client
/// (`SendServerRequestReturned`), whose ship hands it to the behaviour
/// (`World::request_returned`, the request ended by the grant's
/// `OnResult`) and queues `dock_granted` on the NeuroNet voice queue.
#[test]
fn the_players_dock_answer_reaches_its_behaviour_and_is_voiced() {
    use game_sim::ai::behavior::{DirectiveOp, DockOp};
    use game_sim::protocol::to_client::RequestReturned;
    let Some((mut world, system)) = world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let dock = world
        .load_system_solars(system)
        .into_iter()
        .find(|&h| {
            world
                .get(h)
                .and_then(|o| o.as_equipped())
                .is_some_and(|e| e.docking_point_base != 0)
                && world.launch_pos(h, 0).0
        })
        .expect("a docking station");
    let (_, at, _) = world.launch_pos(dock, 0);
    let mut spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::new(at.x + 300.0, at.y, at.z),
        Matrix::IDENTITY,
    );
    spawn.owner_player = 1;
    let ship = world.spawn_ship(system, &spawn).expect("the ship");
    let id = world.get(ship).expect("ship").simple.id;
    let dock_id = world.get(dock).expect("dock").simple.id;
    let graph = world
        .data()
        .state_graphs
        .find(b"FIGHTER", game_sim::ai::state_graph::GraphType::Leader);
    assert_eq!(world.submit_state(ship, graph, None), 0);
    world.submit_directive(
        ship,
        &DirectiveOp::Dock(DockOp {
            dock_object: dock_id,
            ..DockOp::default()
        }),
    );
    let mut r = ClientReceiver::new(true);
    r.objects.physics_active = true;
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
    let pending = |w: &World| {
        w.behavior_manager(ship)
            .is_some_and(|m| m.state.pending_request.is_some())
    };
    let mut frames = 0;
    while !pending(&world) && frames < 3000 {
        world.step(system, 1.0 / 30.0);
        let _ = simulate(
            &mut world,
            &r.objects,
            system,
            LocalPlayer {
                connection: id,
                ship: id,
                collisions_suppressed: false,
            },
            1.0 / 30.0,
            &mut Default::default(),
        );
        frames += 1;
    }
    assert!(
        pending(&world),
        "the dock behaviour asked after {frames} frames"
    );
    // The server's grant, as the client hears it.
    let m = RequestReturned {
        object_id: id,
        request_type: 0,
        response: 4,
        field_26: 0,
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(m.clone().into()));
    assert_eq!(
        r.player.nn_voice_requests,
        [(create_id(b"dock_granted"), false)]
    );
    assert!(r.unported_effects.is_empty());
    // An answer with no request pending is stale: nothing voiced.
    let manager = world.behavior_manager(ship).expect("manager");
    if manager.state.pending_request.is_none() {
        r.deliver(Some(&mut world), 1, ToClient::Server(m.into()));
        assert_eq!(r.player.nn_voice_requests.len(), 1);
    }
}

/// `world()` with the single-player hand-over on (decision O64): an
/// object the server destroys after announcing it is held for the client.
fn handing_world() -> Option<(World, u32)> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    world.load_system(system);
    Some((world, system))
}

/// A ship the server destroyed and held for the client (O64), registered
/// on the client under the held handle; its id and held handle.
fn held_ship(
    world: &mut World,
    system: u32,
    r: &mut ClientReceiver,
    at: Vector,
) -> (u32, ObjHandle) {
    let spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        at,
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("the ship");
    let id = world.get(ship).expect("ship").simple.id;
    world.destroy(ship, 0);
    world.hold_for_client(ship);
    world.reap();
    let held = world.held_handle(id).expect("held for the client");
    assert!(world.body(held).is_some(), "its body stays with it");
    r.objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: 0,
            handle: Some(held),
            remote_physics: false,
        },
        world,
    );
    (id, held)
}

/// PT10 (o1 f11385): a landing ship the server destroyed and held for the
/// client goes with its body once its landing ends and the client reaps
/// it (`ClientObjDb_Reap` deletes the game object, which releases the
/// world's), so its simulation unit leaves the physics as in the C++.
#[test]
fn a_held_ship_that_lands_is_released_with_its_body() {
    use game_sim::protocol::to_client::Land;
    let Some((mut world, system)) = handing_world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let dock = world
        .load_system_solars(system)
        .into_iter()
        .find(|&h| {
            world
                .get(h)
                .and_then(|o| o.as_equipped())
                .is_some_and(|e| e.docking_point_base != 0)
                && world.launch_pos(h, 0).0
        })
        .expect("a docking station");
    let base = world
        .get(dock)
        .and_then(|o| o.as_equipped())
        .map(|e| e.docking_point_base)
        .expect("its base");
    let (_, at, _) = world.launch_pos(dock, 0);
    let mut r = ClientReceiver::new(true);
    r.objects.physics_active = true;
    let (id, held) = held_ship(
        &mut world,
        system,
        &mut r,
        Vector::new(at.x + 300.0, at.y, at.z),
    );
    let dock_id = world.get(dock).expect("dock").simple.id;
    r.objects.register(
        ClientObject {
            id: dock_id,
            kind: ClientObjectKind::Solar,
            archetype: 0,
            handle: Some(dock),
            remote_physics: false,
        },
        &world,
    );
    let land = Land {
        field_00: id,
        field_04: dock_id,
        field_08: base,
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(land.into()));
    assert_eq!(r.lands, [(id, false)]);
    let mut frames = 0;
    let mut landed = Vec::new();
    while landed.is_empty() && frames < 200 {
        world.step(system, 1.0 / 30.0);
        landed = game_app::space_state::update_lands(&mut r, &mut world, 1.0 / 30.0);
        frames += 1;
    }
    reap_landed(&mut r, &mut world, id, &landed);
    assert_eq!(world.held_handle(id), None, "no longer held");
    assert!(world.get(held).is_none(), "the world's object went");
}

/// PT10: a destroy whose object the client no longer has is declined
/// (`connect(GetClientObjDb())` never runs): the world frees the object it
/// held for the client, with its body.
#[test]
fn a_destroy_the_client_cannot_take_frees_the_held_object() {
    use game_sim::protocol::to_client::DestroyObject;
    let Some((mut world, system)) = handing_world() else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let mut r = ClientReceiver::new(true);
    r.objects.physics_active = true;
    let (id, held) = held_ship(&mut world, system, &mut r, Vector::new(0.0, 0.0, 0.0));
    let key = r.objects.find(id, 1).map(|(k, _)| k).expect("registered");
    let _ = r.objects.unregister(key);
    let destroy = DestroyObject {
        object_id: id,
        field_04: 0,
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(destroy.into()));
    assert_eq!(r.declined, [id]);
    r.release_declined(&mut world);
    assert!(r.declined.is_empty());
    assert_eq!(world.held_handle(id), None);
    assert!(world.get(held).is_none(), "the world's object went");
}

/// PT10 (o1 f11384): a type 0 destroy that reaches the client before the
/// server's reap hands the object over (O64) is that object's death, not a
/// ship the server kept: the record waits for the hand-over and the death
/// then frees the held object with its body, as `Slot19c(0)` does.
#[test]
fn a_destroy_before_the_hand_over_waits_for_it() {
    use game_sim::protocol::to_client::DestroyObject;
    let Some((mut world, system)) = handing_world() else {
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
    let mut r = ClientReceiver::new(true);
    r.objects.physics_active = true;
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
    world.destroy(ship, 0);
    world.hold_for_client(ship);
    let destroy = DestroyObject {
        object_id: id,
        field_04: 0,
    };
    r.deliver(Some(&mut world), 1, ToClient::Server(destroy.into()));
    assert!(r.vanished.is_empty(), "not a ship the server kept");
    assert!(r.objects.find(id, 1).is_some(), "the record waits");
    world.reap();
    let held = world.held_handle(id).expect("handed over");
    r.resolve_pending_deaths(&world);
    assert_eq!(r.deaths.len(), 1);
    assert_eq!(r.deaths[0].handle, held);
    assert_eq!(r.deaths[0].destroy_type, 0);
}
