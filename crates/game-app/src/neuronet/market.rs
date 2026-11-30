//! The client's market of the base the player is docked at
//! (`client_base_market.cpp`: `ClientMarketFill`, `ClientMarketCollectCategory`,
//! `ClientMarketGetPrice`, ...) as the base's dealer windows read it, with
//! what the windows read of each stocked good's archetype
//! (`nn_inventory.cpp`'s `NnItemFilterMode`, `nn_dealer.cpp`'s sort keys).
//!
//! The client fills one entry for every good of the goods list: the base's
//! market entry, or the good's own price with no stock and the buy-and-sell
//! transaction type. [`MarketView::build`] keeps every entry's price, type
//! and requirements, and for the stocked entries (a minimum and a positive
//! maximum, stock 0x7F000000) what the windows read of the good.
//!
//! `ClientMarketFill` rolls a price scale per good from `rand()` within the
//! base's `price_variance`; no base of the shipped data sets one, so the scale
//! is 1 and the roll is left out (D1146).

use std::collections::BTreeMap;

use game_sim::data::archetype::equipment::{Equipment, EquipmentKind};
use game_sim::data::config::GameData;
use neuron_core::num::trunc_to_i32;

/// A stocked entry's stock (`ClientMarketFill`).
pub const STOCKED: i32 = 0x7F00_0000;

/// One entry of the client market.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarketEntry {
    pub good_id: u32,
    /// `MarketGoodInfo::Price`.
    pub price: f32,
    /// `MarketGoodInfo::Type`.
    pub transaction: i32,
    pub min_level: f32,
    pub min_rep: f32,
    /// [`STOCKED`] or 0.
    pub stock: i32,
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
}

/// The market of one base as the dealer windows read it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarketView {
    /// Every good's entry, by good id.
    pub entries: BTreeMap<u32, MarketEntry>,
    /// The stocked entries whose good the list knows, in key order.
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
const EMPTY_GUN_HP_TYPES: [u32; 24] = [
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

impl MarketView {
    /// `ClientMarketFill` for the base `base_id` (scale 1, D1146) and what
    /// the windows read of each stocked good. Empty for an unknown base.
    #[must_use]
    pub fn build(data: &GameData, base_id: u32) -> MarketView {
        let mut view = MarketView::default();
        let Some(base) = data.bases.base(base_id) else {
            return view;
        };
        for good in data.goods.goods() {
            let entry = match base.market.get(&good.id) {
                Some(m) => MarketEntry {
                    good_id: m.good_id,
                    price: m.price,
                    transaction: m.transaction.0,
                    min_level: m.min_level,
                    min_rep: m.min_rep,
                    stock: if m.min_inventory != 0 && m.max_inventory > 0 {
                        STOCKED
                    } else {
                        0
                    },
                },
                None => MarketEntry {
                    good_id: good.id,
                    price: good.price,
                    transaction: 0,
                    min_level: 0.0,
                    min_rep: 0.0,
                    stock: 0,
                },
            };
            view.entries.insert(good.id, entry);
        }
        let all = &data.archetypes.equipment;
        let stocked: Vec<MarketEntry> = view
            .entries
            .values()
            .filter(|e| e.stock > 0)
            .cloned()
            .collect();
        for entry in stocked {
            let Some(good) = data.goods.find_by_id(entry.good_id) else {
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
            });
            let arch_good_id = data.goods.arch_to_good(arch_id);
            let arch_price_zero = f64::from(view.price(arch_good_id)) == 0.0;
            let filter_mode = equipment.map_or(5, |e| {
                filter_mode(
                    e,
                    all,
                    arch_price_zero,
                    arch_good_id != 0 && data.goods.find_by_id(arch_good_id).is_some(),
                )
            });
            let free_ammo = (good.free_ammo_arch_id != 0 && good.free_ammo_count > 0).then(|| {
                let ammo_good = data.goods.arch_to_good(good.free_ammo_arch_id);
                let ammo_arch = data.goods.good_to_arch(ammo_good);
                FreeAmmo {
                    arch_id: good.free_ammo_arch_id,
                    count: good.free_ammo_count,
                    price: trunc_to_i32(f64::from(view.price(ammo_good))),
                    stock: view.entries.get(&ammo_good).map_or(0, |e| e.stock),
                    volume: if ammo_arch == 0 {
                        0.0
                    } else {
                        all.get(&ammo_arch).map_or(0.0, |e| e.volume)
                    },
                }
            });
            view.stocked.push(StockedGood {
                good_id: entry.good_id,
                arch_id,
                category: good.category.value(),
                equipment: equipment.map(|e| EquipmentView {
                    ids_name: e.root.ids_name,
                    class_type: e.class(),
                    special: special(e, all),
                    class_number: hp_type_class_number(highest_hp_type(e, all)),
                    volume: e.volume,
                }),
                arch_good,
                filter_mode,
                arch_price_zero,
                free_ammo,
            });
        }
        view
    }

    /// `ClientMarketGetPrice`: the entry's price (times the scale 1),
    /// truncated; above 9999999 that, below 0 one; 0 for a good the market
    /// does not hold.
    #[must_use]
    pub fn price(&self, good_id: u32) -> f32 {
        let Some(entry) = self.entries.get(&good_id) else {
            return 0.0;
        };
        let truncated = trunc_to_i32(f64::from(entry.price) * 1.0);
        let mut price = truncated as f32;
        if f64::from(truncated) > 9_999_999.0 {
            price = 9_999_999.0;
        }
        if price < 0.0 {
            price = 1.0;
        }
        price
    }

    /// `ClientMarketGetTransactionType`: -1 for a good the market does not
    /// hold.
    #[must_use]
    pub fn transaction_type(&self, good_id: u32) -> i32 {
        self.entries.get(&good_id).map_or(-1, |e| e.transaction)
    }

    /// `ClientMarketGetMinLevel` (0 without an entry).
    #[must_use]
    pub fn min_level(&self, good_id: u32) -> f32 {
        self.entries.get(&good_id).map_or(0.0, |e| e.min_level)
    }

    /// `ClientMarketGetMinRep` (-1 without an entry).
    #[must_use]
    pub fn min_rep(&self, good_id: u32) -> f32 {
        self.entries.get(&good_id).map_or(-1.0, |e| e.min_rep)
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
