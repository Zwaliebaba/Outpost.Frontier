//! A saved game loaded from the main menu through the in-process server on
//! the original data (`outdir/`, decision O15), against the C++ client's
//! `load_game.txt` (P5.3, record 0009).
//!
//! The C++ client opens the single-player character page (menu state 18)
//! at frame 118, whose creation asks for the character list; the script
//! selects row 0 (the newest save, `AutoSave.fl`, which `single_player.txt`
//! left in the first base) and loads it, and the page's state 12 selects
//! the save in frame 191. The client then enters the save's base (client
//! state 3): GF's first update, in frame 192, enters it
//! (`EnterGameflowBase`, `EnterClientLocationBase`), and the server answers
//! with the start room, the base's lists and the room's (P5.9).
//!
//! The test does the same through the location controller against the
//! same server, whose maps were built at the connection as the client
//! builds them (D1702), and runs 29 more base frames. Every base and room
//! message then finds its entry (none skipped), and the IClient lines up
//! to frame 221 equal the C++ client's.
//!
//! The saves come from the client-oracle job: `OUTPOST_CLIENT_ORACLE_ROOT`
//! names its output folder, whose `s2/user` is the user folder
//! `single_player.txt`'s second run left and `l1` the first run of
//! `load_game.txt` from it. Without the variable the test prints a notice
//! and returns, as the oracle data tests do.

use std::path::{Path, PathBuf};

use game_app::audio::Silent;
use game_app::base::gameflow::{GameflowState, base_frame, enter_gameflow_base};
use game_app::base::location_controller::{LinkServer, LocationController};
use game_app::base::location_host::LocationParts;
use game_app::login::{
    LoginSettings, connect, login_to_server, request_character_info, select_character_by_id,
};
use game_app::receiver::{ClientLink, ClientReceiver};
use game_app::session::{Session, tick_local_server};
use game_logic::startup::LocalStartupInfo;
use neuron_client::engine::{Engine, EngineConfig};
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::window::DisplayMode;
use outpost_frontier::local_server::{LocalSession, RealClock, start_local_server};

/// The frame the C++ client's character page asks for the list in.
const PAGE_FRAME: u32 = 118;

/// The frame the C++ client selects the save in.
const SELECT_FRAME: u32 = 191;

/// The last frame compared: the base entered at frame 192 and 29 base
/// frames after it.
const BASE_FRAMES_END: u32 = SELECT_FRAME + 30;

/// The frames whose server step the C++ runs at 24-bit precision (D1400).
const SINGLE_PRECISION_FRAMES: u32 = 2;

fn outdir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("the user folder copy");
    for entry in std::fs::read_dir(from).expect("the user folder") {
        let entry = entry.expect("an entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("its type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("a file copy");
        }
    }
}

fn frame(
    link: &mut ClientLink<outpost_frontier::local_server::ClientEnd>,
    session: &mut LocalSession,
    n: u32,
) {
    if let Some(log) = link.receiver.log.as_mut() {
        log.set_frame(n);
    }
    session.single_precision = n <= SINGLE_PRECISION_FRAMES;
    tick_local_server(Some(session), false, 1.0 / 30.0, |s| {
        link.deliver_all(Some(s.world()));
    });
}

#[test]
fn a_saved_game_loads_as_the_cpp_client_loads_it() {
    let Some(root) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_ROOT is not set; nothing was compared");
        return;
    };
    let user = std::env::temp_dir().join(format!("outpost-load-game-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&user);
    copy_dir(&root.join("s2").join("user"), &user);
    let info = LocalStartupInfo {
        install_dir: outdir(),
        user_data: user.clone(),
        seed: 0x4f52_4143,
    };
    let (mut session, client) =
        start_local_server(&info, RealClock::Fixed).expect("the server starts on outdir");
    let mut link = ClientLink::new(client, ClientReceiver::new(true));
    // The location maps, as the client builds them at the connection.
    let data = session.world().data_arc();
    let mut location = LocationController::new();
    location.build_maps(&data.bases, &data.goods, &mut link.receiver.location);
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
    for n in 1..=SELECT_FRAME {
        frame(&mut link, &mut session, n);
        if n == PAGE_FRAME {
            // PageCharacterSelectSingle's creation: the list again.
            assert_eq!(
                request_character_info(&mut link, Some(&mut session), &mut now),
                1
            );
        }
    }
    // Row 0 of the page: the first listed character that is not the
    // restart file (RefillLists).
    let save = link
        .receiver
        .login
        .characters
        .iter()
        .flat_map(|c| c.records.iter())
        .find(|r| r.is_restart == 0)
        .map(|r| r.character_id.clone())
        .expect("a save to load");
    assert_eq!(save, b"AutoSave.fl");
    assert!(select_character_by_id(
        &mut link,
        Some(&mut session),
        &save,
        &mut now
    ));
    // The save is in a base, so the client enters state 3 (GF Init(1)).
    let base = link
        .receiver
        .login
        .selected
        .as_ref()
        .map_or(0, |r| r.base_id);
    assert_eq!(base, 2_882_678_595);

    // The save's base entered as client state 3's first frame enters it
    // (GF Init(1), EnterGameflowBase with the save's location), then 30
    // base frames, each the server's step and UpdateGameflowBaseFrame's.
    let location_id = link
        .receiver
        .login
        .selected
        .as_ref()
        .map_or(0, |r| r.location_id);
    let source = session.world().data_host().expect("the server's data host");
    let game = session.world().data_arc();
    let connection = link.receiver.login.connection_id;
    // The room runtimes' records the host writes, as the client's oracle
    // mode writes them to layout.jsonl.
    let mut layout: Vec<String> = Vec::new();
    // The client's engine over the recording backend, which the rooms make
    // their props' instances in.
    let mut engine = {
        let mode = DisplayMode {
            width: 1024,
            height: 768,
            fullscreen: false,
        };
        let mut config = EngineConfig::new(outdir().join("data"), mode);
        config.engine_ini = std::fs::read(outdir().join("NeuronComponents.ini")).ok();
        config.client_ini = std::fs::read(outdir().join("OutpostFrontier.ini")).ok();
        Engine::new(config, RecordingBackend::default()).expect("the engine")
    };
    let mut parts = LocationParts::default();
    let mut sound = Silent::default();
    let mut state = GameflowState::default();
    assert!(state.init(1));
    // Frame 192: the server's step, then the state's first update, which
    // enters the base and runs the base frame; the frames after it each
    // run the server's step and the base frame.
    for n in SELECT_FRAME + 1..=BASE_FRAMES_END {
        frame(&mut link, &mut session, n);
        let mut host = parts.host(&source, &mut sound, None, None, true);
        host.game = Some(&game);
        host.player_connection = connection;
        host.engine = Some(&mut engine);
        host.layout = Some((&mut layout, n));
        let mut server = LinkServer {
            link: &mut link,
            session: Some(&mut session),
            now: &mut now,
            look: &mut |_| true,
        };
        if n == SELECT_FRAME + 1 {
            assert!(enter_gameflow_base(
                &mut state,
                &mut location,
                base,
                location_id,
                &mut server,
                &mut host
            ));
            assert_eq!(
                host.base_change.map(|c| c.base),
                Some(base),
                "the player's base set"
            );
        }
        let next = base_frame(
            &mut state,
            &mut location,
            n,
            1.0 / 30.0,
            false,
            &mut server,
            &mut host,
        );
        assert!(!host.sync_failed, "the base's synchronisation failed");
        assert_eq!(next, 0, "the base frame stays in the base");
    }
    let lines = link
        .receiver
        .log
        .take()
        .map(|mut l| l.take_lines())
        .unwrap_or_default();
    let db = &link.receiver.location;
    assert_eq!(db.skipped, 0, "a base or room message the maps do not know");
    assert_eq!(location.current_base, base);
    assert_ne!(
        location.current_room, 0,
        "the base's start location entered"
    );
    assert!(db.base(base).is_some(), "the base's runtime opened");
    assert!(
        db.room(location.current_room).is_some(),
        "the start room's state opened"
    );
    println!(
        "the base {base} entered in room {}; no base or room message skipped",
        location.current_room
    );
    let _ = std::fs::remove_dir_all(user);

    let text =
        std::fs::read_to_string(root.join("l1").join("iclient.jsonl")).expect("iclient.jsonl");
    let cpp: Vec<&str> = text
        .lines()
        .filter(|l| {
            let at = l.find("\"frame\":").map_or(0, |i| i + 8);
            l[at..]
                .split(',')
                .next()
                .and_then(|f| f.parse::<u32>().ok())
                .is_some_and(|f| f <= BASE_FRAMES_END)
        })
        .collect();
    // A comparison that judges nothing fails (the conductor's rule, after
    // #209).
    assert!(
        !cpp.is_empty(),
        "l1/iclient.jsonl has no line up to frame {SELECT_FRAME}"
    );
    for (i, (port, cpp)) in lines.iter().zip(&cpp).enumerate() {
        assert_eq!(port, cpp, "IClient line {}", i + 1);
    }
    assert_eq!(lines.len(), cpp.len());
    println!(
        "the {} IClient lines up to frame {BASE_FRAMES_END} equal the C++ client's load_game.txt",
        lines.len()
    );

    // The room runtimes the base entry made (P5.9): their props' loads,
    // animations, pads, runtimes, flashlights, characters (the records
    // placed and the character objects made) and scenes (the scene lists
    // and the sequences they play), against l1's
    // layout.jsonl (the engine instances are judged by room_runtime_data:
    // the C++ run also loads its characters' meshes here). Frame 0's
    // records are the intro base's (`IntroFocus::Init`), which this test,
    // starting at the connection, does not enter; `hud_flight.rs` runs it.
    let recs = [
        "\"rec\":\"roompropload\"",
        "\"rec\":\"roompads\"",
        "\"rec\":\"roomruntime\"",
        "\"rec\":\"roomcharupd\"",
        "\"rec\":\"roomanims\"",
        "\"rec\":\"roomflashlights\"",
        "\"rec\":\"roomscenes\"",
        "\"rec\":\"roomseq\"",
        "\"rec\":\"charobj\"",
    ];
    let text = std::fs::read_to_string(root.join("l1").join("layout.jsonl")).expect("layout.jsonl");
    // The spawns of the room's scene scripts: the `gfspawn` records of the
    // files a `roomseq` record names (the characters' own scripts spawn
    // too; their spawns are the next increment's, D1712).
    let file_of = |l: &str| -> Option<String> {
        let at = l.find("\"file\":\"")? + 8;
        let end = l[at..].find('"')?;
        Some(l[at..at + end].to_owned())
    };
    let scene_files: std::collections::BTreeSet<String> = text
        .lines()
        .filter(|l| l.contains("\"rec\":\"roomseq\""))
        .filter_map(file_of)
        .collect();
    let wanted = |l: &str| {
        recs.iter().any(|r| l.contains(r))
            || (l.contains("\"rec\":\"gfspawn\"")
                && file_of(l).is_some_and(|f| scene_files.contains(&f)))
    };
    // The runtime's props are the loads just before its roomanims and
    // roompads records, a scene script's spawned props the loads just
    // before its `gfspawn` records; any other load (a character's own
    // script's spawn) is left out, on both sides.
    let select = |all: &mut dyn Iterator<Item = &'_ str>| -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut pending: Vec<String> = Vec::new();
        for l in all.filter(|l| wanted(l)) {
            if l.contains(recs[0]) {
                pending.push(l.to_owned());
            } else {
                if l.contains(recs[1])
                    || l.contains("\"rec\":\"roomanims\"")
                    || l.contains("\"rec\":\"gfspawn\"")
                {
                    lines.append(&mut pending);
                }
                pending.clear();
                lines.push(l.to_owned());
            }
        }
        lines
    };
    let lines = select(&mut text.lines());
    let cpp: Vec<String> = lines
        .into_iter()
        .filter(|l| {
            let at = l.find("\"frame\":").map_or(0, |i| i + 8);
            l[at..]
                .split(',')
                .next()
                .and_then(|f| f.parse::<u32>().ok())
                .is_some_and(|f| (1..=BASE_FRAMES_END).contains(&f))
        })
        .collect();
    let port = select(&mut layout.iter().map(String::as_str));
    for (i, (p, c)) in port.iter().zip(&cpp).enumerate() {
        assert_eq!(p, c, "room runtime record {}", i + 1);
    }
    assert_eq!(
        port.len(),
        cpp.len(),
        "the room runtime record counts differ"
    );
    assert!(
        cpp.iter().any(|l| l.contains(recs[3])),
        "the base entry placed no character"
    );
    assert!(
        cpp.iter().any(|l| l.contains(recs[6])),
        "the base entry wrote no scene lists"
    );
    assert!(
        cpp.iter().any(|l| l.contains(recs[8])),
        "the base entry made no character object"
    );
    println!(
        "the {} room runtime records up to frame {BASE_FRAMES_END} equal the C++ client's",
        cpp.len()
    );
}
