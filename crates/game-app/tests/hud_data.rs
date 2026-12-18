//! The HUD's elements (`game_app::hud`) on the original data in `outdir/`:
//! `hud.ini` through the factories, and, with `OUTPOST_CLIENT_ORACLE_SP_DIR`
//! set to a C++ client-oracle run of `single_player.txt`, each element's
//! window against the same window in the run's tree dump 3 (the first in
//! space), and the `hud` and `huditem` records against its `layout.jsonl`.
//!
//! The windows are compared each on its own, with their nodes' indices
//! counted from the window (the dump's other roots are not all ported);
//! `rtti` is left out (decision O53 (4)), and the text windows' heights,
//! which only the Windows font backend gives. The interface first runs the
//! oracle's fixed frames from the `hud` record's frame to the dump's, as
//! the C++ client's updates did.
//!
//! With `OUTPOST_CLIENT_ORACLE_SPACE_DIR` set to a run of
//! `environment_visit.txt` (a save in he01 with the new player's ship), the
//! same windows against each of the run's tree dumps after the HUD's load,
//! the client in flight: each frame the elements read the player ship of a
//! world with that ship and the client's objects of he01
//! (`hud::update_flight`), the interface updates, the HUD camera's draw
//! runs the elements' render (`hud::render`) and the interface draws (the
//! contact list lays its rows out there).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use game_app::client_services::{ClientServiceState, ClientServices};
use game_app::hud::status::{
    self, NANOBOT_ARCH, SHIELD_BATTERY_ARCH, StatusInput, StatusLauncher, StatusLegalHps,
    StatusShip,
};
use game_app::hud::{self, FACTORIES};
use game_app::hud_events::{self, EventServices, HudEvents};
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::oracle::tree::dump_nodes;
use game_sim::data::archetype::equipment::EquipmentKind;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::data::equip_desc::EquipDesc;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::records::EquipRecord;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::montage;
use neuron_client::ui::services::{HudRecord, UiServices};
use neuron_client::ui::shape::FixedTextures;
use neuron_client::ui::tree::{Property, QuadHost, Ui};
use neuron_client::ui::widescreen::Surface;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

/// The HUD's file as the port resolves it (decision O59 (3)): the shipped
/// INI's `[Data] HUD` under its data path, as `SetHudIniPath` stores it
/// (`hud::hud_ini`, `GetFileSysPath`).
fn shipped_hud_ini() -> hud::HudIni {
    let ini = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/OutpostFrontier.ini"),
    )
    .expect("the shipped INI");
    let config = game_app::startup_config::StartupConfig::load(Some(ini.clone()), &[]);
    hud::hud_ini(&ini, &config.data_path).expect("a [Data] HUD key")
}

fn data_dir() -> PathBuf {
    std::env::var_os("OUTPOST_DATA_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data"),
        PathBuf::from,
    )
}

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
    let dir = data_dir().join("text");
    let mut catalogs = TextCatalogs::new();
    for module in CLIENT_MODULES {
        let text = std::fs::read_to_string(dir.join(format!("{module}.toml"))).ok();
        catalogs.register(text.as_deref().map(catalog));
    }
    catalogs
}

/// The interface and the HUD's elements, `None` without the data.
fn hud() -> Option<(Ui, hud::HudElements, Vec<String>)> {
    hud_with(Box::new(DataFiles(data_dir())))
}

/// The same with `services` installed before the load.
fn hud_with(services: Box<dyn UiServices>) -> Option<(Ui, hud::HudElements, Vec<String>)> {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return None;
    }
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.catalogs = Some(Rc::new(catalogs()));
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
    let hud_ini = shipped_hud_ini();
    let ini = files.data_file(&hud_ini.file);
    ui.services = services;
    let mut warnings = Vec::new();
    let elements = hud::load_hud_elements(&mut ui, &hud_ini.path, ini, FACTORIES, &mut |w| {
        warnings.push(w);
    });
    Some((ui, elements, warnings))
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

/// The new game's player in `newplayer.fl` (its `[Player]` section): the
/// launchers of its `equip` lines with their hardpoints and ammo (the
/// `cargo` line of their projectile), the ship archetype's `hp_type` lines
/// and the nanobot and battery counts, as `HUD_Status` reads them.
fn new_player_status() -> StatusInput {
    let root = data_dir().join("..");
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini").expect("the ini");
    let mut data = GameData::new();
    data.load(&Host::new(data_dir()), &config, None);
    let mut reader = IniReader::new();
    let text = std::fs::read(root.join("newplayer.fl")).expect("newplayer.fl");
    assert!(reader.open(b"newplayer.fl", text));
    let (mut ship, mut equip, mut cargo) = (None, Vec::new(), Vec::new());
    while reader.read_header() {
        if !reader.is_header(b"Player") {
            continue;
        }
        while reader.read_value() {
            if reader.is_value(b"ship_archetype") {
                ship = Some(create_id(&reader.value_string_at(0)));
            } else if reader.is_value(b"equip") {
                equip.push((reader.value_string_at(0), reader.value_string_at(1)));
            } else if reader.is_value(b"cargo") {
                cargo.push((create_id(&reader.value_string_at(0)), reader.value_int(1)));
            }
        }
    }
    let count = |id: u32| cargo.iter().find(|&&(c, _)| c == id).map(|&(_, n)| n);
    let archetypes = &data.archetypes;
    let mut launchers = Vec::new();
    for (sub_id, (nickname, hardpoint)) in (1u16..).zip(&equip) {
        let Some(e) = archetypes.equipment.get(&create_id(nickname)) else {
            continue;
        };
        let launcher = match &e.kind {
            EquipmentKind::Gun(g) => &g.launcher,
            EquipmentKind::MineDropper(l) => l,
            EquipmentKind::CounterMeasureDropper { launcher, .. } => launcher,
            _ => continue,
        };
        let projectile = launcher.projectile_archetype;
        let requires_ammo = archetypes
            .equipment
            .get(&projectile)
            .and_then(|p| p.projectile())
            .is_some_and(|p| p.requires_ammo);
        launchers.push(StatusLauncher {
            sub_id,
            hardpoint: hardpoint.clone(),
            ids_name: e.root.ids_name,
            ammo_count: if requires_ammo {
                count(projectile).unwrap_or(0)
            } else {
                -1
            },
            active: true,
        });
    }
    let legal_hps = ship.and_then(|id| archetypes.ships.get(&id)).map(|s| {
        s.legal_hps
            .iter()
            .map(|l| StatusLegalHps {
                hp_type: l.hp_type.cast_signed(),
                hardpoints: l
                    .hardpoints
                    .iter()
                    .map(|&h| data.strings.get(h).to_vec())
                    .collect(),
            })
            .collect()
    });
    StatusInput {
        ship: Some(StatusShip {
            launchers,
            legal_hps,
            ..StatusShip::default()
        }),
        view_object: true,
        target: true,
        repair_count: count(create_id(NANOBOT_ARCH)),
        battery_count: count(create_id(SHIELD_BATTERY_ARCH)),
        ..StatusInput::default()
    }
}

/// The text of `"key":"..."` in the first line of `text` holding `marker`.
fn quoted<'a>(text: &'a str, marker: &str, key: &str) -> &'a str {
    let line = text.lines().find(|l| l.contains(marker)).expect(marker);
    let pattern = format!("\"{key}\":\"");
    let at = line.find(&pattern).expect(key) + pattern.len();
    &line[at..at + line[at..].find('"').unwrap()]
}

/// The run's fixed step and the frame of the HUD's load (`layout.jsonl`'s
/// `hud` record).
fn step_and_hud_frame(dir: &Path) -> (f64, u32) {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).expect(name);
    let (session, layout) = (read("session.jsonl"), read("layout.jsonl"));
    let step = quoted(&session, "\"rec\":\"start\"", "frame_seconds");
    let step = f64::from_bits(u64::from_str_radix(step, 16).unwrap());
    let line = layout
        .lines()
        .find(|l| l.contains("\"rec\":\"hud\""))
        .expect("a hud record");
    (step, field(line, "frame").parse().unwrap())
}

/// The tree dumps of the run at or after `from` (`session.jsonl`):
/// `(dump, frame)`.
fn dumps_from(dir: &Path, from: u32) -> Vec<(u32, u32)> {
    let session = std::fs::read_to_string(dir.join("session.jsonl")).expect("session.jsonl");
    session
        .lines()
        .filter(|l| l.contains("\"rec\":\"dump\"") && l.contains("\"tree\":true"))
        .map(|l| {
            (
                field(l, "dump").parse().unwrap(),
                field(l, "frame").parse().unwrap(),
            )
        })
        .filter(|&(_, frame)| frame >= from)
        .collect()
}

/// The session flags the server sent (`SendCommonSetInterfaceState`,
/// `iclient.jsonl`).
fn session_flags(dir: &Path) -> u32 {
    let iclient = std::fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let data = quoted(&iclient, "SendCommonSetInterfaceState", "Data");
    u32::from_str_radix(data, 16).unwrap().swap_bytes()
}

/// The status panel's input: the new player's status and the session
/// flags.
fn set_status_input(ui: &mut Ui, elements: &hud::HudElements, dir: &Path) {
    let flags = session_flags(dir);
    let window = elements
        .items
        .iter()
        .find(|i| i.name() == status::ITEM_NAME)
        .and_then(|i| i.window())
        .expect("HUD_Status");
    status::set_input(
        ui,
        window,
        StatusInput {
            session_flags: flags,
            ..new_player_status()
        },
    );
}

/// The HUD's frames from its load (`layout.jsonl`'s `hud` record) to tree
/// dump 3 (`session.jsonl`), at the run's fixed step, with the new
/// player's status.
fn run_to_dump_3(ui: &mut Ui, elements: &hud::HudElements, dir: &Path) {
    let (step, hud_frame) = step_and_hud_frame(dir);
    ui.frame_time = step;
    let (_, dump_frame) = dumps_from(dir, 0)
        .into_iter()
        .find(|&(dump, _)| dump == 3)
        .expect("dump 3");
    set_status_input(ui, elements, dir);
    // The frames from the HUD's load to the dump: `Win3DUpdateAll` over
    // every window.
    for _ in hud_frame..dump_frame {
        ui.update_all(step);
    }
}

/// Each HUD window's subtree in the port's interface against the same
/// window in the C++ dump `dump` of `text` (`tree.jsonl`); the count of
/// nodes compared.
fn compare_windows(ui: &Ui, elements: &hud::HudElements, text: &str, dump: u32) -> usize {
    compare_windows_masked(ui, elements, text, dump, &[]).0
}

/// The same with the windows named in `masked` left out (each mask names
/// its temporary divergence row at the caller, decision O53 (4)); the
/// nodes compared and the nodes masked.
fn compare_windows_masked(
    ui: &Ui,
    elements: &hud::HudElements,
    text: &str,
    dump: u32,
    masked: &[&str],
) -> (usize, usize) {
    compare_windows_masking(ui, elements, text, dump, masked, &[])
}

/// The same, also masking `fields`: `(node name, key)` pairs whose value
/// is left out of both sides (each counted as masked).
fn compare_windows_masking(
    ui: &Ui,
    elements: &hud::HudElements,
    text: &str,
    dump: u32,
    masked: &[&str],
    fields: &[(&str, &str)],
) -> (usize, usize) {
    let prefix = format!("{{\"dump\":{dump},\"i\":");
    let cpp: Vec<String> = text
        .lines()
        .filter(|l| l.starts_with(&prefix))
        .map(String::from)
        .collect();
    let port = dump_nodes(ui, dump).nodes;
    let mut compared = 0;
    let mut hidden = 0;
    let mut windows = 0;
    for item in &elements.items {
        let Some(window) = item.window() else {
            continue;
        };
        windows += 1;
        let name = String::from_utf8_lossy(ui.node(window).unwrap().name()).into_owned();
        let ours = subtree(&port, &name);
        let theirs = subtree(&cpp, &name);
        if masked.contains(&name.as_str()) {
            assert!(!theirs.is_empty(), "{name} is in the C++ dump {dump}");
            hidden += theirs.len();
            continue;
        }
        assert!(!theirs.is_empty(), "{name} is in the C++ dump {dump}");
        for (a, b) in ours.iter().zip(&theirs) {
            let (mut a, mut b) = (a.clone(), b.clone());
            for &(node, key) in fields {
                if field(&b, "name") == format!("\"{node}\"") {
                    a = mask_from(&a, 0, key);
                    b = mask_from(&b, 0, key);
                    hidden += 1;
                }
            }
            assert_eq!(a, b, "{name}, dump {dump}");
        }
        assert_eq!(ours.len(), theirs.len(), "{name}'s nodes, dump {dump}");
        compared += ours.len();
    }
    // A comparison that judges nothing fails (the conductor's rule): the
    // ten elements with a window (all but `HUD_Steer`) are compared.
    assert_eq!(windows, 10, "the HUD's windows compared in dump {dump}");
    (compared, hidden)
}

/// The client in flight: the data files, and the player's ship there
/// (`GetPlayerObjRW`), as the client's services answer once the space
/// state has the ship (`EventServices`).
struct InFlight(DataFiles);

impl UiServices for InFlight {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        self.0.data_file(path)
    }
    fn player_ship(&mut self) -> bool {
        true
    }
}

/// `newplayer.fl`'s `[Player]` lines the save keeps: the ship archetype,
/// the `equip` lines (nickname, hardpoint) and the `cargo` lines
/// (nickname, count).
struct NewPlayer {
    ship: u32,
    equip: Vec<(Vec<u8>, Vec<u8>)>,
    cargo: Vec<(Vec<u8>, i32)>,
}

fn new_player() -> NewPlayer {
    let root = data_dir().join("..");
    let mut reader = IniReader::new();
    let text = std::fs::read(root.join("newplayer.fl")).expect("newplayer.fl");
    assert!(reader.open(b"newplayer.fl", text));
    let mut out = NewPlayer {
        ship: 0,
        equip: Vec::new(),
        cargo: Vec::new(),
    };
    while reader.read_header() {
        if !reader.is_header(b"Player") {
            continue;
        }
        while reader.read_value() {
            if reader.is_value(b"ship_archetype") {
                out.ship = create_id(&reader.value_string_at(0));
            } else if reader.is_value(b"equip") {
                out.equip
                    .push((reader.value_string_at(0), reader.value_string_at(1)));
            } else if reader.is_value(b"cargo") {
                out.cargo
                    .push((reader.value_string_at(0), reader.value_int(1)));
            }
        }
    }
    out
}

/// A world over `outdir/` with the save's system (he01) loaded and the
/// new player's ship in it, a player's, with `newplayer.fl`'s equipment
/// and cargo, which the client-oracle job's save keeps (the ids counted
/// from 1 in the file's order); and the player's equipment list as the
/// server sends it (`SendServerSetEquipment`). The ship's position does
/// not reach the HUD's windows without a target or contacts.
fn he01_world() -> (World, ObjHandle, Vec<EquipRecord>) {
    he01_world_at(Vector::new(0.0, 0.0, 0.0))
}

/// The running typewriters of the HUD's labels finished, the count: the
/// typewriter off and the whole text shown, as `TextControl::Update` ends
/// it. Without the Windows font backend a label has no glyph slots, so its
/// typewriter never advances past the first character; the reference's
/// finishes within the 40 frames each dump of the runs waits.
fn whole_typewriter_text(ui: &mut Ui, elements: &hud::HudElements) -> usize {
    let mut stack: Vec<_> = elements.items.iter().filter_map(|i| i.window()).collect();
    let mut count = 0;
    while let Some(id) = stack.pop() {
        stack.extend(ui.children(id));
        let whole = ui
            .widget_mut::<TextControlWidget>(id)
            .filter(|t| t.text.typewriter && !t.text.pending.is_empty())
            .map(|t| {
                t.text.typewriter = false;
                t.text.pending.clone()
            });
        if let Some(whole) = whole {
            ui.property(id, Property::SetText(Some(&whole)));
            count += 1;
        }
    }
    count
}

/// What the single-player server gives the shared world when the system
/// loads (`SystemLoaded`, content's `FSystemInfo::LoadSolarNpcs`): each
/// named `[Object]` with a known `reputation` group makes its solar vibe
/// take that faction (`FSolarNpcReputation`, `SetAffiliation`). The test's
/// world has no server, and the HUD's captions read the faction.
fn solar_factions(world: &mut World, system: u32) {
    let objects = {
        let data = world.data();
        let Some((source, sys)) = world.data_source().zip(data.universe.systems.get(&system))
        else {
            return;
        };
        let mut reports = game_sim::data::Reports(Vec::new());
        data.universe
            .system_objects(source, sys, world.strings(), &mut reports)
    };
    for o in objects {
        let id = create_id(&o.nickname);
        let group = world.reputation().get_id(&o.reputation);
        if o.nickname.is_empty()
            || id & 0x3fff_ffff == 0
            || group == game_sim::data::reputation::MISSING_GROUP
        {
            continue;
        }
        let (vibes, reputation) = world.vibes();
        let _ = vibes.set_affiliation(id.cast_signed(), group, false, reputation);
    }
}

/// The same with the ship at `position`.
fn he01_world_at(position: Vector) -> (World, ObjHandle, Vec<EquipRecord>) {
    let root = data_dir().join("..");
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini").expect("the ini");
    let mut data = GameData::new();
    data.load(&Host::new(data_dir()), &config, None);
    let mut world =
        World::new(Arc::new(data), WorldConfig::default()).with_assets(Assets::new(data_dir()));
    let player = new_player();
    let mut equipment = Vec::new();
    let mut records = Vec::new();
    let mut id = 0u16;
    let lines = player
        .equip
        .iter()
        .map(|(n, hp)| (n, Some(hp), 1))
        .chain(player.cargo.iter().map(|(n, count)| (n, None, *count)));
    for (nickname, hardpoint, count) in lines {
        id += 1;
        let strings = world.strings_mut();
        let mut desc = EquipDesc::new(strings);
        desc.id = id;
        desc.arch_id = create_id(nickname);
        desc.count = count;
        if let Some(hp) = hardpoint {
            desc.equipped = 1;
            if !hp.is_empty() {
                desc.hardpoint = strings.alloc(hp, false);
            }
        }
        records.push(EquipRecord {
            count,
            health: 1.0,
            arch_id: desc.arch_id,
            id,
            equipped: desc.equipped,
            ..EquipRecord::default()
        });
        equipment.push(desc);
    }
    let he01 = create_id(b"he01");
    world.load_system(he01);
    // The system's solars (`StarSystem::init`'s load), which the server
    // creates for the client.
    let _ = world.load_system_solars(he01);
    solar_factions(&mut world, he01);
    let mut spawn = ShipSpawn::new(player.ship, 0, position, Matrix::IDENTITY);
    spawn.owner_player = 1;
    spawn.equipment = equipment;
    let ship = world.spawn_ship(he01, &spawn).expect("the ship spawns");
    (world, ship, records)
}

#[test]
fn hud_ini_makes_its_eleven_elements() {
    let Some((ui, elements, warnings)) = hud() else {
        return;
    };
    // The port names the file as the reference does.
    assert_eq!(shipped_hud_ini().path, b".\\data\\interface\\hud.ini");
    // Every one of the file's eleven element sections makes its element.
    assert_eq!(elements.items.len(), 11);
    assert!(warnings.is_empty(), "{warnings:#?}");
    let core = elements
        .items
        .iter()
        .find(|i| i.name() == b"Core")
        .and_then(|i| i.window())
        .expect("HUD_Core");
    assert_eq!(ui.node(core).unwrap().name(), b"HUD_Core");
}

#[test]
fn the_elements_equal_the_cpp_clients_first_dump_in_space() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_SP_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_SP_DIR is not set; nothing was compared");
        return;
    };
    let Some((mut ui, elements, _)) = hud() else {
        return;
    };
    run_to_dump_3(&mut ui, &elements, &dir);
    let text = std::fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let compared = compare_windows(&ui, &elements, &text, 3);
    println!("tree.jsonl dump 3: {compared} nodes of the HUD's windows are equal");

    // `OracleOnHudElementsLoaded`: the `hud` head and every element's
    // `huditem` record, in the file's order.
    let layout = std::fs::read_to_string(dir.join("layout.jsonl")).expect("layout.jsonl");
    let head = layout
        .lines()
        .find(|l| l.contains("\"rec\":\"hud\""))
        .expect("a hud record");
    let frame: u32 = field(head, "frame").parse().unwrap();
    let ours: Vec<String> = hud::oracle_lines(frame, &shipped_hud_ini().path, &elements)
        .iter()
        .map(|l| mask_from(l, 0, "rtti"))
        .collect();
    let theirs: Vec<String> = layout
        .lines()
        .filter(|l| {
            l.contains(&format!("{{\"frame\":{frame},"))
                && (l.contains("\"rec\":\"hud\"") || l.contains("\"rec\":\"huditem\""))
        })
        .map(|l| mask_from(l, 0, "rtti"))
        .collect();
    assert_eq!(ours, theirs);
    println!(
        "layout.jsonl: the hud record and its {} items are equal",
        ours.len() - 1
    );
}

#[test]
fn the_elements_equal_the_cpp_clients_dumps_in_flight() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_SPACE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_SPACE_DIR is not set; nothing was compared");
        return;
    };
    let Some((mut ui, mut elements, _)) = hud() else {
        return;
    };
    ui.services = Box::new(InFlight(DataFiles(data_dir())));
    ui.cursor_drawn = true;
    let (mut world, ship, equipment) = he01_world();
    let objects = client_objects(&world);
    let mut host = QuadHost::default();
    let (step, hud_frame) = step_and_hud_frame(&dir);
    ui.frame_time = step;
    let session_flags = session_flags(&dir);
    let text = std::fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let dumps = dumps_from(&dir, hud_frame);
    assert!(
        !dumps.is_empty(),
        "the run has tree dumps after the HUD's load"
    );
    let mut frame = hud_frame;
    let mut compared = 0;
    for (dump, dump_frame) in dumps {
        // Each frame: what the space state hands the HUD
        // (`hud::update_flight`), `Win3DUpdateAll`, then the HUD camera's
        // draw (`hud::render`), the camera watching the ship.
        while frame < dump_frame {
            hud::update_flight(
                &mut ui,
                &elements,
                hud::PlayerView {
                    world: Some(&mut world),
                    ship: Some(ship),
                    session_flags,
                    equipment: &equipment,
                    camera_ship: true,
                    objects: Some(&objects),
                    frame_time: step,
                    ..hud::PlayerView::default()
                },
            );
            ui.update_all(step);
            hud::render(
                &mut ui,
                &mut elements,
                step as f32,
                None,
                Default::default(),
                None,
            );
            // The interface's draw: the contact list lays its rows out
            // (it hides the rows `UpdateInactive` showed).
            ui.draw_all(&mut host);
            frame += 1;
        }
        let nodes = compare_windows(&ui, &elements, &text, dump);
        println!("tree.jsonl dump {dump}: {nodes} nodes of the HUD's windows are equal");
        compared += nodes;
    }
    assert!(compared > 0, "nothing was compared");
    // The status panel read its weapon rows from the world's ship: the new
    // player's two guns and counter-measure dropper, in the equipment
    // manager's order.
    let launchers = hud::status::live::ship_from_world(&mut world, ship)
        .expect("the ship")
        .launchers;
    let hardpoints: Vec<&[u8]> = launchers.iter().map(|l| l.hardpoint.as_slice()).collect();
    assert_eq!(hardpoints, [&b"HpWeapon01"[..], b"HpWeapon02", b"HpCM01"]);
}

/// The client's objects: every object of he01, as the server's creates
/// register them, and the spatial partition.
fn client_objects(world: &World) -> ClientObjects {
    let mut objects = ClientObjects::default();
    for h in world.objects_in(create_id(b"he01")) {
        let Some(o) = world.get(h) else { continue };
        let Some(kind) = ClientObjectKind::of(o.kind) else {
            continue;
        };
        let object = ClientObject {
            id: o.simple.id,
            kind,
            archetype: o.archetype,
            handle: Some(h),
            remote_physics: false,
        };
        objects.register(object, world);
    }
    objects.rebuild_spatial(world);
    objects
}

/// The script lines `command <nickname>` of a run (`session.jsonl`'s
/// `script` records): `(frame, nickname)`.
fn script_commands(dir: &Path) -> Vec<(u32, String)> {
    let session = std::fs::read_to_string(dir.join("session.jsonl")).expect("session.jsonl");
    session
        .lines()
        .filter(|l| l.contains("\"rec\":\"script\"") && l.contains("\"text\":\"command "))
        .map(|l| {
            let text = quoted(l, "\"rec\":\"script\"", "text");
            (
                field(l, "frame").parse().unwrap(),
                text.trim_start_matches("command ").to_owned(),
            )
        })
        .collect()
}

#[test]
fn the_panels_follow_their_commands_in_flight() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_PANELS_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_PANELS_DIR is not set; nothing was compared");
        return;
    };
    // The elements register their commands with the client's registry
    // (`EventServices`); the client's services answer the player ship.
    let events = Rc::new(RefCell::new(HudEvents::default()));
    // The space state sets the player ship after the HUD's load, at the
    // end of its first update.
    let state = Rc::new(RefCell::new(ClientServiceState::default()));
    let services = EventServices {
        inner: Box::new(ClientServices {
            inner: Box::new(DataFiles(data_dir())),
            state: Rc::clone(&state),
        }),
        events: Rc::clone(&events),
    };
    let Some((mut ui, mut elements, _)) = hud_with(Box::new(services)) else {
        return;
    };
    state.borrow_mut().player_ship = true;
    ui.cursor_drawn = true;
    let (mut world, ship, equipment) = he01_world();
    let objects = client_objects(&world);
    let mut host = QuadHost::default();
    let (step, hud_frame) = step_and_hud_frame(&dir);
    ui.frame_time = step;
    let session_flags = session_flags(&dir);
    let text = std::fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let dumps = dumps_from(&dir, hud_frame);
    let commands = script_commands(&dir);
    assert!(
        !dumps.is_empty(),
        "the run has tree dumps after the HUD's load"
    );
    assert!(!commands.is_empty(), "the run has command lines");
    let mut frame = hud_frame;
    let mut compared = 0;
    for (dump, dump_frame) in dumps {
        while frame < dump_frame {
            // A script line runs in its frame's oracle tick, after that
            // frame's dump and before the interface's next update: the
            // key-down record to the registered handlers
            // (`HudDispatchCommand`, mode 1).
            for (_, nickname) in commands.iter().filter(|(f, _)| *f == frame) {
                let id = game_app::keymap::nickname_id(nickname.as_bytes());
                events.borrow_mut().record = HudRecord {
                    message: hud_events::WM_KEYDOWN,
                    down: true,
                    ..HudRecord::default()
                };
                hud_events::dispatch(&mut ui, &events, id, 1);
            }
            hud::update_flight(
                &mut ui,
                &elements,
                hud::PlayerView {
                    world: Some(&mut world),
                    ship: Some(ship),
                    session_flags,
                    equipment: &equipment,
                    camera_ship: true,
                    objects: Some(&objects),
                    frame_time: step,
                    ..hud::PlayerView::default()
                },
            );
            ui.update_all(step);
            hud::render(
                &mut ui,
                &mut elements,
                step as f32,
                None,
                Default::default(),
                None,
            );
            // The interface's draw: the contact list lays its rows out
            // (it hides the rows `UpdateInactive` showed).
            ui.draw_all(&mut host);
            frame += 1;
        }
        let nodes = compare_windows(&ui, &elements, &text, dump);
        println!("tree.jsonl dump {dump}: {nodes} nodes of the HUD's windows are equal");
        compared += nodes;
    }
    assert!(compared > 0, "nothing was compared");
}

/// The label of a tree dump (`session.jsonl`).
fn dump_label(dir: &Path, dump: u32) -> String {
    let session = std::fs::read_to_string(dir.join("session.jsonl")).expect("session.jsonl");
    let marker = format!("\"rec\":\"dump\",\"dump\":{dump},");
    quoted(&session, &marker, "label").to_owned()
}

/// The script lines `clickat <name>` and `command <nickname>` of a run:
/// `(frame, line)`.
fn script_actions(dir: &Path) -> Vec<(u32, String)> {
    let session = std::fs::read_to_string(dir.join("session.jsonl")).expect("session.jsonl");
    session
        .lines()
        .filter(|l| {
            l.contains("\"rec\":\"script\"")
                && (l.contains("\"text\":\"command ") || l.contains("\"text\":\"clickat "))
        })
        .map(|l| {
            let text = quoted(l, "\"rec\":\"script\"", "text");
            (field(l, "frame").parse().unwrap(), text.to_owned())
        })
        .collect()
}

/// The bytes of a hex string (`iclient.jsonl`'s blocks).
fn hex_bytes(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// Where the server launched the player (`SendServerLaunch`'s position,
/// bytes 28 to 40 of its block, after the id, the base, the dock and the
/// orientation).
fn launch_position(dir: &Path) -> Vector {
    let iclient = std::fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let info = hex_bytes(quoted(&iclient, "SendServerLaunch", "Info"));
    let f = |at: usize| f32::from_le_bytes(info[at..at + 4].try_into().unwrap());
    Vector::new(f(28), f(32), f(36))
}

/// The visit flags the server sent (`SendCommonSetVisitedState`): a
/// count, then an id and a flag byte each.
fn visit_flags(dir: &Path) -> std::collections::BTreeMap<u32, u8> {
    let iclient = std::fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let data = hex_bytes(quoted(&iclient, "SendCommonSetVisitedState", "Data"));
    let count = u32::from_le_bytes(data[0..4].try_into().unwrap()) as usize;
    (0..count)
        .filter_map(|i| {
            let at = 4 + i * 5;
            let id = u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?);
            Some((id, *data.get(at + 4)?))
        })
        .collect()
}

/// With `OUTPOST_CLIENT_ORACLE_TARGET_DIR` set to a run of
/// `hud_target.txt`: the contact list's filter, the target commands and
/// the target view against each of the run's tree dumps after the HUD's
/// load, without masks. The world gets the factions the server's system
/// load gives the solars ([`solar_factions`]), and the labels' typewriters
/// finish at once ([`whole_typewriter_text`]).
#[test]
fn the_contact_list_and_the_target_in_flight() {
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_TARGET_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_TARGET_DIR is not set; nothing was compared");
        return;
    };
    let events = Rc::new(RefCell::new(HudEvents::default()));
    let state = Rc::new(RefCell::new(ClientServiceState::default()));
    let services = EventServices {
        inner: Box::new(ClientServices {
            inner: Box::new(DataFiles(data_dir())),
            state: Rc::clone(&state),
        }),
        events: Rc::clone(&events),
    };
    let Some((mut ui, mut elements, _)) = hud_with(Box::new(services)) else {
        return;
    };
    state.borrow_mut().player_ship = true;
    ui.cursor_drawn = true;
    let (mut world, ship, equipment) = he01_world_at(launch_position(&dir));
    // The client's objects: every object of the system, as the server's
    // creates register them, and the spatial partition.
    let objects = client_objects(&world);
    let mut visited = visit_flags(&dir);
    let mut scan = hud::visits::VisitScan::default();
    let (step, hud_frame) = step_and_hud_frame(&dir);
    ui.frame_time = step;
    let session_flags = session_flags(&dir);
    let text = std::fs::read_to_string(dir.join("tree.jsonl")).expect("tree.jsonl");
    let dumps = dumps_from(&dir, hud_frame);
    let actions = script_actions(&dir);
    assert!(
        !dumps.is_empty(),
        "the run has tree dumps after the HUD's load"
    );
    assert!(!actions.is_empty(), "the run has click and command lines");
    let list = elements
        .items
        .iter()
        .find(|i| i.name() == hud::contact_list::SECTION)
        .and_then(|i| i.window())
        .expect("HUD_ContactList");
    let mut host = QuadHost::default();
    let mut frame = hud_frame;
    let mut compared = 0;
    let mut groups = hud::weapon_groups::WeaponGroups::default();
    let mut typewriters = 0;
    let mut masked = 0;
    for (dump, dump_frame) in dumps {
        while frame < dump_frame {
            for (_, line) in actions.iter().filter(|(f, _)| *f == frame) {
                if let Some(name) = line.strip_prefix("clickat ") {
                    // The cursor over the button, its press and release: the
                    // button's activation reaches its parent at once.
                    let button = ui.find_by_name(name.as_bytes()).expect(name);
                    let parent = ui.parent(button).unwrap_or(list);
                    ui.property(
                        parent,
                        Property::FromChild {
                            msg: 0x26,
                            from: button,
                            value: 0,
                        },
                    );
                } else if let Some(nickname) = line.strip_prefix("command ") {
                    let id = game_app::keymap::nickname_id(nickname.as_bytes());
                    events.borrow_mut().record = HudRecord {
                        message: hud_events::WM_KEYDOWN,
                        down: true,
                        ..HudRecord::default()
                    };
                    hud_events::dispatch(&mut ui, &events, id, 1);
                }
            }
            // The HUD's commands to the player's ship (the packets go to
            // the server; the world is the shared one).
            let _ = hud::apply_commands(
                &mut ui,
                &mut world,
                Some(ship),
                hud::PlayerCommandState {
                    groups: &mut groups,
                    equipment: &equipment,
                    ship_arch: 0,
                    single_player: true,
                    credits: 0,
                    objects: None,
                    fires: &mut Vec::new(),
                    voices: &mut Vec::new(),
                    toggles: &mut hud::status::StatusToggles::default(),
                    hud_request: &mut hud::maneuver_input::HudRequestSlot::default(),
                    panel_inputs: None,
                },
            );
            // The client's order: the interface's update, then the space
            // state's update, which ends with the HUD's reads of the
            // player, then the HUD camera's draw and the interface's.
            ui.update_all(step);
            // The single-player server's tick: the shared world's step.
            #[allow(clippy::cast_possible_truncation)]
            world.step(create_id(b"he01"), step as f32);
            // The HUD camera's update in the space state's: the visit scan.
            let _ = scan.update(step, false, &mut world, &objects, Some(ship), &mut visited);
            hud::update_flight(
                &mut ui,
                &elements,
                hud::PlayerView {
                    world: Some(&mut world),
                    ship: Some(ship),
                    session_flags,
                    equipment: &equipment,
                    camera_ship: true,
                    objects: Some(&objects),
                    visited: Some(&visited),
                    frame_time: step,
                    ..hud::PlayerView::default()
                },
            );
            hud::render(
                &mut ui,
                &mut elements,
                step as f32,
                None,
                Default::default(),
                None,
            );
            ui.draw_all(&mut host);
            typewriters += whole_typewriter_text(&mut ui, &elements);
            frame += 1;
        }
        let label = dump_label(&dir, dump);
        // The dock maneuver's dump is judged through the whole client
        // (`outpost-frontier`'s `hud_flight`, with the shared `rand`
        // sequence and the client's simulation pass); this harness steps
        // the shared world alone, so its cruise charge and the turning
        // ship's reticle are not the reference's there.
        if label == "maneuver-dock" {
            println!("tree.jsonl dump {dump} ({label}): judged by hud_flight, not here");
            continue;
        }
        let (windows, fields): (&[&str], &[(&str, &str)]) = (&[], &[]);
        let (nodes, hidden) = compare_windows_masking(&ui, &elements, &text, dump, windows, fields);
        masked += hidden;
        println!(
            "tree.jsonl dump {dump} ({label}): {nodes} nodes of the HUD's windows are equal, \
             {hidden} masked"
        );
        compared += nodes;
    }
    assert!(compared > 0, "nothing was compared");
    println!(
        "t1: {compared} nodes compared, {masked} masked, {typewriters} \
         typewriter runs finished at once (no font backend)"
    );
}

/// The weapon groups over the new player's ship in he01: group 0 stored
/// from its active launchers, a launcher toggled off, and group 0's
/// activation toggling it back on, with the packets for the server.
#[test]
fn the_weapon_groups_store_and_activate_the_ships_launchers() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return;
    }
    let (mut world, ship, _) = he01_world();
    let launchers = |world: &World| -> Vec<(u16, Vec<u8>, bool)> {
        let eq = world.get(ship).unwrap().as_equipped().unwrap();
        eq.equipment
            .traverse(game_sim::equip::types::LAUNCHER, false)
            .into_iter()
            .filter_map(|s| eq.equipment.get(s))
            .map(|e| {
                (
                    e.id,
                    e.mount.as_ref().unwrap().hardpoint.clone(),
                    e.is_active(),
                )
            })
            .collect()
    };
    let before = launchers(&world);
    let active: Vec<_> = before.iter().filter(|l| l.2).cloned().collect();
    assert!(
        !active.is_empty() && active.len() < before.len(),
        "the new player's ship has active and inactive launchers: {before:?}"
    );
    let mut groups = hud::weapon_groups::WeaponGroups::default();
    let text = groups.store_active(&world, Some(ship), 0);
    let expected: Vec<u8> = active
        .iter()
        .flat_map(|l| [b"wg = 0, ".as_slice(), &l.1, b"\n"].concat())
        .chain(*b"\n")
        .collect();
    assert_eq!(text, expected);
    // The first active launcher toggled off: its packet, and the world's
    // state.
    let first = active[0].0;
    let packet = hud::weapon_groups::toggle_launcher(&mut world, ship, first).unwrap();
    assert_eq!((packet.equip_id, packet.active), (first, 0));
    let state = |world: &World| launchers(world).iter().map(|l| l.2).collect::<Vec<_>>();
    assert_ne!(
        state(&world),
        before.iter().map(|l| l.2).collect::<Vec<_>>()
    );
    // Group 0 holds it: the activation toggles only it back on.
    let out = groups.activate(&mut world, Some(ship), 0);
    assert_eq!(out.activate.len(), 1);
    assert_eq!(
        (out.activate[0].equip_id, out.activate[0].active),
        (first, 1)
    );
    assert_eq!(
        state(&world),
        before.iter().map(|l| l.2).collect::<Vec<_>>()
    );
    // A group that does not exist switches every active launcher off.
    let out = groups.activate(&mut world, Some(ship), 4);
    assert_eq!(out.activate.len(), active.len());
    assert!(state(&world).iter().all(|&on| !on));
    assert_eq!(
        groups.group_equip_ids(&world, Some(ship), 0, 16),
        active.iter().map(|l| l.0).collect::<Vec<_>>()
    );
}

/// The nanobots over the new player's ship: not asked for while the hull
/// is whole, asked for (capped by the hold's count) once it is not.
#[test]
fn the_nanobots_are_used_only_on_a_damaged_hull() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return;
    }
    let (mut world, ship, equipment) = he01_world();
    let arch = create_id(NANOBOT_ARCH);
    let Some(item) = equipment.iter().find(|e| e.arch_id == arch).cloned() else {
        println!("notice: the new player carries no nanobots; nothing was compared");
        return;
    };
    assert_eq!(hud::use_item(&world, ship, &item, true), None);
    let o = world.get_mut(ship).unwrap();
    o.simple.hit_pts *= 0.5;
    let request = hud::use_item(&world, ship, &item, true).expect("a request");
    assert_eq!(request.item_id, item.id);
    assert_eq!(i32::from(request.count), item.count);
}

/// The maneuver bar's dock request over the new player's ship in he01: with
/// a trade lane ring as the target, the dock directive becomes the ship's
/// behaviour and `SetManeuver` names the ring; without a target nothing is
/// asked.
#[test]
fn the_dock_maneuver_docks_with_the_target() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return;
    }
    let (mut world, ship, _) = he01_world_at(Vector::new(-33356.0, 0.0, -25300.0));
    assert!(world.ensure_behavior_manager(ship));
    let mut bar = hud::maneuver_input::BarState {
        trail_distance: 100.0,
        ..hud::maneuver_input::BarState::default()
    };
    let mut packets = Vec::new();
    assert!(!hud::maneuver_input::request(
        &mut world,
        ship,
        &mut bar,
        7,
        false,
        &mut packets
    ));
    assert!(packets.is_empty());
    // A ring of he01's police lane (t1's first target).
    let ring_id = 2_267_843_020;
    let Some(ring) = world.find(ring_id) else {
        println!("notice: the ring is not loaded; nothing was compared");
        return;
    };
    let _ = game_app::player_target::set_target(&mut world, ship, Some(ring), 0xffff);
    let accepted = hud::maneuver_input::request(&mut world, ship, &mut bar, 7, false, &mut packets);
    let behavior = world.behavior_manager(ship).unwrap().state.behavior;
    println!("dock accepted {accepted}, behaviour {behavior}");
    let [game_sim::protocol::ClientMessage::SetManeuver(p)] = packets.as_slice() else {
        panic!("{packets:?}");
    };
    assert_eq!((p.object_id, p.field_08), (ring_id, 7));
    assert_eq!(behavior, 7);
}

/// `IsTargetTradeLaneDisrupted` over he01's police lane ring: no target is
/// not disrupted; the ring with its shields up is not; with every shield at
/// its offline floor it is (`HudSampleShieldHitPoints`' current sum 0).
#[test]
fn a_ring_without_shields_is_disrupted() {
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return;
    }
    let (mut world, ship, _) = he01_world_at(Vector::new(-33356.0, 0.0, -25300.0));
    assert!(!hud::maneuvers::target_lane_disrupted(&mut world, ship));
    let ring_id = 2_267_843_020;
    let Some(ring) = world.find(ring_id) else {
        println!("notice: the ring is not loaded; nothing was compared");
        return;
    };
    let _ = game_app::player_target::set_target(&mut world, ship, Some(ring), 0xffff);
    let o = world.get(ring).unwrap();
    let (max, cur) = hud::shield::sample(o.simple.id, o.as_equipped().unwrap());
    println!("ring shields: max {max}, current {cur}");
    assert!(max > 0.0 && cur > 0.0, "the ring carries working shields");
    assert!(!hud::maneuvers::target_lane_disrupted(&mut world, ship));
    let e = world.get_mut(ring).unwrap().as_equipped_mut().unwrap();
    for slot in e.equipment.traverse(game_sim::equip::types::SHIELD, false) {
        if let Some(item) = e.equipment.get_mut(slot) {
            item.set_hit_points(0.0);
        }
    }
    assert!(hud::maneuvers::target_lane_disrupted(&mut world, ship));
}

/// The maneuver bar's voices (`ActivateManeuver`, the cancel key) over the
/// new player's ship in he01: a dock the manager takes is voiced by its
/// name; the cancel key voices "cancelled" once it drops the dock; the
/// none button voices "cancelled"; a refused dock says nothing, unless the
/// ring's shields are down: then the lane is disrupted.
#[test]
fn the_maneuvers_queue_their_voices() {
    use hud::maneuver_input::{BarState, ManeuverCommand, apply};
    use neuron_core::id::create_id;
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return;
    }
    let (mut world, ship, _) = he01_world_at(Vector::new(-33356.0, 0.0, -25300.0));
    assert!(world.ensure_behavior_manager(ship));
    let ring_id = 2_267_843_020;
    let Some(ring) = world.find(ring_id) else {
        println!("notice: the ring is not loaded; nothing was compared");
        return;
    };
    let _ = game_app::player_target::set_target(&mut world, ship, Some(ring), 0xffff);
    let mut bar = BarState {
        behavior_ids: vec![-1, 7],
        names: vec![b"none".to_vec(), b"dock".to_vec()],
        trail_distance: 100.0,
        ..BarState::default()
    };
    let run = |world: &mut World, bar: &mut BarState, command| {
        let mut voices = Vec::new();
        let _ = apply(
            world,
            Some(ship),
            bar,
            &[command],
            0.0,
            0.0,
            &mut voices,
            &mut Default::default(),
        );
        voices
    };
    let voices = run(&mut world, &mut bar, ManeuverCommand::Activate(1));
    let behavior = world.behavior_manager(ship).unwrap().state.behavior;
    println!("dock: behaviour {behavior}, voices {voices:?}");
    assert_eq!(behavior, 7);
    assert_eq!(voices, [(create_id(b"dock"), false)]);
    let voices = run(&mut world, &mut bar, ManeuverCommand::Cancel);
    assert_eq!(world.behavior_manager(ship).unwrap().state.behavior, 0x13);
    assert_eq!(voices, [(create_id(b"cancelled"), false)]);
    // Nothing left to cancel: no voice.
    assert!(run(&mut world, &mut bar, ManeuverCommand::Cancel).is_empty());
    let voices = run(&mut world, &mut bar, ManeuverCommand::Activate(0));
    assert_eq!(voices, [(create_id(b"cancelled"), false)]);
    // A refused dock (the manager's mask) at a ring with its shields up
    // says nothing; with them down it says the lane is disrupted.
    let _ = run(&mut world, &mut bar, ManeuverCommand::Activate(0));
    world
        .with_behavior_manager(ship, |m, _| m.enable_maneuver(7, false))
        .unwrap();
    assert!(run(&mut world, &mut bar, ManeuverCommand::Activate(1)).is_empty());
    let e = world.get_mut(ring).unwrap().as_equipped_mut().unwrap();
    for slot in e.equipment.traverse(game_sim::equip::types::SHIELD, false) {
        if let Some(item) = e.equipment.get_mut(slot) {
            item.set_hit_points(0.0);
        }
    }
    let voices = run(&mut world, &mut bar, ManeuverCommand::Activate(1));
    assert_ne!(world.behavior_manager(ship).unwrap().state.behavior, 7);
    assert_eq!(
        voices,
        [(create_id(b"nnvoice_trade_lane_disrupted"), false)]
    );
}

/// The hazard warning in he01 (`FHudHazardWarning::Update`): the first
/// update samples the zones about the ship at once; a hazard zone the ship
/// is in is announced once, and a radiation zone sets the radiation
/// alert's flag; outside every zone nothing is said and the flag is off.
#[test]
fn the_hazard_warning_announces_a_zone_once() {
    use hud::hazard::HazardWarning;
    if !data_dir().join("INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was built");
        return;
    }
    let (mut world, ship, _) = he01_world_at(Vector::new(0.0, 0.0, 0.0));
    let system = world.get(ship).unwrap().physical.system;
    let hazards = [0x4_0000u32, 0x1000, 0x4000, 0x10_0000, 0x8_0000];
    let zones: Vec<(u32, Vector)> = world
        .data()
        .universe
        .system_zones(system)
        .filter(|z| hazards.iter().any(|h| z.property_flags & h != 0))
        .map(|z| (z.property_flags, z.pos))
        .collect();
    println!("he01's hazard zones: {zones:?}");
    let Some(&(_, at)) = zones.iter().find(|(f, _)| f & 0x4_0000 != 0) else {
        println!("notice: he01 has no radiation zone; nothing was compared");
        return;
    };
    let mut warning = HazardWarning::default();
    let mut voices = Vec::new();
    world.get_mut(ship).unwrap().engine.position = at;
    warning.update(0.0, &world, Some(ship), &mut voices);
    let flags = warning.zone_flags;
    println!("flags at the zone: {flags:#x}, voices {voices:?}");
    assert_ne!(flags & 0x4_0000, 0);
    assert!(warning.radiation);
    assert_eq!(
        voices,
        [
            (create_id(b"danger"), false),
            (create_id(b"radiation_damage_detected"), false)
        ]
    );
    // Two seconds later, still in the zone: nothing more.
    voices.clear();
    warning.update(1.0, &world, Some(ship), &mut voices);
    warning.update(1.0, &world, Some(ship), &mut voices);
    assert_eq!(warning.timer, 0.0);
    assert!(voices.is_empty());
    // Far outside: the flag goes off, nothing is said.
    world.get_mut(ship).unwrap().engine.position = Vector::new(1.0e7, 0.0, 1.0e7);
    warning.update(2.0, &world, Some(ship), &mut voices);
    assert!(!warning.radiation);
    assert!(voices.is_empty());
    // No ship: reset.
    warning.update(0.0, &world, None, &mut voices);
    assert_eq!(warning, HazardWarning::default());
}
