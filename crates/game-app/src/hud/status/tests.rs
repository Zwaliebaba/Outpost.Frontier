use neuron_client::ui::tree::{ACTIVE, VISIBLE};
use neuron_client::ui::widescreen::Surface;

use super::*;

fn panel() -> (Ui, NodeId) {
    let mut ui = Ui::new(Surface::new(1024, 768));
    let item = create(&mut IniReader::new(), &mut ui).expect("the element");
    assert_eq!(item.name(), b"Test_Status");
    (ui, item.window().expect("a window"))
}

fn child(ui: &Ui, id: NodeId, name: &str) -> NodeId {
    ui.children(id)
        .into_iter()
        .find(|&c| ui.node(c).unwrap().name() == name.as_bytes())
        .unwrap_or_else(|| panic!("{name}"))
}

fn shown(ui: &Ui, id: NodeId) -> bool {
    ui.node(id).unwrap().flags & (ACTIVE | VISIBLE) == ACTIVE | VISIBLE
}

fn launcher(sub_id: u16, hardpoint: &[u8], ammo_count: i32) -> StatusLauncher {
    StatusLauncher {
        sub_id,
        hardpoint: hardpoint.to_vec(),
        ids_name: 0,
        ammo_count,
        active: true,
    }
}

fn fighter() -> StatusShip {
    let legal = |hp_type, names: &[&[u8]]| StatusLegalHps {
        hp_type,
        hardpoints: names.iter().map(|n| n.to_vec()).collect(),
    };
    StatusShip {
        // The countermeasure dropper first: the rows put it last.
        launchers: vec![
            launcher(3, b"HpCM01", 20),
            launcher(2, b"HpWeapon02", -1),
            launcher(1, b"HpWeapon01", -1),
        ],
        legal_hps: Some(vec![
            legal(0x1a, &[b"HpWeapon01", b"HpWeapon02"]),
            legal(0x19, &[b"HpWeapon01", b"HpWeapon02"]),
            legal(0xb, &[b"HpCM01"]),
        ]),
        ..StatusShip::default()
    }
}

#[test]
fn create_makes_the_panels_children_in_order_and_minimized() {
    let (ui, id) = panel();
    let names: Vec<String> = ui
        .children(id)
        .iter()
        .map(|&c| String::from_utf8_lossy(ui.node(c).unwrap().name()).into_owned())
        .collect();
    let mut expected: Vec<String> = ["StatusBackground", "StatusMinimizedFrame", "HudStatusOpen"]
        .map(String::from)
        .to_vec();
    for i in 0..10 {
        expected.push(format!("WeaponNumberText{i}"));
        expected.push(format!("WeaponText{i}"));
        expected.push(format!("AmmoText{i}"));
    }
    expected.extend(
        [
            "StatusCloseButton",
            "HudRepairButton",
            "RepairCountText",
            "UseBatteryButton",
            "BatteryCountText",
            "WeaponListScroll",
            "SpecialModeText",
            "SpecialModeTextCancel",
            "LootButton",
        ]
        .map(String::from),
    );
    assert_eq!(names, expected);
    let node = ui.node(id).unwrap();
    assert_eq!(node.name(), b"HUD_Status");
    let c = ui.win_control(id).unwrap();
    assert_eq!(c.half_extents, Vector::new(0.105, 0.02, 0.0));
    assert_eq!(c.offset, Vector::new(0.0, 0.0, -1.0));
    assert!(!shown(&ui, child(&ui, id, "StatusBackground")));
    assert!(!shown(&ui, child(&ui, id, "WeaponText0")));
    assert!(shown(&ui, child(&ui, id, "StatusMinimizedFrame")));
    assert!(!shown(&ui, child(&ui, id, "LootButton")));
}

#[test]
fn the_rows_number_column_steps_down_from_minus_0_199() {
    assert_eq!(row_y(0), (-0.199, -0.199));
    let (number, row) = row_y(1);
    assert_eq!(number.to_bits(), 0xbe5e_3540);
    assert_eq!(row.to_bits(), 0xbe5e_353f);
}

#[test]
fn the_weapon_list_is_ordered_by_row_then_hardpoint() {
    let ship = fighter();
    let mut cache = Vec::new();
    let rows = rebuild_weapon_list(&mut cache, Some(&ship));
    let order: Vec<&[u8]> = rows.iter().map(|w| &w.hardpoint[..]).collect();
    assert_eq!(order, [&b"HpWeapon01"[..], b"HpWeapon02", b"HpCM01"]);
    // hp_gun_special_2 (0x1a) is row 12, the countermeasure dropper's 0xb
    // row 24.
    assert_eq!(rows[0].sort_key, 12);
    assert_eq!(rows[2].sort_key, 24);
    assert_eq!(cache.len(), 3);
    assert_eq!(find_hardpoint_row(&mut cache, None, b"HpCM01"), 24);
    assert_eq!(find_hardpoint_row(&mut cache, None, b"HpMine01"), 0);
}

#[test]
fn an_open_session_flag_opens_the_panel_and_fills_the_rows() {
    let (mut ui, id) = panel();
    ui.frame_time = 1.0 / 30.0;
    set_input(
        &mut ui,
        id,
        StatusInput {
            ship: Some(fighter()),
            view_object: true,
            target: true,
            session_flags: 3,
            repair_count: Some(10),
            battery_count: Some(1234),
            ..StatusInput::default()
        },
    );
    for _ in 0..30 {
        ui.update_node(id);
    }
    let w = ui.widget::<HudStatus>(id).unwrap();
    assert!(w.state.expanded);
    assert_eq!(w.state.session_flag_2, Some(true));
    let c = ui.win_control(id).unwrap();
    assert_eq!(c.half_extents, Vector::new(0.131, 0.117, 0.0));
    assert_eq!(c.hit_offset, Vector::new(0.376, -0.267, 0.0));
    for i in 0..3 {
        assert!(shown(&ui, child(&ui, id, &format!("WeaponText{i}"))));
        assert!(shown(&ui, child(&ui, id, &format!("WeaponNumberText{i}"))));
    }
    assert!(!shown(&ui, child(&ui, id, "AmmoText0")));
    assert!(shown(&ui, child(&ui, id, "AmmoText2")));
    for i in 3..10 {
        assert!(!shown(&ui, child(&ui, id, &format!("WeaponText{i}"))));
    }
    assert!(!shown(&ui, child(&ui, id, "WeaponListScroll")));
    assert!(!shown(&ui, child(&ui, id, "HudStatusOpen")));
    assert!(!shown(&ui, child(&ui, id, "StatusMinimizedFrame")));
    assert!(shown(&ui, child(&ui, id, "StatusBackground")));
    let frame = child(&ui, id, "StatusMinimizedFrame");
    assert_eq!(
        ui.win_control(frame).unwrap().offset,
        Vector::new(0.4101, -0.4, -1.0)
    );
    let battery = child(&ui, id, "BatteryCountText");
    let text = ui
        .widget::<TextControlWidget>(battery)
        .unwrap()
        .text
        .text
        .text();
    assert_eq!(text.map(String::from_utf16_lossy), Some("999".to_owned()));
}

#[test]
fn the_key_name_goes_into_the_first_string_argument() {
    let line = format_key(&wide("PRESS %s TO RETURN 100%%"), &wide("F"));
    assert_eq!(String::from_utf16_lossy(&line), "PRESS F TO RETURN 100%");
}

#[test]
fn the_panel_commands_toggle_it_and_switch_the_weapon_list() {
    let (mut ui, id) = panel();
    let in_flight = crate::hud::EventGates {
        mouse_pick_blocked: false,
        player_ship: true,
        key_down: true,
        wheel: 0,
        strafe_held: [false; 4],
    };
    let on_event = |ui: &mut Ui, msg: u32, gates| {
        ui.with_widget(id, false, |w, ui| {
            w.as_any_mut()
                .downcast_mut::<HudStatus>()
                .is_some_and(|s| s.on_event(ui, id, msg, gates))
        })
    };
    assert!(!on_event(&mut ui, 0x5e, crate::hud::EventGates::default()));
    assert!(!ui.widget::<HudStatus>(id).unwrap().state.mover.active);
    // USER_STATUS: the minimized panel starts opening.
    assert!(on_event(&mut ui, 0x5e, in_flight));
    assert!(ui.widget::<HudStatus>(id).unwrap().state.mover.active);
    // USER_SWITCH_TO_PLAYER_SHIP: the weapon list off, session flag 4
    // cleared; USER_SWITCH_TO_WEAPON_LIST the other way.
    assert!(on_event(&mut ui, 0x56, in_flight));
    let s = ui.widget::<HudStatus>(id).unwrap();
    assert_eq!((s.state.rows_on, s.input.session_flags & 4), (0, 0));
    assert!(on_event(&mut ui, 0x57, in_flight));
    let s = ui.widget::<HudStatus>(id).unwrap();
    assert_eq!((s.state.rows_on, s.input.session_flags & 4), (1, 4));
}

#[test]
fn the_ship_commands_wait_for_the_client() {
    let (mut ui, id) = panel();
    let gates = |blocked: bool, down: bool| crate::hud::EventGates {
        mouse_pick_blocked: blocked,
        player_ship: true,
        key_down: down,
        wheel: 0,
        strafe_held: [false; 4],
    };
    let on_event = |ui: &mut Ui, msg: u32, gates| {
        ui.with_widget(id, false, |w, ui| {
            w.as_any_mut()
                .downcast_mut::<HudStatus>()
                .is_some_and(|s| s.on_event(ui, id, msg, gates))
        })
    };
    let take =
        |ui: &mut Ui| std::mem::take(&mut ui.widget_mut::<HudStatus>(id).unwrap().state.pending);
    assert!(on_event(&mut ui, 0x3c, gates(false, true)));
    assert!(on_event(&mut ui, 0x3b, gates(false, true)));
    // Auto-level starts on, auto-avoidance off.
    assert!(on_event(&mut ui, 0x3e, gates(false, true)));
    assert!(on_event(&mut ui, 0x3d, gates(false, true)));
    assert!(on_event(&mut ui, 0x3d, gates(false, true)));
    assert_eq!(
        take(&mut ui),
        [
            ShipCommand::Afterburner(true),
            ShipCommand::Afterburner(false),
            ShipCommand::ToggleAutoLevel,
            ShipCommand::ToggleAutoAvoidance,
            ShipCommand::ToggleAutoAvoidance,
        ]
    );
    // While the pick is blocked only the afterburner key's release acts.
    assert!(!on_event(&mut ui, 0x3a, gates(true, true)));
    assert!(!on_event(&mut ui, 0x3e, gates(true, true)));
    assert!(take(&mut ui).is_empty());
    assert!(!on_event(&mut ui, 0x3a, gates(true, false)));
    assert_eq!(take(&mut ui), [ShipCommand::Afterburner(false)]);
}

#[test]
fn the_weapon_group_and_launcher_commands_wait_for_the_client() {
    let (mut ui, id) = panel();
    let gates = crate::hud::EventGates {
        mouse_pick_blocked: false,
        player_ship: true,
        key_down: true,
        wheel: 0,
        strafe_held: [false; 4],
    };
    let on_event = |ui: &mut Ui, msg: u32| {
        ui.with_widget(id, false, |w, ui| {
            w.as_any_mut()
                .downcast_mut::<HudStatus>()
                .is_some_and(|s| s.on_event(ui, id, msg, gates))
        })
    };
    ui.widget_mut::<HudStatus>(id).unwrap().state.weapons = vec![
        StatusWeapon {
            sub_id: 11,
            ..StatusWeapon::default()
        },
        StatusWeapon {
            sub_id: 12,
            ..StatusWeapon::default()
        },
    ];
    assert!(on_event(&mut ui, 0x93));
    // A row past the list is taken and does nothing.
    assert!(on_event(&mut ui, 0x97 + 5));
    assert!(on_event(&mut ui, 0x98));
    let s = ui.widget_mut::<HudStatus>(id).unwrap();
    assert_eq!(s.state.active_weapon_group, 2);
    assert_eq!(
        std::mem::take(&mut s.state.pending),
        [ShipCommand::SelectGroup(2), ShipCommand::ToggleLauncher(12)]
    );
}

#[test]
fn the_loot_and_fire_commands_wait_for_the_client() {
    let (mut ui, id) = panel();
    let gates = crate::hud::EventGates {
        mouse_pick_blocked: false,
        player_ship: true,
        key_down: true,
        wheel: 0,
        strafe_held: [false; 4],
    };
    let on_event = |ui: &mut Ui, msg: u32, gates| {
        ui.with_widget(id, false, |w, ui| {
            w.as_any_mut()
                .downcast_mut::<HudStatus>()
                .is_some_and(|s| s.on_event(ui, id, msg, gates))
        })
    };
    ui.widget_mut::<HudStatus>(id).unwrap().state.weapons = vec![
        StatusWeapon {
            sub_id: 11,
            ..StatusWeapon::default()
        },
        StatusWeapon {
            sub_id: 12,
            ..StatusWeapon::default()
        },
    ];
    // Without a player ship nothing is taken.
    assert!(!on_event(&mut ui, 0x6f, crate::hud::EventGates::default()));
    assert!(!on_event(&mut ui, 0xa1, crate::hud::EventGates::default()));
    assert!(on_event(&mut ui, 0x6f, gates));
    // A launcher alone; a row past the list is taken and does nothing.
    assert!(on_event(&mut ui, 0xa2, gates));
    assert!(on_event(&mut ui, 0xa1 + 5, gates));
    // Group 1 (0xab) is the active group 0: every active launcher; group 2
    // its list. Then group 2 selected makes 0xac fire all.
    assert!(on_event(&mut ui, 0xab, gates));
    assert!(on_event(&mut ui, 0xac, gates));
    assert!(on_event(&mut ui, 0x92, gates));
    assert!(on_event(&mut ui, 0xac, gates));
    assert!(on_event(&mut ui, 0xab, gates));
    // The seekers and the droppers.
    for msg in [0xbc, 0xc0, 0xc1, 0xbd, 0xbe] {
        assert!(on_event(&mut ui, msg, gates));
    }
    let s = ui.widget_mut::<HudStatus>(id).unwrap();
    assert_eq!(
        std::mem::take(&mut s.state.pending),
        [
            ShipCommand::TractorAllLoot,
            ShipCommand::FireLauncher(12),
            ShipCommand::FireGroup {
                group: 0,
                all: true
            },
            ShipCommand::FireGroup {
                group: 1,
                all: false
            },
            ShipCommand::SelectGroup(1),
            ShipCommand::FireGroup {
                group: 1,
                all: true
            },
            ShipCommand::FireGroup {
                group: 0,
                all: false
            },
            ShipCommand::FireSeekers(crate::hud::fire::SEEKER_MISSILES),
            ShipCommand::FireSeekers(crate::hud::fire::SEEKER_TORPEDOES),
            ShipCommand::FireSeekers(crate::hud::fire::SEEKER_CRUISE_DISRUPTORS),
            ShipCommand::FireDroppers(true),
            ShipCommand::FireDroppers(false),
        ]
    );
    // The store keys are taken (the client stores the group).
    assert!(on_event(&mut ui, 0xb1, gates));
    assert_eq!(
        std::mem::take(&mut ui.widget_mut::<HudStatus>(id).unwrap().state.pending),
        [ShipCommand::StoreGroup(0)]
    );
    // The steering keys post the ship's command, the turret's in the turret
    // view, nothing in the rear view; each with the key's record kept.
    let posted = |ui: &mut Ui| {
        let mut out = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(p) = r.downcast::<neuron_client::ui::tree::PostedCommand>() {
                out.push((p.command, p.skip_mods));
            }
        });
        out
    };
    let _ = posted(&mut ui);
    for msg in 0xb7..=0xba {
        assert!(on_event(&mut ui, msg, gates));
    }
    assert_eq!(
        posted(&mut ui),
        [(0x2c, true), (0x2d, true), (0x2a, true), (0x2b, true)]
    );
    ui.widget_mut::<HudStatus>(id).unwrap().state.turret_view = true;
    assert!(on_event(&mut ui, 0xb9, gates));
    assert_eq!(posted(&mut ui), [(0x34, true)]);
    ui.widget_mut::<HudStatus>(id).unwrap().state.rear_view = true;
    assert!(on_event(&mut ui, 0xb7, gates));
    assert!(posted(&mut ui).is_empty());
}

#[test]
fn the_open_and_the_weapon_list_reach_the_clients_session_flags() {
    #[derive(Clone, Default)]
    struct Calls(std::rc::Rc<std::cell::RefCell<Vec<(u32, bool)>>>);
    impl neuron_client::ui::services::UiServices for Calls {
        fn set_game_session_flags(&mut self, mask: u32, set: bool) {
            self.0.borrow_mut().push((mask, set));
        }
    }
    let calls = Calls::default();
    let (mut ui, id) = panel();
    ui.services = Box::new(calls.clone());
    ui.frame_time = 1.0 / 30.0;
    set_input(
        &mut ui,
        id,
        StatusInput {
            ship: Some(fighter()),
            view_object: true,
            target: true,
            session_flags: 3,
            ..StatusInput::default()
        },
    );
    for _ in 0..30 {
        ui.update_node(id);
    }
    assert_eq!(*calls.0.borrow(), vec![(2, true)]);
    let gates = crate::hud::EventGates {
        mouse_pick_blocked: false,
        player_ship: true,
        key_down: true,
        wheel: 0,
        strafe_held: [false; 4],
    };
    for msg in [0x57, 0x56] {
        assert!(ui.with_widget(id, false, |w, ui| {
            w.as_any_mut()
                .downcast_mut::<HudStatus>()
                .is_some_and(|s| s.on_event(ui, id, msg, gates))
        }));
    }
    assert_eq!(*calls.0.borrow(), vec![(2, true), (4, true), (4, false)]);
}

#[test]
fn the_clients_latches_replace_the_panels() {
    let (mut ui, id) = panel();
    let latches = StatusLatches {
        mouse_flight_unlocked: true,
        mouse_flight_hold_reached: false,
    };
    // `update_input` keeps the panel's latches.
    ui.widget_mut::<HudStatus>(id).unwrap().input.latches = latches;
    update_input(&mut ui, id, StatusInput::default());
    assert_eq!(ui.widget::<HudStatus>(id).unwrap().input.latches, latches);
    // The panel's update writes them; the client reads them back.
    set_input(
        &mut ui,
        id,
        StatusInput {
            mouse_flight_hold_reached: true,
            ..StatusInput::default()
        },
    );
    ui.update_node(id);
    let read = ui.widget::<HudStatus>(id).unwrap().input.latches;
    assert_eq!(
        read,
        StatusLatches {
            mouse_flight_unlocked: false,
            mouse_flight_hold_reached: true,
        }
    );
}

/// The panel opened over the fighter, its first-group command taken.
fn open_panel() -> (Ui, NodeId) {
    let (mut ui, id) = panel();
    ui.frame_time = 1.0 / 30.0;
    set_input(
        &mut ui,
        id,
        StatusInput {
            ship: Some(fighter()),
            view_object: true,
            target: true,
            session_flags: 3,
            ..StatusInput::default()
        },
    );
    for _ in 0..30 {
        ui.update_node(id);
    }
    let w = ui.widget_mut::<HudStatus>(id).unwrap();
    assert!(w.state.expanded);
    assert_eq!(
        std::mem::take(&mut w.state.pending),
        [ShipCommand::FirstGroup]
    );
    (ui, id)
}

fn take_pending(ui: &mut Ui, id: NodeId) -> Vec<ShipCommand> {
    std::mem::take(&mut ui.widget_mut::<HudStatus>(id).unwrap().state.pending)
}

#[test]
fn a_rows_click_toggles_its_launcher_from_the_top_row() {
    let (mut ui, id) = open_panel();
    let click = |ui: &mut Ui, name: &str| {
        let from = child(ui, id, name);
        ui.property(
            id,
            Property::FromChild {
                msg: 0x26,
                from,
                value: 0,
            },
        )
    };
    // The rows: HpWeapon01 (1), HpWeapon02 (2), HpCM01 (3).
    assert_eq!(click(&mut ui, "WeaponText1"), 0);
    assert_eq!(click(&mut ui, "AmmoText2"), 0);
    assert_eq!(click(&mut ui, "WeaponNumberText0"), 0);
    assert_eq!(
        take_pending(&mut ui, id),
        [
            ShipCommand::ToggleLauncher(2),
            ShipCommand::ToggleLauncher(3),
            ShipCommand::ToggleLauncher(1),
        ]
    );
    // A row past the list does nothing; the top row is added.
    click(&mut ui, "WeaponText3");
    assert!(take_pending(&mut ui, id).is_empty());
    ui.widget_mut::<HudStatus>(id).unwrap().state.weapon_top_row = 1;
    click(&mut ui, "WeaponText0");
    assert_eq!(take_pending(&mut ui, id), [ShipCommand::ToggleLauncher(2)]);
    // The close button closes the panel and answers 1.
    assert_eq!(click(&mut ui, "StatusCloseButton"), 1);
    assert!(take_pending(&mut ui, id).is_empty());
}

/// A tool tip that counts what it is told.
#[derive(Default)]
struct Tip {
    hides: u32,
    hovers: Vec<neuron_client::ui::services::ToolTipHover>,
}

impl Widget for Tip {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn tooltip_hover(
        &mut self,
        _ui: &mut Ui,
        _id: NodeId,
        hover: &neuron_client::ui::services::ToolTipHover,
    ) {
        self.hovers.push(hover.clone());
    }
    fn tooltip_hide(&mut self, _ui: &mut Ui, _id: NodeId) {
        self.hides += 1;
    }
}

fn with_tip(ui: &mut Ui) -> NodeId {
    let tip = ui.alloc(Some(Box::new(Tip::default())));
    ui.tooltip = Some(tip);
    tip
}

#[test]
fn the_first_buttons_press_on_a_sub_target_toggles_its_launcher() {
    use neuron_client::ui::message::ButtonAction;
    let (mut ui, id) = panel();
    let tip = with_tip(&mut ui);
    let mouse = |ui: &mut Ui, index: u32, action: ButtonAction| {
        ui.with_widget(id, false, |w, ui| {
            w.mouse_event(ui, id, MouseButton { index, action })
        })
    };
    // No sub-target: the tool tip hides, nothing is toggled.
    assert!(mouse(&mut ui, 0, ButtonAction::Down));
    assert!(take_pending(&mut ui, id).is_empty());
    assert_eq!(ui.widget::<Tip>(tip).unwrap().hides, 1);
    ui.widget_mut::<HudStatus>(id).unwrap().state.sub_target_id = 7;
    assert!(mouse(&mut ui, 0, ButtonAction::Down));
    assert!(mouse(&mut ui, 0, ButtonAction::Up));
    assert!(mouse(&mut ui, 0, ButtonAction::DoubleClick));
    // Another button is taken and does nothing.
    assert!(mouse(&mut ui, 1, ButtonAction::Down));
    assert_eq!(take_pending(&mut ui, id), [ShipCommand::ToggleLauncher(7)]);
    assert_eq!(ui.widget::<Tip>(tip).unwrap().hides, 4);
}

#[test]
fn the_sub_target_tool_tip_names_the_picked_part() {
    use neuron_client::ui::services::{HoverKey, ToolTipHover};
    use tool_tip::{SUBOBJ_ID_NONE, SubTargetPick, update_sub_target_tool_tip};
    let mut ui = Ui::new(Surface::new(1024, 768));
    let mut catalog = neuron_core::catalog::TextCatalog::new();
    catalog.add_string(5, wide("Missile")).unwrap();
    let mut catalogs = neuron_core::catalog::TextCatalogs::new();
    catalogs.register(Some(catalog));
    ui.catalogs = Some(std::rc::Rc::new(catalogs));
    let tip = with_tip(&mut ui);
    let pick = |sub_id, ids, count| Some(SubTargetPick { sub_id, ids, count });
    // Blocked, or a pick without a name: none, nothing fed.
    assert_eq!(
        update_sub_target_tool_tip(&mut ui, true, pick(3, 5, 1)),
        SUBOBJ_ID_NONE
    );
    assert_eq!(
        update_sub_target_tool_tip(&mut ui, false, pick(3, 0, 1)),
        SUBOBJ_ID_NONE
    );
    assert_eq!(
        update_sub_target_tool_tip(&mut ui, false, None),
        SUBOBJ_ID_NONE
    );
    assert!(ui.widget::<Tip>(tip).unwrap().hovers.is_empty());
    // One part: its name's id; several: "(count) name".
    assert_eq!(update_sub_target_tool_tip(&mut ui, false, pick(3, 5, 1)), 3);
    assert_eq!(
        update_sub_target_tool_tip(&mut ui, false, pick(4, 5, 12)),
        4
    );
    let hovers = &ui.widget::<Tip>(tip).unwrap().hovers;
    assert_eq!(
        hovers[0],
        ToolTipHover {
            key: HoverKey::Ids(3),
            ids_alt: 5,
            ..ToolTipHover::default()
        }
    );
    assert_eq!(
        hovers[1],
        ToolTipHover {
            key: HoverKey::Ids(4),
            caption: Some(wide("(12) Missile")),
            ..ToolTipHover::default()
        }
    );
}

#[test]
fn the_open_panels_update_picks_no_sub_target() {
    let (mut ui, id) = open_panel();
    let tip = with_tip(&mut ui);
    ui.widget_mut::<HudStatus>(id).unwrap().state.sub_target_id = 7;
    ui.update_node(id);
    // Without the view camera the pick answers nothing.
    let w = ui.widget::<HudStatus>(id).unwrap();
    assert_eq!(w.state.sub_target_id, tool_tip::SUBOBJ_ID_NONE);
    assert!(ui.widget::<Tip>(tip).unwrap().hovers.is_empty());
}

#[test]
fn the_draw_colours_the_rows_by_their_launchers_state() {
    use neuron_client::ui::pulse::palette;
    let (mut ui, id) = open_panel();
    // The second launcher (HpWeapon02, row 1) is off.
    let mut ship = fighter();
    ship.launchers[1].active = false;
    ui.widget_mut::<HudStatus>(id).unwrap().input.ship = Some(ship);
    let colour = |ui: &Ui, name: &str| {
        let t = &ui
            .widget::<TextControlWidget>(child(ui, id, name))
            .unwrap()
            .text;
        t.colour_override.then_some(t.override_colour)
    };
    let mut host = neuron_client::ui::tree::QuadHost::default();
    ui.with_widget(id, (), |w, ui| w.draw(ui, id, &mut host));
    let (green, idle) = (palette::GREEN.to_le_bytes(), palette::IDLE.to_le_bytes());
    for name in ["WeaponNumberText0", "WeaponText0", "AmmoText0"] {
        assert_eq!(colour(&ui, name), Some(green));
    }
    for name in ["WeaponNumberText1", "WeaponText1", "AmmoText1"] {
        assert_eq!(colour(&ui, name), Some(idle));
    }
    assert_eq!(colour(&ui, "WeaponText2"), Some(green));
    // Rows past the list keep their own colour.
    assert_eq!(colour(&ui, "WeaponText3"), None);
    // While the scaler runs only the background draws: no colours.
    ui.widget_mut::<HudStatus>(id).unwrap().input.ship = Some(fighter());
    ui.widget_mut::<HudStatus>(id).unwrap().state.scaler.active = true;
    ui.with_widget(id, (), |w, ui| w.draw(ui, id, &mut host));
    assert_eq!(colour(&ui, "WeaponText1"), Some(idle));
}

/// `HudStatusIsTurretView` and `HudStatusIsRearView`, which mouse flight
/// reads (`FlightFrame`, D1112): the registered panel's two views; none
/// without a panel.
#[test]
fn the_views_are_read_from_the_registered_panel() {
    assert_eq!(
        crate::hud::status_views(&Ui::new(Surface::new(1024, 768))),
        (false, false)
    );
    let (mut ui, id) = panel();
    assert_eq!(crate::hud::status_views(&ui), (false, false));
    ui.widget_mut::<HudStatus>(id).unwrap().state.turret_view = true;
    assert_eq!(crate::hud::status_views(&ui), (true, false));
    let s = &mut ui.widget_mut::<HudStatus>(id).unwrap().state;
    (s.turret_view, s.rear_view) = (false, true);
    assert_eq!(crate::hud::status_views(&ui), (false, true));
}
