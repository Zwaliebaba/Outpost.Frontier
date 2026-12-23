//! The space scene drawn by the whole client (the owner's empty-scene
//! report, 2026-12-01): a new game from an empty user folder through the
//! client's context (`game_app::client`) and this package's in-process
//! server on the original data in `outdir/`, `basic_play.txt` driving it
//! into space, and each frame drawn as `run` draws it
//! (`Engine::frame_scene` with the space state's scene camera and its
//! effects over the client's objects) on the recording backend.
//!
//! - `a_new_game_draws_the_station_and_ships`: in the opening (frame 300,
//!   the script camera on freeport 7) the scene's draw packets, beyond the
//!   star sphere's and the interface's, are many: the station's and the
//!   ships' parts, each with its archetype's materials. Before the fixes
//!   that came with this test the frame drew the star sphere alone: the
//!   models' parts kept the pose they were made with (no
//!   `UpdateInstance`), their `material_library` files were never loaded
//!   (no face group found its material), and the script camera's view was
//!   left stale.
//!
//!   With the feature `tick-profile` the same run checks the profile's
//!   sections (P6.5).
//!
//! Without the data it prints a notice.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::client::{ClientContext, client_states};
use game_app::client_state::ClientStateId;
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
use neuron_client::text::font::fake::FakeBackend;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::tree::Ui;
use neuron_client::window::DisplayMode;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::diag::tick_profile::{self, ClientTickSection};
use neuron_core::time::ManualClock;
use neuron_core::vfs::Host;
use outpost_frontier::local_server::{RealClock, start_local_server};

/// The byte-order mark the catalog build puts before a card.
const CARD_BOM: [u8; 2] = [0xFF, 0xFE];

/// The opening's frame the scene is judged in.
const JUDGED_FRAME: u32 = 300;

/// At least this many scene draws beyond the star sphere's (the fixed
/// client draws about 250; the broken one drew none).
const MIN_MODEL_DRAWS: usize = 100;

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

/// The sections of the last frame, a drawn frame of space: every one was
/// entered, the ones inside another add up to no more than it, and the
/// interface, the server and the game leave little of the tick out.
fn check_profile() {
    use ClientTickSection as S;
    let Some(profile) = tick_profile::current() else {
        return;
    };
    let ms = |section| profile.completed_ms(section);
    let sum = |sections: &[S]| sections.iter().map(|&s| ms(s)).sum::<f64>();
    for section in S::ALL {
        assert!(ms(section) > 0.0, "{section:?} was never entered");
    }
    for (whole, parts) in [
        (S::Tick, &[S::Ui, S::Server, S::Game][..]),
        (
            S::Game,
            &[
                S::Objects,
                S::Physics,
                S::WorldFx,
                S::Sound,
                S::Render,
                S::Present,
            ],
        ),
        (
            S::Physics,
            &[S::PhysicsStep, S::MoveBeams, S::BeamHits, S::HitDispatch],
        ),
        (S::PhysicsStep, &[S::PhysicsSimulate, S::PhysicsSync]),
        (
            S::PhysicsSimulate,
            &[
                S::PhysicsPsiPrepare,
                S::PhysicsSimUnits,
                S::PhysicsCommitHulls,
                S::PhysicsContacts,
            ],
        ),
    ] {
        assert!(
            sum(parts) <= ms(whole),
            "{whole:?}: {} of {} ms",
            sum(parts),
            ms(whole)
        );
    }
    let covered = sum(&[S::Ui, S::Server, S::Game]) / ms(S::Tick);
    assert!(covered > 0.8, "the sections cover {covered} of the tick");
}

#[test]
fn a_new_game_draws_the_station_and_ships() {
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = std::env::temp_dir().join(format!("outpost-space-draws-{}", std::process::id()));
    let _ = fs::remove_dir_all(&user);
    fs::create_dir_all(&user).expect("the user folder");
    let script_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../CppSource/OutpostFrontier/oracle/basic_play.txt");
    let script = fs::read_to_string(&script_path).expect("basic_play.txt");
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
        script: OracleScript::start(&script, "basic_play.txt", "out"),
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
            user_data: user.clone(),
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
    let mut judged = None;
    while !cx.core.quit_posted && cx.core.frame < JUDGED_FRAME {
        let profile_frame = tick_profile::frame();
        update_client_frame(&mut frame, &mut states, &mut cx, FRAME_SECONDS);
        let game_profile = tick_profile::scope(ClientTickSection::Game);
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
        let before = cx.interface.device().backend.draws.len();
        let report = match scene_camera.as_mut() {
            Some(c) => cx.interface.frame_scene(input, c, None, space.as_mut()),
            None => cx
                .interface
                .frame_scene(input, &mut Viewer, None, space.as_mut()),
        };
        states.after_draw_current(&mut cx);
        game_profile.stop();
        enter_next_state(&mut frame, &mut states, &mut cx);
        profile_frame.stop();
        if cx.core.frame.is_multiple_of(100)
            && let Some(profile) = tick_profile::current()
        {
            let line = game_app::oracle::tick_log::Frame {
                frame: cx.core.frame,
                state: states.current(),
                scene: cx.core.oracle.as_mut().and_then(|r| r.script.take_label()),
                loading: 0,
                drawn: true,
            };
            println!("{}", game_app::oracle::tick_log::line(&line, None, profile));
        }
        if cx.core.frame == JUDGED_FRAME {
            let draws = cx.interface.device().backend.draws.len() - before;
            judged = Some((
                scene_camera.is_some(),
                report.models,
                draws - report.ui_draws,
            ));
        }
    }
    let _ = fs::remove_dir_all(&user);
    check_profile();
    let (camera, models, scene_draws) = judged.expect("the run reached the judged frame");
    println!("frame {JUDGED_FRAME}: {models} models, {scene_draws} scene draws");
    assert!(camera, "the space state's camera draws the frame");
    assert!(
        models > 2,
        "models beyond the star sphere's layers: {models}"
    );
    assert!(
        scene_draws >= MIN_MODEL_DRAWS,
        "the station and the ships are drawn: {scene_draws} scene draws"
    );
}
