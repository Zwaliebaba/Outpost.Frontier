//! The base's repair window (`game_app::neuronet::repair`, P5.10) on the
//! original data in `outdir/`, and, with `OUTPOST_CLIENT_ORACLE_BASE_DIR`
//! set to a C++ client-oracle run of `base_screens.txt` (run r1), against
//! the same window in the run's tree dump labelled `repair`.
//!
//! The navigation bar's repair tab makes the window with no parent and
//! places it at (0, 0, -1.1) (`open`); the player is the new game's at the
//! first base, as the run's save is: `outdir/newplayer.fl`'s money and an
//! undamaged ship, so the list is empty. The test runs the window's update
//! and draw, which set the rows, the credits and the layers, then compares
//! its subtree with the dump's, the nodes' indices counted from the window
//! (the dump's other roots are not all ported). The window is built on the
//! engine's UI manager (the recording backend, the fake font backend), whose
//! mesh loader gives `Create` its background mesh's box. Left out: `rtti`
//! (decision O53 (4)) and the text windows' heights, which only the Windows
//! font backend gives.
//!
//! `a_cancel_closes_the_window_as_the_cpp_client_does`: with the client's
//! HUD command registry installed, `Create` pushes the window on the cancel
//! stack and a mode-1 `USER_CANCEL` deletes it, as the run's dump labelled
//! `repair-closed` has no repair window.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::hud_events::{EVENT_CANCEL, EventServices, HudEvents, dispatch};
use game_app::neuronet::{self, repair};
use game_app::oracle::tree::dump_nodes;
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

/// The client docked at a base, for the window's draws.
struct InBase;

impl UiServices for InBase {
    fn docked(&mut self) -> bool {
        true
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

/// `newplayer.fl`'s `[Player] money`.
fn new_player_money() -> Option<i32> {
    let text = fs::read(exe_dir().join("newplayer.fl")).ok()?;
    let mut reader = IniReader::new();
    if !reader.open_memory(&text) {
        return None;
    }
    while reader.read_header() {
        if !reader.is_header(b"Player") {
            continue;
        }
        while reader.read_value() {
            if reader.is_value(b"money") {
                return Some(reader.value_int(0));
            }
        }
    }
    None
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

/// The repair window as the repair tab opens it on the engine's UI manager,
/// after `frames` updates and draws; `None` without the data.
fn repair_window(frames: u32) -> Option<(Engine<RecordingBackend>, NodeId)> {
    repair_window_with(frames, None)
}

/// [`repair_window`], with the client's HUD command registry installed
/// over the engine's services first when `events` is given.
fn repair_window_with(
    frames: u32,
    events: Option<&Rc<RefCell<HudEvents>>>,
) -> Option<(Engine<RecordingBackend>, NodeId)> {
    let mut engine = engine()?;
    let ui = engine.ui_mut().expect("the UI manager");
    if let Some(events) = events {
        let inner = std::mem::replace(
            &mut ui.services,
            Box::new(neuron_client::ui::services::NoServices),
        );
        ui.services = Box::new(EventServices {
            inner,
            events: Rc::clone(events),
        });
    }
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
    let id = repair::open(ui).expect("NN_Repair");
    let input = repair::RepairInput {
        credits: new_player_money().expect("newplayer.fl's money"),
        ..repair::RepairInput::default()
    };
    repair::set_input(ui, id, input);
    // The window draws while the HUD doesn't block the mouse (PT199).
    let cursor_drawn = ui.cursor_drawn;
    for _ in 0..frames {
        ui.update_all(1.0 / 30.0);
        let services = std::mem::replace(&mut ui.services, Box::new(InBase));
        ui.cursor_drawn = true;
        ui.draw_all(&mut QuadHost::default());
        ui.cursor_drawn = cursor_drawn;
        ui.services = services;
    }
    Some((engine, id))
}

#[test]
fn the_window_lists_nothing_for_an_undamaged_ship() {
    let Some((mut engine, id)) = repair_window(1) else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    assert_eq!(ui.node(id).unwrap().name(), repair::CLASS);
    let window = ui.widget::<repair::NnRepair>(id).unwrap();
    assert!(window.items.is_empty());
    assert_eq!(window.input.credits, 500);
    assert_eq!(ui.children(id).len(), 82);
    // Its draw ran: every child is on its layer, the hovered row's above.
    for child in ui.children(id) {
        let layer = ui.node(child).expect("a child").draw_layer;
        assert!(matches!(layer, 0x64 | 0x65), "{layer}");
    }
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
fn the_window_equals_the_cpp_clients_repair_dump() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_BASE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_BASE_DIR is not set; nothing was compared");
        return;
    };
    let Some((mut engine, _)) = repair_window(2) else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    let text = fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let dump = dump_labelled(&text, "repair").expect("a dump labelled repair");
    let prefix = format!("{{\"dump\":{dump},\"i\":");
    let cpp: Vec<String> = text
        .lines()
        .filter(|l| l.starts_with(&prefix))
        .map(String::from)
        .collect();
    let port = dump_nodes(ui, dump).nodes;
    let ours = subtree(&port, "NN_Repair");
    let theirs = subtree(&cpp, "NN_Repair");
    // The window and its 82 controls; a comparison of nothing fails.
    assert_eq!(theirs.len(), 83, "NN_Repair in the C++ dump");
    for (a, b) in ours.iter().zip(&theirs) {
        assert_eq!(a, b);
    }
    assert_eq!(ours.len(), theirs.len(), "NN_Repair's nodes");
    println!(
        "tree.jsonl dump {dump}: {} nodes of NN_Repair are equal",
        ours.len()
    );
}

#[test]
fn a_cancel_closes_the_window_as_the_cpp_client_does() {
    let events = Rc::new(RefCell::new(HudEvents::default()));
    let Some((mut engine, id)) = repair_window_with(2, Some(&events)) else {
        return;
    };
    let ui = engine.ui_mut().unwrap();
    // `NN_Repair::Create` pushed the window; a mode-1 USER_CANCEL key down
    // that no handler takes pops it and sends it 0x10. A handler of the
    // event keeps the registry from being empty, as the base's screens do.
    assert_eq!(events.borrow().cancel_stack(), [id]);
    let other = ui.alloc(None);
    events.borrow_mut().register(other, EVENT_CANCEL);
    events.borrow_mut().record.down = true;
    assert!(dispatch(ui, &events, EVENT_CANCEL, 1));
    assert!(!ui.contains(id), "the window is deleted");
    assert!(ui.find_by_name(repair::CLASS).is_none());
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_BASE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_BASE_DIR is not set; nothing was compared");
        return;
    };
    // The C++ client's dump after `command USER_CANCEL` has no repair
    // window either, and is not empty.
    let text = fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let dump = dump_labelled(&text, "repair-closed").expect("a dump labelled repair-closed");
    let prefix = format!("{{\"dump\":{dump},\"i\":");
    let cpp: Vec<&str> = text.lines().filter(|l| l.starts_with(&prefix)).collect();
    assert!(!cpp.is_empty(), "the C++ dump {dump} has nodes");
    assert!(
        !cpp.iter().any(|l| l.contains("\"name\":\"NN_Repair\"")),
        "the C++ dump {dump} has no repair window"
    );
    println!("tree.jsonl dump {dump}: the repair window is closed in both clients");
}

/// The client's input for the window over the shipped game data: a
/// damaged gun of the goods list gets its archetype's name, a hp class
/// other than 1 and its good's icon; a group of the player's ship gets its
/// type's name and hit points; the ship's hit points and the base's repair
/// scale come from the archetype and the base.
#[test]
fn the_client_input_reads_the_game_data() {
    use game_sim::data::config::{DataConfig, GameData};
    use game_sim::protocol::records::{CollisionGroup, EquipRecord};
    let Some(config) = DataConfig::read(&Host::new(exe_dir()), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was checked");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(data_dir()), &config, None);
    let gun = data
        .goods
        .goods()
        .iter()
        .find(|g| {
            data.archetypes.equipment.get(&g.arch_id).is_some_and(|e| {
                matches!(
                    e.kind,
                    game_sim::data::archetype::equipment::EquipmentKind::Gun(_)
                )
            }) && !data.strings.get(g.item_icon).is_empty()
        })
        .expect("a gun good with an icon");
    let (&ship_arch, ship) = data
        .archetypes
        .ships
        .iter()
        .find(|(_, s)| !s.eq_obj.collision_groups.is_empty())
        .expect("a ship with collision groups");
    let group = &ship.eq_obj.collision_groups[0];
    let base = data.bases.bases.first().expect("a base");
    let records = vec![EquipRecord {
        id: 5,
        health: 0.5,
        arch_id: gun.arch_id,
        count: 1,
        ..EquipRecord::default()
    }];
    let input = repair::repair_input(
        &data,
        None,
        base.base_id,
        ship_arch,
        900,
        0.75,
        &[CollisionGroup {
            id: group.id,
            health: 0.5,
        }],
        &records,
        (3, 4),
    );
    assert_eq!(input.credits, 900);
    assert_eq!(input.ship_hit_points, Some(ship.eq_obj.root.hit_pts));
    assert_eq!(input.repair_scale, base.ship_repair_cost);
    assert!(input.docked);
    assert_eq!((input.equip_revision, input.collision_revision), (3, 4));
    let item = &input.equipment[0];
    let arch = &data.archetypes.equipment[&gun.arch_id];
    assert_eq!(item.ids_name, Some(arch.root.ids_name));
    assert_ne!(item.hp_class, 1);
    assert_eq!(
        item.icon_mesh.as_deref(),
        Some(data.strings.get(gun.item_icon))
    );
    assert_eq!(item.price, 0, "no market");
    let g = &input.collision_groups[0];
    #[allow(clippy::cast_precision_loss)]
    let hit_points = group.hit_pts as f32;
    assert_eq!(g.hit_points, hit_points);
    assert_eq!(
        g.name_ids,
        game_app::hud::target_view::collision_group_type_ids(group.group_type).cast_signed()
    );
}
