use neuron_client::ui::tree::{ACTIVE, VISIBLE};
use neuron_client::ui::widescreen::Surface;

use super::*;

const FRAME: f64 = 1.0 / 30.0;

fn panel() -> (Ui, NodeId) {
    let mut ui = Ui::new(Surface::new(1024, 768));
    let mut reader = IniReader::new();
    let item = create(&mut reader, &mut ui).expect("the element");
    assert_eq!(item.name(), b"Target");
    assert_eq!(item.type_name(), "class HudTarget");
    let id = item.window().unwrap();
    (ui, id)
}

fn shown(ui: &Ui, id: Option<NodeId>) -> bool {
    ui.node(id.unwrap()).unwrap().flags & (ACTIVE | VISIBLE) == ACTIVE | VISIBLE
}

fn offset(ui: &Ui, id: Option<NodeId>) -> Vector {
    ui.win_control(id.unwrap()).unwrap().offset
}

#[test]
fn the_collapsed_panel_shows_its_bottom_row() {
    let (mut ui, id) = panel();
    let node = ui.node(id).unwrap();
    assert_eq!(node.name(), b"HUD_Target");
    assert_eq!(node.class_name, Some("HUD_Target"));
    assert_eq!(ui.children(id).len(), 18);
    let t = ui.win_control(id).unwrap();
    assert_eq!(t.half_extents, Vector::new(0.109, 0.02, 0.0));
    assert_eq!(t.hit_offset, Vector::new(-0.402, -0.371, 0.0));
    let c = ui.widget_mut::<HudTarget>(id).unwrap().c;
    for hidden in [
        c.view_panel,
        c.ship_name,
        c.subtarget_name,
        c.close_button,
        c.rank_text,
        c.previous_button,
        c.next_button,
        c.trade_button,
        c.formation_button,
    ] {
        assert!(!shown(&ui, hidden));
    }
    for visible in [
        c.minimized_frame,
        c.toggle_button,
        c.scan_button,
        c.contact_list_button,
        c.next_enemy_button,
    ] {
        assert!(shown(&ui, visible));
    }
}

#[test]
fn the_first_updates_open_the_panel_on_the_contact_list() {
    let (mut ui, id) = panel();
    ui.update_all(FRAME);
    {
        let t = ui.widget_mut::<HudTarget>(id).unwrap();
        assert!(t.mover.is_active());
        assert_eq!(t.get_mode(false), 3);
    }
    for _ in 0..29 {
        ui.update_all(FRAME);
    }
    let t = ui.widget_mut::<HudTarget>(id).unwrap();
    assert!(t.expanded);
    assert!(!t.mover.is_active() && !t.scaler.is_active());
    assert_eq!(t.get_mode(false), 0);
    let c = t.c;
    let w = ui.win_control(id).unwrap();
    assert_eq!(w.half_extents, Vector::new(0.131, 0.117, 0.0));
    assert_eq!(w.hit_offset, Vector::new(-0.379, -0.266, 0.0));
    for visible in [
        c.view_panel,
        c.close_button,
        c.contact_list_button,
        c.target_button,
        c.next_enemy_button,
    ] {
        assert!(shown(&ui, visible));
    }
    for hidden in [
        c.minimized_frame,
        c.toggle_button,
        c.ship_name,
        c.subtarget_name,
        c.previous_button,
        c.next_button,
        c.scan_button,
        c.tractor_button,
        c.comm_button,
        c.request_group_button,
        c.trade_button,
        c.formation_button,
        c.rank_text,
    ] {
        assert!(!shown(&ui, hidden));
    }
    assert_eq!(
        offset(&ui, c.toggle_button),
        Vector::new(-0.375, -0.27, 0.0)
    );
    assert_eq!(
        offset(&ui, c.minimized_frame),
        Vector::new(-0.4105, -0.4, -1.0)
    );
    assert_eq!(
        offset(&ui, c.next_enemy_button),
        Vector::new(-0.465, -0.171, 0.0)
    );
}

#[test]
fn the_close_button_collapses_the_open_panel() {
    let (mut ui, id) = panel();
    for _ in 0..30 {
        ui.update_all(FRAME);
    }
    let close = ui
        .widget_mut::<HudTarget>(id)
        .unwrap()
        .c
        .close_button
        .unwrap();
    let took = ui.property(
        id,
        Property::FromChild {
            msg: 0x26,
            from: close,
            value: 0,
        },
    );
    assert_eq!(took, 1);
    for _ in 0..30 {
        ui.update_all(FRAME);
    }
    let t = ui.widget_mut::<HudTarget>(id).unwrap();
    assert!(!t.expanded);
    let c = t.c;
    assert_eq!(
        ui.win_control(id).unwrap().half_extents,
        Vector::new(0.109, 0.02, 0.0)
    );
    assert_eq!(
        offset(&ui, c.toggle_button),
        Vector::new(-0.296, -0.367, 0.0)
    );
    assert_eq!(
        offset(&ui, c.next_enemy_button),
        Vector::new(-0.479, -0.37, 0.0)
    );
    assert!(shown(&ui, c.minimized_frame));
    assert!(!shown(&ui, c.view_panel));
}

/// The commands through the panel's handler.
fn on_event(ui: &mut Ui, id: NodeId, msg: u32, gates: crate::hud::EventGates) -> bool {
    ui.with_widget(id, false, |w, ui| {
        w.as_any_mut()
            .downcast_mut::<HudTarget>()
            .is_some_and(|t| t.on_event(ui, msg, gates))
    })
}

const IN_FLIGHT: crate::hud::EventGates = crate::hud::EventGates {
    mouse_pick_blocked: false,
    player_ship: true,
    key_down: true,
    wheel: 0,
    strafe_held: [false; 4],
};

#[test]
fn the_mode_commands_set_the_mode_and_open_the_panel() {
    let (mut ui, id) = panel();
    // Without a player ship, or while the pick is blocked, nothing.
    assert!(!on_event(
        &mut ui,
        id,
        0x58,
        crate::hud::EventGates::default()
    ));
    let blocked = crate::hud::EventGates {
        mouse_pick_blocked: true,
        player_ship: true,
        key_down: true,
        wheel: 0,
        strafe_held: [false; 4],
    };
    assert!(!on_event(&mut ui, id, 0x58, blocked));
    assert_eq!(ui.widget::<HudTarget>(id).unwrap().mode, 0);
    // USER_SWITCH_TO_TARGET: mode 1, the collapsed panel starts opening.
    assert!(on_event(&mut ui, id, 0x58, IN_FLIGHT));
    let t = ui.widget::<HudTarget>(id).unwrap();
    assert_eq!(t.mode, 1);
    assert!(t.mover.is_active());
    assert_eq!(t.label_refresh_timer, 1.0);
    // USER_FORMATION_LIST while it opens: the mode only.
    assert!(on_event(&mut ui, id, 0x59, IN_FLIGHT));
    assert_eq!(ui.widget::<HudTarget>(id).unwrap().mode, 2);
    // USER_FIRE_WEAPONS goes on to the other handlers.
    assert!(!on_event(&mut ui, id, 0xcc, IN_FLIGHT));
}

#[test]
fn the_tractor_and_forward_fire_wait_for_the_client() {
    let (mut ui, id) = panel();
    // Without a player ship neither is taken.
    assert!(!on_event(
        &mut ui,
        id,
        0x8b,
        crate::hud::EventGates::default()
    ));
    assert!(!on_event(
        &mut ui,
        id,
        0xbb,
        crate::hud::EventGates::default()
    ));
    let t = ui.widget::<HudTarget>(id).unwrap();
    assert!(!t.pending_tractor && !t.pending_fire_forward);
    assert!(on_event(&mut ui, id, 0x8b, IN_FLIGHT));
    assert!(on_event(&mut ui, id, 0xbb, IN_FLIGHT));
    let t = ui.widget::<HudTarget>(id).unwrap();
    assert!(t.pending_tractor && t.pending_fire_forward);
    assert_eq!(t.mode, 0);
    assert!(on_event(&mut ui, id, 0xc9, IN_FLIGHT));
    assert!(ui.widget::<HudTarget>(id).unwrap().pending_invite);
    assert!(on_event(&mut ui, id, 0xca, IN_FLIGHT));
    assert!(ui.widget::<HudTarget>(id).unwrap().pending_trade);
}

#[test]
fn the_enemy_commands_wait_for_the_client() {
    let (mut ui, id) = panel();
    assert!(!on_event(
        &mut ui,
        id,
        0x24,
        crate::hud::EventGates::default()
    ));
    assert_eq!(ui.widget::<HudTarget>(id).unwrap().pending_enemy, None);
    for (msg, command) in [
        (0x24, EnemyCommand::Next),
        (0x25, EnemyCommand::Previous),
        (0x26, EnemyCommand::Closest),
    ] {
        assert!(on_event(&mut ui, id, msg, IN_FLIGHT));
        let t = ui.widget_mut::<HudTarget>(id).unwrap();
        assert_eq!(t.pending_enemy.take(), Some(command));
        // The panel itself does not change.
        assert_eq!(t.mode, 0);
    }
}

#[test]
fn the_sub_target_commands_step_through_the_view_s_keys() {
    let (mut ui, id) = panel();
    // Without a view the command is taken and picks nothing.
    assert!(on_event(&mut ui, id, 0x21, IN_FLIGHT));
    assert_eq!(ui.widget::<HudTarget>(id).unwrap().pending_sub_target, None);
    let view = TargetView {
        id: 7,
        sub_targets: vec![1, 4, 9],
        sub_target: SUBOBJ_ID_NONE,
        ..TargetView::default()
    };
    set_player_target(&mut ui, id, Some(Some(view)));
    let mut picks = Vec::new();
    for msg in [0x21, 0x21, 0x21, 0x22, 0x22] {
        assert!(on_event(&mut ui, id, msg, IN_FLIGHT));
        let t = ui.widget_mut::<HudTarget>(id).unwrap();
        picks.push(t.pending_sub_target.take());
    }
    // The count changed from 0 to 3: the cursor starts again at 0, then
    // steps and wraps.
    assert_eq!(
        picks,
        [
            Some((7, 4)),
            Some((7, 9)),
            Some((7, 1)),
            Some((7, 9)),
            Some((7, 4))
        ]
    );
}

/// `HudTarget::SetProperty`'s clicks on the view object's buttons: the
/// arrows step the sub-targets as their keys do, the comm button hails the
/// view; each asks the client to serve it. Without a view, nothing.
#[test]
fn the_view_s_buttons_step_its_sub_targets_and_hail_it() {
    let (mut ui, id) = panel();
    let c = ui.widget::<HudTarget>(id).unwrap().c;
    let click = |ui: &mut Ui, from: Option<NodeId>| {
        let from = from.expect("the button");
        let taken = ui.with_widget(id, 0, |w, ui| {
            w.property(
                ui,
                id,
                Property::FromChild {
                    msg: 0x26,
                    from,
                    value: 0,
                },
            )
        });
        let mut asked = 0;
        ui.drain_requests(&mut |_, _| asked += 1);
        let t = ui.widget_mut::<HudTarget>(id).unwrap();
        (
            taken,
            asked,
            t.pending_sub_target.take(),
            t.pending_hail.take(),
        )
    };
    for button in [c.next_button, c.previous_button, c.comm_button] {
        assert_eq!(click(&mut ui, button), (0, 0, None, None));
    }
    let view = TargetView {
        id: 7,
        sub_targets: vec![1, 4, 9],
        sub_target: SUBOBJ_ID_NONE,
        ..TargetView::default()
    };
    set_player_target(&mut ui, id, Some(Some(view)));
    assert_eq!(click(&mut ui, c.next_button), (1, 1, Some((7, 4)), None));
    assert_eq!(
        click(&mut ui, c.previous_button),
        (1, 1, Some((7, 1)), None)
    );
    assert_eq!(click(&mut ui, c.comm_button), (1, 1, None, Some(7)));
}

/// PT211: the group and the trade button post their keys' commands, the
/// group button for a player's ship only; both answer 1 with a view.
#[test]
fn the_group_and_trade_buttons_post_their_commands() {
    let (mut ui, id) = panel();
    let c = ui.widget::<HudTarget>(id).unwrap().c;
    let mut click = |view: Option<(bool, u32)>, from: Option<NodeId>| {
        let view = view.map(|(ship, owner_player)| {
            let mut view = TargetView {
                id: 7,
                ship,
                ..TargetView::default()
            };
            view.caption.owner_player = owner_player;
            view
        });
        set_player_target(&mut ui, id, Some(view));
        let click = Property::FromChild {
            msg: 0x26,
            from: from.expect("the button"),
            value: 0,
        };
        let taken = ui.property(id, click);
        let mut posted = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<neuron_client::ui::tree::PostedCommand>() {
                posted.push(r.command);
            }
        });
        (taken, posted)
    };
    let group = c.request_group_button;
    assert_eq!(click(None, group), (0, vec![]));
    assert_eq!(click(Some((true, 0)), group), (1, vec![]), "a pilot's ship");
    assert_eq!(click(Some((false, 3)), group), (1, vec![]), "no ship");
    assert_eq!(click(Some((true, 3)), group), (1, vec![0xc9]));
    assert_eq!(click(Some((true, 3)), c.trade_button), (1, vec![0xca]));
    assert_eq!(click(None, c.trade_button), (0, vec![]));
}

#[test]
fn the_hit_test_needs_the_cursor_the_player_and_no_letterbox() {
    struct InFlight;
    impl neuron_client::ui::services::UiServices for InFlight {
        fn player_ship(&mut self) -> bool {
            true
        }
    }
    let (mut ui, id) = panel();
    ui.widget_mut::<HudTarget>(id).unwrap().expanded = true;
    // The ray through the open panel's hit box centre.
    let ray = Vector::new(-0.387, -0.29, -1.0);
    let hit = |ui: &mut Ui| ui.with_widget(id, false, |w, ui| w.hit_test(ui, id, ray));
    ui.cursor_drawn = true;
    assert!(!hit(&mut ui), "without the player's object");
    ui.services = Box::new(InFlight);
    ui.cursor_drawn = false;
    assert!(!hit(&mut ui), "without the cursor");
    ui.cursor_drawn = true;
    assert!(hit(&mut ui));
    // Collapsed, the box is not tested; the control's own hit test is.
    ui.widget_mut::<HudTarget>(id).unwrap().expanded = false;
    assert!(!hit(&mut ui));
}

/// The labels' texts after `Slot15` with `view`, over a string table.
fn slot15_texts(view: &TargetView, flash_sub_id: u16) -> (String, String) {
    use neuron_client::ui::controls::text_control::TextControlWidget;
    use neuron_core::catalog::{TextCatalog, TextCatalogs};
    let (mut ui, id) = panel();
    let mut catalog = TextCatalog::new();
    for (ids, text) in [
        (0x3f23_u16, "%s0 %s1"),
        (40, "Juni"),
        (41, "Hatcher"),
        (50, "Defender"),
        (60, "Liberty Navy"),
        (70, "Engine"),
    ] {
        catalog
            .add_string(ids, text.encode_utf16().collect())
            .unwrap();
    }
    let mut catalogs = TextCatalogs::new();
    catalogs.register(Some(catalog));
    ui.catalogs = Some(std::rc::Rc::new(catalogs));
    ui.with_widget(id, (), |w, ui| {
        let t = w.as_any_mut().downcast_mut::<HudTarget>().unwrap();
        t.flash_sub_id = flash_sub_id;
        t.slot15(ui, Some(view));
    });
    let c = ui.widget::<HudTarget>(id).unwrap().c;
    let text = |node: Option<NodeId>| {
        ui.widget::<TextControlWidget>(node.unwrap())
            .and_then(|t| t.text.text.text().map(String::from_utf16_lossy))
            .unwrap_or_default()
    };
    (text(c.ship_name), text(c.subtarget_name))
}

#[test]
fn slot15_names_a_ship_by_its_reputation_instance() {
    use super::super::caption::{CaptionObject, VibeNames};
    use game_sim::protocol::fmtstr::FmtStr;
    let mut name2 = FmtStr::new(0x3f23);
    name2.append_string(40);
    name2.append_string(41);
    let caption = CaptionObject {
        type_bits: 0x1_0000,
        ids_name: 50,
        eq_obj: true,
        affiliation: Some(1),
        names: Some(VibeNames {
            name2,
            ..VibeNames::default()
        }),
        ..CaptionObject::default()
    };
    let view = TargetView {
        caption: caption.clone(),
        ship: true,
        group_name: 60,
        ..TargetView::default()
    };
    // The caption: an empty name line (no first name, no short name) and
    // the pilot as the location line.
    assert_eq!(
        slot15_texts(&view, SUBOBJ_ID_NONE),
        (String::new(), "Juni Hatcher".into())
    );
    // Without a faction a ship's caption fails: the names by hand, the
    // archetype's name (an NPC has no display name) over its group's.
    let view = TargetView {
        caption: CaptionObject {
            affiliation: None,
            ..caption
        },
        ..view
    };
    assert_eq!(
        slot15_texts(&view, SUBOBJ_ID_NONE),
        ("Defender".into(), "Liberty Navy".into())
    );
    // A flashing sub-target's name takes the group's place.
    let view = TargetView {
        sub_target_name: 70,
        ..view
    };
    assert_eq!(slot15_texts(&view, 3), ("Defender".into(), "Engine".into()));
}

#[test]
fn slot15_names_a_solar_by_its_caption() {
    use super::super::caption::CaptionObject;
    let view = TargetView {
        caption: CaptionObject {
            type_bits: 0x8000,
            ids_name: 50,
            ..CaptionObject::default()
        },
        ..TargetView::default()
    };
    // Mode 0 the name; mode 1 the sector line, here only the sector's
    // format (the table has none).
    assert_eq!(slot15_texts(&view, SUBOBJ_ID_NONE).0, "Defender");
}

/// Services that keep the panels' `SetGameSessionFlags` calls.
#[derive(Clone, Default)]
struct SessionCalls(std::rc::Rc<std::cell::RefCell<Vec<(u32, bool)>>>);

impl neuron_client::ui::services::UiServices for SessionCalls {
    fn player_ship(&mut self) -> bool {
        true
    }
    fn set_game_session_flags(&mut self, mask: u32, set: bool) {
        self.0.borrow_mut().push((mask, set));
    }
}

/// The panel open after its first updates, over `calls`.
fn open_panel(calls: &SessionCalls) -> (Ui, NodeId) {
    let (mut ui, id) = panel();
    ui.services = Box::new(calls.clone());
    for _ in 0..30 {
        ui.update_all(FRAME);
    }
    assert!(ui.widget::<HudTarget>(id).unwrap().expanded);
    (ui, id)
}

#[test]
fn the_first_update_reads_the_clients_bit_0() {
    let (mut ui, id) = panel();
    // A save whose flags clear bit 0 leaves the panel collapsed.
    set_client_state(&mut ui, id, 2, false, 1);
    for _ in 0..30 {
        ui.update_all(FRAME);
    }
    let t = ui.widget::<HudTarget>(id).unwrap();
    assert!(!t.expanded && !t.mover.is_active());
}

#[test]
fn the_open_and_the_close_set_the_clients_session_flag_1() {
    let calls = SessionCalls::default();
    let (mut ui, id) = open_panel(&calls);
    assert_eq!(*calls.0.borrow(), vec![(1, true)]);
    assert_eq!(ui.widget::<HudTarget>(id).unwrap().session_flags, 3);
    // The close button: the close's two stages, then the flag cleared.
    let close = ui.widget::<HudTarget>(id).unwrap().c.close_button.unwrap();
    ui.property(
        id,
        Property::FromChild {
            msg: 0x26,
            from: close,
            value: 0,
        },
    );
    for _ in 0..30 {
        ui.update_all(FRAME);
    }
    assert!(!ui.widget::<HudTarget>(id).unwrap().expanded);
    assert_eq!(*calls.0.borrow(), vec![(1, true), (1, false)]);
    assert_eq!(ui.widget::<HudTarget>(id).unwrap().session_flags, 2);
}

#[test]
fn the_formation_button_follows_the_players_formation() {
    let calls = SessionCalls::default();
    let (mut ui, id) = open_panel(&calls);
    let button = ui.widget::<HudTarget>(id).unwrap().c.formation_button;
    // No followers, no formation behaviour: hidden, and the formation
    // list falls back to the contact list.
    assert!(on_event(&mut ui, id, 0x59, IN_FLIGHT));
    ui.update_all(FRAME);
    assert!(!shown(&ui, button));
    assert_eq!(ui.widget::<HudTarget>(id).unwrap().mode, 0);
    // In formation (behaviour 10, or with followers): shown, and the
    // formation list stays.
    set_client_state(&mut ui, id, 3, true, 1);
    assert!(on_event(&mut ui, id, 0x59, IN_FLIGHT));
    ui.update_all(FRAME);
    let t = ui.widget::<HudTarget>(id).unwrap();
    assert!(t.formation_available && t.mode == 2);
    assert!(shown(&ui, button));
    // The formation broken up: hidden again, back to the contact list.
    set_client_state(&mut ui, id, 3, false, 1);
    ui.update_all(FRAME);
    let t = ui.widget::<HudTarget>(id).unwrap();
    assert!(!t.formation_available && t.mode == 0);
    assert!(!shown(&ui, button));
}

#[test]
fn the_trade_button_wants_another_players_ship_in_range() {
    let (mut ui, id) = panel();
    let ship = |owner: u32, distance: f32| TargetView {
        id: 9,
        ship: true,
        distance,
        caption: crate::hud::caption::CaptionObject {
            owner_player: owner,
            ..Default::default()
        },
        ..TargetView::default()
    };
    let button = ui.widget::<HudTarget>(id).unwrap().c.trade_button;
    let trade_shown = |ui: &mut Ui, view: Option<TargetView>| {
        set_player_target(ui, id, Some(view));
        set_client_state(ui, id, 3, false, 1);
        ui.with_widget(id, (), |w, ui| {
            w.as_any_mut()
                .downcast_mut::<HudTarget>()
                .unwrap()
                .update_trade_button(ui);
        });
        shown(ui, button)
    };
    assert!(trade_shown(&mut ui, Some(ship(2, 1500.0))));
    assert!(!trade_shown(&mut ui, Some(ship(2, 1500.5))), "out of range");
    assert!(
        !trade_shown(&mut ui, Some(ship(1, 10.0))),
        "the player's own"
    );
    assert!(!trade_shown(&mut ui, Some(ship(0, 10.0))), "no player's");
    assert!(!trade_shown(&mut ui, None));
}

#[test]
fn the_tool_tip_names_the_picked_part() {
    use tool_tip::{SubTargetPick, sub_target_hover, update_sub_target_tool_tip};
    let (mut ui, id) = panel();
    let pick = SubTargetPick {
        sub_id: 0x22,
        ids: 0x1234,
        count: 1,
    };
    assert_eq!(
        update_sub_target_tool_tip(&mut ui, true, Some(pick)),
        SUBOBJ_ID_NONE
    );
    assert_eq!(
        update_sub_target_tool_tip(&mut ui, false, None),
        SUBOBJ_ID_NONE
    );
    let unnamed = SubTargetPick { ids: 0, ..pick };
    assert_eq!(
        update_sub_target_tool_tip(&mut ui, false, Some(unnamed)),
        SUBOBJ_ID_NONE
    );
    assert_eq!(update_sub_target_tool_tip(&mut ui, false, Some(pick)), 0x22);
    // One part: keyed by its id, shown by its name's id.
    let hover = sub_target_hover(&ui, pick);
    assert_eq!(hover.key, neuron_client::ui::services::HoverKey::Ids(0x22));
    assert_eq!((hover.ids_alt, hover.caption.is_some()), (0x1234, false));
    // A launcher's ammo: "(count) name".
    let hover = sub_target_hover(&ui, SubTargetPick { count: 12, ..pick });
    let caption = String::from_utf16_lossy(&hover.caption.unwrap());
    assert!(caption.starts_with("(12) "), "{caption}");
    assert_eq!(hover.ids_alt, 0);
    // Without the view camera (`SetupViewCamera`) the pick answers nothing.
    assert_eq!(super::view_tests::pick_at(&mut ui, id), None);
}

#[test]
fn a_press_on_a_picked_part_picks_it_for_the_client() {
    let (mut ui, id) = panel();
    let press = |ui: &mut Ui| {
        ui.with_widget(id, false, |w, ui| {
            w.mouse_event(ui, id, MouseButton::LEFT_DOWN)
        })
    };
    assert!(press(&mut ui));
    assert_eq!(ui.widget::<HudTarget>(id).unwrap().pending_sub_target, None);
    let t = ui.widget_mut::<HudTarget>(id).unwrap();
    t.sub_target_id = 5;
    t.view_id = Some(77);
    assert!(press(&mut ui));
    assert_eq!(
        ui.widget::<HudTarget>(id).unwrap().pending_sub_target,
        Some((77, 5))
    );
}

/// `Slot16`: a new view object is shown in the open information window
/// (`ShowObjectInfo`); a lost one is dropped first and not shown. The
/// panel's view is what the window's `Create` reads ([`player_target`]).
#[test]
fn a_new_view_refills_the_open_information_window() {
    let (mut ui, id) = panel();
    let parent = ui
        .create(
            Box::new(neuron_client::ui::control::PlainControl::default()),
            None,
            None,
            &mut neuron_client::ui::tree::Payload::None,
        )
        .expect("the parent");
    crate::neuronet::help::register(&mut ui.factory);
    let help =
        crate::neuronet::help::make(&mut ui, parent, crate::neuronet::help::HelpInput::default())
            .expect("the window");
    let info = crate::neuronet::help::ObjectInfo {
        type_bits: 0x1_0000,
        visit: 1,
        ids_name: 3,
        hull: Some(80),
        ..crate::neuronet::help::ObjectInfo::default()
    };
    let view = TargetView {
        id: 7,
        info: info.clone(),
        ..TargetView::default()
    };
    set_player_target(&mut ui, id, Some(Some(view.clone())));
    for _ in 0..30 {
        ui.update_all(FRAME);
    }
    let shown = |ui: &Ui| {
        ui.widget::<crate::neuronet::help::NnHelp>(help)
            .unwrap()
            .object
            .clone()
    };
    assert_eq!(shown(&ui), Some(info));
    assert_eq!(player_target(&ui).flatten().map(|v| v.id), Some(7));
    let lost = TargetView {
        id: 8,
        lost: true,
        info: crate::neuronet::help::ObjectInfo {
            ids_name: 4,
            ..view.info.clone()
        },
        ..view
    };
    // The update drops a lost view before `SetViewObject`.
    set_player_target(&mut ui, id, Some(Some(lost)));
    ui.update_all(FRAME);
    assert_eq!(ui.widget::<HudTarget>(id).unwrap().view_id, None);
    assert_eq!(
        shown(&ui).map(|i| i.ids_name),
        Some(3),
        "a lost view is not shown"
    );
}
