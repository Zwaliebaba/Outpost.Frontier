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
/// comm button and its caption too, PT160), none left registered, the list emptied and the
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
    let text = "Docking Ring".encode_utf16().collect();
    let ops = vec![comm::CaptionOp::Create(Some(text))];
    receiver::apply_caption(&mut ui, receiver, ops);
    let caption = ui
        .widget::<receiver::HudReceiver>(receiver)
        .and_then(|r| r.caption)
        .expect("the comm's caption");
    let events = std::cell::RefCell::new(crate::hud_events::HudEvents::default());
    for &w in &windows {
        events.borrow_mut().register(w, 0x55);
    }
    events.borrow_mut().push_input_focus(windows[2]);
    shutdown(&mut ui, &mut hud, &events);
    assert!(hud.items.is_empty());
    assert!(windows.iter().all(|&w| !ui.contains(w)));
    assert!(!ui.contains(button) && !ui.contains(caption));
    assert_eq!((ui.live_count(), ui.registered().count()), before);
    assert!(events.borrow().handlers(0x55, 0).is_empty());
    assert_eq!(events.borrow().input_focus(), None);
}

/// PT221: on a surface wider than 4:3 the HUD's corner windows, the
/// NeuroNet's bar and the main menu's column stand at its edges, half the
/// spare width (240 pixels at 1920x1080) from where a 4:3 one has them. The
/// button that opens a panel takes its panel back to the middle, a closing
/// one returns to the edge.
#[test]
fn a_wide_surface_has_the_corner_windows_at_its_edges() {
    use crate::neuronet::main_button::{self, NnMainButton};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../outdir/data/INTERFACE/hud.ini"
    );
    let text = std::fs::read_to_string(path).expect("the master copy's hud.ini");
    for (width, height, spare) in [(1920, 1080, 240.0_f32), (1024, 768, 0.0)] {
        let mut ui = Ui::new(Surface::new(width, height));
        let _ = load_hud_elements(
            &mut ui,
            b".\\data\\interface\\hud.ini",
            Some(text.clone().into_bytes()),
            FACTORIES,
            &mut |_| {},
        );
        crate::neuronet::register(&mut ui.factory);
        let mut bar = None;
        main_button::system_init(&mut ui, &mut bar, true, true);
        let bar = bar.expect("the bar");
        let column = crate::intro::type_select::make_column(&mut ui);
        crate::intro::type_select::build_column(&mut ui, column, false);
        let named = |ui: &Ui, name: &str| {
            let id = ui.find_by_name(name.as_bytes()).expect(name);
            ui.shift_pixels_for(id) / spare.max(1.0)
        };
        let share = |on: f32| if spare > 0.0 { on } else { 0.0 };
        for (name, edge) in [
            ("HUD_Status", 1.0),
            ("LootButton", 1.0),
            ("SpecialModeText", 0.0),
            ("SpecialModeTextCancel", 0.0),
            ("HUD_Target", -1.0),
            ("HUD_ContactList", -1.0),
            ("HUD_Core", 0.0),
            ("HUD_Maneuvers", 0.0),
            ("NN_MainButton", 1.0),
            ("NNInventoryButton", 1.0),
            ("Version", 1.0),
        ] {
            assert_eq!(named(&ui, name), share(edge), "{name} at {width}");
        }
        let receiver = receiver::find(&ui).expect("the receiver");
        assert_eq!(ui.shift_pixels_for(receiver) / spare.max(1.0), share(-1.0));
        assert_eq!(ui.shift_pixels_for(column) / spare.max(1.0), share(-1.0));

        // The inventory's button slides to the middle and back.
        let button = ui.find_by_name(b"NNInventoryButton").unwrap();
        let at_button = |ui: &Ui| ui.shift_pixels_for(button) / spare.max(1.0);
        ui.with_widget(bar, (), |w, ui| {
            let b = w.as_any_mut().downcast_mut::<NnMainButton>().unwrap();
            b.open_panel(ui, bar, button, 0x66);
        });
        let mut way = vec![at_button(&ui)];
        for _ in 0..60 {
            ui.update_all(1.0 / 30.0);
            way.push(at_button(&ui));
        }
        assert_eq!((way[0], way[60]), (share(1.0), 0.0));
        assert!(way.windows(2).all(|w| w[1] <= w[0]), "{way:?}");
        assert_eq!(named(&ui, "NNNavmapButton"), share(1.0), "the others stay");
        main_button::on_modal_open(&mut ui);
        way = vec![at_button(&ui)];
        for _ in 0..60 {
            ui.update_all(1.0 / 30.0);
            way.push(at_button(&ui));
        }
        assert_eq!((way[0], way[60]), (0.0, share(1.0)));
        assert!(way.windows(2).all(|w| w[1] >= w[0]), "{way:?}");
    }
}

/// PT221: on every wide surface each control of the corner windows has the
/// place on the screen that it has on a 4:3 surface of the same height,
/// counted from its own edge; the cursor there finds the same control. On a
/// 4:3 surface nothing is moved, to the bit.
#[test]
fn a_wide_surface_keeps_the_corner_windows_places_and_picks() {
    use neuron_client::ui::tree::VISIBLE;
    struct InFlight;
    impl neuron_client::ui::services::UiServices for InFlight {
        fn player_ship(&mut self) -> bool {
            true
        }
    }
    let load = |width: i32, height: i32| {
        let mut ui = Ui::new(Surface::new(width, height));
        ui.services = Box::new(InFlight);
        ui.cursor_drawn = true;
        let ini = &mut neuron_core::ini::IniReader::new();
        let roots = [status::create, target::create, contact_list::create]
            .map(|create| create(ini, &mut ui).and_then(|i| i.window()).expect("made"));
        for _ in 0..60 {
            ui.update_all(1.0 / 30.0);
        }
        (ui, roots)
    };
    // Each shown control's place and what the cursor finds there.
    let places = |ui: &mut Ui, roots: [NodeId; 3]| {
        let mut out = Vec::new();
        for root in roots {
            for id in ui.children(root) {
                let node = ui.node(id).unwrap();
                if node.flags & VISIBLE == 0 {
                    continue;
                }
                let (name, offset) = (node.name().to_vec(), node.position);
                let Some(control) = ui.win_control(id) else {
                    continue;
                };
                let at = neuron_core::math::Vector::new(
                    offset.x + control.offset.x,
                    offset.y + control.offset.y,
                    offset.z + control.offset.z,
                );
                let shift = ui.shift_pixels_for(id);
                let (x, y, _) = ui
                    .with_shift(shift, |ui| ui.camera.project(at))
                    .expect("on the screen");
                ui.cursor = (x.round() as i32, y.round() as i32);
                let _ = ui.handle(neuron_client::ui::message::Input::Move {
                    x: ui.cursor.0,
                    y: ui.cursor.1,
                });
                let found = ui.hover().and_then(|h| ui.node(h));
                out.push((name, x, y, found.map(|n| n.name().to_vec())));
            }
        }
        out
    };
    for (width, height) in [
        (1024, 768),
        (1440, 1080),
        (1280, 800),
        (1920, 1200),
        (1280, 720),
        (1366, 768),
        (1920, 1080),
        (2560, 1440),
        (2560, 1080),
        (3440, 1440),
    ] {
        let narrow = height * 4 / 3;
        let (mut plain, roots) = load(narrow, height);
        let expected = places(&mut plain, roots);
        let (mut wide, roots) = load(width, height);
        let found = places(&mut wide, roots);
        assert_eq!(expected.len(), found.len());
        assert!(expected.len() > 10, "{}", expected.len());
        let mut picked = 0;
        for (e, f) in expected.iter().zip(&found) {
            let name = String::from_utf8_lossy(&e.0).into_owned();
            // The windows on the right end at the right edge.
            let right = e.1 > narrow as f32 / 2.0;
            let edge = if right { (width - narrow) as f32 } else { 0.0 };
            let what = format!("{name} at {width}x{height}: {e:?}, {f:?}");
            if width == narrow {
                assert_eq!((e.1.to_bits(), e.2), (f.1.to_bits(), f.2), "{what}");
            }
            assert!((f.1 - e.1 - edge).abs() <= 1.5, "{what}");
            // (1066 is not quite 4:3 of 800.)
            assert!((f.2 - e.2).abs() <= 0.5, "{what}");
            picked += usize::from(e.3.is_some());
            assert_eq!(e.3, f.3, "{what}");
        }
        assert!(picked > 5, "{picked} controls under the cursor");
    }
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

/// PT323: the information window's line of a best path's waypoint, the
/// player's target, is its record's marker (`nn_help.cpp:750`).
#[test]
fn a_targeted_route_waypoint_hands_the_window_its_marker() {
    use crate::best_path::{BestPath, BestPathWaypoint, BestPaths, NavView, PlayerWaypoints};
    use crate::neuronet::help::WaypointLine;
    use game_sim::protocol::fmtstr::FmtStr;

    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../outdir/data/INTERFACE/hud.ini"
    );
    let text = std::fs::read_to_string(path).expect("the master copy's hud.ini");
    let (mut ui, hud, _) = load(&text);
    let mut world = crate::player_behavior::formation_tests::world();
    let me = crate::player_behavior::formation_tests::ship(&mut world, 1);
    let place = crate::player_behavior::formation_tests::ship(&mut world, 13);
    world.get_mut(place).unwrap().simple.type_bits |= 0x200;
    world
        .get_mut(me)
        .and_then(|o| o.as_ship_mut())
        .unwrap()
        .target = Some(place);
    let live = ui
        .registered()
        .find(|&id| ui.widget::<waypoint::HudWaypoint>(id).is_some())
        .expect("the waypoint element");
    let w = ui.widget_mut::<waypoint::HudWaypoint>(live).unwrap();
    (w.active, w.object, w.user, w.index) = (true, Some(13), false, 0);

    let marker = FmtStr::new(waypoint::NAME_IDS);
    let mut best_paths = BestPaths::default();
    let mut path = BestPath::default();
    path.waypoints.push(BestPathWaypoint { marker, state: 0 });
    best_paths.paths.insert(1, path);
    update_flight(
        &mut ui,
        &hud,
        PlayerView {
            nav: Some(NavView {
                waypoints: &PlayerWaypoints::default(),
                best_paths: &best_paths,
                resolver: &mut crate::best_path::BaseResolver::default(),
            }),
            world: Some(&mut world),
            ship: Some(me),
            ..PlayerView::default()
        },
    );
    let panel = hud
        .items
        .iter()
        .find(|i| i.name() == target::SECTION)
        .and_then(|i| i.window())
        .and_then(|id| ui.widget::<target::HudTarget>(id))
        .expect("the target panel");
    let line = panel
        .player_target
        .as_ref()
        .and_then(Option::as_ref)
        .expect("the target's view")
        .info
        .waypoint
        .clone();
    assert!(
        matches!(line, Some(WaypointLine::Route(Some(_)))),
        "{line:?}"
    );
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

/// PT236: with "auto hide maneuver bar" the bar is drawn only while the
/// mouse is over its frame or its tab; the tab, which hangs below the bar's
/// own box, belongs to the bar for the mouse.
#[test]
fn the_maneuver_bar_hides_by_the_option_away_from_the_mouse() {
    use neuron_client::ui::tree::{DrawHost, QuadHost, Widget};
    use neuron_core::math::Vector;
    use std::cell::Cell;
    use std::rc::Rc;

    struct InFlight(f32);
    impl neuron_client::ui::services::UiServices for InFlight {
        fn player_ship(&mut self) -> bool {
            true
        }
        fn perf_option(&mut self, name: &[u8]) -> f32 {
            if name == b"autohide_maneuver_bar" {
                self.0
            } else {
                1.0
            }
        }
    }
    struct Probe(Rc<Cell<u32>>);
    impl Widget for Probe {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
        fn draw(&mut self, _: &mut Ui, _: NodeId, _: &mut dyn DrawHost) {
            self.0.set(self.0.get() + 1);
        }
    }

    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.cursor_drawn = true;
    let ini = &mut neuron_core::ini::IniReader::new();
    let bar = maneuvers::create(ini, &mut ui)
        .and_then(|i| i.window())
        .expect("made");
    let draws = Rc::new(Cell::new(0));
    let probe = ui.alloc(Some(Box::new(Probe(draws.clone()))));
    ui.base_create(probe, Some(bar));
    // The parts stand where `Create` put them; without the meshes of the
    // data the boxes are given here.
    let half = Vector::new(0.05, 0.02, 0.0);
    let parts = {
        let bar = ui.widget_mut::<maneuvers::HudManeuvers>(bar).unwrap();
        (bar.frame_half_extents, bar.tab_half_extents) = (half, half);
        [bar.frame.expect("the frame"), bar.tab.expect("the tab")]
    };
    let place = |ui: &Ui, id: NodeId| {
        let at = ui.node(id).unwrap().position;
        let offset = ui.win_control(id).unwrap().offset;
        Vector::new(at.x + offset.x, at.y + offset.y, at.z + offset.z)
    };
    let away = Vector::new(0.4, -0.3, -1.0);
    let rays = [place(&ui, parts[0]), place(&ui, parts[1]), away];
    for (option, shown) in [(0.0, [true; 3]), (1.0, [true, true, false])] {
        ui.services = Box::new(InFlight(option));
        for (ray, shown) in rays.into_iter().zip(shown) {
            ui.set_mouse_ray(ray);
            draws.set(0);
            ui.draw_node(bar, &mut QuadHost::default());
            assert_eq!(draws.get() == 1, shown, "option {option}, ray {ray:?}");
        }
    }
    let tab = rays[1];
    assert!(ui.with_widget(bar, false, |w, ui| w.hit_test(ui, bar, tab)));
    assert!(!ui.with_widget(bar, false, |w, ui| w.hit_test(ui, bar, away)));
}
