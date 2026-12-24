//! The ship view's hardpoints (`ship_view_control.cpp`): the hardpoint
//! list the inventory's equipment rows read (`BuildHardpointList`), the
//! hardpoint a good would mount on (`FindHardpointForGood`) and the legal
//! hardpoint types of one hardpoint (`CollectHpTypes`, `HasHpTypeGroup`).
//!
//! The reference reads the hardpoint names from its own model of the
//! ship (`FEquipVisualSet`'s `HardpointSummary`) and whether each holds an
//! item from the equipment it attached; [`ShipHardpoints`] takes both as
//! data, so none of this needs the view's mesh or its draw (D1143).

use std::collections::BTreeMap;

use game_sim::data::archetype::eq_obj::Ship;
use game_sim::data::archetype::equipment::{Equipment, EquipmentKind};
use game_sim::data::string_cache::StringCache;
use neuron_core::hash::{eq_ignore_case, stricmp};

use super::market::hp_type;

/// `G_ShipViewHpTypeCaptions`: `{HpAttachmentType, caption IDS}` rows.
pub const HP_TYPE_CAPTIONS: [(i32, u32); 0x3c] = [
    (15, 1525),
    (16, 1526),
    (17, 1527),
    (18, 1528),
    (19, 1529),
    (20, 1530),
    (21, 1531),
    (22, 1532),
    (23, 1533),
    (24, 1534),
    (13, 1524),
    (25, 1731),
    (26, 1732),
    (27, 1733),
    (28, 1734),
    (29, 1735),
    (30, 1736),
    (31, 1737),
    (32, 1738),
    (33, 1739),
    (34, 1740),
    (10, 1521),
    (36, 1741),
    (35, 1742),
    (11, 1522),
    (12, 1523),
    (37, 1700),
    (38, 1701),
    (39, 1702),
    (40, 1704),
    (41, 1705),
    (42, 1706),
    (43, 1707),
    (44, 1708),
    (45, 1709),
    (46, 1710),
    (6, 1517),
    (47, 1711),
    (48, 1712),
    (49, 1713),
    (50, 1714),
    (51, 1715),
    (52, 1716),
    (53, 1717),
    (54, 1718),
    (55, 1719),
    (56, 1720),
    (7, 1518),
    (57, 1721),
    (58, 1722),
    (59, 1723),
    (60, 1724),
    (61, 1725),
    (62, 1726),
    (63, 1727),
    (64, 1728),
    (65, 1729),
    (66, 1730),
    (8, 1519),
    (9, 1520),
];

/// `Gun::get_hp_type_by_index` over `get_number_of_hp_types` for a gun
/// with no `hp_gun_type`: the first 0x17 rows of its table.
const DEFAULT_GUN_HP_TYPES: [u32; 0x17] = [
    0x04, 0x0F, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x1B, 0x1C, 0x1D,
    0x1E, 0x1F, 0x20, 0x21, 0x22, 0x24, 0x23,
];

/// `ShieldGenerator::get_hp_type_by_index` over `get_number_of_hp_types`
/// for a generator with no `hp_shield_type`: the shield generator types
/// 5 to 8, then the special ones 0x25 to 0x42.
fn default_shield_hp_types() -> impl Iterator<Item = u32> {
    (0x05..=0x08).chain(0x25..=0x42)
}

/// The grouping both `HasHpTypeGroup` and `BuildHardpointList` inline: 0
/// for 4, 0xa to 0xd and 0xf to 0x24 (the weapons); 1 for 5 to 9 and 0x25
/// to 0x42 (the shields and the thrusters); 2 for 0xe and anything outside
/// 4 to 0x42.
#[must_use]
pub fn hp_type_group(hp_type: i32) -> i32 {
    if !(4..=0x42).contains(&hp_type) || hp_type == 0xe {
        return 2;
    }
    if (5..=9).contains(&hp_type) || hp_type >= 0x25 {
        return 1;
    }
    0
}

/// `ShipViewHpTypeClass`: the class a hardpoint type shows its items as.
#[must_use]
pub fn hp_type_class(hp_type: i32) -> i32 {
    match hp_type {
        0xa | 0x24 => 1,
        0x23 => 2,
        0xb => 3,
        0xd | 0x19..=0x22 => 4,
        0xc => 5,
        5 | 6 | 0x25..=0x2e => 6,
        7 | 0x2f..=0x38 => 7,
        8 | 0x39..=0x42 => 8,
        9 => 9,
        _ => 0,
    }
}

/// The gun's or the generator's `get_hp_type_by_index` over
/// `get_number_of_hp_types`: its own list, or `defaults` when that is
/// empty.
fn mount_types(types: &[u32], defaults: impl Iterator<Item = u32>) -> Vec<i32> {
    if types.is_empty() {
        defaults.map(u32::cast_signed).collect()
    } else {
        types.iter().map(|&t| t.cast_signed()).collect()
    }
}

/// What `FindHardpointForGood` reads of a good's equipment
/// (`ShipViewEquipmentHpClass`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GoodMount {
    /// The hp class: 0 for no equipment, 1 for hp type 0, 4 for the
    /// weapons (hp types 4, 0xa and 0xd), else the hp type.
    pub hp_class: i32,
    /// A weapon's gun: the types it mounts on.
    pub weapon_types: Option<Vec<i32>>,
    /// A shield generator of hp type 5 to 8: the types it mounts on.
    pub shield_types: Option<Vec<i32>>,
}

impl GoodMount {
    /// `ShipViewEquipmentHpClass` of `equipment` (`None` for a good the
    /// list lacks or whose archetype is not equipment).
    #[must_use]
    pub fn of(equipment: Option<&Equipment>, all: &BTreeMap<u32, Equipment>) -> Self {
        let Some(equipment) = equipment else {
            return Self::default();
        };
        let hp = hp_type(equipment, all).cast_signed();
        let mut mount = Self {
            hp_class: hp,
            ..Self::default()
        };
        match (hp, &equipment.kind) {
            (0, _) => mount.hp_class = 1,
            // Only a gun has these hp types (its munition's or its
            // turret's).
            (4 | 0xa | 0xd, kind) => {
                mount.hp_class = 4;
                if let EquipmentKind::Gun(gun) = kind {
                    mount.weapon_types = Some(mount_types(
                        &gun.hp_gun_types,
                        DEFAULT_GUN_HP_TYPES.iter().copied(),
                    ));
                }
            }
            (5..=8, EquipmentKind::ShieldGenerator(g)) => {
                mount.shield_types =
                    Some(mount_types(&g.hp_shield_types, default_shield_hp_types()));
            }
            _ => {}
        }
        mount
    }
}

/// A row of the view's hardpoint list (`FShipViewHpEntry`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HardpointListEntry {
    /// The caption's IDS.
    pub ids: u32,
    /// The hardpoint's name, as the model spells it.
    pub name: Vec<u8>,
    /// [`hp_type_group`] of its type.
    pub group: i32,
    /// [`hp_type_class`] of its type.
    pub class: i32,
}

/// The ship view's ship and its hardpoints: what `LoadShip` and
/// `LoadEquipment` leave for the hardpoint reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShipHardpoints {
    /// The ship archetype's legal hardpoints (`LegalHps`), by entry: the
    /// attachment type and its hardpoint names. Empty for no ship.
    legal: Vec<(i32, Vec<Vec<u8>>)>,
    /// The model's hardpoints in summary order, and whether an item is
    /// attached to each (`FEquipVisualSet::GetInstance(i) != -1`).
    summary: Vec<(Vec<u8>, bool)>,
    /// `+0x548`: the types the last `CollectHpTypes` found.
    hp_types: Vec<i32>,
    /// `+0x560`: the hardpoint list.
    list: Vec<HardpointListEntry>,
}

/// A ship archetype's legal hardpoints (`LegalHps`), by entry: the
/// attachment type and its hardpoint names.
pub type LegalHardpoints = Vec<(i32, Vec<Vec<u8>>)>;

/// The legal hardpoints of `ship`, its names resolved.
#[must_use]
pub fn legal_hardpoints(ship: &Ship, strings: &StringCache) -> LegalHardpoints {
    ship.legal_hps
        .iter()
        .map(|l| {
            let names = l.hardpoints.iter().map(|&h| strings.get(h).to_vec());
            (l.hp_type.cast_signed(), names.collect())
        })
        .collect()
}

/// An equipment archetype's model as `FEquipVisualSet::Attach` loads it:
/// its good's `attachment_archetype` with the archetype's companion
/// material files, and its good's `HP_child` (empty for a fixed joint at
/// the ship's hardpoint).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShipAttachment {
    pub mesh: Vec<u8>,
    pub materials: Vec<Vec<u8>>,
    pub hp_child: Vec<u8>,
}

/// The attachments of every equipment archetype whose good has one
/// (`has_visual_attachment`), by archetype.
pub type ShipAttachments = BTreeMap<u32, ShipAttachment>;

/// [`ShipAttachments`] of the game data.
#[must_use]
pub fn ship_attachments(data: &game_sim::data::config::GameData) -> ShipAttachments {
    data.archetypes
        .equipment
        .iter()
        .filter_map(|(&arch, equipment)| {
            let good = data.goods.find_by_archetype(arch)?;
            if !good.has_visual_attachment() {
                return None;
            }
            Some((
                arch,
                ShipAttachment {
                    mesh: data.strings.get(good.attachment_archetype).to_vec(),
                    materials: equipment
                        .root
                        .material_paths
                        .iter()
                        .map(|&(p, _)| data.strings.get(p).to_vec())
                        .collect(),
                    hp_child: data.strings.get(good.hp_child).to_vec(),
                },
            ))
        })
        .collect()
}

/// The player's ship as the ship view loads it (`LoadShip`): the
/// archetype, its legal hardpoints and its model's hardpoint names in the
/// summary's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShipModel {
    /// `GetPlayerShipArchetypeId`, 0 for none.
    pub ship_arch_id: u32,
    /// [`legal_hardpoints`] of the archetype.
    pub legal: LegalHardpoints,
    /// The model's `HardpointSummary` names.
    pub names: Vec<Vec<u8>>,
    /// The archetype's `DA_archetype` and its companion's material files,
    /// which the ship view loads its instance from (`LoadShip`).
    pub mesh: Vec<u8>,
    pub materials: Vec<Vec<u8>>,
    /// The equipment's models (`FEquipVisualSet::AttachAll`'s
    /// attachments), shared by every ship's model.
    pub attachments: std::rc::Rc<ShipAttachments>,
}

impl ShipModel {
    /// The view of the ship with no item attached.
    #[must_use]
    pub fn view(&self) -> ShipHardpoints {
        ShipHardpoints::new(self.legal.clone(), &self.names)
    }
}

impl ShipHardpoints {
    /// The view of a ship with the legal hardpoints `legal` (none for no
    /// ship) whose model has the hardpoints `names`, in the summary's
    /// order, none holding an item.
    #[must_use]
    pub fn new(legal: LegalHardpoints, names: &[Vec<u8>]) -> Self {
        Self {
            legal,
            summary: names.iter().map(|n| (n.clone(), false)).collect(),
            hp_types: Vec::new(),
            list: Vec::new(),
        }
    }

    /// Another ship's view (`other`) in this one's place; the hardpoint
    /// list stays, as [`Self::build_list`] last made it.
    pub fn reload(&mut self, other: Self) {
        let list = std::mem::take(&mut self.list);
        *self = Self { list, ..other };
    }

    /// `LoadEquipment`'s attachments: each hardpoint holds an item when
    /// `attached` names it (`AttachAll` over the external items whose
    /// models load, each on the last hardpoint of its name).
    pub fn load_equipment<'a>(&mut self, attached: impl IntoIterator<Item = &'a [u8]>) {
        for entry in &mut self.summary {
            entry.1 = false;
        }
        for name in attached {
            if let Some(entry) = self
                .summary
                .iter_mut()
                .rev()
                .find(|(n, _)| eq_ignore_case(n, name))
            {
                entry.1 = true;
            }
        }
    }

    /// The model's hardpoints and whether each holds an item.
    #[must_use]
    pub fn summary(&self) -> &[(Vec<u8>, bool)] {
        &self.summary
    }

    /// `CollectHpTypes(name)`: the type of every legal entry that lists the
    /// hardpoint, once per listing.
    pub fn collect_hp_types(&mut self, name: &[u8]) {
        self.hp_types.clear();
        for (hp_type, hardpoints) in &self.legal {
            for legal in hardpoints {
                if eq_ignore_case(name, legal) {
                    self.hp_types.push(*hp_type);
                }
            }
        }
    }

    /// The types the last [`Self::collect_hp_types`] found.
    #[must_use]
    pub fn hp_types(&self) -> &[i32] {
        &self.hp_types
    }

    /// `HasHpType`.
    #[must_use]
    pub fn has_hp_type(&self, hp_type: i32) -> bool {
        self.hp_types.contains(&hp_type)
    }

    /// `HasHpTypeGroup`.
    #[must_use]
    pub fn has_hp_type_group(&self, group: i32) -> bool {
        self.hp_types.iter().any(|&t| hp_type_group(t) == group)
    }

    /// `BuildHardpointList`: for each hardpoint of the model with a legal
    /// type, the caption of the highest type the caption table lists;
    /// ordered by caption row, then by name (case ignored), each from the
    /// lowest.
    pub fn build_list(&mut self) {
        self.list.clear();
        let mut collected: Vec<(usize, HardpointListEntry)> = Vec::new();
        for i in 0..self.summary.len() {
            let name = self.summary[i].0.clone();
            self.collect_hp_types(&name);
            if self.hp_types.is_empty() {
                continue;
            }
            let mut best: Option<(usize, i32)> = None;
            for (row, &(row_type, _)) in HP_TYPE_CAPTIONS.iter().enumerate() {
                if self.hp_types.contains(&row_type) && row_type > best.map_or(0, |b| b.1) {
                    best = Some((row, row_type));
                }
            }
            let Some((row, best_type)) = best else {
                continue;
            };
            collected.push((
                row,
                HardpointListEntry {
                    ids: HP_TYPE_CAPTIONS[row].1,
                    name,
                    group: hp_type_group(best_type),
                    class: hp_type_class(best_type),
                },
            ));
        }
        // The reference bubble-sorts an index list by row and then name,
        // each descending, and stores it from the back: a stable ascending
        // order, entries equal in both keeping the model's order reversed.
        let mut order: Vec<usize> = (0..collected.len()).collect();
        let last = order.len().saturating_sub(1);
        loop {
            if last == 0 {
                break;
            }
            let mut sorted = true;
            for i in 0..last {
                let (left_row, left) = &collected[order[i]];
                let (right_row, right) = &collected[order[i + 1]];
                let swap = left_row < right_row
                    || (left_row == right_row && stricmp(&left.name, &right.name).is_lt());
                if swap {
                    order.swap(i, i + 1);
                    sorted = false;
                }
            }
            if sorted {
                break;
            }
        }
        self.list = order
            .into_iter()
            .rev()
            .map(|i| collected[i].1.clone())
            .collect();
    }

    /// The hardpoint list (`GetHardpointListCount`, `GetHardpointListEntry`).
    #[must_use]
    pub fn list(&self) -> &[HardpointListEntry] {
        &self.list
    }

    /// `FindHardpointForGood(good, first_match)` for the good's mount
    /// (good 0 asks for nothing and is the caller's).
    ///
    /// The legal entries are walked in order. One whose type is the
    /// good's hp class ends the walk at its first hardpoint the model has:
    /// any with `first_match`, else the first free one. A gun's or a
    /// shield generator's entries are also those of a type it mounts on;
    /// a gun's free hardpoints are all gathered, and the one the hardpoint
    /// list shows first wins.
    #[must_use]
    pub fn find_for_good(&self, mount: &GoodMount, first_match: bool) -> Option<&[u8]> {
        let names_type = |types: &Option<Vec<i32>>, t: i32| {
            types.as_ref().is_some_and(|types| types.contains(&t))
        };
        let mut names: Vec<&[u8]> = Vec::new();
        for (entry_type, hardpoints) in &self.legal {
            let t = *entry_type;
            let weapon = names_type(&mount.weapon_types, t);
            let shield = names_type(&mount.shield_types, t);
            if t != mount.hp_class && !weapon && !shield {
                continue;
            }
            for legal in hardpoints {
                for (name, attached) in &self.summary {
                    if !eq_ignore_case(name, legal) {
                        continue;
                    }
                    if first_match {
                        return Some(name);
                    }
                    if *attached {
                        continue;
                    }
                    if !weapon {
                        return Some(name);
                    }
                    names.push(name);
                }
            }
            if !weapon && !shield {
                break;
            }
        }
        match names.len() {
            0 => None,
            1 => Some(names[0]),
            _ => {
                let mut best = 0;
                let mut best_rank = 9999;
                for (i, name) in names.iter().enumerate() {
                    if let Some(rank) = self.list.iter().position(|e| eq_ignore_case(&e.name, name))
                        && rank < best_rank
                    {
                        best_rank = rank;
                        best = i;
                    }
                }
                Some(names[best])
            }
        }
    }
}

#[cfg(test)]
mod tests;
