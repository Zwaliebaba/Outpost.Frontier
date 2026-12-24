//! The volumetric nebula drawn by the whole client (work package P6.4, feature
//! `volumetric-nebula`): a save in he01's Badlands nebula, at its edge and
//! before it, loaded through the client's context and this package's
//! in-process server on `outdir/`, each frame drawn as `run` draws it.
//!
//! - `the_client_draws_the_nebula`: at each place the frame draws the
//!   volumes the space state picked, two full-screen passes each. On Windows
//!   the same volumes are drawn again on the software device over a white
//!   and a black scene: how much light they add and how much of the scene
//!   they hide, on average, stays within bounds.
//!
//! With `OUTPOST_VOLUME_DUMP` naming a directory the passes' registers are
//! written there. Without the data it prints a notice.
#![cfg(feature = "volumetric-nebula")]

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::client::{ClientContext, client_states};
use game_app::client_state::ClientStateId;
use game_app::environment::volume::VolumeDraws;
use game_app::frame::{FrameState, enter_next_state, update_client_frame};
use game_app::keymap::{GroupResult, KEY_MAP_PATH, KeyMapFiles};
use game_app::oracle::OracleRun;
use game_app::oracle::script::{FRAME_SECONDS, OracleScript, RAND_SEED};
use game_app::session::{LocalClientEnd, LocalServerRequest, Session};
use game_app::timing::ClientTiming;
use game_logic::startup::LocalStartupInfo;
use neuron_client::engine::{Engine, EngineConfig, FrameInput};
use neuron_client::render::appearance::Camera;
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::render::pass::{ExDraw, PassTarget};
use neuron_client::render::volume::REGISTERS;
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::tree::Ui;
use neuron_client::window::DisplayMode;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::time::ManualClock;
use neuron_core::vfs::Host;
use outpost_frontier::local_server::{RealClock, start_local_server};

/// The byte-order mark the catalog build puts before a card.
const CARD_BOM: [u8; 2] = [0xFF, 0xFE];

fn outdir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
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
fn engine() -> Engine<RecordingBackend> {
    let mode = DisplayMode {
        width: 1024,
        height: 768,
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
    // `WINFACTORY<NavBar>` and walk mode's panel, as `run` registers them.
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

/// The client's context the tests drive: the engine on the recording
/// backend and the oracle's manual clock.
type Cx<'a> = ClientContext<'a, Engine<RecordingBackend>, ManualClock>;

/// One drawn frame as the judge sees it: the camera that drew the scene, if
/// one did, and the volumes the space state picked.
struct Drawn {
    camera: Option<game_app::client_state::SceneCamera>,
    volumes: VolumeDraws,
}

/// The oracle script `text` run from `user` through the client's context
/// and this package's in-process server on `outdir/`, each frame drawn as
/// `run` draws it, until `judge` answers `true` or the client quits or
/// reaches `last_frame`. Answers the user folder as the run left it.
fn drive(
    text: &str,
    user: &Path,
    last_frame: u32,
    judge: &mut dyn FnMut(&mut Cx<'_>, Drawn) -> bool,
) {
    let mut start = |request: &LocalServerRequest| -> Option<(Box<dyn Session>, LocalClientEnd)> {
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
    let mut oracle = OracleRun {
        script: OracleScript::start(text, "nebula", "out"),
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
    oracle.script.note_seed(RAND_SEED, 1000.0);
    let mut cx = ClientContext::new(
        engine(),
        ClientTiming::new(ManualClock::new(Some(1000))),
        Some(oracle),
        &mut start,
        LocalServerRequest {
            install_dir: outdir(),
            user_data: user.to_path_buf(),
            seed: RAND_SEED,
            oracle: true,
        },
        Box::new(move || {
            t += 0.001;
            t
        }),
    );
    let ini = fs::read(outdir().join("OutpostFrontier.ini")).ok();
    let config = game_app::startup_config::StartupConfig::load(ini.clone(), &[]);
    cx.core.hud_ini = ini
        .as_deref()
        .and_then(|ini| game_app::hud::hud_ini(ini, &config.data_path));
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
    while !cx.core.quit_posted && cx.core.frame < last_frame {
        update_client_frame(&mut frame, &mut states, &mut cx, FRAME_SECONDS);
        // The engine's frame as `run` draws it.
        let mut scene_camera = states.scene_camera();
        let objects = cx.core.link.as_ref().map(|l| &l.receiver.objects);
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
                    tunnel: None,
                    in_tunnel: false,
                })
            }
            _ => game_app::space_effects::Frame::Free(effects),
        });
        let input = FrameInput {
            ui_updated: true,
            sounds_ticked: std::mem::take(&mut cx.core.sounds_ticked),
            materials_ticked_by_states: true,
            ..FrameInput::idle(FRAME_SECONDS)
        };
        match scene_camera.as_mut() {
            Some(c) => cx.interface.frame_scene(input, c, None, space.as_mut()),
            None => cx
                .interface
                .frame_scene(input, &mut Viewer, None, space.as_mut()),
        };
        let volumes = states
            .space_app()
            .map(|app| app.effects.volumes.clone())
            .unwrap_or_default();
        states.after_draw_current(&mut cx);
        enter_next_state(&mut frame, &mut states, &mut cx);
        let drawn = Drawn {
            camera: scene_camera,
            volumes,
        };
        if judge(&mut cx, drawn) {
            break;
        }
    }
}

/// A fresh user folder in the temporary directory.
fn user_folder(name: &str) -> PathBuf {
    let user = std::env::temp_dir().join(format!("outpost-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&user);
    fs::create_dir_all(&user).expect("the user folder");
    user
}

/// A user folder whose newest save has the login's ship in he01's space at
/// `pos`, made from the server's own `Restart.fl`.
fn user_in_space(name: &str, pos: [f32; 3], turn: [f32; 3]) -> PathBuf {
    let user = user_folder(name);
    drive("waitscreen menu 1 900\nquit\n", &user, 1000, &mut |_, _| {
        false
    });
    let accounts = user.join("Accts").join("SinglePlayer");
    let restart = fs::read(accounts.join("Restart.fl")).expect("the login's Restart.fl");
    let [x, y, z] = pos;
    let [a, b, c] = turn;
    let place = format!("system = he01\npos = {x}, {y}, {z}\nrotate = {a}, {b}, {c}\n");
    let mut save = Vec::new();
    for line in restart.split_inclusive(|&b| b == b'\n') {
        let key = line.split(|&b| b == b'=').next().unwrap_or_default();
        match key.trim_ascii() {
            b"system" => save.extend_from_slice(place.as_bytes()),
            b"pos" | b"rotate" | b"base" | b"Mission" => {}
            _ => save.extend_from_slice(line),
        }
    }
    fs::write(accounts.join("Launch.fl"), save).expect("the save");
    user
}

/// Loads the newest save and stays in space for its first ten seconds.
const LOAD: &str = "waitscreen menu 1 900
wait 90
click text:LOAD GAME
waitscreen menu 18 300
wait 60
row CharSelDesc 0
click LoadCharacter
waitscreen client 2 900
wait 300
quit
";
/// The frame in space the volumes are judged in: the entry's letterbox and
/// fade are over.
const JUDGED: u32 = 300;

/// A place, and what the volumes do there on average over the picture: the
/// light they add (of 255) and the part of the scene they hide. The plain
/// nebula's picture has 23, 37, 11, 10 and 7 there (run 51330436221).
struct Place {
    name: &'static str,
    pos: [f32; 3],
    turn: [f32; 3],
    light: std::ops::RangeInclusive<f64>,
    hidden: std::ops::RangeInclusive<f64>,
}

const PLACES: [Place; 5] = [
    Place {
        name: "inside",
        pos: [-7460.0, 0.0, 63_000.0],
        turn: [0.0; 3],
        light: 15.0..=60.0,
        hidden: 0.9..=1.0,
    },
    Place {
        name: "pocket",
        pos: [-10_844.0, 0.0, 79_591.0],
        turn: [0.0; 3],
        light: 15.0..=60.0,
        hidden: 0.9..=1.0,
    },
    Place {
        name: "edge",
        pos: [-34_000.0, 0.0, 32_800.0],
        turn: [0.0; 3],
        light: 4.0..=45.0,
        hidden: 0.3..=0.9,
    },
    Place {
        name: "outside-lit",
        pos: [-7460.0, 2000.0, 10_000.0],
        turn: [0.0, 180.0, 0.0],
        light: 4.0..=45.0,
        hidden: 0.5..=1.0,
    },
    Place {
        name: "outside-backlit",
        pos: [-7460.0, 2000.0, 130_000.0],
        turn: [0.0; 3],
        light: 4.0..=45.0,
        hidden: 0.5..=1.0,
    },
];

/// The mean light (red, green and blue) and the mean hidden part of
/// `volumes` through `camera`, drawn on the software device over an empty
/// scene.
#[cfg(windows)]
fn measure(camera: &mut dyn Camera, volumes: &VolumeDraws) -> ([f64; 3], f64) {
    use neuron_client::platform::d3d12::AdapterChoice;
    use neuron_client::platform::d3d12::backend::D3d12Backend;
    use neuron_client::render::ff::defaults::Defaults;
    use neuron_client::render::ff::device::{ClearFlags, Device};
    use neuron_client::render::ff::state::PipelineProperty;
    use neuron_client::render::volume::VolumeRenderer;

    let backend = D3d12Backend::new(AdapterChoice::Warp, 1024, 768).expect("the software device");
    let mut device = Device::new(Defaults::builtin(), 1024, 768, backend);
    let mut renderer = VolumeRenderer::default();
    let mut mean = |clear| {
        device
            .state
            .set_pipeline(PipelineProperty::ClearColor, clear);
        device.clear(ClearFlags::TARGET | ClearFlags::DEPTH, None);
        let far = volumes.background.iter().map(|(_, volume)| (volume, true));
        let near = volumes.scene.iter().map(|volume| (volume, false));
        for (volume, no_depth) in far.chain(near) {
            assert!(renderer.draw(&mut device, camera, volume, no_depth));
        }
        let pixels = device.backend.read_back().expect("the picture");
        assert!(
            device.backend.errors.is_empty(),
            "{:?}",
            device.backend.errors
        );
        let (pixels, _) = pixels.as_chunks::<4>();
        [2, 1, 0].map(|channel| {
            let sum: u64 = pixels.iter().map(|p| u64::from(p[channel])).sum();
            sum as f64 / pixels.len() as f64
        })
    };
    let light = mean(0xff00_0000);
    let through = mean(0xffff_ffff);
    let through: f64 = (0..3).map(|i| through[i] - light[i]).sum::<f64>() / 3.0;
    (light, 1.0 - through / 255.0)
}

fn dump(dir: &Path, name: &str, draws: &[ExDraw]) {
    fs::create_dir_all(dir).expect("the dump's directory");
    for (i, pair) in draws.as_chunks::<2>().0.iter().enumerate() {
        let march = &pair[0].pixel_constants[..REGISTERS];
        let registers = march.iter().chain(&pair[1].pixel_constants[..5]);
        let bytes: Vec<u8> = registers.flatten().flat_map(|v| v.to_le_bytes()).collect();
        fs::write(dir.join(format!("game-{name}-{i}.f32")), bytes).expect("the dump");
    }
}

#[test]
fn the_client_draws_the_nebula() {
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let into = std::env::var_os("OUTPOST_VOLUME_DUMP").map(PathBuf::from);
    for place in &PLACES {
        let name = place.name;
        let user = user_in_space(name, place.pos, place.turn);
        let mut space = 0;
        let mut judged = false;
        drive(LOAD, &user, 2400, &mut |cx, mut drawn| {
            let draws = std::mem::take(&mut cx.interface.device().backend.ex.draws);
            cx.interface.device().backend.draws.clear();
            let Some(camera) = drawn.camera.as_mut() else {
                return false;
            };
            space += 1;
            if space < JUDGED {
                return false;
            }
            judged = true;
            let volumes = &drawn.volumes;
            let count = volumes.background.len() + volumes.scene.len();
            println!("{name}: {count} volumes, {} passes", draws.len());
            assert!(count > 0, "{name}: the nebula is drawn");
            assert_eq!(draws.len(), 2 * count, "{name}: two passes each");
            for pair in draws.as_chunks::<2>().0 {
                assert!(matches!(pair[0].target, PassTarget::Texture(_)));
                assert_eq!(pair[1].target, PassTarget::Scene);
            }
            if let Some(dir) = &into {
                dump(dir, name, &draws);
            }
            #[cfg(windows)]
            {
                let ([r, g, b], hidden) = measure(camera, volumes);
                println!("{name}: light {r:.1} {g:.1} {b:.1}, hidden {hidden:.3}");
                let light = (r + g + b) / 3.0;
                assert!(place.light.contains(&light), "{name}: light {light}");
                assert!(place.hidden.contains(&hidden), "{name}: hidden {hidden}");
                // The nebula's violet: its fog is 10, 7, 30.
                assert!((0.25..0.7).contains(&(r / b)), "{name}: {r} of {b}");
                assert!((0.17..0.7).contains(&(g / b)), "{name}: {g} of {b}");
            }
            #[cfg(not(windows))]
            let _ = (camera, &place.light, &place.hidden);
            true
        });
        let _ = fs::remove_dir_all(&user);
        assert!(judged, "{name}: the run reached the judged frame");
    }
}
