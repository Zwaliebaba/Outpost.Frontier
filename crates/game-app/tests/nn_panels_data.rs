//! The NeuroNet bar's panels the player opens in a base (P5.10): the
//! navigation map (`NeuroNetNavMap`, `game_app::neuronet::navmap`), the
//! player's own inventory (`NN_Inventory`, `game_app::neuronet::inventory`),
//! the mission log (`NeuroNetStoryStar`, `game_app::neuronet::story_star`)
//! and the information window (`NN_Help`, `game_app::neuronet::help`), on
//! the original data in `outdir/`, and, with `OUTPOST_CLIENT_ORACLE_BASE_DIR`
//! set to a C++ client-oracle run of `base_screens.txt` (run r1), against the
//! run's tree dumps labelled `nn-navmap`, `nn-inventory`, `nn-missionlog`
//! and `nn-help`; then the pause menu (`NN_Pause`, `game_app::neuronet::pause`)
//! and the load and save window it opens in its save and load modes
//! (`NN_LoadSave`, `game_app::neuronet::load_save`) against the dumps
//! labelled `pause`, `loadsave-1` and `loadsave-2`, the saves listed from
//! the run's user folder; last, the pause menu's quit and the yes/no box it
//! raises (`NN_Confirm`, `game_app::neuronet::confirm`) against the dumps
//! labelled `confirm-quit`, `confirm-quit-closed` and `pause-closed`; and,
//! in its own test, the main menu's exit dialog (`NN_Exit`,
//! `game_app::neuronet::exit`) against the dumps labelled `exit` and
//! `exit-closed`; and in another the main menu's multiplayer prompts
//! (`NN_Prompt`, `game_app::neuronet::prompt`): the online-play notice,
//! against the dumps labelled `prompt-notice` and `prompt-closed`, and the
//! LAN or Internet choice, which the port does not raise (D1102).
//!
//! The script opens the four panels in that order through their key-map
//! commands, each dumped and then cancelled. The test does the same: it
//! sends each command to the HUD dispatcher (mode 1) at the script's frame,
//! so the bar (`NN_MainButton`) slides the button, grows the background and
//! makes the window at the end of the scale (`OnScaleFinished`), and at the
//! dump's frame sends `EVENT_CANCEL`, which the cancel stack turns into the
//! bar's close; the whole bar is compared at each dump and at each
//! `-closed` dump. The four are opened on one engine in the run's order, so the
//! rich-text windows' automatic bars take the manager's serial numbers as
//! the reference's, after the main menu's multiplayer notice took the
//! first (`ScrollV_2` for the mission log, `ScrollV_3` for the information
//! window). The engine is the recording backend with the fake
//! font backend; its frames draw the interface, so the rich-text windows
//! lay their text out. The input is the game data's and the run's own: the
//! base the run's `SendServerSetStartRoom` names, its market, the player's
//! name and money from `outdir/newplayer.fl`. Each window's subtree is
//! compared with the dump's, the nodes' indices counted from the window,
//! leaving out `rtti` (decision O53 (4)) and the text windows' heights.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::base::market::ClientMarket;
use game_app::cameras::StillCamera;
use game_app::hud_events::{self, EVENT_CANCEL, EventServices, HudEvents, dispatch};
use game_app::intro::char_select_single::{Roster, RosterRow};
use game_app::neuronet::help::{self, HelpInput};
use game_app::neuronet::inventory::InventoryInput;
use game_app::neuronet::load_save::{self, LoadSaveInput};
use game_app::neuronet::main_button::BarGates;
use game_app::neuronet::market::{self, MarketView};
use game_app::neuronet::navmap::{self, NavMapInput};
use game_app::neuronet::pause::{self, PauseAction, PauseInput};
use game_app::neuronet::prompt::{self, PromptBox};
use game_app::neuronet::story_star::{self, StoryStarInput};
use game_app::neuronet::{self, PanelInputs, SharedPanelMaker, main_button};
use game_app::neuronet::{confirm, exit};
use game_app::oracle::tree::dump_nodes;
use game_sim::data::Reports;
use game_sim::data::config::{DataConfig, GameData};
use neuron_client::engine::{Engine, EngineConfig, FrameInput};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::text::rdl::{RenderDisplayList, load_ids};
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

/// The game data the client loads (`DataConfig::startup` over the master
/// copy's INI).
fn game_data() -> GameData {
    let config = DataConfig::read(&Host::new(exe_dir()), b"OutpostFrontier.ini").expect("the ini");
    let mut data = GameData::new();
    data.load(&Host::new(data_dir()), &config, None);
    data
}

/// `newplayer.fl`'s `[Player] money` and `rank`.
fn new_player() -> Option<(i32, i32)> {
    let text = fs::read(exe_dir().join("newplayer.fl")).ok()?;
    let mut reader = IniReader::new();
    if !reader.open_memory(&text) {
        return None;
    }
    let (mut money, mut rank) = (None, 0);
    while reader.read_header() {
        if !reader.is_header(b"Player") {
            continue;
        }
        while reader.read_value() {
            if reader.is_value(b"money") {
                money = Some(reader.value_int(0));
            } else if reader.is_value(b"rank") {
                rank = reader.value_int(0);
            }
        }
    }
    money.map(|m| (m, rank))
}

/// The frame of the C++ run's tree dump `dump`.
fn dump_frame(tree: &str, dump: u32) -> u32 {
    let marker = format!("\"rec\":\"dump\",\"dump\":{dump},");
    let line = tree
        .lines()
        .find(|l| l.contains(&marker))
        .expect("the dump's head");
    field(line, "frame").parse().unwrap()
}

/// The dump number of the C++ run's tree dump labelled `label`.
fn dump_labelled(tree: &str, label: &str) -> Option<u32> {
    let marker = format!("\"label\":\"{label}\"");
    let line = tree
        .lines()
        .find(|l| l.contains("\"rec\":\"dump\"") && l.contains(&marker))?;
    field(line, "dump").parse().ok()
}

/// The oracle mode's `srand` seed (`kOracleRandSeed`, the start record's
/// `seed`).
const ORACLE_SEED: u32 = 0x4f52_4143;

/// The client's market of the base `base_id`, filled as the base loads
/// (`base::market::fill` through `neuronet::market::client_market`), each
/// good drawing a `rand` from a generator on the oracle's seed. The C++
/// client's draws before the base loads are not reproduced, so its rand
/// state there is not; no base of the shipped data sets `price_variance`
/// (the test checks the base's), and at a variance of 0 the scale is
/// exactly 1 whatever the draw.
fn base_market(data: &GameData, base_id: u32) -> ClientMarket {
    if let Some(base) = data.bases.base(base_id) {
        assert_eq!(base.price_variance, 0.0, "base {base_id}'s price_variance");
    }
    let mut rng = CrtRand::with_seed(ORACLE_SEED);
    market::client_market(data, base_id, &mut || rng.rand())
}

/// The input at the base `base_id`.
fn input(data: &GameData, base_id: u32) -> InventoryInput {
    let (credits, rank_level) = new_player().expect("newplayer.fl's money");
    InventoryInput {
        market: Some(Rc::new(MarketView::build(data, base_market(data, base_id)))),
        credits,
        ship_arch_id: 0,
        last_mode: 0,
        base_name_ids: data
            .universe
            .bases
            .get(&base_id)
            .map_or(0, |b| b.strid_name),
        base_feeling: 1.0,
        rank_level,
        single_player: true,
        max_player_ammo: data.constants.general.max_player_ammo,
        ..InventoryInput::default()
    }
}

/// The subtree of the node named `name` among `lines` (one dump's node
/// lines in order), with `i` and `p` counted from that node (a root's `p`
/// stays -1) and without
/// `rtti` and the text heights.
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
        out.push(comparable(&rebased));
    }
    out
}

/// The base of the run's start room, checked against the dealer rooms.
fn run_base(dir: &Path) -> u32 {
    let iclient = fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let layout = fs::read_to_string(dir.join("layout.jsonl")).expect("layout.jsonl");
    let start = iclient
        .lines()
        .find(|l| l.contains("\"m\":\"SendServerSetStartRoom\""))
        .expect("the run's SendServerSetStartRoom");
    let base: u32 = field(start, "BaseId").parse().unwrap();
    for room in ["Trader", "Equipment"] {
        let record = layout
            .lines()
            .find(|l| {
                l.contains("\"rec\":\"room\"") && l.contains(&format!("\"nickname\":\"{room}\""))
            })
            .expect("the dealer room's record");
        assert_eq!(
            field(record, "base"),
            base.to_string(),
            "the {room} room's base"
        );
    }
    base
}

/// One frame of the engine (the interface's update and draw).
fn frame(engine: &mut Engine<RecordingBackend>) {
    let mut camera = StillCamera::new((1024, 768));
    engine.frame(FrameInput::idle(1.0 / 30.0), &mut camera);
}

/// The engine with the montage, the catalogs, the NeuroNet classes, the
/// client's HUD command registry and the bar (`NnSystemInit`). `None`
/// without the data.
fn bar_engine() -> Option<(Engine<RecordingBackend>, Rc<RefCell<HudEvents>>)> {
    let mut engine = engine()?;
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
    // The client's HUD command registry over the data services, so the
    // windows' events, input focus and cancel stack route as in the client.
    let events = Rc::new(RefCell::new(HudEvents::with_static_handlers()));
    ui.services = Box::new(EventServices {
        inner: Box::new(files),
        events: Rc::clone(&events),
    });
    neuronet::register(&mut ui.factory);
    let mut bar = None;
    main_button::system_init(ui, &mut bar, true, true);
    frame(&mut engine);
    Some((engine, events))
}

/// The C++ dump labelled `label`'s node lines.
fn cpp_nodes(text: &str, label: &str) -> (u32, Vec<String>) {
    let dump = dump_labelled(text, label).unwrap_or_else(|| panic!("a dump labelled {label}"));
    let prefix = format!("{{\"dump\":{dump},\"i\":");
    let lines = text
        .lines()
        .filter(|l| l.starts_with(&prefix))
        .map(String::from)
        .collect();
    (dump, lines)
}

/// The port's window `name` against the C++ dump labelled `label`, whose
/// subtree has `count` nodes.
fn compare_window(
    engine: &mut Engine<RecordingBackend>,
    text: &str,
    label: &str,
    name: &str,
    count: usize,
) {
    let (dump, cpp) = cpp_nodes(text, label);
    let port = dump_nodes(engine.ui_mut().unwrap(), dump).nodes;
    let ours = subtree(&port, name);
    let theirs = subtree(&cpp, name);
    // A comparison of nothing fails.
    assert_eq!(theirs.len(), count, "{name} in the C++ dump {dump}");
    for (a, b) in ours.iter().zip(&theirs) {
        assert_eq!(a, b);
    }
    assert_eq!(ours.len(), theirs.len(), "{name}'s nodes");
    println!(
        "tree.jsonl dump {dump} ({label}): {} nodes of {name} are equal",
        ours.len()
    );
}

/// The inventory's input at the base `base_id`.
fn inventory_input(data: &GameData, base_id: u32) -> InventoryInput {
    input(data, base_id)
}

/// The run's last IClient call `method` at or before `frame`.
fn last_call<'a>(iclient: &'a str, method: &str, frame: u32) -> Option<&'a str> {
    let marker = format!("\"m\":\"{method}\"");
    iclient
        .lines()
        .rev()
        .find(|l| l.contains(&marker) && field(l, "frame").parse::<u32>().unwrap() <= frame)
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

/// The mission log's input as the run gives it before `frame`: the history
/// from its `SendCommonSetMissionLog` (`StoryStarLoadHistory`), and no best
/// path, which its `SendServerSetMissionObjectives` with no records leaves
/// (`BestPathSetObjectives` clears `G_BestPaths`).
fn story_star_input(dir: &Path, frame: u32) -> StoryStarInput {
    let iclient = fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let log = last_call(&iclient, "SendCommonSetMissionLog", frame).expect("the run's mission log");
    let objectives = last_call(&iclient, "SendServerSetMissionObjectives", frame)
        .expect("the run's mission objectives");
    assert_eq!(
        field(objectives, "Count"),
        "0",
        "the test builds no best path: {objectives}"
    );
    StoryStarInput {
        single_player: true,
        force_mission_log: false,
        history: story_star::load_history(&hex_bytes(string_field(log, "Data"))),
        has_best_path: false,
        best_path: Vec::new(),
    }
}

/// The information window's input docked at the base `base_id`: the
/// base's and its system's names, the system object that is the base (its
/// infocard and visit bits, with the player's visit-map flags of its
/// nickname from the run's `SendCommonSetVisitedState`) and the infocard
/// map's entry of its infocard (`outdir`'s `interface\InfocardMap.ini`).
fn help_input(dir: &Path, data: &GameData, base_id: u32) -> HelpInput {
    let base = data.universe.bases.get(&base_id).expect("the base");
    let system = data
        .universe
        .systems
        .get(&base.system)
        .expect("the base's system");
    let objects = data.universe.system_objects(
        &Host::new(data_dir()),
        system,
        &data.strings,
        &mut Reports::default(),
    );
    let object = help::base_object(&objects, base_id).expect("the base's system object");
    let iclient = fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let visited = last_call(&iclient, "SendCommonSetVisitedState", u32::MAX)
        .map(|l| hex_bytes(string_field(l, "Data")))
        .unwrap_or_default();
    let id = create_id(&object.nickname);
    let count = visited
        .get(..4)
        .map_or(0, |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let mut map_flags = 0;
    for index in 0..usize::try_from(count).unwrap_or(0) {
        let at = 4 + index * 5;
        let (Some(key), Some(&flags)) = (visited.get(at..at + 4), visited.get(at + 4)) else {
            break;
        };
        if u32::from_le_bytes([key[0], key[1], key[2], key[3]]) == id {
            map_flags = flags;
        }
    }
    let map = fs::read(data_dir().join("INTERFACE/infocardmap.ini"))
        .map(|t| help::load_infocard_map(&t))
        .unwrap_or_default();
    HelpInput {
        docked: true,
        base_id,
        system_name_ids: system.strid_name,
        base_name_ids: base.strid_name,
        base_ids_info: object.ids_info,
        visit_flags: object.visit | map_flags,
        infocard: map.get(&object.ids_info.cast_unsigned()).copied(),
        ..HelpInput::default()
    }
}

/// The navigation map's input docked at the base `base_id` before `frame`:
/// the player's system is the base's (the run's `SendServerSetStartRoom`
/// names the base), with its name and whether it is one of the four the
/// map never names; no waypoints and no best path, which the run's last
/// `SendServerSetMissionObjectives` with no records leaves.
fn navmap_input(dir: &Path, data: &GameData, base_id: u32, frame: u32) -> NavMapInput {
    let base = data.universe.bases.get(&base_id).expect("the base");
    let system = data
        .universe
        .systems
        .get(&base.system)
        .expect("the base's system");
    let iclient = fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let objectives = last_call(&iclient, "SendServerSetMissionObjectives", frame)
        .expect("the run's mission objectives");
    assert_eq!(
        field(objectives, "Count"),
        "0",
        "the test builds no best path: {objectives}"
    );
    NavMapInput {
        briefing: false,
        player_system: base.system,
        player_system_name_ids: system.strid_name,
        player_system_hidden: navmap::HIDDEN_SYSTEMS
            .iter()
            .any(|n| create_id(n) == base.system),
        player_system_nav_map_scale: Some(system.nav_map_scale),
        waypoints: Vec::new(),
        route: None,
        route_generation: 0,
        system: None,
        object_visits: Vec::new(),
        ..NavMapInput::default()
    }
}

/// The frame of the session's script line `text` (its first).
fn script_frame(session: &str, text: &str) -> u32 {
    let needle = format!("\"text\":\"{text}\"");
    session
        .lines()
        .find(|l| l.contains("\"rec\":\"script\"") && l.contains(&needle))
        .map(|l| field(l, "frame").parse().expect("a frame"))
        .unwrap_or_else(|| panic!("the script line {text}"))
}

/// Frames run until `to` (the script's frame counter `at`).
fn run_to(engine: &mut Engine<RecordingBackend>, at: &mut u32, to: u32) {
    while *at < to {
        frame(engine);
        *at += 1;
    }
}

/// A panel as the script runs it: its command (`command`, event `id`) a
/// mode-1 key down at the script's frame, the window `name` compared with
/// the dump `label` (`count` nodes) at its frame, then `USER_CANCEL`, which
/// no handler takes, closes it through the cancel stack; the C++ dump
/// `<label>-closed` has no such window, and the bar no open panel.
fn panel_by_command(
    engine: &mut Engine<RecordingBackend>,
    events: &Rc<RefCell<HudEvents>>,
    at: &mut u32,
    (text, session): (&str, &str),
    (command, id): (&str, u32),
    (label, name, count): (&str, &str, usize),
) {
    let line = format!("command {command}");
    let start = script_frame(session, &line);
    run_to(engine, at, start);
    check_gates(engine, session, start, id);
    events.borrow_mut().record.down = true;
    assert!(
        dispatch(engine.ui_mut().unwrap(), events, id, 1),
        "the bar takes {command}"
    );
    let (dump, _) = cpp_nodes(text, label);
    run_to(engine, at, dump_frame(text, dump));
    compare_window(engine, text, label, name, count);
    // The whole bar: the slid button at its panel origin, the background
    // the inventory keeps, the roots' highlights.
    let (_, cpp) = cpp_nodes(text, label);
    let bar_count = subtree(&cpp, "NN_MainButton").len();
    compare_window(engine, text, label, "NN_MainButton", bar_count);
    events.borrow_mut().record.down = true;
    assert!(
        dispatch(engine.ui_mut().unwrap(), events, EVENT_CANCEL, 1),
        "the cancel stack closes {name}"
    );
    let closed = format!("{label}-closed");
    let (dump, cpp) = cpp_nodes(text, &closed);
    run_to(engine, at, dump_frame(text, dump));
    // Slot 23's 0xEF02 deletes the window.
    assert!(
        subtree(&cpp, name).is_empty(),
        "the C++ {name} is deleted in {closed}"
    );
    let ui = engine.ui_mut().unwrap();
    let port = dump_nodes(ui, dump).nodes;
    assert!(
        subtree(&port, name).is_empty(),
        "{name} is deleted in {closed}"
    );
    let bar = ui.find_by_name(main_button::CLASS);
    assert!(!main_button::has_active_panel(ui, bar));
    println!("{closed}: {name} closed by the cancel stack");
    // The bar after the close: the button home and hidden, the window gone,
    // the background dropped.
    let bar_count = subtree(&cpp, "NN_MainButton").len();
    compare_window(engine, text, &closed, "NN_MainButton", bar_count);
}

/// The run's `cmdgates` record of the command `id` at `frame` (the gates
/// `OnEvent` reads as the C++ bar took the command) against the port's.
fn check_gates(engine: &mut Engine<RecordingBackend>, session: &str, frame: u32, id: u32) {
    let prefix = format!("{{\"frame\":{frame},\"rec\":\"cmdgates\",\"id\":{id},");
    let record = session
        .lines()
        .find(|l| l.starts_with(&prefix))
        .unwrap_or_else(|| panic!("a cmdgates record of {id:#x} at frame {frame}"));
    let flag = |key: &str| record.contains(&format!("\"{key}\":true"));
    let ui = engine.ui_mut().unwrap();
    let bar = ui.find_by_name(main_button::CLASS);
    let gates = main_button::gates(ui, bar);
    assert_eq!(gates.nn_screen_up, flag("nnscreen"), "{record}");
    assert_eq!(ui.cursor_drawn, record.contains("\"cursor\":1"), "{record}");
    assert_eq!(
        ui.services.skip_local_server_tick(),
        flag("paused"),
        "{record}"
    );
    assert_eq!(gates.in_transition, flag("transition"), "{record}");
    assert_eq!(
        main_button::mouse_pick_blocked(ui, bar),
        flag("pickblocked"),
        "{record}"
    );
}

/// The character list the run's user folder holds (`<run>/user/Accts/
/// SinglePlayer/*.fl`, the plain-text saves, decision O12), as the load and
/// save window reads it: each save's `descrip_strid` text or its
/// `Description`, money and rank; `Restart.fl` is the restart save. The
/// folder is the run's at its end; the script makes no save, so it is the
/// one the window listed. The order is the file names'.
fn run_roster(dir: &Path, catalogs: &TextCatalogs) -> Roster {
    let folder = dir.join("user/Accts/SinglePlayer");
    let mut files: Vec<PathBuf> = fs::read_dir(&folder)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    files.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("fl")));
    files.sort();
    let rows = files
        .iter()
        .zip(1..)
        .filter_map(|(path, data)| {
            let text = fs::read(path).ok()?;
            let mut reader = IniReader::new();
            if !reader.open_memory(&text) {
                return None;
            }
            let (mut strid, mut description, mut money, mut rank) = (0, Vec::new(), 0, 0);
            while reader.read_header() {
                if !reader.is_header(b"Player") {
                    continue;
                }
                while reader.read_value() {
                    if reader.is_value(b"descrip_strid") {
                        strid = reader.value_int(0);
                    } else if reader.is_value(b"Description") {
                        description = reader.value_string();
                    } else if reader.is_value(b"money") {
                        money = reader.value_int(0);
                    } else if reader.is_value(b"rank") {
                        rank = reader.value_int(0);
                    }
                }
            }
            let name = if strid != 0 {
                catalogs.string(strid.cast_unsigned()).to_vec()
            } else {
                description.iter().map(|&b| u16::from(b)).collect()
            };
            let stem = path.file_stem()?.to_string_lossy().to_ascii_lowercase();
            Some(RosterRow {
                name,
                time: Vec::new(),
                data,
                is_restart: stem == "restart",
                is_auto_save: false,
                details: game_app::intro::char_select_single::RowDetails {
                    money,
                    rank,
                    ship_name: None,
                    location_name: None,
                },
                character_id: Vec::new(),
            })
        })
        .collect();
    Roster { status: 1, rows }
}

/// The pause menu's row `row` clicked on a fresh pause menu (the script's
/// `USER_PAUSE`, then `clickat PauseButtonBox<row>`): the menu compared with
/// the dump labelled `pause_label` when there is one, then the load and
/// save window the row opens, compared with `label`'s dump, and cancelled.
/// The test calls `NnPauseOpen`'s make itself (`confirm_quit` opens the
/// menu through the main command handler's `USER_PAUSE`); docked in single player, with no
/// letterboxed sequence running (the scripts can be skipped).
#[allow(clippy::too_many_arguments)]
fn pause_and_load_save(
    engine: &mut Engine<RecordingBackend>,
    text: &str,
    roster: &Roster,
    pause_label: Option<(&str, usize)>,
    row: usize,
    label: &str,
    count: usize,
) {
    let input = PauseInput {
        single_player: true,
        docked: true,
        can_skip_scripts: true,
    };
    let menu = pause::open(engine.ui_mut().unwrap(), input).expect("NN_Pause");
    for _ in 0..2 {
        frame(engine);
    }
    if let Some((pause_label, pause_count)) = pause_label {
        compare_window(engine, text, pause_label, "NN_Pause", pause_count);
    }
    let action = pause::click_row(engine.ui_mut().unwrap(), menu, row);
    let Some(PauseAction::LoadSave(mode)) = action else {
        panic!("row {row} opens the load and save window: {action:?}");
    };
    let window = load_save::open(
        engine.ui_mut().unwrap(),
        LoadSaveInput {
            mode,
            roster: roster.clone(),
            save_failures: 0,
        },
    )
    .expect("NN_LoadSave");
    for _ in 0..2 {
        frame(engine);
    }
    compare_window(engine, text, label, "NN_LoadSave", count);
    load_save::cancel(engine.ui_mut().unwrap(), window);
    frame(engine);
}

#[test]
fn the_panels_equal_the_cpp_clients_dumps() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_BASE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_BASE_DIR is not set; nothing was compared");
        return;
    };
    let text = fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let base = run_base(&dir);
    let data = game_data();
    let Some((mut engine, events)) = bar_engine() else {
        return;
    };
    // The main menu's multiplayer prompts come first in the run: the
    // notice's scroll bar takes the session's first serial number.
    menu_prompts(&mut engine);
    // The bar's panels through their key-map commands, as the script runs
    // them: each opened by its command (the bar's `OnEvent`, its slide and
    // scale, then the window its maker makes), compared at the C++ dump's
    // frame, then closed by `USER_CANCEL` through the cancel stack.
    let session = fs::read_to_string(dir.join("session.jsonl")).expect("session.jsonl");
    let inputs = Rc::new(RefCell::new(PanelInputs {
        navmap: navmap_input(
            &dir,
            &data,
            base,
            dump_frame(&text, cpp_nodes(&text, "nn-navmap").0),
        ),
        inventory: inventory_input(&data, base),
        story_star: story_star_input(&dir, dump_frame(&text, cpp_nodes(&text, "nn-missionlog").0)),
        help: help_input(&dir, &data, base),
        ..PanelInputs::default()
    }));
    {
        let ui = engine.ui_mut().unwrap();
        ui.cursor_drawn = true;
        let bar = ui.find_by_name(main_button::CLASS);
        main_button::set_gates(
            ui,
            bar,
            BarGates {
                docked: true,
                ..BarGates::default()
            },
        );
        main_button::set_panel_maker(
            ui,
            bar,
            Box::new(SharedPanelMaker(Rc::clone(&inputs), Rc::default())),
        );
    }
    let mut at = script_frame(&session, "command USER_NAV_MAP");
    for (command, id, label, name, count) in [
        ("USER_NAV_MAP", 0x63, "nn-navmap", "NeuroNetNavMap", 108),
        ("USER_INVENTORY", 0x66, "nn-inventory", "NN_Inventory", 54),
        (
            "USER_STORY_STAR",
            0x67,
            "nn-missionlog",
            "NeuroNetStoryStar",
            9,
        ),
        ("USER_HELP", 0x6a, "nn-help", "NN_Help", 5),
    ] {
        panel_by_command(
            &mut engine,
            &events,
            &mut at,
            (&text, &session),
            (command, id),
            (label, name, count),
        );
    }
    // USER_PAUSE, then the pause menu's second and third rows: the load and
    // save window in its save and load modes.
    let roster = run_roster(&dir, &catalogs());
    assert!(
        roster.rows.iter().any(|r| !r.is_restart),
        "the run's user folder has a save"
    );
    pause_and_load_save(
        &mut engine,
        &text,
        &roster,
        Some(("pause", PAUSE_NODES)),
        1,
        "loadsave-1",
        LOAD_SAVE_1_NODES,
    );
    pause_and_load_save(
        &mut engine,
        &text,
        &roster,
        None,
        2,
        "loadsave-2",
        LOAD_SAVE_2_NODES,
    );
    // USER_PAUSE, then the pause menu's fifth row (quit), which raises the
    // "quit?" box under it; USER_CANCEL closes the menu and the box.
    confirm_quit(&mut engine, &events, &text);
}

/// The navigation map's objective rows and the info panel the rows sit
/// beside, by name: the three boxes, their scroll bar and texts, the
/// "clear all waypoints" button and caption, the abort button and caption
/// and the info title.
const NAVMAP_ROW_NODES: [&str; 12] = [
    "NavMapMissionObjective1",
    "NavMapMissionObjective2",
    "NavMapMissionObjective3",
    "NavMapMissionObjectiveScroll",
    "NavMapMissionObjectiveText1",
    "NavMapMissionObjectiveText2",
    "NavMapMissionObjectiveText3",
    "NavMapClearAllWaypointsButton",
    "NavMapClearAllWaypointsText",
    "NavMapAbortMissionButton",
    "NavMapAbortMissionText",
    "NavMapInfoTitle",
];

/// The navigation map of the bar's run (`nn_bar.txt`, run b1, the first
/// base loaded from its save; `OUTPOST_CLIENT_ORACLE_ROOT`'s `b1`): opened
/// through `USER_NAV_MAP` with the run's input and its window compared
/// with the dump labelled `nn-navmap`. The run's
/// server sets the mission objectives without records and the player has
/// no waypoints, so the objective rows are hidden in both; their nodes
/// (`NAVMAP_ROW_NODES`) are checked by name as well.
#[test]
fn the_navigation_map_equals_the_bar_runs_dump() {
    let Some(dir) =
        std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(|r| PathBuf::from(r).join("b1"))
    else {
        println!(
            "notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; the navigation map of b1 was not compared"
        );
        return;
    };
    let text = fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let session = fs::read_to_string(dir.join("session.jsonl")).expect("session.jsonl");
    let base = run_base(&dir);
    let data = game_data();
    let Some((mut engine, events)) = bar_engine() else {
        return;
    };
    let (dump, cpp) = cpp_nodes(&text, "nn-navmap");
    let input = navmap_input(&dir, &data, base, dump_frame(&text, dump));
    assert!(input.waypoints.is_empty() && input.route.is_none());
    let inputs = Rc::new(RefCell::new(PanelInputs {
        navmap: input,
        ..PanelInputs::default()
    }));
    {
        let ui = engine.ui_mut().unwrap();
        ui.cursor_drawn = true;
        let bar = ui.find_by_name(main_button::CLASS);
        main_button::set_gates(
            ui,
            bar,
            BarGates {
                docked: true,
                ..BarGates::default()
            },
        );
        main_button::set_panel_maker(
            ui,
            bar,
            Box::new(SharedPanelMaker(Rc::clone(&inputs), Rc::default())),
        );
    }
    // The rows' nodes of the C++ dump, by name.
    let theirs = subtree(&cpp, "NeuroNetNavMap");
    for name in NAVMAP_ROW_NODES {
        assert!(
            theirs
                .iter()
                .any(|l| field(l, "name") == format!("\"{name}\"")),
            "{name} in the C++ dump {dump}"
        );
    }
    // Opened at the script's frame and compared at the dump's.
    let start = script_frame(&session, "command USER_NAV_MAP");
    let mut at = start;
    check_gates(&mut engine, &session, start, 0x63);
    events.borrow_mut().record.down = true;
    assert!(
        dispatch(engine.ui_mut().unwrap(), &events, 0x63, 1),
        "the bar takes USER_NAV_MAP"
    );
    run_to(&mut engine, &mut at, dump_frame(&text, dump));
    let port = dump_nodes(engine.ui_mut().unwrap(), dump).nodes;
    let ours = subtree(&port, "NeuroNetNavMap");
    let by_name = |lines: &[String], name: &str| {
        lines
            .iter()
            .find(|l| field(l, "name") == format!("\"{name}\""))
            .cloned()
    };
    for name in NAVMAP_ROW_NODES {
        assert_eq!(by_name(&ours, name), by_name(&theirs, name), "{name}");
    }
    println!(
        "tree.jsonl dump {dump} (nn-navmap): the {} objective row and info nodes are equal",
        NAVMAP_ROW_NODES.len()
    );
    compare_window(&mut engine, &text, "nn-navmap", "NeuroNetNavMap", 108);
}

/// The pause menu's quit and its yes/no box (`NN_Confirm`) against the
/// dump labelled `confirm-quit`; then the keys' `USER_CANCEL`, a mode-1
/// event that reaches the input focus alone: the menu (`HudPushInputFocus`
/// in its `Create`; the box takes no focus). The menu resumes and deletes
/// its children, the box with them, unanswered: the dump labelled
/// `confirm-quit-closed` has neither. The script's second `USER_CANCEL`
/// finds no handler (its key-down is not taken), and `pause-closed` has
/// neither still.
fn confirm_quit(
    engine: &mut Engine<RecordingBackend>,
    events: &Rc<RefCell<HudEvents>>,
    text: &str,
) {
    let input = PauseInput {
        single_player: true,
        docked: true,
        can_skip_scripts: true,
    };
    // The script's `command USER_PAUSE`: a mode-1 key down the main command
    // handler takes, opening the menu behind its gates (docked, no NeuroNet
    // screen, the tick running, no transition).
    {
        let mut e = events.borrow_mut();
        e.main.pause_gates_open = true;
        e.main.pause = input;
        e.record.down = true;
    }
    assert!(hud_events::dispatch(
        engine.ui_mut().unwrap(),
        events,
        hud_events::USER_PAUSE,
        1
    ));
    let menu = pause::find(engine.ui_mut().unwrap()).expect("NN_Pause");
    for _ in 0..2 {
        frame(engine);
    }
    let action = pause::click_row(engine.ui_mut().unwrap(), menu, 4);
    assert_eq!(action, Some(PauseAction::ConfirmQuit));
    let ui = engine.ui_mut().unwrap();
    let dialog = confirm::find(ui).expect("NN_Confirm");
    assert_eq!(ui.parent(dialog), Some(menu), "the box is the menu's child");
    for _ in 0..2 {
        frame(engine);
    }
    compare_window(engine, text, "confirm-quit", "NN_Confirm", CONFIRM_NODES);
    let ui = engine.ui_mut().unwrap();
    // The keys' USER_CANCEL: a mode-1 key down, which the input focus alone
    // receives; the menu holds it, so the box never sees the event.
    assert_eq!(events.borrow().input_focus(), Some(menu));
    events.borrow_mut().record.down = true;
    assert!(
        dispatch(ui, events, EVENT_CANCEL, 1),
        "the menu takes the cancel"
    );
    assert!(!ui.contains(dialog) && !ui.contains(menu));
    assert_eq!(events.borrow().input_focus(), None);
    // The script's second USER_CANCEL finds no handler.
    assert!(!dispatch(ui, events, EVENT_CANCEL, 1));
    assert_eq!((ui.modal_capture_count, ui.key_focus()), (0, None));
    frame(engine);
    for label in ["confirm-quit-closed", "pause-closed"] {
        let (dump, cpp) = cpp_nodes(text, label);
        assert!(!cpp.is_empty(), "the C++ dump {dump} has nodes");
        assert!(
            subtree(&cpp, "NN_Confirm").is_empty(),
            "the C++ box is gone"
        );
        assert!(subtree(&cpp, "NN_Pause").is_empty(), "the C++ menu is gone");
        let ui = engine.ui_mut().unwrap();
        assert!(confirm::find(ui).is_none() && pause::find(ui).is_none());
        println!("tree.jsonl dump {dump} ({label}): NN_Confirm and NN_Pause gone");
    }
}

/// The C++ dumps' node counts of the pause menu and the two load and save
/// windows.
const PAUSE_NODES: usize = 14;
const LOAD_SAVE_1_NODES: usize = 30;
const LOAD_SAVE_2_NODES: usize = 27;
/// The C++ dump's node count of the quit's yes/no box: the window, its
/// frame, the question, the two buttons and their captions.
const CONFIRM_NODES: usize = 7;
/// The exit dialog's nodes: the window, its two frames, the question, the
/// two buttons and their captions.
const EXIT_NODES: usize = 8;

/// The exit dialog (`NN_Exit`, `game_app::neuronet::exit`), which no run
/// dumps yet: its tree as `NnExit::Create` makes it on the original data,
/// the pause menu it closes, and its answers.
#[test]
fn the_exit_dialog_follows_its_create() {
    let Some((mut engine, _events)) = bar_engine() else {
        return;
    };
    let menu = pause::open(engine.ui_mut().unwrap(), PauseInput::default()).expect("NN_Pause");
    let ui = engine.ui_mut().unwrap();
    let dialog = exit::open(ui, false).expect("NN_Exit");
    assert!(exit::open(ui, false).is_none(), "one at a time");
    assert!(!ui.contains(menu), "the pause menu closes (CloseNow)");
    frame(&mut engine);
    let ui = engine.ui_mut().unwrap();
    let nodes = dump_nodes(ui, 0).nodes;
    let tree = subtree(&nodes, "NN_Exit");
    let names: Vec<&str> = tree.iter().map(|l| field(l, "name")).collect();
    assert_eq!(
        names,
        [
            "\"NN_Exit\"",
            "\"ExitFrame\"",
            "\"ExitTextFrame\"",
            "\"ExitText\"",
            "\"ExitButtonBox0\"",
            "\"ExitButtonText0\"",
            "\"ExitButtonBox1\"",
            "\"ExitButtonText1\"",
        ]
    );
    assert_eq!(field(&tree[0], "p"), "-1", "a root window");
    assert!(
        tree[1..]
            .iter()
            .all(|l| field(l, "p") == "0" && field(l, "d") == "1")
    );
    let n = ui.node(dialog).unwrap();
    assert_eq!((n.draw_layer, n.draw_sub_layer), (0x6e, 6));
    let count = tree.len();
    // With a run of `base_screens.txt`: the main menu's dump labelled
    // `exit`, then the dialog's own USER_CANCEL (back) and `exit-closed`.
    let text = std::env::var_os("OUTPOST_CLIENT_ORACLE_BASE_DIR")
        .map(|dir| fs::read_to_string(PathBuf::from(dir).join("tree.jsonl")).expect("tree.jsonl"));
    match &text {
        Some(text) => compare_window(&mut engine, text, "exit", "NN_Exit", EXIT_NODES),
        None => println!("notice: OUTPOST_CLIENT_ORACLE_BASE_DIR is not set; NN_Exit not compared"),
    }
    let ui = engine.ui_mut().unwrap();
    assert_eq!(
        exit::on_event(ui, dialog, 0xf),
        Some(exit::ExitAnswer::Back)
    );
    assert!(!ui.contains(dialog));
    if let Some(text) = &text {
        let (dump, cpp) = cpp_nodes(text, "exit-closed");
        assert!(!cpp.is_empty(), "the C++ dump {dump} has nodes");
        assert!(
            subtree(&cpp, "NN_Exit").is_empty(),
            "the C++ dialog is gone"
        );
        println!("tree.jsonl dump {dump} (exit-closed): NN_Exit gone");
    }
    // The second button goes back, the first quits; each deletes the box.
    let dialog = exit::open(ui, false).expect("NN_Exit");
    assert_eq!(exit::click(ui, dialog, 1), Some(exit::ExitAnswer::Back));
    assert!(!ui.contains(dialog));
    let dialog = exit::open(ui, false).expect("NN_Exit");
    assert_eq!(exit::on_event(ui, dialog, 0x14), None);
    assert_eq!(
        exit::on_event(ui, dialog, 0x13),
        Some(exit::ExitAnswer::Quit)
    );
    assert!(exit::find(ui).is_none());
    assert_eq!(count, EXIT_NODES);
    println!("NN_Exit: {count} nodes as its Create makes them");
}

/// The pause menu's quit on the original data: the yes/no box under the
/// menu with the question 0x75b, and its answers to the menu (a no keeps
/// it; a yes posts `USER_EXIT_GAME` and closes it at its next update).
#[test]
fn the_quit_raises_the_yes_no_box() {
    let Some((mut engine, _events)) = bar_engine() else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    // Docked: the fifth row is the quit.
    let input = PauseInput {
        docked: true,
        ..PauseInput::default()
    };
    let menu = pause::open(ui, input).expect("NN_Pause");
    assert_eq!(
        pause::click_row(ui, menu, 4),
        Some(PauseAction::ConfirmQuit)
    );
    let dialog = confirm::find(ui).expect("NN_Confirm");
    assert_eq!(ui.modal_capture_count, 1);
    assert_eq!(ui.key_focus(), Some(dialog));
    frame(&mut engine);
    let ui = engine.ui_mut().unwrap();
    let nodes = dump_nodes(ui, 0).nodes;
    let tree = subtree(&nodes, "NN_Confirm");
    let names: Vec<&str> = tree.iter().map(|l| field(l, "name")).collect();
    assert_eq!(
        names,
        [
            "\"NN_Confirm\"",
            "\"Confirm_deleteBox\"",
            "\"Confirm_delTxt\"",
            "\"Confirm_delBtnYes\"",
            "\"Confirm_delBtnNo\"",
            "\"Confirm_delBtnYesText\"",
            "\"Confirm_delBtnNoText\"",
        ]
    );
    let question = ui.widget::<confirm::NnConfirm>(dialog).unwrap();
    assert!(!question.question.is_empty(), "ids 0x75b's text");
    assert_eq!(question.style, b"ConfirmText");
    // No: the box goes, the menu stays.
    assert_eq!(confirm::click(ui, dialog, false), Some(0));
    assert!(confirm::find(ui).is_none() && ui.contains(menu));
    assert_eq!((ui.modal_capture_count, ui.key_focus()), (0, None));
    // The answered box is gone: another click, key or deletion with the old
    // handle does nothing (PT112).
    assert_eq!(confirm::click(ui, dialog, true), None);
    let _ = confirm::on_event(ui, dialog, 0x13);
    ui.delete_tree(dialog);
    assert!(!ui.widget::<pause::NnPause>(menu).unwrap().close_pending);
    // The keys' no (0xf, 0x12) closes the box once as well.
    for no in [0xf, 0x12] {
        pause::click_row(ui, menu, 4);
        let dialog = confirm::find(ui).expect("NN_Confirm");
        assert!(confirm::on_event(ui, dialog, no));
        assert!(confirm::find(ui).is_none() && ui.contains(menu));
        let _ = confirm::on_event(ui, dialog, 0x13);
        assert!(!ui.widget::<pause::NnPause>(menu).unwrap().close_pending);
        assert_eq!((ui.modal_capture_count, ui.key_focus()), (0, None));
    }
    // Yes: the menu's close is pending.
    pause::click_row(ui, menu, 4);
    let dialog = confirm::find(ui).expect("NN_Confirm");
    assert_eq!(confirm::click(ui, dialog, true), Some(1));
    assert!(ui.widget::<pause::NnPause>(menu).unwrap().close_pending);
    assert!(confirm::find(ui).is_none());
    assert_eq!((ui.modal_capture_count, ui.key_focus()), (0, None));
}

/// The notice's nodes (mode 1): the window, its frame, the text with its
/// automatic scroll bar, the session's first (`ScrollV_1`), the yes and no
/// boxes with their caption windows, and the X box.
const NOTICE_NODES: usize = 9;

/// The ids of the main menu's multiplayer prompts (`TypeSelect::Slot23`'s
/// case 4): the notice and its style, the choice's question and its
/// captions.
const NOTICE_IDS: u32 = 0x601eb;
const NOTICE_STYLE: u16 = 0xc9b7;
const CHOICE_IDS: u32 = 0x601f0;
const LAN_IDS: u32 = 0x601ed;
const INTERNET_IDS: u32 = 0x601ec;

/// `LoadIdsIntoRdl(ids, list)` and, when it loads, `RdlRemoveLastParagraph`.
fn trimmed_ids(engine: &mut Engine<RecordingBackend>, ids: u32) -> RenderDisplayList {
    let catalogs = engine.ui_mut().unwrap().catalogs.clone().expect("catalogs");
    let mut list = RenderDisplayList::new();
    if load_ids(&mut list, &catalogs, ids) {
        list.remove_last_paragraph();
    }
    list
}

/// The run's main menu prompt, as `base_screens.txt` answers it: the
/// notice made, laid out and answered no.
fn menu_prompts(engine: &mut Engine<RecordingBackend>) {
    let ui = engine.ui_mut().unwrap();
    let notice = prompt::open_yes_no(ui, NOTICE_IDS, NOTICE_STYLE, 0, 0).expect("NN_Prompt");
    frame(engine);
    prompt::click(engine.ui_mut().unwrap(), notice, PromptBox::No);
    frame(engine);
}

/// The prompt's subtree names after a frame.
fn prompt_names(engine: &mut Engine<RecordingBackend>) -> Vec<String> {
    frame(engine);
    let nodes = dump_nodes(engine.ui_mut().unwrap(), 0).nodes;
    subtree(&nodes, "NN_Prompt")
        .iter()
        .map(|l| field(l, "name").trim_matches('"').to_owned())
        .collect()
}

/// The main menu's multiplayer prompts (`NN_Prompt`,
/// `game_app::neuronet::prompt`) on the original data: the online-play
/// notice (`NnPromptRunYesNo(0x601eb, 0xc9b7)`, mode 1), then the
/// reference's LAN or Internet choice (`NnPromptRunChoice`, mode 2) and
/// their answers. With a run of `base_screens.txt`, which answers the
/// notice with No, its tree against the dump labelled `prompt-notice`, and
/// `prompt-closed` without a prompt.
#[test]
fn the_multiplayer_prompts_equal_the_cpp_clients_dumps() {
    let Some((mut engine, _events)) = bar_engine() else {
        return;
    };
    let text = std::env::var_os("OUTPOST_CLIENT_ORACLE_BASE_DIR")
        .map(|dir| fs::read_to_string(PathBuf::from(dir).join("tree.jsonl")).expect("tree.jsonl"));
    if text.is_none() {
        println!("notice: OUTPOST_CLIENT_ORACLE_BASE_DIR is not set; NN_Prompt not compared");
    }

    // The notice.
    let ui = engine.ui_mut().unwrap();
    let notice = prompt::open_yes_no(ui, NOTICE_IDS, NOTICE_STYLE, 0, 0).expect("NN_Prompt");
    assert_eq!(
        prompt::raise(ui, prompt::PromptPayload::default()),
        Some(notice),
        "reused"
    );
    assert_eq!((ui.modal_capture_count, ui.key_focus()), (1, Some(notice)));
    let expected = [
        "NN_Prompt",
        "PromptFrame",
        "PromptText",
        "PromptYes",
        "PromptYesText",
        "PromptNo",
        "PromptNoText",
        "PromptExit",
    ];
    // The notice's text is longer than its window: a scroll bar.
    let mut notice_names = expected.map(String::from).to_vec();
    notice_names.insert(3, "ScrollV_1".to_owned());
    assert_eq!(prompt_names(&mut engine), notice_names);
    let ui = engine.ui_mut().unwrap();
    let n = ui.node(notice).unwrap();
    assert_eq!((n.draw_layer, n.draw_sub_layer), (0x6e, 6));
    if let Some(text) = &text {
        compare_window(
            &mut engine,
            text,
            "prompt-notice",
            "NN_Prompt",
            NOTICE_NODES,
        );
    }
    let ui = engine.ui_mut().unwrap();
    let answer = prompt::click(ui, notice, PromptBox::Yes).expect("an answer");
    assert!(prompt::yes_no_result(&answer));
    assert!(prompt::find(ui).is_none());
    assert_eq!((ui.modal_capture_count, ui.key_focus()), (0, None));

    // The choice, its question and captions trimmed as the caller does.
    let question = trimmed_ids(&mut engine, CHOICE_IDS);
    let lan = trimmed_ids(&mut engine, LAN_IDS);
    let internet = trimmed_ids(&mut engine, INTERNET_IDS);
    assert!(!question.nodes.is_empty() && !lan.nodes.is_empty() && !internet.nodes.is_empty());
    let ui = engine.ui_mut().unwrap();
    let choice =
        prompt::open_choice(ui, &question, NOTICE_STYLE, &lan, &internet).expect("NN_Prompt");
    assert_eq!(prompt_names(&mut engine), expected);
    let ui = engine.ui_mut().unwrap();
    let answer = prompt::click(ui, choice, PromptBox::Exit).expect("an answer");
    assert_eq!(prompt::choice_result(&answer, -1), None, "no choice");
    assert!(prompt::find(ui).is_none());
    if let Some(text) = &text {
        let (dump, cpp) = cpp_nodes(text, "prompt-closed");
        assert!(!cpp.is_empty(), "the C++ dump {dump} has nodes");
        assert!(
            subtree(&cpp, "NN_Prompt").is_empty(),
            "the C++ prompt is gone"
        );
        println!("tree.jsonl dump {dump} (prompt-closed): NN_Prompt gone");
    }

    // The other answers: the choice's boxes, the notice's events and
    // Slot23's.
    let ui = engine.ui_mut().unwrap();
    let choice =
        prompt::open_choice(ui, &question, NOTICE_STYLE, &lan, &internet).expect("NN_Prompt");
    let answer = prompt::click(ui, choice, PromptBox::Yes).unwrap();
    assert_eq!(prompt::choice_result(&answer, -1), Some(0));
    let choice =
        prompt::open_choice(ui, &question, NOTICE_STYLE, &lan, &internet).expect("NN_Prompt");
    let answer = prompt::click(ui, choice, PromptBox::No).unwrap();
    assert_eq!(prompt::choice_result(&answer, -1), Some(1));
    let notice = prompt::open_yes_no(ui, NOTICE_IDS, NOTICE_STYLE, 0, 0).unwrap();
    assert_eq!(prompt::on_event(ui, notice, 0x11), None);
    assert!(!prompt::yes_no_result(
        &prompt::on_event(ui, notice, 0xf).unwrap()
    ));
    let notice = prompt::open_yes_no(ui, NOTICE_IDS, NOTICE_STYLE, 0, 0).unwrap();
    assert!(prompt::yes_no_result(
        &prompt::slot23(ui, notice, 0xf004).unwrap()
    ));
    let notice = prompt::open_yes_no(ui, NOTICE_IDS, NOTICE_STYLE, 0, 0).unwrap();
    assert_eq!(prompt::click(ui, notice, PromptBox::No).unwrap().result, 0);
    assert_eq!(ui.modal_capture_count, 0);

    // The text entry (mode 0): the edit box, the OK box, its text (the
    // notice's ids again, so its text takes the next scroll bar).
    let seed: Vec<u16> = "pw".encode_utf16().collect();
    let entry = prompt::open_text_entry(ui, NOTICE_IDS, &seed, 0).unwrap();
    assert_eq!(
        prompt_names(&mut engine),
        [
            "NN_Prompt",
            "PromptFrame",
            "PromptText",
            "ScrollV_2",
            "PromptEdit",
            "PromptOk",
            "PromptOkText",
            "PromptExit",
        ]
    );
    let ui = engine.ui_mut().unwrap();
    let answer = prompt::click(ui, entry, PromptBox::Yes).unwrap();
    assert_eq!(answer.result, 1);
    assert_eq!(answer.text.as_deref(), Some(&seed[..]));
}

/// The data files with a letterbox the test raises and lowers.
struct LetterboxFiles {
    files: DataFiles,
    letterbox: Rc<std::cell::Cell<bool>>,
}

impl UiServices for LetterboxFiles {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        self.files.data_file(path)
    }
    fn letterbox_visible(&mut self) -> bool {
        self.letterbox.get()
    }
}

/// The arrival caption's `Update` (`NnArrivalText::Update`): hidden while
/// the letterbox is up; once it is down, the delay (2 s after
/// `ShowSystemArrival`) runs out and the caption shows and starts typing;
/// typed out, the hold time (2 s) runs out and the window tears itself
/// down. The start system's caption (Omicron Major, no region).
#[test]
fn the_arrival_caption_waits_types_holds_and_goes() {
    use game_app::neuronet::arrival_text::{self, NnArrivalText};
    use neuron_client::ui::tree::VISIBLE;
    let Some((mut engine, _events)) = bar_engine() else {
        return;
    };
    let letterbox = Rc::new(std::cell::Cell::new(true));
    let ui = engine.ui_mut().unwrap();
    ui.services = Box::new(LetterboxFiles {
        files: DataFiles(data_dir()),
        letterbox: letterbox.clone(),
    });
    let mut window = None;
    arrival_text::show_system_now(ui, &mut window, 0x30031);
    let id = window.expect("the arrival caption");
    let caption = ui.widget::<NnArrivalText>(id).unwrap().caption.unwrap();
    let visible = |engine: &mut Engine<RecordingBackend>| {
        let ui = engine.ui_mut().unwrap();
        ui.node(caption).is_some_and(|n| n.flags & VISIBLE != 0)
    };
    let typing = |engine: &mut Engine<RecordingBackend>| {
        let ui = engine.ui_mut().unwrap();
        ui.node(caption)
            .and_then(|n| n.widget())
            .and_then(|w| w.text_control())
            .is_some_and(|t| t.typewriter)
    };
    // Hidden, and the delay does not run, while the letterbox is up.
    for _ in 0..90 {
        frame(&mut engine);
    }
    assert!(!visible(&mut engine), "hidden under the letterbox");
    let ui = engine.ui_mut().unwrap();
    assert_eq!(
        ui.widget::<NnArrivalText>(id).unwrap().delay.to_bits(),
        2.0f32.to_bits()
    );
    // The letterbox down: the delay runs out after 2 s (61 frames of 1/30).
    letterbox.set(false);
    let mut shown_at = None;
    for n in 1..=90 {
        frame(&mut engine);
        if visible(&mut engine) {
            shown_at = Some(n);
            break;
        }
    }
    let shown_at = shown_at.expect("the caption shows once the delay runs out");
    assert!((60..=62).contains(&shown_at), "shown at frame {shown_at}");
    assert!(typing(&mut engine), "it starts typing as it shows");
    // Typed out, then held 2 s, then torn down.
    let mut typed_at = None;
    let mut gone_at = None;
    for n in 1..=400 {
        frame(&mut engine);
        let ui = engine.ui_mut().unwrap();
        if ui.widget::<NnArrivalText>(id).is_none() {
            gone_at = Some(n);
            break;
        }
        if typed_at.is_none() && !typing(&mut engine) {
            typed_at = Some(n);
        }
    }
    let typed_at = typed_at.expect("the caption finishes typing");
    let gone_at = gone_at.expect("the window tears itself down");
    let held = gone_at - typed_at;
    assert!((59..=62).contains(&held), "held {held} frames after typing");
    let ui = engine.ui_mut().unwrap();
    assert!(ui.node(caption).is_none(), "its caption went with it");
    // The client's handle is dead: a new show makes a new window.
    let mut again = window;
    arrival_text::show_system_now(ui, &mut again, 0x30031);
    assert_ne!(again, window);
    assert!(ui.widget::<NnArrivalText>(again.unwrap()).is_some());
}

/// The client's own panel inputs (`neuronet::panel_sources`, which
/// `ClientCore::sync_bar` fills the bar's inputs from each frame) over the
/// game data and the player's state as the client holds them: docked at the
/// base, its market filled as the base loads, the player's money from
/// `newplayer.fl`, no ship, and with `OUTPOST_CLIENT_ORACLE_BASE_DIR` set
/// the run's base, visit map (`SendCommonSetVisitedState`, as the receiver
/// reads it) and mission log. They are the inputs the comparison above gives
/// the panels, with no rank answer (rank 0) and no vibe store (feeling 1),
/// which only the dealers read. Without a run the base is the first base of the
/// saves (`he01_01_Base`), with an empty visit map and log.
#[test]
fn the_clients_panel_sources_give_the_compared_inputs() {
    use game_app::neuronet::panel_sources::{PanelFrame, PanelSources};
    use game_app::receiver::PlayerState;

    let data = game_data();
    if data.universe.bases.is_empty() {
        return;
    }
    let host = Host::new(data_dir());
    let run = std::env::var_os("OUTPOST_CLIENT_ORACLE_BASE_DIR").map(PathBuf::from);
    let base = run
        .as_deref()
        .map_or_else(|| create_id(b"he01_01_Base"), run_base);
    let (money, _) = new_player().expect("newplayer.fl's money");
    let mut player = PlayerState {
        credits: money.cast_unsigned(),
        ..PlayerState::default()
    };
    if let Some(dir) = &run {
        let iclient = fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
        if let Some(line) = last_call(&iclient, "SendCommonSetVisitedState", u32::MAX) {
            let block = hex_bytes(string_field(line, "Data"));
            let count = i32::from_le_bytes(block[..4].try_into().unwrap());
            for index in 0..usize::try_from(count).unwrap_or(0) {
                let at = 4 + index * 5;
                let Some(&flags) = block.get(at + 4) else {
                    break;
                };
                let id = u32::from_le_bytes(block[at..at + 4].try_into().unwrap());
                player.visited.insert(id, flags);
            }
        }
        let log = last_call(&iclient, "SendCommonSetMissionLog", u32::MAX)
            .expect("the run's mission log");
        player.mission_log = hex_bytes(string_field(log, "Data"));
    }
    let market = base_market(&data, base);
    let mut sources = PanelSources::default();
    sources.load_infocard_map(Some(&host));
    let mut inputs = PanelInputs::default();
    sources.fill(
        &PanelFrame {
            data: Some(&data),
            source: Some(&host),
            cli: None,
            server: 1,
            player: Some(&player),
            story_star: None,
            base_id: base,
            base_loads: 1,
            market: Some(&market),
            space_system: 0,
            player_position: None,
            ship_model: None,
            single_player: true,
            vibes: None,
            player_vibe: -1,
            player_base: 0,
            player_pose: None,
            route_positions: &[],
        },
        &mut inputs,
    );

    // No rank answer arrived (`G_PlayerRankLevel`'s 0; run r1 answers 0 at
    // each dealer); without the session's vibe store the feeling is 1, as
    // the store answers for a missing record.
    let expected = InventoryInput {
        rank_level: 0,
        base_feeling: 1.0,
        ..inventory_input(&data, base)
    };
    assert_eq!(inputs.inventory, expected);
    assert!(
        !inputs.inventory.market.as_ref().unwrap().stocked.is_empty(),
        "the base sells goods"
    );

    let help = &inputs.help;
    let base_data = data.universe.bases.get(&base).expect("the base");
    let system = data.universe.systems.get(&base_data.system).unwrap();
    assert!(help.docked);
    assert_eq!(help.system_name_ids, system.strid_name);
    assert_eq!(help.base_name_ids, base_data.strid_name);
    assert_ne!(help.base_ids_info, 0, "the base's infocard");
    assert!(help.infocard.is_some(), "the infocard map's entry");
    assert_eq!(inputs.navmap.player_system, base_data.system);
    assert_eq!(inputs.navmap.player_system_name_ids, system.strid_name);
    if let Some(dir) = &run {
        let compared = help_input(dir, &data, base);
        assert_eq!(
            (help.base_ids_info, help.visit_flags, help.infocard),
            (
                compared.base_ids_info,
                compared.visit_flags,
                compared.infocard
            )
        );
        let story = story_star_input(dir, u32::MAX);
        assert_eq!(inputs.story_star.history, story.history);
        assert!(!inputs.story_star.history.is_empty());
        let navmap = navmap_input(dir, &data, base, u32::MAX);
        assert_eq!(
            inputs.navmap.player_system_hidden,
            navmap.player_system_hidden
        );
    }
    println!(
        "panel sources at base {base}: {} stocked goods, infocard {}, {} history records",
        inputs.inventory.market.as_ref().unwrap().stocked.len(),
        help.base_ids_info,
        inputs.story_star.history.len()
    );
}
