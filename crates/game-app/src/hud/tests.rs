use neuron_client::ui::widescreen::Surface;

use super::*;

fn load(text: &str) -> (Ui, HudElements, Vec<String>) {
    let mut ui = Ui::new(Surface::new(1024, 768));
    let mut warnings = Vec::new();
    let hud = load_hud_elements(
        &mut ui,
        b".\\data\\interface\\hud.ini",
        Some(text.as_bytes().to_vec()),
        FACTORIES,
        &mut |w| warnings.push(w),
    );
    (ui, hud, warnings)
}

#[test]
fn the_sections_make_their_elements_in_the_files_order() {
    let (ui, hud, warnings) = load(
        "[HUD]\nshapes = interface\\hud\\hudshapes.ini\nstatic_txm = a.txm\nstatic_blend = 3.9\n[Core]\n[Nothing]\n",
    );
    assert_eq!(
        hud.config,
        HudConfig {
            shapes: Some(b"interface\\hud\\hudshapes.ini".to_vec()),
            static_txm: Some(b"a.txm".to_vec()),
            static_blend: 3,
        }
    );
    assert_eq!(hud.items.len(), 1);
    assert_eq!(hud.items[0].name(), b"Core");
    let window = hud.items[0].window().expect("a window");
    let node = ui.node(window).unwrap();
    assert_eq!(node.name(), b"HUD_Core");
    assert_eq!(node.class_name, Some("HUD_Core"));
    assert_eq!(
        warnings,
        ["Client\\space\\HUD.cpp(310) : *** WARNING: HUD - unknown INI entry 'Nothing'\n"]
    );
    assert_eq!(
        oracle_lines(118, b".\\data\\interface\\hud.ini", &hud),
        [
            r#"{"frame":118,"rec":"hud","path":".\\data\\interface\\hud.ini","static_blend":3,"items":1}"#,
            r#"{"frame":118,"rec":"huditem","i":0,"name":"Core","rtti":null,"tooltip":0}"#,
        ]
    );
}

#[test]
fn a_missing_file_makes_nothing_and_warns() {
    let mut ui = Ui::new(Surface::new(1024, 768));
    let mut warnings = Vec::new();
    let hud = load_hud_elements(&mut ui, b"x.ini", None, FACTORIES, &mut |w| {
        warnings.push(w)
    });
    assert!(hud.items.is_empty());
    assert_eq!(hud.config.static_blend, 2);
    assert_eq!(
        warnings,
        ["Client\\space\\HUD.cpp(317) : *** WARNING: hud file not found 'x.ini'\n"]
    );
}

#[test]
fn the_data_sections_hud_key_gives_the_file_under_the_data_path() {
    let ini = b"[Data]\nfonts = fonts\\fonts.ini\nHUD = interface\\hud.ini\n[Other]\nHUD = x.ini\n";
    assert_eq!(
        hud_ini(ini, b".\\data"),
        Some(HudIni {
            path: b".\\data\\interface\\hud.ini".to_vec(),
            file: b"interface\\hud.ini".to_vec(),
        })
    );
    assert_eq!(hud_ini(b"[Data]\nfonts = f.ini\n", b".\\data"), None);
}

/// `HudElementListShutdown` over the master copy's `hud.ini`: every
/// element's window and its children deleted (the receiver's low-detail
/// comm button too), none left registered, the list emptied and the
/// windows' event registrations and input focus gone; the tree is as it
/// was before the HUD's load.
#[test]
fn the_shutdown_deletes_every_elements_windows() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../outdir/data/INTERFACE/hud.ini"
    );
    let text = std::fs::read_to_string(path).expect("the master copy's hud.ini");
    let mut ui = Ui::new(Surface::new(1024, 768));
    let before = (ui.live_count(), ui.registered().count());
    let (mut ui, mut hud) = {
        let mut warnings = Vec::new();
        let hud = load_hud_elements(
            &mut ui,
            b".\\data\\interface\\hud.ini",
            Some(text.into_bytes()),
            FACTORIES,
            &mut |w| warnings.push(w),
        );
        (ui, hud)
    };
    let windows: Vec<NodeId> = hud.items.iter().filter_map(|i| i.window()).collect();
    assert_eq!(windows.len(), 10, "the ten elements with a window");
    assert!(ui.live_count() > windows.len());
    let receiver = receiver::find(&ui).expect("the receiver");
    let button = ui
        .widget::<receiver::HudReceiver>(receiver)
        .and_then(|r| r.low_end_comm_button)
        .expect("the low-detail comm button");
    let events = std::cell::RefCell::new(crate::hud_events::HudEvents::default());
    for &w in &windows {
        events.borrow_mut().register(w, 0x55);
    }
    events.borrow_mut().push_input_focus(windows[2]);
    shutdown(&mut ui, &mut hud, &events);
    assert!(hud.items.is_empty());
    assert!(windows.iter().all(|&w| !ui.contains(w)));
    assert!(!ui.contains(button));
    assert_eq!((ui.live_count(), ui.registered().count()), before);
    assert!(events.borrow().handlers(0x55, 0).is_empty());
    assert_eq!(events.borrow().input_focus(), None);
}

/// D1287, D2002 (decision O70): the target and status panels' handlers
/// ask the client to apply what they left as they return; another
/// handler asks nothing.
#[test]
fn the_panels_handlers_ask_the_client_for_their_commands() {
    let mut ui = Ui::new(Surface::new(1024, 768));
    let record = neuron_client::ui::services::HudRecord {
        down: true,
        ..Default::default()
    };
    let panel = ui.alloc(Some(Box::new(target::HudTarget::default())));
    let status = ui.alloc(Some(Box::new(status::HudStatus::default())));
    let other = ui.alloc(None);
    assert_eq!(on_event(&mut ui, other, 0xbb, &record, 0, [false; 4]), None);
    assert_eq!(ui.pending_requests(), 0);
    for node in [panel, status] {
        assert!(on_event(&mut ui, node, 0xbb, &record, 0, [false; 4]).is_some());
        let mut asked = Vec::new();
        ui.drain_requests(&mut |_, request| {
            asked.push(
                *request
                    .downcast::<crate::client::ClientRequest>()
                    .expect("the client's"),
            );
        });
        assert_eq!(asked, [crate::client::ClientRequest::HudPanelCommands]);
    }
}

/// PT212: `USER_MINIMIZE_HUD` (Backspace) closes the open one of the two
/// panels, and opens both when both are closed.
#[test]
fn the_minimize_key_closes_the_panels_or_opens_both() {
    struct InFlight;
    impl neuron_client::ui::services::UiServices for InFlight {
        fn player_ship(&mut self) -> bool {
            true
        }
    }
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.services = Box::new(InFlight);
    ui.cursor_drawn = true;
    let ini = &mut neuron_core::ini::IniReader::new();
    let windows = [core::create, status::create, target::create]
        .map(|create| create(ini, &mut ui).and_then(|i| i.window()).expect("made"));
    let [gauge, status, target] = windows;
    let open = |ui: &Ui| {
        let s = ui.widget::<status::HudStatus>(status).expect("the status");
        let t = ui.widget::<target::HudTarget>(target).expect("the target");
        (s.state.expanded, t.expanded)
    };
    let record = neuron_client::ui::services::HudRecord::default();
    let press = |ui: &mut Ui, node: NodeId, msg: u32| {
        let taken = on_event(ui, node, msg, &record, 0, [false; 4]);
        for _ in 0..60 {
            ui.update_all(1.0 / 30.0);
        }
        taken
    };
    // The first updates open the panels as the session's flags say.
    let _ = press(&mut ui, gauge, 0);
    if open(&ui) != (true, true) {
        let _ = press(&mut ui, status, 0x5e);
    }
    assert_eq!(open(&ui), (true, true));
    assert_eq!(press(&mut ui, gauge, core::EVENT), Some(true));
    assert_eq!(open(&ui), (false, false));
    assert_eq!(press(&mut ui, gauge, core::EVENT), Some(true));
    assert_eq!(open(&ui), (true, true));
    let _ = press(&mut ui, target, 0x5f);
    assert_eq!(open(&ui), (true, false));
    assert_eq!(press(&mut ui, gauge, core::EVENT), Some(true));
    assert_eq!(open(&ui), (false, false), "only the open one is sent it");
    // Nothing while the HUD may not pick.
    ui.cursor_drawn = false;
    assert_eq!(press(&mut ui, gauge, core::EVENT), Some(false));
    assert_eq!(open(&ui), (false, false));
}

/// `USER_ASSIGN_WEAPON_GROUP1` to 6 (D2002's store): the client stores
/// the active launchers as the group and sends the groups (`StoreActive`,
/// `SendToServer`).
#[test]
fn the_assign_keys_store_the_weapon_group_and_send_the_groups() {
    use game_sim::protocol::common::SetWeaponGroup;
    use game_sim::protocol::{CommonMessage, ToServer};

    let mut ui = Ui::new(Surface::new(1024, 768));
    let item = status::create(&mut neuron_core::ini::IniReader::new(), &mut ui).expect("the panel");
    let id = item.window().expect("a window");
    // The panel's key taken (`status`'s tests): group 3's store pending.
    ui.widget_mut::<status::HudStatus>(id)
        .unwrap()
        .state
        .pending
        .push(status::ShipCommand::StoreGroup(2));
    let mut world = game_sim::object::World::new(
        std::sync::Arc::new(game_sim::data::config::GameData::default()),
        game_sim::object::world::WorldConfig::default(),
    );
    let mut groups = weapon_groups::WeaponGroups::default();
    let mut fires = Vec::new();
    let out = apply_panel_commands(
        &mut ui,
        &mut world,
        None,
        PlayerCommandState {
            groups: &mut groups,
            equipment: &[],
            ship_arch: 0,
            single_player: true,
            credits: 0,
            objects: None,
            fires: &mut fires,
            toggles: &mut status::StatusToggles::default(),
            hud_request: &mut maneuver_input::HudRequestSlot::default(),
            panel_inputs: None,
            voices: &mut Vec::new(),
        },
    );
    // Without a ship the group is stored empty.
    assert_eq!(groups.groups.iter().map(|g| g.id).collect::<Vec<_>>(), [2]);
    assert_eq!(
        out,
        [ToServer::Common(CommonMessage::SetWeaponGroup(
            SetWeaponGroup {
                data: b"\n".to_vec()
            }
        ))]
    );
}

/// The auto-level and auto-avoidance toggles are the client's (the
/// reference's process globals): a new HUD flips them on from where the
/// last one left them.
#[test]
fn the_toggles_outlive_the_status_panel() {
    let mut toggles = status::StatusToggles::default();
    assert_eq!(
        toggles,
        status::StatusToggles {
            auto_level: true,
            auto_avoidance: false
        }
    );
    for flips in [1, 2] {
        // A new HUD each time.
        let mut ui = Ui::new(Surface::new(1024, 768));
        let item =
            status::create(&mut neuron_core::ini::IniReader::new(), &mut ui).expect("the panel");
        let id = item.window().expect("a window");
        let pending = &mut ui
            .widget_mut::<status::HudStatus>(id)
            .unwrap()
            .state
            .pending;
        pending.push(status::ShipCommand::ToggleAutoLevel);
        pending.push(status::ShipCommand::ToggleAutoAvoidance);
        let mut world = game_sim::object::World::new(
            std::sync::Arc::new(game_sim::data::config::GameData::default()),
            game_sim::object::world::WorldConfig::default(),
        );
        let _ = apply_panel_commands(
            &mut ui,
            &mut world,
            None,
            PlayerCommandState {
                groups: &mut weapon_groups::WeaponGroups::default(),
                equipment: &[],
                ship_arch: 0,
                single_player: true,
                credits: 0,
                objects: None,
                fires: &mut Vec::new(),
                toggles: &mut toggles,
                hud_request: &mut maneuver_input::HudRequestSlot::default(),
                panel_inputs: None,
                voices: &mut Vec::new(),
            },
        );
        let odd = flips % 2 == 1;
        assert_eq!((toggles.auto_level, toggles.auto_avoidance), (!odd, odd));
    }
}

/// PT51: the comm's watched speakers reach the contact list and the
/// targetable objects through `update_flight`. The receiver's window is a
/// nameless root whose HUD item is `RadioReceiver`, not its section's
/// name, so a lookup by section found nothing and no row ever showed the
/// chat icon.
#[test]
fn the_comms_speakers_reach_the_contact_list() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../outdir/data/INTERFACE/hud.ini"
    );
    let text = std::fs::read_to_string(path).expect("the master copy's hud.ini");
    let (mut ui, hud, warnings) = load(&text);
    assert!(warnings.is_empty(), "{warnings:#?}");
    let receiver = receiver::find(&ui).expect("the receiver");
    if let Some(r) = ui.widget_mut::<receiver::HudReceiver>(receiver) {
        r.slots.a.channel.set_speaker_for_test(11);
    }
    update_flight(&mut ui, &hud, PlayerView::default());
    let list = hud
        .items
        .iter()
        .find(|i| i.name() == contact_list::SECTION)
        .and_then(|i| i.window())
        .expect("the contact list");
    let watched = ui
        .widget::<contact_list::HudContactList>(list)
        .map(|l| l.comm_watched);
    assert_eq!(watched, Some([0, 11]));
}

/// PT38: a contact-list row clicked and the formation command in the same
/// frame (o1c at f822) form on that row's ship. The reference's click
/// sends `SendSelectTarget` at once, so the formation that follows reads
/// the new target; the port applies the selection before the maneuver
/// bar's commands.
#[test]
fn a_formation_the_same_frame_forms_on_the_row_just_clicked() {
    use game_sim::protocol::{ClientMessage, ToServer};

    let mut world = crate::player_behavior::formation_tests::world();
    let me = crate::player_behavior::formation_tests::ship(&mut world, 1);
    let lead = crate::player_behavior::formation_tests::ship(&mut world, 13);
    let mut ui = Ui::new(Surface::new(1024, 768));
    let list = ui.alloc(Some(Box::new(contact_list::HudContactList::default())));
    let bar = ui.alloc(Some(Box::new(maneuvers::HudManeuvers::default())));
    for (node, name) in [(list, contact_list::NAME), (bar, maneuvers::NAME)] {
        ui.node_mut(node).unwrap().set_name(Some(name));
        ui.register(node);
    }
    ui.widget_mut::<contact_list::HudContactList>(list)
        .unwrap()
        .pending_select = Some(13);
    ui.widget_mut::<maneuvers::HudManeuvers>(bar)
        .unwrap()
        .pending
        .push(maneuver_input::ManeuverCommand::Request(0xa));
    let mut groups = weapon_groups::WeaponGroups::default();
    let out = apply_commands(
        &mut ui,
        &mut world,
        Some(me),
        PlayerCommandState {
            groups: &mut groups,
            equipment: &[],
            ship_arch: 0,
            single_player: true,
            credits: 0,
            objects: None,
            fires: &mut Vec::new(),
            toggles: &mut status::StatusToggles::default(),
            hud_request: &mut maneuver_input::HudRequestSlot::default(),
            panel_inputs: None,
            voices: &mut Vec::new(),
        },
    );
    let target = world
        .inspect(me)
        .and_then(|i| i.ship)
        .and_then(|s| s.target);
    assert_eq!(target, Some(lead));
    assert!(
        out.iter().any(|m| matches!(
            m,
            ToServer::Client(ClientMessage::RequestEvent(r)) if r.event_type == 1 && r.arg2 == 13
        )),
        "{out:?}"
    );
}

/// PT63: the formation request's answer (`RequestReturned`, response 0)
/// runs the bar's `OnResult` where the delivery holds it, so the formation
/// directive and its `SetManeuver` go in the frame of the answer, before
/// the server's frame (C++ o1c: `pmn_player_secondTL` at f823), not with
/// the next frame's commands.
#[test]
fn a_formation_answer_sends_its_maneuver_from_the_delivery() {
    use game_sim::protocol::{ClientMessage, ToServer};

    let mut world = crate::player_behavior::formation_tests::world();
    let me = crate::player_behavior::formation_tests::ship(&mut world, 1);
    let lead = crate::player_behavior::formation_tests::ship(&mut world, 13);
    let _ = crate::player_target::set_target(
        &mut world,
        me,
        Some(lead),
        crate::player_target::SUBOBJ_ID_NONE,
    );
    let mut ui = Ui::new(Surface::new(1024, 768));
    let bar = ui.alloc(Some(Box::new(maneuvers::HudManeuvers::default())));
    ui.node_mut(bar).unwrap().set_name(Some(maneuvers::NAME));
    ui.register(bar);
    ui.widget_mut::<maneuvers::HudManeuvers>(bar)
        .unwrap()
        .formation_state = 1;
    let mut slot = maneuver_input::HudRequestSlot::default();
    // Nothing held: nothing sent.
    assert!(apply_request_answers(&mut ui, &mut world, Some(me), &mut slot).is_empty());
    slot.answers.push([1, 0, 0]);
    let out = apply_request_answers(&mut ui, &mut world, Some(me), &mut slot);
    assert!(slot.answers.is_empty(), "the answer is used up");
    assert!(
        out.iter()
            .any(|m| matches!(m, ToServer::Client(ClientMessage::SetManeuver(_)))),
        "{out:?}"
    );
    assert_eq!(
        ui.widget::<maneuvers::HudManeuvers>(bar)
            .map(|b| b.formation_state),
        Some(2)
    );
}
