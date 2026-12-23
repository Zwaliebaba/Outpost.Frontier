//! The formation helpers over a world of bare ships.

use std::sync::Arc;

use game_sim::ai::behavior::ids;
use game_sim::data::archetype::eq_obj::Ship;
use game_sim::data::config::GameData;
use game_sim::object::world::{ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use neuron_core::math::{Matrix, Vector};

use super::{formation_available, formation_members};

const SYSTEM: u32 = 7;
const ARCH: u32 = 0x1234;

/// A single-player world with one system and a ship archetype without
/// parts.
pub(crate) fn world() -> World {
    world_of(true)
}

/// [`world`], or a remote server's client's.
pub(crate) fn world_of(single_player: bool) -> World {
    let mut data = GameData::default();
    let ship = Ship::new(&mut data.strings);
    data.archetypes.ships.insert(ARCH, ship);
    let mut world = World::new(
        Arc::new(data),
        WorldConfig {
            single_player,
            ..WorldConfig::default()
        },
    );
    world.load_system(SYSTEM);
    world
}

/// A ship with the id `id`.
pub(crate) fn ship(world: &mut World, id: u32) -> ObjHandle {
    world
        .spawn_ship(
            SYSTEM,
            &ShipSpawn {
                id: Some(id),
                ..ShipSpawn::new(ARCH, 0, Vector::ZERO, Matrix::IDENTITY)
            },
        )
        .expect("the ship")
}

/// `leader` heads a formation of `followers` (the leader its own leader,
/// as `add_formation_follower` needs).
pub(crate) fn formation(world: &mut World, leader: ObjHandle, followers: &[ObjHandle]) {
    world
        .get_mut(leader)
        .and_then(|o| o.as_ship_mut())
        .unwrap()
        .formation_leader = Some(leader);
    for &f in followers {
        world
            .get_mut(f)
            .and_then(|o| o.as_ship_mut())
            .unwrap()
            .formation_leader = Some(leader);
        world
            .get_mut(leader)
            .and_then(|o| o.as_ship_mut())
            .unwrap()
            .formation_followers
            .push(Some(f));
    }
}

#[test]
fn a_ship_without_followers_or_formation_has_no_formation() {
    let mut world = world();
    let me = ship(&mut world, 1);
    assert!(!formation_available(&world, Some(me), None, &[]));
    assert!(!formation_available(&world, None, None, &[]));
    assert!(formation_members(&world, Some(me)).is_empty());
}

#[test]
fn followers_give_the_formation_even_a_cleared_slot() {
    let mut world = world();
    let me = ship(&mut world, 1);
    let wing = ship(&mut world, 2);
    let gone = ship(&mut world, 3);
    formation(&mut world, me, &[wing, gone]);
    assert!(formation_available(&world, Some(me), None, &[]));
    // The leader heads its own list, then its live followers.
    assert_eq!(formation_members(&world, Some(me)), vec![me, wing, gone]);
    // A follower gone from the world leaves the list.
    world.destroy(gone, 0);
    world.reap();
    assert!(world.get(gone).is_none());
    assert_eq!(formation_members(&world, Some(me)), vec![me, wing]);
    // A cleared slot still counts for the button (the vector's size).
    world
        .get_mut(me)
        .and_then(|o| o.as_ship_mut())
        .unwrap()
        .formation_followers = vec![None];
    assert!(formation_available(&world, Some(me), None, &[]));
    assert_eq!(formation_members(&world, Some(me)), vec![me]);
}

#[test]
fn behaviour_10_gives_the_formation_and_lists_the_leaders_wing() {
    let mut world = world();
    let lead = ship(&mut world, 1);
    let me = ship(&mut world, 2);
    let other = ship(&mut world, 3);
    formation(&mut world, lead, &[other, me]);
    // A follower without the formation behaviour has none of its own.
    assert!(!formation_available(&world, Some(me), None, &[]));
    assert!(world.ensure_behavior_manager(me));
    let _ = world.with_behavior_manager(me, |m, _| m.state.behavior = ids::FORMATION);
    assert!(formation_available(&world, Some(me), None, &[]));
    assert_eq!(formation_members(&world, Some(me)), vec![lead, other, me]);
}
