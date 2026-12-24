//! The base's scene drawn by the whole client (the owner's report of a black
//! base, 2026-12-01): `basic_play.txt` from an empty user folder through the
//! client's context and this package's in-process server on `outdir/`, past
//! the opening's landing into Whiteharbor, each frame drawn as `run` draws
//! it, on the recording backend.
//!
//! - `the_first_base_draws_its_room`: in the first base (frame 2300, the
//!   city scene) the gameflow state answers the room camera and the frame
//!   draws the room's props: many draw packets beyond the interface's.
//!   The room pass sets the props' lights (`CollectRoomLights`,
//!   `ApplyObjectLighting`): props are drawn with room lights linked, and
//!   scene draws reach the backend with lights enabled. The room's five
//!   characters are drawn, out of the story scene's view.
//! - `the_smokers_cigarette_follows_his_hand`: the first base's arrival
//!   scene (Sinclair's, `s002xe_nrml_sinclair_li_01_cityscape_01.thn`)
//!   connects its PDA and, about 9.8 s in, its cigarette to the extras'
//!   hands (`CONNECT_HARDPOINTS`, the owner's report of a missing
//!   cigarette, 2026-12-03): both props are detached (their own draw skips
//!   them) and the cigarette's instance is a child in the smoker's tree,
//!   which the character's draw renders. `basic_play.txt` waits 400 more
//!   frames for it.
//! - `the_bar_draws_its_characters` (`OUTPOST_CLIENT_ORACLE_ROOT`):
//!   `bar_screens.txt` from v1's user folder into the bar, whose
//!   characters are drawn and, where the room camera sees them, submit
//!   triangles.
//! - `the_trader_rooms_conversation_is_heard`: with the sound tables
//!   `run` loads, a click on Li01's trader-room character plays his
//!   conversation's voice lines through his voice profile.
//! - `the_player_walks_the_room` (P6.3): walk mode through the client's
//!   context, in the first base's city scene and its trader room.
//! - `the_intro_scenes_particle_effects_are_drawn` (P6.8, D1107): in the
//!   intro behind the menu (frame 60, the `GasMiner3.thn` scene) the
//!   scene's PSYS entities have made their effects (the gas miner's
//!   exhausts, the ships' engine fires) and the frame draws every one.
//!
//! Without the data or the variable they print a notice.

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
use neuron_client::engine::{Engine, EngineConfig, FrameInput, FrameReport};
use neuron_client::render::appearance::Camera;
use neuron_client::render::ff::device::{DrawPacket, RecordingBackend};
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

/// The first base's frame the scene is judged in (the landing enters the
/// base at 2175; the script quits at 2326).
const JUDGED_FRAME: u32 = 2300;
/// A frame of `basic_play.txt` in the intro's scene, before NEW GAME.
const INTRO_FRAME: u32 = 60;

/// At least this many scene draws beyond the interface's.
const MIN_ROOM_DRAWS: usize = 20;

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
/// the boot windows; with `sounds`, the sound archetypes and voice
/// profiles `run` loads (`load_sound_tables`), which the room tests do
/// without.
fn engine(sounds: bool) -> Engine<RecordingBackend> {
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
    if sounds {
        let tables = engine.load_sound_tables();
        assert!(tables.voices > 0, "the voice profiles load");
    }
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

/// One drawn frame as the judge sees it: whether the gameflow state's room
/// camera drew it, the engine's report and the frame's draw packets.
struct Drawn<'r> {
    camera: bool,
    report: &'r FrameReport,
    packets: &'r [DrawPacket],
}

/// `script` (an oracle script of `CppSource/OutpostFrontier/oracle/`) run
/// from `user` through the client's context and this package's in-process
/// server on `outdir/`, each frame drawn as `run` draws it, until `judge`
/// answers `true` or the client quits or reaches `last_frame`.
fn drive(
    script: &str,
    user: &Path,
    last_frame: u32,
    judge: &mut dyn FnMut(&mut Cx<'_>, Drawn<'_>) -> bool,
) {
    drive_with(script, |text| text, false, user, last_frame, judge);
}

/// [`drive`] over the script's text as `edit` leaves it, with the sound
/// tables loaded when `sounds` is set.
fn drive_with(
    script: &str,
    edit: impl FnOnce(String) -> String,
    sounds: bool,
    user: &Path,
    last_frame: u32,
    judge: &mut dyn FnMut(&mut Cx<'_>, Drawn<'_>) -> bool,
) {
    let script_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../CppSource/OutpostFrontier/oracle")
        .join(script);
    let text = edit(fs::read_to_string(&script_path).expect("the oracle script"));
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
        script: OracleScript::start(&text, script, "out"),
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
        engine(sounds),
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
        let before = cx.interface.device().backend.draws.len();
        let report = match scene_camera.as_mut() {
            Some(c) => cx.interface.frame_scene(input, c, None, space.as_mut()),
            None => cx
                .interface
                .frame_scene(input, &mut Viewer, None, space.as_mut()),
        };
        let camera = scene_camera.is_some();
        let packets = cx.interface.device().backend.draws[before..].to_vec();
        states.after_draw_current(&mut cx);
        enter_next_state(&mut frame, &mut states, &mut cx);
        if judge(
            &mut cx,
            Drawn {
                camera,
                report: &report,
                packets: &packets,
            },
        ) {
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

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("the user folder copy");
    for entry in fs::read_dir(from).expect("the user folder") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("its type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("a file copied");
        }
    }
}

#[test]
fn the_first_base_draws_its_room() {
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = user_folder("base-draws");
    let mut judged = None;
    drive("basic_play.txt", &user, JUDGED_FRAME, &mut |cx, drawn| {
        if cx.core.frame != JUDGED_FRAME {
            return false;
        }
        let report = drawn.report;
        // The story scene's caption (`NnArrivalTextShowRaw`): its text's
        // length (property `0x20`).
        let window = cx.core.nn_arrival_text;
        let caption_length = window.and_then(|w| {
            let ui = cx.interface.ui_mut()?;
            let caption = ui
                .widget_mut::<game_app::neuronet::arrival_text::NnArrivalText>(w)?
                .caption?;
            Some(ui.property(
                caption,
                neuron_client::ui::tree::Property::Other(0x20, 0, 0),
            ))
        });
        let packets = drawn.packets;
        let lit_draws = packets
            .iter()
            .filter(|p| {
                p.constants
                    .lighting
                    .as_ref()
                    .is_some_and(|l| !l.lights.is_empty())
            })
            .count();
        let fogged_draws = packets.iter().filter(|p| p.constants.fog.is_some()).count();
        // The opening's start behaviour is letterboxed: the room's draws
        // render between the bars (`Win3DSetViewport(Runtime->Camera)`).
        let letterboxed_draws = packets
            .iter()
            .filter(|p| p.viewport.y > 0 && p.viewport.y + p.viewport.height < 768)
            .count();
        judged = Some((
            drawn.camera,
            report.room_objects,
            report.room_lit_objects,
            report.room_backdrops,
            packets.len() - report.ui_draws,
            lit_draws,
            fogged_draws,
            letterboxed_draws,
            cx.core.cinema.fade.level,
            caption_length,
            (report.room_characters, report.deformables_visible),
        ));
        true
    });
    let _ = fs::remove_dir_all(&user);
    let (
        camera,
        rooms,
        lit_rooms,
        backdrops,
        scene_draws,
        lit_draws,
        fogged_draws,
        letterboxed,
        fade,
        caption,
        (characters, characters_visible),
    ) = judged.expect("the run reached the judged frame");
    println!(
        "frame {JUDGED_FRAME}: {rooms} room objects ({lit_rooms} with lights, \
         {backdrops} backdrops), {scene_draws} scene draws ({lit_draws} lit, \
         {fogged_draws} fogged, {letterboxed} between the letterbox's bars), fade {fade}, \
         caption {caption:?}, {characters} characters ({characters_visible} in view)"
    );
    // The story scene's `TextStart` and `TextString` show the arrival
    // caption ("PLANET WHITEHARBOR, CINDERWELL SYSTEM.").
    assert!(
        caption.is_some_and(|n| n > 0),
        "the scene's caption has its text: {caption:?}"
    );
    // `EnterGameflowBase` opens the fade `RequestLand`'s cut closed.
    assert!(fade < 1.0, "the base fades in: fade level {fade}");
    // Render mode 2 (`DrawBackdrop`): the room's skyline and mountains (six)
    // and the ambient scene's sky domes (three script props).
    assert_eq!(backdrops, 9, "the room's backdrops draw as backdrops");
    // The room's 27 props and the scenes' 9 script props (`FObjectProp`s
    // in `G_RoomObjects`): the sky domes, and the story scene's armoured
    // transport, maglev, two ships, cigarette and PDA. The PDA is already
    // joined to an extra's hand (detached), so its own draw skips it
    // (`FObjectProp::DrawOpaque`) and 35 are drawn.
    assert_eq!(rooms, 35, "the scenes' props are room objects");
    assert!(camera, "the gameflow state's room camera draws the frame");
    assert!(
        letterboxed >= rooms,
        "the room draws between the letterbox's bars: {letterboxed} of {scene_draws}"
    );
    assert!(rooms > 0, "the room's props are in the scene: {rooms}");
    assert!(
        scene_draws >= MIN_ROOM_DRAWS,
        "the room is drawn: {scene_draws} scene draws"
    );
    assert!(
        lit_rooms > 0,
        "the room's lights reach its props: {lit_rooms} of {rooms}"
    );
    assert!(
        lit_draws > 0,
        "the props' draws are lit: {lit_draws} of {scene_draws}"
    );
    // The room's five characters (the C++ run's five `charobj` records at
    // the landing: the player's body and four extras) are in the room's
    // scene; the story scene has posed the extras at a mark
    // 462 units off (-208.5, 1, 419) and the player's body under the
    // city (0, -2000, 20000), out of the camera's view, as the C++
    // first-base shot shows nobody.
    assert_eq!(characters, 5, "the room's characters are in its scene");
    assert_eq!(
        characters_visible, 0,
        "the story scene's characters are out of view"
    );
}

/// The bar's room (`li_01_bar`).
const BAR_ROOM: u32 = 2_284_315_719;

/// The `charobj` records of `room` in a C++ run's `layout.jsonl`: the
/// character objects its runtime and scripts made.
fn char_objects(layout: &str, room: u32) -> usize {
    let room = format!("\"room\":{room},");
    layout
        .lines()
        .filter(|l| l.contains("\"rec\":\"charobj\"") && l.contains(&room))
        .count()
}

/// The frame a C++ run's `tree.jsonl` dumped `label` in.
fn dump_frame(tree: &str, label: &str) -> Option<u32> {
    let label = format!("\"label\":\"{label}\"");
    let line = tree
        .lines()
        .find(|l| l.contains("\"rec\":\"dump\"") && l.contains(&label))?;
    let at = line.find("\"frame\":")? + 8;
    let end = line[at..].find(|c: char| !c.is_ascii_digit())?;
    line[at..at + end].parse().ok()
}

/// The bar's characters (the owner's report of characters drawn nowhere,
/// 2026-12-02): `bar_screens.txt` from the first base's save, as the
/// client-oracle job's run v1 plays it. `OUTPOST_CLIENT_ORACLE_ROOT` names
/// the job's output folder: `v1/user-start` is the user folder v1 started
/// from (the earlier runs have taken the bar's story scene, so m01a's
/// `lce_bar` is behind it), `v1` the C++ run, whose bar-entry shot shows
/// the bar's people.
/// At the script's `dump bar-entry` (the C++ run's frame) every character
/// the bar's runtime and scripts made (`charobj`) is in the room's scene,
/// the room camera sees each one, and each submits triangles: its body
/// posed where its script put it and its parts' materials found, and
/// standing in its script's motion.
#[test]
fn the_bar_draws_its_characters() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is unset; nothing was run");
        return;
    };
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let layout = fs::read_to_string(root.join("v1").join("layout.jsonl")).expect("v1's layout");
    let tree = fs::read_to_string(root.join("v1").join("tree.jsonl")).expect("v1's tree");
    let made = char_objects(&layout, BAR_ROOM);
    let cpp_frame = dump_frame(&tree, "bar-entry").expect("v1's bar-entry dump");
    assert!(made > 0, "the C++ bar makes characters: {made}");
    let user = user_folder("bar-characters");
    copy_dir(&root.join("v1").join("user-start"), &user);
    let mut judged = None;
    let mut sequences = None;
    let mut dumps = 0;
    drive(
        "bar_screens.txt",
        &user,
        cpp_frame + 600,
        &mut |cx, drawn| {
            let tree = cx.core.oracle.as_ref().map_or(&[][..], |o| o.script.tree());
            let new = &tree[dumps.min(tree.len())..];
            dumps = tree.len();
            if !new
                .iter()
                .any(|l| l.contains("\"rec\":\"dump\"") && l.contains("\"label\":\"bar-entry\""))
            {
                return false;
            }
            let rooms = cx
                .core
                .location_parts
                .sequences
                .sequences()
                .map(|(_, s)| s.room)
                .collect::<Vec<_>>();
            let audio = cx
                .core
                .oracle
                .as_ref()
                .map_or_else(Vec::new, |o| o.audio.lines.clone());
            sequences = Some((rooms, audio));
            judged = Some((
                cx.core.frame,
                drawn.camera,
                drawn.report.room_characters,
                drawn.report.deformables_in_view,
                drawn.report.deformables_visible,
                drawn.report.deformable_triangles,
                cx.interface
                    .room_character_bodies()
                    .into_iter()
                    .filter_map(|b| cx.interface.deformable_skinned_bounds(b))
                    .collect::<Vec<_>>(),
            ));
            true
        },
    );
    let _ = fs::remove_dir_all(&user);
    let (frame, camera, listed, in_view, visible, triangles, bodies) =
        judged.expect("the run reached the bar-entry dump");
    for (lo, hi) in &bodies {
        println!("body bounds {lo:?} .. {hi:?}");
    }
    println!(
        "bar-entry at frame {frame} (the C++ run's {cpp_frame}): {listed} characters in the room, \
         {in_view} in the camera's view, {visible} with triangles ({triangles}), \
         {made} made by the C++ bar"
    );
    assert_eq!(
        frame, cpp_frame,
        "the bar-entry dump's frame is the C++ run's"
    );
    assert!(camera, "the bar's room camera draws the frame");
    assert_eq!(listed, made, "each character the bar made is in its scene");
    // The start script has run out and given the room camera back
    // (`Camera_0`), which sees the whole bar, as v1's bar-entry shot does.
    assert_eq!(in_view, made, "the room camera sees each character");
    assert_eq!(
        visible, in_view,
        "each character in the camera's view submits triangles"
    );
    assert!(triangles > 0, "the characters' triangles reach the device");
    // Their scripts' motions stand them up (`StartMotion`): each body's
    // skinned extent is tallest along the world's y, at least 0.9 (the
    // seated extras' too), and its top clears the bar's counter, where the
    // skeleton's rest pose lies the body along z at the floor.
    assert_eq!(bodies.len(), made, "each character's body has its bounds");
    for (lo, hi) in &bodies {
        let extent = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
        assert!(
            extent[1] >= 0.9 && extent[1] > extent[0] && extent[1] > extent[2],
            "the body stands: extent {extent:?}"
        );
        assert!(hi[1] >= 1.2, "the body's top clears the counter: {hi:?}");
    }
    // The cityscape's scenes (its ambience and its traffic, whose ships'
    // engines loop) stopped when the player left it: `~FRoomRuntime`
    // deletes every sequence (`DestroyAll`), so only the bar's run.
    let (rooms, audio) = sequences.expect("the sequences at bar-entry");
    println!("bar-entry's sequences by room: {rooms:?}");
    assert!(!rooms.is_empty(), "the bar's scenes run");
    assert!(
        rooms.iter().all(|r| *r == Some(BAR_ROOM)),
        "only the bar's sequences run in the bar: {rooms:?}"
    );
    // The client's background audio to the bar entry is v1's: the
    // cityscape's ambience replaced by the bar's.
    let cpp_audio = fs::read_to_string(root.join("v1").join("audio.jsonl")).expect("v1's audio");
    let upto = |line: &&str| {
        line.find("\"frame\":")
            .and_then(|at| {
                let rest = &line[at + 8..];
                rest[..rest.find(',')?].parse::<u32>().ok()
            })
            .is_some_and(|f| f <= cpp_frame)
    };
    let cpp_audio = cpp_audio.lines().filter(upto).collect::<Vec<_>>();
    let port_audio = audio
        .iter()
        .map(String::as_str)
        .filter(upto)
        .collect::<Vec<_>>();
    assert!(!cpp_audio.is_empty(), "v1 recorded its audio");
    assert_eq!(
        port_audio, cpp_audio,
        "the audio records to bar-entry are v1's"
    );
}

/// One `charpos` record of a C++ run's `layout.jsonl`: the frame, the
/// character's record key and its instance's position (none without one).
fn char_positions(layout: &str, room: u32) -> Vec<(u32, u32, Option<[f32; 3]>)> {
    let room = format!("\"room\":{room},");
    let number = |line: &str, field: &str| -> Option<u32> {
        let at = line.find(&format!("\"{field}\":"))? + field.len() + 3;
        let end = line[at..].find(|c: char| !c.is_ascii_digit())?;
        line[at..at + end].parse().ok()
    };
    layout
        .lines()
        .filter(|l| l.contains("\"rec\":\"charpos\"") && l.contains(&room))
        .filter_map(|l| {
            let frame = number(l, "frame")?;
            let key = number(l, "key")?;
            let pos = l.find("\"pos\":[").map(|at| {
                let list = &l[at + 7..];
                let list = &list[..list.find(']').unwrap_or(list.len())];
                let mut out = [0.0f32; 3];
                for (slot, word) in out.iter_mut().zip(list.split(',')) {
                    let hex = word.trim_matches('"');
                    *slot = f32::from_bits(u32::from_str_radix(hex, 16).expect("a float's bits"));
                }
                out
            });
            Some((frame, key, pos))
        })
        .collect()
}

/// Where the bar's people stand (the owner's report of the lady at the
/// bar's origin, 2026-12-02): `bar_juni.txt` from the first base's save,
/// as the client-oracle job's run j1 plays it. `charpos`, after the
/// bar-entry dump, writes each character's key and its instance's
/// position in the C++ run. As the frame before left them, each of the port's characters
/// (the room's hotspots) is the C++'s, keyed alike, and stands within
/// 0.1 of the C++'s place on each axis: its placement's frame, or, for a
/// story script's character with none (Juni, the diplomat), the spot its
/// own script's entity names (`Spawn`'s spatial writes).
#[test]
fn the_bar_places_its_characters() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is unset; nothing was run");
        return;
    };
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let layout = fs::read_to_string(root.join("j1").join("layout.jsonl")).expect("j1's layout");
    let cpp = char_positions(&layout, BAR_ROOM);
    assert!(!cpp.is_empty(), "j1 wrote the bar's charpos records");
    let frame = cpp[0].0;
    assert!(
        cpp.iter().all(|c| c.0 == frame),
        "one charpos command wrote them"
    );
    let user = user_folder("bar-places");
    copy_dir(&root.join("j1").join("user-start"), &user);
    let mut port = None;
    // The script's lines of that frame (`dump`, `charpos`, `clickchar`)
    // run before its update, so `charpos` sees the places the frame
    // before left; the click then starts Juni's scene, which moves them.
    drive("bar_juni.txt", &user, frame + 60, &mut |cx, _drawn| {
        if cx.core.frame + 1 != frame {
            return false;
        }
        let hotspots = Rc::clone(&cx.core.events.borrow().hotspots);
        let tracker = hotspots.borrow();
        let room = tracker.current_room;
        port = Some((
            room,
            tracker
                .hotspots
                .iter()
                .filter(|h| h.room == room)
                .map(|h| (h.character_key, h.root))
                .collect::<Vec<_>>(),
        ));
        true
    });
    let _ = fs::remove_dir_all(&user);
    let (room, mut port) = port.expect("the run reached the frame before charpos");
    assert_eq!(
        room, BAR_ROOM,
        "the port is in the bar on j1's charpos frame"
    );
    let mut cpp: Vec<_> = cpp.into_iter().map(|(_, k, p)| (k, p)).collect();
    cpp.sort_by_key(|c| c.0);
    port.sort_by_key(|c| c.0);
    for ((key, theirs), (_, ours)) in cpp.iter().zip(&port) {
        println!("key {key}: C++ {theirs:?}, port {ours:?}");
    }
    assert_eq!(
        port.iter().map(|c| c.0).collect::<Vec<_>>(),
        cpp.iter().map(|c| c.0).collect::<Vec<_>>(),
        "the bar's characters are the C++'s, by key"
    );
    for ((key, theirs), (_, ours)) in cpp.iter().zip(&port) {
        let theirs = theirs.expect("the C++ character has an instance");
        let ours = ours.unwrap_or_else(|| panic!("character {key} has a root in the port"));
        for axis in 0..3 {
            assert!(
                (ours[axis] - theirs[axis]).abs() <= 0.1,
                "character {key} stands at {ours:?}, the C++'s at {theirs:?}"
            );
        }
    }
}

/// The frame the cigarette is judged in: Sinclair's scene joins it about
/// 9.8 s after the landing's 2175.
const CIGARETTE_FRAME: u32 = 2520;

/// The frame the smoke is judged by: the scene starts the smoke at 68.8 s
/// and the cigarette's glow at 75.8 s, for 5.6 s and 2 s.
const SMOKE_FRAME: u32 = 5100;

#[test]
fn the_smokers_cigarette_follows_his_hand() {
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = user_folder("cigarette");
    let mut judged = None;
    // The most script particle systems with an effect, and engine effects
    // drawn, in one frame; the visual effects that had one.
    let mut psys = (0, 0);
    let mut started = std::collections::BTreeSet::new();
    let longer = |text: String| text.replace("\nquit", "\nwait 2400\nquit");
    drive_with(
        "basic_play.txt",
        longer,
        false,
        &user,
        SMOKE_FRAME,
        &mut |cx, drawn| {
            psys.0 = psys.0.max(cx.core.script_psys.effects());
            psys.1 = psys.1.max(drawn.report.effects);
            started.extend(
                cx.core
                    .script_psys
                    .effect_names()
                    .map(|n| String::from_utf8_lossy(n).to_ascii_lowercase()),
            );
            if cx.core.frame >= SMOKE_FRAME {
                return true;
            }
            if cx.core.frame != CIGARETTE_FRAME {
                return false;
            }
            let sequences = &cx.core.location_parts.sequences;
            let found = sequences
                .sequences()
                .flat_map(|(_, s)| s.entries.iter())
                .filter_map(|e| e.script.as_ref())
                .find(|s| {
                    s.script_file.as_deref().is_some_and(|f| {
                        String::from_utf8_lossy(f)
                            .to_ascii_lowercase()
                            .contains("s002xe_nrml_sinclair")
                    })
                })
                .map(|script| {
                    let detached = script.detached_instances();
                    script
                        .props
                        .iter()
                        .filter_map(|p| {
                            let instance = p.instance()?;
                            let parent = script
                                .scene()
                                .and_then(|s| s.with_scene(|e| e.instance_parent(Some(instance))));
                            Some((
                                String::from_utf8_lossy(&p.name).into_owned(),
                                detached.contains(&instance),
                                parent.is_some(),
                            ))
                        })
                        .collect::<Vec<_>>()
                });
            judged = found;
            false
        },
    );
    let _ = fs::remove_dir_all(&user);
    let props = judged.expect("Sinclair's scene plays in the first base");
    println!("frame {CIGARETTE_FRAME}: the scene's props (name, detached, joined) {props:?}");
    assert!(
        props
            .iter()
            .any(|(n, detached, joined)| n == "prop_cigarette_2" && *detached && *joined),
        "the cigarette is joined to the smoker's hand: {props:?}"
    );
    // The PDA's connect came earlier: its prop is detached (the join's
    // instance is the one holding its hardpoint, as the reference's).
    assert!(
        props
            .iter()
            .any(|(n, detached, _)| n == "Char_Extra_04_pda_2" && *detached),
        "the PDA is detached: {props:?}"
    );
    assert!(
        props
            .iter()
            .filter(|(n, ..)| n.starts_with("Prop_") || n.starts_with("rtcprop"))
            .all(|(_, detached, joined)| !detached && !joined),
        "the vehicles stay free: {props:?}"
    );
    // PT1: the scene's particle systems (the cigarette's glow and the
    // city's smoke) are the engine's effects, drawn with the room.
    println!("script particle systems with an effect, engine effects drawn: {psys:?}");
    assert!(
        psys.0 > 0,
        "the scene starts its particle systems: {psys:?}"
    );
    assert!(psys.1 > 0, "the engine draws them: {psys:?}");
    println!("visual effects started: {started:?}");
    for name in ["rtc_sydsmoke", "rtc_cigaretteglow"] {
        assert!(started.contains(name), "{name} starts: {started:?}");
    }
}

/// The trader room's conversation is heard (the owner's report of no
/// voices in the storage room, 2026-12-03): `basic_play.txt`, then past
/// Sinclair's scene the mission pop-up's OK, the navigation bar's third
/// room button into Li01's trader room and a click on its standing
/// character (key 9, behaviour 3), with the sound tables `run` loads.
/// Its GCS conversation plays the character's lines through his voice
/// profile: each line's profile exists (no `Voice profile … does not
/// exist`), and a line of his gets a source while it plays. The player's
/// replies (`rellan_voice`) play from their archive too (PT58, decision
/// O74: before it the archive kept its old name and the replies were
/// silent in both clients).
#[test]
fn the_trader_rooms_conversation_is_heard() {
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = user_folder("trader-voices");
    let into_the_trader_room = |text: String| {
        text.replace(
            "\nquit",
            "\nwait 3500\nclickat MMOkButton\nwait 90\nclickat ButtonControl3\nwait 400\nclickchar 9\nwait 900\nquit",
        )
    };
    let mut heard: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut reports = Vec::new();
    drive_with(
        "basic_play.txt",
        into_the_trader_room,
        true,
        &user,
        TRADER_LAST_FRAME,
        &mut |cx, _| {
            let parts = &cx.core.location_parts;
            for (_, sequence) in parts.sequences.sequences() {
                for script in sequence.entries.iter().filter_map(|e| e.script.as_ref()) {
                    for object in script.spawned.iter().flatten() {
                        let object = object.borrow();
                        let game_app::base::scene_components::ComponentKind::Sound(sound) =
                            &object.kind
                        else {
                            continue;
                        };
                        let Some((_, _, name)) = &sound.voice_line else {
                            continue;
                        };
                        let name = String::from_utf8_lossy(name).into_owned();
                        if !lines.contains(&name) {
                            lines.push(name.clone());
                        }
                        if sound.playing
                            && parts.script_sources.contains_key(&sound.token)
                            && !heard.contains(&name)
                        {
                            heard.push(name);
                        }
                    }
                }
            }
            reports = parts
                .reports
                .0
                .iter()
                .filter(|r| r.text.contains("Voice profile"))
                .map(|r| r.text.clone())
                .collect();
            false
        },
    );
    let _ = fs::remove_dir_all(&user);
    println!("voice lines {lines:?}; heard {heard:?}; reports {reports:?}");
    assert!(
        lines.iter().any(|l| l.starts_with("GCS_ML_")),
        "the character's conversation plays: {lines:?}"
    );
    assert!(
        reports.is_empty(),
        "every line's voice profile exists: {reports:?}"
    );
    assert!(
        heard.iter().any(|l| l.starts_with("GCS_ML_")),
        "a line of the character's is heard: {heard:?} of {lines:?}"
    );
    assert!(
        heard.iter().any(|l| l.starts_with("GCS_Rellan_")),
        "the player's replies are heard: {heard:?} of {lines:?}"
    );
}

/// The room characters' own lighting (PT6, `RoomControlLightObject`):
/// `basic_play.txt` to the first frame a room character is drawn with its
/// lighting, in Sinclair's arrival scene. Its story characters (Trent,
/// Syd, the medics) are spawned with `LIT_DYNAMIC` only, so `SetFlags`
/// leaves them lit but not "visible": `ApplyObjectLighting` gives them a
/// black ambient and the room's nearest lights, where the room pass's
/// white ambient lit them before.
#[test]
fn the_room_characters_take_their_lighting() {
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = user_folder("character-lighting");
    let mut judged = None;
    let longer = |text: String| text.replace("\nquit", "\nwait 400\nquit");
    drive_with(
        "basic_play.txt",
        longer,
        false,
        &user,
        CIGARETTE_FRAME,
        &mut |cx, drawn| {
            if drawn.report.room_lit_characters == 0 {
                return false;
            }
            judged = Some((
                cx.core.frame,
                drawn.report.room_lit_characters,
                cx.interface.room_character_draws(),
            ));
            true
        },
    );
    let _ = fs::remove_dir_all(&user);
    let (frame, lit, draws) = judged.expect("a room character is drawn with its own lighting");
    for d in &draws {
        println!(
            "frame {frame}: body {:?} fog {} lighting {:?}",
            d.body,
            d.fog,
            d.lighting.as_ref().map(|l| (l.ambient, l.lights.len()))
        );
    }
    assert_eq!(lit, draws.len(), "each drawn character has its lighting");
    assert!(
        draws.iter().any(|d| d
            .lighting
            .as_ref()
            .is_some_and(|l| l.ambient & 0x00ff_ffff == 0 && !l.lights.is_empty())),
        "a story character is lit by the room's lights on a black ambient: {draws:?}"
    );
}

/// The trader test's last frame: the click on the character is at about
/// 6400 and his conversation lasts about 15 s.
const TRADER_LAST_FRAME: u32 = 7400;

/// The frames the room animations are sampled in: after the first base's
/// entry (2175), a second apart.
const ANIM_FRAMES: [u32; 2] = [2240, 2300];

/// Every instance's world transform in the tree under `root`, depth first.
fn tree_transforms(
    scene: &neuron_core::scene::Engine,
    root: neuron_core::scene::InstanceId,
) -> Vec<(u32, neuron_core::math::Transform)> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        out.push((id.index(), scene.instance_transform(Some(id))));
        let mut child = scene.instance(id).and_then(|i| i.first_child());
        while let Some(c) = child {
            stack.push(c);
            child = scene.instance(c).and_then(|i| i.next_sibling());
        }
    }
    out
}

/// The room's animations advance (the G5.4 screenshot's searchlights,
/// D2034): Li01's cityscape plays its set animation (`[Room_Info]
/// animation = Sc_loop`) on the main prop, and each frame's room-object
/// update walks it (`FObjectProp::Update`'s `MixerWalk`). Between two
/// frames of the first base some instance under the main prop has moved.
#[test]
fn the_rooms_animations_advance() {
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = user_folder("room-anims");
    let mut samples: Vec<Vec<(u32, neuron_core::math::Transform)>> = Vec::new();
    drive("basic_play.txt", &user, ANIM_FRAMES[1], &mut |cx, _| {
        if !ANIM_FRAMES.contains(&cx.core.frame) {
            return false;
        }
        let parts = &cx.core.location_parts;
        let main = parts
            .runtimes
            .values()
            .flat_map(|r| r.props.iter())
            .find(|p| p.main)
            .and_then(|p| p.instance());
        if let Some(main) = main {
            let scene = cx.interface.scene_handle();
            samples.push(scene.with_scene(|s| tree_transforms(s, main)));
        }
        cx.core.frame == ANIM_FRAMES[1]
    });
    let _ = fs::remove_dir_all(&user);
    assert_eq!(
        samples.len(),
        2,
        "the first base's main prop at both frames"
    );
    let moved = samples[0]
        .iter()
        .zip(&samples[1])
        .filter(|(a, b)| a.0 == b.0 && a.1 != b.1)
        .count();
    println!(
        "frames {ANIM_FRAMES:?}: {moved} of {} instances under the main prop moved",
        samples[0].len()
    );
    assert!(moved > 0, "the room's animation advanced");
}

/// The menu frames the intro's room is sampled in, before `basic_play.txt`
/// clicks New Game.
const INTRO_FRAMES: [u32; 2] = [30, 80];

/// How many instances under the intro's props move between those frames
/// with the props' walk (48 without it, 2026-12-04).
const INTRO_MOVED_WITH_WALK: usize = 50;

/// The intro's room animations advance too: the menu's scene tick
/// (`menu_enter_state.cpp:891-899`, `IntroFocus::update`) runs the same
/// room-object update as the base frame (`tick_room_scene`'s
/// `update_props`, #452): between two menu frames the props' own
/// animations move instances the ambient script's channels leave alone.
#[test]
fn the_intros_room_animations_advance() {
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = user_folder("intro-anims");
    let mut samples: Vec<Vec<(u32, neuron_core::math::Transform)>> = Vec::new();
    drive("basic_play.txt", &user, INTRO_FRAMES[1], &mut |cx, _| {
        if !INTRO_FRAMES.contains(&cx.core.frame) {
            return false;
        }
        // The room runtimes' props and the scene scripts' (the intro's
        // ambient script), as `update_props` walks them.
        let parts = &cx.core.location_parts;
        let roots: Vec<neuron_core::scene::InstanceId> = parts
            .runtimes
            .values()
            .flat_map(|r| r.props.iter())
            .filter_map(|p| p.instance())
            .chain(
                parts
                    .sequences
                    .sequences()
                    .flat_map(|(_, s)| s.entries.iter())
                    .filter_map(|e| e.script.as_ref())
                    .flat_map(|script| script.props.iter())
                    .filter_map(|p| p.instance()),
            )
            .collect();
        let scene = cx.interface.scene_handle();
        samples.push(scene.with_scene(|s| {
            roots
                .iter()
                .flat_map(|&root| tree_transforms(s, root))
                .collect()
        }));
        cx.core.frame == INTRO_FRAMES[1]
    });
    let _ = fs::remove_dir_all(&user);
    assert_eq!(samples.len(), 2, "the intro's props at both menu frames");
    assert!(!samples[0].is_empty(), "the intro base has props");
    let moved = samples[0]
        .iter()
        .zip(&samples[1])
        .filter(|(a, b)| a.0 == b.0 && a.1 != b.1)
        .count();
    println!(
        "menu frames {INTRO_FRAMES:?}: {moved} of {} instances under the intro's props moved",
        samples[0].len()
    );
    // The ambient script's own channels move 48 of them; the props' walk
    // (`MixerWalk`, their set animations) moves at least two more, which a
    // menu frame without `update_props` leaves standing.
    assert!(
        moved >= INTRO_MOVED_WITH_WALK,
        "{moved} moved; without the props' walk 48 do"
    );
}

/// The main menu's buttons scroll their two animated materials (D2033's
/// band): `FRONT_button.cmp`'s `HUD_glowpulse` and `HUD_loadinggrad` bind
/// their animations (`hud_glowpulse`, `hud_loadinggrad`) when they are
/// verified, which the engine now does after the file's `MaterialAnim`
/// group is loaded, as `ResolveMaterialEntryFromFs` orders it. Before,
/// no material of the menu carried a texture transform, and the buttons'
/// scanline stood still at its first frame.
#[test]
fn the_menu_buttons_scroll_their_animated_materials() {
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = user_folder("menu-uv");
    let mut transformed = None;
    drive(
        "basic_play.txt",
        &user,
        INTRO_FRAMES[1],
        &mut |cx, drawn| {
            if cx.core.frame != INTRO_FRAMES[1] {
                return false;
            }
            transformed = Some(
                drawn
                    .packets
                    .iter()
                    .filter(|p| p.constants.stages[0].transform.is_some())
                    .count(),
            );
            true
        },
    );
    let _ = fs::remove_dir_all(&user);
    let transformed = transformed.expect("the menu frame drawn");
    // Five buttons, two animated materials each.
    assert!(
        transformed >= 10,
        "{transformed} draws scroll their texture"
    );
}

/// The cursor resting on a navigation bar icon shows the rollover naming
/// the room (PT3): in the first base, once the opening's pop-up is
/// closed, the cursor is put on the equipment dealer's room icon, and a
/// second later the rollover is up and no letterbox stops its draw. The
/// opening's letterboxed landing had left the services' letterbox flag up
/// in the base, which the rollover's draw reads (`IsLetterboxVisible`).
#[test]
fn a_nav_bar_icon_shows_its_rollover() {
    use neuron_client::ui::message::Input;
    use neuron_client::ui::tree::{ACTIVE, VISIBLE};
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = user_folder("nav-rollover");
    let past_the_popup =
        |text: String| text.replace("\nquit", "\nwait 3500\nclickat MMOkButton\nwait 900\nquit");
    let mut hovered_at = None;
    let mut seen = None;
    drive_with(
        "basic_play.txt",
        past_the_popup,
        false,
        &user,
        TRADER_LAST_FRAME,
        &mut |cx, _| {
            let frame = cx.core.frame;
            let Some(ui) = cx.interface.ui_mut() else {
                return false;
            };
            if hovered_at.is_none() {
                if frame < 6100 || !ui.cursor_drawn {
                    return false;
                }
                let Some(bar) = ui.find_by_name(b"NavBar") else {
                    return false;
                };
                let shown = |ui: &Ui, c| {
                    ui.node(c)
                        .is_some_and(|n| n.flags & (ACTIVE | VISIBLE) == ACTIVE | VISIBLE)
                };
                // The owner's icon: the equipment dealer's room.
                let button = ui.children(bar).into_iter().find(|&c| {
                    shown(ui, c) && ui.win_control(c).is_some_and(|w| w.tooltip_ids == 0x528)
                });
                let Some(button) = button else {
                    return false;
                };
                let position = ui.node(button).map(|n| n.position).unwrap();
                let control = ui.win_control(button).unwrap();
                let p = [
                    f64::from(position.x + control.offset.x + control.hit_offset.x),
                    f64::from(position.y + control.offset.y + control.hit_offset.y),
                    f64::from(position.z + control.offset.z + control.hit_offset.z),
                ];
                let ids = control.tooltip_ids;
                let cam = &ui.camera;
                let m = cam.world.m;
                let l: [f64; 3] = std::array::from_fn(|a| {
                    f64::from(m[0][a]) * p[0]
                        + f64::from(m[1][a]) * p[1]
                        + f64::from(m[2][a]) * p[2]
                });
                let x = f64::from(cam.screen_center_x) + l[0] * f64::from(cam.x_scale) / -l[2];
                let y = f64::from(cam.screen_center_y) + l[1] * f64::from(cam.y_scale) / -l[2];
                #[allow(clippy::cast_possible_truncation)]
                let (x, y) = ((x + 0.5) as i32, (y + 0.5) as i32);
                let picked = ui.handle(Input::Move { x, y });
                println!(
                    "frame {frame}: cursor on {:?} (tooltip {ids:#x}) at {x},{y}; picked {picked}",
                    String::from_utf8_lossy(ui.node(button).unwrap().name())
                );
                hovered_at = Some(frame);
                return false;
            }
            if frame < hovered_at.unwrap() + 30 {
                return false;
            }
            let rollover = ui.rollover.and_then(|r| ui.node(r)).map(|n| n.flags);
            let letterbox = ui.services.letterbox_visible();
            seen = Some((rollover, letterbox));
            true
        },
    );
    let _ = fs::remove_dir_all(&user);
    let Some((rollover, letterbox)) = seen else {
        panic!("the bar was never usable");
    };
    println!("rollover flags {rollover:?}; letterbox {letterbox}");
    assert!(!letterbox, "no letterbox in the base");
    assert!(
        rollover.is_some_and(|f| f & VISIBLE != 0),
        "the rollover is up"
    );
}

#[test]
fn the_intro_scenes_particle_effects_are_drawn() {
    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = user_folder("intro-effects");
    let mut judged = None;
    // Each frame's effects and particle draws, as the oracle's `pfxdraw`
    // records of the room count them, up to the script's first dump.
    let mut frames = std::collections::BTreeMap::new();
    let mut dumped = None;
    drive("basic_play.txt", &user, 200, &mut |cx, drawn| {
        let particles = &mut cx.interface.particles.draw.oracle;
        let draws = particles.replace(Vec::new()).unwrap_or_default().len();
        let run = cx.core.oracle.as_ref().expect("the oracle run");
        assert!(run.script.room_drawn() || draws == 0, "the room's draws");
        frames.insert(run.script.frame(), (drawn.report.effects, draws));
        dumped = run
            .script
            .scene_dumps()
            .iter()
            .find(|l| l.contains(r#""rec":"roomdump""#) && l.contains(r#""main-menu""#))
            .cloned();
        if cx.core.frame != INTRO_FRAME {
            return dumped.is_some();
        }
        let names: Vec<String> = cx
            .core
            .script_psys
            .effect_names()
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .collect();
        let listed = cx.core.location_parts.sequences.psys_draws.len();
        judged = Some((drawn.camera, names, listed, drawn.report.effects));
        false
    });
    let dumped = dumped.expect("the main menu's dump holds the room's records");
    let drawn_at: u32 = dumped
        .split(r#""drawn":"#)
        .nth(1)
        .and_then(|rest| rest.split(',').next())
        .and_then(|n| n.parse().ok())
        .expect("the dump's frame");
    println!("{dumped}: {:?}", frames[&drawn_at]);
    assert!(frames[&drawn_at].1 > 0, "the dump's frame has draws");
    // Run 51055555925's bp1: both clients' main menu dump, of frame 30,
    // holds 30 `pfxdraw` records, equal in order and vertices.
    assert_eq!(frames[&30], (11, 30), "the menu at the runs' dump");
    let (camera, names, listed, drawn) = judged.expect("the intro's frame was reached");
    println!(
        "intro frame {INTRO_FRAME}: {} script effects {names:?}, {drawn} drawn",
        names.len()
    );
    assert!(camera, "the intro scene draws through its room camera");
    // `GasMiner3.thn`'s PSYS entities: the gas miner's exhausts and the
    // ships' engine fires, each its own effect.
    assert!(
        names.iter().filter(|n| *n == "gf_gasminer_exhaust").count() > 1,
        "the gas miner's exhausts: {names:?}"
    );
    assert!(
        names.iter().any(|n| n.ends_with("_fire")),
        "the ships' engine fires: {names:?}"
    );
    // The room's effects pass asks each to draw (`FGfScriptManager::DrawEffects`),
    // and `FLightsCameraParticles::Draw` draws those in the camera's view: at
    // this frame nine engine fires lie past the view's right edge, and the
    // trail has no particle yet.
    assert_eq!(listed, names.len(), "every script effect is listed");
    assert_eq!(drawn, names.len() - 10, "those in the view are drawn");
}

/// The last frame the walk may take: the bar's button is clicked at about
/// 5920.
#[cfg(feature = "walk-mode")]
const WALK_LAST_FRAME: u32 = 7000;

/// What the walk's judge has seen, step by step.
#[cfg(feature = "walk-mode")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WalkStep {
    /// In the base's city scene, the opening over and the camera at rest.
    Arrive,
    /// The toggle off: the walk's keys and buttons for a second.
    Off,
    /// The toggle clicked.
    Take,
    /// W held for a second.
    Walk,
    /// The right button held for more than a second.
    Look,
    /// The toggle clicked again, and then once more.
    Release,
    /// Into the trader room by the bar's button, the walk still on.
    Move,
    /// That room's player taken out of it: the walk makes its own.
    Alone,
    /// The toggle's last click.
    Gone,
    /// The room's player back and walking, then a click on the trader's
    /// tab.
    Dealer,
    /// The click let the player go.
    Clicked,
    /// The end.
    Done,
}

/// P6.3: walk mode in the first base, through the client's context. The
/// toggle takes the room's player from its idle script and gives the camera
/// the walk's lens; W walks it 1.65 m in a second with the walk's motion,
/// its root bone and the camera at the controller's pose; the right button
/// turns it with the cursor away and the interface fading out; the toggle
/// again gives the place, the idle script and the camera back. A walk that
/// is on when the bar's button changes the room goes on with the next
/// room's player; in a room without one it makes its own and deletes it.
#[cfg(feature = "walk-mode")]
#[test]
#[allow(clippy::too_many_lines)]
fn the_player_walks_the_room() {
    use game_app::base::base_walk;
    use game_app::base::walk_mode::{WALK_HALF_FOV, WALK_NEAR, WalkLook};
    use game_app::engine_instance::InstanceEngine as _;
    use neuron_client::engine::InterfaceLook as _;
    use neuron_client::input::mouse::MouseRead;
    use neuron_client::ui::tree::Property;

    if !outdir().join("data").join("SHIPS").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let user = user_folder("walk-mode");
    let into_the_trader_room = |text: String| {
        text.replace(
            "\nquit",
            "\nwait 3500\nclickat MMOkButton\nwait 90\nclickat ButtonControl3\nwait 900\nquit",
        )
    };
    let toggle = |cx: &mut Cx<'_>| {
        let ui = cx.interface.ui_mut().expect("the interface");
        let panel = ui.find_by_name(base_walk::NAME).expect("the panel");
        let button = ui.find_by_name(base_walk::TOGGLE).expect("the toggle");
        ui.property(
            panel,
            Property::FromChild {
                msg: 0x26,
                from: button,
                value: 0,
            },
        );
    };
    let camera_of = |cx: &Cx<'_>, room: u32| {
        let c = &cx.core.location_parts.runtimes[&room].camera;
        (c.orientation, c.position, c.half_fov_x_deg, c.z_near)
    };
    let mut step = WalkStep::Arrive;
    let mut frames = 0;
    let mut classic = None;
    let mut place = [0.0f32; 3];
    let mut first_room = 0;
    let mut characters = 0;
    let mut made = None;
    let mut registered = false;
    let mut own_place = None;
    let mut classic_there = None;
    drive_with(
        "basic_play.txt",
        into_the_trader_room,
        false,
        &user,
        WALK_LAST_FRAME,
        &mut |cx, drawn| {
            if !registered {
                registered = true;
                cx.interface.look = Some(Box::new(WalkLook(Rc::clone(&cx.core.events))));
            }
            let room = cx.core.location.current_room;
            let walk = Rc::clone(&cx.core.events.borrow().walk);
            frames += 1;
            match step {
                WalkStep::Arrive => {
                    // A good hundred frames before the script's click on
                    // the bar's button.
                    if cx.core.frame < 5800 || room == 0 || cx.core.location.in_transition {
                        return false;
                    }
                    let runtime = &cx.core.location_parts.runtimes[&room];
                    let c = &cx.core.cinema;
                    if runtime.camera_move.moving
                        || c.fade.level != 0.0
                        || c.letterbox.amount != 0.0
                    {
                        return false;
                    }
                    classic = Some(camera_of(cx, room));
                    (step, frames) = (WalkStep::Off, 0);
                }
                WalkStep::Off => {
                    // `BaseWalkHandleKey`, `BaseWalkConsumeMouseEvent` and
                    // `BaseWalkMouseFrame` take nothing, and the camera,
                    // the player, the cursor and the interface stay.
                    assert_eq!(classic, Some(camera_of(cx, room)));
                    let mut look = WalkLook(Rc::clone(&cx.core.events));
                    let ui = cx.interface.ui_mut().expect("the interface");
                    for key in [0x57, 0x53, 0x41, 0x44, 0x10] {
                        assert!(!walk.borrow_mut().handle_key(0x100, key, ui, false));
                    }
                    for buttons in [0, 1, 2, 3] {
                        let read = MouseRead {
                            dx: 7,
                            dy: 3,
                            start: (500, 300),
                            buttons,
                        };
                        assert_eq!(look.mouse_frame(ui, &read), None);
                    }
                    assert!(!walk.borrow_mut().consume_mouse_event(true, ui));
                    assert!(ui.cursor_drawn && !ui.look_shows_interface);
                    assert_eq!(look.opacity(ui), 1.0);
                    assert!(walk.borrow().player.is_none());
                    let runtime = &cx.core.location_parts.runtimes[&room];
                    let player = runtime
                        .character_objects
                        .iter()
                        .flatten()
                        .find(|c| c.borrow().shared)
                        .expect("the room's player");
                    assert!(player.borrow().own_script.is_some());
                    if frames < 30 {
                        return false;
                    }
                    toggle(cx);
                    assert!(walk.borrow().enabled);
                    (step, frames) = (WalkStep::Take, 0);
                }
                WalkStep::Take => {
                    let w = walk.borrow();
                    let player = w.player.as_ref().expect("the player taken");
                    println!(
                        "frame {}: room {room:#x}, own {}, at {:?}, script {:?}",
                        cx.core.frame,
                        player.own,
                        player.position,
                        player.script.as_deref().map(String::from_utf8_lossy)
                    );
                    let c = player.character.borrow();
                    assert!(!c.no_update && c.own_script.is_none());
                    assert!(w.room_open);
                    assert_eq!(player.motion, Some(0), "standing");
                    let (_, at, fov, near) = camera_of(cx, room);
                    assert_eq!((fov, near), (WALK_HALF_FOV, WALK_NEAR));
                    assert_eq!(at, w.pose.camera_transform()[9..]);
                    place = w.pose.position;
                    drop(c);
                    drop(w);
                    let ui = cx.interface.ui_mut().expect("the interface");
                    let mut w = walk.borrow_mut();
                    assert!(w.handle_key(0x100, 0x57, ui, false), "W is the walk's");
                    assert!(!w.handle_key(0x100, 0x58, ui, false), "X is not");
                    (step, frames) = (WalkStep::Walk, 0);
                }
                WalkStep::Walk => {
                    if frames < 30 {
                        return false;
                    }
                    let w = walk.borrow();
                    let player = w.player.as_ref().expect("the player");
                    assert_eq!(player.motion, Some(1), "walking");
                    let at = w.pose.position;
                    let gone = (at[0] - place[0]).hypot(at[2] - place[2]);
                    assert!((gone - 1.65).abs() < 1e-3, "{gone} m in a second");
                    let root = cx
                        .interface
                        .scene_handle()
                        .instance_position(Some(player.root));
                    assert_eq!(root.to_words(), at, "the root bone at the pose");
                    // The body is drawn from its bones' own transforms, which
                    // the clip's root had moved before the walk's pose.
                    let body = cx.interface.deformable_mut(player.body).expect("the body");
                    let bone = &body.parts[0].lod.as_ref().expect("its level").bones[0];
                    let facing = w.pose.character_orientation();
                    assert_eq!(bone.local[..9], facing, "the drawn root's facing");
                    assert_eq!(bone.local[9..], at, "the drawn root at the pose");
                    drop(body);
                    drop(w);
                    (step, frames) = (WalkStep::Look, 0);
                }
                WalkStep::Look => {
                    let mut look = WalkLook(Rc::clone(&cx.core.events));
                    let ui = cx.interface.ui_mut().expect("the interface");
                    let read = MouseRead {
                        dx: 5,
                        dy: 0,
                        start: (500, 300),
                        buttons: 2,
                    };
                    assert_eq!(look.mouse_frame(ui, &read), Some((500, 300)));
                    assert!(!ui.cursor_drawn);
                    let bar = ui
                        .find_by_name(game_app::base::nav_bar::NAME)
                        .expect("the bar");
                    let frame = ui
                        .widget::<game_app::base::nav_bar::NavBar>(bar)
                        .and_then(|b| b.maneuver_frame)
                        .expect("its frame");
                    let shown = ui
                        .node(frame)
                        .is_some_and(|n| n.flags & neuron_client::ui::tree::VISIBLE != 0);
                    let opacity = look.opacity(ui);
                    if frames == 15 {
                        assert!(
                            (opacity - 0.5).abs() < 0.15,
                            "{opacity} after half a second"
                        );
                        assert!(shown, "the bar while it fades");
                    }
                    if frames < 40 {
                        return false;
                    }
                    assert_eq!(opacity, 0.0);
                    assert!(!shown, "the bar gone");
                    {
                        let w = walk.borrow();
                        assert!(w.looking());
                        assert_eq!(w.pose.yaw, w.pose.camera_yaw, "steering");
                    }
                    // The button up: the cursor and the interface at once.
                    let up = MouseRead { buttons: 0, ..read };
                    assert_eq!(look.mouse_frame(ui, &up), Some((500, 300)));
                    assert_eq!(look.mouse_frame(ui, &up), None);
                    assert!(ui.cursor_drawn);
                    assert_eq!(look.opacity(ui), 1.0);
                    toggle(cx);
                    assert!(!walk.borrow().enabled);
                    (step, frames) = (WalkStep::Release, 0);
                }
                WalkStep::Release => {
                    assert!(walk.borrow().player.is_none());
                    let (orient, at, fov, near) = camera_of(cx, room);
                    let (was_orient, was_at, was_fov, was_near) = classic.expect("the camera");
                    assert_eq!((orient, at, near), (was_orient, was_at, was_near));
                    assert!((fov - was_fov).abs() < 1e-4, "{fov} for {was_fov}");
                    first_room = room;
                    toggle(cx);
                    (step, frames) = (WalkStep::Move, 0);
                }
                WalkStep::Move => {
                    let walking_in = walk.borrow().player.as_ref().map(|p| p.room);
                    if room == first_room || walking_in != Some(room) {
                        return false;
                    }
                    let (_, at, fov, near) = camera_of(cx, room);
                    println!(
                        "frame {}: walking in room {room:#x} at {:?}",
                        cx.core.frame,
                        walk.borrow().pose.position
                    );
                    assert_eq!((fov, near), (WALK_HALF_FOV, WALK_NEAR));
                    assert_eq!(at, walk.borrow().pose.camera_transform()[9..]);
                    let bodies = &cx.core.location_parts.runtimes[&room].character_objects;
                    let taken = walk
                        .borrow()
                        .player
                        .as_ref()
                        .map(|p| Rc::clone(&p.character));
                    assert!(
                        bodies
                            .iter()
                            .flatten()
                            .any(|c| taken.as_ref().is_some_and(|t| Rc::ptr_eq(c, t))),
                        "the new room's player"
                    );
                    // A room without a player: its body, the shared one,
                    // stays with the test.
                    toggle(cx);
                    (step, frames) = (WalkStep::Alone, 0);
                }
                WalkStep::Alone => {
                    if frames == 2 {
                        let runtime = cx
                            .core
                            .location_parts
                            .runtimes
                            .get_mut(&room)
                            .expect("the room");
                        for slot in &mut runtime.character_objects {
                            if slot.as_ref().is_some_and(|c| c.borrow().shared) {
                                own_place = slot.take();
                            }
                        }
                    }
                    if frames == 3 {
                        characters = drawn.report.room_characters;
                        toggle(cx);
                    }
                    if frames < 6 {
                        return false;
                    }
                    let w = walk.borrow();
                    let player = w.player.as_ref().expect("a player made");
                    assert!(player.own && player.motion == Some(0));
                    println!(
                        "frame {}: a player made at {:?}, {characters} characters without it",
                        cx.core.frame, player.position
                    );
                    assert_eq!(drawn.report.room_characters, characters + 1, "drawn");
                    let body = player.body;
                    drop(w);
                    if frames == 6 {
                        toggle(cx);
                        made = Some(body);
                        (step, frames) = (WalkStep::Gone, 0);
                    }
                }
                WalkStep::Gone => {
                    assert!(walk.borrow().player.is_none());
                    assert_eq!(drawn.report.room_characters, characters);
                    let body = made.expect("the body");
                    assert!(cx.interface.character_root(body).is_none(), "destroyed");
                    let runtime = cx.core.location_parts.runtimes.get_mut(&room);
                    let slots = &mut runtime.expect("the room").character_objects;
                    let free = slots.iter_mut().find(|s| s.is_none());
                    *free.expect("a free place") = own_place.take();
                    toggle(cx);
                    (step, frames) = (WalkStep::Dealer, 0);
                }
                WalkStep::Dealer => {
                    let saved = {
                        let w = walk.borrow();
                        let Some(player) = w.player.as_ref() else {
                            assert!(frames < 30, "nobody walks");
                            return false;
                        };
                        assert!(!player.own, "the room's own player");
                        let c = &player.camera;
                        (c.half_fov_x, c.z_near)
                    };
                    classic_there = Some(saved);
                    let ui = cx.interface.ui_mut().expect("the interface");
                    let bar = ui
                        .find_by_name(game_app::base::nav_bar::NAME)
                        .expect("the bar");
                    let tab = ui
                        .widget::<game_app::base::nav_bar::NavBar>(bar)
                        .and_then(|b| b.buttons.iter().find(|b| !b.room_switch && b.kind == 5))
                        .map(|b| b.control)
                        .expect("the trader's tab");
                    ui.property(
                        bar,
                        Property::FromChild {
                            msg: 0x26,
                            from: tab,
                            value: 0,
                        },
                    );
                    assert!(walk.borrow().walking(), "until the base's step");
                    (step, frames) = (WalkStep::Clicked, 0);
                }
                WalkStep::Clicked => {
                    // `Slot12`'s `BaseWalkBeforeInteraction`: the walk's lens
                    // is gone before the trader's script, and no walk
                    // starts while the button is held.
                    let w = walk.borrow();
                    assert!(w.player.is_none() && w.waiting_for_release && w.enabled);
                    let (_, _, fov, near) = camera_of(cx, room);
                    let (was_fov, was_near) = classic_there.expect("the camera");
                    println!("frame {}: clicked, {fov} and {near}", cx.core.frame);
                    // From there the click's own move to the desk has begun.
                    assert!((near - was_near).abs() < 0.01, "{near} for {was_near}");
                    assert!((fov - was_fov).abs() < 0.1, "{fov} for {was_fov}");
                    (step, frames) = (WalkStep::Done, 0);
                    return true;
                }
                WalkStep::Done => {}
            }
            false
        },
    );
    let _ = fs::remove_dir_all(&user);
    assert_eq!(step, WalkStep::Done);
}
