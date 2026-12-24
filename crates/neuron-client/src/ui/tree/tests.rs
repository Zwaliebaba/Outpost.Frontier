use std::cell::RefCell;
use std::rc::Rc;

use super::*;
use crate::ui::control::{PlainControl, base, load_ini, ray_hits_box};
use crate::ui::message::{ButtonAction, MSG_HIDE, MSG_SHOW};
use crate::ui::page::{MasterWin, PageDesc, page_frame};

type Log = Rc<RefCell<Vec<String>>>;

/// A widget that logs its calls and is hit when the ray's x is inside
/// `[lo, hi]`.
struct Probe {
    tag: &'static str,
    log: Log,
    hit: (f32, f32),
    takes_mouse: bool,
    takes_keys: bool,
}

impl Probe {
    fn boxed(tag: &'static str, log: &Log, hit: (f32, f32)) -> Box<Probe> {
        Box::new(Probe {
            tag,
            log: Rc::clone(log),
            hit,
            takes_mouse: true,
            takes_keys: false,
        })
    }

    fn note(&self, what: &str) {
        self.log.borrow_mut().push(format!("{}:{what}", self.tag));
    }
}

impl Widget for Probe {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn hit_test(&mut self, _ui: &mut Ui, _id: NodeId, ray: Vector) -> bool {
        ray.x >= self.hit.0 && ray.x <= self.hit.1
    }
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        self.note("update");
        ui.base_update(id);
    }
    fn update_inactive(&mut self, ui: &mut Ui, id: NodeId) {
        self.note("inactive");
        ui.base_update_inactive(id);
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        self.note("draw");
        ui.draw_children(id, host);
    }
    fn mouse_enter(&mut self, _ui: &mut Ui, _id: NodeId, _ray: Vector) {
        self.note("enter");
    }
    fn mouse_leave(&mut self, _ui: &mut Ui, _id: NodeId, _ray: Vector) {
        self.note("leave");
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        self.note(&format!("button{}", event.field1()));
        if self.takes_mouse {
            true
        } else {
            ui.base_mouse_event(id, event)
        }
    }
    fn key_event(&mut self, _ui: &mut Ui, _id: NodeId, key: u32, mods: &mut KeyMods) -> bool {
        self.note(&format!("key{key:x}/{:x}", mods.0));
        self.takes_keys
    }
    fn wheel(&mut self, _ui: &mut Ui, _id: NodeId, delta: i32) -> bool {
        self.note(&format!("wheel{delta}"));
        true
    }
}

fn ui() -> Ui {
    Ui::new(Surface::new(800, 600))
}

fn make(ui: &mut Ui, w: Box<dyn Widget>, parent: Option<NodeId>) -> NodeId {
    ui.create(w, None, parent, &mut Payload::None).unwrap()
}

fn taken(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

#[test]
fn creation_registers_in_order_and_links_children() {
    let mut ui = ui();
    let log = Log::default();
    let root = make(&mut ui, Probe::boxed("root", &log, (0.0, 0.0)), None);
    let a = make(&mut ui, Probe::boxed("a", &log, (0.0, 0.0)), Some(root));
    let b = make(&mut ui, Probe::boxed("b", &log, (0.0, 0.0)), Some(root));
    assert_eq!(ui.registered().collect::<Vec<_>>(), vec![root, a, b]);
    assert_eq!(ui.children(root), vec![a, b]);
    assert_eq!(ui.node(a).unwrap().flags, PICKABLE | ACTIVE | VISIBLE);
    assert!(ui.is_descendant_of(b, root));
    ui.reparent(a, Some(b));
    assert_eq!(ui.children(root), vec![b]);
    assert_eq!(ui.root_of(a), root);
    ui.node_mut(a)
        .unwrap()
        .set_name(Some(b"Some.Name.That.Is.Longer.Than.31"));
    assert_eq!(
        ui.node(a).unwrap().name(),
        b"Some.Name.That.Is.Longer.Than.3"
    );
    assert_eq!(ui.find_by_name(b"some.name.that.is.longer.than.3"), Some(a));
}

#[test]
fn destroy_unregisters_and_the_update_drains() {
    let mut ui = ui();
    let log = Log::default();
    let root = make(&mut ui, Probe::boxed("root", &log, (0.0, 0.0)), None);
    let child = make(&mut ui, Probe::boxed("child", &log, (0.0, 0.0)), Some(root));
    ui.set_key_focus(Some(child));
    ui.destroy(root);
    assert_eq!(ui.flags(root) & (ACTIVE | VISIBLE), 0);
    assert_ne!(ui.flags(child) & UNREGISTERED, 0);
    assert_eq!(ui.key_focus(), None);
    assert_eq!(ui.parent(child), None);
    // Nulled until the next update.
    assert_eq!(ui.registry.len(), 2);
    ui.update_all(0.0);
    assert_eq!(ui.registry.len(), 0);
    // Both stay allocated until deleted.
    assert_eq!(ui.live_count(), 2);
    ui.delete(child);
    ui.delete(root);
    assert_eq!(ui.live_count(), 0);
    assert!(!ui.contains(root));
}

#[test]
fn picks_prefer_depth_then_priority_then_z() {
    let mut ui = ui();
    let log = Log::default();
    let root = make(&mut ui, Probe::boxed("root", &log, (-1.0, 1.0)), None);
    let child = make(
        &mut ui,
        Probe::boxed("child", &log, (-1.0, 0.0)),
        Some(root),
    );
    let ray_left = Vector::new(-0.5, 0.0, -1.0);
    let ray_right = Vector::new(0.5, 0.0, -1.0);
    assert_eq!(ui.pick(ray_left), Some(child));
    assert_eq!(ui.pick(ray_right), Some(root));
    // An explicit priority wins over depth.
    ui.node_mut(root).unwrap().hit_priority = 5;
    assert_eq!(ui.pick(ray_left), Some(root));
    ui.node_mut(root).unwrap().hit_priority = 0;
    // A sibling of equal depth wins only with a larger z.
    let sibling = make(&mut ui, Probe::boxed("sib", &log, (-1.0, 0.0)), Some(root));
    assert_eq!(ui.pick(ray_left), Some(child));
    ui.node_mut(sibling).unwrap().position.z = 0.5;
    assert_eq!(ui.pick(ray_left), Some(sibling));
    // An invisible ancestor hides the subtree; inactive objects are skipped.
    ui.node_mut(root).unwrap().flags &= !VISIBLE;
    assert_eq!(ui.pick(ray_left), None);
    ui.node_mut(root).unwrap().flags |= VISIBLE;
    ui.node_mut(sibling).unwrap().flags &= !ACTIVE;
    assert_eq!(ui.pick(ray_left), Some(child));
    assert_eq!(ui.pick_within(child, ray_right), None);
    assert_eq!(ui.pick_within(root, ray_right), Some(root));
}

#[test]
fn hover_moves_with_the_mouse() {
    let mut ui = ui();
    let log = Log::default();
    let left = make(&mut ui, Probe::boxed("left", &log, (-1.0, -0.01)), None);
    let _right = make(&mut ui, Probe::boxed("right", &log, (0.01, 1.0)), None);
    assert!(ui.handle(Input::Move { x: 100, y: 300 }));
    assert_eq!(ui.hover(), Some(left));
    assert_eq!(taken(&log), vec!["left:enter"]);
    assert!(ui.stored_mouse_ray().x < 0.0);
    ui.handle(Input::Move { x: 700, y: 300 });
    assert_eq!(taken(&log), vec!["left:leave", "right:enter"]);
    // The frame's pick runs only while the cursor is drawn.
    ui.cursor_drawn = false;
    ui.update_all(0.0);
    assert_eq!(ui.hover(), None);
    assert_eq!(
        taken(&log),
        vec!["right:leave", "left:update", "right:update"]
    );
}

#[test]
fn buttons_go_down_the_capture_stack_then_to_the_pick() {
    let mut ui = ui();
    let log = Log::default();
    let dialog = make(&mut ui, Probe::boxed("dialog", &log, (-0.2, 0.2)), None);
    let ok = make(&mut ui, Probe::boxed("ok", &log, (-0.1, 0.0)), Some(dialog));
    let behind = make(&mut ui, Probe::boxed("behind", &log, (-1.0, 1.0)), None);
    ui.handle(Input::Move { x: 380, y: 300 });
    taken(&log);
    ui.push_capture(dialog);
    let down = Input::Button(MouseButton::LEFT_DOWN);
    assert!(ui.handle(down));
    assert_eq!(taken(&log), vec!["ok:button2"]);
    // A miss inside the capture goes to the capture itself.
    ui.handle(Input::Move { x: 700, y: 300 });
    taken(&log);
    assert!(ui.handle(down));
    assert_eq!(taken(&log), vec!["dialog:button2"]);
    // Without the capture the pick (the deepest hit) takes it.
    ui.remove_capture(dialog);
    ui.handle(Input::Move { x: 380, y: 300 });
    taken(&log);
    ui.handle(down);
    assert_eq!(taken(&log), vec!["ok:button2"]);
    // An object that declines hands the event to its parent.
    ui.widget_mut::<Probe>(ok).unwrap().takes_mouse = false;
    ui.handle(Input::Button(MouseButton {
        index: 0,
        action: ButtonAction::DoubleClick,
    }));
    assert_eq!(taken(&log), vec!["ok:button3", "dialog:button3"]);
    let _ = behind;
}

#[test]
fn the_capture_stack_moves_an_object_to_the_head() {
    let mut ui = ui();
    let a = ui.create_plain(None);
    let b = ui.create_plain(None);
    ui.push_capture(a);
    ui.push_capture(b);
    ui.push_capture(a);
    assert_eq!(ui.capture_stack(), &[a, b]);
    ui.remove_capture(a);
    assert_eq!(ui.capture(), Some(b));
    // Unregistering the head drops the whole stack, as in the reference.
    ui.push_capture(a);
    ui.destroy(a);
    assert!(ui.capture_stack().is_empty());
}

#[test]
fn keys_go_to_the_focus_or_in_registry_order() {
    let mut ui = ui();
    let log = Log::default();
    let a = make(&mut ui, Probe::boxed("a", &log, (0.0, 0.0)), None);
    let b = make(&mut ui, Probe::boxed("b", &log, (0.0, 0.0)), None);
    let c = make(&mut ui, Probe::boxed("c", &log, (0.0, 0.0)), None);
    ui.widget_mut::<Probe>(b).unwrap().takes_keys = true;
    let mods = KeyMods::from_record(true, 1);
    assert!(ui.handle(Input::Key { key: 0x41, mods }));
    assert_eq!(taken(&log), vec!["a:key41/6", "b:key41/6"]);
    ui.set_key_focus(Some(c));
    assert!(!ui.handle(Input::Key { key: 0x41, mods }));
    assert_eq!(taken(&log), vec!["c:key41/6"]);
    let _ = a;
}

#[test]
fn the_wheel_goes_to_the_capture_or_the_pick() {
    let mut ui = ui();
    let log = Log::default();
    let a = make(&mut ui, Probe::boxed("a", &log, (-1.0, 1.0)), None);
    let b = make(&mut ui, Probe::boxed("b", &log, (5.0, 5.0)), None);
    ui.handle(Input::Move { x: 400, y: 300 });
    taken(&log);
    assert!(ui.handle(Input::Wheel(-2)));
    ui.push_capture(b);
    ui.handle(Input::Wheel(3));
    assert_eq!(taken(&log), vec!["a:wheel-2", "b:wheel3"]);
    let _ = a;
}

#[test]
fn the_modal_count_updates_only_the_captured_control() {
    let mut ui = ui();
    let log = Log::default();
    let _a = make(&mut ui, Probe::boxed("a", &log, (0.0, 0.0)), None);
    let dialog = make(&mut ui, Box::new(PlainControl::default()), None);
    ui.cursor_drawn = false;
    ui.update_all(0.0);
    assert_eq!(taken(&log), vec!["a:update"]);
    ui.with_widget(dialog, (), |w, ui| {
        base::capture_mouse(ui, dialog, w.win_control_mut().unwrap());
    });
    assert!(ui.any_captured());
    ui.modal_capture_count = 1;
    ui.update_all(0.0);
    assert!(taken(&log).is_empty());
    ui.modal_capture_count = 0;
    ui.update_all(0.0);
    assert_eq!(taken(&log), vec!["a:update"]);
}

#[test]
fn inactive_children_update_inactive() {
    let mut ui = ui();
    let log = Log::default();
    let root = make(&mut ui, Probe::boxed("root", &log, (0.0, 0.0)), None);
    let a = make(&mut ui, Probe::boxed("a", &log, (0.0, 0.0)), Some(root));
    let _b = make(&mut ui, Probe::boxed("b", &log, (0.0, 0.0)), Some(root));
    ui.node_mut(a).unwrap().flags &= !ACTIVE;
    ui.cursor_drawn = false;
    ui.update_all(0.0);
    assert_eq!(taken(&log), vec!["root:update", "a:inactive", "b:update"]);
}

#[test]
fn roots_draw_by_layer_z_and_sub_layer() {
    let mut ui = ui();
    let log = Log::default();
    let setup = |ui: &mut Ui, tag, layer, z, sub| {
        let id = make(ui, Probe::boxed(tag, &log, (0.0, 0.0)), None);
        let n = ui.node_mut(id).unwrap();
        n.draw_layer = layer;
        n.position.z = z;
        n.draw_sub_layer = sub;
        id
    };
    setup(&mut ui, "late", 3, 0.0, 0);
    setup(&mut ui, "now", 0, 0.0, 5);
    setup(&mut ui, "far", 2, -1.0, 0);
    setup(&mut ui, "near", 2, 1.0, 0);
    setup(&mut ui, "sub1", 1, 0.0, 1);
    let hidden = setup(&mut ui, "hidden", 1, 0.0, 0);
    ui.node_mut(hidden).unwrap().flags &= !VISIBLE;
    let mut host = QuadHost::default();
    ui.draw_all(&mut host);
    assert_eq!(
        taken(&log),
        vec![
            "now:draw",
            "far:draw",
            "near:draw",
            "late:draw",
            "sub1:draw"
        ]
    );
}

#[test]
fn broadcasts_show_and_hide_controls() {
    let mut ui = ui();
    let parent = make(&mut ui, Box::new(PlainControl::default()), None);
    let child = make(&mut ui, Box::new(PlainControl::default()), Some(parent));
    ui.set_position(parent, Vector::new(1.0, 2.0, 3.0));
    assert_eq!(ui.node(child).unwrap().position, Vector::new(1.0, 2.0, 3.0));
    // The parent takes the broadcast first.
    assert!(ui.broadcast(MSG_HIDE, 0, 0));
    assert_eq!(ui.flags(parent) & VISIBLE, 0);
    assert_ne!(ui.flags(child) & VISIBLE, 0);
    assert!(ui.send_broadcast(child, MSG_HIDE, 0, 0));
    assert!(ui.send_broadcast(parent, MSG_SHOW, 0, 0));
    assert_ne!(ui.flags(parent) & VISIBLE, 0);
    assert!(!ui.broadcast(0x1234, 0, 0));
}

#[test]
fn control_hit_boxes_and_tooltips() {
    let half = Vector::new(0.1, 0.05, 0.0);
    let at = Transform::new(Matrix::IDENTITY, Vector::new(0.0, 0.0, -1.0));
    assert!(ray_hits_box(half, &at, Vector::new(0.05, 0.0, -1.0)));
    assert!(!ray_hits_box(half, &at, Vector::new(0.2, 0.0, -1.0)));
    // Strict inside: the edge misses.
    assert!(!ray_hits_box(half, &at, Vector::new(0.1, 0.0, -1.0)));
    assert!(!ray_hits_box(
        Vector::ZERO,
        &at,
        Vector::new(0.0, 0.0, -1.0)
    ));

    let mut ui = ui();
    let id = make(&mut ui, Box::new(PlainControl::default()), None);
    {
        let c = ui.win_control_mut(id).unwrap();
        c.half_extents = half;
        c.offset = Vector::new(0.0, 0.0, -1.0);
        c.tooltip_ids = 77;
    }
    // The centre pixel looks along -z.
    ui.handle(Input::Move { x: 400, y: 300 });
    assert_eq!(ui.hover(), Some(id));
    let requests = ui.take_tooltip_requests();
    assert_eq!(requests, vec![ToolTipRequest { owner: id, ids: 77 }]);
    assert!(ui.handle(Input::Button(MouseButton::LEFT_DOWN)));
}

#[test]
fn base_frame_ini_builds_children_through_the_factory() {
    let ini = b"[BaseFrame]\nbehavior = \nmesh = \noffset = 0, 0.349999994, -1\n\
mouse_size = 0.1, 0.2, 0\nno_z_enable = 1\nz_order = 3\ntooltip = 12\nsubcontrol = A\n\n\
[NavBar]\nEquipment = x.3db\n\n[ChildOne]\nclass_name = WinControl\n\n\
[ChildTwo]\nfoo = 1\nclass_name = WinControl\n\n[Unknown]\nclass_name = NoSuchClass\n";
    let mut ui = ui();
    let id = make(&mut ui, Box::new(PlainControl::default()), None);
    let mut reader = neuron_core::ini::IniReader::new();
    assert!(reader.open_memory(ini));
    load_ini(&mut ui, id, &mut reader);
    let c = ui.win_control(id).unwrap();
    assert_eq!(
        c.offset,
        Vector::new(0.0, f32::from_bits(0x3EB3_3333), -1.0)
    );
    assert_eq!(c.half_extents, Vector::new(0.1, 0.2, 0.0));
    assert!(c.no_z_enable);
    assert_eq!(c.tooltip_ids, 12);
    assert_eq!(ui.node(id).unwrap().draw_layer, 3);
    let names: Vec<Vec<u8>> = ui
        .children(id)
        .iter()
        .map(|&c| ui.node(c).unwrap().name().to_vec())
        .collect();
    assert_eq!(names, vec![b"ChildOne".to_vec(), b"ChildTwo".to_vec()]);
    let child = ui.children(id)[0];
    assert_eq!(ui.node(child).unwrap().class_name, Some("WinControl"));
    assert_eq!(
        crate::ui::control::find_child(&ui, id, b"ChildTwo"),
        Some(ui.children(id)[1])
    );
    // Deleting the control deletes its children.
    ui.delete(id);
    assert_eq!(ui.live_count(), 0);
}

#[test]
fn base_frame_children_find_their_parent_and_the_hook_sees_the_load() {
    // `WinControl::LoadIni` builds the children with the control in its
    // node: a button's empty hardpoint asks the parent, whose answer is the
    // parent's offset (`GetHardpointTransform` without a mesh), and its
    // position includes it, also after its siblings' `Create` placed the
    // parent again.
    let ini = b"[BaseFrame]\noffset = 0, 0.349999994, -1\n\n\
[A]\nclass_name = ButtonControl\nhardpoint = \n\n\
[B]\nclass_name = ButtonControl\nhardpoint = \n";
    let mut ui = ui();
    let loads = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&loads);
    ui.ini_loaded = Some(Box::new(move |ui: &Ui, id, name: &[u8]| {
        seen.borrow_mut()
            .push((id, name.to_vec(), ui.children(id).len()));
    }));
    let id = make(&mut ui, Box::new(PlainControl::default()), None);
    let mut reader = neuron_core::ini::IniReader::new();
    assert!(reader.open(b"bar.ini", ini.to_vec()));
    load_ini(&mut ui, id, &mut reader);
    let offset = Vector::new(0.0, f32::from_bits(0x3EB3_3333), -1.0);
    for child in ui.children(id) {
        assert_eq!(ui.node(child).unwrap().position, offset);
    }
    assert_eq!(*loads.borrow(), vec![(id, b"bar.ini".to_vec(), 2)]);
    // A file without `[BaseFrame]` loads nothing and is not reported.
    let mut reader = neuron_core::ini::IniReader::new();
    assert!(reader.open(b"other.ini", b"[Other]\nx = 1\n".to_vec()));
    load_ini(&mut ui, id, &mut reader);
    assert_eq!(loads.borrow().len(), 1);
}

/// A control that runs `LoadIni` from its own `Create`, through
/// `Ui::lend`.
#[derive(Debug, Default)]
struct LendingControl {
    control: crate::ui::control::WinControl,
    created: bool,
}

impl Widget for LendingControl {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn win_control(&self) -> Option<&crate::ui::control::WinControl> {
        Some(&self.control)
    }
    fn win_control_mut(&mut self) -> Option<&mut crate::ui::control::WinControl> {
        Some(&mut self.control)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        ui.base_create(id, parent);
        let mut reader = neuron_core::ini::IniReader::new();
        assert!(reader.open_memory(
            b"[BaseFrame]\noffset = 1, 2, 3\n\n[A]\nclass_name = ButtonControl\nhardpoint = \n"
        ));
        assert!(
            ui.win_control(id).is_none(),
            "out of its node while it runs"
        );
        assert!(ui.is_win_control(id), "its type known all the same");
        ui.lend(id, self, |ui| load_ini(ui, id, &mut reader));
        self.created = true;
        true
    }
}

#[test]
fn a_lent_widget_keeps_what_the_call_through_its_node_changed() {
    let mut ui = ui();
    let id = make(&mut ui, Box::new(LendingControl::default()), None);
    let w = ui.widget::<LendingControl>(id).unwrap();
    assert!(w.created);
    assert_eq!(w.control.offset, Vector::new(1.0, 2.0, 3.0));
    let child = ui.children(id)[0];
    assert_eq!(ui.node(child).unwrap().position, Vector::new(1.0, 2.0, 3.0));
    // Lending a widget that is not out of its node runs the call only.
    let mut spare = LendingControl::default();
    let mut ran = false;
    ui.lend(id, &mut spare, |_| ran = true);
    assert!(ran);
    assert!(!spare.created);
    assert!(ui.widget::<LendingControl>(id).unwrap().created);
}

#[test]
fn a_master_window_places_its_page_in_the_height_frame() {
    let desc = PageDesc::load(
        b"UIStaticText Title -0.5 0.375 1.0 0.05 \"Hello\"\nUIStaticText Other 0 0 0.5 0.1\n",
    );
    assert!(desc.ok);
    let mut ui = Ui::new(Surface::new(1024, 768));
    let frame = page_frame(&ui);
    let id = MasterWin::open(&mut ui, &desc).unwrap();
    let master = ui.widget::<MasterWin>(id).unwrap();
    let page = master.page.as_ref().unwrap();
    assert_eq!(page.count(), 2);
    assert_eq!(page.widget_name(0), Some(&b"Other"[..]));
    let title = page.find(b"Title").unwrap();
    // The frame scales by the visible height at the near plane.
    let h = frame.rotation.m[0][0];
    assert!(h > 0.0 && frame.rotation.m[1][1] == h);
    assert!((frame.translation.z + 0.1).abs() < 1e-6);
    let n = ui.node(title).unwrap();
    assert_eq!(n.position.x, (-0.5f64 * f64::from(h)) as f32);
    assert_eq!(n.parent(), Some(id));
    let text = ui
        .widget::<crate::ui::controls::text_win::UiStaticText>(title)
        .unwrap();
    assert_eq!(
        text.text_win.text.text(),
        Some(&"Hello".encode_utf16().collect::<Vec<_>>()[..])
    );
    assert_eq!(text.text_win.width, (f64::from(h) * 1.0) as f32);
    // The page's top edge is the top of the surface: y 0.375 * h is near
    // the top pixel row of a 4:3 surface (h / 2 above the centre).
    let (_, y, _) = ui.camera.project(n.position).unwrap();
    assert!(y > 0.0 && y < 100.0);
    // Destroying the window deletes the page's widgets.
    ui.destroy(id);
    ui.delete(id);
    assert_eq!(ui.live_count(), 0);
}

#[test]
fn edge_anchors_shift_the_hit_tests_of_their_windows() {
    let mut ui = Ui::new(Surface::new(1366, 768));
    let id = make(&mut ui, Box::new(PlainControl::default()), None);
    {
        let c = ui.win_control_mut(id).unwrap();
        c.half_extents = Vector::new(0.005, 0.005, 0.0);
        c.offset = Vector::new(0.0, 0.0, -1.0);
    }
    // Without an anchor the control sits in the middle.
    ui.handle(Input::Move { x: 683, y: 384 });
    assert_eq!(ui.hover(), Some(id));
    // Anchored to the right edge it is drawn 171 pixels to the right and
    // picked there.
    ui.node_mut(id).unwrap().anchor = Anchor::Edge(1.0);
    assert_eq!(ui.shift_pixels_for(id), 171.0);
    ui.handle(Input::Move { x: 683, y: 384 });
    assert_eq!(ui.hover(), None);
    ui.handle(Input::Move {
        x: 683 + 171,
        y: 384,
    });
    assert_eq!(ui.hover(), Some(id));
    // A centred child of an anchored window stays in the middle.
    let child = make(&mut ui, Box::new(PlainControl::default()), Some(id));
    ui.node_mut(child).unwrap().anchor = Anchor::Centre;
    assert_eq!(ui.shift_pixels_for(child), 0.0);
    assert_eq!(ui.current_shift(), 0.0);
}

#[test]
fn cursor_requests_keep_the_last_default_and_the_selection_after_it() {
    let mut ui = ui();
    ui.set_mouse_cursor(b"Stretch", false);
    ui.set_mouse_cursor(b"Arrow", true);
    ui.set_mouse_cursor(b"Stretch", false);
    ui.set_mouse_cursor(b"arrow", false);
    assert_eq!(
        ui.cursor_requests,
        [(b"Arrow".to_vec(), true), (b"arrow".to_vec(), false)]
    );
    ui.set_mouse_cursor(b"Cross", true);
    assert_eq!(ui.cursor_requests, [(b"Cross".to_vec(), true)]);
}

/// A mesh that keeps its transform.
struct KeptMesh(Transform);

impl ControlMesh for KeptMesh {
    fn transform(&self) -> Transform {
        self.0
    }
    fn set_position(&mut self, position: Vector) {
        self.0.translation = position;
    }
    fn set_orientation(&mut self, orientation: Matrix) {
        self.0.rotation = orientation;
    }
    fn set_transform(&mut self, transform: Transform) {
        self.0 = transform;
    }
    fn hardpoint(&self, _name: &[u8]) -> Option<Transform> {
        None
    }
}

/// A host that logs each submitted mesh's position and pass.
struct MeshLog {
    quads: QuadBatcher,
    log: Vec<(Vector, MeshPass)>,
}

impl DrawHost for MeshLog {
    fn quads(&mut self) -> &mut QuadBatcher {
        &mut self.quads
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn submit_mesh(&mut self, mesh: &dyn ControlMesh, pass: MeshPass) {
        self.log.push((mesh.position(), pass));
    }
}

#[test]
fn queued_meshes_are_drawn_once_at_the_next_pass_with_their_matrices() {
    let mut ui = Ui::new(Surface::new(800, 600));
    let mesh: SharedMesh = Rc::new(RefCell::new(Box::new(KeptMesh(Transform::IDENTITY))));
    let pass = MeshPass::Holder {
        tint: [1, 2, 3, 4],
        flags: 0,
    };
    for x in [1.0, 2.0] {
        ui.queued_meshes.push(QueuedMesh {
            mesh: Rc::clone(&mesh),
            transform: Transform {
                translation: Vector::new(x, 0.0, -1.0),
                ..Transform::IDENTITY
            },
            pass,
        });
    }
    let mut host = MeshLog {
        quads: QuadBatcher::default(),
        log: Vec::new(),
    };
    ui.draw_all(&mut host);
    assert_eq!(
        host.log,
        [
            (Vector::new(1.0, 0.0, -1.0), pass),
            (Vector::new(2.0, 0.0, -1.0), pass)
        ]
    );
    assert!(ui.queued_meshes.is_empty());
    host.log.clear();
    ui.draw_all(&mut host);
    assert!(host.log.is_empty(), "drawn once");
}

/// Logs its two draws and the flush between them.
#[derive(Default)]
struct OrderLog {
    quads: QuadBatcher,
    log: Vec<String>,
}

impl DrawHost for OrderLog {
    fn quads(&mut self) -> &mut QuadBatcher {
        &mut self.quads
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn flush_before_overlay(&mut self) {
        self.log.push("flush".into());
    }
}

/// A window that logs its draws under its tag.
struct Marker(&'static str);

impl Widget for Marker {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn draw(&mut self, _: &mut Ui, _: NodeId, host: &mut dyn DrawHost) {
        let host = host.as_any_mut().downcast_mut::<OrderLog>().unwrap();
        host.log.push(format!("{} window", self.0));
    }
    fn draw_behind(&mut self, _: &mut Ui, _: NodeId, host: &mut dyn DrawHost) {
        let host = host.as_any_mut().downcast_mut::<OrderLog>().unwrap();
        host.log.push(format!("{} behind", self.0));
    }
}

/// The space scene's own draws and their flush come before every window,
/// whatever the windows' order; without its window nothing is flushed.
#[test]
fn the_first_draw_comes_before_every_window() {
    let mut ui = Ui::new(Surface::new(800, 600));
    let mut window = |tag| {
        let widget = Box::new(Marker(tag));
        ui.create(widget, None, None, &mut Payload::None)
            .expect("a window")
    };
    let (_panel, marks) = (window("panel"), window("marks"));
    ui.draw_first = Some(marks);
    let mut host = OrderLog::default();
    ui.draw_all(&mut host);
    assert_eq!(
        host.log,
        ["marks behind", "flush", "panel window", "marks window"]
    );
    ui.delete(marks);
    host.log.clear();
    ui.draw_all(&mut host);
    assert_eq!(host.log, ["panel window"]);
}

/// A window with a scroll bar that notes the values property 0x3E brings
/// and those of slot 23.
#[derive(Default)]
struct ScrollWindow {
    control: crate::ui::control::WinControl,
    values: Rc<RefCell<Vec<(&'static str, i32)>>>,
    /// Its draw ends with the window deleted.
    dies: bool,
}

impl Widget for ScrollWindow {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn win_control(&self) -> Option<&crate::ui::control::WinControl> {
        Some(&self.control)
    }
    fn win_control_mut(&mut self) -> Option<&mut crate::ui::control::WinControl> {
        Some(&mut self.control)
    }
    fn child_message(&mut self, _: &mut Ui, _: NodeId, message: &ChildMessage) -> bool {
        if let ChildMessage::ScrollChanged { value, .. } = message {
            self.values.borrow_mut().push(("slot 23", *value as i32));
        }
        true
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        ui.draw_children(id, host);
        if self.dies {
            ui.delete_tree(id);
        }
    }
    fn property(&mut self, _: &mut Ui, _: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::ScrollChanged(_, value) => self.values.borrow_mut().push(("0x3e", value)),
            Property::FromChild { msg, .. } => self.values.borrow_mut().push(("child", msg)),
            _ => {}
        }
        0
    }
}

/// PT208: a held arrow steps its bar in the draw the window makes of its
/// children; the window hears of each step in both ways, as it does of a
/// press.
#[test]
fn a_held_arrow_scrolls_its_window() {
    use crate::ui::controls::scroll::UiScroll;
    let mut ui = Ui::new(Surface::new(800, 600));
    ui.frame_time = 1.0 / 30.0;
    let window = Box::new(ScrollWindow::default());
    let values = Rc::clone(&window.values);
    let window = ui
        .create(window, None, None, &mut Payload::None)
        .expect("a window");
    let page = crate::ui::page::EntryPayload::ScrollCycle {
        right: 0.02,
        bottom: 0.3,
        extra: [0.0, 20.0, 5.0, 1.0],
        flag: false,
    };
    let bar = ui
        .create_by_class(
            Some(b"Bar"),
            b"UIScroll",
            Some(window),
            &mut Payload::Page(&page),
        )
        .expect("a bar");
    ui.property(bar, Property::ScrollRange(0, 20));
    let hold = ui.widget_mut::<UiScroll>(bar).expect("the bar");
    (hold.drag_part, hold.repeat_timer) = (1, -0.1);
    values.borrow_mut().clear();
    let mut host = OrderLog::default();
    for step in 1..=3 {
        ui.draw_all(&mut host);
        assert_eq!(*values.borrow(), [("slot 23", step), ("0x3e", step)]);
        values.borrow_mut().clear();
    }
    // A window that goes in the same draw: what waited for it is dropped.
    ui.widget_mut::<ScrollWindow>(window).unwrap().dies = true;
    ui.draw_all(&mut host);
    assert!(!ui.contains(window) && !ui.contains(bar));
    assert_eq!(*values.borrow(), []);
    assert!(ui.pending_child_messages.is_empty());
}

/// PT208: a button held down tells its window as the cursor leaves it and
/// comes back, from the window's own update, so a list's row goes dark and
/// lights again.
#[test]
fn a_held_button_tells_its_window_of_the_cursor() {
    use crate::ui::children::{ButtonInit, create_button_control};
    let mut ui = Ui::new(Surface::new(800, 600));
    ui.cursor_drawn = true;
    let window = Box::new(ScrollWindow::default());
    let values = Rc::clone(&window.values);
    let window = ui
        .create(window, None, None, &mut Payload::None)
        .expect("a window");
    let init = ButtonInit {
        position: Vector::new(0.0, 0.0, -1.0),
        half_extents: Vector::new(0.05, 0.05, 0.0),
        ..ButtonInit::default()
    };
    let button = create_button_control(&mut ui, window, b"Row", None, &init).expect("a button");
    let frame = |ui: &mut Ui, cursor| {
        values.borrow_mut().clear();
        ui.cursor = cursor;
        ui.update_all(1.0 / 30.0);
        values.borrow().clone()
    };
    let (on, off) = ((400, 300), (10, 10));
    frame(&mut ui, on);
    assert!(ui.dispatch_button(MouseButton::LEFT_DOWN), "pressed");
    assert_eq!(ui.capture(), Some(button));
    assert_eq!(frame(&mut ui, on), []);
    assert_eq!(frame(&mut ui, off), [("child", 0x2A), ("child", 0x2D)]);
    assert_eq!(frame(&mut ui, off), []);
    assert_eq!(frame(&mut ui, on), [("child", 0x2B), ("child", 0x2C)]);
}

/// A window whose update logs itself and pushes its tag as a request.
struct Asker {
    tag: &'static str,
    log: Log,
}

impl Widget for Asker {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        self.log.borrow_mut().push(format!("{}:update", self.tag));
        ui.request(self.tag);
        ui.base_update(id);
    }
}

/// Decision O70: each top-level window's requests are served before the
/// next window updates (its children's with it), and a plain update leaves
/// them queued.
#[test]
fn the_requests_are_served_at_each_top_level_windows_boundary() {
    let mut ui = ui();
    let log = Log::default();
    let asker = |tag, log: &Log| {
        Box::new(Asker {
            tag,
            log: Rc::clone(log),
        })
    };
    let a = make(&mut ui, asker("a", &log), None);
    make(&mut ui, asker("a1", &log), Some(a));
    make(&mut ui, asker("b", &log), None);
    let served = Rc::clone(&log);
    ui.update_all_serving(0.0, &mut |_, request| {
        let tag = request.downcast::<&str>().expect("the test's type");
        served.borrow_mut().push(format!("serve {tag}"));
    });
    assert_eq!(
        taken(&log),
        [
            "a:update",
            "a1:update",
            "serve a",
            "serve a1",
            "b:update",
            "serve b"
        ]
    );
    assert_eq!(ui.pending_requests(), 0);
    ui.update_all(0.0);
    assert_eq!(ui.pending_requests(), 3);
}

/// Decision O70 (4): a request pushed while one is served is served before
/// the ones queued after it.
#[test]
fn a_request_made_while_serving_is_served_first() {
    let mut ui = ui();
    ui.request(1_u32);
    ui.request(2_u32);
    let mut order = Vec::new();
    ui.drain_requests(&mut |ui, request| {
        let n = *request.downcast::<u32>().expect("the test's type");
        order.push(n);
        if n < 10 {
            ui.request(n * 10);
            ui.request(n * 10 + 1);
        }
    });
    assert_eq!(order, [1, 10, 11, 2, 20, 21]);
    assert_eq!(ui.pending_requests(), 0);
}

/// `HudPostCommand`: the services hear the command and the client gets it
/// as a request, behind the requests already queued.
#[test]
fn a_posted_command_reaches_the_services_and_queues_for_the_client() {
    #[derive(Default)]
    struct Posts(Rc<RefCell<Vec<u32>>>);
    impl crate::ui::services::UiServices for Posts {
        fn posted_command(&mut self, command: u32) {
            self.0.borrow_mut().push(command);
        }
    }
    let mut ui = ui();
    let posts = Posts::default();
    let heard = Rc::clone(&posts.0);
    ui.services = Box::new(posts);
    ui.request(1_u32);
    ui.post_command(0x63);
    assert_eq!(*heard.borrow(), [0x63]);
    let mut order = Vec::new();
    ui.drain_requests(
        &mut |_, request| match request.downcast::<PostedCommand>() {
            Ok(posted) => order.push(posted.command),
            Err(other) => order.push(*other.downcast::<u32>().expect("the test's type")),
        },
    );
    assert_eq!(order, [1, 0x63]);
}

/// A control hidden from inside its own method (a button whose click its
/// window answers by hiding it) is hidden at once, and shown or made
/// inactive the same way.
#[test]
fn a_busy_control_can_be_hidden() {
    let mut ui = ui();
    let id = make(&mut ui, Box::new(PlainControl::default()), None);
    let flags = |ui: &Ui| ui.node(id).unwrap().flags & (ACTIVE | VISIBLE);
    ui.with_widget(id, (), |_, ui| {
        assert_eq!(ui.property(id, Property::Hidden(true)), 1);
        assert_eq!(flags(ui), 0);
        assert_eq!(ui.property(id, Property::Hidden(false)), 1);
        assert_eq!(flags(ui), ACTIVE | VISIBLE);
        assert_eq!(ui.property(id, Property::Inactive(true)), 1);
        assert_eq!(flags(ui), VISIBLE);
    });
    assert_eq!(flags(&ui), VISIBLE);
}

/// What a window writes on a control whose own method runs arrives as that
/// method returns, in order (PT312); a deleted control takes nothing.
#[test]
fn a_busy_control_takes_its_writes_as_it_returns() {
    let mut ui = ui();
    let id = make(&mut ui, Box::new(PlainControl::default()), None);
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let write = |ui: &mut Ui, n: i32| {
        let seen = std::rc::Rc::clone(&seen);
        ui.write(id, move |w, _| {
            assert!(w.as_any_mut().is::<PlainControl>());
            seen.borrow_mut().push(n);
        });
    };
    write(&mut ui, 1);
    assert_eq!(*seen.borrow(), [1], "at once");
    ui.with_widget(id, (), |_, ui| {
        write(ui, 2);
        write(ui, 3);
        assert_eq!(seen.borrow().len(), 1);
    });
    assert_eq!(*seen.borrow(), [1, 2, 3]);
    ui.with_widget(id, (), |_, ui| {
        write(ui, 4);
        ui.delete_tree(id);
    });
    write(&mut ui, 5);
    assert_eq!(seen.borrow().len(), 3);
}
