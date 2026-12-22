//! The receiver's tractor and item slots (`client_iclient_space.cpp`):
//! `SendCommonTractorObjects` (slot 5), `SendServerItemTractored` (64) and
//! `SendServerUseItem` (65). They follow the HUD's tractor commands
//! ([`crate::player_tractor`]): the tractor's arms are the shared world's
//! in single player.

use game_sim::equip::EquipKind;
use game_sim::object::{KindData, World};
use game_sim::protocol::common::TractorObjects;
use game_sim::protocol::records::EquipRecord;
use game_sim::protocol::to_client::{ItemTractored, UseItem};

use super::{ClientReceiver, args};

/// `IClient` slot 5.
pub const SLOT_TRACTOR_OBJECTS: i32 = 5;
/// `IClient` slot 64.
pub const SLOT_ITEM_TRACTORED: i32 = 64;
/// `IClient` slot 65.
pub const SLOT_USE_ITEM: i32 = 65;

impl ClientReceiver {
    /// `IClientImpl::SendCommonTractorObjects` (slot 5): nothing without
    /// the object (any bucket); the targets found (any bucket, the count
    /// taken once) go to its `slot_3c(&tractor, targets, 0)` when there is
    /// one. Source 0 is never the player's own connection, so the request
    /// is a remote one: single player refuses it (-5) and nothing changes;
    /// in multiplayer each target is added to the tractor
    /// (`CETractor::AddTarget`).
    pub(super) fn tractor_objects(
        &mut self,
        world: Option<&mut World>,
        client_id: u32,
        info: &TractorObjects,
    ) {
        self.call(SLOT_TRACTOR_OBJECTS, "SendCommonTractorObjects", |a| {
            a.uint("ClientId", client_id);
            args::tractor_objects(a, "Info", info);
        });
        let handle = |id| self.objects.find(id, 0).and_then(|(_, o)| o.handle);
        let (Some(ship), Some(world), false) = (handle(info.object_id), world, self.single_player)
        else {
            return;
        };
        for target in info.target_ids.iter().filter_map(|&id| handle(id)) {
            let _ = world.tractor_add_target(ship, info.tractor_equip_id, target);
        }
    }

    /// `IClientImpl::SendServerItemTractored` (slot 64): the tractoring
    /// ship (any bucket) lets its tractor drop the loot
    /// ([`drop_loot`], `EquippedObjFindEquipFx` and
    /// `FCliTractorEquipFx::DropLoot`); then, outside single player, the
    /// loot (any bucket, narrowed to `CLoot` with no test) loses the units.
    pub(super) fn item_tractored(
        &mut self,
        world: Option<&mut World>,
        client_id: u32,
        info: &ItemTractored,
    ) {
        let bytes = args::item_tractored(info);
        self.call(SLOT_ITEM_TRACTORED, "SendServerItemTractored", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let Some(world) = world else {
            return;
        };
        let player = self.player_ship_key();
        if let Some((key, ship)) = self.objects.find(info.ship_id, 0)
            && let Some(h) = ship.handle
        {
            let is_player = player == Some(key);
            drop_loot(
                world,
                h,
                info.tractor_id,
                info.loot_id,
                i32::from(info.units),
                is_player || !self.single_player,
            );
        }
        if self.single_player {
            return;
        }
        let loot = self
            .objects
            .find(info.loot_id, 0)
            .and_then(|(_, o)| o.handle);
        if let Some(KindData::Loot(l)) = loot.and_then(|h| world.get_mut(h)).map(|o| &mut o.data) {
            l.units = l.units.wrapping_sub(u32::from(info.units));
        }
    }

    /// `IClientImpl::SendServerUseItem` (slot 65): outside single player
    /// the object's cargo item loses the count (`CECargo::RemoveFromStack`).
    /// Then, for the player's ship
    /// (`IsPlayerShipId`), the player's item of the id
    /// (`find_equipment_item`), when there is one, loses the count
    /// (`RemovePlayerEquipbaseline`: the C++ passes 1 while the item holds
    /// more than the count, else 0, a flag the routine never reads).
    pub(super) fn use_item(&mut self, world: Option<&mut World>, client_id: u32, info: &UseItem) {
        let bytes = args::use_item(info);
        self.call(SLOT_USE_ITEM, "SendServerUseItem", |a| {
            a.uint("ClientId", client_id).bytes("Info", &bytes);
        });
        let object = self.objects.find(info.object_id, 0);
        if !self.single_player
            && let (Some(h), Some(world)) = (object.and_then(|(_, o)| o.handle), world)
        {
            world.remove_cargo(h, info.equip_id, u32::from(info.count));
        }
        if info.object_id & 0x3fff_ffff == 0 || info.object_id != self.player.character_id {
            return;
        }
        remove_player_equip(
            &mut self.player.equipment,
            info.equip_id,
            i32::from(info.count),
        );
    }
}

/// `CliTractorEquipFxDropLoot` on the ship's tractor wrapper
/// (`EquippedObjFindEquipFx`: the wrapper of the equipment with the id; the
/// client makes one for each tractor, so a tractor of the id stands for its
/// wrapper), then `FCliTractorEquipFx::DropLoot(loot, units)`: nothing for
/// a destroyed tractor or one with no arm on the loot
/// (`CETractor::GetTractorArm`: the first arm whose watched loot has the
/// id); an arm whose loot keeps units after the take keeps it; otherwise,
/// for the player's ship or any ship outside single player (`remove`),
/// `CETractor::RemoveTarget(loot)`.
pub fn drop_loot(
    world: &mut World,
    ship: game_sim::object::ObjHandle,
    tractor: u16,
    loot_id: u32,
    units: i32,
    remove: bool,
) {
    let Some(equip) = world
        .get(ship)
        .and_then(|o| o.as_equipped())
        .and_then(|eq| eq.equipment.by_id(tractor))
    else {
        return;
    };
    let EquipKind::Tractor(t) = &equip.kind else {
        return;
    };
    if equip.is_destroyed() {
        return;
    }
    let Some(loot) = t
        .arms
        .iter()
        .filter_map(|arm| arm.target)
        .find(|&l| world.get(l).is_some_and(|o| o.simple.id == loot_id))
    else {
        return;
    };
    if let Some(KindData::Loot(l)) = world.get(loot).map(|o| &o.data) {
        // The units as an `int`, the take subtracted (signed).
        let left = i32::from_ne_bytes(l.units.to_ne_bytes()).wrapping_sub(units);
        if left > 0 {
            return;
        }
    }
    if remove {
        world.tractor_remove_target(ship, tractor, loot_id);
    }
}

/// `RemovePlayerEquipbaseline(_, id, count)` with
/// `EquipDescList::remove_equipment_item`: false for no item of the id; the
/// count taken (all of it for -1, else subtracted and the rest counted as
/// undamaged) and the item gone at a count of 0.
fn remove_player_equip(items: &mut Vec<EquipRecord>, id: u16, count: i32) -> bool {
    let Some(at) = items.iter().position(|i| i.id == id) else {
        return false;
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
    }
    true
}
