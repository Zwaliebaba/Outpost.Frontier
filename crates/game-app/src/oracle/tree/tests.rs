use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::tree::{ACTIVE, PICKABLE, Payload};
use neuron_client::ui::widescreen::Surface;
use neuron_core::math::Vector;

use super::*;

fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// Two roots: a plain hidden root with a visible child and its grandchild,
/// and a visible text control.
fn sample() -> (Ui, [NodeId; 4]) {
    let mut ui = Ui::new(Surface::new(1024, 768));
    let root = ui.create_plain(None);
    let child = ui.create_plain(Some(root));
    let grandchild = ui.create_plain(Some(child));
    let text = ui
        .create(
            Box::new(TextControlWidget::default()),
            Some("TextControl"),
            None,
            &mut Payload::None,
        )
        .expect("the text control is created");
    for (id, flags) in [
        (root, PICKABLE),
        (child, ACTIVE | VISIBLE | PICKABLE | 0x30),
        (grandchild, VISIBLE),
        (text, ACTIVE | VISIBLE | PICKABLE),
    ] {
        ui.node_mut(id).unwrap().flags = flags;
    }
    ui.node_mut(child).unwrap().set_name(Some(b"Child"));
    ui.node_mut(child).unwrap().position = Vector {
        x: 1.0,
        y: -2.0,
        z: 0.5,
    };
    ui.node_mut(text).unwrap().draw_layer = 10;
    ui.node_mut(text).unwrap().draw_sub_layer = 7;
    (ui, [root, child, grandchild, text])
}

#[test]
fn the_tree_flattens_in_pre_order_with_inherited_visibility() {
    let (ui, [root, child, grandchild, text]) = sample();
    let nodes = flatten_all(&ui);
    let got: Vec<_> = nodes
        .iter()
        .map(|n| (n.id, n.parent, n.depth, n.visible))
        .collect();
    assert_eq!(
        got,
        [
            (root, -1, 0, false),
            (child, 0, 1, false),
            (grandchild, 1, 2, false),
            (text, -1, 0, true),
        ]
    );
    let sub = flatten_from(&ui, child);
    assert_eq!(sub.len(), 2);
    assert!(sub[0].visible && sub[1].visible);
    assert_eq!(sub[1].parent, 0);
}

#[test]
fn an_unregistered_or_parented_object_is_no_root() {
    let (mut ui, [root, ..]) = sample();
    ui.node_mut(root).unwrap().flags |= UNREGISTERED;
    let nodes = flatten_all(&ui);
    assert_eq!(nodes.len(), 1);
}

#[test]
fn node_lines_read_as_the_cpp_ones() {
    let (ui, _) = sample();
    let dump = dump_nodes(&ui, 3);
    assert_eq!(dump.roots, 2);
    assert_eq!(dump.nodes.len(), 4);
    let identity = r#""orient":["3f800000","00000000","00000000","00000000","3f800000","00000000","00000000","00000000","3f800000"]"#;
    assert_eq!(
        dump.nodes[1],
        format!(
            r#"{{"dump":3,"i":1,"p":0,"d":1,"class":null,"rtti":null,"name":"Child","flags":11,"vis":false,"layer":0,"sub":0,"hit":0,"pos":["3f800000","c0000000","3f000000"],{identity}}}"#
        )
    );
    let text = &dump.nodes[3];
    assert!(
        text.starts_with(
            r#"{"dump":3,"i":3,"p":-1,"d":0,"class":"TextControl","rtti":null,"name":"","flags":11,"vis":true,"layer":10,"sub":7,"hit":0,"#
        ),
        "{text}"
    );
    assert!(text.contains(r#","ctl":{"offset":["#), "{text}");
    assert!(text.contains(r#","tc":{"w":"#), "{text}");
}

#[test]
fn a_window_file_gives_its_head_and_one_record_per_node() {
    let (ui, [_, child, ..]) = sample();
    let lines = super::super::layout::win_ini_lines(&ui, child, 0, b"INTERFACE\\NAVBAR.INI");
    assert_eq!(lines.len(), 3);
    assert_eq!(
        lines[0],
        r#"{"frame":0,"rec":"winini","path":"INTERFACE\\NAVBAR.INI","nodes":2}"#
    );
    assert!(
        lines[2].starts_with(
            r#"{"frame":0,"rec":"winnode","path":"INTERFACE\\NAVBAR.INI","i":1,"p":0,"d":1,"#
        ),
        "{}",
        lines[2]
    );
}

#[test]
fn captions_compare_as_the_cpp_does() {
    assert!(caption_equals(Some(&units("Load Game")), "LOAD GAME"));
    assert!(caption_equals(Some(&units("load game\0junk")), "LOAD GAME"));
    assert!(!caption_equals(Some(&units("LOAD GAMES")), "LOAD GAME"));
    assert!(!caption_equals(Some(&units("LOAD GAM\u{e9}")), "LOAD GAME"));
    assert!(!caption_equals(None, ""));
    assert!(caption_equals(Some(&[]), ""));
}

/// A widget that takes the press only and records what reached it.
struct Clickable(Vec<i32>);

impl neuron_client::ui::tree::Widget for Clickable {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn mouse_event(&mut self, _: &mut Ui, _: NodeId, event: MouseButton) -> bool {
        self.0.push(event.field0() * 10 + event.field1());
        event.field1() == 2
    }
}

#[test]
fn clicks_find_their_target_visible_ones_first() {
    let (mut ui, [root, child, ..]) = sample();
    let hidden = ui
        .create(
            Box::new(Clickable(Vec::new())),
            None,
            Some(root),
            &mut Payload::None,
        )
        .unwrap();
    let shown = ui
        .create(
            Box::new(Clickable(Vec::new())),
            None,
            None,
            &mut Payload::None,
        )
        .unwrap();
    for id in [hidden, shown] {
        ui.node_mut(id).unwrap().set_name(Some(b"MainMenu"));
    }
    ui.node_mut(shown).unwrap().flags |= VISIBLE;
    assert_eq!(resolve_target(&ui, "mainmenu"), Ok(shown));
    assert_eq!(resolve_target(&ui, "#1"), Ok(child));
    assert_eq!(resolve_target(&ui, "#99"), Err("no such node".into()));
    assert_eq!(
        resolve_target(&ui, "text:LOAD GAME"),
        Err("not found".into())
    );
    ui.node_mut(shown).unwrap().flags &= !VISIBLE;
    assert_eq!(resolve_target(&ui, "MAINMENU"), Ok(hidden));

    assert_eq!(click(&mut ui, "MainMenu"), Ok("press=1 release=0".into()));
    assert_eq!(ui.widget::<Clickable>(hidden).unwrap().0, [-8, -9]);
}

#[test]
fn clickat_projects_the_hit_box_onto_the_cursor_before_the_click() {
    let (mut ui, [_, child, _, text]) = sample();
    ui.node_mut(text).unwrap().set_name(Some(b"Label"));
    ui.node_mut(text).unwrap().position = Vector {
        x: 0.0,
        y: 0.0,
        z: -1.0,
    };
    // The window's software cursor, which the frame draws.
    let mut drawn = Vec::new();
    let note = click_at(&mut ui, "Label", &mut |c| drawn.push(c))
        .expect("a control in front of the camera");
    let cam = &ui.camera;
    let expected = (
        neuron_core::num::trunc_to_i32(f64::from(cam.screen_center_x) + 0.5),
        neuron_core::num::trunc_to_i32(f64::from(cam.screen_center_y) + 0.5),
    );
    assert_eq!(ui.cursor, expected);
    assert_eq!(drawn, [expected], "the drawn cursor moves with the click");
    assert!(
        note.ends_with(&format!(" cursor={},{}", expected.0, expected.1)),
        "{note}"
    );
    // A target the cursor cannot be put over leaves both cursors alone.
    ui.node_mut(text).unwrap().position.z = 1.0;
    assert_eq!(
        click_at(&mut ui, "Label", &mut |c| drawn.push(c)),
        Err("behind the camera".into())
    );
    assert_eq!(
        click_at(&mut ui, "Child", &mut |c| drawn.push(c)),
        Err("not a control".into())
    );
    assert_eq!(drawn.len(), 1);
    assert_eq!(ui.cursor, expected);
    let _ = child;
}

#[test]
fn row_presses_the_hovered_row_of_a_list() {
    use neuron_client::ui::controls::list_box::UiListBox;
    let (mut ui, [root, ..]) = sample();
    let list = ui
        .create(
            Box::new(UiListBox::default()),
            None,
            Some(root),
            &mut Payload::None,
        )
        .unwrap();
    ui.node_mut(list).unwrap().set_name(Some(b"Rows"));
    {
        let l = ui.widget_mut::<UiListBox>(list).unwrap();
        l.list.selectable = true;
        l.list.item_count = 2;
    }
    assert_eq!(row(&mut ui, "Rows 1"), Ok("press=1 selected=1".into()));
    assert_eq!(
        row(&mut ui, "Rows x"),
        Err("usage: row <target> <index>".into())
    );
    assert_eq!(row(&mut ui, "Child 0"), Err("not a list box".into()));
}

/// G6.2: a table's row, without the mouse over it; a caption's row or one
/// that is not there is refused.
#[test]
fn row_selects_a_row_of_a_table() {
    use neuron_client::ui::controls::fast_table::{FastTableRow, UiFastTable};
    let (mut ui, [root, ..]) = sample();
    let mut table = UiFastTable::new();
    table.row_edges = vec![0.0, -0.1, -0.2];
    table.rows = vec![FastTableRow::new(); 3];
    table.rows[0].selectable = false;
    let id = ui
        .create(Box::new(table), None, Some(root), &mut Payload::None)
        .unwrap();
    ui.node_mut(id).unwrap().set_name(Some(b"Servers"));
    let selected = |ui: &Ui| ui.widget::<UiFastTable>(id).unwrap().selected_row();
    assert_eq!(row(&mut ui, "Servers 0"), Err("not selectable".to_string()));
    assert_eq!(selected(&ui), None);
    assert_eq!(row(&mut ui, "Servers 2"), Ok("selected".to_string()));
    assert_eq!(selected(&ui), Some(2));
    assert_eq!(row(&mut ui, "Servers 3"), Err("not selectable".to_string()));
    assert_eq!(selected(&ui), Some(2));
}
