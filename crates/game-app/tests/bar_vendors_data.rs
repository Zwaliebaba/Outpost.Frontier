//! The bar's vendors (P5.10): the news vendor (`NN_News`,
//! `game_app::neuronet::news`) and the mission vendor (`NN_MissionVendor`,
//! `game_app::neuronet::mission_vendor`), on the original data in
//! `outdir/`, and, with `OUTPOST_CLIENT_ORACLE_ROOT` set to a C++
//! client-oracle run's output, against run v1 of `bar_screens.txt`: its
//! tree dumps labelled `bar-news` and `bar-missions`, and the closes
//! labelled `bar-news-closed` and `bar-missions-closed`.
//!
//! The script loads the first base's save, enters the bar and clicks its
//! news and mission hotspots (`NewsVendorButton::Activate`,
//! `MissionVendorButton::Activate`), each window dumped and cancelled.
//! The input is the run's own: the base the run's `SendServerSetStartRoom`
//! names, the news its `SendServerGFUpdateNewsBroadcast` calls give that
//! base, its mission offers (`SendServerGFUpdateMissionComputer`) and the
//! reason for an empty board (`SendServerGFMissionVendorWhyEmpty`), the
//! base's market from the game data, and the player's ship from the save
//! the run loaded (the newest in its user folder). The windows are made as
//! the hotspots make them and run the frames the reference ran between the
//! click and the dump. Each window's subtree is compared with the dump's,
//! the nodes' indices counted from the window, leaving out `rtti`
//! (decision O53 (4)) and the text windows' heights; and:
//! but the ticker's text (D1213): the reference's slice must be part of
//! the port's ticker (its text repeated), as the slice the port shows is
//! cut by the font backend's widths (the test's fake backend).
//!
//! The software cursor rests at the screen's centre in both clients, over
//! the news vendor's fifth row, which it lights (layer 0x65) as the
//! reference's does.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::base::market::ClientMarket;
use game_app::cameras::StillCamera;
use game_app::hud_events::{EVENT_CANCEL, EventServices, HudEvents, dispatch};
use game_app::neuronet::market;
use game_app::neuronet::mission_vendor::{self, MissionVendorInput};
use game_app::neuronet::news::{self, NewsInput};
use game_app::neuronet::{self as neuronet_mod};
use game_app::oracle::tree::dump_nodes;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::protocol::base_props::{MissionVendorProperties, NewsBroadcastProperties};
use game_sim::protocol::marshal::MarshalReader;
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
use neuron_core::rng::CrtRand;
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

/// The run v1 folder, or `None` (with a notice) without the variable.
fn run_dir() -> Option<PathBuf> {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT") else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return None;
    };
    Some(PathBuf::from(root).join("v1"))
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

/// The oracle mode's `srand` seed (`kOracleRandSeed`).
const ORACLE_SEED: u32 = 0x4f52_4143;

/// The client's market of the base `base_id`, filled as the base loads; no
/// base of the shipped data sets `price_variance` (checked), so the scale
/// is exactly 1 whatever the draw.
fn base_market(data: &GameData, base_id: u32) -> ClientMarket {
    if let Some(base) = data.bases.base(base_id) {
        assert_eq!(base.price_variance, 0.0, "base {base_id}'s price_variance");
    }
    let mut rng = CrtRand::with_seed(ORACLE_SEED);
    market::client_market(data, base_id, &mut || rng.rand())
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

/// The base of the run's start room.
fn run_base(iclient: &str) -> u32 {
    let start = iclient
        .lines()
        .find(|l| l.contains("\"m\":\"SendServerSetStartRoom\""))
        .expect("the run's SendServerSetStartRoom");
    field(start, "BaseId").parse().unwrap()
}

/// The records of the run's IClient calls `method` up to `frame`, decoded
/// from their `Data`, in call order.
fn records<T>(
    iclient: &str,
    method: &str,
    frame: u32,
    decode: fn(&mut MarshalReader<'_>) -> Result<T, game_sim::protocol::WireError>,
) -> Vec<T> {
    let marker = format!("\"m\":\"{method}\"");
    iclient
        .lines()
        .filter(|l| l.contains(&marker))
        .filter(|l| field(l, "frame").parse::<u32>().unwrap() <= frame)
        .map(|l| {
            let bytes = hex_bytes(string_field(l, "Data"));
            decode(&mut MarshalReader::new(&bytes)).expect("the record decodes")
        })
        .collect()
}

/// `TMirrorPropertyBucket::Upsert` in list order: a record replaces the
/// one with its key in place, a new key goes last.
fn upsert<T>(list: &mut Vec<T>, item: T, key: impl Fn(&T) -> i32) {
    match list.iter().position(|x| key(x) == key(&item)) {
        Some(i) => list[i] = item,
        None => list.push(item),
    }
}

/// The news of the base `base_id` the run's calls give up to `frame`.
fn news_input(iclient: &str, data: &GameData, base_id: u32, frame: u32) -> NewsInput {
    let mut list = Vec::new();
    for item in records(
        iclient,
        "SendServerGFUpdateNewsBroadcast",
        frame,
        NewsBroadcastProperties::unmarshal,
    ) {
        if item.base_id == base_id {
            upsert(&mut list, item, |x| x.key);
        }
    }
    assert!(
        !iclient.contains("SendServerGFDestroyNewsBroadcast"),
        "the test applies no news erase"
    );
    NewsInput {
        news: list,
        ticker_goods: news::ticker_goods(&data.goods, &base_market(data, base_id)),
    }
}

/// The `[Player] ship_archetype` of the newest save in the run's user
/// folder (the one the script loads), 0 without one.
fn save_ship_arch(dir: &Path) -> u32 {
    let folder = dir.join("user/Accts/SinglePlayer");
    let newest = fs::read_dir(&folder)
        .unwrap_or_else(|e| panic!("{}: {e}", folder.display()))
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "fl"))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .expect("a save");
    let text = fs::read(newest.path()).expect("the save");
    let mut reader = IniReader::new();
    assert!(reader.open_memory(&text));
    let mut ship = 0;
    while reader.read_header() {
        if !reader.is_header(b"Player") {
            continue;
        }
        while reader.read_value() {
            if reader.is_value(b"ship_archetype") {
                ship = create_id(&reader.value_string_at(0));
            }
        }
    }
    ship
}

/// The mission vendor's input up to `frame`.
fn vendor_input(dir: &Path, iclient: &str, base_id: u32, frame: u32) -> MissionVendorInput {
    let mut offers = Vec::new();
    for offer in records(
        iclient,
        "SendServerGFUpdateMissionComputer",
        frame,
        MissionVendorProperties::unmarshal,
    ) {
        if offer.base_id == base_id {
            upsert(&mut offers, offer, |x| x.key);
        }
    }
    let marker = "\"m\":\"SendServerGFMissionVendorWhyEmpty\"";
    let reason = iclient
        .lines()
        .rev()
        .filter(|l| l.contains(marker))
        .find(|l| field(l, "frame").parse::<u32>().unwrap() <= frame)
        .map_or(0, |l| field(l, "Reason").parse().unwrap());
    MissionVendorInput {
        offers,
        ship_arch_id: save_ship_arch(dir),
        no_missions_reason: reason,
    }
}

/// The ticker's node name.
const TICKER: &str = "NewsTicker";

/// The port's window `name` against the C++ dump labelled `label`: every
/// node equal, but the ticker's text, which must be part of the port's
/// ticker `ticker` (D1213). Returns the nodes compared.
fn compare_window(
    engine: &mut Engine<RecordingBackend>,
    tree: &str,
    label: &str,
    name: &str,
    ticker: Option<&[u16]>,
) -> usize {
    let (dump, _, cpp) = cpp_nodes(tree, label);
    let port = dump_nodes(engine.ui_mut().unwrap(), dump).nodes;
    let ours = subtree(&port, name);
    let theirs = subtree(&cpp, name);
    // A comparison of nothing fails.
    assert!(!theirs.is_empty(), "{name} in the C++ dump {dump}");
    assert_eq!(ours.len(), theirs.len(), "{name}'s nodes");
    for (a, b) in ours.iter().zip(&theirs) {
        let (mut a, mut b) = (a.clone(), b.clone());
        if field(&b, "name") == format!("\"{TICKER}\"") {
            let ticker = ticker.expect("the port's ticker");
            let slice = string_field(&b, "text");
            let doubled: String = String::from_utf16_lossy(ticker).repeat(2);
            assert!(
                !slice.is_empty() && doubled.contains(slice),
                "the C++ ticker {slice:?} is part of the port's ticker"
            );
            a = mask_from(&a, a.find("\"text\":").unwrap(), "text");
            b = mask_from(&b, b.find("\"text\":").unwrap(), "text");
        }
        assert_eq!(a, b);
    }
    println!(
        "tree.jsonl dump {dump} ({label}): {} nodes of {name} are equal",
        ours.len()
    );
    ours.len()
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

/// The keys' `USER_CANCEL` (a mode-1 key down): no handler takes it, so
/// the cancel stack's newest window gets 0x10 and closes. A handler of the
/// event that takes nothing keeps the registry from being empty, as the
/// base's screens do.
fn cancel(engine: &mut Engine<RecordingBackend>, events: &Rc<RefCell<HudEvents>>) {
    let ui = engine.ui_mut().unwrap();
    if events.borrow().is_empty() {
        let other = ui.alloc(None);
        events.borrow_mut().register(other, EVENT_CANCEL);
    }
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

#[test]
fn the_vendors_equal_the_cpp_clients_dumps() {
    let Some(dir) = run_dir() else { return };
    let Some(mut engine) = engine() else { return };
    let tree = fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let session = fs::read_to_string(dir.join("session.jsonl")).expect("session.jsonl");
    let iclient = fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let data = game_data();
    let base = run_base(&iclient);
    let events = event_services(&mut engine);
    let mut compared = 0;

    // The news vendor, made at the click and run to the dump.
    let click = script_frame(&session, "clickat RoomControl1");
    let (_, dump_frame) = dump_labelled(&tree, "bar-news");
    let input = news_input(&iclient, &data, base, click);
    assert!(!input.news.is_empty(), "the run sends the base's news");
    let window = news::open(engine.ui_mut().unwrap(), input).expect("NN_News");
    for _ in click..dump_frame {
        frame(&mut engine);
    }
    let ticker = engine
        .ui_mut()
        .unwrap()
        .widget::<news::NnNews>(window)
        .expect("the window")
        .ticker_text
        .clone();
    compared += compare_window(&mut engine, &tree, "bar-news", "NN_News", Some(&ticker));
    cancel(&mut engine, &events);
    assert!(!engine.ui_mut().unwrap().contains(window));
    frame(&mut engine);
    gone_in_cpp(&tree, "bar-news-closed", "NN_News");

    // The mission vendor.
    let click = script_frame(&session, "clickat RoomControl2");
    let (_, dump_frame) = dump_labelled(&tree, "bar-missions");
    let input = vendor_input(&dir, &iclient, base, click);
    let window = mission_vendor::open(engine.ui_mut().unwrap(), input).expect("NN_MissionVendor");
    for _ in click..dump_frame {
        frame(&mut engine);
    }
    compared += compare_window(&mut engine, &tree, "bar-missions", "NN_MissionVendor", None);
    cancel(&mut engine, &events);
    assert!(!engine.ui_mut().unwrap().contains(window));
    frame(&mut engine);
    gone_in_cpp(&tree, "bar-missions-closed", "NN_MissionVendor");

    assert!(compared > 0);
    println!("{compared} nodes compared");
}

#[test]
fn an_empty_board_without_a_ship_says_so() {
    let Some(mut engine) = engine() else { return };
    let window = mission_vendor::open(engine.ui_mut().unwrap(), MissionVendorInput::default())
        .expect("NN_MissionVendor");
    frame(&mut engine);
    let ui = engine.ui_mut().unwrap();
    let names: Vec<Vec<u8>> = ui
        .children(window)
        .into_iter()
        .filter_map(|c| ui.node(c).map(|n| n.name().to_vec()))
        .collect();
    assert_eq!(
        names,
        [
            b"MissionVendorBackground".to_vec(),
            b"MissionVendorCloseButton".to_vec(),
            b"MissionVendorTitle".to_vec(),
            b"MissionVendorNoMissions".to_vec(),
        ]
    );
}
