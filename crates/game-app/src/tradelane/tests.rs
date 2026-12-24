//! The ring runtime over a world of three lane rings on the z axis.

use std::sync::Arc;

use game_sim::data::archetype::eq_obj::{Ship, Solar};
use game_sim::data::config::GameData;
use game_sim::object::world::{ShipSpawn, SolarSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use neuron_core::math::{Matrix, Transform, Vector};

use super::{LaneView, TradeLanes};
use crate::objects::{ClientObject, ClientObjectKind, ClientObjects, GameobjKey};

pub(crate) const SYSTEM: u32 = 7;
const SHIP_ARCH: u32 = 0x1234;
const RING_ARCH: u32 = 0x4321;
/// The rings' ids: A at z 0, B at -1000, C at -2000, linked A, B, C.
pub(crate) const RINGS: [u32; 3] = [0x101, 0x102, 0x103];
/// The last ring's lane name.
pub(crate) const SPACE_NAME: u32 = 0x5005;

/// A world with the system, a bare ship archetype and a lane-ring solar
/// archetype (type bits 0x80).
pub(crate) fn world() -> World {
    let mut data = GameData::default();
    let ship = Ship::new(&mut data.strings);
    data.archetypes.ships.insert(SHIP_ARCH, ship);
    let mut ring = Solar::default();
    ring.eq_obj.root.nickname = RING_ARCH;
    ring.eq_obj.root.object_type = 0x80;
    data.archetypes.solars.insert(RING_ARCH, ring);
    let mut world = World::new(Arc::new(data), WorldConfig::default());
    world.load_system(SYSTEM);
    world
}

/// The three rings, registered with the client in order.
pub(crate) fn rings(
    world: &mut World,
    objects: &mut ClientObjects,
) -> [(GameobjKey, ObjHandle); 3] {
    let mut out = Vec::new();
    for (i, &id) in RINGS.iter().enumerate() {
        let prev = if i == 0 { 0 } else { RINGS[i - 1] };
        let next = RINGS.get(i + 1).copied().unwrap_or(0);
        let h = world
            .spawn_solar(
                SYSTEM,
                &SolarSpawn {
                    archetype: RING_ARCH,
                    nickname: id,
                    position: Vector::new(0.0, 0.0, -1000.0 * i as f32),
                    prev_ring: prev,
                    next_ring: next,
                    tradelane_space_name: if next == 0 { SPACE_NAME } else { 0 },
                    ..SolarSpawn::default()
                },
            )
            .expect("the ring");
        let id = world.get(h).expect("ring").simple.id;
        let key = objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Solar,
                archetype: RING_ARCH,
                handle: Some(h),
                remote_physics: false,
            },
            world,
        );
        out.push((key, h));
    }
    [out[0], out[1], out[2]]
}

/// A ship with the id `id` at `z`, registered with the client.
pub(crate) fn ship(
    world: &mut World,
    objects: &mut ClientObjects,
    id: u32,
    z: f32,
) -> (GameobjKey, ObjHandle) {
    let h = world
        .spawn_ship(
            SYSTEM,
            &ShipSpawn {
                id: Some(id),
                ..ShipSpawn::new(SHIP_ARCH, 0, Vector::new(0.0, 0.0, z), Matrix::IDENTITY)
            },
        )
        .expect("the ship");
    let key = objects.register(
        ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: SHIP_ARCH,
            handle: Some(h),
            remote_physics: false,
        },
        world,
    );
    (key, h)
}

fn move_to(world: &mut World, h: ObjHandle, z: f32) {
    world.get_mut(h).expect("ship").engine.position = Vector::new(0.0, 0.0, z);
}

#[test]
fn a_ship_runs_the_lane_ring_by_ring_and_the_last_ring_names_it() {
    let mut world = world();
    let mut objects = ClientObjects::default();
    let [(a, _), (b, _), (c, _)] = rings(&mut world, &mut objects);
    let (s, sh) = ship(&mut world, &mut objects, 11, 100.0);
    let mut lanes = TradeLanes::default();
    // The player's own ship, so that the last ring's exit names the lane;
    // it uses the lane, or the tick would take it off.
    world.use_tradelane(sh, true);
    {
        let v = LaneView {
            world: &world,
            objects: &objects,
            player: Some(s),
        };
        // Forward (A's next ring is B): side 1, on A's node, riding, on
        // B's positive side, the travel effect started.
        assert!(lanes.start_command(&v, a, b, s, false));
    }
    assert_eq!(lanes.ring_ships(a, 1), Some(&[11][..]));
    let lane = lanes.ship(s);
    assert!(lane.riding() && lane.on_ring());
    assert_eq!(lane.flags_184, 0xa3);
    let tick = |lanes: &mut TradeLanes, world: &World, objects: &ClientObjects| {
        let v = LaneView {
            world,
            objects,
            player: Some(s),
        };
        lanes.detach_tick(&v, 0.1);
    };
    // Still before A: it stays (the enter point is within 1 s at 2500).
    tick(&mut lanes, &world, &objects);
    assert_eq!(lanes.ring_ships(a, 1), Some(&[11][..]));
    assert_eq!(lanes.ship(s).flags_185 & 3, 3);
    // Past A: on to B's node (made in front of the live list); A's node,
    // empty and dark, goes to the free list in the same pass.
    move_to(&mut world, sh, -100.0);
    tick(&mut lanes, &world, &objects);
    assert_eq!(lanes.ring_ships(b, 1), Some(&[11][..]));
    assert_eq!(lanes.ring_ships(a, 1), None);
    assert_eq!(lanes.live_count(), 1);
    // The player's travel effect is carried to the next ring.
    assert_eq!(lanes.ship(s).flags_184 & 0x40, 0x40);
    // Past B to C, the last ring, whose exit (within its 1 s at 2500)
    // names the lane.
    assert_eq!(lanes.arrival_text, None);
    move_to(&mut world, sh, -1100.0);
    tick(&mut lanes, &world, &objects);
    assert_eq!(lanes.ring_ships(c, 1), Some(&[11][..]));
    move_to(&mut world, sh, -1900.0);
    tick(&mut lanes, &world, &objects);
    assert_eq!(lanes.arrival_text, Some(SPACE_NAME));
    assert_eq!(lanes.ship(s).flags_185 & 4, 4);
    // Past C: the lane ends, the flags cleared, the node freed.
    move_to(&mut world, sh, -2100.0);
    tick(&mut lanes, &world, &objects);
    assert_eq!(lanes.ring_ships(c, 1), None);
    assert_eq!(lanes.live_count(), 0);
    assert_eq!(lanes.ship(s), super::ShipLane::default());
}

/// A ship's lane state goes with its game object, as the reference's is a
/// part of it (PT311).
#[test]
fn a_ship_that_is_gone_takes_its_lane_state_with_it() {
    let mut world = world();
    let mut objects = ClientObjects::default();
    let (kept, _) = ship(&mut world, &mut objects, 11, 100.0);
    let (gone, _) = ship(&mut world, &mut objects, 12, 200.0);
    let mut lanes = TradeLanes::default();
    for key in [kept, gone] {
        lanes.lane(key).flags_184 = 1;
    }
    lanes.forget_gone(&objects);
    assert_eq!(lanes.ships.len(), 2);
    objects.unregister(gone);
    lanes.forget_gone(&objects);
    assert_eq!(lanes.ships.keys().copied().collect::<Vec<_>>(), [kept]);
    assert_eq!(lanes.ship(kept).flags_184, 1);
}

#[test]
fn rings_that_are_not_neighbours_start_nothing() {
    let mut world = world();
    let mut objects = ClientObjects::default();
    let [(a, _), _, (c, _)] = rings(&mut world, &mut objects);
    let (s, _) = ship(&mut world, &mut objects, 11, 100.0);
    let mut lanes = TradeLanes::default();
    let v = LaneView {
        world: &world,
        objects: &objects,
        player: None,
    };
    assert!(!lanes.start_command(&v, a, c, s, false));
    assert_eq!(lanes.live_count(), 0);
    assert!(!lanes.ship(s).on_ring());
}

#[test]
fn a_backward_fast_exit_starts_on_the_exit_ring_and_the_stop_leaves_it() {
    let mut world = world();
    let mut objects = ClientObjects::default();
    let [_, (b, _), (c, _)] = rings(&mut world, &mut objects);
    let (s, _) = ship(&mut world, &mut objects, 12, -2100.0);
    let mut lanes = TradeLanes::default();
    let v = LaneView {
        world: &world,
        objects: &objects,
        player: None,
    };
    // C's previous ring is B: side 0; the fast exit anchors on B and
    // counts the enter effect as done.
    assert!(lanes.start_command(&v, c, b, s, true));
    assert_eq!(lanes.ring_ships(b, 0), Some(&[12][..]));
    assert_eq!(lanes.ship(s).flags_184, 0xa0);
    assert_eq!(lanes.ship(s).flags_185, 2);
    lanes.ship_stop(&v, s);
    assert_eq!(lanes.ring_ships(b, 0), Some(&[][..]));
    assert_eq!(lanes.ship(s), super::ShipLane::default());
    // A stop of a ship on no ring does nothing.
    lanes.ship_stop(&v, s);
}

#[test]
fn a_ring_activation_puts_the_ship_on_its_side_and_the_deactivation_takes_it_off() {
    let mut world = world();
    let mut objects = ClientObjects::default();
    let [(a, _), ..] = rings(&mut world, &mut objects);
    let (s, _) = ship(&mut world, &mut objects, 13, 200.0);
    let mut lanes = TradeLanes::default();
    let v = LaneView {
        world: &world,
        objects: &objects,
        player: None,
    };
    // In front of A (the ring's centre less the ship against z is
    // negative): direction true, side 1; not riding.
    lanes.ring_side_command(&v, a, 13, true);
    assert_eq!(lanes.ring_ships(a, 1), Some(&[13][..]));
    assert!(!lanes.ship(s).riding());
    // Twice: reported, off and on again.
    lanes.ring_side_command(&v, a, 13, true);
    assert_eq!(lanes.ring_ships(a, 1), Some(&[13][..]));
    lanes.ring_side_command(&v, a, 13, false);
    assert_eq!(lanes.ring_ships(a, 1), Some(&[][..]));
    assert!(!lanes.ship(s).on_ring());
    // An unknown ship is ignored.
    lanes.ring_side_command(&v, a, 99, true);
    assert_eq!(lanes.ring_ships(a, 1), Some(&[][..]));
}

#[test]
fn the_shutdown_keeps_the_references_cursor() {
    let mut world = world();
    let mut objects = ClientObjects::default();
    let [(a, _), (b, _), _] = rings(&mut world, &mut objects);
    let (s1, _) = ship(&mut world, &mut objects, 21, 200.0);
    let (s2, _) = ship(&mut world, &mut objects, 22, -800.0);
    let mut lanes = TradeLanes::default();
    let v = LaneView {
        world: &world,
        objects: &objects,
        player: None,
    };
    lanes.ring_side_command(&v, a, 21, true);
    lanes.ring_side_command(&v, b, 22, true);
    assert_eq!(lanes.live_count(), 2);
    // Two live nodes: the head goes, then the walk asks the successor of
    // the remaining one, which is none, and stops.
    lanes.shutdown(&v);
    assert_eq!(lanes.live_count(), 1);
    assert!(!lanes.ship(s2).on_ring());
    assert!(lanes.ship(s1).on_ring());
}

/// The player ship's own lane slots (`FClientShipGameobj::go_tradelane`
/// and `stop_tradelane`'s tails): the go puts the player's ship on the
/// entrance ring's node through `TradeLaneShipGoHandler`, the stop takes it
/// off (`TradeLaneShipStop`); a slot of another ship, or with a ring the
/// client does not have, does nothing.
#[test]
fn the_player_ships_lane_slots_start_and_stop_its_lane() {
    use game_sim::object::world::ClientLaneSlot;
    let mut world = world();
    let mut objects = ClientObjects::default();
    let [(a, ha), (b, hb), _] = rings(&mut world, &mut objects);
    let (player, hp) = ship(&mut world, &mut objects, 12, 100.0);
    let (_, other) = ship(&mut world, &mut objects, 13, 120.0);
    let mut lanes = TradeLanes::default();
    let v = LaneView {
        world: &world,
        objects: &objects,
        player: Some(player),
    };
    let go = |ship| ClientLaneSlot::Go {
        ship,
        entrance: Some(ha),
        exit: Some(hb),
    };
    crate::space_state::client_lane_slots(
        &mut lanes,
        &v,
        &[
            go(other),
            ClientLaneSlot::Go {
                ship: hp,
                entrance: None,
                exit: Some(hb),
            },
        ],
    );
    assert_eq!(lanes.ship(player), super::ShipLane::default(), "nothing");
    let on_a = |lanes: &TradeLanes| {
        [0, 1]
            .iter()
            .any(|&side| lanes.ring_ships(a, side).is_some_and(|s| s.contains(&12)))
    };
    crate::space_state::client_lane_slots(&mut lanes, &v, &[go(hp)]);
    assert!(on_a(&lanes), "the player's ship is on the entrance ring");
    crate::space_state::client_lane_slots(&mut lanes, &v, &[ClientLaneSlot::Stop { ship: hp }]);
    assert!(!on_a(&lanes), "and off it after the stop");
    assert_eq!(lanes.ship(player).flags_184 & 0x20, 0);
    let _ = b;
}

/// The player's tunnel is turned as the ring, along the lane the way the
/// ship flies it, and starts at the ship.
#[test]
fn the_players_tunnel_points_along_the_lane() {
    let ring = Transform::new(
        Matrix {
            m: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
        },
        Vector::new(100.0, 0.0, 0.0),
    );
    let ship = Vector::new(1.0, 2.0, 3.0);
    let forward = super::tunnel_pose(ring, true, ship);
    assert_eq!(forward, Transform::new(ring.rotation, ship));
    let back = super::tunnel_pose(ring, false, ship);
    assert_eq!(
        back.rotation.m,
        [[0.0, 0.0, -1.0], [0.0, 1.0, -0.0], [-1.0, 0.0, -0.0]]
    );
    assert_eq!(back.translation, ship);
}
