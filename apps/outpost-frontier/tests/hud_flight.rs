//! The port's whole client in flight against the C++ client's run of
//! `hud_target.txt` (P5.7, run t1 of the client-oracle job): the client's
//! context (`game_app::client`) driven through `TickClientFrame` by the
//! script, over this package's in-process server (`LocalSession`) on the
//! original data in `outdir/` and a copy of the user folder the run
//! started from. The script loads the space save from the menu, so the
//! space state's frame is the real one: stream B's controller with its
//! cameras, `space_state::update` with the shared world's simulation, the
//! HUD camera's visit scan and draw, and the HUD's elements read and
//! rendered in the client's order.
//!
//! What is compared is `game_app::oracle::compare`'s: `session.jsonl`'s
//! screen changes, dumps, waits and script lines, and every node of every
//! tree dump from the first in space. Left out: what this interface cannot
//! give (the text windows' heights: no fonts) and the masks named at
//! [`HUD_MASKS`], each counted by its divergence row. The fake font
//! backend gives the typewriter labels the glyph slots they type into, so
//! they type at the C++ client's pace.
//!
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the job's output folder, whose `t1`
//! holds the run and `t1/user` the user folder (the run does not save).
//! Without the variable the test prints a notice and returns, as the
//! oracle data tests do.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::client::{ClientContext, client_at_exit_teardown, client_states};
use game_app::client_state::ClientStateId;
use game_app::frame::{FrameState, enter_next_state, update_client_frame};
use game_app::hud_events::{EVENT_CANCEL, Handler};
use game_app::keymap::{GroupResult, KEY_MAP_PATH, KeyMapFiles};
use game_app::oracle::OracleRun;
use game_app::oracle::compare;
use game_app::oracle::script::{FRAME_SECONDS, OracleScript, RAND_SEED};
use game_app::session::{LocalClientEnd, LocalServerRequest, Session};
use game_app::space_camera_third::ChaseSolveTrace;
use game_app::timing::ClientTiming;
use game_logic::startup::LocalStartupInfo;
use neuron_client::engine::{Engine, EngineConfig, FrameInput};
use neuron_client::render::appearance::Camera;
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::tree::Ui;
use neuron_client::window::DisplayMode;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::time::ManualClock;
use neuron_core::vfs::Host;
use outpost_frontier::local_server::{RealClock, start_local_server};

#[path = "hud_flight/mission_play.rs"]
mod mission_play;

/// The byte-order mark the catalog build puts before a card.
const CARD_BOM: [u8; 2] = [0xFF, 0xFE];

/// Each client run's user folder is its own: two runs of one oracle run
/// (the basic play's two tests) go in parallel in one process.
static RUN_FOLDERS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// More frames than the script takes (the C++ run quits at frame 912).
const MAX_FRAMES: u32 = 1200;

/// The HUD's windows (`G_HudItemHead`'s with one; `HUD_Steer` has none):
/// the receiver's has no name and is the root just before the waypoint's.
const HUD_WINDOWS: &[&str] = &[
    "",
    "HUD_Waypoint",
    "HUD_Status",
    "HUD_Target",
    "HUD_Core",
    "HUD_ContactList",
    "HUD_Maneuvers",
    "Targetable_Objects",
    "HUD_DamageIndicator",
    "HUD_CruiseProgress",
];

/// The first tree dump in space (`dump space`).
const FIRST_SPACE_DUMP: u32 = 4;

/// The masks of the comparison: `(dump label, node name, key, row)`, the
/// key's value left out of both sides wherever the node is (each counted
/// by its row, decision O53 (4)). An empty label masks every dump.
///
/// t1's shared `rand` sequence is the C++'s draw for draw (judged,
/// `FlightRun::shared_rand`), the dock maneuver's cruise engages at the
/// C++'s frame (857), and the chase camera lags as the C++'s (its ship
/// companion's default slerp multiplier, D2007): no mask is left.
const HUD_MASKS: &[(&str, &str, &str, &str)] = &[];

/// One run of the whole client against the C++ client's: the oracle
/// script, its run folder under `OUTPOST_CLIENT_ORACLE_ROOT`, the windows
/// judged and their masks.
struct FlightRun {
    script: &'static str,
    run: &'static str,
    /// The run's user folder to start from: `user`, as the run left it
    /// (the save loads, which do not save), or `user-start`, as it began
    /// (a new game, which does).
    user: &'static str,
    windows: &'static [&'static str],
    masks: &'static [(&'static str, &'static str, &'static str, &'static str)],
    /// The dumps judged, by label; empty judges every dump in space.
    judged: &'static [&'static str],
    /// The thread's `rand` draws (the client's and the in-process server's
    /// shared sequence, D1421) judged against the C++ run's `rand.jsonl`
    /// draw for draw (frame and value), to the frame of the C++ run's dump
    /// of this label, inclusive; `None` judges none. The player engine's
    /// cruise records are reported beside the C++'s.
    shared_rand: Option<&'static str>,
}

fn outdir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("the user folder copy");
    for entry in fs::read_dir(from).expect("the user folder") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("its type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("a file copy");
        }
    }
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

/// The start-up's interface as `run` makes it: the client's catalogs, the
/// data files, the boot windows' and the NeuroNet windows' factories, and
/// the boot windows.
/// The recording backend's draw packets of the frame dropped: no run
/// reads them, and a run of thousands of frames would otherwise keep
/// every packet (with the mounted items' models, PT14, past the test
/// host's memory).
fn drop_recorded_draws(engine: &Engine<RecordingBackend>) {
    let mut device = engine.device();
    device.backend.draws.clear();
    device.backend.ex.draws.clear();
}

fn engine() -> Engine<RecordingBackend> {
    engine_of(1024, 768)
}

/// [`engine`] with a surface of the size.
fn engine_of(width: u32, height: u32) -> Engine<RecordingBackend> {
    let mode = DisplayMode {
        width,
        height,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(outdir().join("data"), mode);
    config.engine_ini = fs::read(outdir().join("NeuronComponents.ini")).ok();
    config.client_ini = fs::read(outdir().join("OutpostFrontier.ini")).ok();
    config.font_backend = Some(Box::new(FakeBackend::default()));
    let mut engine = Engine::new(config, RecordingBackend::default()).expect("the engine");
    setup_ui(engine.ui_mut().expect("the engine's interface"));
    engine
}

fn setup_ui(ui: &mut Ui) {
    let dir = outdir().join("data/text");
    let mut catalogs = TextCatalogs::new();
    for module in CLIENT_MODULES {
        let text = fs::read_to_string(dir.join(format!("{module}.toml"))).ok();
        catalogs.register(text.as_deref().map(catalog));
    }
    ui.catalogs = Some(Rc::new(catalogs));
    ui.services = Box::new(DataFiles(outdir().join("data")));
    game_app::boot_interface::register(&mut ui.factory);
    game_app::neuronet::register(&mut ui.factory);
    // `WINFACTORY<NavBar>`, as the executable's start-up registers it.
    game_app::base::nav_bar::register(&mut ui.factory);
    game_app::base::base_walk::register(&mut ui.factory);
    game_app::boot_interface::create(ui);
}

/// The camera the engine's frame draws its empty scene with; the interface
/// is drawn over it.
struct Viewer;

impl Camera for Viewer {
    fn position(&mut self) -> [f32; 3] {
        [0.0; 3]
    }
    fn orientation(&mut self) -> [f32; 9] {
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
    }
    fn viewport(&mut self) -> [i32; 4] {
        [0, 0, 1023, 767]
    }
    fn half_fov_x_deg(&mut self) -> f32 {
        35.0
    }
    fn fov_y_deg(&mut self) -> f32 {
        50.0
    }
    fn z_near(&mut self) -> f32 {
        1.0
    }
    fn z_far(&mut self) -> f32 {
        10_000.0
    }
    fn aspect(&mut self) -> f32 {
        4.0 / 3.0
    }
    fn x_scale_over_near(&mut self) -> f64 {
        1.0
    }
    fn y_scale_over_near(&mut self) -> f64 {
        1.0
    }
    fn project(&mut self, _: [f32; 3], _: &mut [f32; 3]) -> i32 {
        0
    }
    fn unproject(&mut self, _: &mut [f32; 3], _: f32, _: f32) {}
    fn classify_sphere(&mut self, _: [f32; 3], _: f32) -> i32 {
        4
    }
    fn view_transform(&mut self) -> [f32; 12] {
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]
    }
}

/// The key map's two files: the base map from the data, no player's map.
struct KeyMapData<'a>(&'a mut dyn UiServices);

impl KeyMapFiles for KeyMapData<'_> {
    fn base(&mut self) -> (Option<Vec<u8>>, String) {
        (
            self.0.data_file(KEY_MAP_PATH.as_bytes()),
            KEY_MAP_PATH.to_string(),
        )
    }
    fn user(&mut self) -> Option<Vec<u8>> {
        None
    }
}

fn lines(dir: &Path, file: &str) -> Vec<String> {
    let path = dir.join(file);
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(String::from)
        .collect()
}

/// A dump's number from its head or node line.
fn dump_of(line: &str) -> Option<u32> {
    let at = line.find("\"dump\":")? + 7;
    let end = line[at..].find(|c: char| !c.is_ascii_digit())? + at;
    line[at..end].parse().ok()
}

/// A field's text (a number, or a quoted string with its quotes).
fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!("\"{key}\":")).expect(key) + key.len() + 3;
    let rest = &line[at..];
    let end = match rest.strip_prefix('"') {
        Some(quoted) => quoted.find('"').map_or(rest.len(), |e| e + 2),
        None => rest.find([',', '}']).unwrap_or(rest.len()),
    };
    &rest[..end]
}

/// Dump `dump`'s judged windows among `lines` (masked tree lines).
fn judged_windows(lines: &[String], dump: u32, judged: &[&str]) -> Vec<(String, Vec<String>)> {
    windows(lines, dump, judged, |root| root.hud)
}

/// One root of a dump, as [`windows`] offers it to its filter.
struct Root {
    /// One of the judged windows (the receiver's is the unnamed root just
    /// before the waypoint's).
    hud: bool,
}

/// Dump `dump`'s roots among `lines` that `wanted` keeps: each root's name
/// and its subtree's lines, `i` and `p` counted from its root.
fn windows(
    lines: &[String],
    dump: u32,
    judged: &[&str],
    wanted: impl Fn(&Root) -> bool,
) -> Vec<(String, Vec<String>)> {
    let prefix = format!("{{\"dump\":{dump},\"i\":");
    let nodes: Vec<&String> = lines.iter().filter(|l| l.starts_with(&prefix)).collect();
    let roots: Vec<usize> = (0..nodes.len())
        .filter(|&n| field(nodes[n], "d") == "0")
        .collect();
    let mut out = Vec::new();
    for (k, &start) in roots.iter().enumerate() {
        let name = field(nodes[start], "name").trim_matches('"').to_owned();
        let next_is_waypoint = roots
            .get(k + 1)
            .is_some_and(|&n| field(nodes[n], "name") == "\"HUD_Waypoint\"");
        let hud = if name.is_empty() {
            next_is_waypoint && judged.contains(&"")
        } else {
            judged.contains(&name.as_str())
        };
        if !wanted(&Root { hud }) {
            continue;
        }
        let end = roots.get(k + 1).copied().unwrap_or(nodes.len());
        let root: i64 = field(nodes[start], "i").parse().unwrap();
        let subtree = nodes[start..end]
            .iter()
            .map(|line| {
                let i: i64 = field(line, "i").parse().unwrap();
                let p: i64 = field(line, "p").parse().unwrap();
                let rebased_p = if p < 0 { p } else { p - root };
                line.replacen(&format!("\"i\":{i},"), &format!("\"i\":{},", i - root), 1)
                    .replacen(&format!("\"p\":{p},"), &format!("\"p\":{rebased_p},"), 1)
            })
            .collect();
        out.push((name, subtree));
    }
    out
}

/// The player ship's first engine: whether its cruise is on and the
/// charge time so far, as bits.
fn player_cruise<I: game_app::client::Interface, C: neuron_core::time::Clock>(
    cx: &mut ClientContext<'_, I, C>,
) -> Option<(bool, u32)> {
    let link = cx.core.link.as_ref()?;
    let ship = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle)?;
    let world = cx.core.session.as_deref_mut()?.world();
    let engine = world
        .get(ship)?
        .as_equipped()?
        .equipment
        .first(game_sim::equip::types::ENGINE)?;
    match &engine.kind {
        game_sim::equip::EquipKind::Engine(e) => {
            Some((e.cruise_active, e.cruise_charge_elapsed.to_bits()))
        }
        _ => None,
    }
}

/// The player's behaviour manager as `OracleBehavior` writes it: the
/// current behaviour, `BehaviorTimerA` and `BehaviorTimerB` as bits, and
/// `BehaviorDirty`.
type ManagerState = (i32, u32, u32, bool);

/// The player ship's behaviour manager, when it has one.
fn player_behavior<I: game_app::client::Interface, C: neuron_core::time::Clock>(
    cx: &mut ClientContext<'_, I, C>,
) -> Option<ManagerState> {
    let link = cx.core.link.as_ref()?;
    let ship = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle)?;
    let world = cx.core.session.as_deref_mut()?.world();
    let m = &world.behavior_manager(ship)?.state;
    Some((
        m.behavior,
        m.timer_a.to_bits(),
        m.timer_b.to_bits(),
        m.dirty,
    ))
}

/// The behaviour records of the C++ run's `server.jsonl` (`OracleBehavior`)
/// beside the port's (the tick phase, once D2008): the first differing record, then
/// both lists from 20 records before it, 60 at most, reported and not
/// judged. Nothing when the C++ run has none.
fn report_behavior(run_dir: &Path, ours: &[(u32, ManagerState)]) {
    let cpp: Vec<(u32, ManagerState)> = lines(run_dir, "server.jsonl")
        .iter()
        .filter(|l| l.contains("\"rec\":\"behavior\""))
        .filter_map(|l| {
            let after = |key: &str| l.find(key).map(|at| &l[at + key.len()..]);
            let int = |key: &str| {
                let v = after(key)?;
                v[..v.find(|c: char| c != '-' && !c.is_ascii_digit())?]
                    .parse::<i64>()
                    .ok()
            };
            let bits = |key: &str| {
                let v = after(key)?;
                u32::from_str_radix(&v[..v.find('"')?], 16).ok()
            };
            let frame = u32::try_from(int("frame")?).ok()?;
            let index = i32::try_from(int("\"index\":")?).ok()?;
            let dirty = after("\"dirty\":")?.starts_with("true");
            Some((
                frame,
                (
                    index,
                    bits("\"timer_a\":\"")?,
                    bits("\"timer_b\":\"")?,
                    dirty,
                ),
            ))
        })
        .collect();
    if cpp.is_empty() {
        println!("behavior: the C++ run has no behavior records");
        return;
    }
    println!(
        "behavior: {} C++ records, {} port records",
        cpp.len(),
        ours.len()
    );
    let Some(first) = cpp.iter().zip(ours).position(|(c, p)| c != p) else {
        println!(
            "behavior: the first {} records are equal",
            cpp.len().min(ours.len())
        );
        return;
    };
    println!("behavior: record {first} is the first to differ");
    let show = |name: &str, list: &[(u32, ManagerState)]| {
        for (f, (index, a, b, dirty)) in list.iter().skip(first.saturating_sub(20)).take(60) {
            println!(
                "behavior {name}: frame {f} index {index} timer_a {} timer_b {} dirty {dirty}",
                f32::from_bits(*a),
                f32::from_bits(*b)
            );
        }
    };
    show("C++", &cpp);
    show("port", ours);
}

/// A chase solve's fields by name, each as its floats' bits.
type ChaseFields = Vec<(&'static str, Vec<u32>)>;

/// The fields of a chase solve in the `chasecam` record's order, as bits.
fn chase_fields(t: &ChaseSolveTrace) -> ChaseFields {
    let v = |v: neuron_core::math::Vector| vec![v.x.to_bits(), v.y.to_bits(), v.z.to_bits()];
    vec![
        ("reset", vec![u32::from(t.reset)]),
        ("dt", vec![t.dt.to_bits()]),
        ("speed", vec![t.speed.to_bits()]),
        ("ship", v(t.ship)),
        ("slack", vec![t.slack.to_bits()]),
        ("look", vec![t.look.to_bits()]),
        ("throttle", v(t.throttle)),
        ("local", v(t.local)),
        ("angle", vec![t.angle.to_bits()]),
        ("fraction", vec![t.fraction.to_bits()]),
        ("rate", vec![t.rate.to_bits()]),
        ("pos", v(t.pos)),
    ]
}

/// A `chasecam` record of the C++ run's `server.jsonl` as its frame and
/// [`chase_fields`]' list.
fn parse_chase(line: &str) -> Option<(u32, ChaseFields)> {
    let after = |key: &str| {
        let pattern = format!("\"{key}\":");
        line.find(&pattern).map(|at| &line[at + pattern.len()..])
    };
    let hex = |text: &str| -> Vec<u32> {
        text.split('"')
            .skip(1)
            .step_by(2)
            .filter_map(|h| u32::from_str_radix(h, 16).ok())
            .collect()
    };
    let field = |key: &'static str| -> Option<(&'static str, Vec<u32>)> {
        let v = after(key)?;
        if key == "reset" {
            return Some((key, vec![u32::from(v.starts_with("true"))]));
        }
        let end = if v.starts_with('[') {
            v.find(']')? + 1
        } else {
            v[1..].find('"')? + 2
        };
        Some((key, hex(&v[..end])))
    };
    let frame = after("frame")?;
    let frame = frame[..frame.find(',')?].parse().ok()?;
    let keys = [
        "reset", "dt", "speed", "ship", "slack", "look", "throttle", "local", "angle", "fraction",
        "rate", "pos",
    ];
    Some((frame, keys.iter().map(|k| field(k)).collect::<Option<_>>()?))
}

/// The chase camera's solves (`chasecam`, D2007) against the C++ run's:
/// the first record that differs, with its frame and differing fields, and
/// the records around it, reported and not judged. Nothing when the C++
/// run has none.
fn report_chase(run_dir: &Path, ours: &[(u32, ChaseSolveTrace)]) {
    let cpp: Vec<_> = lines(run_dir, "server.jsonl")
        .iter()
        .filter(|l| l.contains("\"rec\":\"chasecam\""))
        .filter_map(|l| parse_chase(l))
        .collect();
    if cpp.is_empty() {
        println!("chasecam: the C++ run has no chasecam records");
        return;
    }
    let ours: Vec<_> = ours.iter().map(|(f, t)| (*f, chase_fields(t))).collect();
    println!(
        "chasecam: {} C++ records, {} port records",
        cpp.len(),
        ours.len()
    );
    // The records are paired in order; a constant shift of their frames
    // (the camera's attach a frame apart) is reported once.
    if let (Some(c), Some(p)) = (cpp.first(), ours.first()) {
        println!(
            "chasecam: the first solve at frame {} (C++) and {} (port)",
            c.0, p.0
        );
    }
    let Some(first) = cpp.iter().zip(&ours).position(|(c, p)| c.1 != p.1) else {
        println!(
            "chasecam: the first {} records' fields are equal",
            cpp.len().min(ours.len())
        );
        return;
    };
    let show = |(f, fields): &(u32, ChaseFields)| {
        let text: Vec<String> = fields
            .iter()
            .map(|(k, bits)| {
                let values: Vec<String> = bits
                    .iter()
                    .map(|b| format!("{}", f32::from_bits(*b)))
                    .collect();
                format!("{k} {}", values.join(","))
            })
            .collect();
        format!("frame {f}: {}", text.join(" "))
    };
    let (c, p) = (&cpp[first], &ours[first]);
    let differing: Vec<&str> =
        c.1.iter()
            .zip(&p.1)
            .filter(|(a, b)| a != b)
            .map(|(a, _)| a.0)
            .collect();
    println!(
        "chasecam: record {first} is the first to differ (C++ frame {}, port frame {}): {differing:?}",
        c.0, p.0
    );
    for i in first.saturating_sub(3)..(first + 4).min(cpp.len()).min(ours.len()) {
        println!("chasecam C++  {}", show(&cpp[i]));
        println!("chasecam port {}", show(&ours[i]));
    }
}

/// The cruise records of the C++ run's `server.jsonl` (`OracleCruise`)
/// against the port's: the frames the cruise starts and the first differing
/// record are reported, and whether all are equal returned. True when the
/// C++ run has none (a run before the record existed).
fn report_cruise(run_dir: &Path, ours: &[(u32, (bool, u32))]) -> bool {
    let cpp: Vec<(u32, (bool, u32))> = lines(run_dir, "server.jsonl")
        .iter()
        .filter(|l| l.contains("\"rec\":\"cruise\""))
        .filter_map(|l| {
            let after = |key: &str| l.find(key).map(|at| &l[at + key.len()..]);
            let frame = after("frame")?;
            let frame = frame[..frame.find(',')?].parse().ok()?;
            let active = after("\"active\":")?.starts_with("true");
            let elapsed = after("\"elapsed\":\"")?;
            let elapsed = u32::from_str_radix(&elapsed[..elapsed.find('"')?], 16).ok()?;
            Some((frame, (active, elapsed)))
        })
        .collect();
    let start = |list: &[(u32, (bool, u32))]| list.iter().find(|(_, (a, _))| *a).map(|(f, _)| *f);
    if cpp.is_empty() {
        println!(
            "cruise: the C++ run has no cruise records; the port's cruise starts at frame {:?}",
            start(ours)
        );
        return true;
    }
    println!(
        "cruise: {} C++ records, {} port records; the cruise starts at frame {:?} (C++) and {:?} (port)",
        cpp.len(),
        ours.len(),
        start(&cpp),
        start(ours)
    );
    for (i, (c, p)) in cpp.iter().zip(ours).enumerate().take(400) {
        if c != p {
            println!("cruise: record {i} differs: C++ {c:?}, port {p:?}");
            break;
        }
    }
    cpp == ours
}

/// The first `n` differing lines, for the failure's message.
fn first_differences(ours: &[String], cpp: &[String], n: usize) -> String {
    ours.iter()
        .zip(cpp)
        .enumerate()
        .filter(|(_, (a, b))| a != b)
        .take(n)
        .map(|(i, (a, b))| format!("line {i}:\n  port: {a}\n  C++:  {b}\n"))
        .collect()
}

#[test]
fn hud_target_runs_through_the_whole_client_in_flight() {
    run_flight(&FlightRun {
        script: "hud_target.txt",
        run: "t1",
        user: "user",
        windows: HUD_WINDOWS,
        masks: HUD_MASKS,
        judged: &[],
        // The draws up to the last dump before the dock command.
        shared_rand: Some("row-click"),
    });
}

/// The cargo scanner's run (n1, P5.11): the target panel's scan command
/// opens `NN_Scanner` over the nearest parked ship's cargo, the same
/// command closes it.
#[test]
fn hud_scanner_runs_through_the_whole_client_in_flight() {
    run_flight(&FlightRun {
        script: "hud_scanner.txt",
        run: "n1",
        user: "user",
        windows: SCANNER_WINDOWS,
        masks: &[],
        judged: &[],
        shared_rand: None,
    });
}

/// The comm run (c1, P5.7): a new game's opening, from the fresh user
/// folder the run began with, to the first comm's window opening and
/// playing.
#[test]
fn hud_comm_runs_through_the_whole_client_in_flight() {
    run_flight(&FlightRun {
        script: "hud_comm.txt",
        run: "c1",
        user: "user-start",
        windows: COMM_WINDOWS,
        masks: &[],
        judged: &[],
        shared_rand: None,
    });
}

/// The basic play run's comm segment (bp1, stream D's part of
/// basic_play.txt): a new game's opening, from the fresh user folder the
/// run began with, to the second and third comms' windows opening and
/// playing (frames 403, 423, 615 and 635). Only those four dumps are
/// judged; the run goes on to the first base, which the teardown test
/// below judges.
#[test]
fn basic_play_comms_run_through_the_whole_client() {
    run_flight(&FlightRun {
        script: "basic_play.txt",
        run: BASIC_PLAY_RUN,
        user: "user-start",
        windows: COMM_WINDOWS,
        masks: &[],
        judged: &["comm-2-open", "comm-2-later", "comm-3-open", "comm-3-later"],
        shared_rand: None,
    });
}

/// The basic play run (bp1, `basic_play.txt`): a new game from the fresh
/// user folder, the opening, then the landing that enters the first base
/// (client state 2 to 3, frame 2175).
const BASIC_PLAY_RUN: &str = "bp1";

/// More frames than the basic play takes (the C++ run quits at frame
/// 2326).
const BASIC_PLAY_MAX_FRAMES: u32 = 3000;

/// The basic play run's dump labelled `label` in `session` lines.
fn labelled_dump(session: &[String], label: &str) -> u32 {
    let label_field = format!("\"label\":\"{label}\"");
    session
        .iter()
        .filter(|l| l.contains("\"rec\":\"dump\"") && l.contains(&label_field))
        .find_map(|l| dump_of(l))
        .unwrap_or_else(|| panic!("no dump {label}"))
}

/// The basic play against the C++ client's run bp1, through the whole
/// client: at the opening's dump the status panel is open as the C++
/// one is (the HUD's target, the player's ship, set by the "player"
/// camera's install in `InitSpaceState` and kept under the script camera,
/// so the panel's first update with a view object syncs with session flag
/// 2); at the first base's dump the space state's teardown
/// (`DestroySpaceState`'s `HudElementListShutdown`) has deleted every
/// HUD window, and the tree's roots and nodes are the C++ dump's.
#[test]
fn basic_play_opens_the_status_panel_and_tears_the_hud_down_in_the_base() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return;
    };
    let run_dir = root.join(BASIC_PLAY_RUN);
    assert!(
        run_dir.join("tree.jsonl").exists() && run_dir.join("user-start").exists(),
        "{} has no run {BASIC_PLAY_RUN} with its user-start: nothing would be compared",
        root.display()
    );
    let ClientRun { session, tree, .. } = run_client(
        "basic_play.txt",
        BASIC_PLAY_RUN,
        &run_dir.join("user-start"),
    );
    let cpp_session = lines(&run_dir, "session.jsonl");
    let ours = compare::tree_records(&tree, false, &[]).lines;
    let cpp = compare::tree_records(&lines(&run_dir, "tree.jsonl"), false, &[]).lines;

    // The opening: the status panel, node for node.
    let (port_dump, cpp_dump) = (
        labelled_dump(&session, "opening"),
        labelled_dump(&cpp_session, "opening"),
    );
    let mine = judged_windows(&ours, port_dump, &["HUD_Status"]);
    let theirs = judged_windows(&cpp, cpp_dump, &["HUD_Status"]);
    assert_eq!(theirs.len(), 1, "the C++ opening has the status panel");
    let status_equal = mine.len() == 1 && mine[0].1 == theirs[0].1;
    if !status_equal {
        println!(
            "opening, HUD_Status:\n{}",
            first_differences(
                mine.first().map(|w| w.1.as_slice()).unwrap_or_default(),
                &theirs[0].1,
                20
            )
        );
    }
    println!(
        "opening: HUD_Status {} nodes, equal: {status_equal}",
        theirs[0].1.len()
    );

    // The first base: the roots and their node counts.
    let (port_dump, cpp_dump) = (
        labelled_dump(&session, "first-base"),
        labelled_dump(&cpp_session, "first-base"),
    );
    let all = |lines: &[String], dump| -> Vec<(String, usize)> {
        windows(lines, dump, &[], |_| true)
            .into_iter()
            .map(|(name, nodes)| (name, nodes.len()))
            .collect()
    };
    let mine = all(&ours, port_dump);
    let mut theirs = all(&cpp, cpp_dump);
    // The reference client has walk mode.
    if !game_app::base::walk_mode::ENABLED {
        theirs.retain(|(name, _)| name != "BaseWalkPanel");
    }
    let count = |w: &[(String, usize)]| (w.len(), w.iter().map(|(_, n)| n).sum::<usize>());
    println!(
        "first-base: port {:?} roots and nodes, C++ {:?}",
        count(&mine),
        count(&theirs)
    );
    println!("  port roots: {mine:?}");
    println!("  C++ roots:  {theirs:?}");
    let hud_left: Vec<&String> = mine
        .iter()
        .map(|(name, _)| name)
        .filter(|name| HUD_WINDOWS[1..].contains(&name.as_str()) || name.is_empty())
        .collect();
    assert!(
        hud_left.is_empty(),
        "space-state windows left: {hud_left:?}"
    );
    assert_eq!(mine, theirs, "the first base's roots and their sizes");
    assert!(status_equal, "the opening's status panel is the C++ one's");
}

/// The launch run's name and frame limit.
const LAUNCH_RUN: &str = "launch";
const LAUNCH_MAX_FRAMES: u32 = 1500;

/// The launch run's script: the save loaded from the main menu (as
/// `load_game.txt` loads it), its base dumped, the launch tab (the
/// Cityscape's `RoomControl2`, `IDS_HOTSPOT_LAUNCH`) clicked, then space.
const LAUNCH_SCRIPT: &str = "\
waitscreen menu 1 900
wait 90
click text:LOAD GAME
waitscreen menu 18 300
wait 60
row CharSelDesc 0
click LoadCharacter
waitscreen client 3 900
wait 300
dump base
clickat RoomControl2
waitscreen client 2 1500
wait 200
dump space
quit
";

/// A user folder in `dir` whose newest save (`Launch.fl`) is the login's
/// `Restart.fl` (the new game's ship and equipment) docked at
/// `he01_01_Base` without its story mission, whose base scenes would hold
/// the letterbox: made from the server's own file by a run to the main
/// menu. Returns the folder.
fn launch_user(dir: &Path) -> PathBuf {
    let _ = fs::remove_dir_all(dir);
    let (empty, made) = (dir.join("empty"), dir.join("made"));
    fs::create_dir_all(&empty).expect("an empty user folder");
    let _ = run_client_script(
        "menu.txt",
        "waitscreen menu 1 900\nquit\n",
        "menu",
        &empty,
        Some(&made),
    );
    let accounts = made.join("Accts").join("SinglePlayer");
    let restart = fs::read(accounts.join("Restart.fl")).expect("the login's Restart.fl");
    let mut save = Vec::new();
    for line in restart.split(|&b| b == b'\n') {
        let key = line.split(|&b| b == b'=').next().unwrap_or_default();
        match key.trim_ascii() {
            b"system" => save.extend_from_slice(b"system = he01\nbase = he01_01_Base\n"),
            b"pos" | b"rotate" | b"Mission" => {}
            _ => {
                save.extend_from_slice(line);
                save.push(b'\n');
            }
        }
    }
    fs::write(accounts.join("Launch.fl"), save).expect("the save");
    made
}

/// The abort run's name and frame limit.
const ABORT_RUN: &str = "abort";
const ABORT_MAX_FRAMES: u32 = 2400;

/// The abort run's script: a job from the bar's mission board (as
/// `mission_board.txt` takes it), aborted on the navigation map, then
/// another.
const ABORT_SCRIPT: &str = "\
waitscreen menu 1 900
wait 90
click text:LOAD GAME
waitscreen menu 18 300
wait 60
row CharSelDesc 0
click LoadCharacter
waitscreen client 3 900
wait 300
clickat ButtonControl2
wait 300
clickat RoomControl2
wait 180
clickat MissionVendorSummaryBox0
wait 30
clickat MissionVendorAcceptButton
wait 120
command USER_NAV_MAP
wait 90
dump map-job
clickat NavMapAbortMissionButton
wait 5
dump map-asked
clickat NavMapAbortYesButton
wait 120
dump aborted
command USER_NAV_MAP
wait 90
dump map-none
command USER_CANCEL
wait 60
clickat RoomControl2
wait 180
clickat MissionVendorSummaryBox0
wait 30
clickat MissionVendorAcceptButton
wait 120
command USER_NAV_MAP
wait 90
dump map-again
quit
";

/// PT93: a job taken at the bar's mission board and given up on the
/// navigation map, in the whole client with its server: the map asks, the
/// server fails the mission and drops its route, and the board gives
/// another job.
#[test]
fn a_job_is_aborted_on_the_map_and_another_taken() {
    let dir = std::env::temp_dir().join(format!("outpost-abort-{}", std::process::id()));
    let made = launch_user(&dir);
    let run = run_client_script("abort.txt", ABORT_SCRIPT, ABORT_RUN, &made, None);
    let _ = fs::remove_dir_all(&dir);
    // Whether the abort button and the question's "yes" show in each dump.
    let shown = |label: &str| {
        let head = format!("\"label\":\"{label}\"");
        let dump = run
            .session
            .iter()
            .filter(|l| l.contains("\"rec\":\"dump\""))
            .find(|l| l.contains(&head))
            .and_then(|l| l.split("\"dump\":").nth(1))
            .and_then(|l| l.split(',').next())
            .unwrap_or_else(|| panic!("no dump {label}"));
        let node = format!("{{\"dump\":{dump},");
        [
            "\"name\":\"NavMapAbortMissionButton\"",
            "\"name\":\"NavMapAbortYesButton\"",
        ]
        .map(|name| {
            run.tree
                .iter()
                .any(|l| l.starts_with(&node) && l.contains(name) && l.contains("\"vis\":true"))
        })
    };
    assert_eq!(shown("map-job"), [true, false], "the job");
    assert_eq!(shown("map-asked"), [false, true], "the question");
    assert_eq!(shown("aborted"), [false, false], "the map closed");
    assert_eq!(shown("map-none"), [false, false], "no job");
    assert_eq!(shown("map-again"), [true, false], "another job");
    let taken = run
        .iclient
        .iter()
        .filter(|l| l.contains("SendServerGFMissionVendorAcceptance"))
        .count();
    assert_eq!(taken, 2, "the board's answers");
}

/// The owner's bug of 2026-12-03, "When I leave for space, the screen
/// remains black": a launch from a base with a ship, through the launch
/// script (client state 5, whose sequence fades to black), the mission
/// briefing (8) and space (2). `InitSpaceState`'s `FadeIn(true)` clears
/// the launch script's fade; without it the space frames stayed under a
/// fade of 1, which `DrawFade` draws over the scene and the interface.
///
/// The save is the login's `Restart.fl` (the new game's ship and
/// equipment) docked at `he01_01_Base` without its story mission, whose
/// base scenes would hold the letterbox; it is made in the run's user
/// folder, from the server's own file.
#[test]
fn a_launch_from_a_base_fades_into_space() {
    let dir = std::env::temp_dir().join(format!("outpost-launch-{}", std::process::id()));
    let made = launch_user(&dir);
    let run = run_client_script("launch.txt", LAUNCH_SCRIPT, LAUNCH_RUN, &made, None);
    let _ = fs::remove_dir_all(&dir);

    // The client states the launch went through, in order.
    let entered = |id: u32| {
        let record = format!(r#""rec":"screen","kind":"client","id":{id}}}"#);
        run.session
            .iter()
            .find(|l| l.ends_with(&record))
            .and_then(|l| frame_of(l))
            .unwrap_or_else(|| panic!("no client state {id}: {:#?}", run.session))
    };
    let (script, briefing, space) = (entered(5), entered(8), entered(2));
    assert!(
        script < briefing && briefing <= space,
        "{script} {briefing} {space}"
    );

    // The player's ship is registered and in the world from the entry on
    // (its engine's cruise state, which needs both, is read from then).
    assert!(
        run.cruise.first().is_some_and(|(f, _)| *f > briefing),
        "the player's ship in space: {:?}",
        run.cruise.first()
    );

    // The launch script fades to black; space fades back in.
    let at = |frame: u32| {
        run.frames
            .iter()
            .find(|f| f.frame == frame)
            .unwrap_or_else(|| panic!("frame {frame}"))
    };
    assert_eq!(at(space).fade_after, 1.0, "the launch script's fade");
    let clear = run
        .frames
        .iter()
        .find(|f| f.frame > space && f.fade_after == 0.0)
        .map(|f| f.frame);
    assert!(
        clear.is_some_and(|f| f - space <= 40),
        "space fades in within a second or so: {clear:?}"
    );
    assert!(
        run.frames
            .iter()
            .filter(|f| clear.is_some_and(|c| f.frame >= c))
            .all(|f| f.fade_after == 0.0 && !f.in_base),
        "space stays clear"
    );
}

/// PT97: the player in he01's Badlands with a rock of the asteroid field
/// 300 ahead shoots it (`asteroid_shot.txt`, the run ast1). The rocks of the
/// cubes about the ship are the client's objects, the bolts end on the rock
/// and their splashes show there.
#[test]
fn a_shot_at_a_fields_rock_shows_on_it() {
    let dir = std::env::temp_dir().join(format!("outpost-rock-{}", std::process::id()));
    let made = launch_user(&dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let docked = fs::read(&save).expect("the save");
    let mut in_space = Vec::new();
    for line in docked.split_inclusive(|&b| b == b'\n') {
        if line.starts_with(b"base =") {
            in_space.extend_from_slice(b"pos = -7550.8,-59,63482\nrotate = 0,0,0\n");
        } else {
            in_space.extend_from_slice(line);
        }
    }
    fs::write(&save, in_space).expect("the save in space");
    // At the owner's options: without them the weapons' impacts are below
    // the effects' performance limit (`GENERIC_EFFECT_PERF`).
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/game-app/tests/fixtures/owner_perf_options.ini"),
        made.join(game_app::perf_options::FILE_NAME),
    )
    .expect("the options");
    let run = run_client("asteroid_shot.txt", "rock", &made);
    let _ = fs::remove_dir_all(&dir);
    let failed: Vec<_> = run
        .session
        .iter()
        .filter(|l| l.contains("\"rec\":\"script\"") && !l.contains("\"ok\":true"))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
    // The script's end looks at the field through the turret view.
    let turret = game_app::space_camera::SpaceCameraMode::Turret;
    assert!(
        matches!(
            run.views.last(),
            Some((_, (Some(mode), true))) if *mode == turret
        ),
        "{:?}",
        run.views
    );
    println!("{:?} {:?}", run.field_rocks, run.rock_effects);
    // The first space frame has the rocks of the cubes the server filled.
    let entered = run
        .session
        .iter()
        .find(|l| l.ends_with(r#""rec":"screen","kind":"client","id":2}"#))
        .and_then(|l| frame_of(l))
        .expect("space");
    // The HUD has the ship from the entry on, so the first interface
    // update lays the maneuver bar out (four buttons), and its frame's
    // moving gloss starts there.
    assert_eq!(
        run.maneuver_bar.first(),
        Some(&(entered + 1, (true, 4))),
        "{:?}",
        run.maneuver_bar
    );
    let rocks: Vec<_> = run.field_rocks.iter().filter(|(_, n)| *n > 0).collect();
    assert!(
        rocks.first().is_some_and(|(f, _)| *f <= entered + 2),
        "{entered}: {rocks:?}"
    );
    let fired = run
        .effects
        .iter()
        .find(|l| l.contains(r#""rec":"fire""#))
        .and_then(|l| frame_of(l))
        .expect("the shot");
    let (hit, _) = run
        .rock_effects
        .iter()
        .find(|(_, n)| *n > 0)
        .expect("a splash on a rock");
    assert!(
        (fired + 5..fired + 20).contains(hit),
        "300 m of flight: fired {fired}, hit {hit}"
    );
    // PT286: the field's mines and its drifting rocks load their
    // explosions as the client makes them, long before one explodes, in
    // the C++ client's order (run 51535063532).
    let loaded = |file: &str| {
        run.effects
            .iter()
            .filter(|l| l.contains(r#""rec":"aleload""#))
            .enumerate()
            .find(|(_, l)| l.contains(file))
            .and_then(|(at, l)| Some((at, frame_of(l)?)))
            .unwrap_or_else(|| panic!("{file} is not loaded"))
    };
    let (mine, met) = loaded("gf_explosion_mine01.ale");
    let (rock, drifting) = loaded("gf_blsmallasteroidexplode.ale");
    assert!(met <= entered + 2, "{entered}: {met}");
    assert_eq!((rock, drifting), (mine + 1, met));
    // PT102: each drifting rock about the ship trails its dust, on it in
    // every frame (the C++ client's 18 at f220, run 51124733715).
    println!("{:?}", run.rock_dust);
    assert!(
        run.rock_dust.iter().any(|(_, (made, _))| *made == 18),
        "{:?}",
        run.rock_dust
    );
    assert!(
        run.rock_dust.iter().all(|(_, (made, on))| made == on),
        "{:?}",
        run.rock_dust
    );
}

/// [`LAUNCH_SCRIPT`] with the player's ship destroyed in space
/// ([`KILL_PLAYER_AFTER`]): the frames of the death camera, then the log.
const DEATH_SCRIPT: &str = "\
waitscreen menu 1 900
wait 90
click text:LOAD GAME
waitscreen menu 18 300
wait 60
row CharSelDesc 0
click LoadCharacter
waitscreen client 3 900
wait 300
clickat RoomControl2
waitscreen client 2 1500
wait 480
dump dead
quit
";

thread_local! {
    /// The server frames with the player's ship in space after which
    /// [`KillingSession`] destroys it; `None` leaves it alone.
    static KILL_PLAYER_AFTER: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// The server frames with the player docked after which
    /// [`KillingSession`] sends the player's collision groups again; the
    /// server's frame after their delivery then begins with a `rand` draw
    /// of this file's. `None` sends nothing.
    static SEND_GROUPS_AFTER: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// The server frames until that draw, 0 for none.
    static MARK_FRAME_IN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The server frames with the player's ship in space after which
    /// [`KillingSession`] lands an NPC's ship ([`land_a_ship`]), and
    /// whether at the docking ring or without a dock.
    static LAND_SHIP_AFTER: std::cell::Cell<Option<(u32, bool)>> = const { std::cell::Cell::new(None) };
    /// The gate that ship docks with instead, to jump (PT257).
    static JUMP_GATE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
    /// The mission's name of that ship; empty for the one nearest to it.
    static JUMPER: std::cell::Cell<&'static str> = const { std::cell::Cell::new("") };
    /// The server frames that ship was in the server's world after that.
    static JUMPED_STAYS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The server frames after that landing until the player's ship lands
    /// too, and whether at the ring; `None` leaves it in space.
    static LAND_PLAYER_AFTER: std::cell::Cell<Option<(u32, bool)>> = const { std::cell::Cell::new(None) };
    /// The server frames with the player's ship in space after which
    /// [`KillingSession`] sends a missile after it ([`send_a_missile`]).
    static MISSILE_AFTER: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// Whether the player's dropper is switched on then.
    static DROPPER_ON: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    /// From then on, in every server frame: whether the missile flies, the
    /// counter-measures in space and the ones in the player's hold.
    static COUNTER_MEASURES: std::cell::RefCell<Vec<(bool, usize, u32)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    /// The id of the ship [`land_a_ship`] landed, 0 before.
    static LANDED_SHIP: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// The local server, which destroys the player's ship as damage does
/// (`GameObject::destroy(1, killer)`) when [`KILL_PLAYER_AFTER`] runs out.
struct KillingSession(outpost_frontier::local_server::LocalSession);

impl Session for KillingSession {
    fn world(&mut self) -> &mut game_sim::object::World {
        self.0.world()
    }
    fn world_ref(&self) -> &game_sim::object::World {
        self.0.world_ref()
    }
    fn update(&mut self) {
        self.0.update();
        send_groups(&mut self.0);
        land_a_ship(&mut self.0);
        send_a_missile(&mut self.0);
        let Some(left) = KILL_PLAYER_AFTER.get() else {
            return;
        };
        let mut cx = self.0.host().cx();
        let id = cx.logic.players.get(1).map_or(0, |p| p.ship_object_id);
        let Some(ship) = (id != 0).then(|| cx.world.find(id)).flatten() else {
            return;
        };
        if left > 0 {
            KILL_PLAYER_AFTER.set(Some(left - 1));
            return;
        }
        KILL_PLAYER_AFTER.set(None);
        game_logic::world::destroy_object(&mut cx, ship, 1, id);
    }
    fn elapse_time(&mut self, dt: f32) {
        if let left @ 1.. = MARK_FRAME_IN.get() {
            MARK_FRAME_IN.set(left - 1);
            if left == 1 {
                let _ = self.0.world().rng().rand();
            }
        }
        self.0.elapse_time(dt);
    }
    fn single_player(&self) -> bool {
        self.0.single_player()
    }
    fn serve_world_requests(&mut self) {
        self.0.serve_world_requests();
    }
    fn set_single_precision(&mut self, single: bool) {
        self.0.set_single_precision(single);
    }
    fn start_mission_trace(&mut self) {
        self.0.start_mission_trace();
    }
    fn take_mission_trace(&mut self, frame: u32) -> Vec<String> {
        self.0.take_mission_trace(frame)
    }
    fn start_affect_trace(&mut self) {
        self.0.start_affect_trace();
    }
    fn take_affect_trace(&mut self) -> Vec<game_app::oracle::trace::Trace> {
        self.0.take_affect_trace()
    }
    fn oracle_destroy_label(&mut self, label: &str) -> i32 {
        self.0.oracle_destroy_label(label)
    }
}

/// [`MISSILE_AFTER`]'s step, in the server's pump: a missile of an NPC's
/// ship 800 m behind the player's ship, locked on it. From then on the
/// counter-measures are counted.
fn send_a_missile(session: &mut outpost_frontier::local_server::LocalSession) {
    use game_sim::equip::{EquipKind, SUBOBJ_ID_NONE, types};
    use game_sim::object::ObjectKind;
    let started = COUNTER_MEASURES.with(|c| !c.borrow().is_empty());
    let left = MISSILE_AFTER.get();
    if left.is_none() && !started {
        return;
    }
    let mut cx = session.host().cx();
    let id = cx.logic.players.get(1).map_or(0, |p| p.ship_object_id);
    let Some(ship) = (id != 0).then(|| cx.world.find(id)).flatten() else {
        return;
    };
    let he01 = neuron_core::id::create_id(std::env::var("Z_SYS").unwrap_or("he01".into()).as_bytes());
    if let Some(left) = left {
        MISSILE_AFTER.set(left.checked_sub(1));
        if left > 0 {
            return;
        }
        let object = cx.world.get_mut(ship).expect("the ship");
        let at = object.engine.position;
        // The player has the dropper switched on in the weapons list or not.
        let eq = object.equipped.as_deref_mut().expect("equipment");
        let slot = eq.equipment.find_first(types::CM_DROPPER);
        let dropper = eq.equipment.get_mut(slot.expect("the dropper"));
        dropper
            .expect("the dropper")
            .activate_base(DROPPER_ON.get());
        let mut place = at;
        place.z += 4000.0;
        let spawn = game_sim::object::world::ShipSpawn::new(
            neuron_core::id::create_id(b"he_fighter"),
            neuron_core::id::create_id(b"li_p_he_fighter_loadout01"),
            place,
            neuron_core::math::Matrix::IDENTITY,
        );
        let shooter = cx.world.spawn_ship(he01, &spawn).expect("the shooter");
        let owner = cx.world.get(shooter).expect("the shooter").simple.id;
        place.z = at.z + 800.0;
        let launch = game_logic::equip_fire::GuidedLaunch {
            spawn: game_sim::object::world::ProjectileSpawn {
                archetype: neuron_core::id::create_id(b"missile01_mark01_ammo"),
                owner,
                position: place,
                orientation: neuron_core::math::Matrix::IDENTITY,
                velocity: neuron_core::math::Vector::ZERO,
                target: None,
                angular_velocity: neuron_core::math::Vector::ZERO,
            },
            equip: SUBOBJ_ID_NONE,
            target_id: id,
            target_sub: 0,
        };
        game_logic::equip_fire::create_guided(&mut cx, he01, &launch).expect("the missile");
    }
    let of = |kind: ObjectKind| {
        let objects = cx.world.objects_in(he01).into_iter();
        objects
            .filter_map(|h| cx.world.get(h))
            .filter(|o| !o.dead && o.kind == kind)
            .count()
    };
    let ammo = neuron_core::id::create_id(b"ge_s_cm_01_ammo");
    let eq = cx.world.get(ship).and_then(|o| o.equipped.as_deref());
    let held = eq.map_or(0, |eq| {
        eq.equipment
            .traverse(types::CARGO, false)
            .into_iter()
            .filter_map(|s| eq.equipment.get(s))
            .filter(|e| e.arch_id == ammo)
            .map(|e| match &e.kind {
                EquipKind::Cargo(c) => c.count,
                _ => 0,
            })
            .sum()
    });
    let now = (
        of(ObjectKind::Guided) > 0,
        of(ObjectKind::CounterMeasure),
        held,
    );
    COUNTER_MEASURES.with(|c| c.borrow_mut().push(now));
}

/// [`LAND_SHIP_AFTER`]'s step, in the server's pump: the NPC's ship nearest
/// to Manhattan's docking ring, put 300 m before it at rest, joins the
/// system's dock queue as one that lands there.
fn land_a_ship(session: &mut outpost_frontier::local_server::LocalSession) {
    let (landed, player) = (LANDED_SHIP.get() != 0, LAND_PLAYER_AFTER.get());
    if landed && JUMP_GATE.get().is_some() {
        let world = session.host().cx().world;
        let stays = u32::from(world.find(LANDED_SHIP.get()).is_some());
        JUMPED_STAYS.set(JUMPED_STAYS.get() + stays);
    }
    let own_turn = player.filter(|_| landed);
    let Some((left, at_ring)) = own_turn.or(LAND_SHIP_AFTER.get()) else {
        return;
    };
    let mut cx = session.host().cx();
    let own = cx.logic.players.get(1).map_or(0, |p| p.ship_object_id);
    let gate = JUMP_GATE.get();
    let ring = gate.unwrap_or("Dock_Ring_he01_01");
    let ring = cx.world.find(neuron_core::id::create_id(ring.as_bytes()));
    let (Some(own_ship), Some(ring)) = ((own != 0).then(|| cx.world.find(own)).flatten(), ring)
    else {
        return;
    };
    let he01 = neuron_core::id::create_id(std::env::var("Z_SYS").unwrap_or("he01".into()).as_bytes());
    let base = cx.world.get(ring).and_then(|o| o.as_equipped());
    let base = base.expect("the ring's equipment").docking_point_base;
    let cell = if landed {
        &LAND_PLAYER_AFTER
    } else {
        &LAND_SHIP_AFTER
    };
    cell.set(left.checked_sub(1).map(|left| (left, at_ring)));
    if left > 0 {
        return;
    }
    let dock = at_ring.then_some(ring);
    if landed {
        game_logic::world::queue_dock(&mut cx, he01, Some(own_ship), dock, base, true);
        return;
    }
    let to = cx.world.get(ring).expect("the ring").engine.position;
    let far = |p: neuron_core::math::Vector| (p.x - to.x).hypot(p.y - to.y).hypot(p.z - to.z);
    let ship = cx
        .world
        .objects_in(he01)
        .into_iter()
        .filter_map(|h| {
            let o = cx.world.get(h)?;
            let npc = o.as_ship().is_some() && !o.dead && o.simple.owner_player == 0;
            npc.then_some((h, far(o.engine.position), o.simple.id))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let (mut ship, _, mut id) = ship.expect("an NPC's ship in he01");
    if let who @ [_, ..] = JUMPER.get().as_bytes() {
        let ships = &cx.logic.content.state.npc_ships;
        let named = ships.values().find(|n| n.nickname.starts_with(who));
        id = named.expect("the mission's ship").base.ship;
        ship = cx.world.find(id).expect("the mission's ship");
    }
    let (_, port, facing) = cx.world.launch_pos(ring, 0);
    let m = facing.m;
    let before = neuron_core::math::Vector::new(
        port.x - 300.0 * m[0][2],
        port.y - 300.0 * m[1][2],
        port.z - 300.0 * m[2][2],
    );
    cx.world
        .beam_object(ship, before, neuron_core::math::Matrix::IDENTITY);
    // The player has it as the target.
    if let Some(own) = cx.world.find(own) {
        let sub = game_app::player_target::SUBOBJ_ID_NONE;
        let _ = game_app::player_target::set_target(cx.world, own, Some(ship), sub);
    }
    if gate.is_some() {
        game_logic::dock::complete_dock(&mut cx, he01, ship, ring);
    } else {
        game_logic::world::queue_dock(&mut cx, he01, Some(ship), dock, base, true);
    }
    LANDED_SHIP.set(id);
}

/// [`SEND_GROUPS_AFTER`]'s step, in the server's pump.
fn send_groups(session: &mut outpost_frontier::local_server::LocalSession) {
    let Some(left) = SEND_GROUPS_AFTER.get() else {
        return;
    };
    let mut cx = session.host().cx();
    let Some(groups) = cx
        .logic
        .players
        .get(1)
        .filter(|p| p.current_base != 0)
        .map(|p| p.collision_groups.clone())
    else {
        return;
    };
    if left > 0 {
        SEND_GROUPS_AFTER.set(Some(left - 1));
        return;
    }
    SEND_GROUPS_AFTER.set(None);
    game_logic::player::set_collision_groups(&mut cx, 1, &groups);
    // This frame's own comes first, then the one after the delivery.
    MARK_FRAME_IN.set(2);
}

/// D1430: a delivery that builds the player's ship on its pad again
/// (`SendServerSetCollisionGroups`, `RebuildModel`) makes the flashlights'
/// draws of the shared `rand` in the delivery, before the server's frame
/// of the same local-server tick draws.
#[test]
fn a_delivered_rebuild_draws_before_the_servers_frame() {
    let dir = std::env::temp_dir().join(format!("outpost-rebuild-{}", std::process::id()));
    let made = launch_user(&dir);
    // `ship_loadouts`, which adds the flashlights, is an option.
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/game-app/tests/fixtures/owner_perf_options.ini"),
        made.join(game_app::perf_options::FILE_NAME),
    )
    .expect("the owner's options");
    SEND_GROUPS_AFTER.set(Some(200));
    neuron_core::rng::log_draws(true);
    let run = run_client_script("launch.txt", LAUNCH_SCRIPT, LAUNCH_RUN, &made, None);
    neuron_core::rng::log_draws(false);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(SEND_GROUPS_AFTER.get(), None, "the groups were sent");
    let mark = run
        .rand
        .iter()
        .position(|l| l.contains("hud_flight.rs"))
        .expect("the server's frame after the delivery");
    let frame = frame_of(&run.rand[mark]).expect("its frame");
    let lights: Vec<usize> = run
        .rand
        .iter()
        .enumerate()
        .filter(|(_, l)| frame_of(l) == Some(frame) && l.contains("equip_visuals.rs"))
        .map(|(i, _)| i)
        .collect();
    assert!(!lights.is_empty(), "the ship's flashlights draw again");
    assert!(lights.iter().all(|i| *i < mark), "{lights:?} before {mark}");
}

/// PT85, the player's own death: the server destroys the player's ship in
/// space. The client reports a zero hull, the death camera takes over from
/// the chase camera, the ship explodes and leaves the client's records, and
/// when the camera's 1.5 s are over the mission log opens with "You are
/// dead." and its Load Autosave, once.
#[test]
fn the_players_death_ends_in_the_mission_log() {
    use game_app::space_camera::SpaceCameraMode;
    let dir = std::env::temp_dir().join(format!("outpost-death-{}", std::process::id()));
    let made = launch_user(&dir);
    KILL_PLAYER_AFTER.set(Some(300));
    neuron_core::rng::log_draws(true);
    let run = run_client_script("death.txt", DEATH_SCRIPT, LAUNCH_RUN, &made, None);
    neuron_core::rng::log_draws(false);
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(KILL_PLAYER_AFTER.get(), None, "the ship was destroyed");

    // The death camera from the chase camera, and the ship gone when its
    // explosion has shattered it, at once or within the explosion's random
    // lifetime.
    println!("views: {:?}; log: {:?}", run.views, run.story_log);
    let first = |view: SpaceView| run.views.iter().find(|(_, v)| *v == view).map(|(f, _)| *f);
    let gone = first((Some(SpaceCameraMode::Death), false)).expect("the ship goes");
    let armed = first((Some(SpaceCameraMode::Death), true)).unwrap_or(gone);
    let chase = first((Some(SpaceCameraMode::ThirdPerson), true)).expect("the chase camera");
    assert!(chase < armed, "{chase} to {armed}");
    assert!(gone - armed <= 30, "the ship goes: {armed} to {gone}");
    assert_eq!(
        run.iclient
            .iter()
            .filter(|l| frame_of(l) == Some(armed)
                && l.contains("SendServerDestroyObject")
                && l.ends_with("00000001000000\"}}"))
            .count(),
        1,
        "one death of type 1"
    );

    // The camera shakes from the frame of the death on: two draws in each
    // of 46 frames, as in the C++ (y-e1).
    let shakes: Vec<u32> = run
        .rand
        .iter()
        .filter(|l| l.contains("space_camera_death.rs"))
        .filter_map(|l| frame_of(l))
        .collect();
    let pairs: Vec<u32> = (armed..armed + 46).flat_map(|f| [f, f]).collect();
    assert_eq!(shakes, pairs, "the death camera's shake");

    // The camera's 1.5 s, then the log's one new entry (0x723, "You are
    // dead.") on the open mission log with its three buttons.
    let dead: Vec<_> = run
        .story_log
        .iter()
        .filter(|(_, newest)| *newest == 0x723)
        .collect();
    let [(opened, _)] = dead[..] else {
        panic!("the log: {:?}", run.story_log);
    };
    assert_eq!(
        opened - armed,
        45,
        "the log in the frame the camera is finished, as in the C++ (x-e1)"
    );
    // The open log pauses the game's sounds, and resumes them as the exit
    // takes it down.
    let frames = |method: &str| -> Vec<_> {
        let method = format!(r#""m":"{method}""#);
        run.audio
            .iter()
            .filter(|l| l.contains(&method))
            .filter_map(|l| frame_of(l))
            .filter(|f| f >= opened)
            .collect()
    };
    println!(
        "pauses {:?} {:?}",
        frames("PauseAllClientSounds"),
        frames("ResumePausedClientSounds")
    );
    assert_eq!(frames("PauseAllClientSounds"), [opened + 17]);
    assert_eq!(frames("ResumePausedClientSounds").len(), 1);
    for name in ["LoadAutosaveButton", "LoadSavegameButton", "MainMenuButton"] {
        let name = format!(r#""name":"{name}""#);
        assert!(
            run.tree
                .iter()
                .any(|l| l.contains(&name) && l.contains(r#""vis":true"#)),
            "{name} shows"
        );
    }
}

/// The flight with a missile after the player's ship, whose dropper is `on`.
fn chased_by_a_missile(name: &str, on: bool) -> Vec<(bool, usize, u32)> {
    let dir = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
    let made = launch_user(&dir);
    MISSILE_AFTER.set(Some(300));
    DROPPER_ON.set(on);
    let _ = run_client_script(
        &format!("{name}.txt"),
        DEATH_SCRIPT,
        LAUNCH_RUN,
        &made,
        None,
    );
    let _ = fs::remove_dir_all(&dir);
    COUNTER_MEASURES.with(std::cell::RefCell::take)
}

/// `FCliCmDropperFx::notify(Event_0x19)` (PT181): a missile that comes at
/// the player's ship makes its counter-measure dropper fire by itself, in
/// the whole client with its server, and only while it comes. A dropper
/// that is switched off in the weapons list stays still.
#[test]
fn a_missile_makes_the_players_dropper_fire() {
    let seen = chased_by_a_missile("dropper", true);
    println!("{seen:?}");
    let (flies, dropped, held) = seen[0];
    assert!(flies && dropped == 0 && held > 0, "{:?}", seen[0]);
    let first = seen.iter().position(|s| s.1 > 0).expect("one was dropped");
    assert!(seen[first].0, "while the missile flew");
    assert_eq!(seen[first].2, held - 1);
    // One in each of the dropper's refire times (0.25 s) at most.
    let gone = seen.iter().position(|s| !s.0).unwrap_or(seen.len() - 1);
    let last = seen.last().expect("the last frame").2;
    assert!(held - last <= 2 + gone as u32 / 7, "{held} to {last}");
    let after = (gone + 3).min(seen.len() - 1);
    assert_eq!(seen[after].2, last, "none once the missile is gone");

    let seen = chased_by_a_missile("dropper-off", false);
    assert!(seen[0].0 && seen.iter().all(|s| (s.1, s.2) == (0, held)));
}

/// `Intro1_Base`'s start room (Cityscape, `intro1_cityscape.ini`), which
/// every C++ run notes at frame 0 (D1107).
const INTRO_ROOM: u32 = 3_060_605_825;

/// The frame the C++ client's `NEW GAME` enters space in (`hud_comm.txt`,
/// `single_player.txt`): its first draws since frame 0.
const NEW_GAME_FRAME: u32 = 118;

/// Every C++ run's `audio.jsonl` at frame 0 (client-oracle run
/// 46739016629: a, w, bp1, s1, l1, m01a and the others): the intro base's
/// room audio, `music_omega_space` without an ambient.
const INTRO_AUDIO: [&str; 5] = [
    r#"{"frame":0,"rec":"locaudio","loc":3060605825,"keep":false}"#,
    r#"{"frame":0,"rec":"snd","seq":1,"m":"SetClientBackgroundMusic","a":[2878922565,1,"bf800000"],"r":false}"#,
    r#"{"frame":0,"rec":"snd","seq":2,"m":"SetClientBackgroundAmbient","a":[0,1,"bf800000"],"r":false}"#,
    r#"{"frame":0,"rec":"snd","seq":3,"m":"SnapClientAudioFade","a":["c2c00000"],"r":null}"#,
    r#"{"frame":0,"rec":"snd","seq":4,"m":"SetClientAudioFade","a":["00000000","40400000"],"r":null}"#,
];

/// A record's frame.
fn frame_of(line: &str) -> Option<u32> {
    let rest = line.strip_prefix("{\"frame\":")?;
    rest[..rest.find(',')?].parse().ok()
}

/// The intro base (D1107): `IntroFocus::Init` enters `Intro1_Base` at its
/// start room without the server, as the C++ client does in every run
/// (the room's screen and audio at frame 0, the room in the menu's dump
/// heads, no navigation bar left, no `rand` drawn: frame 0's six draws
/// are the server's, as in the C++ runs, and the menu frames draw none),
/// and `NEW GAME` leaves it (the base left and the controller's server
/// calls back). The menu frames tick and draw its scene (A3) and write no
/// audio or layout record. Run from an empty user folder; with the
/// client-oracle output the menu frames' session records and the main
/// menu's tree are run c1's (`hud_comm.txt`).
#[test]
fn the_intro_enters_its_base_without_the_server_and_new_game_leaves_it() {
    let empty = std::env::temp_dir().join(format!("outpost-intro-base-{}", std::process::id()));
    let _ = fs::remove_dir_all(&empty);
    fs::create_dir_all(&empty).expect("an empty user folder");
    neuron_core::rng::log_draws(true);
    let run = run_client("hud_comm.txt", "intro-base", &empty);
    neuron_core::rng::log_draws(false);
    let _ = fs::remove_dir_all(&empty);

    let at = |lines: &[String], frame: u32| -> Vec<String> {
        lines
            .iter()
            .filter(|l| frame_of(l) == Some(frame))
            .cloned()
            .collect()
    };
    let screens: Vec<String> = at(&run.session, 0)
        .into_iter()
        .filter(|l| l.contains("\"rec\":\"screen\""))
        .collect();
    assert_eq!(
        screens,
        [
            r#"{"frame":0,"rec":"screen","kind":"client","id":6}"#.to_owned(),
            format!(r#"{{"frame":0,"rec":"screen","kind":"room","id":{INTRO_ROOM}}}"#),
        ]
    );
    let head = run
        .tree
        .iter()
        .find(|l| l.contains("\"rec\":\"dump\"") && l.contains("\"label\":\"main-menu\""))
        .expect("the main menu's dump");
    assert!(head.contains(&format!("\"room\":{INTRO_ROOM},")), "{head}");
    assert!(
        !run.tree.iter().any(|l| l.contains("\"class\":\"NavBar\"")),
        "NavBarDestroy left no navigation bar"
    );
    assert_eq!(at(&run.audio, 0), INTRO_AUDIO);

    // The CRT's draws (`CrtRand`'s log): frame 0's are the server's six,
    // the menu frames' none.
    let first = at(&run.rand, 0);
    assert_eq!(first.len(), 6, "{first:#?}");
    assert!(
        first.iter().all(|l| l.contains("neuron-server")),
        "{first:#?}"
    );
    let menu: Vec<&String> = run
        .rand
        .iter()
        .filter(|l| frame_of(l).is_some_and(|f| (1..NEW_GAME_FRAME).contains(&f)))
        .collect();
    assert!(menu.is_empty(), "{menu:#?}");

    // No server call: frame 0's IClient lines are the fresh folder's
    // login, as in the C++ client's run w.
    let methods: Vec<String> = at(&run.iclient, 0)
        .iter()
        .map(|l| field(l, "m").trim_matches('"').to_owned())
        .collect();
    assert_eq!(
        methods,
        [
            "Startup",
            "Startup",
            "OnConnect",
            "SendServerLoginResponse",
            "SendServerLoginResponse",
            "SendServerCharacterInfo"
        ]
    );

    // NEW GAME left the base (`LeaveIntroBase`).
    assert_eq!(run.base, 0);
    assert!(!run.no_server_notify);
    // The Gf script manager's `USER_CANCEL`: registered by the entry
    // (`RegisterEvents`) from the first frame, unregistered by the leave's
    // `Shutdown` before NEW GAME's space.
    let registered = &run.script_events;
    assert_eq!(registered.first(), Some(&1), "{registered:?}");
    let last = *registered.last().expect("registered");
    assert_eq!(registered.len(), usize::try_from(last).expect("frame"));
    assert!(last < NEW_GAME_FRAME, "{last}");

    // The menu frames write no audio or layout records, as the C++
    // client's (its first audio after frame 0 is at 119 or later in every
    // run; its layout records are frame 0's and the base's), but for both
    // clients' click and sequence trace (`is_trace`).
    let in_menu = |l: &&String| frame_of(l).is_some_and(|f| (1..NEW_GAME_FRAME).contains(&f));
    let audio: Vec<&String> = run.audio.iter().filter(in_menu).collect();
    assert!(audio.is_empty(), "{audio:#?}");
    let layout: Vec<&String> = run
        .layout
        .iter()
        .filter(in_menu)
        .filter(|l| !is_trace(l))
        .collect();
    assert!(layout.is_empty(), "{layout:#?}");

    // The intro scene's tick and draw (D1107, `menu_enter_state.cpp`): a
    // frame that entered a state neither ticks nor is drawn; every other
    // menu frame ticks the room scene and draws the room's objects (its
    // ambient script's props) through its camera before the interface.
    // The fade from black shows the ticks: `SetFadeImmediate` makes the
    // first `UpdateFade` a zero step, which frame 2 takes because frame 1,
    // entering the main menu, does not tick; then it falls each frame.
    let menu: Vec<FrameSeen> = run
        .frames
        .iter()
        .copied()
        .filter(|f| (1..NEW_GAME_FRAME).contains(&f.frame))
        .collect();
    assert_eq!(menu.len(), NEW_GAME_FRAME as usize - 1);
    assert!(menu[0].entered, "frame 1 enters the main menu");
    assert_eq!(menu[0].fade_after, 1.0, "frame 1 does not tick");
    assert!(!menu[1].entered);
    assert_eq!(
        menu[1].fade_after, 1.0,
        "frame 2's tick takes the zero step"
    );
    assert!(menu[2].fade_after < 1.0, "frame 3's tick fades");
    assert_eq!(menu.last().map(|f| f.fade_after), Some(0.0));
    for f in menu.iter().filter(|f| f.entered) {
        assert_eq!(f.fade_after, f.fade_before, "{f:?}");
    }
    let drawn: Vec<&FrameSeen> = menu.iter().filter(|f| !f.entered).collect();
    assert!(drawn.len() > 100, "{}", drawn.len());
    for f in &drawn {
        assert!(f.room_camera, "{f:?}");
        assert!(f.room_objects > 0, "{f:?}");
        assert!(f.fade_after <= f.fade_before, "{f:?}");
    }
    // Every menu frame, entering or not, sets the audio mode and ticks the
    // sound mixer in its update (`menu_enter_state.cpp:864-865`, A4); with
    // CI's intro configuration the logo's name is empty, so no frame draws
    // it (`Image::Draw` without a big image, D1108).
    for f in &menu {
        assert!(f.sounds_ticked && f.logo_tiles == 0, "{f:?}");
        assert_eq!(f.audio_mode, 3, "{f:?}");
    }
    // In space the active camera's sound mode replaces it each frame
    // (`space_state.cpp:1099`): 1 under the opening's script camera.
    let space: Vec<i32> = run
        .frames
        .iter()
        .filter(|f| f.frame > NEW_GAME_FRAME + 1)
        .map(|f| f.audio_mode)
        .collect();
    println!("audio modes after New Game: {:?}", {
        let mut m = space.clone();
        m.dedup();
        m
    });
    assert!(!space.is_empty() && space.iter().all(|&m| m == 1 || m == 2));

    // Against the C++ run of the same script (c1, `hud_comm.txt`), when
    // the client-oracle output is there: the menu frames' session records,
    // and the main menu's tree.
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; the C++ run was not compared");
        return;
    };
    let run_dir = root.join("c1");
    let menu_records = |lines: &[String]| -> Vec<String> {
        compare::session_records(lines)
            .lines
            .into_iter()
            .filter(|l| frame_of(l).is_some_and(|f| (1..NEW_GAME_FRAME).contains(&f)))
            .collect()
    };
    let cpp_session = lines(&run_dir, "session.jsonl");
    let cpp_menu = menu_records(&cpp_session);
    println!("c1: {} menu session records", cpp_menu.len());
    assert!(!cpp_menu.is_empty());
    assert_eq!(menu_records(&run.session), cpp_menu);
    let main_menu = labelled_dump(&cpp_session, "main-menu");
    let tree_of = |lines: &[String]| -> Vec<String> {
        compare::tree_records(lines, false, &[])
            .lines
            .into_iter()
            .filter(|l| dump_of(l) == Some(main_menu))
            .collect()
    };
    let cpp_tree = tree_of(&lines(&run_dir, "tree.jsonl"));
    println!("c1: {} main-menu tree records", cpp_tree.len());
    assert!(!cpp_tree.is_empty());
    assert_eq!(tree_of(&run.tree), cpp_tree);
}

/// The frame the C++ client's Load Game loads the save in
/// (`load_game.txt`, run l1): its states 12 and 20 and the base's state 3.
const LOAD_FRAME: u32 = 191;

/// The intro scene through the Load Game page (D1107): `load_game.txt`
/// from run s2's user folder, as run l1 loads it. The menu frames before
/// the load (the main menu, then the Load Game page from frame 118) tick
/// and draw the intro's room on every frame that enters no state until the
/// page's load request leaves the base (`LeaveIntroBase`), then draw no
/// room; they draw no `rand` and write no audio or layout record, as the
/// C++ client's, and their session records are run l1's.
#[test]
fn the_intro_scene_runs_behind_the_load_game_page() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return;
    };
    let (user, run_dir) = (root.join("s2").join("user"), root.join("l1"));
    assert!(user.exists(), "{} has no run s2", root.display());
    neuron_core::rng::log_draws(true);
    let run = run_client("load_game.txt", "intro-load", &user);
    neuron_core::rng::log_draws(false);

    let before_load = |l: &&String| frame_of(l).is_some_and(|f| (1..LOAD_FRAME).contains(&f));
    for (name, lines) in [
        ("rand", &run.rand),
        ("audio", &run.audio),
        ("layout", &run.layout),
    ] {
        let menu: Vec<&String> = lines
            .iter()
            .filter(before_load)
            .filter(|l| !is_trace(l))
            .collect();
        assert!(menu.is_empty(), "{name}: {menu:#?}");
    }
    for name in ["rand.jsonl", "audio.jsonl"] {
        let cpp = lines(&run_dir, name);
        assert!(!cpp.iter().any(|l| before_load(&l)), "C++ {name}");
    }
    let menu_records = |lines: &[String]| -> Vec<String> {
        compare::session_records(lines)
            .lines
            .into_iter()
            .filter(|l| frame_of(l).is_some_and(|f| (1..LOAD_FRAME).contains(&f)))
            .collect()
    };
    let cpp = menu_records(&lines(&run_dir, "session.jsonl"));
    println!("l1: {} session records before the load", cpp.len());
    assert!(!cpp.is_empty());
    assert_eq!(menu_records(&run.session), cpp);

    let menu: Vec<FrameSeen> = run
        .frames
        .iter()
        .copied()
        .filter(|f| (1..LOAD_FRAME).contains(&f.frame))
        .collect();
    assert_eq!(menu.len(), LOAD_FRAME as usize - 1);
    let entered: Vec<u32> = menu.iter().filter(|f| f.entered).map(|f| f.frame).collect();
    println!("frames that entered a state: {entered:?}");
    assert!(entered.contains(&1) && entered.contains(&NEW_GAME_FRAME));
    let left = menu
        .iter()
        .position(|f| !f.in_base)
        .expect("the load request leaves the base");
    println!("the base is left in frame {}", menu[left].frame);
    assert!(menu[left].frame > NEW_GAME_FRAME);
    for f in menu[..left].iter().filter(|f| !f.entered) {
        assert!(f.room_camera && f.room_objects > 0, "{f:?}");
    }
    for f in &menu[left..] {
        assert!(!f.in_base && !f.room_camera && f.room_objects == 0, "{f:?}");
    }
}

/// The comm run's judged windows: the receiver's (nameless), and the
/// waypoint, the damage indicator and the cruise progress, which the C++
/// client hides in the opening (the script camera's switch leaves the
/// software cursor undrawn, `SwitchSpaceCameraMode`; the waypoint and the
/// damage indicator inactive and hidden, the cruise progress inactive and
/// shown). The status panel differs and is reported, not judged.
///
/// What the receiver's equality shows is limited: the C++ client plays the
/// first comm without a portrait, its letterbox being up under the space
/// script (no `CommText`).
const COMM_WINDOWS: &[&str] = &[
    "",
    "HUD_Waypoint",
    "HUD_DamageIndicator",
    "HUD_CruiseProgress",
];

/// The scanner run's judged windows: the scanner and the HUD's.
const SCANNER_WINDOWS: &[&str] = &[
    "NN_Scanner",
    "NN_Help",
    "",
    "HUD_Waypoint",
    "HUD_Status",
    "HUD_Target",
    "HUD_Core",
    "HUD_ContactList",
    "HUD_Maneuvers",
    "Targetable_Objects",
    "HUD_DamageIndicator",
    "HUD_CruiseProgress",
];

fn run_flight(spec: &FlightRun) {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return;
    };
    let run_dir = root.join(spec.run);
    assert!(
        run_dir.join("tree.jsonl").exists(),
        "{} has no run {}: nothing would be compared",
        root.display(),
        spec.run
    );
    neuron_core::rng::log_draws(spec.shared_rand.is_some());
    let run = run_client(spec.script, spec.run, &run_dir.join(spec.user));
    neuron_core::rng::log_draws(false);
    let _ = report_cruise(&run_dir, &run.cruise);
    report_behavior(&run_dir, &run.behavior);
    report_chase(&run_dir, &run.chase);
    if let Some(label) = spec.shared_rand {
        let until = lines(&run_dir, "session.jsonl")
            .iter()
            .find(|l| {
                l.contains("\"rec\":\"dump\"") && l.contains(&format!("\"label\":\"{label}\""))
            })
            .and_then(|l| frame_of(l))
            .unwrap_or_else(|| panic!("{}: no dump labelled {label}", spec.run));
        judge_rand(&run_dir, &run.rand, until);
    }
    compare_flight(spec, &run_dir, &run.session, &run.tree);
}

/// A `layout.jsonl` record of seq 51's click and sequence trace (`gfseq`,
/// `navclick`; `game_app::oracle::trace`), which both clients write in
/// the menu too (the intro scene's sequences), reported only.
fn is_trace(line: &str) -> bool {
    ["gfseq", "navclick", "affect"]
        .iter()
        .any(|rec| line.contains(&format!("\"rec\":\"{rec}\"")))
}

/// A `rand.jsonl` record's frame and value.
fn draw_of(line: &str) -> Option<(u32, i32)> {
    let frame = frame_of(line)?;
    let at = line.find("\"v\":")? + 4;
    let rest = &line[at..];
    let end = rest.find([',', '}'])?;
    Some((frame, rest[..end].parse().ok()?))
}

/// The port's draws against the C++ run's `rand.jsonl`, draw for draw: the
/// same values in the same frames, of every draw up to frame `until`. On a
/// difference, the first differing draw and each frame's counts around it.
fn judge_rand(run_dir: &Path, ours: &[String], until: u32) {
    let before = |l: &&String| draw_of(l).is_some_and(|d| d.0 <= until);
    let cpp_lines = lines(run_dir, "rand.jsonl");
    let cpp_lines: Vec<&String> = cpp_lines.iter().filter(before).collect();
    let port_lines: Vec<&String> = ours.iter().filter(before).collect();
    let cpp: Vec<(u32, i32)> = cpp_lines.iter().filter_map(|l| draw_of(l)).collect();
    let port: Vec<(u32, i32)> = port_lines.iter().filter_map(|l| draw_of(l)).collect();
    assert!(!cpp.is_empty(), "the C++ run has no draws");
    let count = |list: &[(u32, i32)], frame: u32| list.iter().filter(|d| d.0 == frame).count();
    if let Some(i) = (0..cpp.len()).find(|&i| port.get(i) != Some(&cpp[i])) {
        let frame = cpp[i].0;
        // Where each side drew: the C++ record's function (`fn`, else its
        // caller's module and address), the port's call site (`at`).
        let caller = |line: &str| -> String {
            for key in ["\"fn\":\"", "\"at\":\"", "\"caller\":\"", "\"mod\":\""] {
                if let Some(at) = line.find(key) {
                    let rest = &line[at + key.len()..];
                    let end = rest.find('"').unwrap_or(rest.len());
                    return rest[..end].to_string();
                }
            }
            "?".to_string()
        };
        // The callers of the draws from `from` on, in frames `frames`,
        // counted in their order of first appearance.
        let tally = |list: &[&String], from: usize, frames: std::ops::RangeInclusive<u32>| {
            let mut out: Vec<(String, usize)> = Vec::new();
            for line in &list[from.min(list.len())..] {
                let Some((f, _)) = draw_of(line) else {
                    continue;
                };
                if !frames.contains(&f) {
                    continue;
                }
                let c = format!("f{f} {}", caller(line));
                match out.iter_mut().find(|(name, _)| *name == c) {
                    Some((_, n)) => *n += 1,
                    None => out.push((c, 1)),
                }
            }
            out.iter()
                .map(|(name, n)| format!("  {n:>5} {name}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        // The callers of all of one frame, counted: the C++'s by function,
        // the port's by file (its call sites' lines left out), so the two
        // lists can be set side by side.
        let whole = |list: &[&String], frame: u32| {
            let mut out: Vec<(String, usize)> = Vec::new();
            for line in list {
                if draw_of(line).map(|d| d.0) != Some(frame) {
                    continue;
                }
                let c = caller(line);
                let c = match c.rsplit_once(':') {
                    Some((file, l)) if l.chars().all(|ch| ch.is_ascii_digit()) => file.to_string(),
                    _ => c,
                };
                match out.iter_mut().find(|(name, _)| *name == c) {
                    Some((_, n)) => *n += 1,
                    None => out.push((c, 1)),
                }
            }
            out.iter()
                .map(|(name, n)| format!("  {n:>6} {name}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        // The NPC name builder's draws (`FactionProps.cpp`'s picks, Content
        // RVAs 757973 to 761575; the port's `npc_names.rs`) and the other
        // server draws beside them (`dispatch.rs`, `rand_enc.rs`), each
        // with the other side's record at the same place.
        let rva = |line: &str| -> Option<u64> {
            let at = line.find("\"rva\":")? + 6;
            let rest = &line[at..];
            rest[..rest.find([',', '}'])?].parse().ok()
        };
        let is_name = |line: &str| {
            (line.contains("Content.dll")
                && rva(line).is_some_and(|r| (757_973..=761_575).contains(&r)))
                || ["npc_names.rs", "dispatch.rs", "rand_enc.rs"]
                    .iter()
                    .any(|f| line.contains(f))
        };
        let names: String = (0..cpp_lines.len().max(port_lines.len()))
            .filter(|&k| {
                cpp_lines.get(k).is_some_and(|l| is_name(l))
                    || port_lines.get(k).is_some_and(|l| is_name(l))
            })
            .map(|k| {
                format!(
                    "  {} | {}\n",
                    cpp_lines.get(k).map_or("-", |l| l.as_str()),
                    port_lines.get(k).map_or("-", |l| l.as_str())
                )
            })
            .collect();
        // Every draw 35 places either side of the first place where one
        // side draws for the name builder and the other does not.
        let builder = |line: &str| {
            (line.contains("Content.dll")
                && rva(line).is_some_and(|r| (757_973..=761_575).contains(&r)))
                || line.contains("npc_names.rs")
        };
        let split = (0..cpp_lines.len().min(port_lines.len()))
            .find(|&k| builder(cpp_lines[k]) != builder(port_lines[k]));
        let window: String = split.map_or_else(
            || "  (none)\n".to_string(),
            |k| {
                (k.saturating_sub(35)..(k + 36).min(cpp_lines.len().max(port_lines.len())))
                    .map(|j| {
                        format!(
                            "  {} | {}\n",
                            cpp_lines.get(j).map_or("-", |l| l.as_str()),
                            port_lines.get(j).map_or("-", |l| l.as_str())
                        )
                    })
                    .collect()
            },
        );
        let around = |list: &[&String]| {
            list[i.saturating_sub(6).min(list.len())..(i + 6).min(list.len())]
                .iter()
                .map(|l| format!("  {l}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let frames: String = (frame.saturating_sub(2)..=frame + 4)
            .map(|f| format!(" f{f}: {}/{}", count(&cpp, f), count(&port, f)))
            .collect();
        panic!(
            "the shared rand sequence differs at draw {} (1-based): C++ {:?}, port {:?}; \
             frame {frame} draws {} (C++) and {} (port); {} and {} draws in all\n\
             draws per frame (C++/port):{frames}\n\
             C++ around it:\n{}\nport around it:\n{}\n\
             C++ callers from there, frames {frame} to {}:\n{}\n\
             port callers from there, frames {frame} to {}:\n{}\n\
             C++ callers of all of frame {frame}:\n{}\n\
             port callers of all of frame {frame}:\n{}\n\
             the names' draws side by side (C++ | port at the same place):\n{}\n\
             every draw around the first place only one side names, side by side:\n{}",
            i + 1,
            cpp[i],
            port.get(i),
            count(&cpp, frame),
            count(&port, frame),
            cpp.len(),
            port.len(),
            around(&cpp_lines),
            around(&port_lines),
            frame + 4,
            tally(&cpp_lines, i, frame..=frame + 4),
            frame + 4,
            tally(&port_lines, i, frame..=frame + 4),
            whole(&cpp_lines, frame),
            whole(&port_lines, frame),
            names,
            window,
        );
    }
    println!(
        "rand: the port's first {} draws equal the C++ run's, frame and value ({} at \
         system entry, frame {}); the port drew {} in all",
        cpp.len(),
        count(
            &cpp,
            cpp.iter()
                .map(|d| d.0)
                .filter(|&f| f > 0)
                .min()
                .unwrap_or(0)
        ),
        cpp.iter()
            .map(|d| d.0)
            .filter(|&f| f > 0)
            .min()
            .unwrap_or(0),
        port.len()
    );
}

/// What a run of the whole client left: its oracle lines, and the
/// location controller as the script's quit left it.
struct ClientRun {
    session: Vec<String>,
    tree: Vec<String>,
    audio: Vec<String>,
    /// `rand.jsonl`'s records: empty unless the thread's draw log is on.
    rand: Vec<String>,
    iclient: Vec<String>,
    /// The controller's current base.
    base: u32,
    /// The controller makes no server calls (`SetClientLocationNoServerNotify`).
    no_server_notify: bool,
    /// The player engine's cruise states, each with the frame it begins
    /// (the C++ oracle's `cruise` record, `OracleCruise`).
    cruise: Vec<(u32, (bool, u32))>,
    /// The player's behaviour manager states, each with the frame it
    /// begins (the C++ oracle's `behavior` record, `OracleBehavior`).
    behavior: Vec<(u32, ManagerState)>,
    /// The chase camera's solves, each with its frame (the C++ oracle's
    /// `chasecam` record, D2007).
    chase: Vec<(u32, ChaseSolveTrace)>,
    /// The frames after which the Gf script manager's face was registered
    /// for `USER_CANCEL`.
    script_events: Vec<u32>,
    /// `layout.jsonl`'s records.
    layout: Vec<String>,
    /// Each frame's tick and draw, as the intro scene judges them.
    frames: Vec<FrameSeen>,
    /// The space camera's mode and whether the client has the player's
    /// ship, each with the frame it begins.
    views: Vec<(u32, SpaceView)>,
    /// The story log's newest entry's text id, by the frame each new entry
    /// came in.
    story_log: Vec<(u32, u32)>,
    /// `effects.jsonl`'s records.
    effects: Vec<String>,
    /// The asteroid fields' rocks among the client's objects, by their
    /// number, each with the frame it begins (PT97).
    field_rocks: Vec<(u32, usize)>,
    /// The particle effects on those rocks, by their number, each with the
    /// frame it begins.
    rock_effects: Vec<(u32, usize)>,
    /// The dynamic asteroids with their own effect, and how many of those
    /// effects are on their rock, each with the frame it begins (PT102).
    rock_dust: Vec<(u32, (usize, usize))>,
    /// The maneuver bar of the space HUD: shown or not, and the buttons
    /// its frame was laid out for, each with the frame it begins.
    maneuver_bar: Vec<(u32, (bool, i32))>,
}

/// [`ClientRun::views`]' state.
type SpaceView = (Option<game_app::space_camera::SpaceCameraMode>, bool);

/// One frame of [`run_client`]: whether the state's update entered a state
/// (the frame is not drawn, as `run` skips it), the fade's level around
/// the client's frame (only the room scene's tick moves it), the room
/// objects the engine's frame drew, and whether the state answered a room
/// camera.
#[derive(Clone, Copy, Debug)]
struct FrameSeen {
    frame: u32,
    entered: bool,
    fade_before: f32,
    fade_after: f32,
    room_objects: usize,
    room_camera: bool,
    /// The location controller is in a base after the client's frame.
    in_base: bool,
    /// The state's update ticked the client's sounds itself
    /// (`TickClientSoundMixer` in the menu frame).
    sounds_ticked: bool,
    /// Tiles of the menu's logo the engine's frame drew.
    logo_tiles: usize,
    /// The client's audio mode after the frame (`SetClientAudioMode`).
    audio_mode: i32,
}

/// The port's whole client through the oracle script `script` from a copy
/// of the user folder `user_from` (removed afterwards), to the script's
/// quit, with the player engine's cruise states along the way.
#[allow(clippy::too_many_lines)]
fn run_client(script_name: &str, run: &str, user_from: &Path) -> ClientRun {
    let script_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../CppSource/OutpostFrontier/oracle")
        .join(script_name);
    let script = fs::read_to_string(&script_path).expect("the oracle script");
    run_client_script(script_name, &script, run, user_from, None)
}

/// [`run_client`] of a script's text; with `keep_user`, the user folder
/// as the run left it is copied there.
fn run_client_script(
    script_name: &str,
    script: &str,
    run: &str,
    user_from: &Path,
    keep_user: Option<&Path>,
) -> ClientRun {
    let user = std::env::temp_dir().join(format!(
        "outpost-hud-flight-{run}-{}-{}",
        std::process::id(),
        RUN_FOLDERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&user);
    copy_dir(user_from, &user);
    let mut start = |request: &LocalServerRequest| -> Option<(Box<dyn Session>, LocalClientEnd)> {
        let info = LocalStartupInfo {
            install_dir: request.install_dir.clone(),
            user_data: request.user_data.clone(),
            seed: request.seed,
        };
        let (session, client) =
            start_local_server(&info, RealClock::Fixed).expect("the server starts on outdir");
        Some((Box::new(KillingSession(session)), client))
    };
    let mut t = 0.0;
    let mut oracle = OracleRun {
        script: OracleScript::start(script, script_name, "out"),
        out: "out".into(),
        keymap: Vec::new(),
        layout: Vec::new(),
        audio: game_app::oracle::audio::AudioLog::new(),
        sources: Vec::new(),
        effects: Vec::new(),
        rand: Vec::new(),
        mission: Vec::new(),
        spill: None,
    };
    // `OracleSeedRandom`, as `run` notes it.
    oracle.script.note_seed(RAND_SEED, 1000.0);
    let size = oracle.script.display();
    let mut cx = ClientContext::new(
        size.map_or_else(engine, |(width, height)| engine_of(width, height)),
        ClientTiming::new(ManualClock::new(Some(1000))),
        Some(oracle),
        &mut start,
        LocalServerRequest {
            install_dir: outdir(),
            user_data: user.clone(),
            seed: RAND_SEED,
            oracle: true,
        },
        Box::new(move || {
            t += 0.001;
            t
        }),
    );
    // The user folder's `PerfOptions.ini`, as `run` loads it (the tooltip's
    // and the rollover's switches among them).
    let mut perf = game_app::perf_options::PerfOptions::default();
    let _ = perf.load(
        fs::read(user.join(game_app::perf_options::FILE_NAME)).ok(),
        None,
    );
    cx.set_perf_options(perf);
    // `SetHudIniPath` from the install's `[Data]`, as `run` sets it.
    let ini = fs::read(outdir().join("OutpostFrontier.ini")).ok();
    let config = game_app::startup_config::StartupConfig::load(ini.clone(), &[]);
    cx.core.hud_ini = ini
        .as_deref()
        .and_then(|ini| game_app::hud::hud_ini(ini, &config.data_path));
    assert!(
        cx.core.hud_ini.is_some(),
        "OutpostFrontier.ini names the HUD"
    );
    // `[Data] gate_tunnels` and `jump_effect`, as `run` sets them: the
    // space entry's `GateTunnelIniLoad` draws the tunnels' curves
    // (`FGateTunnelCurve::Randomize`, `FGateTunnel::RebuildPath`) from the
    // shared `rand`.
    cx.core.gate_tunnels.path.clone_from(&config.gate_tunnels);
    cx.core
        .gate_tunnels
        .jump_effect_path
        .clone_from(&config.jump_effect);

    let mut states = client_states();
    states.enter(&mut cx, ClientStateId::Intro.raw());
    let group = cx.core.keymap.register_group(
        b"IDR_ALWAYS_PRESENT",
        &mut KeyMapData(
            cx.interface
                .ui_mut()
                .expect("the interface")
                .services
                .as_mut(),
        ),
        &mut |_, _, _| {},
    );
    assert_eq!(group, GroupResult::Done);
    let mut frame = FrameState::default();
    let max_frames = if run == LAUNCH_RUN {
        LAUNCH_MAX_FRAMES
    } else if run == ABORT_RUN {
        ABORT_MAX_FRAMES
    } else if run == BASIC_PLAY_RUN {
        BASIC_PLAY_MAX_FRAMES
    } else {
        MAX_FRAMES
    };
    let mut cruise = Vec::new();
    let mut behavior = Vec::new();
    let mut chase = Vec::new();
    let mut script_events = Vec::new();
    let mut seen = Vec::new();
    let mut views: Vec<(u32, SpaceView)> = Vec::new();
    let mut field_rocks: Vec<(u32, usize)> = Vec::new();
    let mut rock_effects: Vec<(u32, usize)> = Vec::new();
    let mut rock_dust: Vec<(u32, (usize, usize))> = Vec::new();
    let mut maneuver_bar: Vec<(u32, (bool, i32))> = Vec::new();
    let mut story_log = Vec::new();
    let mut story_generation = cx.core.story_star.history_generation;
    while !cx.core.quit_posted && cx.core.frame < max_frames {
        // The player engine's cruise as the frame begins (the C++ oracle's
        // `cruise` record, `OracleCruise`).
        if let Some(state) = player_cruise(&mut cx)
            && cruise.last().map(|(_, s)| *s) != Some(state)
        {
            cruise.push((cx.core.frame + 1, state));
        }
        // The player's behaviour manager as the frame begins (`OracleBehavior`).
        if let Some(state) = player_behavior(&mut cx)
            && behavior.last().map(|(_, s)| *s) != Some(state)
        {
            behavior.push((cx.core.frame + 1, state));
        }
        let fade_before = cx.core.cinema.fade.level;
        update_client_frame(&mut frame, &mut states, &mut cx, FRAME_SECONDS);
        if let Some(bar) = cx.interface.ui().and_then(|ui| {
            let id = ui.find_by_name(b"HUD_Maneuvers")?;
            let bar = ui.widget::<game_app::hud::maneuvers::HudManeuvers>(id)?;
            let shown = ui.node(id)?.flags & neuron_client::ui::tree::VISIBLE != 0;
            Some((shown, bar.frame_button_count))
        }) && maneuver_bar.last().map(|(_, b)| *b) != Some(bar)
        {
            maneuver_bar.push((cx.core.frame, bar));
        }
        if let Some(app) = states.space_app() {
            let ship = cx.core.link.as_ref().is_some_and(|l| {
                l.receiver
                    .objects
                    .find(l.receiver.player.character_id, 1)
                    .is_some()
            });
            let view = (app.cameras.active(), ship);
            if views.last().map(|(_, v)| *v) != Some(view) {
                views.push((cx.core.frame, view));
            }
            let rocks: std::collections::BTreeSet<u32> =
                cx.core.link.as_ref().map_or_else(Default::default, |l| {
                    l.receiver
                        .objects
                        .bucket(game_app::objects::ClientObjectKind::Asteroid)
                        .map(|(key, _)| key.watch())
                        .collect()
                });
            let on_rocks = app
                .effects
                .particles
                .iter()
                .filter(|(_, p)| p.base.watch.is_some_and(|w| rocks.contains(&w)))
                .count();
            for (list, n) in [
                (&mut field_rocks, rocks.len()),
                (&mut rock_effects, on_rocks),
            ] {
                if list.last().map(|(_, v)| *v) != Some(n) {
                    list.push((cx.core.frame, n));
                }
            }
            if let (Some(link), Some(session)) = (cx.core.link.as_ref(), cx.core.session.as_deref())
            {
                let world = session.world_ref();
                let host = game_app::space_effects::ObjectEffects {
                    objects: &link.receiver.objects,
                    view: world,
                    lod: None,
                    fields: None,
                };
                let mut dust = (0, 0);
                for (rock, (_, companion)) in &app.rock_effects {
                    let Some(p) = companion
                        .particle
                        .and_then(|id| app.effects.particles.get(id))
                    else {
                        continue;
                    };
                    dust.0 += 1;
                    let at = world.get(*rock).map(|o| o.engine.position);
                    if p.base.instance != -1
                        && at == Some(p.base.world_transform(&host).translation)
                    {
                        dust.1 += 1;
                    }
                }
                if rock_dust.last().map(|(_, v)| *v) != Some(dust) {
                    rock_dust.push((cx.core.frame, dust));
                }
            }
        }
        // The chase camera's solve of this frame (`chasecam`, D2007).
        if let Some(trace) = states
            .space_app()
            .and_then(|app| app.third_person.trace.take())
        {
            chase.push((cx.core.frame, trace));
        }
        if cx
            .core
            .events
            .borrow()
            .handlers(EVENT_CANCEL, 0)
            .contains(&Handler::GfScriptManager)
        {
            script_events.push(cx.core.frame);
        }
        let entered = std::mem::take(&mut cx.core.skip_frame_draw);
        let fade_after = cx.core.cinema.fade.level;
        let room_camera = matches!(
            states.scene_camera(),
            Some(game_app::client_state::SceneCamera::Room(_))
        );
        // The engine's frame after the client's: `Win3DDrawAll` inside
        // the render pass, as the client's run draws the interface (its
        // update was the client frame's).
        let sounds_ticked = std::mem::take(&mut cx.core.sounds_ticked);
        let report = cx.interface.frame(
            FrameInput {
                ui_updated: true,
                sounds_ticked,
                materials_ticked_by_states: true,
                ..FrameInput::idle(FRAME_SECONDS)
            },
            &mut Viewer,
        );
        states.after_draw_current(&mut cx);
        // The log at the frame's end: `UpdateSpaceState` opens it for the
        // lost ship after the draw.
        let star = &cx.core.story_star;
        if star.history_generation != story_generation {
            story_generation = star.history_generation;
            if let Some(newest) = star.history.front() {
                story_log.push((cx.core.frame, newest.mad_lib_id));
            }
        }
        enter_next_state(&mut frame, &mut states, &mut cx);
        drop_recorded_draws(&cx.interface);
        seen.push(FrameSeen {
            frame: cx.core.frame,
            entered,
            fade_before,
            fade_after,
            room_objects: report.room_objects,
            room_camera,
            in_base: cx.core.location.current_base != 0,
            sounds_ticked,
            logo_tiles: report.screen_image_tiles,
            audio_mode: cx.interface.client_sound().config.audio_mode,
        });
    }
    if let Some(keep) = keep_user {
        copy_dir(&user, keep);
    }
    let _ = fs::remove_dir_all(&user);
    let iclient = cx.core.iclient_lines();
    assert!(
        cx.core.quit_posted,
        "the script ends: frame {}, {:#?}",
        cx.core.frame,
        cx.core.oracle.as_ref().expect("the run").script.session()
    );
    // The exit's teardown, as `run`'s end runs it: at the quit's frame
    // its last sound call is `main.cpp:474`'s `StopAllClientSounds`.
    client_at_exit_teardown(&mut states, &mut cx);
    let run = cx.core.oracle.as_mut().expect("the run");
    run.take_draws();
    let last = run.audio.lines.last().map_or("", String::as_str);
    assert!(
        last.starts_with(&format!(r#"{{"frame":{},"rec":"snd","#, cx.core.frame))
            && last.ends_with(r#""m":"StopAllClientSoundsExceptArch","a":[0],"r":null}"#),
        "{last}"
    );
    ClientRun {
        session: run.script.session().to_vec(),
        tree: run.script.tree().to_vec(),
        audio: run.audio.lines.clone(),
        rand: run.rand.clone(),
        iclient,
        base: cx.core.location.current_base,
        no_server_notify: cx.core.location.no_server_notify,
        cruise,
        behavior,
        chase,
        script_events,
        layout: run.layout.clone(),
        frames: seen,
        views,
        story_log,
        effects: run.effects.clone(),
        field_rocks,
        rock_effects,
        rock_dust,
        maneuver_bar,
    }
}

/// [`run_flight`]'s comparison of the port's `session` and `tree` lines
/// with the C++ run's in `run_dir`.
#[allow(clippy::too_many_lines)]
fn compare_flight(spec: &FlightRun, run_dir: &Path, session: &[String], tree: &[String]) {
    // session.jsonl.
    let ours = compare::session_records(session).lines;
    let cpp = compare::session_records(&lines(run_dir, "session.jsonl")).lines;
    println!("session.jsonl: {} records", cpp.len());
    let session_equal = ours == cpp;
    if !session_equal {
        println!(
            "session.jsonl differs:\n{}",
            first_differences(&ours, &cpp, 8)
        );
    }

    // tree.jsonl: the HUD's windows in every dump from the first in space.
    let ours = compare::tree_records(tree, false, &[]).lines;
    let cpp = compare::tree_records(&lines(run_dir, "tree.jsonl"), false, &[]).lines;
    let labels: std::collections::BTreeMap<u32, String> = lines(run_dir, "session.jsonl")
        .iter()
        .filter(|l| l.contains("\"rec\":\"dump\""))
        .filter_map(|l| {
            let at = l.find("\"label\":\"")? + 9;
            let label = l[at..at + l[at..].find('"')?].to_owned();
            Some((dump_of(l)?, label))
        })
        .collect();
    let mut masked = std::collections::BTreeMap::<&str, usize>::new();
    let mut compared = 0;
    let mut differing = Vec::new();
    let mut dumps = 0;
    let judged = |label: &str| spec.judged.is_empty() || spec.judged.contains(&label);
    for (&dump, label) in labels.range(FIRST_SPACE_DUMP..) {
        if !judged(label) {
            continue;
        }
        dumps += 1;
        let (mut a, mut b) = (
            judged_windows(&ours, dump, spec.windows),
            judged_windows(&cpp, dump, spec.windows),
        );
        // Every dump has the judged HUD windows (a screen's, such as the
        // scanner's, only while it is open).
        let hud_judged = spec
            .windows
            .iter()
            .filter(|w| HUD_WINDOWS.contains(w))
            .count();
        assert!(
            b.len() >= hud_judged,
            "the C++ dump {dump} has the judged HUD windows"
        );
        // A judged window only the port has differs too.
        for (name, _) in &a {
            if !b.iter().any(|(n, _)| n == name) {
                differing.push(format!("dump {dump} ({label}), {name}: only in the port"));
            }
        }
        for &(mask_label, node, key, row) in spec.masks {
            if !mask_label.is_empty() && mask_label != label {
                continue;
            }
            for window in a.iter_mut().chain(b.iter_mut()) {
                for line in &mut window.1 {
                    if line.contains(&format!("\"name\":\"{node}\"")) {
                        *line = compare::mask(line, key);
                        *masked.entry(row).or_default() += 1;
                    }
                }
            }
        }
        for (name, theirs) in &b {
            let mine = a
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, l)| l.as_slice())
                .unwrap_or_default();
            compared += theirs.len();
            if mine != theirs.as_slice() {
                differing.push(format!(
                    "dump {dump} ({label}), {name}:\n{}",
                    first_differences(mine, theirs, 60)
                ));
                if mine.len() != theirs.len() {
                    differing.push(format!("  {} nodes against {}", mine.len(), theirs.len()));
                }
            }
        }
    }
    // A comparison that judges nothing fails (the conductor's rule).
    assert!(dumps > 0 && compared > 0, "no HUD node was compared");
    println!(
        "tree.jsonl: {compared} nodes of the HUD's windows in {dumps} dumps; masks {masked:?}"
    );
    // The other windows of the same dumps, reported, not judged: they are
    // the other packages' (the NeuroNet bar, the loading screen, P5.10).
    let mut other_equal = 0;
    let mut other_differing = std::collections::BTreeSet::new();
    for (&dump, _) in labels
        .range(FIRST_SPACE_DUMP..)
        .filter(|(_, label)| judged(label))
    {
        let mine = windows(&ours, dump, spec.windows, |_| true);
        for (name, theirs) in windows(&cpp, dump, spec.windows, |_| true) {
            if spec.windows.contains(&name.as_str()) {
                continue;
            }
            if mine.iter().any(|(n, l)| *n == name && *l == theirs) {
                other_equal += 1;
            } else {
                other_differing.insert(if name.is_empty() {
                    "(unnamed)".into()
                } else {
                    name
                });
            }
        }
    }
    println!(
        "tree.jsonl, the other windows (not judged): {other_equal} subtrees equal; differing: {}",
        other_differing.into_iter().collect::<Vec<_>>().join(", ")
    );
    let tree_equal = differing.is_empty();
    for d in &differing {
        println!("{d}");
    }
    assert!(
        session_equal && tree_equal,
        "the port's client differs from the C++ client's in flight"
    );
}

/// The owner's report of 2026-12-04 ("after the opening cutscene the player
/// is very far away and you cannot really move around"), a diagnosis: a new
/// game played past the opening, then the cruise (0x45) and throttle-up
/// (0x43) keys pressed through the real router and key map, as the game's
/// window pump routes them. Prints the player's state; it asserts nothing.
/// One input the probe routes: a key-map command's first binding, down or
/// up, or the left mouse button at a cursor.
#[derive(Clone, Copy, Debug)]
enum ProbeInput {
    Key(u32, bool),
    Left {
        down: bool,
        at: (i32, i32),
    },
    /// The left button still down at a cursor: the pump's state for the
    /// frame, nothing routed.
    Hold {
        at: (i32, i32),
    },
}

/// What a probe saw: the player docked at its end, and the player ship's
/// forward axis (the orientation's third column) at each frame.
struct ProbeOut {
    docked: bool,
    headings: Vec<(u32, [f32; 3])>,
    /// The player ship's position and directive at the last frame it had
    /// one (the script's quit leaves space, which clears the client's
    /// objects, PT59).
    last: Option<([f32; 3], [i32; 3])>,
    /// The space camera active at the end, and the letterbox's target.
    camera: (Option<game_app::space_camera::SpaceCameraMode>, f32),
    /// The oracle run's mission records (`mission.jsonl`'s lines).
    mission: Vec<String>,
    /// The loot the server made (`SendServerCreateLoot`'s call records).
    loot: Vec<String>,
    /// The oracle's `rock` records (`effects.jsonl`).
    rocks: Vec<String>,
    /// The comms the server sent (`SendServerSendComm`'s call records).
    comms: Vec<String>,
    /// The mission objectives the server sent (`SendServerSetMissionObjectives`'
    /// call records).
    objectives: Vec<String>,
    /// The calls of the player's landings (`SendServerLand`).
    lands: Vec<String>,
    /// The items the server took from the hold (`SendServerSetRemoveItem`'s
    /// call records).
    removed: Vec<String>,
    /// The most dynamic asteroids out of play at once in a mining run.
    rocks_down: usize,
    /// The bullets in the world after each frame.
    bullets: BulletCount,
    /// What became of the shots' trails.
    trails: TrailCount,
    /// The switches to another system made after a frame's draw.
    switches: usize,
    /// After each frame in space: whether the player's ship jumps, and the
    /// NeuroNet's screen flag. After the run: the flag again.
    jump_flag: (Vec<(bool, bool)>, bool),
    /// The windows a key opened while the ship jumped: a panel of the
    /// NeuroNet bar, the pause menu.
    opened_in_jump: (bool, bool),
    /// The lines of the tractor's beam in each frame that had one.
    beams: Vec<usize>,
    /// The jettison run's frames from the first with the cargo aboard.
    holds: Vec<Hold>,
    /// What the marks' run saw ([`follow_a_mark`]).
    marks: Marks,
    /// The landed NPC's ship on the client in each frame from its landing
    /// on ([`land_a_ship`]): its place, `None` once its record is gone.
    landing: Vec<Option<neuron_core::math::Vector>>,
    /// The frames of that landing in which it was the player's ship's
    /// target, one of its contacts, a row's object of the contact list's
    /// reading, and those in which something could hit it.
    landing_seen: [usize; 4],
    /// The frames without the client's record of that ship in which it was
    /// still the player's target or among the contacts.
    left_seen: u32,
    /// The landing's own speed, which its run adds to.
    landing_speed: f32,
    /// The player's ship's speed after each frame it was in a jump's
    /// tunnel.
    tunnel: Vec<f32>,
    /// The star sphere's layer names in the space scene at the last frame in
    /// space, and in the client once the run is over (PT248).
    stars: [game_app::star_system::Background; 2],
    /// The last base the player was in before the script's quit, 0 for none.
    base: u32,
    /// The mouse cursor at the end of each state of the client, and of each
    /// one's 30th frame: whether the state is a base, and its name.
    cursors: Vec<(bool, String)>,
    /// The windows there are, registered or not, at each of those 30th
    /// frames: whether the state is a base, and how many.
    windows: Vec<(bool, usize)>,
    /// The server's single-player autosave (`AutoSave.fl`), empty without
    /// one.
    autosave: String,
    /// The frames whose sound listener was checked against the camera the
    /// frame ticked the mixer with (space's active camera, a base's room
    /// camera), and those where it was elsewhere (PT73).
    listener: ListenerCheck,
    /// Mission 1's frames with the letterbox up in space whose missile
    /// alert was lit before the frame, and those that drew it (PT190).
    letterboxed_alerts: [u32; 2],
}

/// Shows the HUD's missile alert icon, as its blink does, while the
/// letterbox is up; the icon.
fn light_the_missile_alert<I: game_app::client::Interface, C: neuron_core::time::Clock>(
    cx: &mut ClientContext<'_, I, C>,
) -> Option<neuron_client::ui::tree::NodeId> {
    let ui = cx.interface.ui()?;
    if !ui.services.letterbox_visible() {
        return None;
    }
    let icon = ui.find_by_name(b"MissileAlert")?;
    ui.property(icon, neuron_client::ui::tree::Property::Hidden(false));
    Some(icon)
}

/// [`ProbeOut::trails`].
#[derive(Debug, Default)]
struct TrailCount {
    /// The beams of the client's bolts after the last frame, each with the
    /// frame it was first seen in.
    flying: Vec<(neuron_client::render::effects::set::EffectId, u32)>,
    /// The bolts that ended before any shot's life was over, so by a hit.
    hits: usize,
    /// Those of them whose beam was still shown after that frame.
    hits_shown: usize,
    /// The bolts that ended later and whose beam was still shown: it fades.
    fading: usize,
}

impl TrailCount {
    fn count(&mut self, app: &game_app::space_state::SpaceApp, frame: u32) {
        let shown = |id| {
            let beam = app.effects.beams.get(id);
            beam.is_some_and(|b| b.base.flags & 2 == 0)
        };
        let bolts = app.weapons.bolts.iter().filter_map(|b| b.beam.beam_alloc);
        let now: Vec<_> = bolts
            .map(|id| {
                let seen = self.flying.iter().find(|(i, _)| *i == id);
                (id, seen.map_or(frame, |(_, f)| *f))
            })
            .collect();
        for (id, since) in &self.flying {
            if now.iter().any(|(i, _)| i == id) {
                continue;
            }
            // The guns' shots live 0.8 s and more, 24 frames.
            if frame - since < 20 {
                self.hits += 1;
                self.hits_shown += usize::from(shown(*id));
            } else {
                self.fading += usize::from(shown(*id));
            }
        }
        self.flying = now;
    }
}

/// [`ProbeOut::bullets`].
#[derive(Debug, Default)]
struct BulletCount {
    /// The most at once.
    most: usize,
    /// The most at once that were over, by a hit or by their life's end, and
    /// still there a frame later.
    kept: usize,
    /// Those over at the last frame, by where they are: the world's next
    /// step takes them.
    over: std::collections::HashSet<[u32; 3]>,
}

impl BulletCount {
    fn count(&mut self, world: &game_sim::object::World) {
        let (mut all, mut over) = (0, std::collections::HashSet::new());
        for h in world.objects_in(neuron_core::id::create_id(b"he01")) {
            if let Some(o) = world.get(h)
                && let game_sim::object::KindData::Beam(b) = &o.data
            {
                all += 1;
                if o.dead || !b.projectile.is_alive() {
                    let p = o.engine.position;
                    over.insert([p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
                }
            }
        }
        self.most = self.most.max(all);
        self.kept = self.kept.max(over.intersection(&self.over).count());
        self.over = over;
    }
}

/// [`ProbeOut::listener`].
#[derive(Debug, Default)]
struct ListenerCheck {
    space: u32,
    room: u32,
    off: Vec<String>,
}

/// The new game's script for [`fly_probe`].
const NEW_GAME_SCRIPT: &str = "waitscreen menu 1 900\nwait 90\nclick text:NEW GAME\nwaitscreen client 2 300\nwait 9000\nquit\n";

#[allow(clippy::too_many_arguments)]
fn fly_probe(
    name: &str,
    dt_of: &dyn Fn(u32) -> f64,
    keys_of: &dyn Fn(u32) -> Vec<(u32, bool)>,
    wall: Option<&dyn Fn(u32) -> f64>,
    seed: u32,
    max_frame: u32,
) -> bool {
    fly_probe_with(
        name,
        NEW_GAME_SCRIPT,
        None,
        dt_of,
        &|f, _| {
            keys_of(f)
                .into_iter()
                .map(|(c, d)| ProbeInput::Key(c, d))
                .collect()
        },
        wall,
        seed,
        max_frame,
    )
    .docked
}

/// The probe: `script` from a user folder copied from `user_from` (an
/// empty one without), each frame's dt and wall time, then the inputs
/// routed through the real router after the frame; `inputs_of` gets the
/// frame and the first frame the player flew in space after the start.
#[allow(clippy::too_many_arguments)]
fn fly_probe_with(
    name: &str,
    script: &str,
    user_from: Option<&Path>,
    dt_of: &dyn Fn(u32) -> f64,
    inputs_of: &dyn Fn(u32, Option<u32>) -> Vec<ProbeInput>,
    wall: Option<&dyn Fn(u32) -> f64>,
    seed: u32,
    max_frame: u32,
) -> ProbeOut {
    use game_app::input_router::{GameRouter, KeyRoute};
    use neuron_client::input::keyboard::{KeyEvent, KeyEventKind, Modifiers, WM_KEYDOWN, WM_KEYUP};

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return ProbeOut {
            docked: true,
            headings: Vec::new(),
            last: None,
            camera: (None, 0.0),
            mission: Vec::new(),
            loot: Vec::new(),
            rocks: Vec::new(),
            comms: Vec::new(),
            objectives: Vec::new(),
            lands: Vec::new(),
            removed: Vec::new(),
            rocks_down: 0,
            bullets: BulletCount::default(),
            trails: TrailCount::default(),
            switches: 0,
            jump_flag: (Vec::new(), false),
            opened_in_jump: (false, false),
            beams: Vec::new(),
            holds: Vec::new(),
            landing: Vec::new(),
            landing_seen: [0; 4],
            left_seen: 0,
            landing_speed: 0.0,
            tunnel: Vec::new(),
            stars: Default::default(),
            base: 0,
            cursors: Vec::new(),
            windows: Vec::new(),
            marks: Marks::default(),
            autosave: String::new(),
            listener: ListenerCheck::default(),
            letterboxed_alerts: [0; 2],
        };
    }
    println!("probe {name}");
    let dir = std::env::temp_dir().join(format!("outpost-fly-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("a user folder");
    if let Some(from) = user_from {
        copy_dir(from, &dir);
    }
    let mut rocks_down = 0;
    let mut bullets = BulletCount::default();
    let mut trails = TrailCount::default();
    let mut switches = 0;
    let mut jump_flag = Vec::new();
    let mut opened_in_jump = (false, false);
    let mut beams = Vec::new();
    let mut holds = Vec::new();
    let mut landing = Vec::new();
    let mut landing_seen = [0; 4];
    let mut left_seen = 0;
    let mut landing_speed = 0.0;
    let mut tunnel = Vec::new();
    let mut stars = game_app::star_system::Background::default();
    let mut base = 0;
    let mut cursors = Vec::new();
    let mut windows = Vec::new();
    let (mut state, mut state_frames) = (None, 0);
    let mut marks = Marks::default();
    let mut start = |request: &LocalServerRequest| -> Option<(Box<dyn Session>, LocalClientEnd)> {
        let info = LocalStartupInfo {
            install_dir: request.install_dir.clone(),
            user_data: request.user_data.clone(),
            seed: request.seed,
        };
        let clock = if wall.is_some() {
            RealClock::Wall(None)
        } else {
            RealClock::Fixed
        };
        let (session, client) =
            start_local_server(&info, clock).expect("the server starts on outdir");
        Some((Box::new(KillingSession(session)), client))
    };
    let mut t = 0.0;
    let mut oracle = OracleRun {
        script: OracleScript::start(script, "fly.txt", "out"),
        out: "out".into(),
        keymap: Vec::new(),
        layout: Vec::new(),
        audio: game_app::oracle::audio::AudioLog::new(),
        sources: Vec::new(),
        effects: Vec::new(),
        rand: Vec::new(),
        mission: Vec::new(),
        spill: None,
    };
    oracle.script.note_seed(seed, 1000.0);
    let mut probe_engine = engine();
    if name.starts_with("m01") {
        let tables = probe_engine.load_sound_tables();
        println!(
            "sounds: {} archetypes, {} voice profiles",
            tables.sounds, tables.voices
        );
        // `m01-absent`: a device was asked for and did not start.
        probe_engine.set_device_failed(name.ends_with("absent"));
    }
    let mut cx = ClientContext::new(
        probe_engine,
        ClientTiming::new(ManualClock::new(Some(1000))),
        Some(oracle),
        &mut start,
        LocalServerRequest {
            install_dir: outdir(),
            user_data: dir.clone(),
            seed,
            oracle: true,
        },
        Box::new(move || {
            t += 0.001;
            t
        }),
    );
    // `RT_OPTIONS=<file>`: the user folder's `PerfOptions.ini` from that
    // file (the owner's, `tests/fixtures/owner_perf_options.ini`), loaded
    // as `run` loads it.
    if let Ok(options) = std::env::var("RT_OPTIONS") {
        let path = dir.join(game_app::perf_options::FILE_NAME);
        fs::copy(&options, &path).expect("the options file");
        let mut perf = game_app::perf_options::PerfOptions::default();
        let _ = perf.load(fs::read(&path).ok(), None);
        cx.set_perf_options(perf);
    }
    // `RT_FX`: draw the space scene's effects each frame (see the loop).
    let fx_draws = std::env::var_os("RT_FX").is_some() || name == CORE_RUN;
    let ini = fs::read(outdir().join("OutpostFrontier.ini")).ok();
    let config = game_app::startup_config::StartupConfig::load(ini.clone(), &[]);
    cx.core.hud_ini = ini
        .as_deref()
        .and_then(|ini| game_app::hud::hud_ini(ini, &config.data_path));
    cx.core.gate_tunnels.path.clone_from(&config.gate_tunnels);
    cx.core
        .gate_tunnels
        .jump_effect_path
        .clone_from(&config.jump_effect);
    let mut states = client_states();
    states.enter(&mut cx, ClientStateId::Intro.raw());
    let group = cx.core.keymap.register_group(
        b"IDR_ALWAYS_PRESENT",
        &mut KeyMapData(
            cx.interface
                .ui_mut()
                .expect("the interface")
                .services
                .as_mut(),
        ),
        &mut |_, _, _| {},
    );
    assert_eq!(group, GroupResult::Done);
    let key_of = |cx: &ClientContext<'_, _, _>, command: u32| {
        cx.core
            .keymap
            .commands
            .iter()
            .find(|c| c.nickname_id == command)
            .and_then(|c| c.bindings.first())
            .map(|b| (b.virtual_key.cast_unsigned(), b.modifiers))
    };
    // The player's ship: position, speed, behaviour, directive, cruise.
    let player = |cx: &mut ClientContext<'_, _, _>| -> Option<String> {
        let link = cx.core.link.as_ref()?;
        let ship = link
            .receiver
            .objects
            .find(link.receiver.player.character_id, 1)
            .and_then(|(_, o)| o.handle)?;
        let base = cx.core.location.current_base;
        let world = cx.core.session.as_deref_mut()?.world();
        let o = world.get(ship)?;
        let p = o.engine.position;
        let v = world.velocity(ship);
        let speed =
            (f64::from(v.x).powi(2) + f64::from(v.y).powi(2) + f64::from(v.z).powi(2)).sqrt();
        let manager = world
            .behavior_manager(ship)
            .map(|m| (m.state.behavior, m.state.directive));
        let cruise = o
            .as_equipped()
            .and_then(|e| e.equipment.first(game_sim::equip::types::ENGINE))
            .and_then(|e| match &e.kind {
                game_sim::equip::EquipKind::Engine(e) => Some(e.cruise_active),
                _ => None,
            });
        Some(format!(
            "pos ({:.0}, {:.0}, {:.0}) speed {speed:.1} behaviour/directive {manager:?} cruise {cruise:?} base {base:#x}",
            p.x, p.y, p.z
        ))
    };
    if name == STAR_RUN {
        cx.core.star_layers = star_layers();
    }
    let mut frame = FrameState::default();
    let mut camera = (None, 0.0);
    let mut listener = ListenerCheck::default();
    let mut letterboxed_alerts = [0; 2];
    let press_at = 3200;
    let mut pressed = Vec::new();
    let mut headings = Vec::new();
    let mut flying_from = None;
    let mut last_comm = String::new();
    let mut last = None;
    while !cx.core.quit_posted && cx.core.frame < max_frame {
        let dt = dt_of(cx.core.frame + 1);
        if let Ok(p) = std::env::var("Z_SKEW")
            && let Some((x, k)) = p.split_once(':')
            && x.parse::<u32>().unwrap() == cx.core.frame + 1
        {
            for _ in 0..k.parse::<u32>().unwrap() {
                let _ = cx.core.location_parts.rand.rand();
            }
        }
        // On the wall clock the frame takes its real time: the server's
        // frame reads it (`IServerImpl::ElapseTime`'s `read_dt`).
        if let Some(seconds) = wall.map(|w| w(cx.core.frame + 1)) {
            std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
        }
        let lit = (name == "m01")
            .then(|| light_the_missile_alert(&mut cx))
            .flatten();
        update_client_frame(&mut frame, &mut states, &mut cx, dt);
        if let Some(icon) = lit
            && let Some(ui) = cx.interface.ui_mut()
            && ui.services.letterbox_visible()
        {
            let drawn = ui
                .node(icon)
                .is_some_and(|n| n.is(neuron_client::ui::tree::VISIBLE));
            letterboxed_alerts[0] += 1;
            letterboxed_alerts[1] += u32::from(drawn);
        }
        let sounds_ticked = std::mem::take(&mut cx.core.sounds_ticked);
        let input = FrameInput {
            ui_updated: true,
            sounds_ticked,
            materials_ticked_by_states: true,
            ..FrameInput::idle(dt)
        };
        if fx_draws {
            // `RT_FX`: the frame as `run` draws it, with the space state's
            // effects in its draw phase (`SpaceEffectsDrawFrame`: the
            // effects' walk, their expiry and `EffectFreezeToWorld`).
            let mut scene_camera = states.scene_camera();
            let objects = cx.core.link.as_ref().map(|l| &l.receiver.objects);
            let tunnel = cx.core.link.as_ref().and_then(|l| {
                l.receiver
                    .jumps
                    .player_tunnel(l.receiver.player.character_id)
            });
            let in_tunnel = cx.core.link.as_ref().is_some_and(|l| {
                l.receiver
                    .jumps
                    .player_in_tunnel(l.receiver.player.character_id)
                    .is_some()
            });
            let view = cx
                .core
                .session
                .as_deref()
                .map(|s| s.world_ref() as &dyn game_app::objects::ObjectView);
            let mut space = states.scene_effects().map(|effects| match (objects, view) {
                (Some(objects), Some(view)) => {
                    game_app::space_effects::Frame::Objects(game_app::space_effects::SpaceScene {
                        effects,
                        objects,
                        view,
                        tunnel,
                        in_tunnel,
                    })
                }
                _ => game_app::space_effects::Frame::Free(effects),
            });
            let _ = match scene_camera.as_mut() {
                Some(c) => cx.interface.frame_scene(input, c, None, space.as_mut()),
                None => cx
                    .interface
                    .frame_scene(input, &mut Viewer, None, space.as_mut()),
            };
        } else {
            let _ = cx.interface.frame(input, &mut Viewer);
        }
        let drawn_in = states.space_app().map(|app| app.system);
        states.after_draw_current(&mut cx);
        if states.space_app().map(|app| app.system) != drawn_in {
            switches += 1;
        }
        let cursor = (
            states.current() == Some(game_app::client_state::EnvironmentKind::Gameflow),
            cx.interface
                .cursors()
                .current()
                .map_or_else(String::new, |c| {
                    String::from_utf8_lossy(&c.name).to_lowercase()
                }),
        );
        state_frames += 1;
        if state_frames == 30 {
            cursors.push(cursor.clone());
            let ui = cx.interface.ui_mut().expect("the interface");
            windows.push((cursor.0, ui.live_count()));
        }
        enter_next_state(&mut frame, &mut states, &mut cx);
        if states.current() != state {
            state = states.current();
            state_frames = 0;
            cursors.push(cursor);
        }
        drop_recorded_draws(&cx.interface);
        let f = cx.core.frame;
        if std::env::var_os("Z_PIC").is_some() { eprintln!("PICF {f}"); }
        if let Ok(p) = std::env::var("Z_POSE")
            && let Some((x, y)) = p.split_once('-')
            && (x.parse::<u32>().unwrap()..=y.parse::<u32>().unwrap()).contains(&f)
            && let Some(session) = cx.core.session.as_deref()
        {
            let w = session.world_ref();
            let he01 = neuron_core::id::create_id(std::env::var("Z_SYS").unwrap_or("he01".into()).as_bytes());
            for h in w.objects_in(he01) {
                let o = w.get(h).unwrap();
                if matches!(o.kind, game_sim::object::ObjectKind::Solar | game_sim::object::ObjectKind::DynamicAsteroid) { continue; }
                let p = o.engine.position;
                let v = w.velocity(h);
                println!("POSE {f} {:?} {:x} dead {} ({:.4} {:.4} {:.4}) v ({:.4} {:.4} {:.4})", o.kind, o.simple.id, o.dead, p.x, p.y, p.z, v.x, v.y, v.z);
            }
        }
        if std::env::var_os("Z_SP5").is_some() && (192..245).contains(&f) {
            if let Some(w) = cx.core.session.as_deref_mut().map(|s| s.world()) {
                if f == 215 && std::env::var_os("Z_FOUR").is_some() {
                    for _ in 0..4 { let _ = w.rng().rand(); }
                }
                if f == 195 && let Ok(y) = std::env::var("Z_Y12") {
                    let y = f32::from_bits(u32::from_str_radix(&y, 16).unwrap());
                    let h = w.find(12).unwrap();
                    let (mut p, o) = w.get(h).map(|o| (o.engine.position, o.engine.orientation)).unwrap();
                    p.y = y;
                    w.beam_object(h, p, o);
                }
                if f == 210 && let Ok(k) = std::env::var("Z_P19") {
                    let h = w.find(19).unwrap();
                    let (mut p, mut o) = w.get(h).map(|o| (o.engine.position, o.engine.orientation)).unwrap();
                    let up = |v: f32| f32::from_bits(v.to_bits() + 1);
                    match k.as_str() { "none" => {}, "px" => p.x = up(p.x), "py" => p.y = up(p.y), "pz" => p.z = up(p.z),
                        "o12" => o.m[1][2] = up(o.m[1][2]), "o02" => o.m[0][2] = up(o.m[0][2]), "o21" => o.m[2][1] = up(o.m[2][1]), "o11" => o.m[1][1] = up(o.m[1][1]), s => { let a: f64 = s.parse().unwrap(); let (sn, cs) = a.sin_cos(); for r in &mut o.m { let (x, y) = (f64::from(r[0]), f64::from(r[1])); r[0] = (x * cs + y * sn) as f32; r[1] = (y * cs - x * sn) as f32; } } }
                    println!("ARCH19 {:x} com {:?}", w.get(h).map_or(0, |o| o.archetype), w.physical_radius_r(h));
                    println!("ORI19 {:?}", o.m);
                    w.beam_object(h, p, o);
                }
                for id in [12u32, 19] {
                    let Some(h) = w.find(id) else { continue };
                    let o = w.get(h).unwrap();
                    let b = |v: neuron_core::math::Vector| format!("{:08x} {:08x} {:08x}", v.x.to_bits(), v.y.to_bits(), v.z.to_bits());
                    let v = w.velocity(h);
                    let p = o.engine.position;
                    let s = o.as_ship().unwrap();
                    let m = o.engine.orientation.m;
                    println!("ZS f{f} {id} pos {} ({} {} {}) vel {} ({} {} {}) fwd {} beh {:?} thr {:?}", b(p), p.x, p.y, p.z, b(v), v.x, v.y, v.z,
                        b(neuron_core::math::Vector::new(m[0][2], m[1][2], m[2][2])), w.behavior_manager(h).map(|m| m.state.behavior), w.inspect(h).and_then(|i| i.ship).map(|s| format!("{s:?}").chars().take(600).collect::<String>()));
                    let _ = s;
                }
            }
        }
        SPEW_FRAME.store(f, std::sync::atomic::Ordering::Relaxed);
        if let Some(pose) = player_pose(&mut cx) {
            last = Some(pose);
        }
        if let Ok(p) = std::env::var("Z_BOLTS")
            && let Some((x, y)) = p.split_once('-')
            && (x.parse::<u32>().unwrap()..=y.parse::<u32>().unwrap()).contains(&f)
            && let Some(app) = states.space_app()
            && let Some(c) = app.cameras.active_camera()
            && let Some(s) = cx.core.session.as_deref()
        {
            let w = s.world_ref();
            let (cp, m) = (c.camera.world_pos, c.camera.world.m);
            let half = c.base_half_fov_x;
            let screen = |p: neuron_core::math::Vector| {
                let d = [p.x - cp.x, p.y - cp.y, p.z - cp.z];
                let v: Vec<f32> = (0..3).map(|k| (0..3).map(|r| d[r] * m[r][k]).sum()).collect();
                let k = 512.0 / half.to_radians().tan();
                format!("view {:.0} {:.0} {:.0} screen {:.0} {:.0}", v[0], v[1], v[2], 512.0 + v[0] / -v[2] * k, 384.0 - v[1] / -v[2] * k)
            };
            println!("BF {f} half {half} cam {cp:?}");
            for b in &app.weapons.bolts {
                let o = w.get(b.handle);
                println!("BOLT {f} {:?} obj {} last {:?} one_shot {} delay {}", b.key, o.map_or("gone".into(), |o| format!("dead {} arch {:x} {}", o.dead, o.archetype, screen(o.engine.position))), b.last.as_ref().map(|l| (l.0, screen(l.1.translation), l.2)), b.one_shot.is_some(), b.const_effect_delay);
            }
            let ids: Vec<String> = app.weapons.bolts.iter().map(|b| format!("{:?}", b.beam.beam_alloc)).collect();
            for (id, b) in app.effects.beams.iter() {
                let mine = ids.iter().any(|i| *i == format!("Some({id:?})"));
                println!("BEAM {f} {id:?} bolt {mine} {}", format!("{b:?}").chars().take(900).collect::<String>());
            }
            for (id, b) in app.effects.particles.iter() {
                println!("PART {f} {id:?} {}", format!("{:?}", b.base).chars().take(700).collect::<String>());
            }
            for ((h, id), l) in &app.weapons.launchers {
                if let Some(e) = l.muzzle {
                    let o = w.get(*h);
                    println!("MUZZLE {f} {id:?} {e:?} {}", o.map_or("gone".into(), |o| format!("{:x} {}", o.simple.id, screen(o.engine.position))));
                }
            }
            for ((h, id), _) in &app.weapons.sparks {
                let o = w.get(*h);
                println!("SPARK {f} {id:?} {}", o.map_or("gone".into(), |o| format!("{:x} {}", o.simple.id, screen(o.engine.position))));
            }
        }
        if let Ok(p) = std::env::var("Z_JUMP")
            && let Some((x, y)) = p.split_once('-')
            && (x.parse::<u32>().unwrap()..=y.parse::<u32>().unwrap()).contains(&f)
            && let Some(app) = states.space_app()
            && let Some(c) = app.cameras.active_camera()
        {
            let (cp, cm) = (c.camera.world_pos, c.camera.world);
            println!("JCAM {f} {:?} pos {:?} rot {:?}", app.cameras.active(), cp, cm);
            if let Some(tr) = &app.third_person.trace { println!("JSOLVE {f} {tr:?}"); }
            let own = cx.core.link.as_ref().and_then(|l| {
                l.receiver.objects.find(l.receiver.player.character_id, 1).and_then(|(_, o)| o.handle)
            });
            if let (Some(h), Some(s)) = (own, cx.core.session.as_deref()) {
                let w = s.world_ref();
                let o = w.get(h).unwrap();
                println!("JSHIP {f} pos {:?} rot {:?} v {:?}", o.engine.position, o.engine.orientation.m, w.velocity(h));
                if f == y.parse::<u32>().unwrap() {
                    let sys = neuron_core::id::create_id(std::env::var("Z_SYS").unwrap().as_bytes());
                    for h in w.objects_in(sys) {
                        let o = w.get(h).unwrap();
                        let p = o.engine.position;
                        let d = [p.x - cp.x, p.y - cp.y, p.z - cp.z];
                        let m = cm.m;
                        let v: Vec<f32> = (0..3).map(|k| (0..3).map(|r| d[r] * m[r][k]).sum()).collect();
                        println!("JOBJ {f} {:?} id {:x} arch {:x} pos {p:?} view {v:?}", o.kind, o.simple.id, o.archetype);
                    }
                }
            }
        }
        if let Some(app) = states.space_app() {
            stars = app.scene.layer_names();
            camera = (app.cameras.active(), cx.core.cinema.letterbox.target);
            trails.count(app, f);
            let drawn = &app.effects.tractor_beams;
            beams.extend(drawn.first().map(|b| b.lines.len()));
            let jumps = cx.core.link.as_ref().is_some_and(|l| {
                let r = &l.receiver;
                r.jumps.jumping(r.player.character_id)
            });
            jump_flag.push((jumps, cx.core.nn_screen_up));
            let bar = cx.core.nn_main_button;
            if jumps && let Some(ui) = cx.interface.ui_mut() {
                opened_in_jump.0 |= game_app::neuronet::main_button::has_active_panel(ui, bar);
                opened_in_jump.1 |= ui.find_by_name(b"NN_Pause").is_some();
            }
            // The flag as a mission message leaves it that is closed in the
            // jump (`NnMissionMessageDestroy`).
            if name == HOLE_RUN && jumps && jump_flag.iter().filter(|j| j.0).count() == 30 {
                cx.core.nn_screen_up = false;
            }
        }
        // The listener is where the camera the state ticked the mixer with
        // is: space's active camera, a base's room camera (PT73).
        if sounds_ticked {
            let heard = cx.interface.sound_listener().get_position();
            // The intro menu ticks without a camera, as the C++'s
            // (`menu_enter_state.cpp:865`).
            use game_app::client_state::EnvironmentKind;
            let seen = match states.current() {
                Some(EnvironmentKind::Space) => states.space_app().and_then(|app| {
                    app.cameras
                        .active_camera()
                        .map(|c| ("space", c.camera.world_pos.to_words()))
                }),
                Some(EnvironmentKind::Gameflow) => {
                    cx.core.room_camera().map(|c| ("room", c.position))
                }
                _ => None,
            };
            if let Some((kind, at)) = seen {
                if kind == "space" {
                    listener.space += 1;
                } else {
                    listener.room += 1;
                }
                if heard != at {
                    listener
                        .off
                        .push(format!("frame {f} {kind}: {heard:?} != {at:?}"));
                }
            }
        }
        if name.starts_with("m01") {
            let comm = comm_summary(&mut cx);
            if comm != last_comm {
                println!("frame {f}: {comm}");
                last_comm = comm;
            }
        }
        let heading = player_heading(&mut cx);
        if flying_from.is_none() && heading.is_some() && cx.core.location.current_base == 0 {
            flying_from = Some(f);
        }
        if let Some(h) = heading {
            headings.push((f, h));
        }
        if f.is_multiple_of(200) || (press_at..press_at + 400).contains(&f) && f.is_multiple_of(20)
        {
            println!(
                "frame {f}: {}",
                player(&mut cx).unwrap_or_else(|| format!(
                    "no player ship, base {:#x}",
                    cx.core.location.current_base
                ))
            );
        }
        if name.starts_with("m01-rt")
            && let Ok(w) = std::env::var("RT_WATCH")
            && let Some((a, b)) = w.split_once('-')
            && (a.parse().unwrap_or(0)..b.parse().unwrap_or(0)).contains(&f)
            && let Some(link) = cx.core.link.as_ref()
        {
            // The landing's client state, frame by frame (`RT_WATCH=a-b`).
            let r = &link.receiver;
            let ship = r
                .objects
                .find(r.player.character_id, 1)
                .and_then(|(_, o)| o.handle);
            let world = cx.core.session.as_deref_mut().map(|s| s.world());
            let (alive, land) = world.map_or((false, false), |w| {
                (
                    ship.is_some_and(|h| w.get(h).is_some()),
                    ship.is_some_and(|h| w.land_state(h).is_some()),
                )
            });
            println!(
                "LAND {f}: lands {:?} pending {:#x} next {} ship {} alive {alive} land {land}",
                r.lands,
                r.player.pending_land_base,
                r.player.space_next_state,
                ship.is_some()
            );
        }
        if fx_draws && let Some(app) = states.space_app() {
            use neuron_client::render::effects::set::SpaceEffect as _;
            let fx = &app.effects;
            let mut types = std::collections::BTreeMap::<usize, u32>::new();
            for (_, e) in fx.particles.iter() {
                *types.entry(e.base().type_id).or_default() += 1;
            }
            let beams = fx.beams.iter().count();
            // Every 150 frames, and every frame with a large projectile's
            // effect (type 13, PT80's).
            if types.contains_key(&13) || f.is_multiple_of(150) {
                println!(
                    "FX {f}: particles by type {types:?} beams {beams} camera {}",
                    fx.camera.is_some()
                );
            }
        }
        if name == FINALE_RUN {
            fly_at_the_hatch(&mut cx);
        }
        if name.starts_with(FIGHT_JUMP_RUN) && cx.core.frame == 800 {
            go_to_the_gate(&mut cx);
        }
        if name.starts_with(HAIL_RUN) {
            target_a_ship(&mut cx);
        }
        if name.starts_with(HELD_RUN) {
            hold_a_ship(&mut cx, name);
        }
        if let docked @ 1.. = cx.core.location.current_base {
            base = docked;
        }
        if let (Some(link), Some(session)) = (cx.core.link.as_ref(), cx.core.session.as_deref()) {
            let r = &link.receiver;
            let ship = r.player.character_id;
            if r.jumps.player_in_tunnel(ship).is_some()
                && let Some(h) = r.objects.find(ship, 1).and_then(|(_, o)| o.handle)
                && let Some(view) = session.world_ref().inspect(h)
            {
                let v = view.velocity;
                tunnel.push(v.x.hypot(v.y).hypot(v.z));
            }
        }
        if let id @ 1.. = LANDED_SHIP.get()
            && let (Some(link), Some(session)) = (cx.core.link.as_ref(), cx.core.session.as_deref())
        {
            let record = link.receiver.objects.find(id, 1);
            let world = session.world_ref();
            let me = link
                .receiver
                .objects
                .find(link.receiver.player.character_id, 1);
            let target = me.and_then(|(_, o)| world.inspect(o.handle?)?.ship?.target);
            let own_target = target.and_then(|t| Some(world.get(t)?.simple.id));
            let target = own_target == Some(id);
            let listed = world.find_for_client(id).is_some();
            let solid = record
                .and_then(|(_, o)| world.body(o.handle?))
                .and_then(|(system, body)| Some(world.physics(system)?.collision_state(body)));
            let solid = solid == Some(true);
            // The contacts are the player's scanner's list.
            let scans = me.and_then(|(_, o)| o.handle).map(|h| world.scan_list(h));
            let scanned = scans.unwrap_or_default().into_iter().any(|h| {
                let ship = world.get(h);
                ship.is_some_and(|o| o.simple.id == id)
            });
            // The first frame is the server's landing itself.
            if !landing.is_empty() && record.is_some() {
                let seen = [target, scanned, listed, solid];
                for (count, seen) in landing_seen.iter_mut().zip(seen) {
                    *count += usize::from(seen);
                }
            }
            if record.is_none() && (own_target == Some(id) || scanned) {
                left_seen += 1;
            }
            let land = record.and_then(|(_, o)| world.land_state(o.handle?));
            landing_speed = land.map_or(landing_speed, |l| l.speed);
            landing.push(record.map(|(_, o)| {
                let ship = o.handle.and_then(|h| session.world_ref().get(h));
                ship.map_or(neuron_core::math::Vector::ZERO, |o| o.engine.position)
            }));
        }
        if name == MARKS_RUN {
            follow_a_mark(&mut cx, &mut marks);
        }
        if name == JETTISON_RUN {
            drop_cargo(&mut cx, &mut holds);
        }
        if name.starts_with(MINING_RUN) {
            rocks_down = rocks_down.max(hold_a_rock(&mut cx, name == FOREIGN_MINING_RUN));
        }
        if states.space_app().is_some()
            && let Some(session) = cx.core.session.as_deref()
        {
            bullets.count(session.world_ref());
        }
        if name.starts_with("m01-rt") && f.is_multiple_of(150) {
            let app_system = states.space_app().map(|a| a.system);
            if let Some(l) = cx.core.link.as_ref() {
                let ids: Vec<u32> = l
                    .receiver
                    .objects
                    .bucket(game_app::objects::ClientObjectKind::Ship)
                    .map(|(_, o)| o.id)
                    .collect();
                println!(
                    "PLAYER {f}: character_id {:#x} ship ids {ids:x?}",
                    l.receiver.player.character_id
                );
            }
            let client_ships: Vec<game_sim::object::ObjHandle> = cx
                .core
                .link
                .as_ref()
                .map(|l| {
                    l.receiver
                        .objects
                        .bucket(game_app::objects::ClientObjectKind::Ship)
                        .filter_map(|(_, o)| o.handle)
                        .collect()
                })
                .unwrap_or_default();
            if let Some(world) = cx.core.session.as_deref_mut().map(|s| s.world()) {
                let he01 = neuron_core::id::create_id(std::env::var("Z_SYS").unwrap_or("he01".into()).as_bytes());
                let in_db = world
                    .objects_in(he01)
                    .into_iter()
                    .filter(|h| client_ships.contains(h))
                    .count();
                // The system the client's frame steps, how many of its
                // ships are he01's, and the player's position.
                let player_ship = cx.core.link.as_ref().and_then(|l| {
                    l.receiver
                        .objects
                        .find(l.receiver.player.character_id, 1)
                        .and_then(|(_, o)| o.handle)
                });
                let pos = player_ship
                    .and_then(|h| world.get(h))
                    .map(|o| o.engine.position);
                println!(
                    "CLIENT {f}: app.system {app_system:x?} client ships {} he01's {in_db} pos {pos:?}",
                    client_ships.len(),
                );
            }
        }
        for input in inputs_of(f, flying_from) {
            let key = match input {
                ProbeInput::Key(command, down) => {
                    let Some((vk, modifiers)) = key_of(&cx, command) else {
                        println!("frame {f}: command {command:#x} has no binding");
                        continue;
                    };
                    Some((command, down, vk, modifiers))
                }
                ProbeInput::Left { down, at } => {
                    // The window's state as the pump leaves it: the
                    // buttons (`GetClientMouseButtons`) and the cursor.
                    cx.core.mouse_buttons = u32::from(down);
                    if let Some(ui) = cx.interface.ui_mut() {
                        ui.cursor = at;
                    }
                    None
                }
                ProbeInput::Hold { at } => {
                    cx.core.mouse_buttons = 1;
                    if let Some(ui) = cx.interface.ui_mut() {
                        ui.cursor = at;
                    }
                    continue;
                }
            };
            let cursor = cx.interface.ui_mut().map_or((512, 384), |ui| ui.cursor);
            let mut ime = neuron_client::text_input::ime::NoIme;
            let route = KeyRoute {
                events: &cx.core.events,
                keymap: &cx.core.keymap,
                held: &mut cx.core.held_keys,
            };
            let mut now = || 0.0;
            let mut parts = game_app::client::RequestParts {
                link: &mut cx.core.link,
                knowledge_map: cx.core.knowledge_map.as_ref(),
                session: &mut cx.core.session,
                now: &mut now,
                nn_screen_up: &mut cx.core.nn_screen_up,
                cursor_drawn: &mut cx.core.cursor_drawn,
                clock: &mut cx.core.clock,
                multiplayer: cx.core.multiplayer,
                scan_notice: &mut cx.core.scan_notice,
                scan_notice_good: cx.core.scan_notice_good,
                story_star: &mut cx.core.story_star,
                nn_main_button: cx.core.nn_main_button,
                nn_arrival_text: cx.core.nn_arrival_text,
                space: states.space_app(),
                hud_fires: &mut cx.core.hud_fires,
                status_toggles: &mut cx.core.status_toggles,
                services: &cx.core.services,
                events: &cx.core.events,
                location: (cx.core.location.current_base, cx.core.location.current_room),
                nn_voice_requests: &mut cx.core.nn_voice_requests,
                rand: &mut cx.core.location_parts.rand,
                ship_packages: &mut cx.core.ship_packages,
                ship_trader_views: &mut cx.core.ship_trader_views,
                panel_inputs: &cx.core.panel_inputs,
                panel_sources: &mut cx.core.panel_sources,
            };
            let mut serve = |ui: &mut Ui,
                             fx: Option<&mut dyn game_app::fx_host::FxHost>,
                             request: Box<dyn std::any::Any>| {
                parts.serve(ui, fx, request);
            };
            let mut router =
                GameRouter::new(&mut cx.interface, &mut ime, route, cursor, 0).serving(&mut serve);
            let Some((command, down, vk, modifiers)) = key else {
                if let ProbeInput::Left { down, .. } = input {
                    router.mouse_event(neuron_client::input::mouse::MouseEvent::Button {
                        index: 0,
                        down,
                        double_click: false,
                    });
                    pressed.push((f, 0, down, 0, false));
                }
                continue;
            };
            let taken = router.key_event(&KeyEvent {
                kind: KeyEventKind::Key,
                key: vk,
                down,
                repeat: false,
                modifiers: Modifiers(modifiers),
                message: if down { WM_KEYDOWN } else { WM_KEYUP },
                wparam: vk,
                lparam: 0,
            });
            pressed.push((f, command, down, vk, taken));
        }
    }
    println!("keys routed (frame, command, down, vk, taken): {pressed:?}");
    println!(
        "active groups: {:?}",
        cx.core
            .keymap
            .active
            .iter()
            .map(|&g| String::from_utf8_lossy(&cx.core.keymap.groups[g].nickname).into_owned())
            .collect::<Vec<_>>()
    );
    let docked = cx.core.location.current_base != 0;
    println!("probe {name}: docked {docked} at frame {}", cx.core.frame);
    if name.starts_with("m01-rt")
        && let Some(run) = cx.core.oracle.as_ref()
    {
        // The script's player actions as the session log answered them.
        for l in run.script.session().iter().filter(|l| {
            l.contains("\"select ")
                || l.contains("clickat text:")
                || l.contains("\"command ")
                || l.contains("\"screen\"")
        }) {
            println!("SREC {l}");
        }
        // The space exits and landings the client heard.
        if let Some(log) = cx.core.link.as_ref().and_then(|l| l.receiver.log.as_ref()) {
            for l in log.lines().iter().filter(|l| {
                l.contains("Land")
                    || l.contains("Launch")
                    || l.contains("Base")
                    || std::env::var("RT_WATCH").is_ok_and(|w| {
                        w.split_once('-').is_some_and(|(a, b)| {
                            let at = l
                                .strip_prefix("{\"frame\":")
                                .and_then(|r| r.split(',').next())
                                .and_then(|v| v.parse::<u32>().ok())
                                .unwrap_or(0);
                            (a.parse().unwrap_or(0)..b.parse().unwrap_or(0)).contains(&at)
                        })
                    })
            }) {
                println!("IREC {l}");
            }
        }
    }
    let autosave = fs::read(dir.join("Accts").join("SinglePlayer").join("AutoSave.fl"))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if let (Ok(o), Some(run)) = (std::env::var("Z_OUT"), cx.core.oracle.as_mut()) {
        run.out = o.into();
        run.spill = None;
        let log = cx.core.link.as_ref().and_then(|l| l.receiver.log.as_ref());
        run.write(log.map_or(&[][..], |l| l.lines())).unwrap();
    }
    if let Ok(k) = std::env::var("Z_KEEP") {
        copy_dir(&dir, Path::new(&k));
    }
    let _ = fs::remove_dir_all(&dir);
    if name.starts_with("m01")
        && let Some(run) = cx.core.oracle.as_ref()
    {
        println!(
            "mission.jsonl: {} records; first {:?}",
            run.mission.len(),
            run.mission.iter().take(3).collect::<Vec<_>>()
        );
        if name.starts_with("m01-rt") {
            for r in &run.mission {
                println!("MREC {r}");
            }
            for r in &run.rand {
                println!("RREC {r}");
            }
            // PT10: the audio calls along the run (`audio.jsonl`'s lines).
            for r in &run.audio.lines {
                println!("AREC {r}");
            }
        }
    }
    let last = player_pose(&mut cx).or(last);
    let kept_stars = cx.core.star_layers.clone();
    let calls = |method: &str| -> Vec<String> {
        let log = cx.core.link.as_ref().and_then(|l| l.receiver.log.as_ref());
        log.map_or_else(Vec::new, |log| {
            let lines = log.lines().iter();
            lines.filter(|l| l.contains(method)).cloned().collect()
        })
    };
    let loot = calls("SendServerCreateLoot");
    let comms = calls("SendServerSendComm");
    let objectives = calls("SendServerSetMissionObjectives\"");
    let lands = calls("SendServerLand\"");
    let removed = calls("SendServerSetRemoveItem");
    let rocks = cx.core.oracle.as_ref().map_or_else(Vec::new, |run| {
        let lines = run.effects.iter();
        lines
            .filter(|l| l.contains("\"rec\":\"rock\""))
            .cloned()
            .collect()
    });
    let mission = cx
        .core
        .oracle
        .as_ref()
        .map(|run| run.mission.clone())
        .unwrap_or_default();
    ProbeOut {
        docked,
        headings,
        last,
        camera,
        mission,
        loot,
        rocks,
        comms,
        objectives,
        lands,
        removed,
        rocks_down,
        bullets,
        trails,
        switches,
        jump_flag: (jump_flag, cx.core.nn_screen_up),
        opened_in_jump,
        beams,
        holds,
        landing,
        landing_seen,
        left_seen,
        landing_speed,
        tunnel,
        stars: [stars, kept_stars],
        base,
        cursors,
        windows,
        marks,
        autosave,
        listener,
        letterboxed_alerts,
    }
}

/// The player ship's forward axis (the orientation's third column).
fn player_heading<I: game_app::client::Interface, C: neuron_core::time::Clock>(
    cx: &mut ClientContext<'_, I, C>,
) -> Option<[f32; 3]> {
    let link = cx.core.link.as_ref()?;
    let ship = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle)?;
    let world = cx.core.session.as_deref_mut()?.world();
    let m = world.get(ship)?.engine.orientation.m;
    Some([m[0][2], m[1][2], m[2][2]])
}

/// The cruise (Shift+W) and throttle-up (W) keys at `at`: cruise down and
/// up, the throttle held for 300 frames.
fn fly_keys(f: u32, at: u32) -> Vec<(u32, bool)> {
    match f {
        x if x == at => vec![(0x45, true), (0x43, true)],
        x if x == at + 2 => vec![(0x45, false)],
        x if x == at + 300 => vec![(0x43, false)],
        _ => Vec::new(),
    }
}

// The ignored probes below diagnose the owner's report of 2026-12-04 ("after
// the opening cutscene the player is very far away and you cannot really move
// around"). Each plays a new game's opening and finds the player docked at
// the first base by frame 2200, as the C++ does, so they rule out a strand
// from: the frame time (fixed, varying, a 1 s capped frame), the server's
// wall clock with a 3 s stall, Escape during the opening, and the CRT seed.
// The cause was mouse flight's unclaimed press (#505), which
// `the_ship_turns_toward_a_held_left_button_after_the_launch` checks.

/// The oracle's fixed frames, the keys at 3200.
#[test]
#[ignore = "diagnosis of the owner's report; run by hand"]
fn the_player_flies_after_the_opening() {
    fly_probe(
        "fixed",
        &|_| FRAME_SECONDS,
        &|f| fly_keys(f, 3200),
        None,
        RAND_SEED,
        9600,
    );
}

/// The owner's hang of a few seconds in the opening's second scene: one
/// frame of the client's cap (1 s, `kMaxFps` 1) where the transport's
/// cutscene runs, at frame 500.
#[test]
#[ignore = "diagnosis of the owner's report; run by hand"]
fn the_player_flies_after_a_hitch_in_the_opening() {
    fly_probe(
        "hitch",
        &|f| if f == 500 { 1.0 } else { FRAME_SECONDS },
        &|f| fly_keys(f, 3200),
        None,
        RAND_SEED,
        9600,
    );
}

/// A frame time that varies as a real machine's: 1/60, 1/20 and 1/45 s in
/// turn.
#[test]
#[ignore = "diagnosis of the owner's report; run by hand"]
fn the_player_flies_with_a_varying_frame_time() {
    fly_probe(
        "varying",
        &|f| [1.0 / 60.0, 1.0 / 20.0, 1.0 / 45.0][(f % 3) as usize],
        &|f| fly_keys(f, 3200),
        None,
        RAND_SEED,
        9600,
    );
}

/// Escape (`USER_CANCEL`) pressed during the opening, at frames 600, 1200
/// and 1800.
#[test]
#[ignore = "diagnosis of the owner's report; run by hand"]
fn the_player_flies_after_escape_in_the_opening() {
    fly_probe(
        "escape",
        &|_| FRAME_SECONDS,
        &|f| {
            let mut keys = fly_keys(f, 3200);
            if [600, 1200, 1800].contains(&f) {
                keys.push((0x0f, true));
            }
            if [601, 1201, 1801].contains(&f) {
                keys.push((0x0f, false));
            }
            keys
        },
        None,
        RAND_SEED,
        9600,
    );
}

/// The owner's hang on the real clock: the server's frame reads the wall
/// clock as the game's does, each frame taking its time, and frame 500
/// stalls for 3 s, which the client sees as its cap (1 s) and the server's
/// game time whole.
#[test]
#[ignore = "diagnosis of the owner's report; run by hand"]
fn the_player_flies_after_a_wall_clock_hang_in_the_opening() {
    fly_probe(
        "wall-hang",
        &|f| if f == 500 { 1.0 } else { FRAME_SECONDS },
        &|f| fly_keys(f, 3200),
        Some(&|f| if f == 500 { 3.0 } else { FRAME_SECONDS }),
        RAND_SEED,
        9600,
    );
}

/// The real game seeds the CRT generator from the time: the opening with
/// five other seeds docks the player by frame 2700 each time.
#[test]
#[ignore = "diagnosis of the owner's report; run by hand"]
fn the_opening_docks_with_other_seeds() {
    for seed in [1, 0x1234, 0xdead_beef, 0x6000_0001, 0x7fff_ffff] {
        let docked = fly_probe(
            &format!("seed-{seed:#x}"),
            &|_| FRAME_SECONDS,
            &|_| Vec::new(),
            None,
            seed,
            2700,
        );
        assert!(
            docked,
            "seed {seed:#x}: the player is not docked at frame 2700"
        );
    }
}

/// The owner's "you cannot really move around" (2026-12-04) after #505
/// (`NnMainButtonOnUnclaimedMouse`): launched from a base, the player holds
/// the left button on empty space right of and above the screen's centre
/// through the real router, as the window's pump routes the press; mouse
/// flight steers the ship toward the cursor, so its heading turns.
#[test]
fn the_ship_turns_toward_a_held_left_button_after_the_launch() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-steer-{}", std::process::id()));
    let made = launch_user(&dir);
    let script = "\
waitscreen menu 1 900
wait 90
click text:LOAD GAME
waitscreen menu 18 300
wait 60
row CharSelDesc 0
click LoadCharacter
waitscreen client 3 900
wait 300
clickat RoomControl2
waitscreen client 2 1500
wait 900
quit
";
    // Held from 150 frames after the player first flies in space, for
    // 150 frames, at (800, 250) on the 1024 x 768 surface.
    const AFTER: u32 = 150;
    const HOLD: u32 = 150;
    let out = fly_probe_with(
        "steer",
        script,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|f, flying| {
            let Some(from) = flying else {
                return Vec::new();
            };
            let at = (800, 250);
            if f == from + AFTER {
                vec![ProbeInput::Left { down: true, at }]
            } else if f > from + AFTER && f < from + AFTER + HOLD {
                // The button stays down: the pump's state each frame.
                vec![ProbeInput::Hold { at }]
            } else if f == from + AFTER + HOLD {
                vec![ProbeInput::Left { down: false, at }]
            } else {
                Vec::new()
            }
        },
        None,
        RAND_SEED,
        6000,
    );
    let _ = fs::remove_dir_all(&dir);
    let first = out
        .headings
        .iter()
        .find(|(_, h)| h.iter().any(|v| *v != 0.0))
        .map(|(f, _)| *f);
    let Some(start) = first else {
        panic!("the player never flew in space");
    };
    let at = |frame: u32| {
        out.headings
            .iter()
            .find(|(f, _)| *f == frame)
            .map(|(_, h)| *h)
    };
    let before = at(start + AFTER).expect("the heading as the press starts");
    let after = at(start + AFTER + HOLD).expect("the heading as the press ends");
    let dot = f64::from(before[0]) * f64::from(after[0])
        + f64::from(before[1]) * f64::from(after[1])
        + f64::from(before[2]) * f64::from(after[2]);
    let degrees = dot.clamp(-1.0, 1.0).acos().to_degrees();
    println!("heading {before:?} -> {after:?}: turned {degrees:.2} degrees");
    assert!(
        degrees > 1.0,
        "the ship did not turn toward the held cursor: {degrees:.3} degrees"
    );
}

/// Mission 1's first launch (the owner's play test of 2026-12-04): the
/// launch save with `[StoryInfo]` naming `Mission_01a`, the mission
/// accepted and `spe_initialize_end` its only active trigger, as
/// `mrp_accept` leaves it in the base. The launch tab then enters space,
/// whose `start_init` parks the player at (5000, -5000, -25000) and idles
/// it while `fauxP1` flies the cut scenes; the comms' `CommComplete`s
/// advance them to `com_prepcockpit`, which moves the player next to the
/// convoy and releases it.
fn m01_user(dir: &Path) -> PathBuf {
    let made = launch_user(dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let mut text = fs::read(&save).expect("the launch save");
    let trigger = neuron_core::id::create_id(b"spe_initialize_end").cast_signed();
    text.extend_from_slice(
        format!(
            "\n[StoryInfo]\nship_bought = false\nMission = Mission_01a\nMissionNum = 1\n\
             delta_worth = -1.000000\ndebug = 0\n\n[MissionState]\nmission_accepted = true\n\n\
             [TriggerSave]\ntrigger = {trigger}\n"
        )
        .as_bytes(),
    );
    fs::write(&save, text).expect("the mission save");
    made
}

/// The run of [`m01_user`]'s save: loaded, launched from the Cityscape's
/// launch tab, then 9000 frames in space. The engine loads the sound
/// tables and voice profiles as the client's start-up does
/// (`load_sound_tables`); `m01-absent` marks its device as failed. The
/// comm inboxes, channels and ships are printed as they change.
fn m01_probe(name: &str) -> ProbeOut {
    let dir = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
    let made = m01_user(&dir);
    let script = "\
waitscreen menu 1 900
wait 90
click text:LOAD GAME
waitscreen menu 18 300
wait 60
row CharSelDesc 0
click LoadCharacter
waitscreen client 3 900
wait 300
clickat RoomControl2
waitscreen client 2 1500
wait 9000
quit
";
    let out = fly_probe_with(
        name,
        script,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|_, _| Vec::new(),
        None,
        RAND_SEED,
        12000,
    );
    let _ = fs::remove_dir_all(&dir);
    out
}

/// The owner's report of 2026-12-04: after Mission 1's first launch the
/// player stayed parked in empty space. With the voice profiles loaded,
/// the comms complete and `com_prepcockpit` moves the player to
/// (-34680, -110, -26410) and clears its idle directive. Without them
/// `HUD_Receiver::Dispatch` drops every comm without a `CommComplete`
/// (as the C++ does) and the player stays at the parked point.
#[test]
fn mission_1s_first_launch_reaches_the_cockpit() {
    let out = m01_probe("m01");
    if out.docked && out.headings.is_empty() {
        return;
    }
    let (at, directive) = out.last.expect("the player's ship in space");
    let near = (f64::from(at[0]) + 34680.0).abs() < 100.0
        && (f64::from(at[1]) + 110.0).abs() < 100.0
        && (f64::from(at[2]) + 26410.0).abs() < 100.0;
    assert!(near, "com_prepcockpit moves the player: at {at:?}");
    assert_eq!(directive, [0, 0, 0], "the player is released");
    // PT10, the owner's stall: `tm_releaseP1`'s `Act_RevertCam` reaches
    // the client as `SendServerRevertCamera`, which leaves the opening's
    // script camera and its letterbox for the player's camera.
    let (mode, letterbox) = out.camera;
    assert!(
        mode.is_some_and(|m| m != game_app::space_camera::SpaceCameraMode::Script),
        "the player's camera is back: {mode:?}"
    );
    assert_eq!(letterbox, 0.0, "the letterbox is gone");
    let [lit, drawn] = out.letterboxed_alerts;
    assert!(lit > 100, "the opening's letterbox was up: {lit} frames");
    assert_eq!(drawn, 0, "an alert was drawn over the letterbox (PT190)");
    // PT73: the base frame ticks the mixer with the room camera
    // (`gameflow.cpp:373`) and space with its active camera
    // (`space_state.cpp:1101`), so the listener is at the camera each
    // frame, not where the manager started it.
    let l = &out.listener;
    assert!(l.room > 0 && l.space > 0, "both states ticked: {l:?}");
    assert!(
        l.off.is_empty(),
        "the listener left the camera: {:?}",
        &l.off[..l.off.len().min(5)]
    );
}

/// The mining run's name, and the one whose shots are made another's.
const MINING_RUN: &str = "m01-mining";
const FOREIGN_MINING_RUN: &str = "m01-mining-foreign";

/// Holds the first active dynamic asteroid 80 m before the player's ship,
/// at rest: the rocks drift past too fast and too wide for a script's aim.
/// With `foreign` the player's bullets in flight get another owner. The
/// number of rocks out of play comes back.
fn hold_a_rock<I: game_app::client::Interface, C: neuron_core::time::Clock>(
    cx: &mut ClientContext<'_, I, C>,
    foreign: bool,
) -> usize {
    let rocks: Vec<_> = cx
        .core
        .entry_fields
        .fields
        .iter()
        .flat_map(|f| &f.dynamic)
        .filter_map(|m| m.slots.as_ref())
        .flatten()
        .flatten()
        .copied()
        .collect();
    let down = rocks.iter().filter(|r| r.placed && !r.active).count();
    let Some(player) = cx
        .core
        .link
        .as_ref()
        .map(|l| l.receiver.player.character_id)
    else {
        return down;
    };
    let ship = cx
        .core
        .link
        .as_ref()
        .and_then(|l| l.receiver.objects.find(player, 1))
        .and_then(|(_, o)| o.handle);
    let world = cx.core.session.as_deref_mut().map(|s| s.world());
    let (Some(ship), Some(world)) = (ship, world) else {
        return down;
    };
    if foreign {
        for h in world.objects_in(neuron_core::id::create_id(b"he01")) {
            if let Some(shot) = world.get_mut(h).and_then(|o| o.as_projectile_mut())
                && shot.owner_id == player
            {
                shot.owner_id = 0x7777;
            }
        }
    }
    if let Some(rock) = rocks.iter().find(|r| r.active)
        && let Some(o) = world.get(ship)
    {
        let (p, m) = (o.engine.position, o.engine.orientation.m);
        let ahead = neuron_core::math::Vector::new(
            p.x - 80.0 * m[0][2],
            p.y - 80.0 * m[1][2],
            p.z - 80.0 * m[2][2],
        );
        world.beam_object(rock.handle, ahead, neuron_core::math::Matrix::IDENTITY);
    }
    down
}

/// Forty shots at the rocks held before the ship.
fn mining_script() -> String {
    let mut script = "waitscreen menu 1 900\nwait 90\nclick text:LOAD GAME\n\
                      waitscreen menu 18 300\nwait 60\nrow CharSelDesc 0\n\
                      click LoadCharacter\nwaitscreen client 2 900\nwait 60\n"
        .to_owned();
    for _ in 0..40 {
        script += "fire 80\nwait 10\n";
    }
    script + "quit\n"
}

/// `script` from a save in space in he01's debris field at Detroit
/// (`Zone_he01_Detroit_debris_001`, one crate of scrap metal in three
/// rocks); `None` without the game's data.
fn mine(name: &str, script: &str) -> Option<ProbeOut> {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
    let made = launch_user(&dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let text = fs::read(&save).expect("the launch save");
    let mut out = Vec::new();
    for line in text.split(|&b| b == b'\n') {
        let key = line.split(|&b| b == b'=').next().unwrap_or_default();
        if key.trim_ascii() == b"base" {
            out.extend_from_slice(b"pos = -53865, 0, 4297\nrotate = 0, 0, 0");
        } else {
            out.extend_from_slice(line);
        }
        out.push(b'\n');
    }
    fs::write(&save, out).expect("the save in space");
    let run = fly_probe_with(
        name,
        script,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|_, _| Vec::new(),
        None,
        RAND_SEED,
        9000,
    );
    let _ = fs::remove_dir_all(&dir);
    Some(run)
}

/// PT94: the player mines. Each rock shot is out of play, and some give a
/// crate, which the server makes (`IServer::MineAsteroid`, loot of kind 3
/// from nobody) and the client hears of.
#[test]
fn a_shot_asteroid_gives_loot() {
    let Some(run) = mine(MINING_RUN, &mining_script()) else {
        return;
    };
    assert!(run.rocks_down > 0, "no rock went out of play");
    let mined = run
        .loot
        .iter()
        .filter(|l| l.contains("\"OwnerId\":0,\"Kind\":3,"))
        .count();
    assert!((1..40).contains(&mined), "{mined} crates: {:?}", run.loot);
}

/// The oracle's `mine_rock.txt` (PT94) shoots five rocks down and gets
/// ore, so its run beside the C++ client compares loot rolls that give
/// something; the tractor beam then takes the crates in (PT110).
#[test]
fn the_rock_script_gives_loot() {
    let script = include_str!("../../../CppSource/OutpostFrontier/oracle/mine_rock.txt");
    let Some(run) = mine("m01-rock", script) else {
        return;
    };
    let slot = |l: &String| field(l, "slot").parse::<i32>().expect("a slot");
    let slots: Vec<(String, i32)> = run
        .rocks
        .iter()
        .map(|l| (field(l, "zone").to_owned(), slot(l)))
        .collect();
    // Each line finds a rock; one still up is the first active one again (a
    // crate of an earlier rock can take the shot).
    assert_eq!(slots.len(), 5, "{slots:?}");
    assert!(slots.iter().all(|s| s.1 >= 0), "{slots:?}");
    let held: std::collections::BTreeSet<_> = slots.iter().collect();
    assert!(held.len() > 2, "{slots:?}");
    assert!(!run.loot.is_empty(), "no crate");
    // PT110: the beam takes the crates in at the end, up for the second the
    // script's two dumps of it fall in.
    assert!((25..40).contains(&run.beams.len()), "{:?}", run.beams);
}

/// PT104: no bullet stays in the world once it has hit or its life is over,
/// the player's or another's (ships fight near the field).
/// The first shots hit the rocks held before the ship; when all fifteen are
/// out of play the others miss.
#[test]
fn a_spent_bullet_leaves_the_world() {
    let script = mining_script().replace("quit\n", "wait 60\nquit\n");
    let Some(run) = mine("m01-mining-bullets", &script) else {
        return;
    };
    assert!(run.rocks_down > 0, "no shot hit");
    let count = &run.bullets;
    assert!(count.most > 0, "{count:?}");
    assert_eq!(count.kept, 0, "{count:?}");
    // PT153: the beam of a shot that hit is gone in the frame of the hit;
    // that of one that missed fades where the shot ended.
    let trails = &run.trails;
    println!("{} hits, {} faded", trails.hits, trails.fading);
    assert!(trails.hits > 0 && trails.fading > 0, "{trails:?}");
    assert_eq!(trails.hits_shown, 0, "{trails:?}");
}

/// PT94: a rock shot by another is out of play as well and gives nothing.
#[test]
fn an_asteroid_shot_by_another_gives_nothing() {
    let Some(run) = mine(FOREIGN_MINING_RUN, &mining_script()) else {
        return;
    };
    assert!(run.rocks_down > 0, "no rock went out of play");
    assert!(run.loot.is_empty(), "{:?}", run.loot);
}

type GameCx<'a> = ClientContext<'a, Engine<RecordingBackend>, ManualClock>;

/// The game as a player has it, without a script: clicks and keys go through
/// the window's router.
struct Played<'g, 'a> {
    states: &'g mut game_app::client_state::ClientStates<GameCx<'a>>,
    cx: &'g mut GameCx<'a>,
    frame: FrameState,
}

impl Played<'_, '_> {
    fn ui(&mut self) -> &mut Ui {
        self.cx.interface.ui_mut().expect("the interface")
    }

    fn frames(&mut self, count: u32) {
        for _ in 0..count {
            update_client_frame(&mut self.frame, self.states, self.cx, FRAME_SECONDS);
            let sounds_ticked = std::mem::take(&mut self.cx.core.sounds_ticked);
            let input = FrameInput {
                ui_updated: true,
                sounds_ticked,
                materials_ticked_by_states: true,
                ..FrameInput::idle(FRAME_SECONDS)
            };
            let _ = self.cx.interface.frame(input, &mut Viewer);
            // As `run` does: a jump's switch and a finished camera's end are
            // after the draw.
            self.states.after_draw_current(self.cx);
            enter_next_state(&mut self.frame, self.states, self.cx);
            drop_recorded_draws(&self.cx.interface);
        }
    }

    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        for _ in 0..1500 {
            if done(self) {
                return;
            }
            self.frames(1);
        }
        panic!("no {what}");
    }

    /// Whether a control of this name, or with this text, shows.
    fn shows(&mut self, spec: &str) -> bool {
        use game_app::oracle::tree;
        let ui = self.ui();
        let Ok(target) = tree::resolve_target(ui, spec) else {
            return false;
        };
        tree::flatten_all(ui)
            .iter()
            .any(|n| n.id == target && n.visible)
    }

    /// The window's router over the cursor, with the requests served.
    fn route(&mut self, f: &mut dyn FnMut(&mut game_app::input_router::GameRouter<'_>)) {
        let cursor = self.ui().cursor;
        let cx = &mut *self.cx;
        let mut ime = neuron_client::text_input::ime::NoIme;
        cx.core.publish_script_events();
        let route = game_app::input_router::KeyRoute {
            events: &cx.core.events,
            keymap: &cx.core.keymap,
            held: &mut cx.core.held_keys,
        };
        let mut now = || 0.0;
        let mut parts = game_app::client::RequestParts {
            link: &mut cx.core.link,
            knowledge_map: cx.core.knowledge_map.as_ref(),
            session: &mut cx.core.session,
            now: &mut now,
            nn_screen_up: &mut cx.core.nn_screen_up,
            cursor_drawn: &mut cx.core.cursor_drawn,
            clock: &mut cx.core.clock,
            multiplayer: cx.core.multiplayer,
            scan_notice: &mut cx.core.scan_notice,
            scan_notice_good: cx.core.scan_notice_good,
            story_star: &mut cx.core.story_star,
            nn_main_button: cx.core.nn_main_button,
            nn_arrival_text: cx.core.nn_arrival_text,
            space: self.states.space_app(),
            hud_fires: &mut cx.core.hud_fires,
            status_toggles: &mut cx.core.status_toggles,
            services: &cx.core.services,
            events: &cx.core.events,
            location: (cx.core.location.current_base, cx.core.location.current_room),
            nn_voice_requests: &mut cx.core.nn_voice_requests,
            rand: &mut cx.core.location_parts.rand,
            ship_packages: &mut cx.core.ship_packages,
            ship_trader_views: &mut cx.core.ship_trader_views,
            panel_inputs: &cx.core.panel_inputs,
            panel_sources: &mut cx.core.panel_sources,
        };
        let mut serve = |ui: &mut Ui,
                         fx: Option<&mut dyn game_app::fx_host::FxHost>,
                         request: Box<dyn std::any::Any>| {
            parts.serve(ui, fx, request);
        };
        f(&mut game_app::input_router::GameRouter::new(
            &mut cx.interface,
            &mut ime,
            route,
            cursor,
            0,
        )
        .serving(&mut serve));
        cx.core.apply_script_events();
    }

    /// The left button pressed and released on a control, the pointer moved
    /// there first.
    fn click(&mut self, spec: &str) {
        self.until(spec, |g| g.shows(spec));
        // The window's slide or growth over.
        self.frames(30);
        let at = game_app::oracle::tree::aim_at(self.ui(), spec).expect(spec);
        self.click_at(at);
    }

    /// The left button pressed and released with the cursor at a pixel.
    fn click_at(&mut self, at: (i32, i32)) {
        use neuron_client::input::mouse::MouseEvent;
        self.ui().cursor = at;
        self.route(&mut |router| router.mouse_event(MouseEvent::Moved));
        self.frames(2);
        for down in [true, false] {
            self.route(&mut |router| {
                router.mouse_event(MouseEvent::Button {
                    index: 0,
                    down,
                    double_click: false,
                });
            });
            self.frames(1);
        }
        self.frames(5);
    }

    /// A command's key pressed and released.
    fn key(&mut self, command: u32) {
        use neuron_client::input::keyboard::{
            KeyEvent, KeyEventKind, Modifiers, WM_KEYDOWN, WM_KEYUP,
        };
        let commands = &self.cx.core.keymap.commands;
        let binding = commands
            .iter()
            .find(|c| c.nickname_id == command)
            .and_then(|c| c.bindings.first())
            .expect("a key");
        let (key, modifiers) = (binding.virtual_key.cast_unsigned(), binding.modifiers);
        for down in [true, false] {
            self.route(&mut |router| {
                router.key_event(&KeyEvent {
                    kind: KeyEventKind::Key,
                    key,
                    down,
                    repeat: false,
                    modifiers: Modifiers(modifiers),
                    message: if down { WM_KEYDOWN } else { WM_KEYUP },
                    wparam: key,
                    lparam: 0,
                });
            });
        }
        self.frames(5);
    }

    fn kind(&self) -> Option<game_app::client_state::EnvironmentKind> {
        self.states.current()
    }

    /// The save of the Load Game page's first row loaded into its base.
    fn load_the_first(&mut self) {
        self.press_load();
        self.in_the_base();
    }

    /// The Load Game page's first row loaded (the menu's own controls
    /// pressed as a script does).
    fn press_load(&mut self) {
        use game_app::oracle::tree;
        tree::click(self.ui(), "text:LOAD GAME").expect("the button");
        self.until("the list", |g| g.shows("CharSelDesc"));
        self.frames(60);
        tree::row(self.ui(), "CharSelDesc 0").expect("the row");
        tree::click(self.ui(), "LoadCharacter").expect("the button");
    }

    /// The base with its server running.
    fn in_the_base(&mut self) {
        self.until("the base", |g| {
            g.kind() == Some(game_app::client_state::EnvironmentKind::Gameflow)
                && g.cx.core.location.current_room != 0
        });
        self.frames(60);
        assert!(!self.cx.core.clock.server_tick_paused());
    }

    /// The pause menu by its key.
    fn pause(&mut self) {
        self.until("the pause menu", |g| {
            g.key(game_app::hud_events::USER_PAUSE);
            g.shows("PauseButtonBox0")
        });
        assert!(self.cx.core.clock.server_tick_paused());
    }

    /// The game goes on: no window, the server's tick runs.
    fn goes_on(&mut self, window: &str) {
        assert!(!self.shows(window), "{window} still shows");
        assert!(!self.cx.core.clock.server_tick_paused());
        assert_eq!(
            self.kind(),
            Some(game_app::client_state::EnvironmentKind::Gameflow)
        );
    }

    /// The save window's row pressed.
    fn pick(&mut self, row: i32) {
        use neuron_client::ui::controls::list_box::ListBox;
        let window = b"NN_LoadSave";
        let ui = self.ui();
        let list = game_app::oracle::tree::flatten_all(ui)
            .iter()
            .map(|n| n.id)
            .find(|&n| {
                let parent = ui.parent(n).and_then(|p| ui.node(p));
                parent.is_some_and(|p| p.name() == window) && ui.widget::<ListBox>(n).is_some()
            })
            .expect("the saves' list");
        ui.widget_mut::<ListBox>(list).unwrap().hover_index = row;
        ui.mouse_event(list, neuron_client::ui::message::MouseButton::LEFT_DOWN);
        self.frames(2);
    }

    /// The main menu, with a server of its own.
    fn at_the_menu(&mut self) {
        self.until("the main menu", |g| {
            g.kind() == Some(game_app::client_state::EnvironmentKind::IntroFocus)
                && g.shows("text:LOAD GAME")
        });
        assert!(!self.cx.core.quit_posted);
        assert!(!self.cx.core.clock.server_tick_paused());
        self.frames(60);
    }
}

/// The game started without a script on the user folder `user` and played by
/// `play`; `servers` counts the servers it starts.
fn play_game(user: &Path, servers: &std::cell::Cell<u32>, play: &dyn Fn(&mut Played<'_, '_>)) {
    play_game_with(engine(), user, servers, play);
}

/// [`play_game`] on an engine.
fn play_game_with(
    engine: Engine<RecordingBackend>,
    user: &Path,
    servers: &std::cell::Cell<u32>,
    play: &dyn Fn(&mut Played<'_, '_>),
) {
    let mut start = |request: &LocalServerRequest| -> Option<(Box<dyn Session>, LocalClientEnd)> {
        servers.set(servers.get() + 1);
        let info = LocalStartupInfo {
            install_dir: request.install_dir.clone(),
            user_data: request.user_data.clone(),
            seed: request.seed,
        };
        let (session, client) =
            start_local_server(&info, RealClock::Fixed).expect("the server starts on outdir");
        Some((Box::new(session), client))
    };
    let mut t = 0.0;
    let mut cx = ClientContext::new(
        engine,
        ClientTiming::new(ManualClock::new(Some(1000))),
        None,
        &mut start,
        LocalServerRequest {
            install_dir: outdir(),
            user_data: user.to_path_buf(),
            seed: RAND_SEED,
            oracle: false,
        },
        Box::new(move || {
            t += 0.001;
            t
        }),
    );
    // The HUD, as `run` sets its file.
    let ini = fs::read(outdir().join("OutpostFrontier.ini")).ok();
    let config = game_app::startup_config::StartupConfig::load(ini.clone(), &[]);
    cx.core.hud_ini = ini
        .as_deref()
        .and_then(|ini| game_app::hud::hud_ini(ini, &config.data_path));
    let mut states = client_states();
    states.enter(&mut cx, ClientStateId::Intro.raw());
    let ui = cx.interface.ui_mut().expect("the interface");
    let group = cx.core.keymap.register_group(
        b"IDR_ALWAYS_PRESENT",
        &mut KeyMapData(ui.services.as_mut()),
        &mut |_, _, _| {},
    );
    assert_eq!(group, GroupResult::Done);
    let mut game = Played {
        states: &mut states,
        cx: &mut cx,
        frame: FrameState::default(),
    };
    play(&mut game);
}

/// PT111: every button of the pause menu and of the save window, pressed
/// with the mouse in a game without a script, and what follows.
#[test]
fn the_pause_menu_and_the_save_window_work_without_a_script() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-played-{}", std::process::id()));
    let made = launch_user(&dir);
    let servers = std::cell::Cell::new(0);
    let saves = || {
        let folder = fs::read_dir(made.join("Accts").join("SinglePlayer")).expect("the saves");
        folder.count()
    };
    play_game(&made, &servers, &|game| {
        game.at_the_menu();
        game.load_the_first();

        // The pause menu: resume, save, load, options, quit.
        game.pause();
        game.click("PauseButtonBox0");
        game.goes_on("PauseButtonBox0");
        for (row, button) in [(1, "LoadSave_SaveGame"), (2, "LoadSave_LoadGame")] {
            game.pause();
            game.click(&format!("PauseButtonBox{row}"));
            assert!(game.shows(button), "row {row}");
            assert!(game.cx.core.clock.server_tick_paused());
            game.click("LoadSave_ResumeGame");
            game.goes_on("LoadSave_ResumeGame");
        }
        game.pause();
        game.click("PauseButtonBox3");
        assert!(game.shows("AudioButton"), "the options");
        // The column's last button leads back into the game.
        game.click("MainMenuButton");
        game.until("the game", |g| !g.shows("AudioButton"));
        game.goes_on("AudioButton");
        game.pause();
        game.click("PauseButtonBox4");
        game.click("Confirm_delBtnNo");
        assert!(!game.shows("Confirm_delBtnNo"));
        assert!(game.shows("PauseButtonBox4"), "a no keeps the menu");
        game.click("PauseButtonBox4");
        game.click("Confirm_delBtnYes");
        game.at_the_menu();

        // The save window: save, delete, load, main menu.
        game.load_the_first();
        let before = saves();
        game.pause();
        game.click("PauseButtonBox1");
        game.click("LoadSave_SaveGame");
        game.until("the new save", |_| saves() == before + 1);
        if game.shows("LoadSave_ResumeGame") {
            game.click("LoadSave_ResumeGame");
        }
        game.goes_on("LoadSave_ResumeGame");
        game.pause();
        game.click("PauseButtonBox1");
        game.pick(0);
        game.click("LoadSave_Delete");
        game.click("Confirm_delBtnYes");
        game.until("the save's end", |_| saves() == before);
        game.click("LoadSave_ResumeGame");
        game.goes_on("LoadSave_ResumeGame");
        let before = servers.get();
        game.pause();
        game.click("PauseButtonBox2");
        game.pick(0);
        game.click("LoadSave_LoadGame");
        game.until("another server", |_| servers.get() != before);
        game.in_the_base();
        for yes in [false, true] {
            game.pause();
            game.click("PauseButtonBox1");
            game.click("LoadSave_MainMenu");
            game.click(if yes {
                "Confirm_delBtnYes"
            } else {
                "Confirm_delBtnNo"
            });
            if !yes {
                assert!(game.shows("LoadSave_MainMenu"), "a no keeps the window");
                game.click("LoadSave_ResumeGame");
                game.goes_on("LoadSave_ResumeGame");
            }
        }
        game.at_the_menu();
    });
    let _ = fs::remove_dir_all(&dir);
}

/// PT136 through the game's own start: the client loads a save in he02, so
/// its in-process server (`startup_single_player`) makes the system's
/// planets. California Minor has the sphere its atmosphere's material gives
/// it (1.025 times 2500 m), and the server's query for solars finds it
/// where the C++ client's spawn search does (its run sp3, recording
/// 51298688093, the fifth place).
#[test]
fn a_planet_has_its_atmospheres_sphere_in_a_loaded_game() {
    use game_sim::object::KindData;
    use neuron_core::id::create_id;
    use neuron_core::math::Vector;

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-planet-{}", std::process::id()));
    let made = launch_user(&dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let mut text = Vec::new();
    for line in fs::read(&save)
        .expect("the launch save")
        .split_inclusive(|&b| b == b'\n')
    {
        let key = line.split(|&b| b == b'=').next().unwrap_or_default();
        text.extend_from_slice(match key.trim_ascii() {
            b"system" => b"system = he02\n",
            b"base" => b"pos = 3575, 0, 37267\nrotate = 0, 0, 0\n",
            _ => line,
        });
    }
    fs::write(&save, text).expect("the save in space");
    play_game(&made, &std::cell::Cell::new(0), &|game| {
        game.at_the_menu();
        game.press_load();
        game.until("space", |g| {
            g.kind() == Some(game_app::client_state::EnvironmentKind::Space)
        });
        game.frames(60);
        let system = create_id(b"he02");
        let session = game.cx.core.session.as_deref().expect("the server");
        let world = session.world_ref();
        let california = world
            .objects_in(system)
            .into_iter()
            .find(|&h| {
                matches!(world.get(h).map(|o| &o.data), Some(KindData::Solar(s))
                    if s.nickname == create_id(b"he02_02"))
            })
            .expect("Planet California Minor");
        assert_eq!(world.centered_radius(california).map(|r| r.0), Some(2562.5));
        let [distance, turn] = [24821.0, 29830.0].map(|draw: f64| draw / 32768.0);
        let (distance, turn) = (distance.sqrt() * 2000.0, turn * std::f64::consts::TAU);
        let place = Vector::new(
            (3575.0 + turn.sin() * distance) as f32,
            0.0,
            (37265.0 + turn.cos() * distance) as f32,
        );
        let found = world.solars_in_sphere(system, place, 200.0);
        assert!(found.expect("the server's query").contains(&california));
    });
    let _ = fs::remove_dir_all(&dir);
}

/// PT159: in single player the level the server sets is told on the banner.
#[test]
fn a_new_level_is_told() {
    use game_app::neuronet::mission_objective;
    use game_sim::protocol::ToClient;
    use game_sim::protocol::to_client::MiscObjUpdate;

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-level-{}", std::process::id()));
    let made = launch_user(&dir);
    play_game(&made, &std::cell::Cell::new(0), &|game| {
        game.at_the_menu();
        game.press_load();
        game.in_the_base();
        let link = game.cx.core.link.as_mut().expect("the server");
        let player = link.receiver.login.connection_id;
        let level = MiscObjUpdate {
            flags: 0x44,
            field_24: player,
            field_2c: 7,
            ..MiscObjUpdate::default()
        };
        link.receiver
            .deliver(None, player, ToClient::Server(level.into()));
        game.until("the banner", |g| mission_objective::find(g.ui()).is_some());
        let shown = "You have advanced to level 7!";
        game.until("its text", |g| g.shows(&format!("text:{shown}")));
        assert_eq!(game.cx.core.story_star.rank_up, 0);
        // It goes by itself and is not said again.
        game.until("its end", |g| mission_objective::find(g.ui()).is_none());
        game.frames(120);
        assert!(mission_objective::find(game.ui()).is_none());
    });
    let _ = fs::remove_dir_all(&dir);
}

/// PT164: a base's load makes the story star forget its last objective, so
/// its key shows nothing.
#[test]
fn a_landing_forgets_the_objective() {
    use game_app::neuronet::mission_objective;
    use game_sim::protocol::fmtstr::FmtStr;

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-objective-{}", std::process::id()));
    let made = launch_user(&dir);
    play_game(&made, &std::cell::Cell::new(0), &|game| {
        game.at_the_menu();
        game.press_load();
        // An objective from before the landing, kept over the state's end as
        // the death window's Respawn keeps it: the base's load forgets it.
        game.cx.core.story_star.keep_pending = true;
        game.cx.core.story_star.last_objective = FmtStr::new(0x3d4);
        game.cx.core.story_star.has_last_objective = true;
        game.in_the_base();
        assert!(!game.cx.core.story_star.has_last_objective);
        game.key(0x6e);
        game.frames(30);
        assert!(mission_objective::find(game.ui()).is_none());
    });
    let _ = fs::remove_dir_all(&dir);
}

/// PT209, PT210: each window of the NeuroNet's bar goes with its own close
/// button, deleted, and comes back new. The map's labels and legend buttons
/// work, and the next map starts from what they chose.
#[test]
fn the_bars_windows_close_by_their_own_button() {
    use game_app::neuronet::navmap::NeuroNetNavMap;
    use neuron_client::ui::tree::NodeId;

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-close-{}", std::process::id()));
    let made = launch_user(&dir);
    play_game(&made, &std::cell::Cell::new(0), &|game| {
        game.at_the_menu();
        game.load_the_first();
        let windows = |g: &mut Played<'_, '_>, name: &str| {
            let ui = g.ui();
            let named = |id: &NodeId| ui.node(*id).is_some_and(|n| n.name() == name.as_bytes());
            ui.registered().filter(named).collect::<Vec<_>>()
        };
        let statics = |g: &mut Played<'_, '_>| {
            let id = windows(g, "NeuroNetNavMap")[0];
            let map = g.ui().widget::<NeuroNetNavMap>(id).expect("the map");
            (map.statics.filter_mode, map.statics.show_labels)
        };
        for (command, close, window) in [
            (0x63, "NavMapCloseButton", "NeuroNetNavMap"),
            (0x66, "Inventory_Close", "NN_Inventory"),
            (0x67, "StoryStarCloseButton", "NeuroNetStoryStar"),
            (0x65, "PlayerInfoCloseButton", "NN_PlayerInfo"),
            (0x6a, "PlayerInfoCloseButton", "NN_Help"),
        ] {
            for round in 0..2 {
                assert_eq!(windows(game, window), [], "{window}, {round}");
                game.key(command);
                game.until(window, |g| g.shows(window));
                game.frames(60);
                if command == 0x63 && round == 0 {
                    assert_eq!(statics(game), (0, true));
                    game.click("NavMapLabelButton");
                    game.click("NavMapLegendFilter");
                }
                if command == 0x63 {
                    assert_eq!(statics(game), (4, false), "{round}");
                }
                game.click(close);
                game.frames(60);
            }
            assert_eq!(windows(game, window), [], "{window} at the end");
        }
    });
    let _ = fs::remove_dir_all(&dir);
}

/// PT221 in the whole client on a 1920x1080 surface: the main menu's column
/// at the left edge and the NeuroNet's buttons at the right one are clicked
/// where they are drawn, and the inventory opens in the middle and closes
/// by its own button there.
#[test]
fn a_wide_picture_is_played_with_the_mouse_at_its_edges() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-wide-{}", std::process::id()));
    let made = launch_user(&dir);
    let servers = std::cell::Cell::new(0);
    play_game_with(engine_of(1920, 1080), &made, &servers, &|game| {
        let at = |g: &mut Played<'_, '_>, spec: &str| {
            game_app::oracle::tree::aim_at(g.ui(), spec).expect(spec).0
        };
        game.at_the_menu();
        // 240 pixels are free on each side of the 4:3 picture.
        let load = {
            use game_app::oracle::tree;
            let ui = game.ui();
            let id = tree::resolve_target(ui, "text:LOAD GAME").expect("the button");
            // The upper left corner of its text, and a little into it.
            let p = ui.node(id).expect("the button").position;
            let p = [p.x + 0.02, p.y - 0.005, p.z].map(f64::from);
            tree::pixel_of(ui, id, p).expect("in view")
        };
        assert!(load.0 < 240, "{load:?}");
        game.click_at(load);
        game.until("the list", |g| g.shows("CharSelDesc"));
        game.frames(60);
        game_app::oracle::tree::row(game.ui(), "CharSelDesc 0").expect("the row");
        game.click("LoadCharacter");
        game.in_the_base();
        game.frames(60);
        let button = at(game, "NNInventoryButtonRoot");
        assert!(button > 1680, "{button}");
        game.click("NNInventoryButtonRoot");
        game.until("the inventory", |g| g.shows("NN_Inventory"));
        game.frames(60);
        let close = at(game, "Inventory_Close");
        assert!((960..1700).contains(&close), "{close}");
        game.click("Inventory_Close");
        game.frames(60);
        assert!(!game.shows("NN_Inventory"));
    });
    let _ = fs::remove_dir_all(&dir);
}

/// PT232 in the whole client: the window's close command in a game opens the
/// exit question, which holds the server; "no" goes on with the game, "yes"
/// asks for the window's end.
#[test]
fn the_close_command_asks_in_a_running_game() {
    use neuron_client::window::WindowEvent;

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-ask-{}", std::process::id()));
    let made = launch_user(&dir);
    play_game(&made, &std::cell::Cell::new(0), &|game| {
        game.at_the_menu();
        game.load_the_first();
        let mut gate = game_app::window_gate::WindowGate::default();
        for (button, quit) in [("ExitButtonBox1", false), ("ExitButtonBox0", true)] {
            assert!(!gate.events(&[WindowEvent::CloseRequested], true, Some(game.ui())));
            game.frames(5);
            assert!(game.shows("NN_Exit"));
            assert!(game.cx.core.clock.server_tick_paused());
            assert!(!game.cx.core.services.borrow().destroy_window);
            game.click(button);
            game.frames(5);
            assert!(!game.shows("NN_Exit"));
            assert!(!game.cx.core.clock.server_tick_paused());
            assert_eq!(game.cx.core.services.borrow().destroy_window, quit);
        }
    });
    let _ = fs::remove_dir_all(&dir);
}

/// PT181 in the whole client: a missile that comes for the player's ship in
/// flight. The countermeasure dropper that the save's weapon group switches
/// on answers it by itself, with a countermeasure in the world for each round
/// it spends, and the missile turns to that; the one that stays off lets it
/// come.
#[test]
fn the_dropper_that_is_on_answers_a_missile_in_flight() {
    use game_sim::equip::EquipKind;
    use game_sim::object::world::ProjectileSpawn;
    use game_sim::object::{KindData, ObjectKind};
    use neuron_core::math::{Matrix, Vector};

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-dropper-{}", std::process::id()));
    for on in [true, false] {
        let made = launch_user(&dir);
        let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
        let group = if on { "HpCM01" } else { "HpWeapon01" };
        let mut out = Vec::new();
        for line in fs::read(&save).expect("the save").split(|&b| b == b'\n') {
            let key = line.split(|&b| b == b'=').next().unwrap_or_default();
            if key.trim_ascii() == b"base" {
                let place = format!("pos = -33267, 0, -26300\nrotate = 0, 0, 0\nwg = 0, {group}\n");
                out.extend_from_slice(place.as_bytes());
            } else {
                out.extend_from_slice(line);
                out.push(b'\n');
            }
        }
        fs::write(&save, out).expect("the save");
        play_game(&made, &std::cell::Cell::new(0), &|game| {
            game.at_the_menu();
            game.press_load();
            game.until("space", |g| {
                g.kind() == Some(game_app::client_state::EnvironmentKind::Space)
            });
            // The HUD's panel opened, whose update switches the group on.
            game.frames(120);
            let link = game.cx.core.link.as_ref().expect("the link");
            let me = link.receiver.player.character_id;
            let world = game.cx.core.session.as_mut().expect("the server").world();
            let ship = world.find(me).expect("the player's ship");
            let o = world.get(ship).expect("the ship");
            let (at, system) = (o.engine.position, o.simple.system.expect("a system"));
            let dropper = o
                .equipped
                .as_deref()
                .and_then(|eq| {
                    let mut all = eq.equipment.iter();
                    all.find(|e| matches!(e.kind, EquipKind::CmDropper(_)))
                })
                .expect("a dropper");
            assert_eq!(dropper.active, on);
            let dropper = dropper.id;
            let held = world.launcher_ammo_count(ship, dropper).expect("rounds");
            assert!(held > 0);
            let missile = ProjectileSpawn {
                archetype: neuron_core::id::create_id(b"missile01_mark02_ammo"),
                owner: 0,
                // Behind the ship, flying at it.
                position: Vector::new(at.x, at.y, at.z + 300.0),
                orientation: Matrix::IDENTITY,
                velocity: Vector::ZERO,
                target: Some((ship, 1)),
                angular_velocity: Vector::ZERO,
            };
            let missile = world.create_guided(system, &missile).expect("the missile");
            game.frames(24);
            let world = game.cx.core.session.as_mut().expect("the server").world();
            let left = world.launcher_ammo_count(ship, dropper).expect("rounds");
            let here = world.objects_in(system).into_iter();
            let dropped = here
                .filter(|&h| {
                    world
                        .get(h)
                        .is_some_and(|o| o.kind == ObjectKind::CounterMeasure)
                })
                .count();
            println!("on {on}: {held} rounds, {left} left, {dropped} in the world");
            assert_eq!(held - left > 0, on);
            let KindData::Guided(guided) = &world.get(missile).expect("in flight").data else {
                panic!("not a missile");
            };
            assert_eq!(guided.target == Some(ship), !on);
            assert_eq!(i32::try_from(dropped).expect("few"), held - left);
        });
    }
    let _ = fs::remove_dir_all(&dir);
}

/// PT245 in the whole client: the comm is told that a scene's camera has the
/// view from the frame it takes it until the scene has played, and not in
/// ordinary flight.
#[test]
fn the_comm_knows_a_scenes_camera_while_it_has_the_view() {
    use game_app::client_state::EnvironmentKind;
    use game_app::space_camera_script::{ScriptRequest, SpaceCameraRequest};

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-scene-{}", std::process::id()));
    let made = launch_user(&dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let mut out = Vec::new();
    for line in fs::read(&save).expect("the save").split(|&b| b == b'\n') {
        let key = line.split(|&b| b == b'=').next().unwrap_or_default();
        if key.trim_ascii() == b"base" {
            out.extend_from_slice(b"pos = -33267, 0, -26300\nrotate = 0, 0, 0\n");
        } else {
            out.extend_from_slice(line);
            out.push(b'\n');
        }
    }
    fs::write(&save, out).expect("the save");
    play_game(&made, &std::cell::Cell::new(0), &|game| {
        game.at_the_menu();
        game.press_load();
        game.until("space", |g| g.kind() == Some(EnvironmentKind::Space));
        game.frames(120);
        assert!(!game.cx.core.script_camera, "flight");
        let me = {
            let link = game.cx.core.link.as_ref().expect("the link");
            let id = link.receiver.player.character_id;
            let world = game.cx.core.session.as_mut().expect("the server").world();
            world.find(id).expect("the player's ship")
        };
        let link = game.cx.core.link.as_mut().expect("the link");
        let scene = SpaceCameraRequest::Script(ScriptRequest {
            object: Some(me),
            name: b"missions\\m01a\\m01a_fp7_01.thn".to_vec(),
            transform: None,
        });
        link.receiver.player.space_scripts.push(scene);
        game.frames(1);
        assert!(game.cx.core.script_camera, "the scene's first frame");
        let mut frames = 1;
        while game.cx.core.script_camera && frames < 30 * 120 {
            game.frames(1);
            frames += 1;
        }
        println!("the scene's camera had the view for {frames} frames");
        assert!(frames > 30, "the scene plays");
        assert!(!game.cx.core.script_camera, "after the scene");
    });
    let _ = fs::remove_dir_all(&dir);
}

/// A ship that burns in a planet's atmosphere and that the server frees
/// before it has told the client (PT259, Mission 5's flight past Leeds): the burn
/// ends, and the client goes on.
#[test]
fn a_ship_that_vanishes_in_an_atmosphere_takes_its_burn_along() {
    use game_app::objects::ClientObjectKind;
    use neuron_core::math::{Matrix, Vector};

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-burn-{}", std::process::id()));
    let made = launch_user(&dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let mut out = Vec::new();
    for line in fs::read(&save).expect("the save").split(|&b| b == b'\n') {
        let key = line.split(|&b| b == b'=').next().unwrap_or_default();
        if key.trim_ascii() == b"base" {
            out.extend_from_slice(b"pos = -33267, 0, -26300\nrotate = 0, 0, 0\n");
        } else {
            out.extend_from_slice(line);
            out.push(b'\n');
        }
    }
    fs::write(&save, out).expect("the save");
    play_game(&made, &std::cell::Cell::new(0), &|game| {
        game.at_the_menu();
        game.press_load();
        game.until("space", |g| {
            g.kind() == Some(game_app::client_state::EnvironmentKind::Space)
        });
        game.frames(60);
        let link = game.cx.core.link.as_ref().expect("the link");
        let me = link.receiver.player.character_id;
        let ships: Vec<_> = link
            .receiver
            .objects
            .bucket(ClientObjectKind::Ship)
            .filter(|(_, o)| o.id != me)
            .filter_map(|(_, o)| Some((o.id, o.handle?)))
            .collect();
        let (id, ship) = *ships.first().expect("another ship");
        let world = game.cx.core.session.as_mut().expect("the server").world();
        // Into Manhattan's atmosphere, over its middle.
        let planet = world
            .find(neuron_core::id::create_id(b"he01_01"))
            .expect("Manhattan");
        let at = world.get(planet).expect("the planet").engine.position;
        let game_sim::object::KindData::Solar(solar) = &world.get(planet).expect("it").data else {
            panic!("no planet");
        };
        let range = solar.atmosphere_range;
        let radius = world.centered_radius(planet).expect("its size").0;
        let up = Vector::new(at.x, at.y + f32::midpoint(radius, range), at.z);
        world.beam_object(ship, up, Matrix::IDENTITY);
        game.frames(3);
        let mut burning = || {
            game.states
                .space_app()
                .expect("in space")
                .atmosphere
                .burning()
        };
        assert_eq!(burning(), 1, "ship {id:#x} burns ({radius}, {range})");
        let world = game.cx.core.session.as_mut().expect("the server").world();
        world.retire_client_object(ship);
        world.reap();
        game.frames(3);
        let app = game.states.space_app().expect("in space");
        assert_eq!(app.atmosphere.burning(), 0);
    });
    let _ = fs::remove_dir_all(&dir);
}

/// PT228 in the whole client: the ship dealer opens with the player's level
/// unknown and nothing locked by it; the server's answer locks the ships
/// above the level, and only those.
#[test]
fn the_ship_dealer_locks_by_the_level_the_server_answers() {
    use game_app::neuronet::ship_trader::NnShipTrader;
    use game_app::neuronet::ship_view::ShipViewControl;

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-rank-{}", std::process::id()));
    let made = launch_user(&dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    for level in [0, 5, 30] {
        let text = fs::read(&save).expect("the save");
        let mut out = Vec::new();
        for line in text.split(|&b| b == b'\n') {
            let key = line.split(|&b| b == b'=').next().unwrap_or_default();
            match key.trim_ascii() {
                b"rank" => continue,
                b"system" => out.extend_from_slice(format!("rank = {level}\n").as_bytes()),
                _ => {}
            }
            out.extend_from_slice(line);
            out.push(b'\n');
        }
        fs::write(&save, out).expect("the save");
        play_game(&made, &std::cell::Cell::new(0), &|game| {
            game.at_the_menu();
            game.load_the_first();
            game.ui()
                .request(game_app::client::ClientRequest::OpenShipTrader);
            game.until("the dealer", |g| g.shows("NN_ShipTrader"));
            game.frames(30);
            let id = game
                .ui()
                .find_by_name(b"NN_ShipTrader")
                .expect("the dealer");
            let trader = game.ui().widget::<NnShipTrader>(id).expect("the dealer");
            assert_eq!(trader.rank_level, level);
            let rows = trader.row_count;
            assert!(rows > 1, "{rows}");
            for row in 0..rows {
                let locked = trader.row_status[row] == 1;
                let needs = trader.row_required_levels[row];
                assert_eq!(locked, level < needs, "level {level}, needs {needs}");
            }
            // A selected row shows its own ship, sorted or not, and the
            // buy button only when it is not locked.
            for row in 0..rows {
                let ui = game.ui();
                let trader = ui.widget::<NnShipTrader>(id).expect("the dealer");
                let (good, status) = (trader.row_good_ids[row], trader.row_status[row]);
                let ship = trader.input.rows.iter().find(|r| r.good_id == good);
                let (arch, price) = ship.map(|r| (r.ship_arch_id, r.price)).expect("the ship");
                let (view, buy, worth) = (trader.ship_view, trader.buy_button, trader.player_worth);
                let frame = trader.name_frames[row].expect("the row");
                ui.property(
                    id,
                    neuron_client::ui::tree::Property::FromChild {
                        msg: 0x26,
                        from: frame,
                        value: 0,
                    },
                );
                let shown = view
                    .and_then(|v| ui.widget::<ShipViewControl>(v))
                    .map(|v| v.ship_arch_id);
                assert_eq!(shown, Some(arch), "level {level}, row {row}");
                let buy = buy.and_then(|b| ui.node(b)).expect("the button");
                assert_eq!(
                    buy.is(neuron_client::ui::tree::VISIBLE),
                    status == 0 && price <= worth,
                    "level {level}, row {row}"
                );
            }
        });
    }
    let _ = fs::remove_dir_all(&dir);
}

/// The wide comparison run's script (`wide_screen.txt`, 1600x900) through the
/// whole client from a save in space: each line runs, the clicks find the
/// contact list's button left of the 4:3 middle and the bar's right of it,
/// the panel opens and closes by them, and the navigation map zooms in and
/// changes to the universe.
#[test]
fn the_wide_comparison_script_runs_through_the_whole_client() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-wide-run-{}", std::process::id()));
    let start = MissionStart::Space {
        system: "he01",
        pos: [-33267, 0, -26300],
        rotate: [0, 90, 0],
    };
    let made = mission_user(&dir, (7, 2), &start, &[]);
    let run = run_client("wide_screen.txt", "ws1", &made);
    let _ = fs::remove_dir_all(&dir);
    let records = |rec: &str| {
        let rec = format!("\"rec\":\"{rec}\"");
        run.session.iter().filter(move |l| l.contains(&rec))
    };
    let failed: Vec<_> = records("script")
        .filter(|l| !l.contains("\"ok\":true"))
        // The interface's cursor is put there; the machine's has no window
        // here.
        .filter(|l| !l.contains("\"text\":\"cursor 700 330\""))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
    assert!(!run.session.iter().any(|l| l.contains("\"timeout\"")));
    // 200 pixels are free on each side of the 4:3 picture.
    let cursor = |target: &str| -> i32 {
        records("script")
            .find(|l| l.contains(&format!("clickat {target}\"")))
            .and_then(|l| l.split("cursor=").nth(1))
            .and_then(|at| at.split(',').next())
            .and_then(|x| x.parse().ok())
            .expect(target)
    };
    let (contacts, button) = (cursor("AllFilterButton"), cursor("NNInventoryButtonRoot"));
    assert!(contacts < 250 && button > 1400, "{contacts}, {button}");
    let shows = |label: &str, name: &str| {
        let label = format!("\"label\":\"{label}\"");
        records("dump")
            .find(|l| l.contains(&label))
            .and_then(|l| l.split("\"dump\":").nth(1))
            .and_then(|l| l.split([',', '}']).next())
            .map(|n| {
                let dump = format!("\"dump\":{n},");
                let name = format!("\"name\":\"{name}\"");
                run.tree
                    .iter()
                    .any(|l| l.contains(&dump) && l.contains(&name) && l.contains("\"vis\":true"))
            })
            .expect("the dump")
    };
    let panel = |label| shows(label, "Inventory_Close");
    assert!(!panel("wide-contacts") && panel("wide-panel") && !panel("wide-panel-closed"));
    // The map: the tool at the click zooms in, which leaves the grid's
    // column E outside; then the universe with the houses' names (PT249).
    assert!(shows("wide-map", "NavMapInZoom") && shows("wide-map", "NavMapGridLetterE"));
    let zoomed = "wide-map-zoomed";
    assert!(shows(zoomed, "NavMapGridLetterC") && !shows(zoomed, "NavMapGridLetterE"));
    let houses = |label| shows(label, "NavMapHelionLabel");
    assert!(!houses(zoomed) && houses("wide-map-universe"));
}

/// PT294 in the whole client: the inventory opened by its key and the one
/// beside the equipment dealer list the ship's mounts. The mouse takes a
/// gun off its mount in both and puts it back; the dealer buys it.
#[test]
fn a_mounted_gun_comes_off_and_is_sold() {
    use game_app::neuronet::inventory;
    use neuron_core::id::create_id;

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-mounts-{}", std::process::id()));
    let made = launch_user(&dir);
    play_game(&made, &std::cell::Cell::new(0), &|game| {
        game.at_the_menu();
        game.load_the_first();
        // The guns of the new game's ship, those mounted, and the money.
        let gun = create_id(b"li_gun01_mark01");
        let guns = |g: &Played<'_, '_>| {
            let player = &g.cx.core.link.as_ref().unwrap().receiver.player;
            let guns = player.equipment.iter().filter(|e| e.arch_id == gun);
            let mounted = guns.clone().filter(|e| e.equipped != 0);
            (guns.count(), mounted.count(), player.credits)
        };
        let (count, mounted, money) = guns(game);
        assert_eq!((count, mounted), (2, 2));

        for dealer in [false, true] {
            if dealer {
                let input = game.cx.core.panel_inputs.borrow().inventory.clone();
                let ui = game.ui();
                let button = ui.find_by_name(b"NNInventoryButton").unwrap();
                inventory::open_dealer(ui, button, 3, 0, &input).expect("the windows");
            } else {
                game.key(0x66);
            }
            game.until("the inventory", |g| g.shows("NN_Inventory"));
            game.frames(60);
            // The gun of the first mount, whose row then has no item.
            game.click("EquipToggle1");
            assert_eq!(guns(game), (2, 1, money), "off its mount");
            if dealer {
                game.click("BuySellTradeButton");
                let (count, mounted, credits) = guns(game);
                assert_eq!((count, mounted), (1, 1));
                assert!(credits > money, "sold");
            } else {
                game.click("EquipToggle5");
                assert_eq!(guns(game), (2, 2, money), "on a mount again");
                game.click("Inventory_Close");
                game.frames(60);
            }
        }
    });
    let _ = fs::remove_dir_all(&dir);
}

/// PT215 in the whole client: Escape in a base finishes the room camera's
/// move at once. The move holds the open panel, which the first Escape
/// leaves alone; the next one closes it. (No room of the original data
/// starts a move from its hotspots, so the test starts one.)
#[test]
fn escape_finishes_the_room_cameras_move() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-room-{}", std::process::id()));
    let made = launch_user(&dir);
    play_game(&made, &std::cell::Cell::new(0), &|game| {
        game.at_the_menu();
        game.load_the_first();
        game.key(0x66);
        game.until("the inventory", |g| g.shows("NN_Inventory"));
        game.frames(60);
        let to = {
            let rooms = &mut game.cx.core.location_parts.runtimes;
            let room = rooms.values_mut().next().expect("the room");
            let from = room.camera.position;
            let to = [from[0] + 2.0, from[1], from[2]];
            let m = &mut room.camera_move;
            (m.moving, m.duration, m.elapsed) = (true, 2.0, 0.0);
            (m.from_pos, m.to_pos) = (from, to);
            m.panel_hold = Some(true);
            to
        };
        let room = |g: &Played<'_, '_>| {
            let rooms = &g.cx.core.location_parts.runtimes;
            let room = rooms.values().next().expect("the room");
            (room.camera_move.moving, room.camera.position)
        };
        game.frames(20);
        let (moving, at) = room(game);
        assert!(moving && at[0] < to[0] - 1.0, "{at:?} on the way to {to:?}");
        game.key(0x0f);
        assert_eq!(room(game), (false, to));
        game.frames(60);
        assert!(
            game.shows("NN_Inventory"),
            "the first Escape was the camera's"
        );
        game.key(0x0f);
        game.frames(60);
        assert!(!game.shows("NN_Inventory"), "the second closes the panel");
    });
    let _ = fs::remove_dir_all(&dir);
}

/// The jettison run's name.
const JETTISON_RUN: &str = "m01-jettison";
/// The goods it drops: the first from the inventory, the second as the scan
/// notice's Drop Cargo.
const DROPPED: [&[u8]; 2] = [b"commodity_luxury_food", b"commodity_gold"];
/// The frames of the hold's record that ask for a drop: 2 of the food, the
/// rest of it, one more of it, the scanned gold, and that once more.
const DROPS: [usize; 5] = [60, 330, 600, 870, 1140];

/// A frame of the jettison run.
#[derive(Clone, Debug, PartialEq)]
struct Hold {
    /// The food's item in the player's list.
    item: Option<u16>,
    /// The units of [`DROPPED`] in the ship.
    ship: [u32; 2],
    /// Those in the player's list (`G_PlayerEquipment`).
    list: [i32; 2],
    /// The bay's door and its open requests.
    bay: (game_sim::object::ship::BayState, i32),
    /// The containers with one of the goods: which, and the units.
    loot: Vec<(usize, u32)>,
}

/// Asks for the drops of [`DROPS`] as the windows do and records the hold.
fn drop_cargo<I: game_app::client::Interface, C: neuron_core::time::Clock>(
    cx: &mut ClientContext<'_, I, C>,
    holds: &mut Vec<Hold>,
) {
    let goods = DROPPED.map(neuron_core::id::create_id);
    let Some(link) = cx.core.link.as_ref() else {
        return;
    };
    let player = &link.receiver.player;
    let ship = link.receiver.objects.find(player.character_id, 1);
    let ship = ship.and_then(|(_, o)| o.handle);
    let item = player.equipment.iter().find(|i| i.arch_id == goods[0]);
    let item = item.map(|i| i.id);
    let list = goods.map(|g| {
        let items = player.equipment.iter().filter(|i| i.arch_id == g);
        items.map(|i| i.count).sum()
    });
    let world = cx.core.session.as_deref().map(Session::world_ref);
    let (Some(ship), Some(world)) = (ship, world) else {
        return;
    };
    let Some(o) = world.get(ship) else { return };
    let items = &o.as_equipped().expect("the hold").equipment;
    let units = goods.map(|g| {
        let items = items.iter().filter(|e| e.arch_id == g);
        items
            .map(|e| match &e.kind {
                game_sim::equip::EquipKind::Cargo(c) => c.count,
                _ => 0,
            })
            .sum()
    });
    let state = o.as_ship().expect("the player's ship");
    let mut loot: Vec<(usize, u32)> = world
        .objects_in(neuron_core::id::create_id(b"he01"))
        .into_iter()
        .filter_map(|h| match &world.get(h)?.data {
            game_sim::object::KindData::Loot(l) => Some(l),
            _ => None,
        })
        .filter_map(|l| Some((goods.iter().position(|&g| g == l.contents_arch)?, l.units)))
        .collect();
    loot.sort_unstable();
    holds.push(Hold {
        item,
        ship: units,
        list,
        bay: (state.bay_state, state.bay_door_counter),
        loot,
    });
    let good = world.data().goods.arch_to_good(goods[1]);
    let Some(drop) = DROPS.iter().position(|&f| f == holds.len()) else {
        return;
    };
    let ui = cx.interface.ui().expect("the interface");
    if drop < 3 {
        // The item as a window that is still open knows it, gone or not.
        let item_id = holds[0].item.expect("the food");
        let count = [2, 3, 1][drop];
        ui.request(game_app::client::ClientRequest::Jettison { item_id, count });
    } else {
        cx.core.scan_notice_good = good;
        ui.request(game_app::client::ClientRequest::DropScannedCargo);
    }
}

/// PT103: cargo dropped in space leaves the ship and the player's list, once:
/// two of five crates of food, then the rest, and the scan notice's gold.
#[test]
fn dropped_cargo_leaves_the_hold() {
    use game_sim::object::ship::BayState;
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-jettison-{}", std::process::id()));
    let made = launch_user(&dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let text = String::from_utf8_lossy(&fs::read(&save).expect("the launch save")).into_owned();
    // With the cargo, far above he01's traffic and its shots.
    let text = text.replace(
        "base = he01_01_Base",
        "pos = 15000, 40000, -25000\nrotate = 0, 0, 0\n\
         cargo = commodity_luxury_food, 5\ncargo = commodity_gold, 4",
    );
    fs::write(&save, text).expect("the save in space");
    let script = "waitscreen menu 1 900\nwait 90\nclick text:LOAD GAME\n\
                  waitscreen menu 18 300\nwait 60\nrow CharSelDesc 0\n\
                  click LoadCharacter\nwaitscreen client 2 900\nwait 1500\nquit\n";
    let run = fly_probe_with(
        JETTISON_RUN,
        script,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|_, _| Vec::new(),
        None,
        RAND_SEED,
        4000,
    );
    let _ = fs::remove_dir_all(&dir);
    let holds = &run.holds;
    assert!(DROPS[4] + 270 < holds.len(), "{} frames", holds.len());
    // Before each drop and at the end: what is aboard, what floats beside
    // the ship, and the bay closed again.
    let aboard = [[5, 4], [3, 4], [0, 4], [0, 4], [0, 0], [0, 0]];
    let ends = DROPS.iter().map(|d| d - 1).chain([holds.len() - 1]);
    for (i, (at, aboard)) in ends.zip(aboard).enumerate() {
        let hold = &holds[at];
        assert_eq!(hold.ship, aboard, "the ship before drop {i}");
        assert_eq!(hold.list.map(i32::cast_unsigned), aboard, "the list, {i}");
        assert_eq!(hold.bay, (BayState::Closed, 0), "the bay before drop {i}");
    }
    let last = holds.last().expect("a frame");
    assert_eq!(last.loot, [(0, 2), (0, 3), (1, 4)]);
    let opened = |from: usize, to: usize| {
        let frames = &holds[from..to];
        frames.iter().any(|h| h.bay.0 == BayState::Open)
    };
    assert!(opened(DROPS[0], DROPS[1]) && opened(DROPS[1], DROPS[2]));
    assert!(!opened(DROPS[2], DROPS[3]), "a drop of nothing");
    assert!(opened(DROPS[3], DROPS[4]));
    assert!(!opened(DROPS[4], holds.len()), "a second drop of nothing");
}

/// The run that begins with [`star_layers`] from an earlier flight.
const STAR_RUN: &str = "m01-stars";

/// Star sphere layers of a system that has them.
fn star_layers() -> game_app::star_system::Background {
    game_app::star_system::Background {
        basic_stars: b"solar\\starsphere\\starsphere_stars_basic.cmp".to_vec(),
        complex_stars: b"solar\\starsphere\\starsphere_li01_stars.cmp".to_vec(),
        nebulae: b"solar\\starsphere\\starsphere_li01.cmp".to_vec(),
    }
}

/// PT248: he05 has no `[Background]`. A flight there takes the star sphere's
/// layers that the last one left and leaves them to the next.
#[test]
fn a_flight_without_a_background_keeps_the_last_ones_stars() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-stars-{}", std::process::id()));
    let made = launch_user(&dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let text = String::from_utf8_lossy(&fs::read(&save).expect("the launch save")).into_owned();
    assert!(text.contains("\nsystem = he01\n") && text.contains("\nbase = he01_01_Base\n"));
    let text = text
        .replace("\nsystem = he01\n", "\nsystem = he05\n")
        .replace(
            "\nbase = he01_01_Base\n",
            "\npos = 60000, 0, 33000\nrotate = 0, 0, 0\n",
        );
    fs::write(&save, text).expect("the save in space");
    let script = "waitscreen menu 1 900\nwait 90\nclick text:LOAD GAME\n\
                  waitscreen menu 18 300\nwait 60\nrow CharSelDesc 0\n\
                  click LoadCharacter\nwaitscreen client 2 900\nwait 30\nquit\n";
    let run = fly_probe_with(
        STAR_RUN,
        script,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|_, _| Vec::new(),
        None,
        RAND_SEED,
        2000,
    );
    let _ = fs::remove_dir_all(&dir);
    assert!(run.last.is_some(), "the player flew");
    assert_eq!(run.stars, [star_layers(), star_layers()]);
}

/// Jumps through each of `docks` in turn from a save in he01 at `pos`,
/// without a story mission and with every gate open; `keys` are the
/// presses, five frames long, as a frame after the arrival in space and a
/// command. [`ProbeOut`] at the end.
fn jump_through(name: &str, pos: [i32; 3], docks: &[(&str, u32)], keys: &[(u32, u32)]) -> ProbeOut {
    let dir = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
    let made = if outdir().join("data").is_dir() {
        let made = launch_user(&dir);
        let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
        let text = fs::read(&save).expect("the launch save");
        let mut out = Vec::new();
        for line in text.split(|&b| b == b'\n') {
            let key = line.split(|&b| b == b'=').next().unwrap_or_default();
            match key.trim_ascii() {
                b"locked_gate" => continue,
                b"base" => {
                    let [x, y, z] = pos;
                    out.extend_from_slice(
                        format!("pos = {x}, {y}, {z}\nrotate = 0, 0, 0").as_bytes(),
                    );
                }
                _ => out.extend_from_slice(line),
            }
            out.push(b'\n');
        }
        fs::write(&save, out).expect("the save in space");
        Some(made)
    } else {
        None
    };
    let mut script = "waitscreen menu 1 900\nwait 90\nclick text:LOAD GAME\n\
                      waitscreen menu 18 300\nwait 60\nrow CharSelDesc 0\n\
                      click LoadCharacter\nwaitscreen client 2 900\nwait 100\n"
        .to_owned();
    for (dock, frames) in docks {
        script += &format!("select {dock}\nwait 5\ncommand USER_MANEUVER_DOCK\nwait {frames}\n");
    }
    script += "quit\n";
    let out = fly_probe_with(
        name,
        &script,
        made.as_deref(),
        &|_| FRAME_SECONDS,
        &|f, from| {
            let at = from.map_or(0, |from| f - from);
            let pressed = keys.iter().flat_map(|&(frame, command)| {
                [(frame, command, true), (frame + 5, command, false)]
            });
            pressed
                .filter(|k| k.0 == at)
                .map(|(_, command, down)| ProbeInput::Key(command, down))
                .collect()
        },
        None,
        RAND_SEED,
        9000,
    );
    let _ = fs::remove_dir_all(&dir);
    out
}

/// The autosave's value of `key` in its `[Player]` section.
fn saved<'a>(save: &'a str, key: &str) -> Option<&'a str> {
    save.lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim())
}

/// The jump through a hole, in which a mission message closes.
const HOLE_RUN: &str = "m01-rt-hole";

/// Two jumps without a companion: through the gate to he03 and, from
/// there, through its gate back to he01. The server's autosave at the
/// second arrival has the player in he01, and the ship is on the ring
/// behind he01's gate, so both jumps ended.
#[test]
fn a_gate_takes_the_player_there_and_back() {
    let out = jump_through(
        "m01-rt-gates",
        [-13278, 0, -80576],
        &[("he01_to_he03", 1800), ("he03_to_he01", 2400)],
        &[],
    );
    if !outdir().join("data").is_dir() {
        return;
    }
    assert_eq!(saved(&out.autosave, "system"), Some("he01"));
    // Each switch waited for the draw of the frame that asked for it.
    assert_eq!(out.switches, 2);
    // PT204: the NeuroNet's screen flag is up while the ship jumps, and
    // only then.
    let (flag, _) = &out.jump_flag;
    assert!(flag.iter().all(|&(jumps, up)| jumps == up), "{flag:?}");
    let begun = flag.windows(2).filter(|w| !w[0].1 && w[1].1).count();
    assert_eq!(begun, 2);
    // The tunnel puts the ship at its place before the frame's physics step,
    // whose engine then pushes: 48000 N on 100 t for a 30th of a second is
    // 16 m/s (PT206; the reference's `shipview` in jump_gate.txt).
    // In the frame of a switch it stands still: it enters its new system after
    // the step.
    let (stands, flies): (Vec<f32>, Vec<f32>) = out.tunnel.iter().partition(|v| **v == 0.0);
    assert!(flies.len() > 300, "{} frames", flies.len());
    assert!(flies.iter().all(|v| (v - 16.0).abs() < 0.001), "{flies:?}");
    assert_eq!(stands.len(), out.switches);
    let ([x, y, z], _) = out.last.expect("the player's ship");
    // `he01_to_he03` is at (-12831, 0, -81511): a ring of 500 m, 350 m
    // behind it.
    let (dx, dz) = (f64::from(x) + 12831.0, f64::from(z) + 81511.0);
    let far = (dx * dx + f64::from(y) * f64::from(y) + dz * dz).sqrt();
    assert!((far - 610.3).abs() < 2.0, "the ship at {x}, {y}, {z}");
}

/// A jump hole ends as a gate does: the ship arrives in he03 at the hole's
/// other end, and the server's autosave there says he03. Read soon
/// after the arrival: ships fight among drifting rocks there, and a
/// ship that waits is pushed off its place in time.
#[test]
fn a_jump_hole_takes_the_player_to_the_next_system() {
    let out = jump_through(
        HOLE_RUN,
        [-55281, 0, -60828],
        &[("he01_to_he03_hole", 800)],
        &[],
    );
    if !outdir().join("data").is_dir() {
        return;
    }
    assert_eq!(saved(&out.autosave, "system"), Some("he03"));
    // PT204: the jump raises the NeuroNet's screen flag once. The message
    // that closes in the jump takes it down for good, as in the reference.
    let up = out.jump_flag.0.iter().filter(|j| j.1).count();
    let jumps = out.jump_flag.0.iter().filter(|j| j.0).count();
    assert_eq!(up, 30, "of {jumps} frames of the jump");
    // The system the jump reached is a visited one (PT185), which its star
    // on the universe map waits for: the autosave has it before any base.
    let he03 = neuron_core::id::create_id(b"he03");
    let visits: Vec<(u32, u32)> = out
        .autosave
        .lines()
        .filter_map(|l| l.strip_prefix("visit")?.split_once('=')?.1.split_once(','))
        .filter_map(|(id, flags)| Some((id.trim().parse().ok()?, flags.trim().parse().ok()?)))
        .collect();
    assert!(visits.contains(&(he03, 1)), "{visits:?}");
    // `he03_to_he01_hole` is at (-26292, 0, 72476).
    let ([x, y, z], _) = out.last.expect("the player's ship");
    let (dx, dz) = (f64::from(x) + 26292.0, f64::from(z) - 72476.0);
    let far = (dx * dx + f64::from(y) * f64::from(y) + dz * dz).sqrt();
    assert!((far - 610.3).abs() < 2.0, "the ship at {x}, {y}, {z}");
}

/// PT293: a hole that leads to another place of its own system, as Mission
/// 11 sends the player through. The ship comes out at the other hole, and
/// goes back the same way.
#[test]
fn a_jump_hole_leads_to_another_place_of_its_system() {
    let there = ("he01a_to_he01b_hole", 1500);
    let back = ("he01b_to_he01a_hole", 1500);
    let far = |out: &ProbeOut, hole: [f64; 3]| {
        let (p, _) = out.last.expect("the player's ship");
        let d = |a: usize| f64::from(p[a]) - hole[a];
        (d(0) * d(0) + d(1) * d(1) + d(2) * d(2)).sqrt()
    };
    for (docks, hole) in [
        (&[there][..], [68033.0, -5000.0, 36720.0]),
        (&[there, back][..], [36040.0, 0.0, 76380.0]),
    ] {
        let name = format!("m01-rt-same-system-{}", docks.len());
        let out = jump_through(&name, [35329, 0, 75783], docks, &[]);
        if !outdir().join("data").is_dir() {
            return;
        }
        assert_eq!(saved(&out.autosave, "system"), Some("he01"));
        let far = far(&out, hole);
        assert!((far - 610.3).abs() < 2.0, "{far} m from the hole");
    }
}

/// PT204: space left in the middle of a jump takes the NeuroNet's screen
/// flag down (`space_state.cpp:1248`), so the next menu or base has it
/// down; and in the jump no key opens a page or the pause menu.
#[test]
fn a_jump_left_halfway_takes_the_screen_flag_down() {
    let out = jump_through(
        "m01-rt-hole-left",
        [-55281, 0, -60828],
        &[("he01_to_he03_hole", 560)],
        &[(500, 0x63), (540, 0x66), (600, 0x14)],
    );
    if !outdir().join("data").is_dir() {
        return;
    }
    // The map's key, the inventory's and the pause key. The hidden cursor
    // alone stops the first two, and the flag the third.
    assert_eq!(out.opened_in_jump, (false, false));
    let (flag, after) = out.jump_flag;
    assert_eq!(flag.last(), Some(&(true, true)));
    assert!(!after);
}

/// Where [`mission_user`]'s player is: docked at `he01_01_Base` or another
/// base, or in space.
enum MissionStart {
    Docked,
    Base {
        system: &'static str,
        base: &'static str,
    },
    Space {
        system: &'static str,
        pos: [i32; 3],
        rotate: [i32; 3],
    },
}

/// A user folder whose newest save is in the story mission `number` of
/// chapter `chapter`, accepted, with only `triggers` active, as the
/// mission's own saves have it.
fn mission_user(
    dir: &Path,
    (chapter, number): (u32, u32),
    start: &MissionStart,
    triggers: &[&str],
) -> PathBuf {
    let made = launch_user(dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let text = fs::read(&save).expect("the launch save");
    let mut out = Vec::new();
    for line in text.split(|&b| b == b'\n') {
        let key = line.split(|&b| b == b'=').next().unwrap_or_default();
        match (key.trim_ascii(), start) {
            (b"system", MissionStart::Space { system, .. } | MissionStart::Base { system, .. }) => {
                out.extend_from_slice(format!("system = {system}").as_bytes());
            }
            (
                b"base",
                MissionStart::Space {
                    pos: [x, y, z],
                    rotate: [a, b, c],
                    ..
                },
            ) => out.extend_from_slice(
                format!("pos = {x}, {y}, {z}\nrotate = {a}, {b}, {c}").as_bytes(),
            ),
            (b"base", MissionStart::Base { base, .. }) => {
                out.extend_from_slice(format!("base = {base}").as_bytes());
            }
            _ => out.extend_from_slice(line),
        }
        out.push(b'\n');
    }
    out.extend_from_slice(
        format!(
            "\n[StoryInfo]\nship_bought = false\nMission = Mission_{number:02}\n\
             MissionNum = {chapter}\ndelta_worth = -1.000000\ndebug = 0\n\n\
             [MissionState]\nmission_accepted = true\n"
        )
        .as_bytes(),
    );
    for name in triggers {
        let trigger = neuron_core::id::create_id(name.as_bytes()).cast_signed();
        out.extend_from_slice(format!("\n[TriggerSave]\ntrigger = {trigger}\n").as_bytes());
    }
    fs::write(&save, out).expect("the mission save");
    made
}

/// The place of the trigger `name`'s firing among a run's mission records.
fn fired(mission: &[String], name: &str) -> Option<usize> {
    let id = neuron_core::id::create_id(name.as_bytes());
    let want = format!("\"rec\":\"fire\",\"trigger\":{id},");
    mission.iter().position(|r| r.contains(&want))
}

/// Loads [`mission_user`]'s save into space, holds the throttle-up key from
/// frame `at` on and quits after `frames` frames there; the run's mission
/// records, `None` without the game's data.
fn fly_mission(
    name: &str,
    mission: (u32, u32),
    start: &MissionStart,
    triggers: &[&str],
    at: u32,
    frames: u32,
) -> Option<Vec<String>> {
    let dir = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return None;
    }
    let made = mission_user(&dir, mission, start, triggers);
    let script = format!(
        "waitscreen menu 1 900\nwait 90\nclick text:LOAD GAME\nwaitscreen menu 18 300\n\
         wait 60\nrow CharSelDesc 0\nclick LoadCharacter\nwaitscreen client 2 900\n\
         wait {frames}\nquit\n"
    );
    let out = fly_probe_with(
        name,
        &script,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|f, _| {
            if f == at {
                vec![ProbeInput::Key(0x43, true)]
            } else {
                Vec::new()
            }
        },
        None,
        RAND_SEED,
        9000,
    );
    let _ = fs::remove_dir_all(&dir);
    Some(out.mission)
}

/// The race of Mission 6 with the player's ship: three seconds after the
/// start (`tm_go`, with `bool_2ndrace` on, which skips the question) the
/// first ring counts (`dst_g1`, `Cnd_DistCircle = Player`) as the ship
/// flies through it.
#[test]
fn the_player_flies_through_mission_6s_first_ring() {
    // `ve05_track_ring_2` is at (-11036, 0, -11380) and turned by 120
    // degrees, as the ship is, 400 m before it.
    let start = MissionStart::Space {
        system: "ve05",
        pos: [-10690, 0, -11580],
        rotate: [0, 120, 0],
    };
    let triggers = ["bool_2ndrace", "tm_go"];
    let Some(mission) = fly_mission("m01-ring", (19, 6), &start, &triggers, 450, 900) else {
        return;
    };
    let order = [fired(&mission, "tr_theyreoff"), fired(&mission, "dst_g1")];
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?} in {mission:#?}"
    );
}

/// `Cnd_InZone` with the player (Mission 5's pair, `OBJECT_ZONE`): inside
/// he01's practice debris field `inz_true` fires; out of it, `inz_false`.
#[test]
fn the_player_leaves_a_debris_field_in_mission_5() {
    // `Zone_he01_debris_practice_001`: a sphere of 2000 m at
    // (117, 0, -51293); the ship is 100 m inside its edge.
    let start = MissionStart::Space {
        system: "he01",
        pos: [117, 0, -53193],
        rotate: [0, 0, 0],
    };
    let Some(mission) = fly_mission("m01-zone", (16, 5), &start, &["inz_true"], 300, 600) else {
        return;
    };
    let order = [fired(&mission, "inz_true"), fired(&mission, "inz_false")];
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?} in {mission:#?}"
    );
}

/// `Cnd_PlayerLaunch` (Mission 4's `spawn_benford`): not while the player
/// is docked, and as they launch.
#[test]
fn a_launch_fires_mission_4s_launch_trigger() {
    let dir = std::env::temp_dir().join(format!("outpost-m04-launch-{}", std::process::id()));
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let made = mission_user(&dir, (13, 4), &MissionStart::Docked, &["spawn_benford"]);
    let out = fly_probe_with(
        "m01-launch",
        LAUNCH_SCRIPT,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|_, _| Vec::new(),
        None,
        RAND_SEED,
        9000,
    );
    let _ = fs::remove_dir_all(&dir);
    let mission = &out.mission;
    let at = fired(mission, "spawn_benford");
    assert!(at.is_some(), "{mission:#?}");
}

/// A whole jump through a gate in a story mission with a companion, in the
/// whole client: Mission 2's jump to he03 with King. The battleship's talk
/// unlocks the gate, the player docks with it, leaves he01
/// (`Cnd_SystemExit`), arrives in he03, and King follows
/// (`Cnd_NPCSystemEnter`), near enough for the next scene; the ship then
/// flies on. Before the server took the ship's system from its own record,
/// the player never came out of the tunnel (PT91).
#[test]
fn king_follows_the_player_through_the_gate_in_mission_2() {
    let dir = std::env::temp_dir().join(format!("outpost-m02-gate-{}", std::process::id()));
    let start = MissionStart::Space {
        system: "he01",
        pos: [-13278, 0, -80576],
        rotate: [0, 0, 0],
    };
    // The trigger that starts the mission's flight as the player enters
    // space.
    let made = mission_user(&dir, (7, 2), &start, &["spe_he01_01"]);
    let script = "\
waitscreen menu 1 900
wait 90
click text:LOAD GAME
waitscreen menu 18 300
wait 60
row CharSelDesc 0
click LoadCharacter
waitscreen client 2 900
wait 1000
select he01_to_he03
wait 5
command USER_MANEUVER_DOCK
wait 2200
quit
";
    let out = fly_probe_with(
        "m01-rt-gate",
        script,
        Some(&made),
        &|_| FRAME_SECONDS,
        // The throttle-up key, after the arrival.
        &|f, _| match f {
            3000 => vec![ProbeInput::Key(0x43, true)],
            3300 => vec![ProbeInput::Key(0x43, false)],
            _ => Vec::new(),
        },
        None,
        RAND_SEED,
        9000,
    );
    let _ = fs::remove_dir_all(&dir);
    if !outdir().join("data").is_dir() {
        return;
    }
    let order: Vec<Option<usize>> = [
        // The gate unlocked by the talk, the player at it, out of he01.
        "comm_0451_rellan",
        "inside_jumpgate",
        "clear_waypoint",
        // The player and King in he03, King within 3 km of the player.
        "jumpcolorado_end",
        "begin_scene",
    ]
    .iter()
    .map(|name| fired(&out.mission, name))
    .collect();
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?} in {:#?}",
        out.mission
    );
    // The arrival is on a ring in the plane z = 85650; the ship has flown
    // out of it.
    let ([x, y, z], _) = out.last.expect("the player's ship");
    assert!((85650.0 - z).abs() > 100.0, "the ship at {x}, {y}, {z}");
}

/// PT257: the same with King through the gate before the player. His jump is
/// announced (`Msg0x25`), the mission takes him out of space (`OnShipJump`)
/// and puts him beside the player at the arrival (`PlaceJumpersAtLaunch`).
#[test]
fn king_goes_through_the_gate_before_the_player_in_mission_2() {
    let dir = std::env::temp_dir().join(format!("outpost-m02-ahead-{}", std::process::id()));
    let start = MissionStart::Space {
        system: "he01",
        pos: [-13278, 0, -80576],
        rotate: [0, 0, 0],
    };
    let made = mission_user(&dir, (7, 2), &start, &["spe_he01_01"]);
    LANDED_SHIP.set(0);
    JUMPED_STAYS.set(0);
    JUMP_GATE.set(Some("he01_to_he03"));
    JUMPER.set("King");
    LAND_SHIP_AFTER.set(Some((900, true)));
    let script = "\
waitscreen menu 1 900
wait 90
click text:LOAD GAME
waitscreen menu 18 300
wait 60
row CharSelDesc 0
click LoadCharacter
waitscreen client 2 900
wait 1000
select he01_to_he03
wait 5
command USER_MANEUVER_DOCK
wait 2200
quit
";
    let out = fly_probe_with(
        "m01-rt-ahead",
        script,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|f, _| match f {
            3000 => vec![ProbeInput::Key(0x43, true)],
            3300 => vec![ProbeInput::Key(0x43, false)],
            _ => Vec::new(),
        },
        None,
        RAND_SEED,
        9000,
    );
    LANDED_SHIP.set(0);
    JUMP_GATE.set(None);
    JUMPER.set("");
    LAND_SHIP_AFTER.set(None);
    let _ = fs::remove_dir_all(&dir);
    if !outdir().join("data").is_dir() {
        return;
    }
    // On the client until he enters the tunnel, then out of space, and in
    // he03 again.
    let there: Vec<bool> = out.landing.iter().map(Option::is_some).collect();
    let mut runs = there.chunk_by(|a, b| a == b).map(|r| (r[0], r.len()));
    let (leaves, away, back) = (runs.next(), runs.next(), runs.next());
    println!("King: {leaves:?}, {away:?}, {back:?}");
    assert!(leaves.is_some_and(|(there, n)| there && (40..=50).contains(&n)));
    assert!(away.is_some_and(|(there, n)| !there && n > 500));
    assert!(back.is_some_and(|(there, n)| there && n > 900));
    let order: Vec<Option<usize>> = [
        "comm_0451_rellan",
        "inside_jumpgate",
        "clear_waypoint",
        // The player and King in he03, King within 3 km of the player.
        "jumpcolorado_end",
        "begin_scene",
    ]
    .iter()
    .map(|name| fired(&out.mission, name))
    .collect();
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?} in {:#?}",
        out.mission
    );
}

/// Loads [`mission_user`]'s save into `base` and runs `clicks` there; `None`
/// without the game's data.
fn walk_scene(
    name: &str,
    mission: (u32, u32),
    start: &MissionStart,
    triggers: &[&str],
    clicks: &str,
) -> Option<ProbeOut> {
    let dir = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return None;
    }
    let made = mission_user(&dir, mission, start, triggers);
    let script = format!(
        "waitscreen menu 1 900\nwait 90\nclick text:LOAD GAME\nwaitscreen menu 18 300\n\
         wait 60\nrow CharSelDesc 0\nclick LoadCharacter\nwaitscreen client 3 900\n\
         wait 300\n{clicks}quit\n"
    );
    let out = fly_probe_with(
        name,
        &script,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|_, _| Vec::new(),
        None,
        RAND_SEED,
        9000,
    );
    let _ = fs::remove_dir_all(&dir);
    Some(out)
}

/// [`walk_scene`]'s mission records.
fn walk_in_mission(
    name: &str,
    mission: (u32, u32),
    start: &MissionStart,
    triggers: &[&str],
    clicks: &str,
) -> Option<Vec<String>> {
    walk_scene(name, mission, start, triggers, clicks).map(|out| out.mission)
}

/// `Cnd_LocExit` ends Mission 9 (`mission_completed`): the player leaves the
/// Cityscape, where the save starts, for the bar.
#[test]
fn leaving_the_cityscape_completes_mission_9() {
    let start = MissionStart::Base {
        system: "or06",
        base: "or06_01_base",
    };
    let clicks = "clickat ButtonControl2\nwait 200\n";
    let done = "mission_completed";
    let Some(mission) = walk_in_mission("m01-cityscape", (28, 9), &start, &[done], clicks) else {
        return;
    };
    assert!(fired(&mission, done).is_some(), "{mission:#?}");
}

/// `Cnd_LocExit` ends Mission 5 (`mission_succeed`) at the equipment
/// dealer's: not on the way in, but as the player leaves.
#[test]
fn leaving_the_equipment_dealer_completes_mission_5() {
    let start = MissionStart::Base {
        system: "ve04",
        base: "ve04_01_Base",
    };
    let done = "mission_succeed";
    let run = |clicks| walk_in_mission("m01-dealer", (16, 5), &start, &[done], clicks);
    let Some(inside) = run("clickat ButtonControl4\nwait 200\n") else {
        return;
    };
    assert!(fired(&inside, done).is_none(), "{inside:#?}");
    // The room's entry animation runs out before the player can leave.
    let left = run("clickat ButtonControl4\nwait 600\nclickat ButtonControl1\nwait 200\n")
        .expect("the data");
    assert!(fired(&left, done).is_some(), "{left:#?}");
}

/// `Cnd_TLEntered` and `Cnd_TLExited` with the player over a whole lane, in
/// the form with both rings (Mission 4's `unlock_out_maneuvers_134_to_140`):
/// the mission locks the maneuvers as the player enters and gives them back
/// where the lane ends.
#[test]
fn a_lane_ridden_to_its_end_unlocks_the_maneuvers_in_mission_4() {
    // 600 m before `he01_Trade_Lane_Ring_134`, on the lane's line.
    let start = MissionStart::Space {
        system: "he01",
        pos: [-35034, 0, 29405],
        rotate: [0, -158, 0],
    };
    let triggers = [
        "lock_out_maneuvers_134_to_140",
        "unlock_out_maneuvers_134_to_140",
    ];
    let script = "wait 60\nselect he01_Trade_Lane_Ring_134\nwait 5\n\
                  command USER_MANEUVER_DOCK\nwait 1500\n";
    let gun = "li_gun01_mark01";
    let Some(mission) = hold_in_mission("m01-lane", (13, 4), &start, &triggers, gun, script) else {
        return;
    };
    let order = triggers.map(|name| fired(&mission, name));
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?} in {mission:#?}"
    );
}

/// The runs that hold a mission's ship before the player's ([`hold_a_ship`]).
const HELD_RUN: &str = "m01-held";
const HELD_COSMO_RUN: &str = "m01-held-cosmo";

/// Holds a mission's ship 100 m before the player's, at rest, and targets
/// it: a script cannot fly after it. In [`HELD_COSMO_RUN`] it is Mission 2's
/// Cosmo, the `he_fighter` nearest to his convoy's start (the traffic has
/// others); else one of Mission 6's `dexboys`, the nearest `fr_fighter`. The
/// target stays until it is gone. The ship is hostile, as the missions make
/// Cosmo after King's talk (`comm_0340_king`) and the `dexboys` in the race
/// (`dst_P1_winning15`): a missile at a friend fails the mission at once
/// (`OnMessage1005`).
fn hold_a_ship<I: game_app::client::Interface, C: neuron_core::time::Clock>(
    cx: &mut ClientContext<'_, I, C>,
    run: &str,
) {
    use neuron_core::math::Vector;
    let ship = cx.core.link.as_ref().and_then(|l| {
        let player = l.receiver.player.character_id;
        l.receiver.objects.find(player, 1)?.1.handle
    });
    let world = cx.core.session.as_deref_mut().map(|s| s.world());
    let (Some(ship), Some(world)) = (ship, world) else {
        return;
    };
    let Some(me) = world.inspect(ship) else {
        return;
    };
    let (system, archetype, place): (&[u8], &[u8], Vector) = if run == HELD_COSMO_RUN {
        (b"he03", b"he_fighter", Vector::new(-13296.0, 0.0, 56203.0))
    } else {
        (
            b"ve05",
            b"fr_fighter",
            Vector::new(-11550.0, 100.0, -12190.0),
        )
    };
    let archetype = neuron_core::id::create_id(archetype);
    let nearest = world
        .objects_in(neuron_core::id::create_id(system))
        .into_iter()
        .filter(|&h| h != ship)
        .filter_map(|h| {
            let i = world.inspect(h)?;
            let p = i.position;
            let far = (p.x - place.x).hypot(p.y - place.y).hypot(p.z - place.z);
            (i.archetype == archetype && !i.dead && far < 600.0).then_some((h, far))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(h, _)| h);
    let target = me.ship.and_then(|s| s.target);
    let Some(other) = target.or(nearest) else {
        return;
    };
    let (p, m) = (me.position, me.orientation.m);
    let ahead = Vector::new(
        p.x - 100.0 * m[0][2],
        p.y - 100.0 * m[1][2],
        p.z - 100.0 * m[2][2],
    );
    world.beam_object(other, ahead, neuron_core::math::Matrix::IDENTITY);
    let vibe = |h| Some(world.get(h)?.equipped.as_deref()?.vibe);
    if let (Some(theirs), Some(mine)) = (vibe(other), vibe(ship)) {
        let (vibes, reputation) = world.vibes();
        let _ = vibes.adjust_attitude(theirs, mine, -0.6, reputation);
    }
    if target.is_none() {
        let _ = game_app::player_target::set_target_with_guns(
            world,
            ship,
            Some(other),
            game_app::player_target::SUBOBJ_ID_NONE,
        );
    }
}

/// Loads [`mission_user`]'s save into space, the ship's two guns replaced by
/// `gun` (the new player's are too weak for a script), and runs `script`
/// there with a mission's ship held before the player's; the run's mission
/// records, `None` without the game's data.
fn hold_in_mission(
    name: &str,
    mission: (u32, u32),
    start: &MissionStart,
    triggers: &[&str],
    gun: &str,
    script: &str,
) -> Option<Vec<String>> {
    let dir = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return None;
    }
    let made = mission_user(&dir, mission, start, triggers);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let text = String::from_utf8_lossy(&fs::read(&save).expect("the save")).into_owned();
    let mut text = text.replace("li_gun01_mark01", gun);
    if gun.starts_with("missile") {
        let battery = "cargo = ge_s_battery_01,";
        text = text.replace(battery, &format!("cargo = {gun}_ammo, 20\n{battery}"));
    }
    fs::write(&save, text).expect("the save");
    let script = format!(
        "waitscreen menu 1 900\nwait 90\nclick text:LOAD GAME\nwaitscreen menu 18 300\n\
         wait 60\nrow CharSelDesc 0\nclick LoadCharacter\nwaitscreen client 2 900\n\
         {script}quit\n"
    );
    let out = fly_probe_with(
        name,
        &script,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|_, _| Vec::new(),
        None,
        RAND_SEED,
        9000,
    );
    let _ = fs::remove_dir_all(&dir);
    Some(out.mission)
}

/// Mission 2's convoy: the player comes to the meeting point, scans Cosmo
/// (`Cnd_CargoScanned = Player, PEscort1`), and shoots him down to half
/// (`Cnd_HealthDec = PEscort1, 0.5`), where he gives up. The mission keeps
/// him above nine tenths under anyone's shots but the player's, so the shots
/// must be the player's to the server too.
#[test]
fn the_player_scans_cosmo_and_shoots_him_down_in_mission_2() {
    // `dst_trig`'s place, 200 m around (6311, 0, 81989).
    let start = MissionStart::Space {
        system: "he03",
        pos: [6311, 0, 81989],
        rotate: [0, 0, 0],
    };
    let script = "wait 200\ncommand USER_SCAN_CARGO\nwait 60\n".to_owned()
        + &"fire 100\nwait 10\n".repeat(100);
    let triggers = ["dst_trig", "give_up_cosmo"];
    let Some(mission) = hold_in_mission(
        HELD_COSMO_RUN,
        (7, 2),
        &start,
        &triggers,
        "br_gun01_mark02",
        &script,
    ) else {
        return;
    };
    let order = [
        "king_scanned",
        "cosmo_scanned",
        "convoyapproach_init",
        "give_up_cosmo",
    ]
    .map(|name| fired(&mission, name));
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?} in {mission:#?}"
    );
}

/// Mission 6's `pjh_dexboy` (`Cnd_ProjHitShipToLbl = dexboys, 2, Player`):
/// whether it fires before the scene fails, eight seconds in.
fn hit_dexters_friend(name: &str, gun: &str, shots: &str) {
    // Where `winner`'s autosave leaves the player.
    let start = MissionStart::Space {
        system: "ve05",
        pos: [-11231, 0, -11180],
        rotate: [0, 0, 0],
    };
    let script = format!("wait 20\n{shots}");
    let Some(mission) = hold_in_mission(name, (19, 6), &start, &["winner"], gun, &script) else {
        return;
    };
    let order = ["winner", "pjh_dexboy"].map(|name| fired(&mission, name));
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?} in {mission:#?}"
    );
}

/// `Cnd_ProjHitShipToLbl` with the player as the shooter: two hits on either
/// of Dexter's friends.
#[test]
fn two_hits_on_dexters_friends_count_in_mission_6() {
    let shots = "fire 100\nwait 10\n".repeat(15);
    hit_dexters_friend("m01-held-dexboy-guns", "li_gun01_mark01", &shots);
}

/// The same with the player's missiles, which fly at the target under the
/// cursor and go off beside it: the server's proximity fuse and blast.
#[test]
fn the_players_missiles_count_in_mission_6() {
    let shots = "cursor 512 384\nwait 5\n".to_owned()
        + &"command USER_LAUNCH_MISSILES\nwait 70\n".repeat(3);
    hit_dexters_friend("m01-held-dexboy-missiles", "missile01_mark01", &shots);
}

/// Loads [`mission_user`]'s save, with `edit` made to it, into space, runs
/// `script` there and holds the throttle-up key from frame `at` on; `None`
/// without the game's data.
fn fly_scene(
    name: &str,
    mission: (u32, u32),
    start: &MissionStart,
    triggers: &[&str],
    edit: &dyn Fn(&str) -> String,
    script: &str,
    at: u32,
) -> Option<ProbeOut> {
    let dir = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return None;
    }
    let made = mission_user(&dir, mission, start, triggers);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let text = String::from_utf8_lossy(&fs::read(&save).expect("the save")).into_owned();
    fs::write(&save, edit(&text)).expect("the save");
    let script = format!(
        "waitscreen menu 1 900\nwait 90\nclick text:LOAD GAME\nwaitscreen menu 18 300\n\
         wait 60\nrow CharSelDesc 0\nclick LoadCharacter\nwaitscreen client 2 900\n\
         {script}quit\n"
    );
    let out = fly_probe_with(
        name,
        &script,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|f, _| {
            if f == at {
                vec![ProbeInput::Key(0x43, true)]
            } else {
                Vec::new()
            }
        },
        None,
        RAND_SEED,
        9000,
    );
    let _ = fs::remove_dir_all(&dir);
    Some(out)
}

/// The marks' run ([`follow_a_mark`]).
const MARKS_RUN: &str = "m01-marks";

/// [`ProbeOut::marks`].
#[derive(Debug, Default)]
struct Marks {
    /// The frames from the first with the marked ship among the contacts.
    frames: u32,
    /// The marked ship's id.
    id: u32,
    /// The frames near the player whose contact record and target
    /// look of it had the mark, and those where either had none.
    near: (u32, u32),
    /// The frames beyond 10 km that ended with it as the target, and those
    /// that ended without.
    far: (u32, u32),
    /// The frames after its mark was taken until the target was gone.
    unmarked: Option<u32>,
}

/// Holds the ship the mission marked ahead of the player's: 40 frames at
/// 800 m, about 40 more as the target 12 km away, then without its mark until the
/// target is gone.
fn follow_a_mark<C: neuron_core::time::Clock>(
    cx: &mut ClientContext<'_, Engine<RecordingBackend>, C>,
    marks: &mut Marks,
) {
    use game_app::hud::targetable_objects::looks::LookReader;
    use game_app::hud::targetable_objects::{HudTargetableObjects, SECTION};
    use neuron_core::math::{Matrix, Vector};
    let Some(ui) = cx.interface.ui_mut() else {
        return;
    };
    let hud = ui
        .find_by_name(SECTION)
        .and_then(|w| ui.widget::<HudTargetableObjects>(w));
    let Some((contacts, scene, view)) = hud.and_then(|h| {
        let scene = h.scene.clone().filter(|s| s.player.is_some())?;
        Some((h.contacts.contacts.clone(), scene, h.pick_view.clone()?))
    }) else {
        return;
    };
    let Some(link) = cx.core.link.as_mut() else {
        return;
    };
    let objects = &mut link.receiver.objects;
    let Some(ship) = objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle)
    else {
        return;
    };
    if marks.id == 0 {
        let marked = |id: &&u32| objects.find(**id, 1).is_some();
        let Some(&id) = objects.watch_list.iter().find(marked) else {
            return;
        };
        marks.id = id;
    }
    let Some(other) = objects.find(marks.id, 1).and_then(|(_, o)| o.handle) else {
        return;
    };
    let Some(world) = cx.core.session.as_deref_mut().map(|s| s.world()) else {
        return;
    };
    let Some(me) = world.inspect(ship) else {
        return;
    };
    let target = me.ship.and_then(|s| s.target);
    // Counted from the scanner's first sweep that has it.
    let frame = marks.frames;
    let record = contacts.iter().find(|r| r.object_id == marks.id);
    if frame > 0 || record.is_some() {
        marks.frames += 1;
    }
    match frame {
        0..40 if marks.frames > 0 => {
            // The target reticle's reading of the same ship.
            let look = LookReader {
                world,
                ship: Some(ship),
                listener: &view.listener,
                surface: scene.surface,
                objects,
            }
            .look(other);
            if record.is_some_and(|r| r.watch_listed) && look.is_some_and(|l| l.watch_listed) {
                marks.near.0 += 1;
            } else {
                marks.near.1 += 1;
            }
        }
        0 => {}
        40 => {
            let _ = game_app::player_target::set_target_with_guns(
                world,
                ship,
                Some(other),
                game_app::player_target::SUBOBJ_ID_NONE,
            );
        }
        41..80 => {
            if target == Some(other) {
                marks.far.0 += 1;
            } else {
                marks.far.1 += 1;
            }
        }
        80 => objects.set_watch_listed(marks.id, 0),
        _ => {
            if target.is_none() && marks.unmarked.is_none() {
                marks.unmarked = Some(frame - 80);
            }
        }
    }
    let ahead = if frame < 40 { 800.0 } else { 12_000.0 };
    let (p, m) = (me.position, me.orientation.m);
    let at = Vector::new(
        p.x - ahead * m[0][2],
        p.y - ahead * m[1][2],
        p.z - ahead * m[2][2],
    );
    world.beam_object(other, at, Matrix::IDENTITY);
}

/// PT116: the ship Mission 2 marks at its save by Ashcroft's convoy
/// (`Act_MarkObj = Transport1, 1`) has the mark on the space HUD, and stays the player's target
/// beyond 10 km; without the mark it is dropped there.
#[test]
fn a_marked_ship_stays_the_target_beyond_ten_kilometres() {
    let start = MissionStart::Space {
        system: "he03",
        pos: [-32678, 0, 37083],
        rotate: [0, 0, 0],
    };
    let run = fly_scene(
        MARKS_RUN,
        (7, 2),
        &start,
        &["key_save_scan_ashcroft"],
        &|s| s.to_owned(),
        "wait 400\n",
        u32::MAX,
    );
    let Some(out) = run else { return };
    let marks = out.marks;
    assert!(marks.frames > 90, "{marks:?} in {:#?}", out.mission);
    assert_eq!(marks.near, (40, 0), "{marks:?}");
    assert_eq!(marks.far, (39, 0), "{marks:?}");
    assert!(marks.unmarked.is_some_and(|f| f <= 2), "{marks:?}");
}

/// The landing's run: Mission 2's save before Manhattan, where an NPC's ship
/// lands at the docking ring (or without a dock); its places on the client.
fn land_before_manhattan(name: &str, at_ring: bool, player: Option<(u32, bool)>) -> ProbeOut {
    let start = MissionStart::Space {
        system: "he01",
        pos: [-32600, 0, -28810],
        rotate: [0, 0, 0],
    };
    LANDED_SHIP.set(0);
    LAND_SHIP_AFTER.set(Some((300, at_ring)));
    LAND_PLAYER_AFTER.set(player);
    let run = fly_scene(
        name,
        (7, 2),
        &start,
        &["key_save_first_save_game"],
        &|s| s.to_owned(),
        if player.is_some() {
            "wait 1400\n"
        } else {
            "wait 600\n"
        },
        u32::MAX,
    );
    LANDED_SHIP.set(0);
    LAND_SHIP_AFTER.set(None);
    LAND_PLAYER_AFTER.set(None);
    run.expect("the game's data")
}

/// PT127: an NPC's ship that lands at a docking ring flies into it for 3 s on
/// the client (`Action_Land`), the server having let go of it at once, and
/// goes with its record after that.
#[test]
fn a_landing_ship_flies_into_the_ring() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let out = land_before_manhattan("m01-land-ring", true, None);
    let landing = &out.landing;
    let seen: Vec<_> = landing.iter().map_while(|p| *p).collect();
    // The client's list still has it, which the player's ship scans: it
    // stays its contact and its target to the end, and nothing hits it.
    let flown = seen.len() - 1;
    println!(
        "target, contact, found, solid: {:?} of {flown}",
        out.landing_seen
    );
    assert_eq!(out.landing_seen, [flown, flown, flown, 0]);
    assert!((85..=100).contains(&seen.len()), "{} frames", seen.len());
    let (a, b) = (seen[2], seen[seen.len() - 1]);
    let run = (b.x - a.x).hypot(b.y - a.y).hypot(b.z - a.z);
    // 50 m/s more each second from the ship's own speed on, 100 at most.
    assert!((200.0..=300.0).contains(&run), "flew {run} m: {a:?} {b:?}");
    // The first frame is the server's landing itself, the client's starts in
    // the second. Its clock runs before the frame's physics step (PT206): in
    // the first step one frame is on it.
    let first = (seen[1].x - seen[0].x)
        .hypot(seen[1].y - seen[0].y)
        .hypot(seen[1].z - seen[0].z);
    let speed = out.landing_speed + 50.0 / 30.0;
    assert!(
        (first * 30.0 - speed).abs() < 0.2,
        "{} m/s, not {speed}",
        first * 30.0
    );
    assert!(landing[seen.len()..].iter().all(Option::is_none));
}

/// PT257: an NPC's ship that jumps through a gate or a hole leaves the client
/// as it enters the tunnel (`SetJumpState(2)`), and the server, which waits
/// for that (`bJumpedOut`), destroys it then. Nothing of it is left to the
/// player, who had it as the target.
#[test]
fn a_jumping_ship_leaves_the_world() {
    // A gate has a jump-out time, a hole none.
    for (name, gate, pos, frames) in [
        (
            "m01-jump-gate",
            "he01_to_he03",
            [-13278, 0, -80576],
            40..=50,
        ),
        (
            "m01-jump-hole",
            "he01_to_he03_hole",
            [-55281, 0, -60828],
            1..=5,
        ),
    ] {
        let start = MissionStart::Space {
            system: "he01",
            pos,
            rotate: [0, 0, 0],
        };
        LANDED_SHIP.set(0);
        JUMPED_STAYS.set(0);
        JUMP_GATE.set(Some(gate));
        LAND_SHIP_AFTER.set(Some((300, true)));
        let run = fly_scene(
            name,
            (7, 2),
            &start,
            &["key_save_first_save_game"],
            &|s| s.to_owned(),
            "wait 500\n",
            u32::MAX,
        );
        let stays = JUMPED_STAYS.get();
        LANDED_SHIP.set(0);
        JUMP_GATE.set(None);
        LAND_SHIP_AFTER.set(None);
        let Some(out) = run else { return };
        let all = out.landing.len();
        let seen = out.landing.iter().take_while(|p| p.is_some()).count();
        println!("{gate}: {seen} of {all} frames on the client, {stays} on the server");
        assert!(all > 150, "{all} frames");
        assert!(frames.contains(&seen), "{gate}: {seen} frames");
        assert!(out.landing[seen..].iter().all(Option::is_none));
        assert!(stays as usize <= seen + 3, "{stays} frames on the server");
        // The frame it goes in still scanned it.
        assert!(out.left_seen <= 1, "a target or a contact after that");
    }
}

/// The player's ship lands a second after the NPC's, at the ring and
/// without a dock, which has the client leave space during the NPC's run:
/// the player is in the base, and nothing is left of the ship.
#[test]
fn the_player_docks_while_another_ship_lands() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    for (name, at_ring, frames) in [
        ("m01-land-both", true, 85..=100),
        ("m01-land-leave", false, 30..=60),
    ] {
        let out = land_before_manhattan(name, true, Some((30, at_ring)));
        assert_eq!(out.lands.len(), 2, "{:?}", out.lands);
        assert_eq!(out.base, neuron_core::id::create_id(b"he01_01_base"));
        let seen = out.landing.iter().take_while(|p| p.is_some()).count();
        assert!(frames.contains(&seen), "{name}: {seen} frames");
        assert!(out.landing[seen..].iter().all(Option::is_none));
    }
}

/// The same without a dock (Mission 7's Quintaine): the ship goes at once,
/// its record too.
#[test]
fn a_ship_that_lands_without_a_dock_goes_at_once() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let landing = land_before_manhattan("m01-land-none", false, None).landing;
    assert!(landing.len() > 100, "{}", landing.len());
    let seen = landing.iter().take_while(|p| p.is_some()).count();
    assert!(seen <= 2, "{seen} frames");
    assert!(landing[seen..].iter().all(Option::is_none));
}

/// `Act_DockRequest` (Mission 12): near the lair in ep02 the mission asks
/// for the dock, the only way into an airlock, and the player who flies on
/// comes out in the core, where the mission goes on.
#[test]
fn the_player_flies_into_the_lair_in_mission_12() {
    // 900 m above `ep02_lair_enter`, nose down.
    let start = MissionStart::Space {
        system: "ep02",
        pos: [-1373, 1000, -1237],
        rotate: [-90, 0, 0],
    };
    let triggers = ["initiate_airlock_sequence", "jumped_to_core"];
    let script = "wait 700\n";
    let run = fly_scene(
        "m01-lair",
        (37, 12),
        &start,
        &triggers,
        &|s| s.to_owned(),
        script,
        250,
    );
    let Some(out) = run else { return };
    let order = [triggers[0], triggers[1], "in_the_core"].map(|t| fired(&out.mission, t));
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?} in {:#?}",
        out.mission
    );
}

/// The run in Mission 12's core, whose space effects are drawn.
const CORE_RUN: &str = "m01-core";

/// The power cell of Mission 12's core: near it the mission makes it
/// (`Act_SpawnLoot`), the player tractors it in with a beam to see (PT110),
/// which opens the way out (`Act_DockRequest`), and flies through it back
/// to ep02.
#[test]
fn the_power_cell_opens_the_way_out_in_mission_12() {
    // Before `ep02c_core_exit`, the cell within the tractor's reach.
    let start = MissionStart::Space {
        system: "ep02c",
        pos: [0, 0, -1150],
        rotate: [0, 0, 0],
    };
    let triggers = ["setNNObj_tractor_in_the_powercell", "got_powercell"];
    let script = "wait 200\ncommand USER_COLLECT_LOOT\nwait 600\n";
    let run = fly_scene(
        CORE_RUN,
        (37, 12),
        &start,
        &triggers,
        &|s| s.to_owned(),
        script,
        600,
    );
    let Some(out) = run else { return };
    let order = [
        triggers[0],
        triggers[1],
        "clear_objective_ep02",
        "jumped_to_escape",
    ]
    .map(|t| fired(&out.mission, t));
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?} in {:#?}",
        out.mission
    );
    // The beam is on the near cell at once and holds it for a second, with
    // its five sparks.
    assert!((25..40).contains(&out.beams.len()), "{:?}", out.beams);
    assert_eq!(out.beams.last(), Some(&6), "{:?}", out.beams);
}

/// `Act_RemoveCargo` at the end of Mission 12: as the player leaves ep01's
/// space for the planet, the power cell leaves the hold.
#[test]
fn the_power_cell_leaves_the_hold_after_mission_12() {
    let start = MissionStart::Space {
        system: "ep01",
        pos: [3000, 0, -1800],
        rotate: [0, 0, 0],
    };
    let done = "end_mission_in_space";
    let battery = "cargo = ge_s_battery_01,";
    let held = format!("cargo = lair_power_cell, 1\n{battery}");
    let edit = |save: &str| save.replacen(battery, &held, 1);
    let script =
        "wait 100\nselect ep01_dock_ring_1\nwait 5\ncommand USER_MANEUVER_DOCK\nwait 1500\n";
    let run = fly_scene("m01-cell", (37, 12), &start, &[done], &edit, script, 0);
    let Some(out) = run else { return };
    assert!(fired(&out.mission, done).is_some(), "{:#?}", out.mission);
    assert_eq!(out.removed.len(), 1, "{:?}", out.removed);
}

/// `Act_StaticCam`, `Act_CallSceneScript` and `Act_RevertCam` (Mission 1B,
/// the pirates' base blowing up): the scene has the camera for 18 s, then
/// the player gets it back.
#[test]
fn the_base_scene_of_mission_1b_returns_the_camera() {
    use game_app::space_camera::SpaceCameraMode as Mode;
    let start = MissionStart::Space {
        system: "he01",
        pos: [57000, 100, -52000],
        rotate: [0, 0, 0],
    };
    let mission = |save: &str| save.replacen("= Mission_01", "= Mission_01b", 1);
    let camera = |script| {
        let triggers = ["tm_destroy_cam", "tm_restore_pov"];
        let run = fly_scene(
            "m01-base-scene",
            (4, 1),
            &start,
            &triggers,
            &mission,
            script,
            0,
        );
        run.map(|out| out.camera.0)
    };
    let Some(scene) = camera("wait 300\n") else {
        return;
    };
    assert!(
        matches!(scene, Some(Mode::Static | Mode::Script)),
        "{scene:?}"
    );
    let after = camera("wait 700\n").expect("the data");
    assert!(
        matches!(after, Some(Mode::FirstPerson | Mode::ThirdPerson)),
        "{after:?}"
    );
}

/// PT219: with Manhattan itself as the target the Dock order is taken, and
/// the ship flies to the planet's docking ring and lands.
#[test]
fn the_player_docks_at_a_planet() {
    // 1200 m before the ring, which is 4229 m before the planet's centre.
    let start = MissionStart::Space {
        system: "he01",
        pos: [-33267, 0, -27610],
        rotate: [0, 0, 0],
    };
    let script = "wait 60\nselect he01_01\nwait 5\n\
                  command USER_MANEUVER_DOCK\nwait 900\n";
    let triggers = ["keep_door_open"];
    let edit = |save: &str| save.to_owned();
    let run = fly_scene("m01-planet", (7, 2), &start, &triggers, &edit, script, 0);
    let Some(out) = run else { return };
    assert_eq!(out.lands.len(), 1, "{:?}", out.lands);
    assert_eq!(out.base, neuron_core::id::create_id(b"he01_01_base"));
}

/// `Act_SetVibeOfferBaseHack` (Mission 2's `keep_door_open`): Manhattan's
/// docking ring takes the player in whatever its people think of them; a
/// player they hate is turned away without it.
#[test]
fn mission_2_keeps_manhattans_door_open() {
    // 1200 m before the ring.
    let start = MissionStart::Space {
        system: "he01",
        pos: [-33267, 0, -27610],
        rotate: [0, 0, 0],
    };
    let script = "wait 60\nselect Dock_Ring_he01_01\nwait 5\n\
                  command USER_MANEUVER_DOCK\nwait 900\n";
    let hated = |save: &str| {
        let group = "he_p_grp";
        let line = |l: &str| match l.strip_prefix("house = ") {
            Some(rest) if rest.trim_end().ends_with(group) => format!("house = -0.91, {group}"),
            _ => l.to_owned(),
        };
        let out: Vec<String> = save.lines().map(line).collect();
        out.join("\n") + "\n"
    };
    let docked = |triggers: &[&str]| {
        let run = fly_scene("m01-door", (7, 2), &start, triggers, &hated, script, 0);
        run.map(|out| !out.lands.is_empty())
    };
    let Some(open) = docked(&["keep_door_open"]) else {
        return;
    };
    assert!(open, "the ring lets the player in");
    assert_eq!(docked(&["dst_trig"]), Some(false), "only the mission does");
}

/// `Act_GiveNNObjs` (Mission 2's `bse_he01_03`): the objectives go to the
/// player again after `Act_SetNNHidden`, which sends nothing itself.
#[test]
fn mission_2_sends_its_objectives_on_the_battleship() {
    let start = MissionStart::Base {
        system: "he01",
        base: "he01_03_base",
    };
    let sent = |trigger| {
        let run = walk_scene("m01-objectives", (7, 2), &start, &[trigger], "wait 60\n");
        run.map(|out| out.objectives.len())
    };
    let Some(given) = sent("bse_he01_03") else {
        return;
    };
    let restored = sent("dst_trig").expect("the data");
    assert_eq!(given, restored + 1);
}

/// `Act_EnableEnc` and `Cnd_EncLaunched` (PT107): twenty seconds into the
/// fight Mission 13 turns an encounter on (`enc_counter`), and hears of its
/// wave when all its ships are there (`veilborn_5`).
#[test]
fn a_wave_of_mission_13_tells_the_mission() {
    let start = MissionStart::Space {
        system: "ep03",
        pos: [9425, 7093, 10460],
        rotate: [0, 0, 0],
    };
    let triggers = ["enc_counter", "veilborn_5"];
    // The wave comes at most 30 s after the encounter is on.
    let Some(mission) = fly_mission("m01-wave", (40, 13), &start, &triggers, 0, 1700) else {
        return;
    };
    let order = triggers.map(|name| fired(&mission, name));
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?} in {mission:#?}"
    );
}

/// A wave of Mission 13 in a save (`[MsnRandEncSave]`) is made again when the
/// player enters space, and the mission hears of it then (PT107).
#[test]
fn a_saved_wave_of_mission_13_tells_the_mission() {
    let start = MissionStart::Space {
        system: "ep03",
        pos: [9425, 7093, 10460],
        rotate: [0, 0, 0],
    };
    let id = |name: &str| neuron_core::id::create_id(name.as_bytes()).cast_signed();
    // Two ships of `MSN13_Veilborn_Fighter_Populator`, as a save writes them.
    let mut classes = format!("{}, {}, ", id("unlawful"), id("fighter"));
    for level in 1..=12 {
        classes += &format!("{}, ", id(&format!("d{level}")));
    }
    let wave = format!(
        "\n[MsnRandEncSave]\nrand_enc_owner = {}\nposition = 9425, 7093, 7460\n\
         num_ships = 2\nol_priority = 0\nhit_pts = -1\nship_type = {classes}END\n\
         ship_type = {classes}END\nnames = rand_enc_ship_0, rand_enc_ship_1, END\n",
        id("se_veilborn_5"),
    );
    let told = |save: &dyn Fn(&str) -> String| {
        let run = fly_scene(
            "m01-saved-wave",
            (40, 13),
            &start,
            &["veilborn_5"],
            save,
            "wait 60\n",
            0,
        );
        run.map(|out| fired(&out.mission, "veilborn_5").is_some())
    };
    let Some(with) = told(&|save| save.to_owned() + &wave) else {
        return;
    };
    assert!(with, "the mission hears of the saved wave");
    assert_eq!(told(&|save| save.to_owned()), Some(false), "no wave");
}

/// The run of Mission 13's end.
const FINALE_RUN: &str = "m01-finale";

/// Puts the player's ship 1500 m above the Dyson sphere's hatch, its nose
/// down, 250 frames after the generators' end: a script cannot fly there.
fn fly_at_the_hatch<I: game_app::client::Interface, C: neuron_core::time::Clock>(
    cx: &mut ClientContext<'_, I, C>,
) {
    let fired_at = cx.core.oracle.as_ref().and_then(|run| {
        let line = &run.mission[fired(&run.mission, "generators_destroyed")?];
        frame_of(line)
    });
    if fired_at.is_none_or(|f| f + 250 != cx.core.frame) {
        return;
    }
    let ship = cx.core.link.as_ref().and_then(|l| {
        let player = l.receiver.player.character_id;
        l.receiver.objects.find(player, 1)?.1.handle
    });
    if let (Some(ship), Some(session)) = (ship, cx.core.session.as_deref_mut()) {
        let down = neuron_core::math::Matrix::from_rows([
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, -1.0, 0.0],
        ]);
        let above = neuron_core::math::Vector::new(0.0, 1500.0, 0.0);
        session.world().beam_object(ship, above, down);
    }
}

/// The end of the story (PT105): Mission 13 from the hole in ep01 on. The
/// ships of the Order jump with the player (`Cnd_NPCSystemEnter`), the
/// generators' end has the mission ask for the dock at the Dyson sphere's
/// hatch (`Act_DockRequest`, the only way in: an airlock is no target of
/// the dock command), and the player flies through its leaves, which open
/// before the ship. Beyond, the mission lands the player
/// (`Act_ForceLand`), and the last scene takes them back to Manhattan.
#[test]
fn the_player_flies_through_the_hatch_to_the_end_of_mission_13() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-m13-end-{}", std::process::id()));
    let start = MissionStart::Space {
        system: "ep01",
        pos: [46000, 0, -10694],
        rotate: [0, -90, 0],
    };
    let triggers = ["goto_hole_story", "near_veilborn_gate"];
    let made = mission_user(&dir, (40, 13), &start, &triggers);
    // The script destroys what the player would shoot.
    let script = "\
waitscreen menu 1 900
wait 90
click text:LOAD GAME
waitscreen menu 18 300
wait 60
row CharSelDesc 0
click LoadCharacter
waitscreen client 2 900
wait 300
destroy VeilbornCap3
wait 60
select ep01_to_ep03_hole
wait 5
command USER_MANEUVER_DOCK
wait 1000
destroy generator
wait 1100
destroy final_generator
wait 3400
quit
";
    let out = fly_probe_with(
        FINALE_RUN,
        script,
        Some(&made),
        &|_| FRAME_SECONDS,
        // The throttle-up key, once in ep03.
        &|f, _| {
            if f == 1700 {
                vec![ProbeInput::Key(0x43, true)]
            } else {
                Vec::new()
            }
        },
        None,
        RAND_SEED,
        9000,
    );
    let _ = fs::remove_dir_all(&dir);
    let order: Vec<Option<usize>> = [
        // The gate unlocked, everyone in ep03, the generators down.
        "check_cap",
        "entering_ep03_story",
        "generators_destroyed",
        // Through the hatch, the city's generators down, landed.
        "entering_ep03b",
        "watch_endgame_object",
        "land",
        "endgame_rtc",
        // Back in Manhattan's Cityscape.
        "prep_end_rtc",
    ]
    .iter()
    .map(|name| fired(&out.mission, name))
    .collect();
    assert!(
        order.iter().all(Option::is_some) && order.is_sorted(),
        "{order:?} in {:#?}",
        out.mission
    );
}

/// The runs of the jumps out of a fight.
const FIGHT_JUMP_RUN: &str = "m01-jump-fight";

/// Puts the player's ship 1200 m before the nearest jump gate or hole of
/// its system, on its own side of it.
fn go_to_the_gate<I: game_app::client::Interface, C: neuron_core::time::Clock>(
    cx: &mut ClientContext<'_, I, C>,
) {
    use neuron_core::math::{Matrix, Vector};
    let ship = cx.core.link.as_ref().and_then(|l| {
        let player = l.receiver.player.character_id;
        l.receiver.objects.find(player, 1)?.1.handle
    });
    let world = cx.core.session.as_deref_mut().map(|s| s.world());
    let (Some(ship), Some(world)) = (ship, world) else {
        return;
    };
    let me = world.get(ship).expect("the player's ship");
    let (p, system) = (me.engine.position, me.simple.system.unwrap_or(0));
    let far = |q: Vector| (q.x - p.x).hypot(q.y - p.y).hypot(q.z - p.z);
    let gate = world
        .objects_in(system)
        .into_iter()
        .filter_map(|h| {
            let o = world.get(h)?;
            // The types of the jump gates and the jump holes.
            (o.simple.type_bits & 0x840 != 0).then_some(o.engine.position)
        })
        .min_by(|&a, &b| far(a).total_cmp(&far(b)));
    let q = gate.expect("a gate or hole in the system");
    let k = 1200.0 / far(q).max(1.0);
    let at = Vector::new(
        q.x + (p.x - q.x) * k,
        q.y + (p.y - q.y) * k,
        q.z + (p.z - q.z) * k,
    );
    world.beam_object(ship, at, Matrix::IDENTITY);
}

/// A jump out of a fight of the story while shots fly: mission `number`
/// (its `chapter`) from its save `trigger` at `pos` in the system `from`,
/// through `gate` (PT126). The player arrives in the system `to`.
fn jump_out_of_a_fight(
    (chapter, number): (u32, u32),
    trigger: &str,
    (from, pos): (&'static str, [i32; 3]),
    gate: &str,
    to: &str,
) {
    let start = MissionStart::Space {
        system: from,
        pos,
        rotate: [0, 0, 0],
    };
    // The step before the gate is at frame 800, 609 after the arrival.
    let mut script =
        format!("wait 635\nselect {gate}\nwait 5\ncommand USER_MANEUVER_DOCK\nwait 60\n");
    for wait in [200, 100, 100, 100, 700] {
        script += &format!("fire 100\nwait {wait}\n");
    }
    let run = fly_scene(
        &format!("{FIGHT_JUMP_RUN}-{number}"),
        (chapter, number),
        &start,
        &[trigger],
        &|s| s.to_owned(),
        &script,
        u32::MAX,
    );
    let Some(out) = run else { return };
    assert!(fired(&out.mission, trigger).is_some(), "{:?}", out.mission);
    assert_eq!(saved(&out.autosave, "system"), Some(to));
}

/// PT126: the client crashed at the switch, before Mission 5's gate to ve03.
#[test]
fn the_player_jumps_out_of_mission_5s_fight() {
    jump_out_of_a_fight(
        (16, 5),
        "key_fr01_05_spe",
        ("fr01", [-32304, 0, 5510]),
        "fr01_to_ve03",
        "ve03",
    );
}

/// PT126: the same at Mission 7's battle of the fleets.
#[test]
fn the_player_jumps_out_of_mission_7s_battle() {
    jump_out_of_a_fight(
        (22, 7),
        "spe_key_save_at_fleet_battle",
        ("fr09", [-22237, -50, -16394]),
        "fr09_to_fr10_hole",
        "fr10",
    );
}

/// The hail run's name.
const HAIL_RUN: &str = "m01-hail";

/// Keeps the player's ship 400 m above its target and, without one, targets
/// the nearest ship: the traffic leaves a script's ship behind.
fn target_a_ship<I: game_app::client::Interface, C: neuron_core::time::Clock>(
    cx: &mut ClientContext<'_, I, C>,
) {
    let ship = cx.core.link.as_ref().and_then(|l| {
        let player = l.receiver.player.character_id;
        l.receiver.objects.find(player, 1)?.1.handle
    });
    let world = cx.core.session.as_deref_mut().map(|s| s.world());
    let (Some(ship), Some(world)) = (ship, world) else {
        return;
    };
    let at = |world: &game_sim::object::World, h| world.get(h).map(|o| o.engine.position);
    let Some(me) = at(world, ship) else { return };
    let target = world
        .inspect(ship)
        .and_then(|i| i.ship)
        .and_then(|s| s.target);
    let nearest = || {
        world
            .objects_in(neuron_core::id::create_id(b"he01"))
            .into_iter()
            .filter(|&h| h != ship && world.get(h).is_some_and(|o| o.as_ship().is_some()))
            .filter_map(|h| {
                let p = at(world, h)?;
                Some((h, (p.x - me.x).hypot(p.y - me.y).hypot(p.z - me.z)))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(h, _)| h)
    };
    let Some(other) = target.or_else(nearest) else {
        return;
    };
    if let Some(p) = at(world, other) {
        world.beam_object(
            ship,
            neuron_core::math::Vector::new(p.x, p.y + 400.0, p.z),
            neuron_core::math::Matrix::IDENTITY,
        );
    }
    if target.is_none() {
        let _ = game_app::player_target::set_target_with_guns(
            world,
            ship,
            Some(other),
            game_app::player_target::SUBOBJ_ID_NONE,
        );
    }
}

/// PT96: the target panel's comm button hails the target, which answers
/// the player: who it is, then what it is about. Hailed again within 15 s,
/// it has one line of refusal (`FGcsPlayerHailConversation`).
#[test]
fn a_hailed_ship_answers() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-hail-{}", std::process::id()));
    let made = launch_user(&dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let text = String::from_utf8_lossy(&fs::read(&save).expect("the launch save")).into_owned();
    // In space by Manhattan, among its traffic.
    let text = text.replace(
        "base = he01_01_Base",
        "pos = -34680, -110, -26410\nrotate = 0, 0, 0",
    );
    fs::write(&save, text).expect("the save in space");
    let script = "waitscreen menu 1 900\nwait 90\nclick text:LOAD GAME\n\
                  waitscreen menu 18 300\nwait 60\nrow CharSelDesc 0\n\
                  click LoadCharacter\nwaitscreen client 2 900\nwait 300\n\
                  command USER_SWITCH_TO_TARGET\nwait 60\n\
                  clickat TargetCommButton\nwait 300\n\
                  clickat TargetCommButton\nwait 30\nquit\n";
    let run = fly_probe_with(
        HAIL_RUN,
        script,
        Some(&made),
        &|_| FRAME_SECONDS,
        &|_, _| Vec::new(),
        None,
        RAND_SEED,
        3000,
    );
    let _ = fs::remove_dir_all(&dir);
    let number = |line: &str, key: &str| -> u32 { field(line, key).parse().expect(key) };
    // The refusal is the run's last comm to the player, by the ship hailed.
    let last = run.comms.last().expect("an answer");
    let hailed = number(last, "SenderId");
    let answers: Vec<(u32, u32)> = run
        .comms
        .iter()
        .filter(|l| number(l, "SenderId") == hailed)
        .map(|l| (number(l, "frame"), number(l, "TextCount")))
        .collect();
    let (refusal, first) = answers.split_last().expect("an answer");
    assert!(first.len() >= 2, "a name and more: {answers:?}");
    assert!(
        first.iter().all(|a| a.0 < first[0].0 + 30),
        "one conversation: {answers:?}"
    );
    assert_eq!(refusal.0, first[0].0 + 300, "the second hail: {answers:?}");
    assert_eq!(refusal.1, 1, "a line of one text: {answers:?}");
}

#[test]
#[ignore = "a probe of the owner's report; about 90 s, run by hand"]
fn mission_1s_first_launch_without_a_device() {
    let out = m01_probe("m01-absent");
    println!("last: {:?}", out.last);
}

/// The probe's comm state: the inboxes' messages (sender, receiver, the
/// voice's text ids), the receiver's two channels and the world's ships.
fn comm_summary(cx: &mut ClientContext<'_, Engine<RecordingBackend>, ManualClock>) -> String {
    let mut out = String::new();
    if let Some(link) = cx.core.link.as_ref() {
        for (name, inbox) in [
            ("player", &link.receiver.player.comm.player),
            ("other", &link.receiver.player.comm.other),
        ] {
            let msgs: Vec<_> = inbox
                .records
                .iter()
                .map(|m| format!("{:#x}->{:#x} {:x?}", m.sender, m.receiver, m.text_ids))
                .collect();
            out.push_str(&format!("{name} {msgs:?}; "));
        }
    }
    if let Some(ui) = cx.interface.ui_mut() {
        match game_app::hud::receiver::find(ui)
            .and_then(|n| ui.widget::<game_app::hud::receiver::HudReceiver>(n))
        {
            Some(r) => out.push_str(&format!(
                "A {:?} active {} | B {:?} active {}; ",
                r.slots.a.channel, r.slots.a.active, r.slots.b.channel, r.slots.b.active
            )),
            None => out.push_str("no HudReceiver; "),
        }
    }
    if let Some(world) = cx.core.session.as_deref_mut().map(|s| s.world()) {
        let ships = world
            .objects_in(neuron_core::id::create_id(b"he01"))
            .into_iter()
            .filter(|&h| world.get(h).is_some_and(|o| o.as_ship().is_some()))
            .count();
        out.push_str(&format!("ships {ships}"));
    }
    out
}

/// The player ship's position and its behaviour manager's directive.
fn player_pose(
    cx: &mut ClientContext<'_, Engine<RecordingBackend>, ManualClock>,
) -> Option<([f32; 3], [i32; 3])> {
    let link = cx.core.link.as_ref()?;
    let ship = link
        .receiver
        .objects
        .find(link.receiver.player.character_id, 1)
        .and_then(|(_, o)| o.handle)?;
    let world = cx.core.session.as_deref_mut()?.world();
    let p = world.get(ship)?.engine.position;
    let directive = world.behavior_manager(ship)?.state.directive;
    Some(([p.x, p.y, p.z], directive))
}

/// A `chasecam` line as the C++ oracle writes it (`FOracleJson`'s hex
/// floats) reads back as the port's trace's fields.
#[test]
fn a_chasecam_record_reads_as_the_ports_trace() {
    use neuron_core::math::Vector;
    let t = ChaseSolveTrace {
        reset: false,
        dt: 1.0 / 30.0,
        speed: 80.5,
        ship: Vector::new(-33354.484, -3.176, -26369.295),
        slack: 0.25,
        look: 4.275,
        throttle: Vector::new(0.1, -0.5, 0.0),
        local: Vector::new(0.2, -0.4, 0.01),
        angle: 0.03,
        fraction: 0.7,
        rate: 0.9,
        pos: Vector::new(-33305.93, 14.885, -26375.555),
    };
    let fields = chase_fields(&t);
    let mut line = String::from("{\"frame\":911,\"rec\":\"chasecam\"");
    for (k, bits) in &fields {
        if *k == "reset" {
            line += &format!(",\"{k}\":{}", bits[0] == 1);
        } else if bits.len() == 1 {
            line += &format!(",\"{k}\":\"{:08x}\"", bits[0]);
        } else {
            let items: Vec<String> = bits.iter().map(|b| format!("\"{b:08x}\"")).collect();
            line += &format!(",\"{k}\":[{}]", items.join(","));
        }
    }
    line += "}";
    assert_eq!(parse_chase(&line), Some((911, fields)));
}

/// PT9's comparison run: the m01 probe (M01A from its start save) at other
/// frame times (`RT_MODE`), for `RT_SIM` seconds of flight.
#[test]
#[ignore = "a probe of PT9; run by hand"]
fn rt_m01_frame_times() {
    let mode = std::env::var("RT_MODE").unwrap_or_else(|_| "fixed".into());
    let sim: f64 = std::env::var("RT_SIM")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(300.0);
    let jitter = |f: u32| -> f64 {
        let h = f.wrapping_mul(2_654_435_761) >> 16;
        1.0 / 60.0 + (f64::from(h % 1000) / 1000.0) * (1.0 / 20.0 - 1.0 / 60.0)
    };
    let fixed = |dt: f64| move |_: u32| dt;
    let dt_box: Box<dyn Fn(u32) -> f64> = match mode.as_str() {
        "jitter" => Box::new(jitter),
        "0.1" => Box::new(fixed(0.1)),
        "0.25" => Box::new(fixed(0.25)),
        "60" => Box::new(fixed(1.0 / 60.0)),
        "144" => Box::new(fixed(1.0 / 144.0)),
        "fixed" => Box::new(fixed(FRAME_SECONDS)),
        v => Box::new(fixed(v.parse().unwrap())),
    };
    let mean = match mode.as_str() {
        "0.1" => 0.1,
        "0.25" => 0.25,
        "60" => 1.0 / 60.0,
        "144" => 1.0 / 144.0,
        "fixed" | "jitter" => FRAME_SECONDS,
        v => v.parse().unwrap(),
    };
    // The launch comes after about 1500 frames of menus and base at the
    // script's own waits (frames); the flight gets `sim` seconds.
    let flight = (sim / mean) as u32;
    let dir = std::env::temp_dir().join(format!("outpost-m01rt-{}", std::process::id()));
    let made = m01_user(&dir);
    let script = format!(
        "waitscreen menu 1 900\nwait 90\nclick text:LOAD GAME\nwaitscreen menu 18 300\nwait 60\nrow CharSelDesc 0\nclick LoadCharacter\nwaitscreen client 3 900\nwait 300\nclickat RoomControl2\nwaitscreen client 2 {}\nwait {flight}\nquit\n",
        (50.0 / mean) as u32
    );
    let out = fly_probe_with(
        "m01-rt",
        &script,
        Some(&made),
        &*dt_box,
        &|_, _| Vec::new(),
        None,
        RAND_SEED,
        flight + 4000,
    );
    let _ = fs::remove_dir_all(&dir);
    println!(
        "RT mode {mode}: last {:?} camera {:?}",
        out.last, out.camera
    );
}

/// PT9's gate run: NEW GAME through the opening, he01_01_Base (the
/// opening's `Act_ForceLand`), Juni's offer and M01A's launch (o1's script
/// after its load) in one session, at a frame time (`RT_MODE`: `fixed`,
/// `jitter` or seconds). The cruiser's hit and the player's release must
/// follow `com_0190`: before the launch took the base's system as the
/// player's (`SetPlayerBaseIdbaseline`), the client stepped the opening's
/// system's physics and nothing in he01 moved.
#[test]
#[ignore = "PT9's gate: about a minute in release, run by hand"]
fn rt_new_game_to_m01() {
    let mode = std::env::var("RT_MODE").unwrap_or_else(|_| "fixed".into());
    let jitter = |f: u32| -> f64 {
        let h = f.wrapping_mul(2_654_435_761) >> 16;
        1.0 / 60.0 + (f64::from(h % 1000) / 1000.0) * (1.0 / 20.0 - 1.0 / 60.0)
    };
    let fixed = |dt: f64| move |_: u32| dt;
    let dt_box: Box<dyn Fn(u32) -> f64> = match mode.as_str() {
        "jitter" => Box::new(jitter),
        "fixed" => Box::new(fixed(FRAME_SECONDS)),
        v => Box::new(fixed(v.parse().unwrap())),
    };
    let offer = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../CppSource/OutpostFrontier/oracle/mission_offer.txt"),
    )
    .expect("mission_offer.txt");
    let tail: String = offer
        .split_once("waitscreen client 3 900\n")
        .map(|(_, t)| t.to_string())
        .expect("o1's load");
    // `RT_EXTEND=<n>` (PT10): instead of o1's quit after `space-end`, n
    // blocks of o1d's (a pop-up closed, 60 frames, the pirates destroyed),
    // so the run goes on towards M01A's end.
    let extend: u32 = std::env::var("RT_EXTEND")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let tail = if extend > 0 {
        let body = tail
            .trim_end()
            .strip_suffix("quit")
            .expect("o1 ends with quit");
        // `RT_PLAN` (`block:target:maneuver/maneuver;...`, by first block;
        // a target `-` ends the select phase before it). Mission 1 to
        // M01B's SUCCEED (f67570 on main at 6a6eaf25d; the `#` ids are the
        // session's spawn order and move with its timing, so check the
        // `PLAYER` lines when they do): Goto then Dock at
        // he01_Trade_Lane_Ring_146 from block 0; formation on transport1
        // (`#96`) from 60; dock at he01_02_dock_ring from 140; at 166 the
        // raw lines `waitscreen room 2758929350 9000`, `clickat
        // MissionCloseButton`, `clickat ButtonControl1`, `clickat
        // RoomControl2`, `waitscreen client 8 1800`, `clickat
        // NavMapContinueButton` (Pittsburgh's launch and M01B's briefing);
        // formation on gmg_leader (`#116`) from 170; `-` at 375; raw
        // `clickat text:Mission Waypoint` and `command USER_MANEUVER_GOTO`
        // every 10 blocks from 377 to 587 (the nav markers); formation on
        // King (`#115`) from 592, with raw `destroy lbl_launch_host` and
        // `destroy base_pirate` every 5 blocks from 596; `-` at 728 and
        // raw `clickat ContactListNameText1` (the Mission Waypoint row
        // under King's; a `text:` click takes King's row, whose text node
        // keeps an earlier caption under the label it draws) and `command
        // USER_MANEUVER_GOTO` every 10 blocks from 729 (the debrief at
        // Breakwater). `RT_EXTEND=1200 RT_MAX=110000`: tm_end1b at f67560;
        // with `RT_OPTIONS` at the owner's options the ids are `#93`,
        // `#113` and `#112`, and tm_end1b comes at f67620. `RT_SPEW`
        // counts the run's dump lines (FLSpew), grouped.
        // `RT_FX` draws each frame as `run` does, with the space state's
        // effects (their walk, expiry and `EffectFreezeToWorld`), and prints
        // the live effects by type (`FX`).
        // from its block on, every fifth block the player selects the
        // phase's target (a nickname or `#<id>`) and runs its next
        // maneuver, a player's way through the mission (to a trade lane, a
        // formation, a base's dock), as o1d docks.
        let plan: Vec<(u32, String, Vec<String>)> = std::env::var("RT_PLAN")
            .unwrap_or_default()
            .split(';')
            .filter_map(|p| {
                let mut f = p.splitn(3, ':');
                let block = f.next()?.trim().parse().ok()?;
                let target = f.next()?.to_string();
                let acts = f.next()?.split('/').map(str::to_string).collect();
                Some((block, target, acts))
            })
            .collect();
        // A phase whose target is `!` is raw script lines, run once at its
        // block (`waitscreen`, a launch tab's `clickat`), and the select
        // phase before it goes on around it.
        let (raw, plan): (Vec<_>, Vec<_>) = plan.into_iter().partition(|(_, t, _)| t == "!");
        let blocks: String = (0..extend)
            .map(|i| {
                let lines: String = raw
                    .iter()
                    .filter(|(b, ..)| *b == i)
                    .flat_map(|(_, _, l)| l.iter().map(|l| format!("{l}\n")))
                    .collect();
                let phase = plan.iter().rev().find(|(b, ..)| *b <= i);
                let d = match phase {
                    Some((b, target, acts)) if target != "-" && (i - b) % 5 == 0 => {
                        let act = &acts[((i - b) as usize / 5) % acts.len()];
                        format!("select {target}\nwait 2\ncommand {act}\n")
                    }
                    _ => String::new(),
                };
                format!("{lines}{d}clickat MissionCloseButton\nwait 60\ndestroy pirates\n")
            })
            .collect();
        format!("{body}{blocks}quit\n")
    } else {
        tail
    };
    let script = format!(
        "waitscreen menu 1 900\nwait 90\nclick text:NEW GAME\nwaitscreen client 2 600\nwaitscreen client 3 200000\n{tail}"
    );
    let max: u32 = std::env::var("RT_MAX")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(16200);
    // `RT_SPEW`: the port's `FDUMP` lines along the run (its FLSpew),
    // grouped with their digits as `#` and counted.
    let spew = std::env::var("RT_SPEW").is_ok().then(SpewCount::default);
    let _guard = spew.clone().map(tracing::subscriber::set_default);
    let out = fly_probe_with(
        "m01-rt-ng",
        &script,
        None,
        &*dt_box,
        &|_, _| Vec::new(),
        None,
        RAND_SEED,
        max,
    );
    println!(
        "RT ng mode {mode}: last {:?} camera {:?}",
        out.last, out.camera
    );
    if let Some(spew) = &spew {
        let counts = spew.0.lock().expect("the spew counts");
        let mut lines: Vec<_> = counts.iter().collect();
        lines.sort_by_key(|l| std::cmp::Reverse(l.1.0));
        for (text, (n, first)) in lines {
            println!("SPEW {n:>7} first f{first:<6} {text}");
        }
    }
    if !outdir().join("data").is_dir() {
        return;
    }
    let fired = |trigger: &[u8]| {
        let id = neuron_core::id::create_id(trigger);
        let key = format!("\"rec\":\"fire\",\"trigger\":{id},");
        out.mission.iter().find_map(|r| {
            let frame = r.strip_prefix("{\"frame\":")?.split(',').next()?;
            r.contains(&key).then(|| frame.parse::<u32>().ok())?
        })
    };
    let call = fired(b"com_0190").expect("M01A reached com_0190");
    for trigger in [
        &b"pjh_dlg_donau_hit"[..],
        b"rh_cruiser_impact_cam",
        b"com_prepcockpit",
        b"tm_releaseP1",
    ] {
        let at = fired(trigger).unwrap_or_else(|| {
            panic!(
                "{} never fired after com_0190",
                String::from_utf8_lossy(trigger)
            )
        });
        assert!(
            at >= call,
            "{} before com_0190",
            String::from_utf8_lossy(trigger)
        );
    }
}

/// A `tracing` subscriber that counts the port's `FDUMP` lines (target
/// `neuron_core::diag::DUMP_TARGET`), keyed by the message with each run of
/// digits as `#`: the count and the first oracle frame each was seen at
/// (the frame the counter reads when it is set, 0 otherwise).
#[derive(Clone, Default)]
struct SpewCount(std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, (u32, u32)>>>);

/// The frame the probe is on, for [`SpewCount`].
static SPEW_FRAME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

struct SpewMessage(String);

impl tracing::field::Visit for SpewMessage {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

impl tracing::Subscriber for SpewCount {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target() == neuron_core::diag::DUMP_TARGET
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut message = SpewMessage(String::new());
        event.record(&mut message);
        let mut key = String::with_capacity(message.0.len());
        let mut digits = false;
        for c in message.0.trim().chars() {
            if c.is_ascii_digit() {
                if !digits {
                    key.push('#');
                }
                digits = true;
            } else {
                digits = false;
                key.push(c);
            }
        }
        let key = format!("{} {key}", event.metadata().level());
        let frame = SPEW_FRAME.load(std::sync::atomic::Ordering::Relaxed);
        let mut counts = self.0.lock().expect("the spew counts");
        let entry = counts.entry(key).or_insert((0, frame));
        entry.0 += 1;
        if entry.0 <= 3 {
            println!("SPEWRAW f{frame} {}", message.0.trim());
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// PT184: who flies with the cockpit's camera has it at the next launch,
/// and again when the save is loaded: the choice is in the save's session
/// flags. The base between has the arrow (PT187), and the second flight as
/// many windows as the first (PT160).
#[test]
fn the_cockpit_camera_outlives_a_landing_and_a_load() {
    use game_app::space_camera::SpaceCameraMode;
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-cockpit-{}", std::process::id()));
    let made = launch_user(&dir);
    let launch = LAUNCH_SCRIPT
        .replace("dump base\n", "")
        .replace("dump space\nquit\n", "");
    let run = |name, script: &str| {
        fly_probe_with(
            name,
            &(launch.clone() + script),
            Some(&made),
            &|_| FRAME_SECONDS,
            &|_, _| Vec::new(),
            None,
            RAND_SEED,
            9000,
        )
    };
    assert_eq!(
        run("chase", "quit\n").camera.0,
        Some(SpaceCameraMode::ThirdPerson)
    );
    let landed = run(
        "cockpit",
        "command USER_COCKPIT_CAMERA_MODE\nwait 30\nselect Dock_Ring_he01_01\nwait 5\n\
         command USER_MANEUVER_DOCK\nwaitscreen client 3 5400\nwait 300\n\
         clickat ButtonControl1\nwait 150\nclickat RoomControl2\nwait 200\n\
         clickat ButtonControl1\nwait 150\nclickat RoomControl2\n\
         waitscreen client 2 1800\nwait 900\nquit\n",
    );
    assert_eq!(
        landed.camera.0,
        Some(SpaceCameraMode::FirstPerson),
        "the next launch"
    );
    assert_eq!(saved(&landed.autosave, "interface"), Some("11"));
    // The base after the flight has the arrow, not the flight's cursor
    // (PT187).
    let landing = landed.cursors.windows(3).find(|w| !w[0].0 && w[1].0);
    let base = landed.cursors.iter().rfind(|c| c.0).expect("the base");
    assert!(
        landing.is_some() && base.1 == "arrow",
        "{:?}",
        landed.cursors
    );
    assert!(
        landed.cursors.iter().any(|c| c.1 == "cross"),
        "the flight's"
    );
    // A landing and a launch leave no window behind (PT160).
    let flights: Vec<usize> = landed
        .windows
        .iter()
        .filter(|w| !w.0)
        .map(|w| w.1)
        .collect();
    assert!(
        matches!(flights[..], [_menu, first, second] if first == second),
        "{:?}",
        landed.windows
    );
    // Its save loaded in a new process: the flag alone names the camera.
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    fs::write(&save, &landed.autosave).expect("the save");
    let loaded = run("cockpit-load", "quit\n").camera.0;
    assert_eq!(
        loaded,
        Some(SpaceCameraMode::FirstPerson),
        "the loaded game"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// PT186: the pause menu is the game's; its key does nothing in the main
/// menu, whose room is no base of the player's.
#[test]
fn the_pause_key_does_nothing_in_the_main_menu() {
    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = std::env::temp_dir().join(format!("outpost-menu-f1-{}", std::process::id()));
    fs::create_dir_all(&user).expect("an empty user folder");
    let script = "waitscreen menu 1 900\nwait 90\ncommand USER_PAUSE\nwait 30\ndump menu\nquit\n";
    let run = run_client_script("menu-f1.txt", script, "menu-f1", &user, None);
    let _ = fs::remove_dir_all(&user);
    assert!(!run.tree.is_empty(), "the menu");
    assert!(!run.tree.iter().any(|l| l.contains("NN_Pause")));
}

/// PT287: a save that starts in space loaded over a running game, from the
/// pause menu: the new server's game data has the room detail option's value
/// before any room has run, and a comm window's face its finest level.
#[test]
fn a_load_in_space_over_a_game_keeps_the_faces_detail() {
    use game_app::client_state::EnvironmentKind;
    use game_app::hud::comm::{CommCostume, make_portrait_body};
    use game_sim::data::costume::nickname_id;

    if !outdir().join("data").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let dir = std::env::temp_dir().join(format!("outpost-faces-{}", std::process::id()));
    let made = launch_user(&dir);
    let save = made.join("Accts").join("SinglePlayer").join("Launch.fl");
    let mut text = Vec::new();
    for line in fs::read(&save)
        .expect("the launch save")
        .split_inclusive(|&b| b == b'\n')
    {
        let key = line.split(|&b| b == b'=').next().unwrap_or_default();
        text.extend_from_slice(match key.trim_ascii() {
            b"system" => b"system = he02\n",
            b"base" => b"pos = 3575, 0, 37267\nrotate = 0, 0, 0\n",
            _ => line,
        });
    }
    fs::write(&save, text).expect("the save in space");
    let servers = std::cell::Cell::new(0);
    play_game(&made, &servers, &|game| {
        let mut perf = game_app::perf_options::PerfOptions::default();
        let options = fs::read(
            outdir()
                .join("../crates/game-app/tests/fixtures")
                .join("owner_perf_options.ini"),
        );
        perf.load(options.ok(), None);
        assert_eq!(perf.applied(b"rtc_performance"), Some(1.0));
        game.cx.set_perf_options(perf);
        let slider = |game: &mut Played<'_, '_>| {
            let session = game.cx.core.session.as_deref().expect("the server");
            session.world_ref().data_arc().rtc_slider.slider.get()
        };
        let levels = |game: &mut Played<'_, '_>| {
            let session = game.cx.core.session.as_deref().expect("the server");
            let data = session.world_ref().data_arc();
            let costume = CommCostume {
                parts: [
                    nickname_id(b"sh_female2_head_gen"),
                    nickname_id(b"pl_female2_journeyman_body"),
                    nickname_id(b"benchmark_female_hand_left"),
                    nickname_id(b"benchmark_female_hand_right"),
                ],
                accessories: Vec::new(),
            };
            let engine = &mut game.cx.interface;
            let made = make_portrait_body(engine, &data, &costume).expect("the face");
            let face = engine.deformable_mut(made.body).expect("the body");
            face.parts
                .iter()
                .map(|p| p.meshes.len())
                .collect::<Vec<_>>()
        };
        game.at_the_menu();
        game.press_load();
        game.until("space", |g| g.kind() == Some(EnvironmentKind::Space));
        game.frames(60);
        assert_eq!(slider(game), 1.0);
        let first = levels(game);

        let before = servers.get();
        game.pause();
        // Resume, load, options and quit in space.
        game.click("PauseButtonBox1");
        game.pick(0);
        game.click("LoadSave_LoadGame");
        game.until("another server", |_| servers.get() != before);
        game.until("space again", |g| g.kind() == Some(EnvironmentKind::Space));
        game.frames(60);
        let (again, second) = (slider(game), levels(game));
        println!("the slider {again}, the faces' levels {first:?} and {second:?}");
        assert_eq!(second, first, "the same face after the load");
        assert_eq!(again, 1.0);
    });
    let _ = fs::remove_dir_all(&dir);
}
/// TEMP: one oracle script from a kept user folder.
#[test]
#[ignore = "TEMP"]
fn zz_chain() {
    neuron_core::rng::log_draws(true);
    let script_path = std::env::var("Z_SCRIPT").unwrap();
    let mut script = fs::read_to_string(&script_path).expect("the script");
    let user = std::env::var("Z_USER").ok().map(PathBuf::from);
    if user.is_none() {
        let (_, t) = script.split_once("waitscreen client 3 900\n").unwrap();
        script = format!("waitscreen menu 1 900\nwait 90\nclick text:NEW GAME\nwaitscreen client 2 600\nwaitscreen client 3 200000\n{t}");
    }
    let max: u32 = std::env::var("RT_MAX").ok().and_then(|v| v.parse().ok()).unwrap_or(20000);
    let _ = fly_probe_with(
        if std::env::var_os("Z_ABS").is_some() { "m01-rt-z-absent" } else { "m01-rt-z" },
        &script,
        user.as_deref(),
        &|_| FRAME_SECONDS,
        &|_, _| Vec::new(),
        None,
        RAND_SEED,
        max,
    );
}
