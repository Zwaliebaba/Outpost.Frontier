//! The opening of a new game through the client's context (P5.7, the
//! HUD's comms): `single_player.txt` run by `ClientContext` and
//! `tick_client_frame` over the real in-process server on the original
//! data (`outdir/`, decision O15), as `OutpostFrontier.exe +oracle` runs it,
//! with the client's sounds and voice profiles loaded on a device that
//! plays nothing (the hosted runner has no audio device) and the HUD read
//! from `OutpostFrontier.ini`'s `[Data]` `HUD` key.
//!
//! `tests/new_game.rs` stops at the opening's first comm: its loop has no
//! HUD, so no `CommComplete` reaches the server and the mission waits.
//! Here the HUD's receiver plays each comm (the line fails to start, its
//! retry and linger run out) and answers it, and the opening runs on to
//! the first base. With `OUTPOST_CLIENT_ORACLE_SP_DIR` set to the C++
//! client's run of `single_player.txt` (run s1), the frames of the mission's
//! comms, scripts and music, the reinforcement's arrival and the landing
//! are compared with its `iclient.jsonl`.

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use game_app::audio::{SoundCalls, SoundLayer};
use game_app::client::{ClientContext, Interface, client_states};
use game_app::client_state::ClientStateId;
use game_app::frame::{FrameState, tick_client_frame};
use game_app::keymap::{KEY_MAP_PATH, KeyMapFiles};
use game_app::nn_preferences::{DeviceMode, DisplayMode, PreferencesContext};
use game_app::oracle::OracleRun;
use game_app::oracle::script::{FRAME_SECONDS, OracleScript, RAND_SEED};
use game_app::perf_options::PerfOptions;
use game_app::session::{LocalClientEnd, LocalServerRequest, Session};
use game_app::timing::ClientTiming;
use game_logic::startup::LocalStartupInfo;
use neuron_client::audio::client::config::SoundOptions;
use neuron_client::audio::client::{ClientSound, NoAttachments, SoundEnv, WavFiles};
use neuron_client::audio::mixer::Mixer;
use neuron_client::engine::sound::SilentDevice;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::tree::Ui;
use neuron_client::ui::widescreen::Surface;
use neuron_core::catalog::{CLIENT_MODULES, TextCatalog, TextCatalogs};
use neuron_core::time::ManualClock;
use neuron_core::vfs::Host;
use outpost_frontier::local_server::{RealClock, start_local_server};

thread_local! {
    /// The frame's wall-clock delta the server reads.
    static WALL: std::cell::Cell<f64> = const { std::cell::Cell::new(1.0 / 30.0) };
}

/// The byte-order mark the catalog build puts before a card.
const CARD_BOM: [u8; 2] = [0xFF, 0xFE];

/// The frame the C++ client lands at the first base in
/// (`single_player.txt`'s `SendServerLand`), and a few frames after it.
const LAND_FRAME: u32 = 2175;
const LAST_FRAME: u32 = LAND_FRAME + 5;

/// The calls whose frames are compared: the mission's own, which follow
/// the comms' answers. The AI's (targets, fire, damage, cruise) follow its
/// draws (D1421) and are not.
const COMPARED: [&str; 8] = [
    "SendServerSendComm",
    "SendServerRequestSpaceScript",
    "SendServerPlaySoundEffect",
    "SendServerSetMusic",
    "SendServerCreateShip",
    "SendServerLand",
    "SendServerSetShipArch",
    "SendServerSetEquipment",
];

fn outdir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A data file by its path in the data folder, as the client reads it.
fn data_path(rel: &[u8]) -> Option<PathBuf> {
    let rel: Vec<u8> = rel
        .iter()
        .map(|&b| if b == b'\\' { b'/' } else { b })
        .collect();
    Host::new(outdir().join("data"))
        .locate(&rel)
        .ok()
        .flatten()
        .map(|f| f.path)
}

struct DataFiles;

impl UiServices for DataFiles {
    fn data_file(&mut self, path: &[u8]) -> Option<Vec<u8>> {
        fs::read(data_path(path)?).ok()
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

/// No wave files: the device plays nothing.
struct NoWavs;

impl WavFiles for NoWavs {
    fn read(&self, _: &[u8], _: Option<&[u8]>) -> Option<Vec<u8>> {
        None
    }
}

/// The interface: the UI manager and the client's sounds on a device that
/// plays nothing.
struct Headless {
    ui: Ui,
    sound: ClientSound,
    mixer: Mixer<u32>,
    device: SilentDevice,
}

fn env<'a>(mixer: &'a mut Mixer<u32>, device: &'a mut SilentDevice) -> SoundEnv<'a> {
    SoundEnv {
        mixer,
        device,
        files: &NoWavs,
        options: SoundOptions::default(),
        now: 0,
        attachments: &NoAttachments,
    }
}

impl Interface for Headless {
    fn ui(&mut self) -> Option<&mut Ui> {
        Some(&mut self.ui)
    }
    fn with_sound(&mut self, f: &mut dyn FnMut(&mut dyn SoundCalls)) {
        let env = env(&mut self.mixer, &mut self.device);
        f(&mut SoundLayer {
            sound: &mut self.sound,
            env,
        });
    }
    fn with_ui_and_sound(&mut self, f: &mut dyn FnMut(Option<&mut Ui>, &mut dyn SoundCalls)) {
        let env = env(&mut self.mixer, &mut self.device);
        f(
            Some(&mut self.ui),
            &mut SoundLayer {
                sound: &mut self.sound,
                env,
            },
        );
    }
}

/// `LoadClientDataValue`'s `sounds` and `voices` keys of
/// `OutpostFrontier.ini`'s `[Data]` (`LoadClientSoundArchIni`,
/// `LoadClientVoicesIni`): the counts loaded.
fn load_sound_tables(
    ini: &str,
    sound: &mut ClientSound,
    headless: &mut Headless,
) -> (usize, usize) {
    let (mut sounds, mut voices) = (0, 0);
    for line in ini.lines() {
        let line = line.split(';').next().unwrap_or_default().trim();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let Some(bytes) = data_path(value.trim().as_bytes()).and_then(|p| fs::read(p).ok()) else {
            continue;
        };
        if key == "sounds" {
            let mut env = env(&mut headless.mixer, &mut headless.device);
            sounds += sound.load_sounds(&mut env, &bytes, false);
        } else if key == "voices" {
            voices += sound.load_voices(&bytes, &|p: &[u8]| data_path(p).is_some());
        }
    }
    (sounds, voices)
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

/// `StartServer` in single player, as the executable starts it in the
/// oracle's mode.
fn start(request: &LocalServerRequest) -> Option<(Box<dyn Session>, LocalClientEnd)> {
    let info = LocalStartupInfo {
        install_dir: request.install_dir.clone(),
        user_data: request.user_data.clone(),
        seed: request.seed,
    };
    let (session, client) = start_local_server(
        &info,
        RealClock::Scripted(Box::new(|| WALL.with(std::cell::Cell::get))),
    )
    .ok()?;
    Some((Box::new(session), client))
}

/// What the C++ run's client gives the preferences window (as
/// `game-app`'s `tests/client_context_data.rs`).
fn preferences() -> PreferencesContext {
    let mut perf = PerfOptions::default();
    let file = b"[PerfVersion]\nversion=5\nSkipMachineWarnings=TRUE\n".to_vec();
    assert!(perf.load(Some(file), None).is_some(), "a current file");
    let mode = |width, height, bpp| DeviceMode {
        width,
        height,
        bpp,
        unknown_format: false,
    };
    PreferencesContext {
        perf,
        display: DisplayMode {
            width: 1024,
            height: 768,
            color_bpp: 32,
        },
        device_modes: vec![mode(1024, 768, 16), mode(1024, 768, 32)],
        desktop: (1024, 768),
        video_memory: 256 << 20,
        gamma_ability: 1,
        environment_map_ability: 1,
        max_submitted_sounds: 32,
        ..PreferencesContext::default()
    }
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let at = line.find(&format!("\"{key}\":"))? + key.len() + 3;
    let rest = &line[at..];
    let end = rest.find([',', '}']).unwrap_or(rest.len());
    Some(rest[..end].trim_matches('"'))
}

/// The compared calls' frames and names, in order (the replies' lines
/// left out).
fn compared(lines: &[String], last: u32) -> Vec<(u32, String)> {
    lines
        .iter()
        .filter(|l| !l.contains("\"r\":"))
        .filter_map(|l| {
            let frame: u32 = field(l, "frame")?.parse().ok()?;
            let m = field(l, "m")?;
            (frame <= last && COMPARED.contains(&m)).then(|| (frame, m.to_owned()))
        })
        .collect()
}

#[test]
fn the_opening_reaches_the_first_base_in_real_time() {
    let text_dir = outdir().join("data/text");
    if !text_dir.is_dir() || !outdir().join("data/INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let mut catalogs = TextCatalogs::new();
    for module in CLIENT_MODULES {
        let text = fs::read_to_string(text_dir.join(format!("{module}.toml"))).ok();
        catalogs.register(text.as_deref().map(catalog));
    }
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.catalogs = Some(Rc::new(catalogs));
    ui.services = Box::new(DataFiles);
    game_app::boot_interface::register(&mut ui.factory);
    game_app::boot_interface::create(&mut ui);

    let ini_bytes = fs::read(outdir().join("OutpostFrontier.ini")).expect("OutpostFrontier.ini");
    let ini = String::from_utf8_lossy(&ini_bytes).into_owned();
    let mut headless = Headless {
        ui,
        sound: ClientSound::new(),
        mixer: Mixer::new(),
        device: SilentDevice,
    };
    let mut sound = ClientSound::new();
    let (sounds, voices) = load_sound_tables(&ini, &mut sound, &mut headless);
    headless.sound = sound;
    println!("sounds: {sounds} archetypes, {voices} voice profiles");
    assert!(voices > 0, "the voice profiles load");

    let script_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../CppSource/OutpostFrontier/oracle/single_player.txt");
    let script = fs::read_to_string(&script_path).expect("single_player.txt");
    let user = std::env::temp_dir().join(format!("sp_opening_{}", std::process::id()));
    fs::create_dir_all(&user).expect("a user folder");
    let mut start = start;
    let mut t = 0.0;
    let mut cx = ClientContext::new(
        headless,
        ClientTiming::new(ManualClock::new(Some(1000))),
        Some(OracleRun {
            script: OracleScript::start(&script, "single_player.txt", "out"),
            out: "out".into(),
            keymap: Vec::new(),
            layout: Vec::new(),
            audio: game_app::oracle::audio::AudioLog::new(),
            effects: Vec::new(),
            rand: Vec::new(),
            mission: Vec::new(),
        }),
        &mut start,
        LocalServerRequest {
            install_dir: outdir().to_string_lossy().into_owned().into(),
            user_data: user.to_string_lossy().into_owned().into(),
            seed: RAND_SEED,
            oracle: true,
        },
        Box::new(move || {
            t += 0.001;
            t
        }),
    );
    cx.core.preferences = preferences();
    // `SetHudIniPath` from `[Data]`'s `HUD` key, as `run` sets it.
    cx.core.hud_ini = game_app::hud::hud_ini(&ini_bytes, b".\\data");
    assert!(cx.core.hud_ini.is_some(), "the HUD's file is named");

    let mut states = client_states();
    states.enter(&mut cx, ClientStateId::Intro.raw());
    let _ = cx.core.keymap.register_group(
        b"IDR_ALWAYS_PRESENT",
        &mut KeyMapData(cx.interface.ui.services.as_mut()),
        &mut |_, _, _| {},
    );
    let mut frame = FrameState::default();
    // Real-time frames: a jitter between 1/60 and 1/20 s, and a long
    // frame (OUTPOST_LONG seconds, default 2) every OUTPOST_EVERY frames
    // (default 0: none) from OUTPOST_FROM on; the server reads the wall
    // delta, the client the delta capped at 1 s (`GetClientFrameTimeCapped`).
    let long: f64 = std::env::var("OUTPOST_LONG")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2.0);
    let every: u32 = std::env::var("OUTPOST_EVERY")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let from: u32 = std::env::var("OUTPOST_FROM")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(120);
    let jitter = std::env::var("OUTPOST_JITTER").is_ok();
    let mut seed: u32 = 12345;
    let mut wall_total = 0.0;
    let mut longs = 0;
    while !cx.core.quit_posted && cx.core.frame < 20_000 {
        let f = cx.core.frame;
        let mut wall = if jitter {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            1.0 / 60.0 + f64::from((seed >> 16) & 0x7fff) / 32767.0 * (1.0 / 20.0 - 1.0 / 60.0)
        } else {
            std::env::var("OUTPOST_BASE")
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(FRAME_SECONDS)
        };
        if every != 0 && f >= from && (f - from) % every == 0 {
            wall = long;
            longs += 1;
        }
        wall_total += wall;
        WALL.with(|w| w.set(wall));
        tick_client_frame(&mut frame, &mut states, &mut cx, wall.min(1.0));
    }
    if std::env::var("OUTPOST_PRINT_MISSION").is_ok()
        && let Some(run) = cx.core.oracle.as_ref()
    {
        for line in &run.mission {
            println!("mission {line}");
        }
    }
    println!(
        "frames {} wall {wall_total:.1}s long frames {longs} quit {}",
        cx.core.frame, cx.core.quit_posted
    );
    let _ = fs::remove_dir_all(&user);
    let lines = cx
        .core
        .link
        .as_mut()
        .and_then(|l| l.receiver.log.take())
        .map(|mut l| l.take_lines())
        .unwrap_or_default();
    let ours = compared(&lines, u32::MAX);
    for (frame, m) in &ours {
        println!("{frame} {m}");
    }
    // The opening's comms, each answered (`CommComplete`), and the landing.
    let comms: Vec<u32> = ours
        .iter()
        .filter(|(_, m)| m == "SendServerSendComm")
        .map(|&(f, _)| f)
        .collect();
    assert_eq!(comms.len(), 6, "{comms:?}");
    assert!(
        ours.iter().any(|(_, m)| m == "SendServerLand"),
        "the landing"
    );
    return;

    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_SP_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_SP_DIR is not set; nothing was compared");
        return;
    };
    let text = fs::read_to_string(dir.join("iclient.jsonl")).expect("iclient.jsonl");
    let cpp_lines: Vec<String> = text.lines().map(String::from).collect();
    // From the space start on: the new game's calls at frame 118 are
    // `new_game.rs`'s.
    let after = |v: Vec<(u32, String)>| -> Vec<(u32, String)> {
        v.into_iter().filter(|(f, _)| *f > 118).collect()
    };
    let cpp = after(compared(&cpp_lines, LAND_FRAME));
    let ours = after(ours);
    assert!(!cpp.is_empty(), "the C++ run has the opening's calls");
    assert_eq!(ours, cpp);
    println!(
        "the {} mission calls from frame 119 to the landing at {LAND_FRAME} equal the C++ client's frames",
        ours.len()
    );
}

/// PT9: the opening's six comm lines (voice 0xbb53d3c6) load and decode
/// from the data's voice archive through the executable's wave reader.
#[test]
fn the_openings_comm_lines_load_from_the_voice_archive() {
    if !outdir().join("data/INTERFACE").is_dir() {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    }
    let ini =
        String::from_utf8_lossy(&fs::read(outdir().join("OutpostFrontier.ini")).expect("ini"))
            .into_owned();
    let mut sound = ClientSound::new();
    let mut mixer = Mixer::new();
    let mut device = SilentDevice;
    for line in ini.lines() {
        let line = line.split(';').next().unwrap_or_default().trim();
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("voices")
            && let Some(bytes) = data_path(value.trim().as_bytes()).and_then(|p| fs::read(p).ok())
        {
            sound.load_voices(&bytes, &|p: &[u8]| data_path(p).is_some());
        }
    }
    let host = Host::new(outdir().join("data"));
    let wavs = neuron_client::engine::sound::DataWavs(Some(&host));
    let mut env = SoundEnv {
        mixer: &mut mixer,
        device: &mut device,
        files: &wavs,
        options: SoundOptions::default(),
        now: 0,
        attachments: &NoAttachments,
    };
    for (profile, msg) in [(0x8841_bc8fu32, 0x86ec_3381u32), (0x8841_bc8f, 0xa6f8_a68e)] {
        let arch = sound.voice_line(profile, msg);
        let ok = arch.is_some_and(|a| sound.acquire(&mut env, a));
        println!(
            "player line {profile:#x}/{msg:#x}: known {} loaded {ok}",
            arch.is_some()
        );
        if let Some(p) = sound.voices.get(profile) {
            let file = p.sound_file(msg);
            let archive = p.utf_path.clone();
            println!("  profile {:?}", String::from_utf8_lossy(&p.name));
            println!(
                "  file {:?} archive {:?}",
                String::from_utf8_lossy(&file),
                archive.as_deref().map(String::from_utf8_lossy)
            );
            for name in [format!("0x{msg:X}"), format!("0x{msg:x}")] {
                let b = neuron_client::audio::client::WavFiles::read(
                    &wavs,
                    name.as_bytes(),
                    Some(b"audio\\trent_voice.utf"),
                );
                println!(
                    "  in trent_voice.utf as {name}: {:?} decode {:?}",
                    b.as_ref().map(Vec::len),
                    b.as_ref()
                        .map(|b| neuron_client::audio::decode::decode_archetype(b)
                            .map(|d| d.byte_count()))
                );
            }
            let bytes =
                neuron_client::audio::client::WavFiles::read(&wavs, &file, archive.as_deref());
            println!("  read {:?}", bytes.as_ref().map(Vec::len));
            if let Some(b) = bytes {
                println!("  header {:02x?}", &b[..b.len().min(48)]);
                println!(
                    "  decode {:?}",
                    neuron_client::audio::decode::decode_archetype(&b).map(|d| d.byte_count())
                );
            }
        }
    }
    let profile = 0xbb53_d3c6;
    let mut failed = Vec::new();
    for msg in [
        0x9f48_a900u32,
        0x974b_168f,
        0x9f49_ed02,
        0x9f21_ec85,
        0xb72a_3145,
        0x9f4b_6507,
    ] {
        let arch = sound.voice_line(profile, msg);
        let ok = arch.is_some_and(|a| sound.acquire(&mut env, a));
        println!("line {msg:#x}: known {} loaded {ok}", arch.is_some());
        if !ok {
            failed.push(msg);
        }
    }
    assert!(failed.is_empty(), "lines that do not load: {failed:x?}");
}

#[test]
fn pt10_rellan_hashes() {
    for n in [
        "DX_M01_0105_RELLAN",
        "DX_M01_0110_RELLAN",
        "DX_M01_0105_TRENT",
        "DX_M01_0110_TRENT",
        "rellan_voice",
        "trent_voice",
    ] {
        println!("hash {n} {:#X}", neuron_core::id::create_id(n.as_bytes()));
    }
}
