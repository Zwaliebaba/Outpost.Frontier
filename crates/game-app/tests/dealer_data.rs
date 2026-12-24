//! The base's commodity trader and equipment dealer
//! (`game_app::neuronet::inventory`, P5.10) on the original data in
//! `outdir/`, and, with `OUTPOST_CLIENT_ORACLE_BASE_DIR` set to a C++
//! client-oracle run of `base_screens.txt` (run r1), against the two
//! windows each opens (`NN_Inventory` and `NN_Dealer`) in the run's tree
//! dumps labelled `commodity-trader` and `equipment-dealer`.
//!
//! The dealer character opens the windows under the NeuroNet bar's
//! inventory button (`open_dealer`, trade mode 1 or 3); the bar's open
//! animation then places the button at the panel's origin and shows the
//! inventory (`panel_opened`; the bar's update is D1135's). The input comes
//! from the game data and the run's own records: the base is the one the
//! run's `SendServerSetStartRoom` names (iclient.jsonl; the dealer rooms'
//! `room` records in layout.jsonl name the same base), its market filled as
//! the base loads (`base::market::fill`; the rand state is not the C++'s,
//! which no shipped base's variance reads) and viewed through
//! `MarketView::build`, its name from the universe, the money and rank from
//! `outdir/newplayer.fl`, the ammo cap from the game's constants. The player
//! has no ship archetype (the run makes no `SendServerSetShipArch` before
//! the dumps, which the test checks; the character record's is not recorded,
//! D1144), so the inventory lists nothing. The base's feeling is left at 1:
//! it only gates the equipment dealer's "can buy" order, which the missing
//! hardpoint already decides without a ship. The windows are built on the
//! engine's UI manager (the recording backend, the fake font backend). Each
//! window's subtree is compared with the dump's, the nodes' indices counted
//! from the window, leaving out `rtti` (decision O53 (4)) and the text
//! windows' heights, which only the Windows font backend gives.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::base::market::ClientMarket;
use game_app::neuronet::inventory::{self, InventoryInput};
use game_app::neuronet::market::{self, MarketView};
use game_app::neuronet::{self, main_button};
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
    // The single-player client's load, at the x87's 24 bits (D1150).
    data.x87_single_precision = true;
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

/// The two windows a dealer character of trade mode `trade` opens on the
/// engine's UI manager, after the bar's open and `frames` updates and
/// draws: the engine, the inventory and the dealer. `None` without the
/// data.
fn dealer_windows(
    input: &InventoryInput,
    trade: i32,
    frames: u32,
) -> Option<(Engine<RecordingBackend>, NodeId, NodeId)> {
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
    let mut bar = None;
    main_button::system_init(ui, &mut bar, true, true);
    // At the base, as the run's client: the cursor drawn and the player
    // docked, so the bar's draw keeps the open panel (its pick is not
    // blocked).
    ui.cursor_drawn = true;
    if let Some(b) = bar.and_then(|b| ui.widget_mut::<main_button::NnMainButton>(b)) {
        b.gates.docked = true;
    }
    let button = ui
        .find_by_name(b"NNInventoryButton")
        .expect("the bar's inventory button");
    let inventory = inventory::open_dealer(ui, button, trade, 0, input).expect("NN_Inventory");
    let dealer = ui.find_by_name(inventory::DEALER).expect("NN_Dealer");
    ui.update_all(1.0 / 30.0);
    ui.draw_all(&mut QuadHost::default());
    inventory::panel_opened(ui, button, inventory::DEALER_PANEL_ORIGIN, inventory);
    for _ in 0..frames {
        ui.update_all(1.0 / 30.0);
        ui.draw_all(&mut QuadHost::default());
    }
    Some((engine, inventory, dealer))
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

#[test]
fn the_base_markets_stock_their_dealers_goods() {
    let data = game_data();
    let mut commodities = 0;
    let mut equipment = 0;
    for &base in data.universe.bases.keys() {
        let market = MarketView::build(&data, base_market(&data, base));
        for good in market.collect_category(0) {
            assert!(good.arch_good.is_some(), "{good:#?}");
            commodities += 1;
        }
        for good in market.collect_category(1) {
            assert!(good.equipment.is_some(), "{good:#?}");
            equipment += 1;
        }
    }
    assert!(
        commodities > 0 && equipment > 0,
        "the markets stock nothing"
    );
}

/// A commodity dealer's selected row with a ship: the buy controls show
/// and the error line does not; without a ship the error line shows
/// (`GetMaxBuyCount`'s reason 3, ids 0x480) and the buy button hides.
#[test]
fn a_selected_commodity_shows_its_buy_limits() {
    use neuron_client::ui::tree::{Property, VISIBLE};
    let data = game_data();
    let base = data
        .universe
        .bases
        .keys()
        .copied()
        .find(|&b| {
            MarketView::build(&data, base_market(&data, b))
                .collect_category(0)
                .count()
                > 0
        })
        .expect("a base that sells commodities");
    let ship = data
        .archetypes
        .ships
        .iter()
        .find(|(_, s)| s.hold_size > 10.0)
        .map(|(&id, s)| (id, s.hold_size))
        .expect("a ship with a hold");
    for with_ship in [true, false] {
        let mut input = input(&data, base);
        if with_ship {
            input.ship_arch_id = ship.0;
            input.hold_size = ship.1;
        }
        let Some((mut engine, _, dealer)) = dealer_windows(&input, 1, 1) else {
            return;
        };
        let ui = engine.ui_mut().unwrap();
        let row = ui
            .widget::<inventory::NnInventory>(dealer)
            .and_then(|d| d.rows[0].button)
            .expect("the first row");
        ui.property(
            dealer,
            Property::FromChild {
                msg: 0x26,
                from: row,
                value: 0,
            },
        );
        ui.update_all(1.0 / 30.0);
        let d = ui.widget::<inventory::NnInventory>(dealer).unwrap();
        assert_eq!(d.selected_index, 0);
        let shown =
            |id: Option<NodeId>| ui.node(id.unwrap()).is_some_and(|n| n.flags & VISIBLE != 0);
        let c = d.dealer_controls;
        assert_eq!(shown(c.error_help), !with_ship, "the error line");
        assert_eq!(shown(c.buy_sell_trade_button), with_ship, "the buy button");
        if !with_ship {
            continue;
        }
        // The buy: a purchase of one of the selected good asked of the
        // client, the partner marked as having traded, the quantity at 1.
        let buy = c.buy_sell_trade_button.expect("the buy button");
        let answer = ui.property(
            dealer,
            Property::FromChild {
                msg: 0x26,
                from: buy,
                value: 0,
            },
        );
        assert_eq!(answer, 1);
        let mut asked = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<game_app::client::ClientRequest>()
                && let game_app::client::ClientRequest::DealerBuy(buy) = *r
            {
                asked.push(buy);
            }
        });
        let [bought] = &asked[..] else {
            panic!("one purchase: {asked:?}");
        };
        assert_eq!(bought.count, 1);
        assert!(bought.good_id != 0 && bought.arch_id != 0 && bought.package_price > 0);
        let partner = ui
            .widget::<inventory::NnInventory>(dealer)
            .and_then(|d| d.inventory)
            .expect("the partner");
        let p = ui.widget::<inventory::NnInventory>(partner).unwrap();
        assert!(p.field_3b8);
        // The commodity is the partner's pending good for the dealer's
        // update (`+0x3bc`, `+0x3c0`: not under the weapons or equipment
        // filter).
        assert_eq!(p.field_3bc, bought.good_id);
        assert!(p.field_3c0 && !p.field_3b9);
        // The player's list changes: the refresh hands it to the dealer
        // (`+0x3c1`) and drops the trade flag; the dealer's update takes it
        // and, the good still buyable, keeps the selection.
        let mut after = input.clone();
        after.loadout.push(inventory::LoadoutRow {
            id: 77,
            view: game_app::neuronet::market::StockedGood::default(),
            count: 1,
            health: 1.0,
            equipped: false,
            mission: false,
            has_launcher: false,
            ammo: None,
            hardpoint: None,
            owner: inventory::RowOwner::None,
        });
        inventory::refresh_input(ui, &after);
        let p = ui.widget::<inventory::NnInventory>(partner).unwrap();
        assert!(!p.field_3b8 && !p.field_3c0 && p.field_3c1);
        ui.update_all(1.0 / 30.0);
        let p = ui.widget::<inventory::NnInventory>(partner).unwrap();
        assert!(!p.field_3c1, "the dealer's update took the refit");
        assert_eq!(
            ui.widget::<inventory::NnInventory>(dealer)
                .unwrap()
                .selected_index,
            0,
            "still buyable: the selection stays"
        );
    }
}

/// The equipment dealer's first weapon on a ship whose model has all its
/// legal hardpoints: bought onto the free hardpoint the ship view finds
/// (the partner's hint), with the "mounted" voice. Without a hardpoint for
/// it the error line is reason 7's; with every hardpoint holding an item,
/// reason 8's.
#[test]
fn the_equipment_dealer_tests_the_ship_views_hardpoints() {
    use game_app::neuronet::inventory::{BuyPlacement, LoadoutRow};
    use game_app::neuronet::market::{ArchGoodView, StockedGood};
    use game_app::neuronet::ship_hardpoints::{ShipModel, legal_hardpoints};
    use neuron_client::ui::tree::{Property, VISIBLE};
    let data = game_data();
    let base = data
        .universe
        .bases
        .keys()
        .copied()
        .find(|&b| {
            MarketView::build(&data, base_market(&data, b))
                .collect_category(1)
                .any(|g| g.filter_mode == 0)
        })
        .expect("a base that sells weapons");
    // The ship with the most legal hardpoints.
    let (&ship_id, ship) = data
        .archetypes
        .ships
        .iter()
        .max_by_key(|(_, s)| {
            s.legal_hps
                .iter()
                .map(|l| l.hardpoints.len())
                .sum::<usize>()
        })
        .expect("a ship");
    let legal = legal_hardpoints(ship, &data.strings);
    let mut names: Vec<Vec<u8>> = Vec::new();
    for (_, hardpoints) in &legal {
        for name in hardpoints {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                names.push(name.clone());
            }
        }
    }
    let ready = |model_names: Vec<Vec<u8>>, loadout: Vec<LoadoutRow>| {
        let mut input = input(&data, base);
        input.ship_arch_id = ship_id;
        input.hold_size = ship.hold_size;
        input.credits = 10_000_000;
        input.rank_level = 100;
        input.loadout = loadout;
        input.ship_model = Rc::new(ShipModel {
            ship_arch_id: ship_id,
            legal: legal.clone(),
            names: model_names,
            ..ShipModel::default()
        });
        input
    };
    let select = |input: &InventoryInput| {
        let (mut engine, _, dealer) = dealer_windows(input, 3, 1)?;
        let ui = engine.ui_mut().unwrap();
        let row = ui
            .widget::<inventory::NnInventory>(dealer)
            .and_then(|d| d.rows[0].button)
            .expect("the first row");
        ui.property(
            dealer,
            Property::FromChild {
                msg: 0x26,
                from: row,
                value: 0,
            },
        );
        ui.update_all(1.0 / 30.0);
        Some((engine, dealer))
    };
    fn state(ui: &neuron_client::ui::tree::Ui, dealer: NodeId) -> (bool, bool, Option<Vec<u8>>) {
        let d = ui.widget::<inventory::NnInventory>(dealer).unwrap();
        let shown =
            |id: Option<NodeId>| ui.node(id.unwrap()).is_some_and(|n| n.flags & VISIBLE != 0);
        let c = d.dealer_controls;
        let hint = d
            .inventory
            .and_then(|p| ui.widget::<inventory::NnInventory>(p))
            .and_then(|p| p.hint_hardpoint.clone());
        (shown(c.error_help), shown(c.buy_sell_trade_button), hint)
    }

    // Every hardpoint free: the hint names one and the buy mounts it.
    let Some((mut engine, dealer)) = select(&ready(names.clone(), Vec::new())) else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    let (error, buy_shown, hint) = state(ui, dealer);
    let hint = hint.expect("a free hardpoint for the first weapon");
    assert!(!error && buy_shown, "buyable");
    let buy = ui
        .widget::<inventory::NnInventory>(dealer)
        .and_then(|d| d.dealer_controls.buy_sell_trade_button)
        .unwrap();
    ui.property(
        dealer,
        Property::FromChild {
            msg: 0x26,
            from: buy,
            value: 0,
        },
    );
    let mut asked = Vec::new();
    ui.drain_requests(&mut |_, r| {
        if let Ok(r) = r.downcast::<game_app::client::ClientRequest>()
            && let game_app::client::ClientRequest::DealerBuy(buy) = *r
        {
            asked.push(buy);
        }
    });
    let [bought] = &asked[..] else {
        panic!("one purchase: {asked:?}");
    };
    assert_eq!(bought.placement, BuyPlacement::Hardpoint(hint.clone()));
    assert_eq!(bought.voice, Some(neuron_core::id::create_id(b"mounted")));
    assert_eq!(state(ui, dealer).2, None, "the hint cleared by the buy");
    let weapon = bought.arch_id;
    // Under the weapons filter the weapon is the pending good whose
    // hardpoint the next refresh checks (`+0x3b9`).
    let partner = ui
        .widget::<inventory::NnInventory>(dealer)
        .and_then(|d| d.inventory)
        .expect("the partner");
    let p = ui.widget::<inventory::NnInventory>(partner).unwrap();
    assert_eq!(p.field_3bc, bought.good_id);
    assert!(p.field_3b9 && !p.field_3c0);
    // The new list fills every hardpoint: the ship view finds none for the
    // good, so the dealer's selection drops.
    let full = ready(
        names.clone(),
        names
            .iter()
            .enumerate()
            .map(|(i, name)| LoadoutRow {
                id: u16::try_from(i + 1).unwrap(),
                view: StockedGood {
                    arch_id: weapon,
                    arch_good: Some(ArchGoodView {
                        visual_attachment: true,
                        ..ArchGoodView::default()
                    }),
                    ..StockedGood::default()
                },
                count: 1,
                health: 1.0,
                equipped: true,
                mission: false,
                has_launcher: false,
                ammo: None,
                hardpoint: Some(name.clone()),
                owner: inventory::RowOwner::None,
            })
            .collect(),
    );
    inventory::refresh_input(ui, &full);
    let p = ui.widget::<inventory::NnInventory>(partner).unwrap();
    assert!(!p.field_3b9);
    assert_eq!(
        ui.widget::<inventory::NnInventory>(dealer)
            .unwrap()
            .selected_index,
        -1,
        "no hardpoint left for the pending good: the selection drops"
    );

    // No hardpoint of the model fits: reason 7.
    let Some((engine, dealer)) = select(&ready(Vec::new(), Vec::new())) else {
        return;
    };
    let (error, buy_shown, hint) = state(engine.ui().unwrap(), dealer);
    assert!(error && !buy_shown && hint.is_none(), "reason 7");

    // Every hardpoint holds an item: reason 8.
    let occupied = names
        .iter()
        .enumerate()
        .map(|(i, name)| LoadoutRow {
            id: u16::try_from(i + 1).unwrap(),
            view: StockedGood {
                arch_id: weapon,
                arch_good: Some(ArchGoodView {
                    visual_attachment: true,
                    ..ArchGoodView::default()
                }),
                ..StockedGood::default()
            },
            count: 1,
            health: 1.0,
            equipped: true,
            mission: false,
            has_launcher: false,
            ammo: None,
            hardpoint: Some(name.clone()),
            owner: inventory::RowOwner::None,
        })
        .collect();
    let Some((engine, dealer)) = select(&ready(names.clone(), occupied)) else {
        return;
    };
    let (error, buy_shown, hint) = state(engine.ui().unwrap(), dealer);
    assert!(error && !buy_shown && hint.is_none(), "reason 8");
}

#[test]
fn a_commodity_trader_lists_the_bases_commodities() {
    if !data_dir().join("INTERFACE").is_dir() {
        return;
    }
    let data = game_data();
    let base = data
        .universe
        .bases
        .keys()
        .copied()
        .find(|&b| {
            MarketView::build(&data, base_market(&data, b))
                .collect_category(0)
                .count()
                > 0
        })
        .expect("a base that sells commodities");
    let input = input(&data, base);
    let stocked = input.market.as_ref().unwrap().collect_category(0).count();
    let Some((mut engine, inventory, dealer)) = dealer_windows(&input, 1, 1) else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    let window = ui.widget::<inventory::NnInventory>(dealer).unwrap();
    assert_eq!(window.row_count, i32::try_from(stocked).unwrap());
    assert_eq!(window.inventory, Some(inventory));
    // The dealer: the title, seven controls a row, four info panes, the
    // scroll bar, the close button and 26 others.
    assert_eq!(ui.children(dealer).len(), 1 + 7 * 5 + 4 + 2 + 26);
    // The inventory: the title, the credits, ten controls a row, the
    // scroll bar and the ship view.
    assert_eq!(ui.children(inventory).len(), 2 + 10 * 5 + 2);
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

/// Compares the two windows of trade mode `trade` with the C++ run's dump
/// labelled `label`, asserting each window's node count there.
fn compare(dir: &Path, label: &str, trade: i32, counts: (usize, usize)) {
    let text = fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let dump = dump_labelled(&text, label).unwrap_or_else(|| panic!("a dump labelled {label}"));
    let frame = dump_frame(&text, dump);
    let iclient = fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let ship_arch = iclient.lines().find(|l| {
        l.contains("\"m\":\"SendServerSetShipArch\"")
            && field(l, "frame").parse::<u32>().unwrap() <= frame
    });
    assert!(
        ship_arch.is_none(),
        "the run gives the player a ship: {ship_arch:?}"
    );
    let base = run_base(dir);
    let data = game_data();
    assert!(
        data.universe.bases.contains_key(&base),
        "base {base} in universe.ini"
    );
    let Some((mut engine, _, _)) = dealer_windows(&input(&data, base), trade, 2) else {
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
    for (name, count) in [("NN_Inventory", counts.0), ("NN_Dealer", counts.1)] {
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
}

#[test]
fn the_windows_equal_the_cpp_clients_dealer_dumps() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_BASE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_BASE_DIR is not set; nothing was compared");
        return;
    };
    compare(&dir, "commodity-trader", 1, (55, 69));
    compare(&dir, "equipment-dealer", 3, (54, 64));
}
