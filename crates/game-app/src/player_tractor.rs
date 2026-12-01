//! The player ship's tractor and the loot near it (P5.7's HUD commands):
//! `FClientShipGameobj::RequestTractor` (`client_gameobj.cpp`), the
//! client's tractor slots `FClientEquippedObj::slot_3c` and `slot_40` with
//! `CliShipActivateEquip` for the release, `HUD_Status::TractorInAllLoot`
//! with `ShipTractorInTargets` and `HUD_Status::IsLootInReach`
//! (`hud_status_core.cpp`). The tractor's arms reach in single player's
//! shared world (`CETractor::AddTarget`, [`World::tractor_add_target`]);
//! the answers are the packets the client sends the server
//! (`TractorObjects`, `ActivateEquip`).

use game_sim::equip::misc::TractorFailure;
use game_sim::equip::types;
use game_sim::object::{KindData, ObjHandle, World, class};
use game_sim::protocol::CommonMessage;
use game_sim::protocol::common::{ActivateEquip, TractorObjects};

use crate::objects::{ClientObjectKind, ClientObjects};
use crate::player_behavior::PlayerShip;

/// 1000 m squared: the loot the HUD's tractor and loot button reach.
const LOOT_REACH_SQ: f64 = 1_000_000.0;

/// The value of loot whose contents have no volume (`TractorInAllLoot`).
const VALUE_NO_VOLUME: f32 = 1.0e30;

/// The value of nanobots and shield batteries.
const VALUE_REPAIR: f32 = 1.0e20;

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// The ship's first tractor (`CEquipManager::FindFirst(0x100000)`): its id
/// and whether it is destroyed.
fn first_tractor(world: &World, ship: ObjHandle) -> Option<(u16, bool)> {
    let e = world
        .get(ship)?
        .as_equipped()?
        .equipment
        .first(types::TRACTOR)?;
    Some((e.id, e.is_destroyed()))
}

/// The object is loot (`(class & 0x803) == 0x803`).
fn is_loot(world: &World, h: ObjHandle) -> bool {
    world.get(h).is_some_and(|o| o.is(class::LOOT))
}

/// `FClientShipGameobj::RequestTractor(target)` of the player's ship:
/// nothing without a tractor. With a target and a tractor that is not
/// destroyed, a loot target is pulled in (`slot_40`) and any other target
/// left alone; otherwise the tractor is switched off (`slot_4c` with
/// false). Answers the packets for the server.
#[must_use]
pub fn request_tractor(
    world: &mut World,
    ship: ObjHandle,
    target: Option<ObjHandle>,
) -> Vec<CommonMessage> {
    let Some((tractor, destroyed)) = first_tractor(world, ship) else {
        return Vec::new();
    };
    match target {
        Some(target) if !destroyed => {
            if is_loot(world, target) {
                tractor_one(world, ship, tractor, target)
                    .map(CommonMessage::TractorObjects)
                    .into_iter()
                    .collect()
            } else {
                Vec::new()
            }
        }
        _ => switch_off(world, ship, tractor)
            .map(CommonMessage::ActivateEquip)
            .into_iter()
            .collect(),
    }
}

/// `FClientEquippedObj::slot_40(&tractor, target, connection)`, the
/// player's own request: `CETractor::AddTarget`; any refusal sends
/// nothing, otherwise the server hears of the tractor and the target.
fn tractor_one(
    world: &mut World,
    ship: ObjHandle,
    tractor: u16,
    target: ObjHandle,
) -> Option<TractorObjects> {
    if world.tractor_add_target(ship, tractor, target) != TractorFailure::Ok {
        return None;
    }
    Some(TractorObjects {
        object_id: world.get(ship)?.simple.id,
        tractor_equip_id: tractor,
        target_ids: vec![world.get(target)?.simple.id],
    })
}

/// `CliShipActivateEquip(&tractor, false, connection)`: a live tractor
/// that is active is switched off, and the server hears of it.
fn switch_off(world: &mut World, ship: ObjHandle, tractor: u16) -> Option<ActivateEquip> {
    let object_id = world.get(ship)?.simple.id;
    let e = world.get(ship)?.as_equipped()?.equipment.by_id(tractor)?;
    if e.is_destroyed() || !e.is_active() {
        return None;
    }
    let _ = world.command(
        ship,
        game_sim::object::Command::ActivateEquip(tractor, false),
    );
    Some(ActivateEquip {
        object_id,
        equip_id: tractor,
        active: 0,
    })
}

/// The loot of the client's objects (bucket 7, in link order) within
/// 1000 m of the ship, the offsets rounded to `float` and the square summed
/// y, z, then x (`TractorInAllLoot`).
fn loot_near(world: &World, ship: ObjHandle, objects: &ClientObjects) -> Vec<ObjHandle> {
    let Some(me) = world.get(ship).map(|o| o.engine.position) else {
        return Vec::new();
    };
    objects
        .bucket(ClientObjectKind::Loot)
        .filter_map(|(_, o)| o.handle)
        .filter(|&h| {
            world.get(h).is_some_and(|o| {
                let p = o.engine.position;
                let z = e(r(e(p.z) - e(me.z)));
                let y = e(r(e(p.y) - e(me.y)));
                let x = e(r(e(p.x) - e(me.x)));
                let mut d = y * y + z * z;
                d += x * x;
                d < LOOT_REACH_SQ
            })
        })
        .collect()
}

/// `TractorInAllLoot`'s value of one loot: 1e30 for contents of no volume,
/// 1e20 for nanobots and shield batteries, else the good's price, else 0.
fn loot_value(world: &World, h: ObjHandle) -> f32 {
    let Some(KindData::Loot(l)) = world.get(h).map(|o| &o.data) else {
        return 0.0;
    };
    let data = world.data();
    let Some(contents) = data.archetypes.equipment.get(&l.contents_arch) else {
        return 0.0;
    };
    let nanobot = neuron_core::id::create_id(crate::hud::status::NANOBOT_ARCH);
    let battery = neuron_core::id::create_id(crate::hud::status::SHIELD_BATTERY_ARCH);
    #[allow(clippy::float_cmp)]
    if contents.volume == 0.0 {
        VALUE_NO_VOLUME
    } else if l.contents_arch == nanobot || l.contents_arch == battery {
        VALUE_REPAIR
    } else {
        let good = data.goods.arch_to_good(l.contents_arch);
        data.goods.find_by_id(good).map_or(0.0, |g| g.price)
    }
}

/// `HUD_Status::TractorInAllLoot` of the player's ship: the loot within
/// 1000 m ordered by value, highest first (a bubble sort that swaps a
/// pair only when the first is strictly below the second), handed to the
/// ship's first tractor (`ShipTractorInTargets`, `slot_3c`): each is
/// added (`CETractor::AddTarget`); when one was taken the server hears of
/// the tractor and of every target, taken or not. Nothing without a
/// tractor.
#[must_use]
pub fn tractor_in_all_loot(
    world: &mut World,
    ship: ObjHandle,
    objects: &ClientObjects,
) -> Option<TractorObjects> {
    let mut loot = loot_near(world, ship, objects);
    let mut values: Vec<f32> = loot.iter().map(|&h| loot_value(world, h)).collect();
    let last = loot.len().saturating_sub(1);
    loop {
        let mut sorted = true;
        for i in 0..last {
            if values[i] < values[i + 1] {
                values.swap(i, i + 1);
                loot.swap(i, i + 1);
                sorted = false;
            }
        }
        if sorted {
            break;
        }
    }
    let (tractor, _) = first_tractor(world, ship)?;
    let mut accepted = 0_usize;
    for &t in &loot {
        if world.tractor_add_target(ship, tractor, t) == TractorFailure::Ok {
            accepted += 1;
        }
    }
    if accepted == 0 {
        return None;
    }
    Some(TractorObjects {
        object_id: world.get(ship)?.simple.id,
        tractor_equip_id: tractor,
        target_ids: loot
            .iter()
            .map(|&h| world.get(h).map_or(0, |o| o.simple.id))
            .collect(),
    })
}

/// `HUD_Status::IsLootInReach`: the player's ship, out of cruise, with a
/// behaviour manager whose byte +0x168 is set and out of a trade lane, has
/// loot of the client's objects (bucket 7) within 1000 m (the differences
/// in `double`, the square summed x, z, then y) whose contents its hold
/// has room for (`get_space_for_cargo_type`).
#[must_use]
pub fn loot_in_reach(world: &mut World, ship: ObjHandle, objects: &ClientObjects) -> bool {
    let cruise = PlayerShip {
        world: &mut *world,
        ship: Some(ship),
    }
    .engine_cruise_active();
    if cruise || !world.get(ship).is_some_and(|o| o.is(class::SHIP)) {
        return false;
    }
    if !world
        .behavior_manager(ship)
        .is_some_and(|m| m.state.field_168)
    {
        return false;
    }
    if world.is_using_tradelane(ship) {
        return false;
    }
    let Some(me) = world.get(ship).map(|o| o.engine.position) else {
        return false;
    };
    objects
        .bucket(ClientObjectKind::Loot)
        .filter_map(|(_, o)| o.handle)
        .any(|h| {
            let Some(o) = world.get(h) else {
                return false;
            };
            let p = o.engine.position;
            let dx = e(p.x) - e(me.x);
            let dy = e(p.y) - e(me.y);
            let dz = e(p.z) - e(me.z);
            let near = dx * dx + dz * dz + dy * dy < LOOT_REACH_SQ;
            if !near {
                return false;
            }
            let KindData::Loot(l) = &o.data else {
                return false;
            };
            world
                .space_for_cargo_type(ship, l.contents_arch)
                .is_some_and(|n| n > 0)
        })
}
