//! The navigation bar's window tree on the original data (`outdir/`,
//! decision O15) and against the C++ client's `+oracle` file (P5.9,
//! decision O53).
//!
//! - `the_bar_builds_its_tree`: `NavBarEnsure`'s factory call and
//!   `NavBar::Create` on `navbar.ini` give the frame, the hidden tab and
//!   the twelve buttons, and the `[NavBar]` values.
//! - `win_ini_records_equal_the_cpp_client` (`OUTPOST_CLIENT_ORACLE_DIR`):
//!   the `winini` and `winnode` records of the C++ run's `layout.jsonl` for
//!   `navbar.ini` equal the port's, one bar per load (`menu_walk.txt` has
//!   one, at frame 0; `single_player.txt` a second, in the first base),
//!   with the C++ record's frame, leaving out `rtti` (O53 (4)). The path is
//!   the port's own (decision O59 (3)): the file the bar loads under the
//!   shipped INI's data path (`GetFileSysPath`). Without the variable it
//!   prints a notice.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;

use game_app::base::nav_bar::{self, NavBar, NavBarButton};
use game_app::oracle::layout::win_ini_lines;
use game_app::startup_config::{StartupConfig, file_sys_path};
use neuron_client::ui::services::UiServices;
use neuron_client::ui::tree::{ACTIVE, DrawHost, NodeId, Payload, QuadHost, Ui, VISIBLE, Widget};
use neuron_client::ui::widescreen::Surface;
use neuron_core::vfs::Host;

fn data_dir() -> PathBuf {
    std::env::var_os("OUTPOST_DATA_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data"),
        PathBuf::from,
    )
}

/// The data tree's files for the controls (`GetFileSysPath` and
/// `INI_Reader::open`).
struct DataFiles(PathBuf);

impl UiServices for DataFiles {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        let rel: Vec<u8> = path
            .iter()
            .map(|&b| if b == b'\\' { b'/' } else { b })
            .collect();
        let found = Host::new(self.0.clone()).locate(&rel).ok().flatten()?;
        std::fs::read(found.path).ok()
    }
}

fn ui() -> Option<Ui> {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return None;
    }
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.services = Box::new(DataFiles(data_dir()));
    nav_bar::register(&mut ui.factory);
    Some(ui)
}

/// The bar made by `NavBarEnsure`'s factory call; the file names of the
/// `LoadIni` calls the hook saw, with their controls.
fn build(ui: &mut Ui) -> (NodeId, Vec<(NodeId, Vec<u8>)>) {
    let loads = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = std::rc::Rc::clone(&loads);
    ui.ini_loaded = Some(Box::new(move |_: &Ui, id, name: &[u8]| {
        seen.borrow_mut().push((id, name.to_vec()));
    }));
    let id = nav_bar::ensure(ui).expect("the bar");
    ui.ini_loaded = None;
    let loads = loads.borrow().clone();
    (id, loads)
}

#[test]
fn the_bar_builds_its_tree() {
    let Some(mut ui) = ui() else { return };
    let (id, loads) = build(&mut ui);
    assert_eq!(
        loads,
        vec![(id, nav_bar::NAVBAR_INI.to_vec())],
        "navbar.ini loads"
    );
    assert_eq!(ui.node(id).unwrap().name(), b"NavBar");
    assert_eq!(ui.node(id).unwrap().class_name, Some("NavBar"));
    assert_eq!(nav_bar::ensure(&mut ui), Some(id), "found the second time");
    let names: Vec<Vec<u8>> = ui
        .children(id)
        .iter()
        .map(|&c| ui.node(c).unwrap().name().to_vec())
        .collect();
    assert_eq!(names.len(), 14);
    assert_eq!(names[0], b"ManeuverFrame");
    assert_eq!(names[1], b"ManeuverTab");
    assert_eq!(names[2], b"RoomControl1");
    assert_eq!(names[13], b"ButtonControl5");
    let bar = ui.widget::<NavBar>(id).unwrap();
    assert_eq!(bar.ini_values.len(), 26);
    assert_eq!(
        bar.ini_values
            .get(b"IDS_HOTSPOT_LAUNCH".as_slice())
            .map(Vec::as_slice),
        Some(b"interface\\baseside\\take_off.3db".as_slice())
    );
    assert_eq!(bar.default_mesh, Some(nav_bar::DEFAULT_MESH));
}

/// A button of the bar on the control named `name`.
fn button(ui: &Ui, bar: NodeId, name: &[u8], room_switch: bool, disabled: bool) -> NavBarButton {
    let control = ui
        .children(bar)
        .into_iter()
        .find(|&c| ui.node(c).unwrap().name() == name)
        .expect("the control");
    NavBarButton {
        ids_name: Vec::new(),
        name: name.to_vec(),
        room_switch,
        kind: if room_switch { 1 } else { 6 },
        control,
        hotspot: None,
        disabled,
        open: false,
        position: [0.0; 3],
    }
}

fn shown(ui: &Ui, id: NodeId) -> u8 {
    ui.node(id).unwrap().flags & (ACTIVE | VISIBLE)
}

/// `NavBar::Update`: the bar hidden while the cursor is not drawn, shown
/// again with it, the disabled tab greyed again and the tab mesh hidden
/// without an enabled service tab.
#[test]
fn the_bar_hides_while_the_cursor_is_not_drawn() {
    let Some(mut ui) = ui() else { return };
    let (id, _) = build(&mut ui);
    let desk = button(&ui, id, b"RoomControl1", false, true);
    let room = button(&ui, id, b"ButtonControl1", true, false);
    let (frame, tab) = {
        let bar = ui.widget_mut::<NavBar>(id).unwrap();
        bar.buttons = vec![desk.clone(), room.clone()];
        (bar.maneuver_frame.unwrap(), bar.maneuver_tab.unwrap())
    };
    ui.cursor_drawn = false;
    ui.update_all(0.0);
    for c in [frame, tab, desk.control, room.control] {
        assert_eq!(shown(&ui, c), 0, "hidden without the cursor");
    }
    ui.cursor_drawn = true;
    ui.update_all(0.0);
    assert_eq!(shown(&ui, frame), ACTIVE | VISIBLE);
    assert_eq!(shown(&ui, tab), 0, "no enabled service tab");
    assert_eq!(shown(&ui, desk.control), VISIBLE, "the desk tab greyed");
    assert_eq!(shown(&ui, room.control), ACTIVE | VISIBLE);
}

/// `NavBar::Draw`: nothing of the bar behind the pause menu (PT152), which
/// holds the server's tick, nor without the cursor; a look around in walk
/// mode draws it without the cursor.
#[test]
fn the_bar_is_not_drawn_while_the_pick_is_blocked() {
    struct Paused(DataFiles, Rc<Cell<bool>>);
    impl UiServices for Paused {
        fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
            self.0.data_file(path)
        }
        fn docked(&mut self) -> bool {
            true
        }
        fn server_tick_paused(&mut self) -> bool {
            self.1.get()
        }
    }
    /// A child of the bar that counts its draws.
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
    let Some(mut ui) = ui() else { return };
    let (id, _) = build(&mut ui);
    let paused = Rc::new(Cell::new(false));
    ui.services = Box::new(Paused(DataFiles(data_dir()), Rc::clone(&paused)));
    let drawn = Rc::new(Cell::new(0));
    let probe = Box::new(Probe(Rc::clone(&drawn)));
    let probe = ui.create(probe, None, Some(id), &mut Payload::None);
    ui.node_mut(probe.expect("the probe")).unwrap().flags |= ACTIVE | VISIBLE;
    let draws = |ui: &mut Ui| {
        drawn.set(0);
        ui.draw_all(&mut QuadHost::default());
        drawn.get()
    };
    ui.cursor_drawn = true;
    assert_eq!(draws(&mut ui), 1);
    paused.set(true);
    assert_eq!(draws(&mut ui), 0, "behind the pause menu");
    paused.set(false);
    assert_eq!(draws(&mut ui), 1);
    ui.cursor_drawn = false;
    assert_eq!(draws(&mut ui), 0, "without the cursor");
    ui.look_shows_interface = true;
    assert_eq!(draws(&mut ui), 1, "a look around in walk mode");
}

/// `SetProperty(0x26)`: a button's click is kept for the base frame, once;
/// a control that is no button of the bar is not the bar's.
#[test]
fn a_button_click_is_kept_for_the_base_frame() {
    let Some(mut ui) = ui() else { return };
    let (id, _) = build(&mut ui);
    let room = button(&ui, id, b"ButtonControl1", true, false);
    let other = button(&ui, id, b"ButtonControl2", true, false);
    ui.widget_mut::<NavBar>(id).unwrap().buttons = vec![room.clone()];
    let click = |ui: &mut Ui, from| {
        ui.property(
            id,
            neuron_client::ui::tree::Property::FromChild {
                msg: 0x26,
                from,
                value: 0,
            },
        )
    };
    assert_eq!(click(&mut ui, other.control), 0, "not a button of the bar");
    assert_eq!(click(&mut ui, room.control), 1);
    let bar = ui.widget_mut::<NavBar>(id).unwrap();
    assert_eq!(bar.take_click().map(|c| c.button), Some(room));
    assert_eq!(bar.take_click(), None, "taken once");
}

/// The record without its `rtti` field, which O53 (4) leaves out.
fn without_rtti(line: &str) -> String {
    let Some(start) = line.find(",\"rtti\":") else {
        return line.to_owned();
    };
    let end = line[start + 1..]
        .find(",\"name\":")
        .map_or(line.len(), |i| start + 1 + i);
    format!("{}{}", &line[..start], &line[end..])
}

/// `[OutpostFrontier] data path` of the shipped INI.
fn shipped_data_path() -> Vec<u8> {
    let ini = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/OutpostFrontier.ini"),
    )
    .ok();
    StartupConfig::load(ini, &[]).data_path
}

fn frame(line: &str) -> u32 {
    let rest = &line[line.find("\"frame\":").map_or(0, |i| i + 8)..];
    rest.split(',')
        .next()
        .and_then(|f| f.parse().ok())
        .unwrap_or(0)
}

#[test]
fn win_ini_records_equal_the_cpp_client() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_DIR is not set; nothing was compared");
        return;
    };
    let Some(mut ui) = ui() else { return };
    let text = std::fs::read_to_string(dir.join("layout.jsonl")).expect("layout.jsonl");
    let cpp: Vec<String> = text
        .lines()
        .filter(|l| {
            (l.contains("\"rec\":\"winini\"") || l.contains("\"rec\":\"winnode\""))
                && l.to_ascii_lowercase().contains("navbar.ini")
        })
        .map(without_rtti)
        .collect();
    assert!(!cpp.is_empty(), "the run has a navbar.ini load");
    // Each load (a bar made on entering a room, `NavBarEnsure`, after the
    // last one was destroyed) gives a fresh bar's records at its frame.
    let port = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let data_path = shipped_data_path();
    for head in cpp.iter().filter(|l| l.contains("\"rec\":\"winini\"")) {
        let lines = std::rc::Rc::clone(&port);
        let at = frame(head);
        let data_path = data_path.clone();
        // The file the bar names, under the port's data path.
        ui.ini_loaded = Some(Box::new(move |ui: &Ui, id, file: &[u8]| {
            let path = file_sys_path(&data_path, file);
            lines.borrow_mut().extend(win_ini_lines(ui, id, at, &path));
        }));
        let bar = nav_bar::ensure(&mut ui).expect("the bar");
        ui.destroy(bar);
        ui.delete(bar);
    }
    let port: Vec<String> = port.borrow().iter().map(|l| without_rtti(l)).collect();
    if let Some(i) = cpp.iter().zip(&port).position(|(c, p)| c != p) {
        panic!(
            "record {} differs:\n  C++:  {}\n  port: {}",
            i + 1,
            cpp[i],
            port[i]
        );
    }
    assert_eq!(cpp.len(), port.len(), "the record counts differ");
    println!("layout.jsonl: {} navbar.ini records equal", port.len());
}
