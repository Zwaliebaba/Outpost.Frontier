use super::*;

fn group(id: u16, health: f32) -> RepairGroup {
    RepairGroup {
        id,
        health,
        name_ids: 0x5000 + i32::from(id),
        hit_points: 200.0,
    }
}

fn equipment(id: u16, health: f32, hp_class: i32) -> RepairEquipment {
    RepairEquipment {
        id,
        health,
        count: 1,
        hp_class,
        ids_name: Some(0x6000 + i32::from(id)),
        price: 1000,
        icon_mesh: None,
        icon_material: None,
    }
}

#[test]
fn an_undamaged_player_lists_nothing() {
    let input = RepairInput {
        ship_hit_points: Some(1000.0),
        repair_scale: 0.33,
        collision_groups: vec![group(1, 1.0)],
        equipment: vec![equipment(3, 1.0, 0)],
        ..RepairInput::default()
    };
    assert!(repair_list(&input).is_empty());
    assert!(!player_needs_repair(&input));
}

#[test]
fn the_hull_groups_and_equipment_are_priced_as_the_reference() {
    let input = RepairInput {
        health: 0.5,
        ship_hit_points: Some(1000.0),
        repair_scale: 0.33,
        collision_groups: vec![group(1, 0.75), group(2, 1.0)],
        equipment: vec![equipment(3, 0.5, 0), equipment(4, 0.5, 1)],
        ..RepairInput::default()
    };
    let items = repair_list(&input);
    let summary: Vec<_> = items
        .iter()
        .map(|i| (i.kind, i.id, i.name_ids, i.cost, i.health_percent))
        .collect();
    assert_eq!(
        summary,
        [
            (RepairKind::Hull, 0, IDS_HULL, 165, 50),
            (RepairKind::CollisionGroup, 1, 0x5001, 16, 75),
            // 30% of 1000 is 300; half of that.
            (RepairKind::Equipment, 3, 0x6003, 150, 50),
        ]
    );
    assert!(items.iter().all(|i| i.selected));
    assert!(player_needs_repair(&input));
}

#[test]
fn a_damaged_hull_without_a_ship_costs_one() {
    let input = RepairInput {
        health: 0.9,
        collision_groups: vec![group(1, 0.5)],
        ..RepairInput::default()
    };
    let items = repair_list(&input);
    assert_eq!(items[0].cost, 1);
    assert_eq!(items[1].name_ids, IDS_COLLISION_GROUP);
    assert_eq!(items[1].cost, 1);
}

#[test]
fn grouped_numbers_take_commas_and_zero_padding() {
    let ui = Ui::new(neuron_client::ui::widescreen::Surface::new(640, 480));
    let text = |v| String::from_utf16(&format_grouped_number(&ui, v, 0)).unwrap();
    assert_eq!(text(0), "0");
    assert_eq!(text(500), "500");
    assert_eq!(text(1_005), "1,005");
    assert_eq!(text(12_000_042), "12,000,042");
    assert_eq!(text(-5), "");
}
