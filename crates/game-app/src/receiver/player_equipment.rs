//! The player's own equipment list (`G_PlayerEquipDescList`) and the
//! routines that change it (`character_select_equip.cpp`): the server's
//! whole list (`SyncPlayerEquipDescListbaseline`), an item added
//! (`AddPlayerEquipbaseline`), changed or moved (`ModifyPlayerEquipbaseline`)
//! and removed (`RemovePlayerEquipbaseline`). Each bumps
//! `G_EquipListGeneration` ([`PlayerState::equip_generation`]).
//!
//! The list holds the server's records (`EquipRecord`), whose hardpoint is
//! its name: where the C++ compares the string cache's handles, which the
//! cache interns without letter case, the port compares the names without
//! letter case, the cargo bay (an empty name) with `BAY` (D1725). A
//! character's record names the bay, the equipment messages leave it out;
//! the list keeps it as the empty name (PT148).
//!
//! The slots that call these are `SendServerSetAddItem` (26),
//! `SendServerSetRemoveItem` (27) and `SendServerObjectCargoUpdate` (86).

use game_sim::protocol::records::EquipRecord;

use super::PlayerState;

/// A call on the Gf ship (`GfObjectShip()`, the player's ship on a base's
/// pad) made while the ship stands ([`PlayerState::gf_ship`]).
#[derive(Clone, Debug, PartialEq)]
pub enum GfShipCall {
    /// `RebuildModel`, after `SetEquipment(equipment)` and
    /// `SetShipArchetype(ship)` where they are given.
    Rebuild {
        ship: Option<u32>,
        equipment: Option<Vec<EquipRecord>>,
    },
    /// `MountEquipment(bCombined, ArchId, _, Hardpoint, _, _)`.
    Mount {
        combined: bool,
        arch_id: u32,
        hardpoint: Vec<u8>,
    },
    /// `UnmountEquipment(RemoveResult, _, _, Hardpoint, _)`: `erased` for
    /// a result of 0.
    Unmount { erased: bool, hardpoint: Vec<u8> },
}

/// The cargo bay's hardpoint (`StringCache::cargo_bay`).
const CARGO_BAY: &[u8] = b"BAY";

/// The record's hardpoint name without its terminator; the cargo bay for
/// an empty one.
#[must_use]
pub fn hardpoint_name(hardpoint: &[u8]) -> &[u8] {
    let name = hardpoint.strip_suffix(&[0]).unwrap_or(hardpoint);
    if name.is_empty() { CARGO_BAY } else { name }
}

/// The two hardpoints are the cache's one string (`CacheString` handles
/// compared; `stricmp` in `add_equipment_item`).
#[must_use]
pub fn same_hardpoint(a: &[u8], b: &[u8]) -> bool {
    hardpoint_name(a).eq_ignore_ascii_case(hardpoint_name(b))
}

/// `EquipDesc::bMission`: the item belongs to a mission (`Field_0x0f` of a
/// character's record and of an item the server adds; the server's whole
/// list, `SETEQUIPMENT`, carries none).
#[must_use]
pub fn is_mission(item: &EquipRecord) -> bool {
    item.field_0f != 0
}

/// The list as `ReqPlayerEquipmentbaseline` sends it: the wire's records
/// leave the mission flag at 0 (`RpcEquipHandleFromList`,
/// `rpc_containers.cpp:93`), which only a character's record carries. The
/// client's own list keeps it until the server's answer.
#[must_use]
pub fn request_records(items: &[EquipRecord]) -> Vec<EquipRecord> {
    items
        .iter()
        .map(|item| EquipRecord {
            field_0f: 0,
            ..item.clone()
        })
        .collect()
}

/// The records in the order of `order`'s ids, as the window's list has them
/// (`Ship.Loadout`); one it does not have stays behind them.
pub fn in_order(records: &mut [EquipRecord], order: &[u16]) {
    records.sort_by_key(|r| {
        order
            .iter()
            .position(|&id| id == r.id)
            .unwrap_or(order.len())
    });
}

/// `FindPlayerNonMissionEquipbaseline(arch)`: the list's first item of the
/// archetype that no mission gave.
#[must_use]
pub fn first_non_mission(items: &[EquipRecord], arch: u32) -> Option<&EquipRecord> {
    items
        .iter()
        .find(|item| item.arch_id == arch && !is_mission(item))
}

/// The record as the list keeps it: the cargo bay's hardpoint without its
/// name (`is_internal` is then an empty one).
fn kept(mut record: EquipRecord) -> EquipRecord {
    if same_hardpoint(&record.hardpoint, b"") {
        record.hardpoint.clear();
    }
    record
}

/// `EquipDescList::add_equipment_item(desc, combinable)`
/// (`common_equipdesc.cpp:464-517`): folded into the first item of the
/// archetype when `combinable` (1), else appended (0). A first item with
/// another mission flag or hardpoint makes the C++ scan again for ever;
/// the port appends the item (D1725). The records carry no owner.
fn add_item(items: &mut Vec<EquipRecord>, desc: &EquipRecord, combinable: bool) -> i32 {
    if combinable
        && let Some(found) = items.iter_mut().find(|i| i.arch_id == desc.arch_id)
        && is_mission(found) == is_mission(desc)
        && same_hardpoint(&found.hardpoint, &desc.hardpoint)
    {
        // "not below 1", NaN included; the sum kept exact in a double.
        if found.health >= 1.0 || found.health.is_nan() {
            found.count = found.count.wrapping_add(desc.count);
            found.health = desc.health;
        } else if desc.health >= 1.0 || desc.health.is_nan() {
            found.count = found.count.wrapping_add(desc.count);
        } else {
            let sum = f64::from(desc.health) + f64::from(found.health);
            let total = desc.count.wrapping_add(found.count);
            if sum >= 1.0 || sum.is_nan() {
                found.count = total;
                found.health = (sum - 1.0) as f32;
            } else {
                found.health = sum as f32;
                found.count = total.wrapping_sub(1);
            }
        }
        return 1;
    }
    items.push(kept(desc.clone()));
    0
}

/// `EquipDescList::remove_equipment_item(id, count)`
/// (`common_equipdesc.cpp:542-570`): -1 for no item with the id; a count of
/// -1 takes the whole item, any other is subtracted and the rest counts as
/// undamaged; the item goes when its count reaches 0 (0), else stays (1).
fn remove_item(items: &mut Vec<EquipRecord>, id: u16, count: i32) -> i32 {
    let Some(at) = items.iter().position(|i| i.id == id) else {
        return -1;
    };
    let item = &mut items[at];
    if count == -1 {
        item.count = 0;
    } else {
        item.count = item.count.wrapping_sub(count);
        item.health = 1.0;
    }
    if item.count == 0 {
        items.remove(at);
        0
    } else {
        1
    }
}

impl PlayerState {
    /// The call kept for the Gf ship while it stands
    /// (`GfObjectShip() != nullptr`).
    pub fn tell_gf_ship(&mut self, call: GfShipCall) {
        if let Some(calls) = &mut self.gf_ship {
            calls.push(call);
        }
    }

    /// `SyncPlayerEquipDescListbaseline`: the list replaced.
    pub fn sync_equipment(&mut self, items: Vec<EquipRecord>) {
        self.equipment = items.into_iter().map(kept).collect();
        self.equip_generation = self.equip_generation.wrapping_add(1);
    }

    /// `AddPlayerEquipbaseline(_, desc)`: the item added, folded into the
    /// first of its archetype when `combinable(arch)`
    /// (`arch_is_combinable`). Returns `add_equipment_item`'s answer (1
    /// folded, 0 appended), which the Gf ship's `MountEquipment` takes too.
    pub fn add_equipment(&mut self, desc: &EquipRecord, combinable: &dyn Fn(u32) -> bool) -> i32 {
        self.equip_generation = self.equip_generation.wrapping_add(1);
        let added = add_item(&mut self.equipment, desc, combinable(desc.arch_id));
        self.tell_gf_ship(GfShipCall::Mount {
            combined: added != 0,
            arch_id: desc.arch_id,
            hardpoint: desc.hardpoint.clone(),
        });
        added
    }

    /// `ModifyPlayerEquipbaseline(id, hardpoint, count, health, equipped)`:
    /// false for no item with the id. On the same hardpoint the item takes
    /// the new values where it is; on another it is removed whole and a
    /// copy with the new values added back (folded when its archetype is
    /// combinable), at the list's end; the Gf ship then unmounts and mounts
    /// it, both on the new hardpoint, which the copy handed to the unmount
    /// already carries.
    pub fn modify_equipment(
        &mut self,
        id: u16,
        hardpoint: &[u8],
        count: i32,
        health: f32,
        equipped: u8,
        combinable: &dyn Fn(u32) -> bool,
    ) -> bool {
        let Some(at) = self.equipment.iter().position(|i| i.id == id) else {
            return false;
        };
        self.equip_generation = self.equip_generation.wrapping_add(1);
        let item = &mut self.equipment[at];
        if same_hardpoint(&item.hardpoint, hardpoint) {
            item.count = count;
            item.health = health;
            item.equipped = equipped;
            return true;
        }
        let mut moved = item.clone();
        let removed = remove_item(&mut self.equipment, id, -1);
        moved.hardpoint = hardpoint.to_vec();
        moved.count = count;
        moved.health = health;
        moved.equipped = equipped;
        let added = add_item(&mut self.equipment, &moved, combinable(moved.arch_id));
        self.tell_gf_ship(GfShipCall::Unmount {
            erased: removed == 0,
            hardpoint: moved.hardpoint.clone(),
        });
        self.tell_gf_ship(GfShipCall::Mount {
            combined: added != 0,
            arch_id: moved.arch_id,
            hardpoint: moved.hardpoint,
        });
        true
    }

    /// `RemovePlayerEquipbaseline(_, id, count)`: false for no item with
    /// the id; else `count` of it taken (-1 the whole item).
    pub fn remove_equipment(&mut self, id: u16, count: i32) -> bool {
        let Some(item) = self.equipment.iter().find(|i| i.id == id) else {
            return false;
        };
        let hardpoint = item.hardpoint.clone();
        self.equip_generation = self.equip_generation.wrapping_add(1);
        let removed = remove_item(&mut self.equipment, id, count);
        self.tell_gf_ship(GfShipCall::Unmount {
            erased: removed == 0,
            hardpoint,
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: u16, arch_id: u32, hardpoint: &[u8], count: i32, health: f32) -> EquipRecord {
        EquipRecord {
            count,
            health,
            arch_id,
            id,
            hardpoint: hardpoint.to_vec(),
            ..EquipRecord::default()
        }
    }

    fn all(_: u32) -> bool {
        true
    }

    fn none(_: u32) -> bool {
        false
    }

    /// PT305: the list goes to the server in the order the window shows it,
    /// with what the window does not have behind it.
    #[test]
    fn the_list_takes_the_windows_order() {
        let mut list = [1, 2, 3, 4].map(|id| record(id, 7, b"", 1, 1.0));
        in_order(&mut list, &[3, 1, 4]);
        assert_eq!(list.map(|r| r.id), [3, 1, 4, 2]);
    }

    /// PT148: a character's record has its cargo on `BAY`, an equipment
    /// message on no hardpoint; the list holds both the same way.
    #[test]
    fn the_cargo_bay_is_kept_without_its_name() {
        let mut p = PlayerState::default();
        p.sync_equipment(vec![
            record(1, 7, b"BAY\0", 5, 1.0),
            record(2, 8, b"HpWeapon01\0", 1, 1.0),
        ]);
        let held = |p: &PlayerState| -> Vec<Vec<u8>> {
            p.equipment.iter().map(|i| i.hardpoint.clone()).collect()
        };
        assert_eq!(held(&p), [b"".to_vec(), b"HpWeapon01\0".to_vec()]);
        p.add_equipment(&record(3, 9, b"BAY\0", 1, 1.0), &none);
        assert!(p.modify_equipment(2, b"BAY\0", 1, 1.0, 0, &none));
        assert_eq!(held(&p), [b"".to_vec(), b"".to_vec(), b"".to_vec()]);
    }

    #[test]
    fn a_combinable_item_folds_into_its_archetype() {
        let mut p = PlayerState::default();
        p.sync_equipment(vec![record(1, 7, b"", 3, 1.0)]);
        assert_eq!(p.equip_generation, 1);
        // The bay by name and by an empty hardpoint is the one string.
        assert_eq!(p.add_equipment(&record(2, 7, b"bay\0", 2, 1.0), &all), 1);
        assert_eq!(p.equipment.len(), 1);
        assert_eq!(p.equipment[0].count, 5);
        assert_eq!(p.add_equipment(&record(3, 7, b"", 1, 1.0), &none), 0);
        assert_eq!(p.equipment.len(), 2);
        assert_eq!(p.equip_generation, 3);
    }

    /// A mission's item is a line of its own beside the same good bought
    /// (PT171), and the uses of the good pass it over.
    #[test]
    fn a_missions_item_stays_apart() {
        let mut p = PlayerState::default();
        let mission = EquipRecord {
            field_0f: 1,
            ..record(1, 7, b"", 3, 1.0)
        };
        p.sync_equipment(vec![mission.clone()]);
        assert_eq!(first_non_mission(&p.equipment, 7), None);
        assert_eq!(p.add_equipment(&record(2, 7, b"", 2, 1.0), &all), 0);
        assert_eq!(p.equipment.len(), 2);
        assert_eq!(first_non_mission(&p.equipment, 7).map(|r| r.id), Some(2));
        let more = EquipRecord {
            id: 3,
            ..mission.clone()
        };
        assert_eq!(p.add_equipment(&more, &all), 1);
        assert_eq!(p.equipment[0].count, 6);
        // The requests carry no mark; the client's list keeps it.
        assert!(!request_records(&p.equipment).iter().any(is_mission));
        assert!(is_mission(&p.equipment[0]));
        // The other way round: the own stack first.
        p.sync_equipment(vec![record(2, 7, b"", 2, 1.0)]);
        assert_eq!(p.add_equipment(&mission, &all), 0);
        assert_eq!(first_non_mission(&p.equipment, 7).map(|r| r.id), Some(2));
    }

    #[test]
    fn damaged_items_add_their_health() {
        let mut items = vec![record(1, 7, b"", 2, 0.75)];
        assert_eq!(add_item(&mut items, &record(2, 7, b"", 1, 0.5), true), 1);
        // 0.75 + 0.5 is a whole item and a quarter.
        assert_eq!((items[0].count, items[0].health), (3, 0.25));
        assert_eq!(add_item(&mut items, &record(3, 7, b"", 1, 0.25), true), 1);
        // 0.25 + 0.25 stays below one: one item fewer, half its health.
        assert_eq!((items[0].count, items[0].health), (3, 0.5));
    }

    #[test]
    fn a_modify_on_another_hardpoint_moves_the_item_to_the_end() {
        let mut p = PlayerState::default();
        p.sync_equipment(vec![
            record(1, 7, b"HpWeapon01\0", 1, 1.0),
            record(2, 8, b"", 4, 1.0),
        ]);
        assert!(!p.modify_equipment(9, b"", 1, 1.0, 0, &none));
        assert_eq!(p.equip_generation, 1, "no item, no bump");
        assert!(p.modify_equipment(1, b"hpweapon01\0", 1, 0.5, 1, &none));
        assert_eq!(p.equipment[0].id, 1, "the same hardpoint: in place");
        assert_eq!((p.equipment[0].health, p.equipment[0].equipped), (0.5, 1));
        assert!(p.modify_equipment(1, b"", 1, 1.0, 0, &none));
        assert_eq!(p.equipment.iter().map(|i| i.id).collect::<Vec<_>>(), [2, 1]);
        assert_eq!(p.equipment[1].hardpoint, b"");
        assert_eq!(p.equip_generation, 3);
    }

    /// The Gf ship is told of each mount and unmount while it stands, as
    /// `MountEquipment` and `UnmountEquipment` take them: a moved item is
    /// unmounted from the hardpoint it goes to.
    #[test]
    fn the_gf_ship_is_told_of_mounts_and_unmounts() {
        use GfShipCall::{Mount, Unmount};
        let mut p = PlayerState::default();
        p.add_equipment(&record(1, 7, b"HpWeapon01\0", 1, 1.0), &none);
        assert_eq!(p.gf_ship, None, "no ship stands");
        p.gf_ship = Some(Vec::new());
        p.add_equipment(&record(2, 8, b"HpWeapon02\0", 2, 1.0), &none);
        p.modify_equipment(1, b"HPWEAPON01\0", 1, 0.5, 1, &none);
        p.modify_equipment(1, b"HpWeapon03\0", 1, 0.5, 1, &none);
        p.remove_equipment(2, 1);
        p.remove_equipment(2, 1);
        p.remove_equipment(9, 1);
        let mount = |arch_id, h: &[u8]| Mount {
            combined: false,
            arch_id,
            hardpoint: h.to_vec(),
        };
        let unmount = |erased, h: &[u8]| Unmount {
            erased,
            hardpoint: h.to_vec(),
        };
        assert_eq!(
            p.gf_ship.expect("the ship stands"),
            [
                mount(8, b"HpWeapon02\0"),
                unmount(true, b"HpWeapon03\0"),
                mount(7, b"HpWeapon03\0"),
                unmount(false, b"HpWeapon02\0"),
                unmount(true, b"HpWeapon02\0"),
            ]
        );
    }

    #[test]
    fn a_remove_takes_part_or_all_of_an_item() {
        let mut p = PlayerState::default();
        p.sync_equipment(vec![record(1, 7, b"", 4, 0.5)]);
        assert!(!p.remove_equipment(2, 1));
        assert!(p.remove_equipment(1, 1));
        assert_eq!((p.equipment[0].count, p.equipment[0].health), (3, 1.0));
        assert!(p.remove_equipment(1, -1));
        assert!(p.equipment.is_empty());
        assert_eq!(p.equip_generation, 3);
    }
}
