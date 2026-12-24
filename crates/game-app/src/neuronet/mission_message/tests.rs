use super::*;
use neuron_client::ui::widescreen::Surface;

fn ui() -> Ui {
    let mut ui = Ui::new(Surface::new(1024, 768));
    register(&mut ui.factory);
    super::super::main_button::register(&mut ui.factory);
    ui
}

fn names(ui: &Ui, id: NodeId) -> Vec<String> {
    ui.children(id)
        .into_iter()
        .filter_map(|c| ui.node(c))
        .map(|n| String::from_utf8_lossy(n.name()).into_owned())
        .collect()
}

fn window(ui: &Ui, id: NodeId) -> &NeuroNetMissionMessage {
    ui.widget::<NeuroNetMissionMessage>(id).expect("the window")
}

/// The client's requests the window made, in order (drained as the
/// client's serving does, decision O70).
fn requests(ui: &mut Ui) -> Vec<ClientRequest> {
    let mut out = Vec::new();
    ui.drain_requests(&mut |_, r| {
        if let Ok(r) = r.downcast::<ClientRequest>() {
            out.push(*r);
        }
    });
    out
}

fn pop_up(ui: &mut Ui, buttons: u32, docked: bool) -> NodeId {
    let w = NeuroNetMissionMessage::pop_up(FmtStr::default(), FmtStr::default(), buttons, docked);
    open(ui, w).expect("the window")
}

#[test]
fn a_pop_up_in_space_pauses_and_makes_its_buttons_in_order() {
    let mut ui = ui();
    ui.cursor_drawn = false;
    let id = pop_up(&mut ui, 0xf, false);
    assert_eq!(find(&ui), Some(id));
    assert_eq!(
        names(&ui, id),
        [
            "MissionMessageTitle",
            "MMYesButton",
            "MMYesText",
            "MMNoButton",
            "MMNoText",
            "MMLaterButton",
            "MMLaterText",
            "MissionCloseButton",
            "MMOkButton",
            "MMOkText",
            "MissionMessageText",
        ]
    );
    let w = window(&ui, id);
    assert!(w.paused_game && !w.saved_cursor_draw_flag);
    assert!(ui.cursor_drawn);
    let n = ui.node(id).expect("the node");
    assert_eq!((n.draw_layer, n.draw_sub_layer), (1, 6));
}

#[test]
fn a_docked_pop_up_without_buttons_has_no_close_box_and_does_not_pause() {
    let mut ui = ui();
    ui.cursor_drawn = false;
    let id = pop_up(&mut ui, 0, true);
    assert_eq!(
        names(&ui, id),
        ["MissionMessageTitle", "MissionMessageText"]
    );
    let w = window(&ui, id);
    assert!(!w.paused_game && w.close_button.is_none());
    // The cursor is drawn all the same.
    assert!(ui.cursor_drawn);
    // A click from anything else is not taken.
    let title = w.title.expect("the title");
    assert!(!click(&mut ui, id, title));
    assert_eq!(requests(&mut ui), []);
}

#[test]
fn each_button_answers_with_its_bit() {
    for (pick, answer) in [(0, 1), (1, 2), (2, 4), (3, 8), (4, 8)] {
        let mut ui = ui();
        let id = pop_up(&mut ui, 0xf, true);
        let w = window(&ui, id);
        let button = [
            w.yes_button,
            w.no_button,
            w.later_button,
            w.ok_button,
            w.close_button,
        ][pick]
            .expect("the button");
        assert!(click(&mut ui, id, button));
        // A closed window takes no second click.
        assert!(!click(&mut ui, id, button));
        // Yes, No and Later answer, then the flag goes down; Ok and the
        // close box take the flag down first, then a pop-up answers 8 with
        // the flag down again. Then the window's delete.
        let expected = if answer == BUTTON_OK {
            vec![
                ClientRequest::NnScreenDown,
                ClientRequest::PopUpAnswer(answer),
                ClientRequest::NnScreenDown,
                ClientRequest::DeleteMissionMessage(id),
            ]
        } else {
            vec![
                ClientRequest::PopUpAnswer(answer),
                ClientRequest::NnScreenDown,
                ClientRequest::DeleteMissionMessage(id),
            ]
        };
        assert_eq!(requests(&mut ui), expected);
        assert!(window(&ui, id).closed && !window(&ui, id).paused_game);
    }
}

#[test]
fn an_open_bar_panel_takes_an_unpaused_pop_up_down_with_later() {
    for paused in [false, true] {
        let mut ui = ui();
        let mut bar = None;
        super::super::main_button::system_init(&mut ui, &mut bar, true, true);
        let bar = bar.expect("the bar");
        let id = pop_up(&mut ui, 1, !paused);
        let button = ui.children(bar)[0];
        if let Some(b) = ui.widget_mut::<super::super::main_button::NnMainButton>(bar) {
            b.open_button = Some(button);
        }
        ui.update_all(0.0);
        assert_eq!(window(&ui, id).paused_game, paused);
        // The bar's update asks for the story star's tick first (it is
        // updated first), then the message answers "later" and goes.
        let mut expected = vec![ClientRequest::StoryStarTick];
        if !paused {
            expected.push(ClientRequest::PopUpAnswer(BUTTON_LATER));
            expected.push(ClientRequest::DeleteMissionMessage(id));
        }
        assert_eq!(requests(&mut ui), expected);
    }
}

/// PT213: the message closes the panel the bar has open as it comes, so
/// that neither stands over the other and an unpaused one is not answered
/// "later" by its first update.
#[test]
fn a_message_closes_the_bars_open_panel() {
    use super::super::main_button::{NnMainButton, system_init};
    let mut ui = ui();
    let mut bar = None;
    system_init(&mut ui, &mut bar, true, true);
    let bar = bar.expect("the bar");
    let button = ui.children(bar)[0];
    if let Some(b) = ui.widget_mut::<NnMainButton>(bar) {
        b.open_button = Some(button);
        b.open_panel_id = super::super::inventory::PANEL_ID;
    }
    let id = pop_up(&mut ui, 1, true);
    let open = |ui: &Ui| ui.widget::<NnMainButton>(bar).and_then(|b| b.open_button);
    assert_eq!(open(&ui), None);
    ui.update_all(0.0);
    assert!(!window(&ui, id).closed, "the message stays");
}

fn scan_notice(ui: &mut Ui, pilot: Option<&str>) -> NodeId {
    let pilot = pilot.map(|p| p.encode_utf16().collect());
    let w = NeuroNetMissionMessage::scan_notice(FmtStr::new(0x51e), pilot);
    open(ui, w).expect("the window")
}

#[test]
fn a_scan_notice_has_the_close_box_drop_cargo_and_cancel() {
    let mut ui = ui();
    ui.cursor_drawn = false;
    let id = scan_notice(&mut ui, Some("Juni"));
    assert_eq!(
        names(&ui, id),
        [
            "MissionCloseButton",
            "MissionMessageTitle",
            "DropCargoButton",
            "DropCargoText",
            "DCCancelButton",
            "DCCancelText",
            "MissionMessageText",
        ]
    );
    let w = window(&ui, id);
    assert!(!w.paused_game);
    // The notice leaves the cursor alone.
    assert!(!ui.cursor_drawn);
}

#[test]
fn the_scan_notice_buttons_drop_cancel_or_close() {
    for pick in 0..3 {
        let mut ui = ui();
        let id = scan_notice(&mut ui, None);
        let w = window(&ui, id);
        let button = [w.drop_cargo_button, w.cancel_button, w.close_button][pick].expect("button");
        assert!(click(&mut ui, id, button));
        let expected = match pick {
            0 => vec![
                ClientRequest::DropScannedCargo,
                ClientRequest::DeleteMissionMessage(id),
            ],
            1 => vec![ClientRequest::DeleteMissionMessage(id)],
            // The close box: the flag down; a notice answers nothing.
            _ => vec![
                ClientRequest::NnScreenDown,
                ClientRequest::DeleteMissionMessage(id),
            ],
        };
        assert_eq!(requests(&mut ui), expected);
    }
}

#[test]
fn the_scan_notice_closes_after_twenty_seconds_or_at_once_without_its_scanner() {
    let mut first = ui();
    let ui = &mut first;
    let id = scan_notice(ui, None);
    for _ in 0..19 {
        ui.update_all(1.0);
    }
    assert!(!window(ui, id).closed);
    // 20 seconds is not past 20.
    ui.update_all(1.0);
    assert!(!window(ui, id).closed);
    ui.update_all(0.001);
    assert!(window(ui, id).closed);

    let mut ui = super::tests::ui();
    let id = scan_notice(&mut ui, None);
    if let Some(w) = ui.widget_mut::<NeuroNetMissionMessage>(id) {
        w.scanner_ok = false;
    }
    // A frame without time keeps it to the compare: 20 is not past 20.
    ui.update_all(0.0);
    assert!(!window(&ui, id).closed);
    ui.update_all(0.016);
    assert!(window(&ui, id).closed);
}

/// A mesh whose engine instance is the loader's count when it was loaded,
/// with a box of half extents {0.4, 0.3}.
struct CountedMesh {
    instance: u32,
    transform: neuron_core::math::Transform,
}

impl neuron_client::ui::control::ControlMesh for CountedMesh {
    fn transform(&self) -> neuron_core::math::Transform {
        self.transform
    }
    fn set_position(&mut self, position: Vector) {
        self.transform.translation = position;
    }
    fn set_orientation(&mut self, orientation: neuron_core::math::Matrix) {
        self.transform.rotation = orientation;
    }
    fn set_transform(&mut self, transform: neuron_core::math::Transform) {
        self.transform = transform;
    }
    fn hardpoint(&self, _: &[u8]) -> Option<neuron_core::math::Transform> {
        None
    }
    fn aabb(&self) -> Option<[f32; 6]> {
        Some([0.4, -0.4, 0.3, -0.3, 0.0, 0.0])
    }
    fn engine_instance(&self) -> Option<u32> {
        Some(self.instance)
    }
}

/// A loader that numbers the meshes it gives and keeps their paths.
struct CountingLoader(std::rc::Rc<std::cell::RefCell<Vec<Vec<u8>>>>);

impl neuron_client::ui::control::MeshLoader for CountingLoader {
    fn load(
        &mut self,
        path: &[u8],
        _: &[u8],
    ) -> Option<Box<dyn neuron_client::ui::control::ControlMesh>> {
        let mut paths = self.0.borrow_mut();
        paths.push(path.to_vec());
        Some(Box::new(CountedMesh {
            instance: u32::try_from(paths.len() - 1).expect("few meshes"),
            transform: neuron_core::math::Transform::IDENTITY,
        }))
    }
}

/// A draw host that keeps the submitted instances and their passes in
/// order.
#[derive(Default)]
struct MeshHost {
    quads: neuron_client::ui::quad_batch::QuadBatcher,
    meshes: Vec<(u32, neuron_client::ui::tree::MeshPass)>,
}

impl DrawHost for MeshHost {
    fn quads(&mut self) -> &mut neuron_client::ui::quad_batch::QuadBatcher {
        &mut self.quads
    }
    fn submit_mesh(
        &mut self,
        mesh: &dyn neuron_client::ui::control::ControlMesh,
        pass: neuron_client::ui::tree::MeshPass,
    ) {
        self.meshes
            .push((mesh.engine_instance().expect("an instance"), pass));
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

fn ui_with_meshes() -> (Ui, std::rc::Rc<std::cell::RefCell<Vec<Vec<u8>>>>) {
    let mut ui = ui();
    let paths = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    ui.mesh_loader = Some(Box::new(CountingLoader(paths.clone())));
    (ui, paths)
}

/// `Create` gives the window the info window's frame mesh first (its half
/// extents from the mesh's box) and the close box its x; the frame sits at
/// the window's offset {0, 0.076, -1.288}.
#[test]
fn the_window_has_the_info_window_frame_and_its_extents() {
    let (mut ui, paths) = ui_with_meshes();
    let id = pop_up(&mut ui, BUTTON_OK, true);
    assert_eq!(
        *paths.borrow(),
        [FRAME_MESH.to_vec(), CLOSE_MESH.to_vec()],
        "the frame, then the close box's x"
    );
    let w = window(&ui, id);
    assert_eq!(w.control.mesh_path, FRAME_MESH);
    assert_eq!(w.control.half_extents, v(0.4, 0.3, 0.0));
    let offset = v(0.0, bits(0x3d9b_a5e3), bits(0xbfa4_dd2f));
    assert_eq!(w.control.offset, offset);
    let frame = w.control.mesh.as_ref().expect("the frame mesh");
    assert_eq!(frame.position(), offset);
    let close = w.close_button.expect("the close box");
    let close = ui.win_control(close).expect("its control");
    assert_eq!(close.mesh_path, CLOSE_MESH);
}

/// `Draw` is `WinControl::Draw` under the cursor gate: the frame mesh in
/// the HUD chrome tint before any child (the close box's x), so the panel
/// lies behind the title, the text and the buttons; nothing while the
/// cursor is hidden or once the window closed.
#[test]
fn the_draw_puts_the_frame_under_the_children() {
    use neuron_client::ui::tree::MeshPass;
    let (mut ui, _) = ui_with_meshes();
    let id = pop_up(&mut ui, BUTTON_OK, true);
    let body = MeshPass::Body {
        tint: neuron_client::ui::pulse::HUD_CHROME_RGBA,
        front_cull: false,
        scale: 1.0,
    };
    let mut host = MeshHost::default();
    ui.draw_node(id, &mut host);
    assert_eq!(host.meshes.first(), Some(&(0, body)), "the frame first");
    assert!(
        host.meshes[1..].iter().any(|&(instance, _)| instance == 1),
        "the close box after it: {:?}",
        host.meshes
    );
    assert!(host.meshes[1..].iter().all(|&(instance, _)| instance != 0));

    ui.cursor_drawn = false;
    let mut hidden = MeshHost::default();
    ui.draw_node(id, &mut hidden);
    assert!(hidden.meshes.is_empty());

    ui.cursor_drawn = true;
    let ok = window(&ui, id).ok_button.expect("Ok");
    assert!(click(&mut ui, id, ok));
    let mut closed = MeshHost::default();
    ui.draw_node(id, &mut closed);
    assert!(closed.meshes.is_empty());
}
