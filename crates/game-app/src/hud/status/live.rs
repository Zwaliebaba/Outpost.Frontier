//! What the status panel reads of the running client (`HUD_Status`'s
//! calls into the player's ship, `GetPlayerObjRW`, and the client's
//! player state): the [`StatusShip`] from the player ship in the
//! single-player world, and the repair and battery counts from the
//! player's equipment list (`G_PlayerEquipDescList`,
//! `FindPlayerNonMissionEquipbaseline`).

use game_sim::equip::{EquipKind, types};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::records::EquipRecord;

use super::{StatusBehavior, StatusLauncher, StatusLegalHps, StatusShip};
use crate::player_behavior::PlayerShip;

/// The player's ship as `RebuildWeaponList` and `Update` read it, `None`
/// without an equipped object at `ship`.
///
/// - The launchers: the traverser of mask 0xe0 (guns, mine and
///   counter-measure droppers) over the equipment manager, destroyed items
///   left out; each with its id, its mount's hardpoint (`GetEquipDesc`),
///   its archetype's `ids_name`, `GetAmmoCount` (the projectile's stack in
///   the cargo, -1 when it needs no ammo) and `IsActive`.
/// - The ship archetype's `hp_type` lines.
/// - The behaviour manager's docking probe flag, docking port status and
///   current behaviour; the target's caption waits for the target panel's
///   reads (D1125).
/// - `is_using_tradelane`, `any_thrusters_on`, the engine's cruise and
///   whether a thruster is mounted (`FindFirst(0x400)`).
#[must_use]
pub fn ship_from_world(world: &mut World, ship: ObjHandle) -> Option<StatusShip> {
    let object = world.get(ship)?;
    let archetype = object.archetype;
    let equipment = &object.as_equipped()?.equipment;
    let mut launchers = Vec::new();
    for slot in equipment.traverse(types::GUN | types::MINE_DROPPER | types::CM_DROPPER, false) {
        let Some(equip) = equipment.get(slot) else {
            continue;
        };
        let launcher = match &equip.kind {
            EquipKind::Gun(g) => &g.launcher,
            EquipKind::MineDropper(l) | EquipKind::CmDropper(l) => l,
            // `CELauncher::cast` rejects it: the walk stops.
            _ => break,
        };
        let ammo_count = match launcher.projectile {
            Some(p) if p.requires_ammo => equipment
                .traverse(types::CARGO, false)
                .into_iter()
                .filter_map(|s| equipment.get(s))
                .find(|c| c.arch_id == p.nickname)
                .map_or(0, |c| match &c.kind {
                    EquipKind::Cargo(cargo) => i32::try_from(cargo.count).unwrap_or(i32::MAX),
                    _ => 0,
                }),
            _ => -1,
        };
        launchers.push(StatusLauncher {
            sub_id: equip.id,
            hardpoint: equip
                .mount
                .as_ref()
                .map(|m| m.hardpoint.clone())
                .unwrap_or_default(),
            ids_name: equip.arch.ids_name,
            ammo_count,
            active: equip.is_active(),
        });
    }
    let thrusters_on = equipment
        .traverse(types::THRUSTER, false)
        .into_iter()
        .filter_map(|s| equipment.get(s))
        .any(game_sim::equip::Equip::is_active);
    let has_thruster = equipment.find_first(types::THRUSTER).is_some();
    let data = world.data();
    let legal_hps = data.archetypes.ships.get(&archetype).map(|s| {
        s.legal_hps
            .iter()
            .map(|l| StatusLegalHps {
                hp_type: l.hp_type.cast_signed(),
                hardpoints: l
                    .hardpoints
                    .iter()
                    .map(|&h| data.strings.get(h).to_vec())
                    .collect(),
            })
            .collect()
    });
    let behavior = world.behavior_manager(ship).map(|m| StatusBehavior {
        opaque_168: u8::from(m.state.field_168),
        docking_port_status: m.state.docking_port_status,
        current_behavior: m.state.behavior,
        target_caption: None,
    });
    let tradelane = world.is_using_tradelane(ship);
    let cruise_active = PlayerShip {
        world,
        ship: Some(ship),
    }
    .engine_cruise_active();
    Some(StatusShip {
        launchers,
        legal_hps,
        behavior,
        tradelane,
        thrusters_on,
        cruise_active,
        has_thruster,
    })
}

/// `Update`'s docking-hold caption: the ship's target, when it has type
/// bit 7, through `HudBuildObjectCaption(target, mode 1, no short name)`
/// over the player's system; `None` without a target, without the bit or
/// when the caption is not built.
pub fn docking_target_caption(
    world: &mut World,
    ship: ObjHandle,
    names: &mut crate::hud::target_view::SolarNames,
    known: crate::hud::known::Known<'_>,
    ui: &neuron_client::ui::tree::Ui,
) -> Option<Vec<u16>> {
    let target = world.inspect(ship)?.ship?.target?;
    let o = world.get(target)?;
    if !o.is(game_sim::object::class::SIMPLE) || o.simple.type_bits & 0x80 == 0 {
        return None;
    }
    let me = world.get(ship)?.engine.position;
    let system = world.get(ship)?.simple.system.unwrap_or(0);
    let object = crate::hud::target_view::caption_object(world, target, me, system, names, known)?;
    let place = crate::hud::target_view::caption_system(world, system);
    crate::hud::caption::build(
        &object,
        1,
        false,
        place,
        &mut crate::hud::caption::UiText(ui),
    )
}

/// `FindPlayerNonMissionEquipbaseline(arch)->Count`: the first entry of
/// the player's equipment list with the archetype that is not a mission
/// item, `None` without one. The list the server sends
/// (`SendServerSetEquipment`) carries no mission flag, so every entry
/// counts.
#[must_use]
pub fn non_mission_count(equipment: &[EquipRecord], arch: u32) -> Option<i32> {
    equipment
        .iter()
        .find(|e| e.arch_id == arch)
        .map(|e| e.count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_entry_of_the_archetype_counts() {
        let record = |arch_id, count| EquipRecord {
            arch_id,
            count,
            ..EquipRecord::default()
        };
        let list = [record(1, 5), record(2, 7), record(2, 9)];
        assert_eq!(non_mission_count(&list, 2), Some(7));
        assert_eq!(non_mission_count(&list, 3), None);
    }
}
