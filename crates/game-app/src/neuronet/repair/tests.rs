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

#[test]
fn the_players_state_needs_repair_unless_only_hp_class_one_items_are_damaged() {
    use game_sim::data::archetype::equipment::Equipment;
    use game_sim::protocol::records::{CollisionGroup, EquipRecord};

    // An engine is internal (hp class 2); a gun without a projectile has
    // hp type 0, class 1, which is never repaired.
    let all = BTreeMap::from([(10, Equipment::new(0xC)), (11, Equipment::new(0x11))]);
    assert_eq!(equipment_hp_class(10, &all), 2);
    assert_eq!(equipment_hp_class(11, &all), 1);
    assert_eq!(equipment_hp_class(12, &all), 0);
    let item = |arch_id, health| EquipRecord {
        arch_id,
        health,
        count: 1,
        ..EquipRecord::default()
    };
    let whole = [CollisionGroup { id: 1, health: 1.0 }];
    assert!(!player_state_needs_repair(
        1.0,
        &whole,
        &[item(10, 1.0)],
        &all
    ));
    assert!(!player_state_needs_repair(
        1.0,
        &whole,
        &[item(11, 0.5)],
        &all
    ));
    assert!(player_state_needs_repair(
        1.0,
        &whole,
        &[item(10, 0.5)],
        &all
    ));
    // An unknown archetype is class 0, repaired.
    assert!(player_state_needs_repair(
        1.0,
        &whole,
        &[item(12, 0.5)],
        &all
    ));
    assert!(player_state_needs_repair(0.5, &whole, &[], &all));
    let dented = [CollisionGroup { id: 1, health: 0.9 }];
    assert!(player_state_needs_repair(1.0, &dented, &[], &all));
}

/// The cancel button and property 0x4e take the window apart (the
/// navigation bar's close is the cancel button's alone, and with no bar
/// open it finds nothing).
#[test]
fn the_cancel_button_and_property_0x4e_close_the_window() {
    let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
    register(&mut ui.factory);
    let id = open(&mut ui).expect("the window");
    let cancel = ui
        .widget::<NnRepair>(id)
        .and_then(|w| w.cancel_button)
        .expect("the cancel button");
    let ok = ui.widget::<NnRepair>(id).and_then(|w| w.ok_button);
    // The OK button leaves the window open.
    if let Some(ok) = ok {
        ui.property(
            id,
            Property::FromChild {
                msg: 0x26,
                from: ok,
                value: 0,
            },
        );
        assert!(ui.contains(id));
    }
    ui.property(
        id,
        Property::FromChild {
            msg: 0x26,
            from: cancel,
            value: 0,
        },
    );
    assert!(!ui.contains(id), "cancelled");
    assert!(!ui.contains(cancel), "with its children");

    let id = open(&mut ui).expect("the window again");
    ui.property(id, Property::Other(0x4e, 0, 0));
    assert!(!ui.contains(id), "closed from outside");
}

/// The OK button pays for the checked rows and asks for their repair (the
/// hull, the group and the item by id) with the "repair_complete" voice;
/// more than the credits asks only for the voice.
#[test]
fn the_ok_button_orders_the_checked_repairs() {
    let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
    register(&mut ui.factory);
    let id = open(&mut ui).expect("the window");
    let input = RepairInput {
        credits: 10_000,
        health: 0.5,
        ship_hit_points: Some(1000.0),
        repair_scale: 0.33,
        collision_groups: vec![group(3, 0.5)],
        equipment: vec![equipment(7, 0.5, 4)],
        ..RepairInput::default()
    };
    set_input(&mut ui, id, input.clone());
    ui.update_all(1.0 / 30.0);
    let (ok, total) = {
        let w = ui.widget::<NnRepair>(id).unwrap();
        (w.ok_button.expect("the OK button"), w.selected_total())
    };
    let click = |ui: &mut Ui| {
        ui.property(
            id,
            Property::FromChild {
                msg: 0x26,
                from: ok,
                value: 0,
            },
        );
        let mut asked = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<crate::client::ClientRequest>() {
                asked.push(*r);
            }
        });
        asked
    };
    let voice =
        crate::client::ClientRequest::NnVoice(neuron_core::id::create_id(b"repair_complete"));
    assert_eq!(
        click(&mut ui),
        [
            crate::client::ClientRequest::Repair(RepairOrder {
                total,
                hull: true,
                groups: vec![3],
                equipment: vec![7],
            }),
            voice.clone(),
        ]
    );
    set_input(
        &mut ui,
        id,
        RepairInput {
            credits: total - 1,
            ..input
        },
    );
    ui.update_all(1.0 / 30.0);
    assert_eq!(click(&mut ui), [voice]);
}

/// `DoRepair`'s calls: the total paid, the hull, then each list with the
/// ordered ids at full health; an untouched list is not sent.
#[test]
fn the_repair_order_becomes_the_server_calls() {
    use game_sim::protocol::ClientMessage;
    use game_sim::protocol::to_server::{ReqChangeCash, ReqEquipment, ReqHullStatus};
    let groups = vec![CollisionGroup { id: 3, health: 0.5 }];
    let records = vec![
        EquipRecord {
            id: 7,
            health: 0.25,
            ..EquipRecord::default()
        },
        EquipRecord {
            id: 8,
            health: 0.5,
            ..EquipRecord::default()
        },
    ];
    let order = RepairOrder {
        total: 120,
        hull: true,
        groups: Vec::new(),
        equipment: vec![7],
    };
    let mut fixed = records.clone();
    fixed[0].health = 1.0;
    assert_eq!(
        repair_messages(&order, &groups, &records),
        [
            ClientMessage::ReqChangeCash(ReqChangeCash { value: -120 }),
            ClientMessage::ReqHullStatus(ReqHullStatus { value: 1.0 }),
            ClientMessage::ReqEquipment(ReqEquipment { records: fixed }),
        ]
    );
}

/// Out of a base the window takes itself apart at its update.
#[test]
fn out_of_a_base_the_window_closes() {
    let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
    register(&mut ui.factory);
    let id = open(&mut ui).expect("the window");
    ui.update_all(1.0 / 30.0);
    assert!(ui.contains(id), "docked by default");
    refresh_input(
        &mut ui,
        &RepairInput {
            docked: false,
            ..RepairInput::default()
        },
    );
    ui.update_all(1.0 / 30.0);
    assert!(!ui.contains(id));
}
