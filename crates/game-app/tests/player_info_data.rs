//! The NeuroNet player-information sheet (`game_app::neuronet::player_info`,
//! P5.10) on the original data in `outdir/`, and, with
//! `OUTPOST_CLIENT_ORACLE_BASE_DIR` set to a C++ client-oracle run of
//! `base_screens.txt` (run r1), against the same window in the run's tree
//! dump labelled `nn-playerinfo` (`command USER_PLAYER_STATS`).
//!
//! The NeuroNet bar opens the panel on its command event (`0x65`, the
//! dispatcher's mode 1): it slides its player-information button to the
//! panel's origin, grows the background and makes the window under the
//! button at the end of the scale. The window then asks the server for
//! the statistics once a second and takes its answer (D1151 in the port):
//! the test gives it the last answer the run records before the dump (its
//! `SendCommonRequestPlayerStats`), over the player's visit map from the
//! run's `SendCommonSetVisitedState` and the factions' names and the ship
//! types of the game data. It runs the window's updates and draws, which
//! set the rows, then compares its subtree with the dump's, the nodes'
//! indices and depths counted from the window. The
//! window is built on the engine's UI manager (the recording backend, the
//! fake font backend), whose mesh loader gives `Create` its mesh's box.
//! Left out: `rtti` (decision O53 (4)) and the text windows' heights, which
//! only the Windows font backend gives.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::hud_events::{EVENT_CANCEL, EventServices, HudEvents, dispatch};
use game_app::neuronet::main_button::BarGates;
use game_app::neuronet::{self, PanelInputs, SharedPanelMaker, main_button, player_info};
use game_app::oracle::tree::dump_nodes;
use game_sim::data::config::{DataConfig, GameData};
use neuron_client::engine::{Engine, EngineConfig};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::ui::montage;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::shape::FixedTextures;
use neuron_client::ui::tree::{NodeId, QuadHost};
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

/// The subtree of the node named `name` among `lines` (one dump's node
/// lines in order), with `i` and `p` counted from that node and without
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
            .replacen(&format!("\"p\":{p},"), &format!("\"p\":{},", p - root), 1)
            .replacen(&format!("\"d\":{d},"), &format!("\"d\":{},", d - depth), 1);
        out.push(comparable(&rebased));
    }
    out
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

/// The frame of the C++ run's tree dump `dump`.
fn dump_frame(tree: &str, dump: u32) -> u32 {
    let marker = format!("\"dump\":{dump},");
    let line = tree
        .lines()
        .find(|l| l.contains("\"rec\":\"dump\"") && l.contains(&marker))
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

/// The game data of the master copy.
fn game_data() -> GameData {
    let config = DataConfig::read(&Host::new(exe_dir()), b"OutpostFrontier.ini").expect("the ini");
    let mut data = GameData::new();
    data.load(&Host::new(data_dir()), &config, None);
    data
}

/// What the sheet reads of the game data: the factions' names and the ship
/// archetypes' types; the player's visit map is `visit_flags`.
fn input(data: &GameData, visit_flags: BTreeMap<u32, u8>) -> player_info::PlayerInfoInput {
    player_info::PlayerInfoInput {
        single_player: true,
        affiliation: u32::MAX,
        visit_flags,
        group_names: data
            .reputation
            .groups()
            .map(|(id, _)| (id, data.reputation.get_name(id)))
            .collect(),
        group_infocards: data
            .reputation
            .groups()
            .map(|(id, _)| (id, data.reputation.get_info_card(id)))
            .collect(),
        ship_types: data
            .archetypes
            .ships
            .iter()
            .map(|(&id, ship)| (id, ship.eq_obj.root.object_type))
            .collect(),
    }
}

/// The bytes of a record's `Data` field (hex).
fn data_bytes(line: &str) -> Vec<u8> {
    let at = line.find("\"Data\":\"").expect("Data") + 8;
    let end = at + line[at..].find('"').expect("the end of Data");
    (at..end)
        .step_by(2)
        .map(|i| u8::from_str_radix(&line[i..i + 2], 16).expect("hex"))
        .collect()
}

fn le_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// The client's visit map from the run's `SendCommonSetVisitedState` calls
/// up to `frame` (each a count and that many id and flags entries, stored
/// as the client stores them).
fn visit_map(iclient: &str, frame: u32) -> BTreeMap<u32, u8> {
    let mut map = BTreeMap::new();
    for line in iclient.lines().filter(|l| {
        l.contains("\"m\":\"SendCommonSetVisitedState\"")
            && field(l, "frame").parse::<u32>().unwrap() <= frame
    }) {
        let b = data_bytes(line);
        let count = le_u32(&b, 0) as usize;
        for n in 0..count {
            let at = 4 + n * 5;
            player_info::set_player_visit_flags(&mut map, le_u32(&b, at), b[at + 4]);
        }
    }
    map
}

/// The last statistics block the server answered with up to `frame` (the
/// run's `SendCommonRequestPlayerStats`, IClient slot 94).
fn last_stats(iclient: &str, frame: u32) -> Option<player_info::PlayerStats> {
    let line = iclient.lines().rev().find(|l| {
        l.contains("\"m\":\"SendCommonRequestPlayerStats\"")
            && field(l, "frame").parse::<u32>().unwrap() <= frame
    })?;
    let b = data_bytes(line);
    let i = |at: usize| le_u32(&b, at).cast_signed();
    let kills = i(0x20) as usize;
    let reps = i(0x30) as usize;
    assert_eq!(b.len(), 0x34 + 8 * (kills + reps), "the block's size");
    let pair = |at: usize| (le_u32(&b, at), le_u32(&b, at + 4));
    Some(player_info::PlayerStats {
        total_missions: i(0),
        total_time_seconds: f32::from_bits(le_u32(&b, 0x10)),
        systems_visited: i(0x14),
        bases_visited: i(0x18),
        jump_holes_found: i(0x1c),
        level: i(0x24),
        worth: i(0x28),
        next_level_requirement: i(0x2c),
        ship_kills: (0..kills)
            .map(|n| {
                let (a, c) = pair(0x34 + 8 * n);
                (a, c.cast_signed())
            })
            .collect(),
        reputations: (0..reps)
            .map(|n| {
                let (g, f) = pair(0x34 + 8 * (kills + n));
                (g, f32::from_bits(f))
            })
            .collect(),
    })
}

/// The opened sheet: the engine, the HUD command registry and the window.
struct Sheet {
    engine: Engine<RecordingBackend>,
    events: Rc<RefCell<HudEvents>>,
    id: NodeId,
}

/// The bar's player-information command (`USER_PLAYER_STATS`).
const USER_PLAYER_STATS: u32 = 0x65;

/// More frames than the bar's slide and scale take.
const OPEN_FRAMES: u32 = 120;

/// The sheet as the bar opens it on the engine's UI manager with `input`,
/// given `stats` (the server's answer) when there is one, after `frames`
/// updates and draws; `None` without the data.
fn sheet_with(
    input: player_info::PlayerInfoInput,
    stats: Option<&player_info::PlayerStats>,
    frames: u32,
) -> Option<Sheet> {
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
    // The client's HUD command registry, so the bar's command routes as in
    // the client.
    let events = Rc::new(RefCell::new(HudEvents::with_static_handlers()));
    ui.services = Box::new(EventServices {
        inner: Box::new(files),
        events: Rc::clone(&events),
    });
    neuronet::register(&mut ui.factory);
    let mut bar = None;
    main_button::system_init(ui, &mut bar, true, true);
    ui.cursor_drawn = true;
    main_button::set_gates(
        ui,
        bar,
        BarGates {
            docked: true,
            ..BarGates::default()
        },
    );
    let inputs = PanelInputs {
        player_info: input,
        ..PanelInputs::default()
    };
    main_button::set_panel_maker(
        ui,
        bar,
        Box::new(SharedPanelMaker(
            Rc::new(RefCell::new(inputs)),
            Rc::default(),
        )),
    );
    // `command USER_PLAYER_STATS`: the bar slides the button to the panel's
    // origin, grows the background and makes the window at the end.
    events.borrow_mut().record.down = true;
    assert!(
        dispatch(ui, &events, USER_PLAYER_STATS, 1),
        "the bar takes USER_PLAYER_STATS"
    );
    let mut opened = None;
    for _ in 0..OPEN_FRAMES {
        ui.update_all(1.0 / 30.0);
        ui.draw_all(&mut QuadHost::default());
        opened = ui.find_by_name(player_info::CLASS);
        if opened.is_some() {
            break;
        }
    }
    let id = opened.expect("NN_PlayerInfo");
    if let Some(stats) = stats {
        player_info::on_player_stats(ui, id, stats);
    }
    for _ in 0..frames {
        ui.update_all(1.0 / 30.0);
        ui.draw_all(&mut QuadHost::default());
    }
    Some(Sheet { engine, events, id })
}

/// The sheet with no statistics and an empty visit map.
fn sheet(frames: u32) -> Option<Sheet> {
    sheet_with(
        player_info::PlayerInfoInput {
            single_player: true,
            affiliation: u32::MAX,
            ..player_info::PlayerInfoInput::default()
        },
        None,
        frames,
    )
}

#[test]
fn the_sheet_builds_its_controls() {
    let Some(Sheet { mut engine, id, .. }) = sheet(1) else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    assert_eq!(ui.node(id).unwrap().name(), player_info::CLASS);
    let window = ui.widget::<player_info::NnPlayerInfo>(id).unwrap();
    assert!(window.factions.is_empty());
    assert!(window.stat_values.iter().all(Option::is_some));
    assert_eq!(ui.children(id).len(), 58);
}

#[test]
fn the_sheet_equals_the_cpp_clients_dump() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_BASE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_BASE_DIR is not set; nothing was compared");
        return;
    };
    let text = fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let dump = dump_labelled(&text, "nn-playerinfo").expect("a dump labelled nn-playerinfo");
    let frame = dump_frame(&text, dump);
    let iclient = fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let stats = last_stats(&iclient, frame).expect("the server's statistics before the dump");
    let data = game_data();
    let Some(Sheet {
        mut engine, events, ..
    }) = sheet_with(input(&data, visit_map(&iclient, frame)), Some(&stats), 2)
    else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    let prefix = format!("{{\"dump\":{dump},\"i\":");
    let cpp: Vec<String> = text
        .lines()
        .filter(|l| l.starts_with(&prefix))
        .map(String::from)
        .collect();
    let port = dump_nodes(ui, dump).nodes;
    let ours = subtree(&port, "NN_PlayerInfo");
    let theirs = subtree(&cpp, "NN_PlayerInfo");
    // The window and its 58 controls; a comparison of nothing fails.
    assert_eq!(theirs.len(), 59, "NN_PlayerInfo in the C++ dump {dump}");
    for (a, b) in ours.iter().zip(&theirs) {
        assert_eq!(a, b);
    }
    assert_eq!(ours.len(), theirs.len(), "NN_PlayerInfo's nodes");
    println!(
        "tree.jsonl dump {dump}: {} nodes of NN_PlayerInfo are equal",
        ours.len()
    );
    // The whole bar: the slid button at the panel's origin, no background,
    // the roots' highlights. The bar is a root, whose parent index the
    // subtree's renumbering does not keep: its children are compared.
    let ours = subtree(&port, "NN_MainButton");
    let theirs = subtree(&cpp, "NN_MainButton");
    assert!(theirs.len() > 59, "NN_MainButton in the C++ dump {dump}");
    for (a, b) in ours.iter().zip(&theirs).skip(1) {
        assert_eq!(a, b);
    }
    assert_eq!(ours.len(), theirs.len(), "NN_MainButton's nodes");
    println!(
        "tree.jsonl dump {dump}: {} nodes under NN_MainButton are equal",
        ours.len() - 1
    );
    // `command USER_CANCEL`: the cancel stack's pop closes the panel, whose
    // slot 23 0xEF02 deletes the window; the bar after the close.
    let closed = dump_labelled(&text, "nn-playerinfo-closed").expect("nn-playerinfo-closed");
    events.borrow_mut().record.down = true;
    assert!(
        dispatch(ui, &events, EVENT_CANCEL, 1),
        "the cancel stack closes NN_PlayerInfo"
    );
    for _ in 0..dump_frame(&text, closed) - frame {
        ui.update_all(1.0 / 30.0);
        ui.draw_all(&mut QuadHost::default());
    }
    assert!(
        ui.find_by_name(player_info::CLASS).is_none(),
        "NN_PlayerInfo is deleted"
    );
    let prefix = format!("{{\"dump\":{closed},\"i\":");
    let cpp: Vec<String> = text
        .lines()
        .filter(|l| l.starts_with(&prefix))
        .map(String::from)
        .collect();
    assert!(subtree(&cpp, "NN_PlayerInfo").is_empty());
    let port = dump_nodes(ui, closed).nodes;
    let ours = subtree(&port, "NN_MainButton");
    let theirs = subtree(&cpp, "NN_MainButton");
    assert!(theirs.len() > 1, "NN_MainButton in the C++ dump {closed}");
    for (a, b) in ours.iter().zip(&theirs).skip(1) {
        assert_eq!(a, b);
    }
    assert_eq!(ours.len(), theirs.len(), "NN_MainButton's nodes");
    println!(
        "tree.jsonl dump {closed}: {} nodes under NN_MainButton are equal",
        ours.len() - 1
    );
}
