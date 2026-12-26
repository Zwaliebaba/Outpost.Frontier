//! A new game through the in-process server on the original data
//! (`outdir/`, decision O15), from the login to the player's ship in space
//! (P5.3, record 0009): the client's side of `single_player.txt` up to
//! frame 118, where the C++ client's `NEW GAME` enters space, and the
//! frame after it.
//!
//! The C++ client clicks `NEW GAME` at frame 92 and its menu enters states
//! 16, 12 and 20 and client state 2 in frame 118 (the main menu's column
//! animation takes the frames between, which are the screens' work); every
//! server call of the new game happens inside that frame's waits. The
//! test runs frames 1 to 118 as the frame does (the delivery, the pump and
//! the server's time step), then the new game in frame 118's state update:
//! the restart character selected (menu states 16 and 12), and the entry
//! into space (`InitSpaceState`), then frames 119 to 290, which the C++
//! client's lines are compared with: the opening mission's launch at frame
//! 270 (its first comm, then the three fighters). The run goes on to frame
//! 300: in frame 291, the first of their targets.
//!
//! A second run goes on to the opening's landing: `SendServerLand` in
//! frame 2175, whose space state update answers 3 (the base), then GF's
//! first frame in 2176 entering the base through the location controller,
//! and the server's answers to it.

use std::path::PathBuf;

use game_app::login::{
    LoginSettings, connect, find_restart_character, login_to_server, request_character_info,
    select_character_by_id,
};
use game_app::player_behavior::FlightFrame;
use game_app::receiver::{ClientLink, ClientReceiver};
use game_app::session::{Session, tick_local_server};
use game_app::space_camera::SpaceCameraMode;
use game_app::space_camera_third::ShipCameraTable;
use game_app::space_state::{SpaceApp, SpaceEntry, enter_space, update as space_update};
use game_logic::startup::LocalStartupInfo;
use game_sim::data::config::DataConfig;
use neuron_core::vfs::Host;
use outpost_frontier::local_server::{LocalSession, RealClock, start_local_server};

/// The frame the C++ client enters space in (`single_player.txt`).
const SPACE_FRAME: u32 = 118;

/// The frames whose server step the C++ client runs at the x87 FPU's
/// 24-bit precision on the hosted runner (D1400).
const SINGLE_PRECISION_FRAMES: u32 = 2;

/// The frames of the entry's calls and the two after it, which carry
/// none: the mission ships' running lights come in the entry's frame.
const LIGHTS_FRAME: u32 = SPACE_FRAME + 2;

/// The frame the opening mission launches its three fighters in, with the
/// first comm (`single_player.txt`).
const LAUNCH_FRAME: u32 = 270;

/// The frame the first of them has its target (`single_player.txt`).
const TARGET_FRAME: u32 = 291;

/// The last frame the test runs.
const LAST_FRAME: u32 = 300;

/// The last frame compared with the C++ client's lines: the fighters'
/// targets from frame 291 on follow the AI's draws (D1421).
const COMPARED_FRAME: u32 = TARGET_FRAME - 1;

fn outdir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// One run from a start-up to [`LAST_FRAME`]; the IClient lines.
fn run(info: &LocalStartupInfo) -> Vec<String> {
    run_to(info, LAST_FRAME).0
}

/// One run from a start-up to the frame `last` in space; the IClient
/// lines and each frame's answer of the space state's update (from
/// [`LIGHTS_FRAME`] + 1 on), up to the first that leaves space.
fn run_to(info: &LocalStartupInfo, last: u32) -> (Vec<String>, Vec<(u32, i32)>) {
    let (mut session, client) =
        start_local_server(info, RealClock::Fixed).expect("the server starts on outdir");
    let mut link = ClientLink::new(client, ClientReceiver::new(true));
    // The client's object database draws from the in-process server's CRT
    // state, as the client's first local server tick links it (D1421).
    link.receiver.objects.rand.link(
        &game_app::session::Session::world(&mut session)
            .rng()
            .share(),
    );
    assert!(link.receiver.startup(1, 0x36d9));
    let mut t = 0.0;
    let mut now = || {
        t += 0.001;
        t
    };
    let settings = LoginSettings::single_player(1.0);
    assert_eq!(connect(&mut link, Some(&mut session), &mut now), 1);
    assert_eq!(
        login_to_server(&mut link, Some(&mut session), &settings, &mut now),
        1
    );
    assert_eq!(
        request_character_info(&mut link, Some(&mut session), &mut now),
        1
    );
    let frame = |link: &mut ClientLink<_>, session: &mut LocalSession, n: u32| {
        if let Some(log) = link.receiver.log.as_mut() {
            log.set_frame(n);
        }
        // D1400: the C++ runner's frames 1 and 2 leave the FPU at 24 bits
        // for the server (its server.jsonl: 0, f32(1/30), 2·f32(1/30), then
        // double steps).
        session.single_precision = n <= SINGLE_PRECISION_FRAMES;
        // `Timing::UpdateGlobalTime`, which the client's frame runs before
        // the server's tick (the shared world's clock in single player).
        game_app::session::Session::world(session).update_global_time(1.0 / 30.0);
        tick_local_server(Some(session), false, 1.0 / 30.0, |s| {
            link.deliver_all(Some(game_app::session::Session::world(s)));
        });
    };
    for n in 1..=SPACE_FRAME {
        frame(&mut link, &mut session, n);
    }
    // Menu state 16: the restart character's id; state 12: selected.
    let restart = find_restart_character(&link.receiver)
        .map(|r| r.character_id.clone())
        .expect("the list has the new game's character");
    assert_eq!(restart, b"Restart.fl");
    assert!(select_character_by_id(
        &mut link,
        Some(&mut session),
        &restart,
        &mut now
    ));
    // Client state 2: InitSpaceState, with `[Data] gate_tunnels` of the
    // master copy's OutpostFrontier.ini.
    let config = game_app::startup_config::StartupConfig::load(
        std::fs::read(outdir().join("OutpostFrontier.ini")).ok(),
        &[],
    );
    let mut tunnels = game_app::environment::gate_tunnel::GateTunnels {
        path: config.gate_tunnels,
        jump_effect_path: config.jump_effect,
        ..Default::default()
    };
    let mut fields = game_app::environment::entry::EntryFields::default();
    // PT266: music that a mission ordered in the base, and a hit noted
    // before, are forgotten as the system is entered (`StarSysEnter`,
    // `star_sys.cpp:846`).
    let ordered = game_app::receiver::MusicCommand::Set(game_sim::protocol::to_client::SetMusic {
        field_20: 0,
        field_24: 0,
        field_28: 0,
        field_2c: 0x1234,
        field_30: 1,
        field_34: 5.0,
    });
    link.receiver.player.music.push(ordered.clone());
    link.receiver.player.battle_noted = true;
    assert_eq!(
        enter_space(
            &mut link,
            Some(&mut session),
            &mut tunnels,
            &mut fields,
            &mut now,
            &mut |_| {},
            &mut |_| true,
        ),
        SpaceEntry::Entered
    );
    assert!(!link.receiver.player.music.contains(&ordered));
    assert!(!link.receiver.player.battle_noted);
    assert!(link.receiver.objects.find(11, 1).is_some());
    // StarSysEnter made the system's solars (the server's load_solars wraps
    // them) and the spatial set.
    let solars = link.receiver.objects.solar_count();
    println!("{solars} solars");
    assert!(solars > 0, "the system's solars are registered");
    assert!(link.receiver.objects.spatial().is_some());
    assert_eq!(link.receiver.player.session_flags, 3);
    // UpdateSpaceState: 6 without a camera; with the player's camera the
    // frame stays in space (0).
    let mut app = SpaceApp::new(Default::default(), 0);
    // The client's generators draw from the in-process server's CRT state,
    // as the single-player client's frame links them (D1421).
    app.rand.link(
        &game_app::session::Session::world(&mut session)
            .rng()
            .share(),
    );
    let root = outdir();
    if let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") {
        app.ship_cameras = ShipCameraTable::from_config(&Host::new(root.join("data")), &config);
    }
    assert!(!app.ship_cameras.is_empty(), "the ships' camera blocks");
    let flight = FlightFrame::default();
    assert_eq!(
        space_update(
            &mut app,
            &mut link,
            Some(&mut session),
            &flight,
            true,
            0.0,
            game_app::space_state::WeaponsFrame {
                options: game_app::effect_spawn::SpawnOptions {
                    effects: false,
                    particles: false,
                },
                fx: &mut game_app::fx_host::no_fx(),
            },
            &mut fields,
        ),
        6
    );
    app.cameras.switch_mode(b"player");
    assert_eq!(
        space_update(
            &mut app,
            &mut link,
            Some(&mut session),
            &flight,
            true,
            0.0,
            game_app::space_state::WeaponsFrame {
                options: game_app::effect_spawn::SpawnOptions {
                    effects: false,
                    particles: false,
                },
                fx: &mut game_app::fx_host::no_fx(),
            },
            &mut fields,
        ),
        0
    );
    let ship = link
        .receiver
        .objects
        .find(11, 1)
        .and_then(|(_, o)| o.handle);
    assert!(
        ship.is_some(),
        "SpawnPlayerShip made the ship in the shared world"
    );
    // The entry is in open space, without a dock's launch: the game
    // object's slot 92 turned the ship's collisions on.
    let world = session.world();
    let ship_body = ship.and_then(|h| world.get(h)).map(|o| &o.physical);
    let (system, body) = ship_body.map(|p| (p.system, p.body)).unwrap();
    let physics = world.physics(system).unwrap();
    assert!(physics.collision_state(body.expect("a body")));
    // The opening's space script (`SendServerRequestSpaceScript` in frame
    // 118) set up the script camera, which the frame installed over the
    // `player` camera: the script loaded with its MONITOR bound, the
    // letterbox asked for and the cinematic view's invincibility sent.
    assert_eq!(app.cameras.active(), Some(SpaceCameraMode::Script));
    assert!(app.script_latch);
    assert!(app.script.loaded() && !app.script.is_finished());
    assert_eq!(app.script.name, b"missions\\\\m01a\\\\m01a_fp7_01.thn");
    assert_ne!(app.script.camera_entity, -1);
    assert_eq!(
        app.script_effects,
        [game_app::space_camera_script::ScriptEffect::Letterbox {
            target: 1.0,
            speed: 3.0
        }]
    );
    assert!(!app.camera_finished());
    // The finished script's return (`player`, attached to the ship): the
    // chase camera on the ship's `camera_offset`, through the ship's frame.
    app.cameras.switch_mode(b"player");
    app.apply_camera_installs(session.world(), ship);
    assert_eq!(app.cameras.active_camera().and_then(|c| c.watched), ship);
    assert_eq!(app.cameras.active(), Some(SpaceCameraMode::ThirdPerson));
    assert!(!app.script.loaded(), "the script camera let its script go");
    assert_eq!(app.camera_warning, None);
    let ship_pos = session
        .world()
        .get(ship.expect("a ship"))
        .expect("in the world")
        .engine
        .position;
    println!("the player's ship at {ship_pos:?}");
    let eye = app
        .cameras
        .active_camera()
        .expect("active")
        .camera
        .world_pos;
    let d = |a: f32, b: f32| f64::from(a) - f64::from(b);
    let dist = (d(eye.x, ship_pos.x).powi(2)
        + d(eye.y, ship_pos.y).powi(2)
        + d(eye.z, ship_pos.z).powi(2))
    .sqrt();
    println!("chase camera {dist:.2} m from the ship");
    assert!(dist > 5.0 && dist < 200.0, "{eye:?} against {ship_pos:?}");
    frame(&mut link, &mut session, SPACE_FRAME + 1);
    // The server took the cinematic view's request: the ship is invincible.
    let h = ship.expect("a ship");
    assert!(
        session
            .host()
            .logic
            .objects
            .get(h)
            .is_some_and(|o| o.invincible),
        "SPRequestInvincibility(ship, on, 5) applied"
    );
    frame(&mut link, &mut session, SPACE_FRAME + 2);
    // The frames in space after it: the server's tick, then the space
    // state's update, as `TickClientFrame` runs them.
    let mut answers = Vec::new();
    for n in LIGHTS_FRAME + 1..=last {
        frame(&mut link, &mut session, n);
        let next = space_update(
            &mut app,
            &mut link,
            Some(&mut session),
            &flight,
            false,
            1.0 / 30.0,
            game_app::space_state::WeaponsFrame {
                options: game_app::effect_spawn::SpawnOptions {
                    effects: false,
                    particles: false,
                },
                fx: &mut game_app::fx_host::no_fx(),
            },
            &mut fields,
        );
        answers.push((n, next));
        if next != 0 {
            if next == 3 {
                // Client state 3 (`EnterBaseState`): GF's `Init(0)`, and in
                // the next frame, after its local server tick, GF's first
                // update enters the player's base (`EnterGameflowBase`).
                frame(&mut link, &mut session, n + 1);
                enter_base(&mut link, &mut session, &mut now);
            }
            break;
        }
    }
    let lines = link
        .receiver
        .log
        .take()
        .map(|mut l| l.take_lines())
        .unwrap_or_default();
    // `ShutdownServerConnection`'s `G_Server->Shutdown()`: the draws of the
    // server's controller cleanup, by call site.
    let named = session.host().logic.content.state.rep_handles.named_count();
    neuron_core::rng::log_draws(true);
    game_app::session::Session::shutdown(&mut session);
    assert_eq!(
        session.host().logic.content.state.rep_handles.named_count(),
        0,
        "every named ship is gone"
    );
    let draws: Vec<String> = neuron_core::rng::take_draws()
        .iter()
        .map(|d| format!("{}:{}", d.at.file().replace('\\', "/"), d.at.line()))
        .collect();
    neuron_core::rng::log_draws(false);
    SHUTDOWN_DRAWS.with(|s| *s.borrow_mut() = (named, draws));
    (lines, answers)
}

thread_local! {
    /// The named NPCs alive when the last [`run_to`] on this thread ended,
    /// and the call sites of the draws its server shutdown made.
    static SHUTDOWN_DRAWS: std::cell::RefCell<(usize, Vec<String>)> =
        const { std::cell::RefCell::new((0, Vec::new())) };
}

/// GF's first frame (`GF::Update`'s `EnterGameflowBase` of the player's
/// base, location 0) through the location controller over the link and
/// the session, with the client's location host on the data, no interface
/// and silent sound.
fn enter_base<T>(link: &mut ClientLink<T>, session: &mut LocalSession, now: &mut dyn FnMut() -> f64)
where
    T: neuron_core::net::transport::Transport<
            Outgoing = game_sim::protocol::ToServer,
            Incoming = game_sim::protocol::ToClient,
        >,
{
    use game_app::base::gameflow::{GameflowState, enter_gameflow_base};
    use game_app::base::location_controller::{LinkServer, LocationController};
    use game_app::base::location_host::LocationParts;
    let (base, location) = link
        .receiver
        .login
        .selected
        .as_ref()
        .map_or((0, 0), |r| (r.base_id, r.location_id));
    let world = game_app::session::Session::world(session);
    let source = world.data_host().expect("the world's data");
    let game = world.data_arc();
    let mut parts = LocationParts::default();
    parts.rand.link(&world.rng().share());
    let mut state = GameflowState::default();
    assert!(state.init(0));
    state.first_frame_pending = false;
    // `BuildClientLocationMaps`, which the client runs at its connect.
    let mut controller = LocationController::default();
    controller.build_maps(&game.bases, &game.goods, &mut link.receiver.location);
    let mut sound = game_app::audio::Silent::default();
    let mut host = parts.host(&source, &mut sound, None, None, true);
    host.game = Some(&game);
    host.player_connection = link.receiver.login.connection_id;
    let mut server = LinkServer {
        link,
        session: Some(session),
        now,
        look: &mut |_| true,
    };
    assert!(enter_gameflow_base(
        &mut state,
        &mut controller,
        base,
        location,
        &mut server,
        &mut host,
    ));
}

fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let at = line.find(&format!("\"{key}\":")).expect("the field") + key.len() + 3;
    let rest = &line[at..];
    let end = rest.find([',', '}']).unwrap_or(rest.len());
    &rest[..end]
}

/// The C++ client's lines up to [`COMPARED_FRAME`]: the mission ships'
/// running lights (`SendCommonActivateEquip`) come inside the launch,
/// right after each ship's create, in the port as in the C++.
fn cpp_lines(cpp: &[&str]) -> Vec<String> {
    cpp.iter()
        .filter(|l| field(l, "frame").parse::<u32>().unwrap() <= COMPARED_FRAME)
        .map(|l| (*l).to_string())
        .collect()
}

#[test]
fn a_new_game_enters_space_as_the_cpp_client_does() {
    let user = std::env::temp_dir().join(format!("outpost-new-game-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&user);
    let info = LocalStartupInfo {
        install_dir: outdir(),
        user_data: user.clone(),
        seed: 0x4f52_4143,
    };
    // The first run makes the user folder (its login answers 2, then 3);
    // the second is the comparison's, as the C++ runs start from a folder.
    let _ = run(&info);
    let all = run(&info);
    let _ = std::fs::remove_dir_all(user);
    let frame_of = |l: &String| field(l, "frame").parse::<u32>().expect("a frame");
    let (lines, later): (Vec<String>, Vec<String>) =
        all.into_iter().partition(|l| frame_of(l) <= LIGHTS_FRAME);
    for line in &later {
        println!("{line}");
    }
    // The opening mission's launch: the three fighters (ids 16 to 18), each
    // with its two reputation calls, after its comm (`SendServerSendComm`),
    // which comes first in the frame.
    let in_frame = |n: u32| -> Vec<&String> {
        later
            .iter()
            .filter(|l| frame_of(l) == n)
            .filter(|l| field(l, "m") != "\"SendServerSendComm\"")
            .collect()
    };
    let method = |l: &&String| field(l, "m").trim_matches('"').to_string();
    assert_eq!(
        later
            .iter()
            .find(|l| frame_of(l) == LAUNCH_FRAME)
            .map(|l| field(l, "m")),
        Some("\"SendServerSendComm\""),
        "the comm opens the launch's frame"
    );
    let launch: Vec<String> = in_frame(LAUNCH_FRAME).iter().map(method).collect();
    assert_eq!(
        launch,
        [
            "SendServerSetReputation",
            "SendServerSetReputation",
            "SendServerCreateShip"
        ]
        .repeat(3)
    );
    // Their AI's first targets reach the client in frame 291, as in the
    // C++: one fighter's root and its three guns, on one of the escorts
    // (ids 12 to 14). Which escort each picks follows the AI's draws.
    let targets = in_frame(TARGET_FRAME);
    assert_eq!(targets.len(), 4, "{targets:#?}");
    let info = |l: &String| {
        let hex = field(l, "Info").trim_matches('"').to_string();
        let word = |at: usize| u32::from_str_radix(&hex[at..at + 2], 16).expect("hex");
        (word(0), word(16))
    };
    let (ship, target) = info(targets[0]);
    assert!(
        (16..=18).contains(&ship) && (12..=14).contains(&target),
        "{targets:?}"
    );
    assert!(
        targets
            .iter()
            .all(|l| method(l) == "SendCommonSetTarget" && info(l) == (ship, target))
    );
    assert!(
        later
            .iter()
            .all(|l| frame_of(l) == LAUNCH_FRAME || frame_of(l) >= TARGET_FRAME),
        "nothing between the launch and the first target"
    );

    let at = |frame: u32| {
        lines
            .iter()
            .filter(|l| field(l, "frame") == frame.to_string())
            .count()
    };
    // Start-up and login at frame 0; nothing in the menu's frames; the new
    // game's 56 calls in frame 118, its nine running lights among them, and
    // nothing in the two frames after it.
    assert_eq!(
        (
            at(0),
            at(SPACE_FRAME),
            at(SPACE_FRAME + 1),
            at(LIGHTS_FRAME)
        ),
        (5, 56, 0, 0)
    );
    assert_eq!(lines.len(), 5 + 56);
    let methods: Vec<&str> = lines.iter().map(|l| field(l, "m")).collect();
    assert_eq!(methods[5], "\"SendCommonSetVisitedState\"");
    assert_eq!(methods[10], "\"SendServerCharSelectVerified\"");
    assert_eq!(methods[13], "\"SendServerLaunch\"");
    assert_eq!(methods[60], "\"SendServerSetMissionObjectives\"");
    for line in &lines {
        println!("{line}");
    }

    // On the hosted runner, against the C++ client's iclient.jsonl of
    // single_player.txt (`OUTPOST_CLIENT_ORACLE_SP_DIR`, run s1).
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_SP_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_SP_DIR is not set; nothing was compared");
        return;
    };
    let text = std::fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let cpp: Vec<&str> = text.lines().collect();
    let expected = cpp_lines(&cpp);
    let compared: Vec<&String> = lines
        .iter()
        .chain(later.iter().filter(|l| frame_of(l) <= COMPARED_FRAME))
        .collect();
    for (i, (port, cpp)) in compared.iter().zip(&expected).enumerate() {
        assert_eq!(*port, cpp, "IClient line {}", i + 1);
    }
    assert_eq!(compared.len(), expected.len());
    println!(
        "the {} IClient lines up to frame {} equal the C++ client's (the running lights included)",
        compared.len(),
        COMPARED_FRAME
    );
}

/// The C++ client's targets of the launch (`single_player.txt`): four
/// `SendCommonSetTarget` in each of frames 291, 295 and 298, fighter 0x12
/// on the escort 0xd, then 0x11 and 0x10 on 0xe. The AI picks them with
/// the shared CRT `rand`, so this holds only when every client draw before
/// them is the C++ client's too: the gate tunnels' curves, the ships'
/// constructors and their running lights (D1421).
#[test]
fn the_launched_fighters_pick_the_cpp_clients_targets() {
    let user = std::env::temp_dir().join(format!("outpost-new-game-t-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&user);
    let info = LocalStartupInfo {
        install_dir: outdir(),
        user_data: user.clone(),
        seed: 0x4f52_4143,
    };
    let _ = run(&info);
    let lines = run(&info);
    let _ = std::fs::remove_dir_all(user);
    let targets: Vec<(u32, u32, u32)> = lines
        .iter()
        .filter(|l| field(l, "m") == "\"SendCommonSetTarget\"")
        .map(|l| {
            let hex = field(l, "Info").trim_matches('"').to_string();
            let word = |at: usize| u32::from_str_radix(&hex[at..at + 2], 16).expect("hex");
            (field(l, "frame").parse().expect("frame"), word(0), word(16))
        })
        .collect();
    let expected: Vec<(u32, u32, u32)> = [(291, 0x12, 0xd), (295, 0x11, 0xe), (298, 0x10, 0xe)]
        .iter()
        .flat_map(|&t| [t; 4])
        .collect();
    assert_eq!(targets, expected);
}

/// The frame the opening lands the player's ship in Manhattan's base
/// (`SendServerLand`, no dock) and the C++ client enters client state 3
/// (`single_player.txt` and `basic_play.txt`, runs s1 and bp1).
const LAND_FRAME: u32 = 2175;

/// The opening's landing: the server's `SendServerLand` reaches the client
/// in frame 2175's local server tick, and that frame's space state update
/// answers 3 (`ProcessPendingSystemSwitch`'s landing after
/// `RequestLand`'s `SetPendingLandBase`), as the C++ client enters the
/// base in frame 2175. With `OUTPOST_CLIENT_ORACLE_SP_DIR` set, the C++
/// run's session record names the same frame.
#[test]
fn the_opening_lands_in_the_base_in_the_cpp_clients_frame() {
    let user = std::env::temp_dir().join(format!("outpost-new-game-l-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&user);
    let info = LocalStartupInfo {
        install_dir: outdir(),
        user_data: user.clone(),
        seed: 0x4f52_4143,
    };
    let _ = run(&info);
    let (lines, answers) = run_to(&info, LAND_FRAME + 10);
    let _ = std::fs::remove_dir_all(user);
    let land: Vec<&String> = lines
        .iter()
        .filter(|l| field(l, "m") == "\"SendServerLand\"")
        .collect();
    assert_eq!(land.len(), 1, "{land:?}");
    assert_eq!(field(land[0], "frame"), LAND_FRAME.to_string());
    assert_eq!(
        field(land[0], "Info"),
        "\"0b00000000000000432fd2ab\"",
        "ship 0xb, no dock, base 0xabd22f43"
    );
    assert_eq!(answers.last(), Some(&(LAND_FRAME, 3)), "the base entered");
    assert!(answers[..answers.len() - 1].iter().all(|&(_, a)| a == 0));
    // The landing's frame and the base entry's answers in the next: the
    // mission messages, the start room, the mission computers, the news,
    // the characters and the room's behaviours.
    let without_seq = |l: &str| {
        let at = l.find(",\"seq\":").expect("a seq");
        let end = at + 1 + l[at + 1..].find(',').expect("after the seq");
        format!("{}{}", &l[..at], &l[end..])
    };
    let entry: Vec<String> = lines
        .iter()
        .filter(|l| field(l, "frame").parse::<u32>().expect("a frame") >= LAND_FRAME)
        .map(|l| without_seq(l))
        .collect();
    let methods: Vec<&str> = entry
        .iter()
        .map(|l| field(l, "m").trim_matches('"'))
        .collect();
    assert_eq!(
        methods[..6],
        [
            "SendServerLand",
            "SendServerSetShipArch",
            "SendServerSetEquipment",
            "SendServerSetMissionMessage",
            "SendServerSetMissionMessage",
            "SendServerSetStartRoom"
        ]
    );
    for line in &entry {
        println!("{line}");
    }

    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_SP_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_SP_DIR is not set; nothing was compared");
        return;
    };
    let text = std::fs::read_to_string(dir.join("session.jsonl")).expect("session.jsonl");
    let cpp = text
        .lines()
        .find(|l| l.contains(r#""rec":"screen","kind":"client","id":3"#))
        .expect("the C++ client enters state 3");
    assert_eq!(field(cpp, "frame"), LAND_FRAME.to_string());
    println!("client state 3 in frame {LAND_FRAME}, as the C++ client's");
    // The C++ client's IClient lines of the two frames, but their numbers.
    let text = std::fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let cpp: Vec<String> = text
        .lines()
        .filter(|l| {
            let f = field(l, "frame").parse::<u32>().expect("a frame");
            (LAND_FRAME..=LAND_FRAME + 1).contains(&f)
        })
        .map(without_seq)
        .collect();
    // Every line is the C++ client's but one field: the room's script
    // behaviour carries the server's sequence id (`ScriptBehavior` +0x25c,
    // the last dword of its data; game-logic's bar scripts'
    // `sequence_id`, the next formation id). This harness runs no HUD comm,
    // so the bridge's comm (`DX_M01_0010_FREEPORT_7_BRIDGE`) never reports
    // `CommComplete`; the mission's `FP7_address_veilborn` and its
    // `send_lifeboat` never fire, the lifeboat's spawn (ship 19 at frame
    // 1386 in the C++ run and in the port's executable, port-bp1) takes no
    // formation id, and the id here is one below the C++ client's. The
    // executable's run sends the C++ client's id (port-bp1's
    // `SendServerGFScriptBehavior` in frame 2176 is byte for byte bp1's).
    let behavior_id = |line: &str| -> Option<(String, u32)> {
        if field(line, "m") != "\"SendServerGFScriptBehavior\"" {
            return None;
        }
        let at = line.find("\"Data\":\"")? + 8;
        let end = at + line[at..].find('"')?;
        let tail = u32::from_str_radix(&line[end - 8..end], 16)
            .ok()?
            .swap_bytes();
        Some((format!("{}{}", &line[..end - 8], &line[end..]), tail))
    };
    assert_eq!(entry.len(), cpp.len(), "the two frames' IClient lines");
    let mut behaviors = 0;
    for (i, (port, cpp)) in entry.iter().zip(&cpp).enumerate() {
        match (behavior_id(port), behavior_id(cpp)) {
            (Some((port_rest, port_id)), Some((cpp_rest, cpp_id))) => {
                assert_eq!(port_rest, cpp_rest, "line {} but its sequence id", i + 1);
                assert_eq!(
                    port_id + 1,
                    cpp_id,
                    "the harness's sequence id lacks the lifeboat's formation id"
                );
                behaviors += 1;
            }
            _ => assert_eq!(port, cpp, "line {} of the two frames", i + 1),
        }
    }
    assert!(behaviors > 0, "the room's script behaviour");
    let exact = cpp.len() - behaviors;
    println!(
        "{exact} of the {} IClient lines of frames {LAND_FRAME} and {} equal the C++ \
         client's, and the script behaviours but their sequence id",
        cpp.len(),
        LAND_FRAME + 1
    );
}

/// Leaving space ends the in-process server (`IServerImpl::Shutdown`): the
/// player's logout unloads the system, where Content destroys its NPC
/// ships, and each named reputation gives its name back and draws once
/// from the shared `rand` (`~FNpcNameReputation`, `NpcNames.cpp:82`;
/// `Content.dll+907239` in the C++ client's `rand.jsonl`, the last draws of
/// every run that quits in space with such ships about: four in n1, neb3
/// and rg2, five in ast1, nine in o1c; client-oracle run 51705576244).
/// Nothing else draws on the way out.
#[test]
fn the_servers_shutdown_draws_once_for_each_named_ship() {
    let user = std::env::temp_dir().join(format!("outpost-new-game-s-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&user);
    let info = LocalStartupInfo {
        install_dir: outdir(),
        user_data: user.clone(),
        seed: 0x4f52_4143,
    };
    let _ = run_to(&info, LAST_FRAME);
    let _ = std::fs::remove_dir_all(user);
    let (named, draws) = SHUTDOWN_DRAWS.with(|s| s.borrow().clone());
    assert!(named > 0, "the opening's ships have names");
    assert_eq!(draws.len(), named, "{draws:?}");
    assert!(
        draws.iter().all(|d| d.contains("content/npc_names.rs")),
        "{draws:?}"
    );
}
