use std::collections::BTreeMap;

use game_sim::data::archetype::eq_obj::{LegalHps, Ship};
use game_sim::data::archetype::equipment::{Equipment, EquipmentKind};
use game_sim::data::string_cache::StringCache;

use super::*;

/// A ship whose legal entries are `(type, hardpoints)`, and its strings.
fn ship(entries: &[(u32, &[&[u8]])]) -> (Ship, StringCache) {
    let mut strings = StringCache::new();
    let mut ship = Ship::new(&mut strings);
    for &(hp_type, names) in entries {
        let hardpoints = names.iter().map(|n| strings.alloc(n, false)).collect();
        ship.legal_hps.push(LegalHps {
            hp_type,
            hardpoints,
        });
    }
    (ship, strings)
}

fn summary(names: &[(&[u8], bool)]) -> Vec<(Vec<u8>, bool)> {
    names.iter().map(|&(n, a)| (n.to_vec(), a)).collect()
}

/// The view of `ship` whose model has the hardpoints `summary`.
fn make_view(
    ship: Option<&Ship>,
    strings: &StringCache,
    summary: Vec<(Vec<u8>, bool)>,
) -> ShipHardpoints {
    let legal = ship
        .map(|s| legal_hardpoints(s, strings))
        .unwrap_or_default();
    let names: Vec<Vec<u8>> = summary.iter().map(|(n, _)| n.clone()).collect();
    let mut view = ShipHardpoints::new(legal, &names);
    view.load_equipment(
        summary
            .iter()
            .filter(|(_, a)| *a)
            .map(|(n, _)| n.as_slice()),
    );
    view
}

/// A gun firing munition 2 of hp type `munition_hp`, mounting on
/// `types` (none: the default table), and the equipment map.
fn make_gun(munition_hp: u32, types: &[u32]) -> (Equipment, BTreeMap<u32, Equipment>) {
    let mut munition = Equipment::new(0x1F);
    if let EquipmentKind::Munition(m) = &mut munition.kind {
        m.hp_type = munition_hp;
    }
    let mut gun = Equipment::new(0x11);
    if let EquipmentKind::Gun(g) = &mut gun.kind {
        g.launcher.projectile_archetype = 2;
        g.hp_gun_types = types.to_vec();
    }
    let all = BTreeMap::from([(1, gun.clone()), (2, munition)]);
    (gun, all)
}

#[test]
fn groups_and_classes_follow_the_switch_tables() {
    assert_eq!(hp_type_group(3), 2);
    assert_eq!(hp_type_group(4), 0);
    assert_eq!(hp_type_group(5), 1);
    assert_eq!(hp_type_group(9), 1);
    assert_eq!(hp_type_group(0xd), 0);
    assert_eq!(hp_type_group(0xe), 2);
    assert_eq!(hp_type_group(0x24), 0);
    assert_eq!(hp_type_group(0x25), 1);
    assert_eq!(hp_type_group(0x42), 1);
    assert_eq!(hp_type_group(0x43), 2);
    assert_eq!(hp_type_class(0xa), 1);
    assert_eq!(hp_type_class(0x23), 2);
    assert_eq!(hp_type_class(0x1c), 4);
    assert_eq!(hp_type_class(0x30), 7);
    assert_eq!(hp_type_class(0x0f), 0);
}

#[test]
fn collect_hp_types_lists_every_entry_naming_the_hardpoint() {
    let (ship, strings) = ship(&[
        (0x0f, &[b"HpWeapon01", b"HpWeapon02"]),
        (0x10, &[b"HpWeapon01"]),
        (0x06, &[b"HpShield01"]),
    ]);
    let mut view = make_view(Some(&ship), &strings, Vec::new());
    view.collect_hp_types(b"hpweapon01");
    assert_eq!(view.hp_types(), &[0x0f, 0x10]);
    assert!(view.has_hp_type_group(0));
    assert!(!view.has_hp_type_group(1));
    view.collect_hp_types(b"HpShield01");
    assert_eq!(view.hp_types(), &[0x06]);
    assert!(view.has_hp_type_group(1));
    let mut none = make_view(None, &strings, Vec::new());
    none.collect_hp_types(b"HpWeapon01");
    assert!(none.hp_types().is_empty());
}

#[test]
fn the_list_takes_the_highest_captioned_type_ordered_by_row_then_name() {
    let (ship, strings) = ship(&[
        (0x0f, &[b"HpWeapon02", b"HpWeapon01", b"HpWeapon03"]),
        (0x10, &[b"HpWeapon03"]),
        (0x06, &[b"HpShield01"]),
        (0x03, &[b"HpCargo"]),
    ]);
    let model = summary(&[
        (b"HpWeapon02", false),
        (b"HpShield01", false),
        (b"HpCargo", false),
        (b"HpWeapon03", false),
        (b"HpWeapon01", false),
        (b"HpUnlisted", false),
    ]);
    let mut view = make_view(Some(&ship), &strings, model);
    view.build_list();
    let rows: Vec<(&[u8], u32, i32, i32)> = view
        .list()
        .iter()
        .map(|e| (e.name.as_slice(), e.ids, e.group, e.class))
        .collect();
    assert_eq!(
        rows,
        vec![
            (&b"HpWeapon01"[..], 1525, 0, 0),
            (&b"HpWeapon02"[..], 1525, 0, 0),
            (&b"HpWeapon03"[..], 1526, 0, 0),
            (&b"HpShield01"[..], 1517, 1, 6),
        ]
    );
}

#[test]
fn a_gun_takes_the_free_hardpoint_the_list_shows_first() {
    let (ship, strings) = ship(&[
        (0x0f, &[b"HpWeapon02", b"HpWeapon01"]),
        (0x10, &[b"HpWeapon03"]),
    ]);
    let model = summary(&[
        (b"HpWeapon03", false),
        (b"HpWeapon02", false),
        (b"HpWeapon01", true),
    ]);
    let mut view = make_view(Some(&ship), &strings, model);
    view.build_list();
    let (gun, all) = make_gun(4, &[0x0f, 0x10]);
    // HpWeapon01 holds an item; of HpWeapon02 and HpWeapon03 the list
    // shows HpWeapon02 first (row 0 before row 1).
    assert_eq!(
        view.find_for_good(&GoodMount::of(Some(&gun), &all), false),
        Some(&b"HpWeapon02"[..])
    );
    // The first match is the first legal hardpoint the model has.
    assert_eq!(
        view.find_for_good(&GoodMount::of(Some(&gun), &all), true),
        Some(&b"HpWeapon02"[..])
    );
    // A gun that mounts on type 0x10 only.
    let (gun, all) = make_gun(4, &[0x10]);
    assert_eq!(
        view.find_for_good(&GoodMount::of(Some(&gun), &all), false),
        Some(&b"HpWeapon03"[..])
    );
    // The default table takes both.
    let (gun, all) = make_gun(4, &[]);
    assert_eq!(
        view.find_for_good(&GoodMount::of(Some(&gun), &all), false),
        Some(&b"HpWeapon02"[..])
    );
}

#[test]
fn a_class_match_ends_the_walk_at_its_first_free_hardpoint() {
    let (ship, strings) = ship(&[(0x0b, &[b"HpMine01", b"HpMine02"]), (0x0b, &[b"HpMine03"])]);
    let mut dropper = Equipment::new(0x12);
    let all = BTreeMap::new();
    let full = summary(&[
        (b"HpMine01", true),
        (b"HpMine02", true),
        (b"HpMine03", false),
    ]);
    let view = make_view(Some(&ship), &strings, full);
    // The first entry of the type ends the walk though its hardpoints are
    // taken.
    assert_eq!(
        view.find_for_good(&GoodMount::of(Some(&dropper), &all), false),
        None
    );
    assert_eq!(
        view.find_for_good(&GoodMount::of(Some(&dropper), &all), true),
        Some(&b"HpMine01"[..])
    );
    let free = summary(&[(b"HpMine01", true), (b"HpMine02", false)]);
    let view = make_view(Some(&ship), &strings, free);
    assert_eq!(
        view.find_for_good(&GoodMount::of(Some(&dropper), &all), false),
        Some(&b"HpMine02"[..])
    );
    // A commodity (hp type 1) has no entry.
    dropper = Equipment::new(0xA);
    assert_eq!(
        view.find_for_good(&GoodMount::of(Some(&dropper), &all), true),
        None
    );
    assert_eq!(view.find_for_good(&GoodMount::of(None, &all), true), None);
}

#[test]
fn a_shield_generator_walks_every_type_it_mounts_on() {
    let (ship, strings) = ship(&[(0x05, &[b"HpShield01"]), (0x26, &[b"HpShield02"])]);
    let mut generator = Equipment::new(0xE);
    if let EquipmentKind::ShieldGenerator(g) = &mut generator.kind {
        g.hp_type = 6;
        g.hp_shield_types = vec![0x26];
    }
    let all = BTreeMap::new();
    let model = summary(&[(b"HpShield01", false), (b"HpShield02", false)]);
    let view = make_view(Some(&ship), &strings, model);
    // Its class (6) names no entry; the type it mounts on (0x26) does, and
    // a shield's first free hardpoint is the answer.
    assert_eq!(
        view.find_for_good(&GoodMount::of(Some(&generator), &all), false),
        Some(&b"HpShield02"[..])
    );
}
