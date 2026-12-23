//! The player ship's target commands (P5.4b's area, ported for the HUD,
//! P5.7): `CShip::next_enemy` and `previous_enemy` (`common_cship.cpp`),
//! `FClientShipGameobj::PickNextTarget` and `SetTargetWithGuns`
//! (`client_gameobj.cpp`), with `CliShipSetTarget` and
//! `CliEquippedObjSetGunTarget` (`cli_projectile_fx.cpp`), which set the
//! target in single player's shared world and answer the
//! `FLPACKET_COMMON_SETTARGET` packets the client sends the server.

use game_sim::ai::world::AiWorld;
use game_sim::equip::{EquipKind, types};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::common::SetTarget;
use neuron_core::math::Vector;

use crate::objects::ClientObjects;

/// `SUBOBJ_ID_NONE`.
pub const SUBOBJ_ID_NONE: u16 = game_sim::equip::SUBOBJ_ID_NONE;

/// The attitude at or below which a contact is an enemy.
const HOSTILE: f32 = -0.6;

/// 1e9, the searches' first best distance.
const FAR: f32 = 1.0e9;

/// `IsHostileEqObj(object, ship's vibe)` and `CShip::is_enemy`: the
/// object is an equipped object whose attitude toward the ship is at or
/// below -0.6 (a failed reputation lookup is not hostile).
#[must_use]
pub fn is_hostile(world: &World, ship: ObjHandle, other: ObjHandle) -> bool {
    world.get(other).is_some_and(|o| o.equipped.is_some())
        && world.attitude(other, ship).is_some_and(|a| a <= HOSTILE)
}

/// The objects of the ship's first scanner's last scan, `None` without a
/// scanner.
fn scans(world: &World, ship: ObjHandle) -> Option<Vec<ObjHandle>> {
    let equipment = &world.get(ship)?.as_equipped()?.equipment;
    match &equipment.first(types::SCANNER)?.kind {
        EquipKind::Scanner(s) => Some(s.scans.clone()),
        _ => None,
    }
}

fn position(world: &World, h: ObjHandle) -> Option<Vector> {
    world.get(h).map(|o| o.engine.position)
}

/// `is_dying`.
fn dying(world: &World, h: ObjHandle) -> bool {
    world.inspect(h).is_none_or(|i| i.is_dying)
}

/// The differences rounded to `float` before the squares.
fn rounded_distance(to: Vector, from: Vector) -> f64 {
    let x = f64::from((f64::from(to.x) - f64::from(from.x)) as f32);
    let y = f64::from((f64::from(to.y) - f64::from(from.y)) as f32);
    let z = f64::from((f64::from(to.z) - f64::from(from.z)) as f32);
    (y * y + z * z + x * x).sqrt()
}

/// The differences kept unrounded: `sqrt((dx² + dz²) + dy²)`.
fn unrounded_distance(to: Vector, from: Vector) -> f64 {
    let dx = f64::from(to.x) - f64::from(from.x);
    let dy = f64::from(to.y) - f64::from(from.y);
    let dz = f64::from(to.z) - f64::from(from.z);
    (dx * dx + dz * dz + dy * dy).sqrt()
}

/// The ship's live hostile scanned objects with their positions, in scan
/// order, and the ship's position; `None` without a scanner.
fn hostile_scans(world: &World, ship: ObjHandle) -> Option<(Vec<(ObjHandle, Vector)>, Vector)> {
    let me = position(world, ship)?;
    let list = scans(world, ship)?
        .into_iter()
        .filter(|&c| is_hostile(world, ship, c) && !dying(world, c))
        .filter_map(|c| position(world, c).map(|p| (c, p)))
        .collect();
    Some((list, me))
}

/// The ship's current target when it is hostile, with its rounded
/// distance.
fn current_hostile_distance(world: &World, ship: ObjHandle, me: Vector) -> Option<f32> {
    let target = world.inspect(ship)?.ship?.target?;
    if !is_hostile(world, ship, target) {
        return None;
    }
    position(world, target).map(|p| rounded_distance(p, me) as f32)
}

/// `CShip::next_enemy`: the nearest hostile, live scanned object farther
/// than the current (hostile) target; else the nearest at all.
#[must_use]
pub fn next_enemy(world: &World, ship: ObjHandle) -> Option<ObjHandle> {
    // Without a scanner the reference faults in its second pass.
    let (list, me) = hostile_scans(world, ship)?;
    let current = current_hostile_distance(world, ship, me).unwrap_or(-1.0);
    let mut best = None;
    let mut min_above = FAR;
    for &(c, p) in &list {
        let d = rounded_distance(p, me);
        if d < f64::from(min_above) && d > f64::from(current) {
            min_above = d as f32;
            best = Some(c);
        }
    }
    if best.is_some() {
        return best;
    }
    let mut nearest = FAR;
    for &(c, p) in &list {
        let d = unrounded_distance(p, me);
        if d < f64::from(nearest) {
            nearest = d as f32;
            best = Some(c);
        }
    }
    best
}

/// `CShip::previous_enemy`: `next_enemy` mirrored.
#[must_use]
pub fn previous_enemy(world: &World, ship: ObjHandle) -> Option<ObjHandle> {
    let (list, me) = hostile_scans(world, ship)?;
    let current = current_hostile_distance(world, ship, me).unwrap_or(FAR);
    let mut best = None;
    let mut max_below = -1.0_f32;
    for &(c, p) in &list {
        let d = rounded_distance(p, me);
        if d > f64::from(max_below) && d < f64::from(current) {
            max_below = d as f32;
            best = Some(c);
        }
    }
    if best.is_some() {
        return best;
    }
    let mut farthest = -1.0_f32;
    for &(c, p) in &list {
        let d = unrounded_distance(p, me);
        if d > f64::from(farthest) {
            farthest = d as f32;
            best = Some(c);
        }
    }
    best
}

/// `FClientShipGameobj::PickNextTarget` (`USER_CLOSEST_ENEMY`): the
/// nearest live enemy of the scanner's list; a simple object counts only
/// with type bits in 0x7f0000 or watch-listed (`bWatchListed`, a
/// mission's mark), and the nearest watch-listed one goes before any
/// other.
#[must_use]
pub fn pick_next_target(
    world: &World,
    ship: ObjHandle,
    objects: Option<&ClientObjects>,
) -> Option<ObjHandle> {
    nearest_enemy(world, ship, scans(world, ship)?, objects)
}

/// `PickNextTarget`'s search through the scanner's list `scans`.
fn nearest_enemy(
    world: &World,
    ship: ObjHandle,
    scans: Vec<ObjHandle>,
    objects: Option<&ClientObjects>,
) -> Option<ObjHandle> {
    let me = position(world, ship)?;
    let mut nearest = None;
    let mut nearest_dist = FAR;
    let mut nearest_listed = None;
    let mut nearest_listed_dist = FAR;
    for other in scans {
        if !is_hostile(world, ship, other) || dying(world, other) {
            continue;
        }
        let Some(o) = world.get(other) else {
            continue;
        };
        let listed = objects.is_some_and(|c| c.watch_listed.contains(&o.simple.id));
        if o.simple.type_bits & 0x7f_0000 == 0 && !listed {
            continue;
        }
        let d = unrounded_distance(o.engine.position, me);
        if d < f64::from(nearest_dist) {
            nearest_dist = d as f32;
            nearest = Some(other);
        }
        if listed && d < f64::from(nearest_listed_dist) {
            nearest_listed_dist = d as f32;
            nearest_listed = Some(other);
        }
    }
    nearest_listed.or(nearest)
}

/// `CliShipSetTarget(target, sub)` from the player (the ship's own
/// target; `ClearTargetOf` with none): the target and sub-target set (a
/// new target drops the sub-target) in the shared world, and the packet
/// for the server when anything changed.
#[must_use]
pub fn set_target(
    world: &mut World,
    ship: ObjHandle,
    target: Option<ObjHandle>,
    sub: u16,
) -> Option<SetTarget> {
    let (current, current_sub) = world
        .inspect(ship)
        .and_then(|i| i.ship)
        .map(|s| (s.target, s.sub_target))?;
    let effective = if current == target {
        sub
    } else {
        SUBOBJ_ID_NONE
    };
    if current == target && current_sub == effective {
        return None;
    }
    let _ = world.command(
        ship,
        game_sim::object::Command::SetTarget(target, effective),
    );
    let id_of = |h: Option<ObjHandle>| h.and_then(|h| world.get(h)).map_or(0, |o| o.simple.id);
    Some(SetTarget {
        object_id: id_of(Some(ship)),
        target_id: id_of(target),
        sub_obj_id: SUBOBJ_ID_NONE,
        target_sub_obj_id: effective,
    })
}

/// `SetTargetWithGuns(target, sub)` from the player (`CliShipSetTarget`
/// with the player's connection, then `CliEquippedObjSetGunTarget` for
/// every gun): the ship's target and sub-target set (a new target drops
/// the sub-target) and each gun locked, in the shared world; the packets
/// the client sends the server, in order (the ship's, then each gun that
/// changed). `post_fire_weapons` is set when a target is given (the
/// reference posts `USER_FIRE_WEAPONS`, 0xcc, to the HUD).
#[must_use]
pub fn set_target_with_guns(
    world: &mut World,
    ship: ObjHandle,
    target: Option<ObjHandle>,
    sub: u16,
) -> TargetChange {
    let mut out = TargetChange {
        post_fire_weapons: target.is_some(),
        packets: Vec::new(),
    };
    let id_of = |world: &World, h: Option<ObjHandle>| {
        h.and_then(|h| world.get(h)).map_or(0, |o| o.simple.id)
    };
    let ship_id = id_of(world, Some(ship));
    let target_id = id_of(world, target);
    if let Some(packet) = set_target(world, ship, target, sub) {
        out.packets.push(packet);
    }
    let guns: Vec<u16> = world
        .get(ship)
        .and_then(|o| o.as_equipped())
        .map(|eq| {
            eq.equipment
                .traverse(types::GUN, false)
                .into_iter()
                .filter_map(|s| eq.equipment.get(s))
                .map(|g| g.id)
                .collect()
        })
        .unwrap_or_default();
    for gun in guns {
        // A target that is not a simple object locks no target.
        if world.gun_set_target(ship, gun, target, sub) {
            out.packets.push(SetTarget {
                object_id: ship_id,
                target_id,
                sub_obj_id: gun,
                target_sub_obj_id: sub,
            });
        }
    }
    out
}

/// What [`set_target_with_guns`] asks of its caller.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TargetChange {
    /// Post `USER_FIRE_WEAPONS` (0xcc) to the HUD.
    pub post_fire_weapons: bool,
    /// The `FLPACKET_COMMON_SETTARGET` packets, in order.
    pub packets: Vec<SetTarget>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player_behavior::formation_tests;

    /// The nearest enemy's search with a mission's marks: a simple object
    /// that is no ship counts only when marked, and a marked enemy goes
    /// before a nearer one without a mark.
    #[test]
    fn a_marked_enemy_goes_before_a_nearer_one() {
        let mut world = formation_tests::world();
        let me = formation_tests::ship(&mut world, 1);
        let mut enemy = |id: u32, z: f32, type_bits: u32| {
            let h = formation_tests::ship(&mut world, id);
            let o = world.get_mut(h).unwrap();
            o.engine.position = Vector::new(0.0, 0.0, z);
            o.simple.type_bits = type_bits;
            o.as_equipped_mut().unwrap().vibe = id.cast_signed();
            h
        };
        let platform = enemy(2, 100.0, 0x400);
        let near = enemy(3, 200.0, 0x1_0000);
        let far = enemy(4, 300.0, 0x1_0000);
        let farther = enemy(5, 400.0, 0x1_0000);
        world.get_mut(me).unwrap().as_equipped_mut().unwrap().vibe = 1;
        for id in 1..=5 {
            world.vibes().0.ensure_exists(id);
        }
        for id in 2..=5 {
            let (vibes, reputation) = world.vibes();
            let _ = vibes.adjust_attitude(id, 1, -1.0, reputation);
        }
        let scans = vec![farther, platform, far, near];
        let pick = |objects: Option<&ClientObjects>| {
            assert!(scans.iter().all(|&h| is_hostile(&world, me, h)));
            nearest_enemy(&world, me, scans.clone(), objects)
        };
        let mut objects = ClientObjects::default();
        assert_eq!(pick(None), Some(near));
        assert_eq!(pick(Some(&objects)), Some(near));
        // The platform is the nearest, but no ship: only its mark counts it.
        objects.set_watch_listed(2, 1);
        assert_eq!(pick(Some(&objects)), Some(platform));
        objects.set_watch_listed(2, 0);
        objects.set_watch_listed(5, 1);
        assert_eq!(pick(Some(&objects)), Some(farther));
        objects.set_watch_listed(4, 1);
        assert_eq!(pick(Some(&objects)), Some(far));
    }
}
