//! A commodity's trade routes (P5.10): the commodity-by-base table
//! (`NN_CommodityByBase`, `game_app::neuronet::commodity_by_base`) on the
//! original data in `outdir/`, and, with `OUTPOST_CLIENT_ORACLE_ROOT` set
//! to a C++ client-oracle run's output, against run k1 of
//! `cargo_screens.txt`: its tree dump labelled `commodity-by-base` and the
//! close labelled `commodity-by-base-closed`; then, when the run has it, the
//! error box of a save that cannot be written (`NN_Error`,
//! `game_app::neuronet::error`) against the dumps labelled
//! `error-save-failed` and `error-closed`.
//!
//! The script loads the first base's save, which the workflow's CargoSave
//! gave the new player's ship and five units of water, opens the own
//! inventory's commodities, selects the first and opens its trade routes
//! (`NN_Inventory`'s 0x26 on `TradeRouteButton`: the window with the row's
//! archetype; the button itself is D1240's). The input is the run's own:
//! the commodity is the save's one cargo of a `[Commodity]` archetype (the
//! newest save in the run's user folder), the player's visit flags are the
//! run's `SendCommonSetVisitedState`, the bases, their names and markets
//! the game data's; the player is docked. The window is made at the click
//! and runs the frames the reference ran to the dump. Its subtree is
//! compared with the dump's, the nodes' indices counted from the window,
//! leaving out `rtti` (decision O53 (4)) and the text heights; the keys'
//! `USER_CANCEL` then reaches its registered handler through the HUD's
//! dispatcher and closes it, as the C++ close dump shows.
//!
//! The error box is raised as `NnLoadSave::RefreshSaveList` raises it
//! after the failed save (`NnErrorOpen(0x5cd, this)` over the load and save
//! window in its save mode) and compared as its own subtree (its parent's
//! index left out: the load and save window's list of saves is not this
//! test's); its OK button closes it.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::cameras::StillCamera;
use game_app::hud_events::{EVENT_CANCEL, EventServices, HudEvents, dispatch};
use game_app::intro::char_select_single::Roster;
use game_app::neuronet::commodity_by_base::{self, CommodityByBaseInput, NnCommodityByBase};
use game_app::neuronet::error;
use game_app::neuronet::load_save::{self, LoadSaveInput};
use game_app::neuronet::{self as neuronet_mod};
use game_app::oracle::tree::dump_nodes;
use game_sim::data::archetype::equipment::EquipmentKind;
use game_sim::data::config::{DataConfig, GameData};
use neuron_client::engine::{Engine, EngineConfig, FrameInput};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::ui::montage;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::shape::FixedTextures;
use neuron_client::window::DisplayMode;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;
use neuron_core::vfs::Host;

fn data_dir() -> PathBuf {
    std::env::var_os("OUTPOST_DATA_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data"),
        PathBuf::from,
    )
}

/// The master copy's top, the data root's parent.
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

/// The line with the value of the first `"key":` at or after `from`
/// replaced by `"*"`.
fn mask_from(line: &str, from: usize, key: &str) -> String {
    let pattern = format!("\"{key}\":");
    let Some(i) = line[from..].find(&pattern) else {
        return line.to_owned();
    };
    let start = from + i + pattern.len();
    let bytes = line.as_bytes();
    let mut end = start;
    if bytes[start] == b'"' {
        end += 1;
        while bytes[end] != b'"' {
            end += if bytes[end] == b'\\' { 2 } else { 1 };
        }
        end += 1;
    } else {
        while !matches!(bytes[end], b',' | b'}' | b']') {
            end += 1;
        }
    }
    format!("{}\"*\"{}", &line[..start], &line[end..])
}

/// The line without `rtti` and the text windows' heights.
fn comparable(line: &str) -> String {
    let mut line = mask_from(line, 0, "rtti");
    for object in ["\"tw\":{", "\"tc\":{"] {
        if let Some(at) = line.find(object) {
            line = mask_from(&line, at, "h");
        }
    }
    line
}

/// A field's value as text (a number or a quoted string).
fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!("\"{key}\":")).expect(key) + key.len() + 3;
    let end = line[at..].find([',', '}']).map_or(line.len(), |i| at + i);
    &line[at..end]
}

/// The JSON string after `"key":"`.
fn string_field<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!("\"{key}\":\"")).expect(key) + key.len() + 4;
    let end = at + line[at..].find('"').expect("the string's end");
    &line[at..end]
}

fn hex_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

/// The run k1 folder, or `None` (with a notice) without the variable.
fn run_dir() -> Option<PathBuf> {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT") else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return None;
    };
    Some(PathBuf::from(root).join("k1"))
}

/// The engine the client runs on, over the recording backend and the fake
/// font backend, with the montage, the catalogs and the NeuroNet classes.
/// `None` without the data.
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
    let mut engine = Engine::new(config, RecordingBackend::default()).expect("the engine");
    let ui = engine.ui_mut().expect("the UI manager");
    let mut files = DataFiles(data_dir());
    let textures = files.data_file(montage::BUTTON_TEXTURES_INI);
    let tiles = files.data_file(montage::BUTTON_MONTAGE_INI);
    ui.montage.load(
        textures.as_deref(),
        tiles.as_deref(),
        &mut FixedTextures {
            size: (256, 256),
            ..FixedTextures::default()
        },
    );
    ui.catalogs = Some(Rc::new(catalogs()));
    ui.services = Box::new(files);
    neuronet_mod::register(&mut ui.factory);
    Some(engine)
}

/// The game data the client loads.
fn game_data() -> GameData {
    let config = DataConfig::read(&Host::new(exe_dir()), b"OutpostFrontier.ini").expect("the ini");
    let mut data = GameData::new();
    data.load(&Host::new(data_dir()), &config, None);
    data
}

/// One frame of the engine (the interface's update and draw).
fn frame(engine: &mut Engine<RecordingBackend>) {
    let mut camera = StillCamera::new((1024, 768));
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut camera);
}

/// The dump number and frame of the C++ run's tree dump labelled `label`.
fn dump_labelled(tree: &str, label: &str) -> (u32, u32) {
    let marker = format!("\"label\":\"{label}\"");
    let line = tree
        .lines()
        .find(|l| l.contains("\"rec\":\"dump\"") && l.contains(&marker))
        .unwrap_or_else(|| panic!("a dump labelled {label}"));
    (
        field(line, "dump").parse().unwrap(),
        field(line, "frame").parse().unwrap(),
    )
}

/// The C++ dump labelled `label`'s node lines.
fn cpp_nodes(tree: &str, label: &str) -> (u32, u32, Vec<String>) {
    let (dump, frame) = dump_labelled(tree, label);
    let prefix = format!("{{\"dump\":{dump},\"i\":");
    let lines = tree
        .lines()
        .filter(|l| l.starts_with(&prefix))
        .map(String::from)
        .collect();
    (dump, frame, lines)
}

/// The subtree of the node named `name` among `lines`, with `i`, `p` and
/// `d` counted from that node (a root's `p` stays -1) and without `rtti`
/// and the text heights.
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
            .replacen(
                &format!("\"p\":{p},"),
                &format!("\"p\":{},", if p == -1 { -1 } else { p - root }),
                1,
            )
            .replacen(&format!("\"d\":{d},"), &format!("\"d\":{},", d - depth), 1);
        out.push(comparable(&rebased));
    }
    out
}

/// The frame of the script line `text` in the run's session.
fn script_frame(session: &str, text: &str) -> u32 {
    let marker = format!("\"text\":\"{text}\"");
    let line = session
        .lines()
        .find(|l| l.contains("\"rec\":\"script\"") && l.contains(&marker))
        .unwrap_or_else(|| panic!("the script line {text}"));
    assert!(line.contains("\"ok\":true"), "{line}");
    field(line, "frame").parse().unwrap()
}

/// The client's HUD command registry over the engine's services, so the
/// windows' cancel handlers route the cancel as in the client.
fn event_services(engine: &mut Engine<RecordingBackend>) -> Rc<RefCell<HudEvents>> {
    let events = Rc::new(RefCell::new(HudEvents::default()));
    let ui = engine.ui_mut().unwrap();
    let inner = std::mem::replace(
        &mut ui.services,
        Box::new(neuron_client::ui::services::NoServices),
    );
    ui.services = Box::new(EventServices {
        inner,
        events: Rc::clone(&events),
    });
    events
}

/// The keys' `USER_CANCEL` (a mode-1 key down) through the HUD's
/// dispatcher: the window's registered handler takes it.
fn cancel(engine: &mut Engine<RecordingBackend>, events: &Rc<RefCell<HudEvents>>) {
    let ui = engine.ui_mut().unwrap();
    events.borrow_mut().record.down = true;
    assert!(
        dispatch(ui, events, EVENT_CANCEL, 1),
        "the window takes the cancel"
    );
}

/// The C++ dump labelled `label` has no node named `name`.
fn gone_in_cpp(tree: &str, label: &str, name: &str) {
    let (dump, _, cpp) = cpp_nodes(tree, label);
    assert!(!cpp.is_empty(), "the C++ dump {dump} has nodes");
    assert!(
        subtree(&cpp, name).is_empty(),
        "{name} is gone in dump {dump}"
    );
}

/// The newest save in the run's user folder (the one the script loads).
fn newest_save(dir: &Path) -> PathBuf {
    let folder = dir.join("user/Accts/SinglePlayer");
    fs::read_dir(&folder)
        .unwrap_or_else(|e| panic!("{}: {e}", folder.display()))
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "fl"))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .expect("a save")
        .path()
}

/// An archetype value of a save: the id the server writes, or a nickname.
fn arch_value(text: &[u8]) -> u32 {
    std::str::from_utf8(text)
        .ok()
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or_else(|| create_id(text))
}

/// The save's `[Player] cargo` archetypes, in file order.
fn save_cargo(path: &Path) -> Vec<u32> {
    let text = fs::read(path).expect("the save");
    let mut reader = IniReader::new();
    assert!(reader.open_memory(&text));
    let mut cargo = Vec::new();
    while reader.read_header() {
        if !reader.is_header(b"Player") {
            continue;
        }
        while reader.read_value() {
            if reader.is_value(b"cargo") {
                cargo.push(arch_value(&reader.value_string_at(0)));
            }
        }
    }
    cargo
}

/// The save's one cargo of a `[Commodity]` archetype.
fn save_commodity(data: &GameData, path: &Path) -> u32 {
    let commodities: Vec<u32> = save_cargo(path)
        .into_iter()
        .filter(|a| {
            data.archetypes
                .equipment
                .get(a)
                .is_some_and(|e| matches!(e.kind, EquipmentKind::Commodity { .. }))
        })
        .collect();
    assert_eq!(commodities.len(), 1, "the save's commodities");
    commodities[0]
}

/// The player's visit map from the run's last `SendCommonSetVisitedState`
/// at or before `frame` (a count, then the key and the flags of each).
fn visit_map(iclient: &str, frame: u32) -> Vec<(u32, u8)> {
    let marker = "\"m\":\"SendCommonSetVisitedState\"";
    let Some(line) = iclient
        .lines()
        .rev()
        .filter(|l| l.contains(marker))
        .find(|l| field(l, "frame").parse::<u32>().unwrap() <= frame)
    else {
        return Vec::new();
    };
    let bytes = hex_bytes(string_field(line, "Data"));
    let count = bytes
        .get(..4)
        .map_or(0, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    (0..usize::try_from(count).unwrap_or(0))
        .map_while(|index| {
            let at = 4 + index * 5;
            let key = bytes.get(at..at + 4)?;
            let flags = *bytes.get(at + 4)?;
            Some((u32::from_le_bytes([key[0], key[1], key[2], key[3]]), flags))
        })
        .collect()
}

/// The window's input for `arch` docked, from the game data and `visits`.
fn input(
    data: &GameData,
    catalogs: &TextCatalogs,
    arch: u32,
    visits: &[(u32, u8)],
) -> CommodityByBaseInput {
    let flags = |id: u32| {
        visits
            .iter()
            .rev()
            .find(|&&(k, _)| k == id)
            .map_or(0, |&(_, f)| f)
    };
    CommodityByBaseInput {
        arch_id: arch,
        equipment_name_ids: data
            .archetypes
            .equipment
            .get(&arch)
            .map(|e| e.root.ids_name),
        table: commodity_by_base::build_rows(data, Some(catalogs), arch, &flags),
    }
}

/// The port's window `name` against the C++ dump labelled `label`, the
/// window's own parent left out when `own_subtree`. Returns the nodes
/// compared.
fn compare_window(
    engine: &mut Engine<RecordingBackend>,
    tree: &str,
    label: &str,
    name: &str,
    own_subtree: bool,
) -> usize {
    let (dump, _, cpp) = cpp_nodes(tree, label);
    let port = dump_nodes(engine.ui_mut().unwrap(), dump).nodes;
    let mut ours = subtree(&port, name);
    let mut theirs = subtree(&cpp, name);
    if own_subtree {
        for lines in [&mut ours, &mut theirs] {
            if let Some(root) = lines.first_mut() {
                *root = mask_from(root, 0, "p");
            }
        }
    }
    // A comparison of nothing fails.
    assert!(!theirs.is_empty(), "{name} in the C++ dump {dump}");
    for (a, b) in ours.iter().zip(&theirs) {
        assert_eq!(a, b);
    }
    assert_eq!(ours.len(), theirs.len(), "{name}'s nodes");
    println!(
        "tree.jsonl dump {dump} ({label}): {} nodes of {name} are equal",
        ours.len()
    );
    ours.len()
}

/// The failed save's error box: raised over the load and save window in
/// its save mode at the Save click, compared, then closed by its OK
/// button. `cargo_screens.txt` always saves into the denied folder, so a
/// run without the dump fails.
fn failed_save(engine: &mut Engine<RecordingBackend>, tree: &str, session: &str) -> usize {
    assert!(
        session.contains("\"text\":\"dump error-save-failed\""),
        "the run has no failed save's dump (error-save-failed)"
    );
    let click = script_frame(session, "clickat LoadSave_SaveGame");
    let (_, dump_frame) = dump_labelled(tree, "error-save-failed");
    let ui = engine.ui_mut().unwrap();
    let window = load_save::open(
        ui,
        LoadSaveInput {
            mode: load_save::MODE_SAVE,
            roster: Roster {
                status: 1,
                rows: Vec::new(),
            },
            save_failures: 0,
        },
    )
    .expect("NN_LoadSave");
    let ui = engine.ui_mut().unwrap();
    let boxed = error::open(ui, 0x5cd, Some(window)).expect("NN_Error");
    for _ in click..dump_frame {
        frame(engine);
    }
    let compared = compare_window(engine, tree, "error-save-failed", "NN_Error", true);
    assert!(error::click_okay(engine.ui_mut().unwrap(), boxed));
    frame(engine);
    assert!(error::find(engine.ui_mut().unwrap()).is_none());
    gone_in_cpp(tree, "error-closed", "NN_Error");
    load_save::cancel(engine.ui_mut().unwrap(), window);
    frame(engine);
    compared
}

#[test]
fn the_trade_routes_equal_the_cpp_clients_dumps() {
    let Some(dir) = run_dir() else { return };
    let Some(mut engine) = engine() else { return };
    let tree = fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let session = fs::read_to_string(dir.join("session.jsonl")).expect("session.jsonl");
    let iclient = fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let data = game_data();
    let events = event_services(&mut engine);

    let click = script_frame(&session, "clickat TradeRouteButton");
    let (_, dump_frame) = dump_labelled(&tree, "commodity-by-base");
    let arch = save_commodity(&data, &newest_save(&dir));
    let input = input(&data, &catalogs(), arch, &visit_map(&iclient, click));
    assert!(!input.table.rows.is_empty(), "the player knows a base");
    let window =
        commodity_by_base::open(engine.ui_mut().unwrap(), input).expect("NN_CommodityByBase");
    for _ in click..dump_frame {
        frame(&mut engine);
    }
    let mut compared = compare_window(
        &mut engine,
        &tree,
        "commodity-by-base",
        "NN_CommodityByBase",
        false,
    );
    cancel(&mut engine, &events);
    assert!(!engine.ui_mut().unwrap().contains(window));
    frame(&mut engine);
    gone_in_cpp(&tree, "commodity-by-base-closed", "NN_CommodityByBase");

    compared += failed_save(&mut engine, &tree, &session);
    assert!(compared > 0);
    println!("{compared} nodes compared");
}

#[test]
fn the_table_lists_the_known_bases_by_price() {
    let Some(mut engine) = engine() else { return };
    let data = game_data();
    let water = create_id(b"commodity_water");
    // Every base known (visit bit 4).
    let all = commodity_by_base::build_rows(&data, None, water, &|_| 4);
    let none = commodity_by_base::build_rows(&data, None, water, &|_| 0);
    assert!(all.rows.len() > none.rows.len());
    // The window stands in a base (`CommodityByBaseMustClose`).
    struct Docked;
    impl neuron_client::ui::services::UiServices for Docked {
        fn docked(&mut self) -> bool {
            true
        }
    }
    engine.ui_mut().unwrap().services = Box::new(Docked);
    let window = commodity_by_base::open(
        engine.ui_mut().unwrap(),
        CommodityByBaseInput {
            arch_id: water,
            equipment_name_ids: None,
            table: all.clone(),
        },
    )
    .expect("NN_CommodityByBase");
    frame(&mut engine);
    let ui = engine.ui_mut().unwrap();
    let w = ui.widget::<NnCommodityByBase>(window).expect("the window");
    assert_eq!(w.sort_column, 1);
    let prices: Vec<i32> = w.table.rows.iter().map(|r| r.price).collect();
    assert!(prices.windows(2).all(|p| p[0] >= p[1]), "{prices:?}");
    // More rows than lines: the scroll bar shows.
    let scroll = w.scroll.expect("the scroll bar");
    assert!(all.rows.len() > commodity_by_base::LINES);
    assert_ne!(ui.node(scroll).unwrap().flags & 2, 0);
}
