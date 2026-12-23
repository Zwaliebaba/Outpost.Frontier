//! The switches of another ship's equipment on a remote server
//! (`client_iclient_space.cpp`, slots 1 to 3; the objects' `IObjAffect`
//! slots 19 to 21 with source 0, `client_gameobj.cpp:3790-3930` and
//! `cli_projectile_fx.cpp:1211-1270`). In single player the server set the
//! shared world's object before it sent these, and the reference's client
//! refuses them. The client's equipment effects read the state these leave.

use game_sim::equip::flight::StrafeDir;
use game_sim::equip::{EquipKind, SubObjId, types};
use game_sim::object::{Command, ObjHandle, World};

/// The ship's thrusters: each one's id and whether it is on.
fn thrusters(world: &World, h: ObjHandle) -> Vec<(SubObjId, bool)> {
    let Some(eq) = world.get(h).and_then(|o| o.equipped.as_deref()) else {
        return Vec::new();
    };
    let slots = eq.equipment.traverse(types::THRUSTER, false).into_iter();
    slots
        .filter_map(|slot| eq.equipment.get(slot))
        .map(|t| (t.id, t.is_active()))
        .collect()
}

/// `slot_4c(&id, on, 0)`: an item that is there and not destroyed is
/// switched; an engine does not go off while its ship strafes or has a
/// thruster on.
pub(super) fn activate_equip(world: &mut World, h: ObjHandle, id: SubObjId, on: bool) {
    let object = world.get(h);
    let item = object
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| eq.equipment.by_id(id))
        .filter(|e| !e.is_destroyed());
    let Some(item) = item else {
        return;
    };
    if item.is_active() == on {
        return;
    }
    if !on && item.type_bits == types::ENGINE {
        let ship = object.and_then(|o| o.as_ship());
        let strafing = ship.is_some_and(|s| s.flight.strafe.current != StrafeDir::None);
        if strafing || thrusters(world, h).iter().any(|t| t.1) {
            return;
        }
    }
    let _ = world.command(h, Command::ActivateEquip(id, on));
}

/// `slot_50(engage, instant, 0)`: the first engine's cruise.
pub(super) fn engage_cruise(world: &mut World, h: ObjHandle, engage: bool, instant: bool) {
    let engine = world
        .get(h)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| eq.equipment.first(types::ENGINE));
    let cruising =
        engine.map(|e| matches!(&e.kind, EquipKind::Engine(engine) if engine.cruise_active));
    if cruising.is_some_and(|cruising| cruising != engage) {
        let _ = world.command(h, Command::EngageCruise { engage, instant });
    }
}

/// `slot_54(on, 0)`: every thruster, on a ship with an engine; also the
/// local player's own `slot_54(false)` when a thruster starves.
pub(crate) fn activate_thrusters(world: &mut World, h: ObjHandle, on: bool) {
    let engine = world
        .get(h)
        .and_then(|o| o.equipped.as_deref())
        .and_then(|eq| eq.equipment.first(types::ENGINE));
    if engine.is_none() {
        return;
    }
    for (id, active) in thrusters(world, h) {
        if active != on {
            let _ = world.command(h, Command::ActivateEquip(id, on));
        }
    }
}
