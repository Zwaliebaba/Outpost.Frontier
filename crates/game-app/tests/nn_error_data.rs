//! The error box `NN_Error` (`nn_error.cpp`, `game_app::neuronet::error`)
//! against the C++ source's construction. No single-player oracle run raises
//! it yet (see the screen inventory's entry), so the test checks the tree
//! `Create` builds on the original data, the box `NnErrorOpen` and
//! `NnErrorRunModalMessage` raise, and the answers of `OnEvent`,
//! `KeyEvent` and the OK box.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::cameras::StillCamera;
use game_app::hud_events::{EVENT_CANCEL, EventServices, HudEvents, dispatch};
use game_app::neuronet::{self, error};
use game_app::oracle::tree::dump_nodes;
use neuron_client::engine::{Engine, EngineConfig, FrameInput};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::ui::message::KeyMods;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::tree::{NodeId, Ui, Widget};
use neuron_client::window::DisplayMode;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::vfs::Host;

fn data_dir() -> PathBuf {
    std::env::var_os("OUTPOST_DATA_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data"),
        PathBuf::from,
    )
}

/// The master copy's top (`newplayer.fl`), the data root's parent.
fn exe_dir() -> PathBuf {
    data_dir().join("..")
}

struct DataFiles(PathBuf);

impl UiServices for DataFiles {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        let rel: Vec<u8> = path
            .iter()
            .map(|&b| if b == b'\\' { b'/' } else { b })
            .collect();
        let found = Host::new(self.0.clone()).locate(&rel).ok().flatten()?;
        fs::read(found.path).ok()
    }
}

/// The byte-order mark the catalog build puts before a card.
const CARD_BOM: [u8; 2] = [0xFF, 0xFE];

/// A module's catalog built from its TOML source as `cargo xtask catalog`
/// builds it.
fn catalog(text: &str) -> TextCatalog {
    let module: toml::Table = text.parse().expect("the module's TOML");
    let mut catalog = TextCatalog::new();
    let table = |name: &str| {
        module
            .get(name)
            .and_then(toml::Value::as_table)
            .cloned()
            .unwrap_or_default()
    };
    for (id, value) in table("strings") {
        let units = value.as_str().unwrap_or_default().encode_utf16().collect();
        catalog.add_string(id.parse().unwrap(), units).unwrap();
    }
    for (id, value) in table("cards") {
        let mut bytes = CARD_BOM.to_vec();
        bytes.extend(
            value
                .as_str()
                .unwrap_or_default()
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        catalog.add_card(id.parse().unwrap(), bytes).unwrap();
    }
    catalog
}

/// The client's modules from `outdir/data/text`, in the client's order.
fn catalogs() -> TextCatalogs {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data/text");
    let mut catalogs = TextCatalogs::new();
    for module in CLIENT_MODULES {
        let text = fs::read_to_string(dir.join(format!("{module}.toml"))).ok();
        catalogs.register(text.as_deref().map(catalog));
    }
    catalogs
}

fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!("\"{key}\":")).expect(key) + key.len() + 3;
    let end = line[at..].find([',', '}']).map_or(line.len(), |i| at + i);
    &line[at..end]
}

/// The engine the client runs on, over the recording backend (no device)
/// and the fake font backend: its UI manager's control meshes come from the
/// engine's loader, so `Create` reads the background mesh's box. `None`
/// without the data.
fn engine() -> Option<Engine<RecordingBackend>> {
    let top = exe_dir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        fs::read(top.join("NeuronComponents.ini")),
        fs::read(top.join("OutpostFrontier.ini")),
    ) else {
        println!("notice: outdir/ has no data; nothing was built");
        return None;
    };
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return None;
    }
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(data_dir(), mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    config.font_backend = Some(Box::new(FakeBackend::default()));
    Some(Engine::new(config, RecordingBackend::default()).expect("the engine"))
}

fn subtree(lines: &[String], name: &str) -> Vec<String> {
    let Some(start) = lines
        .iter()
        .position(|l| field(l, "name") == format!("\"{name}\""))
    else {
        return Vec::new();
    };
    let root: i64 = field(&lines[start], "i").parse().unwrap();
    let depth: i64 = field(&lines[start], "d").parse().unwrap();
    let mut out = Vec::new();
    for (n, line) in lines[start..].iter().enumerate() {
        let d: i64 = field(line, "d").parse().unwrap();
        if n > 0 && d <= depth {
            break;
        }
        let i: i64 = field(line, "i").parse().unwrap();
        let p: i64 = field(line, "p").parse().unwrap();
        let rebased = line
            .replacen(&format!("\"i\":{i},"), &format!("\"i\":{},", i - root), 1)
            // A root window's parent stays -1.
            .replacen(
                &format!("\"p\":{p},"),
                &format!("\"p\":{},", if p == -1 { -1 } else { p - root }),
                1,
            )
            .replacen(&format!("\"d\":{d},"), &format!("\"d\":{},", d - depth), 1);
        out.push(rebased);
    }
    out
}

fn frame(engine: &mut Engine<RecordingBackend>) {
    let mut camera = StillCamera::new((1024, 768));
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut camera);
}

/// A parent that records the slot 23 messages its children send it.
#[derive(Default)]
struct Owner {
    received: Rc<RefCell<Vec<(u32, u32, u32)>>>,
}

impl Widget for Owner {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn broadcast(&mut self, _ui: &mut Ui, _id: NodeId, msg: u32, a: u32, b: u32) -> bool {
        self.received.borrow_mut().push((msg, a, b));
        true
    }
}

/// The engine with the catalogs, the data files behind the client's HUD
/// command registry (so the input focus and the events route as in the
/// client) and the NeuroNet classes. `None` without the data.
fn error_engine() -> Option<(Engine<RecordingBackend>, Rc<RefCell<HudEvents>>)> {
    let mut engine = engine()?;
    let events = Rc::new(RefCell::new(HudEvents::default()));
    let ui = engine.ui_mut().expect("the UI manager");
    ui.catalogs = Some(Rc::new(catalogs()));
    ui.services = Box::new(EventServices {
        inner: Box::new(DataFiles(data_dir())),
        events: Rc::clone(&events),
    });
    neuronet::register(&mut ui.factory);
    Some((engine, events))
}

/// The box's dump lines after a frame.
fn box_nodes(engine: &mut Engine<RecordingBackend>) -> Vec<String> {
    frame(engine);
    subtree(&dump_nodes(engine.ui_mut().unwrap(), 0).nodes, "NN_Error")
}

fn quoted(line: &str, key: &str) -> String {
    field(line, key).trim_matches('"').to_owned()
}

/// A dump line's three-float field (`"key":["..","..",".."]`) as bits.
fn vector(line: &str, key: &str) -> [u32; 3] {
    let at = line.find(&format!("\"{key}\":[")).expect(key) + key.len() + 4;
    let end = at + line[at..].find(']').unwrap();
    let parts: Vec<u32> = line[at..end]
        .split(',')
        .map(|p| u32::from_str_radix(p.trim_matches('"'), 16).unwrap())
        .collect();
    [parts[0], parts[1], parts[2]]
}

fn text_of(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// `NnErrorOpen(0x5cd, parent)`, the load and save window's failed saves,
/// against `NnError::Create` and `NnErrorOpen`'s head in `nn_error.cpp`:
/// the children in creation order with their classes, the positions,
/// extents and sizes `Create` passes, the frame's mesh, the draw layer
/// 0x6e and sub-layer 6, the explanation's ids text, the OK caption (ids
/// 0x411), the title's text with the title hidden (`Flags & 0xfc`), the
/// modal capture count, the key and input focus, the mouse capture.
#[test]
fn the_box_is_built_as_the_cpp_source_builds_it() {
    let Some((mut engine, events)) = error_engine() else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    let id = error::open(ui, 0x5cd, None).expect("NN_Error");
    assert!(error::open(ui, 0x5cd, None).is_none(), "one box at a time");
    assert_eq!(error::find(ui), Some(id));
    assert_eq!(ui.modal_capture_count, 1);
    assert_eq!(ui.key_focus(), Some(id));
    assert_eq!(events.borrow().input_focus(), Some(id));
    assert!(ui.widget::<error::NnError>(id).unwrap().control.captured);
    let catalogs = ui.catalogs.clone().unwrap();

    let nodes = box_nodes(&mut engine);
    let shape: Vec<(String, String)> = nodes
        .iter()
        .map(|l| (quoted(l, "class"), quoted(l, "name")))
        .collect();
    let expected = [
        ("NN_Error", "NN_Error"),
        ("StaticControl", "Frame"),
        ("TextControl", "Text"),
        ("WireButtonControl", "ErrorOkayButton"),
        ("TextControl", "ErrorOkayText"),
        ("TextControl", "ErrorDialogTitle"),
    ];
    assert_eq!(
        shape,
        expected
            .iter()
            .map(|&(c, n)| (c.to_owned(), n.to_owned()))
            .collect::<Vec<_>>()
    );
    let (root, frame_line, text, button, caption, title) = (
        &nodes[0], &nodes[1], &nodes[2], &nodes[3], &nodes[4], &nodes[5],
    );
    assert_eq!((field(root, "layer"), field(root, "sub")), ("110", "6"));
    assert_eq!(vector(root, "offset"), [0, 0, 0], "centred");
    assert_eq!(vector(frame_line, "offset"), [0, 0, 0xbfd9_999a]);
    assert_eq!(
        quoted(frame_line, "mesh"),
        "Interface\\\\NeuroNet\\\\errorexplanation.cmp"
    );
    assert_eq!(vector(text, "offset"), [0, 0, 0xbf80_0000]);
    assert_eq!(
        (quoted(text, "w"), quoted(text, "h")),
        ("3f07ae14".to_owned(), "3e08b439".to_owned())
    );
    assert_eq!(quoted(text, "text"), text_of(catalogs.string(0x5cd)));
    assert_eq!(
        vector(button, "offset"),
        [0xbc44_9ba6, 0xbd99_999a, 0xbf80_0000]
    );
    assert_eq!(vector(button, "half"), [0x3e08_3127, 0x3cd4_fdf4, 0]);
    assert_eq!(
        vector(caption, "offset"),
        [0xbcbc_6a7f, 0xbdb8_51ec, 0xbf80_0000]
    );
    assert_eq!(
        (quoted(caption, "w"), quoted(caption, "h")),
        ("3e21cac1".to_owned(), "3d75c28f".to_owned())
    );
    assert_eq!(quoted(caption, "text"), text_of(catalogs.string(0x411)));
    assert_eq!(
        vector(title, "offset"),
        [0xbe6c_8b44, 0x3def_9db2, 0xbf80_0000]
    );
    assert_eq!(
        (quoted(title, "w"), quoted(title, "h")),
        ("3ee66666".to_owned(), "3d75c28f".to_owned())
    );
    assert_eq!(quoted(title, "text"), error::TITLE_TEXT);
    assert_eq!(field(title, "vis"), "false", "NnErrorOpen hides the title");
    assert_eq!(field(text, "vis"), "true");
    println!(
        "NN_Error: {} nodes as nn_error.cpp builds them",
        nodes.len()
    );
}

/// `NnErrorRunModalMessage`'s head: a root box with the title shown and the
/// narrow message, cut at its terminator, as the explanation.
#[test]
fn the_message_box_shows_the_title_and_the_message() {
    let Some((mut engine, _events)) = error_engine() else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    let id = error::open_message(ui, b"Cannot start\0rest").expect("NN_Error");
    assert!(ui.parent(id).is_none());
    assert!(error::open_message(ui, b"again").is_none());
    let nodes = box_nodes(&mut engine);
    assert_eq!(quoted(&nodes[2], "text"), "Cannot start");
    assert_eq!(field(&nodes[5], "vis"), "true", "the title is shown");
}

/// The dismissals: `OnEvent` 0xf (through the HUD's dispatcher, the input
/// focus's) and 0x11, the OK box's click, Escape and Enter going down;
/// each tells the parent `(0x3006, 0, 0)`, deletes the box and returns the
/// modal capture count, the key and the input focus. A key up, another key
/// and another event are not taken.
#[test]
fn every_dismissal_tells_the_parent_and_closes_the_box() {
    let Some((mut engine, events)) = error_engine() else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    let received = Rc::new(RefCell::new(Vec::new()));
    let owner = ui
        .create(
            Box::new(Owner {
                received: Rc::clone(&received),
            }),
            Some("Owner"),
            None,
            &mut neuron_client::ui::tree::Payload::None,
        )
        .expect("the owner");
    let closed = |ui: &mut Ui, id: NodeId, events: &RefCell<HudEvents>| {
        assert!(!ui.contains(id));
        assert_eq!(ui.modal_capture_count, 0);
        assert_eq!(ui.key_focus(), None);
        assert_eq!(events.borrow().input_focus(), None);
    };

    // USER_CANCEL, a mode-1 key down that the input focus receives.
    let id = error::open(ui, 0x5cd, Some(owner)).unwrap();
    assert_eq!(ui.parent(id), Some(owner));
    events.borrow_mut().record.down = true;
    assert!(dispatch(ui, &events, EVENT_CANCEL, 1));
    closed(ui, id, &events);
    assert!(!dispatch(ui, &events, EVENT_CANCEL, 1), "no handler left");

    let id = error::open(ui, 0x5cd, Some(owner)).unwrap();
    assert!(!error::on_event(ui, id, 0x13));
    assert!(error::on_event(ui, id, 0x11));
    closed(ui, id, &events);

    let id = error::open(ui, 0x5cd, Some(owner)).unwrap();
    assert!(error::click_okay(ui, id));
    closed(ui, id, &events);

    // A real click: the OK button's press and release, the button sending
    // `SetProperty(0x26, box)` to the box, whose `Dismiss` deletes it
    // inside the call.
    let id = error::open(ui, 0x5cd, Some(owner)).unwrap();
    let note = game_app::oracle::tree::click_at(ui, "ErrorOkayButton", &mut |_| {})
        .expect("the OK button");
    assert!(note.starts_with("press=1 release=1 "), "{note}");
    closed(ui, id, &events);

    let id = error::open(ui, 0x5cd, Some(owner)).unwrap();
    assert!(!error::key_event(ui, id, 0x1b, KeyMods(KeyMods::UP)));
    assert!(!error::key_event(ui, id, 0x20, KeyMods(KeyMods::DOWN)));
    assert!(ui.contains(id));
    assert!(error::key_event(ui, id, 0x1b, KeyMods(KeyMods::DOWN)));
    closed(ui, id, &events);

    let id = error::open(ui, 0x5cd, Some(owner)).unwrap();
    assert!(error::key_event(ui, id, 0x0d, KeyMods(KeyMods::DOWN)));
    closed(ui, id, &events);

    assert_eq!(*received.borrow(), vec![(error::MSG_DISMISSED, 0, 0); 6]);
}
