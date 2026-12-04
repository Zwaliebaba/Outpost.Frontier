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
    assert_eq!(on_event(&mut ui, other, 0xbb, &record, 0), None);
    assert_eq!(ui.pending_requests(), 0);
    for node in [panel, status] {
        assert!(on_event(&mut ui, node, 0xbb, &record, 0).is_some());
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
