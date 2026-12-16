//! What the base's dealer windows read on top of the client's market
//! (`base::market`, `client_base_market.cpp`): for each stocked good, its
//! archetype's views (`nn_inventory.cpp`'s `NnItemFilterMode`, the class
//! number of `FillItemRow`'s name, `nn_dealer.cpp`'s sort keys), the good
//! its rows show and its free ammo. [`client_market`] fills the market of a
//! base from the game data as the client does when the base loads
//! (`base::market::fill`, with the caller's `rand`).

use std::collections::BTreeMap;

use game_sim::data::archetype::equipment::{Equipment, EquipmentKind};
use game_sim::data::config::GameData;
use neuron_core::num::trunc_to_i32;

use crate::base::market::{self, ClientMarket, ListGood};

/// `ClientMarketFill(market, base->PriceVariance, base)` for the base
/// `base_id` from the game data (the goods list in its order), each good
/// drawing one `rand`; an empty market for an unknown base.
pub fn client_market(data: &GameData, base_id: u32, rand: &mut dyn FnMut() -> i32) -> ClientMarket {
    let mut out = ClientMarket::new();
    let Some(base) = data.bases.base(base_id) else {
        return out;
    };
    let goods: Vec<ListGood> = data
        .goods
        .goods()
        .iter()
        .map(|g| ListGood {
            id: g.id,
            price: g.price,
        })
        .collect();
    market::fill(&mut out, base.price_variance, &base.market, &goods, rand);
    out
}

/// What the dealer windows read of a stocked good's equipment archetype.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EquipmentView {
    /// `Equipment::IdsName`.
    pub ids_name: i32,
    /// `get_class_type`.
    pub class_type: u32,
    /// The equipment sort's flag: an auto turret, a gun whose projectile is
    /// a seeking munition, or a munition of hp type 0xA or 0x23.
    pub special: bool,
    /// The class number the name takes in the weapons and equipment filters
    /// (`NnHpTypeClassNumber` of the highest hp type), 0 for none.
    pub class_number: i32,
    /// `Equipment::Volume`.
    pub volume: f32,
    /// A gun whose projectile (`GetEquipmentByName(ProjectileArchetype)`)
    /// does not require ammunition.
    pub ammo_free_gun: bool,
    /// `Equipment::bLootable` (`+0x6c`): it can be jettisoned.
    pub lootable: bool,
}

/// The good an archetype's rows show (`GoodList::find_by_archetype`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArchGoodView {
    pub id: u32,
    pub ids_name: i32,
    pub item_icon: Option<Vec<u8>>,
    pub combinable: bool,
    pub good_buy_price: f32,
    pub bad_buy_price: f32,
    pub good_sell_price: f32,
    pub bad_sell_price: f32,
    /// `has_visual_attachment`: the good's attachment model, which the
    /// ship view loads on the item's hardpoint.
    pub visual_attachment: bool,
}

/// A good's free ammo (`GoodInfo::FreeAmmoArchId`, `FreeAmmoCount`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FreeAmmo {
    pub arch_id: u32,
    pub count: i32,
    /// The ammo good's market price, truncated.
    pub price: i32,
    /// The ammo good's market stock, 0 without an entry.
    pub stock: i32,
    /// The ammo's good (`Arch2Good`).
    pub good_id: u32,
    /// `GetEquipment(FreeAmmoArchId)`'s `Volume`, `None` without one.
    pub equipment_volume: Option<f32>,
    /// The ammo's `Volume`, 0 without an archetype.
    pub volume: f32,
}

/// A stocked entry with what the dealer windows read of its good.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StockedGood {
    pub good_id: u32,
    /// `Good2Arch`.
    pub arch_id: u32,
    /// `GoodInfo::Category`.
    pub category: u32,
    /// `GetEquipment(arch)`.
    pub equipment: Option<EquipmentView>,
    /// `find_by_archetype(arch)`.
    pub arch_good: Option<ArchGoodView>,
    /// `NnItemFilterMode(arch)`.
    pub filter_mode: i32,
    /// `ClientMarketGetPrice(Arch2Good(arch)) == 0.0`.
    pub arch_price_zero: bool,
    pub free_ammo: Option<FreeAmmo>,
    /// What the ship view's `FindHardpointForGood(Arch2Good(arch))` reads
    /// of the good's archetype.
    pub mount: super::ship_hardpoints::GoodMount,
}

/// The market of the base the player is docked at, with what the dealer
/// windows read of its stocked goods.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarketView {
    /// The client's market.
    pub market: ClientMarket,
    /// The entries in stock whose good the list knows, in key order (the
    /// entries `ClientMarketCollectCategory` takes).
    pub stocked: Vec<StockedGood>,
}

/// `HpAttachmentType` values the reads below name.
mod hp {
    pub const NONE: u32 = 0x00;
    pub const COMMODITY: u32 = 0x01;
    pub const INTERNAL: u32 = 0x02;
    pub const MUNITION: u32 = 0x03;
    pub const THRUSTER: u32 = 0x09;
    pub const MINE_DROPPER: u32 = 0x0B;
    pub const COUNTERMEASURE_DROPPER: u32 = 0x0C;
    pub const TURRET: u32 = 0x0D;
    pub const CARGO_POD: u32 = 0x0E;
}

/// `Gun::get_hp_type_by_index`'s table for a gun with no `hp_gun_type`.
pub(crate) const EMPTY_GUN_HP_TYPES: [u32; 24] = [
    0x04, 0x0F, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D,
    0x1E, 0x1F, 0x20, 0x21, 0x22, 0x24, 0x23, 0x00,
];

/// `Equipment::get_hp_type`. A gun with a projectile reads the projectile
/// record's munition `HpType`; a projectile that is not a munition is the
/// reference's read of another class's field (D1147), 0 here.
#[must_use]
pub fn hp_type(equipment: &Equipment, all: &BTreeMap<u32, Equipment>) -> u32 {
    match &equipment.kind {
        EquipmentKind::Gun(gun) => {
            if gun.auto_turret {
                return hp::TURRET;
            }
            if gun.launcher.projectile_archetype == 0 {
                return hp::NONE;
            }
            match all.get(&gun.launcher.projectile_archetype).map(|e| &e.kind) {
                Some(EquipmentKind::Munition(m)) => m.hp_type,
                _ => hp::NONE,
            }
        }
        EquipmentKind::Commodity { .. } => hp::COMMODITY,
        EquipmentKind::Power { .. }
        | EquipmentKind::Engine { .. }
        | EquipmentKind::Armor { .. }
        | EquipmentKind::Scanner { .. }
        | EquipmentKind::Tractor { .. }
        | EquipmentKind::RepairDroid { .. }
        | EquipmentKind::RepairKit { .. }
        | EquipmentKind::ShieldBattery { .. } => hp::INTERNAL,
        EquipmentKind::ShieldGenerator(g) => g.hp_type,
        EquipmentKind::Thruster { .. } => hp::THRUSTER,
        EquipmentKind::CargoPod(_) => hp::CARGO_POD,
        EquipmentKind::MineDropper(_) => hp::MINE_DROPPER,
        EquipmentKind::CounterMeasureDropper { .. } => hp::COUNTERMEASURE_DROPPER,
        EquipmentKind::Munition(_)
        | EquipmentKind::Mine { .. }
        | EquipmentKind::CounterMeasure { .. } => hp::MUNITION,
        _ => hp::NONE,
    }
}

/// `NnHpTypeClassNumber`: the class number (1..10) a special hardpoint
/// type carries in the item name, 0 for any other.
#[must_use]
pub fn hp_type_class_number(hp_type: u32) -> i32 {
    let hp = hp_type.cast_signed();
    if hp_type.wrapping_sub(0xF) > 0x33 || hp == 0x23 || hp == 0x24 {
        return 0;
    }
    if hp <= 0x22 {
        (hp - 0xF) % 10 + 1
    } else {
        (hp - 0x25) % 10 + 1
    }
}

/// The highest hp type `FillItemRow` reads: `get_hp_type`, raised by a
/// gun's `get_hp_type_by_index` over `get_number_of_hp_types`.
fn highest_hp_type(equipment: &Equipment, all: &BTreeMap<u32, Equipment>) -> u32 {
    let mut hp = hp_type(equipment, all);
    if let EquipmentKind::Gun(gun) = &equipment.kind {
        if gun.hp_gun_types.is_empty() {
            for &t in &EMPTY_GUN_HP_TYPES[..0x17] {
                hp = hp.max_signed(t);
            }
        } else {
            for &t in &gun.hp_gun_types {
                hp = hp.max_signed(t);
            }
        }
    }
    hp
}

/// The signed comparison of hp types the reference makes.
trait MaxSigned {
    fn max_signed(self, other: u32) -> u32;
}

impl MaxSigned for u32 {
    fn max_signed(self, other: u32) -> u32 {
        if other.cast_signed() > self.cast_signed() {
            other
        } else {
            self
        }
    }
}

/// The equipment sort's flag (`SortEquipmentMarketGoods`).
fn special(equipment: &Equipment, all: &BTreeMap<u32, Equipment>) -> bool {
    match &equipment.kind {
        EquipmentKind::Gun(gun) => {
            if gun.auto_turret {
                return true;
            }
            gun.launcher.projectile_archetype != 0
                && matches!(
                    all.get(&gun.launcher.projectile_archetype).map(|e| &e.kind),
                    Some(EquipmentKind::Munition(m)) if m.seeker != 0
                )
        }
        EquipmentKind::Munition(m) => m.hp_type == 0xA || m.hp_type == 0x23,
        _ => false,
    }
}

/// A gun whose projectile does not require ammunition (a projectile that
/// is not one reads as requiring it).
fn ammo_free_gun(equipment: &Equipment, all: &BTreeMap<u32, Equipment>) -> bool {
    let EquipmentKind::Gun(gun) = &equipment.kind else {
        return false;
    };
    gun.launcher.projectile_archetype != 0
        && all
            .get(&gun.launcher.projectile_archetype)
            .and_then(Equipment::projectile)
            .is_some_and(|p| !p.requires_ammo)
}

/// The views of one archetype's rows outside a stocked market (the
/// scanner's items, `NN_Scanner::Update`'s `FillItemRow`): its equipment
/// view, the good its rows show and its filter mode (`NnItemFilterMode`,
/// with `market` the docked base's market, `None` out of a base). No free
/// ammo; the good id and category of `Arch2Good`, 0 without one.
#[must_use]
pub fn item_view(data: &GameData, arch_id: u32, market: Option<&ClientMarket>) -> StockedGood {
    let all = &data.archetypes.equipment;
    let equipment = all.get(&arch_id);
    let arch_good = data.goods.find_by_archetype(arch_id).map(|g| ArchGoodView {
        id: g.id,
        ids_name: g.ids_name,
        item_icon: (!data.strings.get(g.item_icon).is_empty())
            .then(|| data.strings.get(g.item_icon).to_vec()),
        combinable: g.combinable,
        good_buy_price: g.good_buy_price,
        bad_buy_price: g.bad_buy_price,
        good_sell_price: g.good_sell_price,
        bad_sell_price: g.bad_sell_price,
        visual_attachment: g.has_visual_attachment(),
    });
    let good_id = data.goods.arch_to_good(arch_id);
    let arch_price_zero = market.is_some_and(|m| f64::from(market::price(m, good_id)) == 0.0);
    let filter_mode = equipment.map_or(5, |e| {
        filter_mode(
            e,
            all,
            arch_price_zero,
            data.goods.find_by_id(good_id).is_some(),
        )
    });
    StockedGood {
        good_id,
        arch_id,
        category: data
            .goods
            .find_by_id(good_id)
            .map_or(0, |g| g.category.value()),
        equipment: equipment.map(|e| EquipmentView {
            ids_name: e.root.ids_name,
            class_type: e.class(),
            special: special(e, all),
            class_number: hp_type_class_number(highest_hp_type(e, all)),
            volume: e.volume,
            ammo_free_gun: ammo_free_gun(e, all),
            lootable: e.lootable,
        }),
        arch_good,
        filter_mode,
        arch_price_zero,
        free_ammo: None,
        mount: super::ship_hardpoints::GoodMount::of(
            data.goods
                .find_by_id(good_id)
                .and_then(|g| all.get(&g.arch_id)),
            all,
        ),
    }
}

impl MarketView {
    /// The views of `market`'s stocked goods over the game data.
    #[must_use]
    pub fn build(data: &GameData, market: ClientMarket) -> MarketView {
        let all = &data.archetypes.equipment;
        let mut stocked = Vec::new();
        for entry in market.values() {
            if entry.stock <= 0 {
                continue;
            }
            let Some(good) = data.goods.find_by_id(entry.info.good_id) else {
                continue;
            };
            let arch_id = good.arch_id;
            let equipment = all.get(&arch_id);
            let arch_good = data.goods.find_by_archetype(arch_id).map(|g| ArchGoodView {
                id: g.id,
                ids_name: g.ids_name,
                item_icon: (!data.strings.get(g.item_icon).is_empty())
                    .then(|| data.strings.get(g.item_icon).to_vec()),
                combinable: g.combinable,
                good_buy_price: g.good_buy_price,
                bad_buy_price: g.bad_buy_price,
                good_sell_price: g.good_sell_price,
                bad_sell_price: g.bad_sell_price,
                visual_attachment: g.has_visual_attachment(),
            });
            let arch_good_id = data.goods.arch_to_good(arch_id);
            let arch_price_zero = f64::from(market::price(&market, arch_good_id)) == 0.0;
            let filter_mode = equipment.map_or(5, |e| {
                filter_mode(
                    e,
                    all,
                    arch_price_zero,
                    data.goods.find_by_id(arch_good_id).is_some(),
                )
            });
            let free_ammo = (good.free_ammo_arch_id != 0 && good.free_ammo_count > 0).then(|| {
                let ammo_good = data.goods.arch_to_good(good.free_ammo_arch_id);
                let ammo_arch = data.goods.good_to_arch(ammo_good);
                FreeAmmo {
                    arch_id: good.free_ammo_arch_id,
                    good_id: ammo_good,
                    equipment_volume: all.get(&good.free_ammo_arch_id).map(|e| e.volume),
                    count: good.free_ammo_count,
                    price: trunc_to_i32(f64::from(market::price(&market, ammo_good))),
                    stock: market.get(&ammo_good).map_or(0, |e| e.stock),
                    volume: if ammo_arch == 0 {
                        0.0
                    } else {
                        all.get(&ammo_arch).map_or(0.0, |e| e.volume)
                    },
                }
            });
            stocked.push(StockedGood {
                good_id: entry.info.good_id,
                arch_id,
                category: good.category.value(),
                equipment: equipment.map(|e| EquipmentView {
                    ids_name: e.root.ids_name,
                    class_type: e.class(),
                    special: special(e, all),
                    class_number: hp_type_class_number(highest_hp_type(e, all)),
                    volume: e.volume,
                    ammo_free_gun: ammo_free_gun(e, all),
                    lootable: e.lootable,
                }),
                arch_good,
                filter_mode,
                arch_price_zero,
                free_ammo,
                mount: super::ship_hardpoints::GoodMount::of(equipment, all),
            });
        }
        MarketView { market, stocked }
    }

    /// `ClientMarketCollectCategory`: the stocked goods of `category`, in
    /// key order.
    pub fn collect_category(&self, category: u32) -> impl Iterator<Item = &StockedGood> {
        self.stocked.iter().filter(move |g| g.category == category)
    }
}

/// `NnItemFilterMode` of an archetype with equipment: 5 without a name, at
/// a market price of exactly 0 or without a good; otherwise by the hp type.
fn filter_mode(
    equipment: &Equipment,
    all: &BTreeMap<u32, Equipment>,
    arch_price_zero: bool,
    has_good: bool,
) -> i32 {
    if equipment.root.ids_name == 0 || arch_price_zero || !has_good {
        return 5;
    }
    match hp_type(equipment, all).cast_signed() {
        2 => 3,
        3 => 1,
        5..=9 | 0x25..=0x42 => 2,
        0xE => 4,
        4 | 0xA..=0xD | 0xF..=0x24 => 0,
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_class_numbers_of_the_special_hardpoints() {
        assert_eq!(hp_type_class_number(0x0F), 1);
        assert_eq!(hp_type_class_number(0x18), 10);
        assert_eq!(hp_type_class_number(0x19), 1);
        assert_eq!(hp_type_class_number(0x22), 10);
        assert_eq!(hp_type_class_number(0x23), 0);
        assert_eq!(hp_type_class_number(0x24), 0);
        assert_eq!(hp_type_class_number(0x25), 1);
        assert_eq!(hp_type_class_number(0x42), 10);
        assert_eq!(hp_type_class_number(0x43), 0);
        assert_eq!(hp_type_class_number(0x04), 0);
    }
}
