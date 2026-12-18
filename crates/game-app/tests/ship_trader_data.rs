//! The base's ship dealer (`game_app::neuronet::ship_trader`, P5.10) on the
//! original data in `outdir/`, and, with `OUTPOST_CLIENT_ORACLE_BASE_DIR`
//! set to a C++ client-oracle run of `base_screens.txt` (run r1), against
//! the same window in the run's tree dump labelled `ship-dealer`.
//!
//! The dealer character of the base's ship dealer room makes the window
//! with no parent (`open`). Its input comes from the game data and the
//! run's own records: the base is the one the run's `SendServerSetStartRoom`
//! names (iclient.jsonl; the ship dealer room's `room` record in
//! layout.jsonl names the same base), found among `universe.ini`'s bases by
//! its id; its market is filled as the base loads (`base::market::fill`,
//! the rand state not the C++'s, which no shipped base's variance reads)
//! and its ships come through `market_ship_rows`, its name from
//! the universe, the money and rank from `outdir/newplayer.fl`. The player
//! has no ship archetype there: the reference sets it from two places, the
//! `SendServerSetShipArch` IClient call, which the oracle's IClient proxy
//! records and which the run does not make before the dump (the test checks
//! that), and the character record the load's `IServer::CharacterSelect`
//! answers (`ApplyCharacterSelectEquipFields`), which no oracle file records;
//! the input keeps no ship for the latter (D1144). The dump has none of the
//! current ship's controls. The test runs the
//! window's update and draw, then compares its subtree with the dump's,
//! the nodes' indices counted from the window. The window is built on the
//! engine's UI manager (the recording backend, the fake font backend).
//! Left out: `rtti` (decision O53 (4)) and the text windows' heights, which
//! only the Windows font backend gives.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::base::market::ClientMarket;
use game_app::neuronet::ship_hardpoints::{self, ShipModel};
use game_app::neuronet::ship_view::ShipViewControl;
use game_app::neuronet::{self, market, ship_trader};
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

/// The subtree of the root named `name` among `lines` (one dump's node
/// lines in order), with `i` and `p` counted from the root and without
/// `rtti` and the text heights.
fn subtree(lines: &[String], name: &str) -> Vec<String> {
    let start = lines
        .iter()
        .position(|l| field(l, "d") == "0" && field(l, "name") == format!("\"{name}\""));
    let Some(start) = start else {
        return Vec::new();
    };
    let root: i64 = field(&lines[start], "i").parse().unwrap();
    let mut out = Vec::new();
    for (n, line) in lines[start..].iter().enumerate() {
        if n > 0 && field(line, "d") == "0" {
            break;
        }
        let i: i64 = field(line, "i").parse().unwrap();
        let p: i64 = field(line, "p").parse().unwrap();
        let p = if p < 0 { p } else { p - root };
        let rebased = line
            .replacen(&format!("\"i\":{i},"), &format!("\"i\":{},", i - root), 1)
            .replacen(
                &format!("\"p\":{},", field(line, "p")),
                &format!("\"p\":{p},"),
                1,
            );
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

/// The window's input at the base `base_id`.
fn input(data: &GameData, base_id: u32) -> ship_trader::ShipTraderInput {
    let (credits, rank_level) = new_player().expect("newplayer.fl's money");
    ship_trader::ShipTraderInput {
        rows: ship_trader::market_ship_rows(data, &base_market(data, base_id)),
        credits,
        current_ship: None,
        has_ship_archetype: false,
        worth: credits,
        rank_level,
        single_player: true,
        base_feeling: 0.0,
        base_name_ids: data
            .universe
            .bases
            .get(&base_id)
            .map_or(0, |b| b.strid_name),
        models: std::collections::BTreeMap::new(),
    }
}

/// The first base of the universe (in its key order) whose market sells
/// ships.
fn a_base_with_ships(data: &GameData) -> u32 {
    data.universe
        .bases
        .keys()
        .copied()
        .find(|&id| !ship_trader::market_ship_rows(data, &base_market(data, id)).is_empty())
        .expect("a base that sells ships")
}

/// The ship dealer as the dealer character opens it on the engine's UI
/// manager with `input`, after `frames` updates and draws; `None` without
/// the data.
fn dealer_window(
    input: ship_trader::ShipTraderInput,
    frames: u32,
) -> Option<(Engine<RecordingBackend>, NodeId)> {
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
    neuronet::register(&mut ui.factory);
    let id = ship_trader::open(ui, input).expect("NN_ShipTrader");
    for _ in 0..frames {
        ui.update_all(1.0 / 30.0);
        ui.draw_all(&mut QuadHost::default());
    }
    Some((engine, id))
}

#[test]
fn every_market_ship_has_its_package_ship_and_icon() {
    let data = game_data();
    let mut rows = 0;
    for &base in data.universe.bases.keys() {
        for row in ship_trader::market_ship_rows(&data, &base_market(&data, base)) {
            assert!(
                row.package && row.ids_name != 0 && row.icon.is_some(),
                "{row:#?}"
            );
            assert!(row.price > 0, "{row:#?}");
            rows += 1;
        }
    }
    assert!(rows > 0, "the markets sell no ship");
}

#[test]
fn the_window_lists_the_markets_ships() {
    if !data_dir().join("INTERFACE").is_dir() {
        return;
    }
    let data = game_data();
    let base = a_base_with_ships(&data);
    let rows = ship_trader::market_ship_rows(&data, &base_market(&data, base))
        .len()
        .min(3);
    let Some((mut engine, id)) = dealer_window(input(&data, base), 1) else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    assert_eq!(ui.node(id).unwrap().name(), ship_trader::CLASS);
    let window = ui.widget::<ship_trader::NnShipTrader>(id).unwrap();
    assert_eq!(window.row_count, rows);
    // Without a ship: the cancel button, five controls a row and its icon,
    // 14 others.
    let icons = window.ship_meshes.iter().flatten().count();
    assert_eq!(ui.children(id).len(), 1 + 5 * rows + icons + 14);
}

/// The view's model of the ship archetype `arch`, as the client loads it
/// (its `DA_archetype`, its companion's material files and the
/// equipment's attachments; no hardpoint names, which need the engine).
fn ship_model(data: &GameData, arch: u32) -> Rc<ShipModel> {
    let ship = data.archetypes.ships.get(&arch).expect("the row's ship");
    let root = &ship.eq_obj.root;
    Rc::new(ShipModel {
        ship_arch_id: arch,
        mesh: data.strings.get(root.da_archetype).to_vec(),
        materials: root
            .material_paths
            .iter()
            .map(|&(p, _)| data.strings.get(p).to_vec())
            .collect(),
        attachments: Rc::new(ship_hardpoints::ship_attachments(data)),
        ..ShipModel::default()
    })
}

/// `SelectRow` loads the row's ship into the view (`LoadShip`) with the
/// package's addons on its hardpoints (`LoadEquipment`) and sets the
/// view's angle for the object and the drag.
#[test]
fn picking_a_row_shows_its_ship_in_the_view() {
    if !data_dir().join("INTERFACE").is_dir() {
        return;
    }
    let data = game_data();
    let base = a_base_with_ships(&data);
    let mut input = input(&data, base);
    let archs = input.ship_arch_ids();
    assert!(!archs.is_empty(), "the rows' hulls");
    input.models = archs.iter().map(|&a| (a, ship_model(&data, a))).collect();
    let addons = input.rows[0].addons.clone();
    let arch = input.rows[0].ship_arch_id;
    let Some((mut engine, id)) = dealer_window(input, 1) else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    let view_id = ui
        .widget::<ship_trader::NnShipTrader>(id)
        .and_then(|w| w.ship_view)
        .expect("the view");
    assert!(
        ui.widget::<ShipViewControl>(view_id)
            .unwrap()
            .ship
            .is_none(),
        "no ship before a row is picked"
    );
    ui.with_widget(id, (), |w, ui| {
        w.as_any_mut()
            .downcast_mut::<ship_trader::NnShipTrader>()
            .expect("the window")
            .select_row(ui, 0);
    });
    let view = ui.widget::<ShipViewControl>(view_id).unwrap();
    assert_eq!(view.ship_arch_id, arch);
    assert!(view.ship.is_some(), "the row's hull is shown");
    assert!(view.equipment_shown);
    let visuals = view.visuals.as_ref().expect("the package's addons");
    let hung = addons
        .iter()
        .filter(|(a, hp)| {
            hp.is_some()
                && data
                    .goods
                    .find_by_archetype(*a)
                    .is_some_and(|g| g.has_visual_attachment())
        })
        .count();
    assert!(
        hung > 0 && visuals.attached() > 0 && visuals.attached() <= hung,
        "{} of {hung} addons hung",
        visuals.attached()
    );
    assert_eq!(view.object_ypr, [162.581, -71.6442, 0.0]);
    assert_eq!(view.drag_ypr, view.object_ypr);
}

#[test]
fn a_market_without_ships_makes_no_window() {
    let Some(mut engine) = engine() else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    neuronet::register(&mut ui.factory);
    assert!(ship_trader::open(ui, ship_trader::ShipTraderInput::default()).is_none());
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

#[test]
fn the_window_equals_the_cpp_clients_ship_dealer_dump() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_BASE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_BASE_DIR is not set; nothing was compared");
        return;
    };
    let text = fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let dump = dump_labelled(&text, "ship-dealer").expect("a dump labelled ship-dealer");
    let iclient = fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let layout = fs::read_to_string(dir.join("layout.jsonl")).expect("layout.jsonl");
    let dump_frame = dump_frame(&text, dump);
    // The base: the run's start room message, the ship dealer room's base.
    let start = iclient
        .lines()
        .find(|l| l.contains("\"m\":\"SendServerSetStartRoom\""))
        .expect("the run's SendServerSetStartRoom");
    let base: u32 = field(start, "BaseId").parse().unwrap();
    let dealer_room = layout
        .lines()
        .find(|l| l.contains("\"rec\":\"room\"") && l.contains("\"nickname\":\"ShipDealer\""))
        .expect("the ship dealer room's record");
    assert_eq!(
        field(dealer_room, "base"),
        base.to_string(),
        "the dealer room's base"
    );
    let data = game_data();
    assert!(
        data.universe.bases.contains_key(&base),
        "base {base} in universe.ini"
    );
    assert!(
        !ship_trader::market_ship_rows(&data, &base_market(&data, base)).is_empty(),
        "base {base} has a ship market"
    );
    // No ship: the recorded IClient call that gives one is not made before
    // the dump (the character record's ship is not recorded: D1144).
    let ship_arch = iclient.lines().find(|l| {
        l.contains("\"m\":\"SendServerSetShipArch\"")
            && field(l, "frame").parse::<u32>().unwrap() <= dump_frame
    });
    assert!(
        ship_arch.is_none(),
        "the run gives the player a ship: {ship_arch:?}"
    );
    let Some((mut engine, _)) = dealer_window(input(&data, base), 2) else {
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
    let ours = subtree(&port, "NN_ShipTrader");
    let theirs = subtree(&cpp, "NN_ShipTrader");
    // The window and its 33 controls; a comparison of nothing fails.
    assert_eq!(theirs.len(), 34, "NN_ShipTrader in the C++ dump");
    for (a, b) in ours.iter().zip(&theirs) {
        assert_eq!(a, b);
    }
    assert_eq!(ours.len(), theirs.len(), "NN_ShipTrader's nodes");
    println!(
        "tree.jsonl dump {dump}: {} nodes of NN_ShipTrader are equal",
        ours.len()
    );
}

/// The client's input for the navigation bar's ship dealer tab
/// (`ClientRequest::OpenShipTrader`), from the inventory's input at a base
/// that sells ships with a player in one of its ships: the market's ship
/// rows, the money, rank and base name as given, the current ship's name,
/// class, icon, trade-in and info lines from its archetype, and the worth
/// the credits plus the trade-in (the list is empty); the window opens with
/// the current ship's controls. Out of a base: no rows and no window.
#[test]
fn the_clients_input_reads_the_inventorys() {
    use game_app::neuronet::inventory::InventoryInput;
    use game_app::neuronet::market::MarketView;
    if !data_dir().join("INTERFACE").is_dir() {
        return;
    }
    let data = game_data();
    let base = a_base_with_ships(&data);
    let market = base_market(&data, base);
    let rows = ship_trader::market_ship_rows(&data, &market);
    let hull = data
        .goods
        .find_by_id(data.goods.find_by_id(rows[0].good_id).unwrap().hull_good_id)
        .unwrap();
    let arch = hull.ship_arch_id;
    let ship = data.archetypes.ships.get(&arch).expect("the hull's ship");
    let (credits, rank_level) = new_player().expect("newplayer.fl's money");
    let inventory = InventoryInput {
        market: Some(Rc::new(MarketView::build(&data, market))),
        credits,
        ship_arch_id: arch,
        base_name_ids: 0x1234,
        base_feeling: 0.5,
        rank_level,
        single_player: true,
        ship_trade_in: 777,
        ..InventoryInput::default()
    };
    let input = ship_trader::ship_trader_input(&data, &inventory);
    assert_eq!(input.rows, rows);
    assert_eq!(input.credits, credits);
    assert_eq!(input.worth, credits + 777);
    assert!(input.has_ship_archetype);
    assert_eq!(
        (input.rank_level, input.base_feeling, input.base_name_ids),
        (rank_level, 0.5, 0x1234)
    );
    let current = input.current_ship.clone().expect("the current ship");
    assert_eq!(current.ids_name, ship.eq_obj.root.ids_name);
    assert_eq!(current.resale, 777);
    assert_eq!(
        current.info_ids,
        [ship.ids_info1, ship.ids_info2, ship.ids_info3]
    );
    assert!(current.icon.is_some(), "the ship good's icon");
    let Some((mut engine, id)) = dealer_window(input, 1) else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    assert!(
        ui.find_by_name(b"ShipTraderCurrentShipName").is_some(),
        "the current ship's controls"
    );
    assert!(ui.contains(id));

    let out = ship_trader::ship_trader_input(&data, &InventoryInput::default());
    assert!(out.rows.is_empty() && out.current_ship.is_none());
}
