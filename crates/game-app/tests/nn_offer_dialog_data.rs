//! The offer box `NN_OfferDialog` (`nn_offer_dialog.cpp`,
//! `game_app::neuronet::offer_dialog`) against the C++ source's
//! construction. No single-player oracle run raises it yet (a story
//! mission's offer needs a start save, see the screen inventory's entry),
//! so the test checks the tree `Create` builds on the original data, what
//! `Open` shows for each type, the single button's move, and the answers
//! of `SetProperty` and `OnEvent`.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::cameras::StillCamera;
use game_app::hud_events::{EVENT_CANCEL, EventServices, HudEvents, dispatch};
use game_app::neuronet::{self, offer_dialog};
use game_app::oracle::tree::dump_nodes;
use game_sim::protocol::fmtstr::FmtStr;
use neuron_client::engine::{Engine, EngineConfig, FrameInput};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::tree::Ui;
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

/// The engine with the catalogs, the data files behind the client's HUD
/// command registry (so the input focus and the events route as in the
/// client) and the NeuroNet classes. `None` without the data.
fn dialog_engine() -> Option<(Engine<RecordingBackend>, Rc<RefCell<HudEvents>>)> {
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
fn box_nodes(engine: &mut Engine<RecordingBackend>, name: &str) -> Vec<String> {
    frame(engine);
    subtree(&dump_nodes(engine.ui_mut().unwrap(), 0).nodes, name)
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

fn ids_text(ui: &Ui, ids: u32) -> String {
    text_of(ui.catalogs.as_ref().unwrap().string(ids))
}

fn add(a: u32, b: u32) -> u32 {
    ((f64::from(f32::from_bits(a)) + f64::from(f32::from_bits(b))) as f32).to_bits()
}

fn sub(a: u32, b: u32) -> u32 {
    ((f64::from(f32::from_bits(a)) - f64::from(f32::from_bits(b))) as f32).to_bits()
}

/// A sequence's offer of type 1 (`ShowOfferDialog`: dialog type 1, both
/// branches), against `NnOfferDialog::Create` and `Open`: the children in
/// creation order with their classes, positions, extents and sizes, the
/// background's mesh, the window at `{0, 0, -1.288}`, the title of type 1
/// (0x650), the captions (0x4ad, 0x548, 0x3a1), Accept and Decline shown
/// and Close2 hidden.
#[test]
fn the_box_is_built_as_the_cpp_source_builds_it() {
    let Some((mut engine, _events)) = dialog_engine() else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    let (kind, second) = offer_dialog::dialog_args(1);
    assert_eq!((kind, second), (1, false));
    let text = FmtStr::new(0x5cd);
    let id = offer_dialog::open(ui, offer_dialog::OFFER_WINDOW, kind, &text, false)
        .expect("NN_OfferDialog");
    assert!(ui.parent(id).is_none());
    let title_text = ids_text(ui, 0x650);
    assert!(!title_text.is_empty(), "the catalogs resolve the title");
    let captions = [
        ids_text(ui, 0x4ad),
        ids_text(ui, 0x548),
        ids_text(ui, 0x3a1),
    ];

    let nodes = box_nodes(&mut engine, "ScriptSequence_OfferDialog");
    let shape: Vec<(String, String)> = nodes
        .iter()
        .map(|l| (quoted(l, "class"), quoted(l, "name")))
        .collect();
    let expected = [
        ("NN_OfferDialog", "ScriptSequence_OfferDialog"),
        ("StaticControl", "OfferDialogBackground"),
        ("TextControl", "OfferDialogTitle"),
        ("RichTextWin", "OfferDialogOfferText"),
        ("WireButtonControl", "OfferDialogAcceptButton"),
        ("ButtonControl", "OfferDialogCloseButton"),
        ("WireButtonControl", "OfferDialogDeclineButton"),
        ("TextControl", "OfferDialogAcceptText"),
        ("TextControl", "OfferDialogDeclineText"),
        ("WireButtonControl", "OfferDialogClose2Button"),
        ("TextControl", "OfferDialogCloseText"),
    ];
    assert_eq!(
        shape,
        expected
            .iter()
            .map(|&(c, n)| (c.to_owned(), n.to_owned()))
            .collect::<Vec<_>>()
    );
    let line = |name: &str| {
        nodes
            .iter()
            .find(|l| quoted(l, "name") == name)
            .unwrap()
            .clone()
    };
    let background = line("OfferDialogBackground");
    assert_eq!(
        quoted(&background, "mesh"),
        "Interface\\\\NeuroNet\\\\Inventory\\\\CHAR_infowindow.cmp"
    );
    assert_eq!(vector(&background, "offset"), [0, 0, 0]);
    let title = line("OfferDialogTitle");
    assert_eq!(vector(&title, "offset"), [0xbed6_0419, 0x3e81_8937, 0]);
    assert_eq!(
        (quoted(&title, "w"), quoted(&title, "h")),
        ("3f56c8b4".to_owned(), "3d75c28f".to_owned())
    );
    assert_eq!(quoted(&title, "text"), title_text);
    let accept = line("OfferDialogAcceptButton");
    assert_eq!(vector(&accept, "offset"), [0xbe11_6873, 0xbe57_0a3d, 0]);
    assert_eq!(vector(&accept, "half"), [0x3db8_51ec, 0x3cd4_fdf4, 0]);
    let close = line("OfferDialogCloseButton");
    assert_eq!(vector(&close, "offset"), [0x3ecb_4396, 0x3e6c_8b44, 0]);
    assert_eq!(quoted(&close, "mesh"), "Interface\\\\TextOffer\\\\x.3db");
    let decline = line("OfferDialogDeclineButton");
    assert_eq!(vector(&decline, "offset"), [0x3e05_1eb8, 0xbe57_0a3d, 0]);
    let close2 = line("OfferDialogClose2Button");
    assert_eq!(vector(&close2, "offset"), [0, 0xbe57_0a3d, 0]);
    for (name, at, w, caption) in [
        (
            "OfferDialogAcceptText",
            [0xbe6b_851f, 0xbe40_8312, 0],
            "3e3020c5",
            &captions[0],
        ),
        (
            "OfferDialogDeclineText",
            [0x3d27_ef9e, 0xbe40_8312, 0],
            "3e353f7d",
            &captions[1],
        ),
        (
            "OfferDialogCloseText",
            [0xbdb8_51ec, 0xbe42_8f5c, 0],
            "3e374bc7",
            &captions[2],
        ),
    ] {
        let l = line(name);
        assert_eq!(vector(&l, "offset"), at, "{name}");
        assert_eq!(quoted(&l, "w"), w, "{name}");
        assert_eq!(&quoted(&l, "text"), caption, "{name}");
    }
    for (name, shown) in [
        ("OfferDialogAcceptButton", true),
        ("OfferDialogAcceptText", true),
        ("OfferDialogDeclineButton", true),
        ("OfferDialogDeclineText", true),
        ("OfferDialogCloseButton", true),
        ("OfferDialogClose2Button", false),
        ("OfferDialogCloseText", false),
    ] {
        assert_eq!(field(&line(name), "vis"), shown.to_string(), "{name}");
    }
    println!(
        "NN_OfferDialog: {} nodes as nn_offer_dialog.cpp builds them",
        nodes.len()
    );
}

/// An info entry's box (type 4, a single button): Close2 and its caption
/// shown, Accept, Decline and Close hidden, the title 0x651, and Accept
/// and its caption moved by the same float difference (`Open`'s cmd 7 and
/// 6).
#[test]
fn the_single_button_box_centres_accept() {
    let Some((mut engine, _events)) = dialog_engine() else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    let id = offer_dialog::open(ui, offer_dialog::INFO_WINDOW, 4, &FmtStr::new(0x5cd), true)
        .expect("NN_OfferDialog");
    assert!(
        ui.widget::<offer_dialog::NnOfferDialog>(id)
            .unwrap()
            .single_button
    );
    let title_text = ids_text(ui, 0x651);
    let nodes = box_nodes(&mut engine, "ScriptSequence_InfoDialog");
    let line = |name: &str| {
        nodes
            .iter()
            .find(|l| quoted(l, "name") == name)
            .unwrap()
            .clone()
    };
    assert_eq!(quoted(&line("OfferDialogTitle"), "text"), title_text);
    for (name, shown) in [
        ("OfferDialogAcceptButton", false),
        ("OfferDialogAcceptText", false),
        ("OfferDialogDeclineButton", false),
        ("OfferDialogDeclineText", false),
        ("OfferDialogCloseButton", false),
        ("OfferDialogClose2Button", true),
        ("OfferDialogCloseText", true),
    ] {
        assert_eq!(field(&line(name), "vis"), shown.to_string(), "{name}");
    }
    let accept = [0, 0xbe57_0a3d, 0];
    assert_eq!(vector(&line("OfferDialogAcceptButton"), "offset"), accept);
    let dx = sub(0, 0xbe11_6873);
    let dy = sub(0xbe57_0a3d, 0xbe57_0a3d);
    assert_eq!(
        vector(&line("OfferDialogAcceptText"), "offset"),
        [add(dx, 0xbe6b_851f), add(0xbe40_8312, dy), 0]
    );
}

/// The titles and buttons of every dialog type, and `ShowOfferDialog`'s
/// mapping from the sequence's offer type.
#[test]
fn each_type_has_its_title_and_buttons() {
    let Some((mut engine, _events)) = dialog_engine() else {
        return;
    };
    assert_eq!(offer_dialog::dialog_args(2), (2, true));
    assert_eq!(offer_dialog::dialog_args(3), (0, false));
    assert_eq!(offer_dialog::dialog_args(4), (3, false));
    assert_eq!(offer_dialog::dialog_args(9), (0, false));
    for (kind, accept_shown) in [(0, true), (1, true), (2, false), (3, true), (4, false)] {
        let ui = engine.ui_mut().unwrap();
        let id = offer_dialog::open(
            ui,
            offer_dialog::OFFER_WINDOW,
            kind,
            &FmtStr::new(0x5cd),
            false,
        )
        .unwrap();
        let title_text = ids_text(ui, offer_dialog::TITLE_IDS[kind as usize]);
        let nodes = box_nodes(&mut engine, "ScriptSequence_OfferDialog");
        let line = |name: &str| {
            nodes
                .iter()
                .find(|l| quoted(l, "name") == name)
                .unwrap()
                .clone()
        };
        assert_eq!(
            quoted(&line("OfferDialogTitle"), "text"),
            title_text,
            "type {kind}"
        );
        assert_eq!(
            field(&line("OfferDialogAcceptButton"), "vis"),
            accept_shown.to_string(),
            "type {kind}"
        );
        assert_eq!(
            field(&line("OfferDialogClose2Button"), "vis"),
            (!accept_shown).to_string(),
            "type {kind}"
        );
        engine.ui_mut().unwrap().delete_tree(id);
    }
}

/// The answers: Accept 0; Decline, Close and Close2 1; USER_CANCEL 1
/// through the HUD's dispatcher, but not with a single button; a click on
/// anything else is not taken.
#[test]
fn the_buttons_and_escape_answer() {
    let Some((mut engine, events)) = dialog_engine() else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    let id = offer_dialog::open(
        ui,
        offer_dialog::OFFER_WINDOW,
        1,
        &FmtStr::new(0x5cd),
        false,
    )
    .unwrap();
    let d = ui.widget::<offer_dialog::NnOfferDialog>(id).unwrap();
    let (accept, decline, close, close2, title) = (
        d.accept_button.unwrap(),
        d.decline_button.unwrap(),
        d.close_button.unwrap(),
        d.close2_button.unwrap(),
        d.title.unwrap(),
    );
    assert_eq!(offer_dialog::take_answer(ui, id), None);
    assert!(offer_dialog::click(ui, id, accept));
    assert_eq!(
        offer_dialog::take_answer(ui, id),
        Some(offer_dialog::ANSWER_ACCEPT)
    );
    for button in [decline, close, close2] {
        assert!(offer_dialog::click(ui, id, button));
        assert_eq!(
            offer_dialog::take_answer(ui, id),
            Some(offer_dialog::ANSWER_DECLINE)
        );
    }
    assert!(!offer_dialog::click(ui, id, title));
    assert_eq!(offer_dialog::take_answer(ui, id), None);
    assert!(!offer_dialog::on_event(ui, id, 0x11));
    events.borrow_mut().record.down = true;
    assert!(dispatch(ui, &events, EVENT_CANCEL, 1));
    assert_eq!(
        offer_dialog::take_answer(ui, id),
        Some(offer_dialog::ANSWER_DECLINE)
    );
    ui.delete_tree(id);
    assert!(
        !dispatch(ui, &events, EVENT_CANCEL, 1),
        "the registration is dropped"
    );

    let id =
        offer_dialog::open(ui, offer_dialog::INFO_WINDOW, 4, &FmtStr::new(0x5cd), true).unwrap();
    assert!(
        !offer_dialog::on_event(ui, id, EVENT_CANCEL),
        "a single button ignores Escape"
    );
    assert_eq!(offer_dialog::take_answer(ui, id), None);
    let accept = ui
        .widget::<offer_dialog::NnOfferDialog>(id)
        .unwrap()
        .accept_button
        .unwrap();
    assert!(offer_dialog::click(ui, id, accept));
    assert_eq!(
        offer_dialog::take_answer(ui, id),
        Some(offer_dialog::ANSWER_ACCEPT)
    );
}
