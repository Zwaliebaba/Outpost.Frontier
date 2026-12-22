//! The single-player client's fuses over the original data (`outdir/`,
//! decision O15; work package P5.6): Freeport 7's destruction in the
//! opening ([`game_app::client_fuse`]).
//!
//! - `freeport_7s_fuses_draw_as_the_oracle_draws`: the C++ run bp1's
//!   twelve `SendServerBurnFuse` calls (`IClient` slot 87, all lit, on the
//!   base and its three domes) replayed at their frames on the base and
//!   domes of `fp7`, the fuses burning by the run's fixed frame time. Each
//!   frame's `rand()` draws of the fuses' `start_effect` actions are
//!   judged against the C++ run's `StartEffectAction::Trigger` draws in
//!   its `rand.jsonl`, frame by frame up to its last; a run without any
//!   fails.
//!
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the oracle job's output folder;
//! without it, or without the data, the test prints a notice.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::client_fuse::{ClientFuseDb, ClientFuses, FuseCx, FuseMessage};
use game_app::effect_arch::EffectArchDb;
use game_app::effect_spawn::SpawnOptions;
use game_app::objects::{ClientObject, ClientObjectKind, ClientObjects};
use game_app::space_effects::SpaceEffects;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, SolarSpawn, WorldConfig};
use game_sim::protocol::to_client::BurnFuse;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::rng::{CrtRand, log_draws, set_draw_frame, take_draws};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// The run's fixed frame time (`frame_seconds`, 1/30 s), as the client's
/// `float` dt.
const DT: f32 = 1.0 / 30.0;

/// bp1's objects: the base, then its three domes (`SendServerCreateSolar`
/// at frame 118).
const BASE: u32 = 3_084_734_092;
const DOMES: [u32; 3] = [2_362_931_848, 2_899_773_064, 2_362_905_224];

/// A number after `"key":` in a JSON line.
fn number(line: &str, key: &str) -> Option<u32> {
    let at = line.find(&format!("\"{key}\":"))? + key.len() + 3;
    let digits: String = line[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// A string after `"key":"`.
fn text<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let at = line.find(&format!("\"{key}\":\""))? + key.len() + 4;
    let end = line[at..].find('"')?;
    Some(&line[at..at + end])
}

fn word(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// `FServerBurnFuseInfo` from the log's bytes.
fn burn_fuse(hex: &str) -> BurnFuse {
    let b: Vec<u8> = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("hex"))
        .collect();
    BurnFuse {
        source_id: word(&b, 0),
        object_id: word(&b, 4),
        fuse_id: word(&b, 8),
        sub_obj_id: u16::from_le_bytes([b[12], b[13]]),
        at_t: f32::from_bits(word(&b, 16)),
        lifetime: f32::from_bits(word(&b, 20)),
        lit: b[24],
    }
}

#[test]
fn freeport_7s_fuses_draw_as_the_oracle_draws() {
    let Some(oracle) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("OUTPOST_CLIENT_ORACLE_ROOT is not set: the fuses are not compared");
        return;
    };
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let run = oracle.join("bp1");
    let iclient = std::fs::read_to_string(run.join("iclient.jsonl")).expect("bp1's iclient.jsonl");
    let rand = std::fs::read_to_string(run.join("rand.jsonl")).expect("bp1's rand.jsonl");
    let mut calls: BTreeMap<u32, Vec<BurnFuse>> = BTreeMap::new();
    for line in iclient.lines() {
        if text(line, "m") == Some("SendServerBurnFuse") {
            let frame = number(line, "frame").expect("frame");
            let info = burn_fuse(text(line, "Info").expect("Info"));
            calls.entry(frame).or_default().push(info);
        }
    }
    let mut cpp: BTreeMap<u32, usize> = BTreeMap::new();
    for line in rand.lines() {
        if text(line, "fn") == Some("StartEffectAction::Trigger") {
            *cpp.entry(number(line, "frame").expect("frame"))
                .or_default() += 1;
        }
    }
    assert_eq!(
        calls.values().map(Vec::len).sum::<usize>(),
        12,
        "bp1's burn calls"
    );
    let total: usize = cpp.values().sum();
    assert!(total > 0, "the C++ run draws for its fuses");

    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut strings = data.strings.clone();
    let effects_db = EffectArchDb::from_config(&source, &config, &|_| true, &mut strings);
    let fuse_db = ClientFuseDb::load_all(&source, &data.fuse_files);
    assert!(fuse_db.find(create_id(b"freeport7_main_fuse")).is_some());
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    world.load_system(system);
    let mut objects = ClientObjects::default();
    let mut keys = BTreeMap::new();
    let solars = [
        (BASE, &b"fp7base"[..], &b"freeport7"[..], Vector::ZERO),
        (
            DOMES[0],
            b"freeport7_space_dome1",
            b"freeport7_space_dome",
            Vector::new(518.0, 0.0, 0.0),
        ),
        (
            DOMES[1],
            b"freeport7_space_dome2",
            b"freeport7_space_dome",
            Vector::new(-518.0, 0.0, 0.0),
        ),
        (
            DOMES[2],
            b"freeport7_space_dome3",
            b"freeport7_space_dome",
            Vector::new(0.0, 0.0, 518.0),
        ),
    ];
    for (oracle_id, nickname, arch, at) in solars {
        let spawn = SolarSpawn {
            archetype: create_id(arch),
            nickname: create_id(nickname),
            position: at,
            orientation: Matrix::IDENTITY,
            destructible: true,
            ..SolarSpawn::default()
        };
        let h = world.spawn_solar(system, &spawn).expect("the solar");
        let id = world.get(h).expect("solar").simple.id;
        let key = objects.register(
            ClientObject {
                id,
                kind: ClientObjectKind::Solar,
                archetype: create_id(arch),
                handle: Some(h),
                remote_physics: false,
            },
            &world,
        );
        keys.insert(oracle_id, key);
        if oracle_id == BASE {
            let root = world.get(h).and_then(|o| o.engine.instance);
            assert!(
                world.find_hardpoint(root, b"HpFX12").is_some(),
                "the base's model has the fuses' `HpFX` hardpoints (not their `HpMount` ones)"
            );
        }
    }

    // The client updates, and burns, the solars its partition finds.
    objects.rebuild_spatial(&world);

    let mut effects = SpaceEffects::default();
    let mut fx = game_app::fx_host::no_fx();
    let mut rng = CrtRand::default();
    let mut fuses = ClientFuses::default();
    let mut flashes = game_app::camera_particles::CameraFlashes::default();
    let first = *calls.keys().next().expect("a call");
    let last = *cpp.keys().last().expect("a draw");
    let mut port: BTreeMap<u32, usize> = BTreeMap::new();
    log_draws(true);
    for frame in first..=last {
        set_draw_frame(frame);
        let mut cx = FuseCx {
            world: &mut world,
            objects: &objects,
            effects: &mut effects,
            db: &effects_db,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
            rng: &mut rng,
            flashes: &mut flashes,
            camera: None,
        };
        for info in calls.get(&frame).into_iter().flatten() {
            let key = keys[&info.object_id];
            fuses.receive(
                &fuse_db,
                &FuseMessage {
                    key,
                    info: info.clone(),
                },
                &mut cx,
            );
        }
        fuses.burn(DT, &mut cx);
        for d in take_draws() {
            assert!(d.at.file().ends_with("client_fuse.rs"), "{}", d.at);
            *port.entry(d.frame).or_default() += 1;
        }
    }
    log_draws(false);
    // The base's three `start_cam_particles` (`gf_whiteflash`) each start
    // the white flash; without a listener camera each starts opaque.
    assert_eq!(
        flashes.fades,
        [game_app::camera_particles::FlashFade::Out; 3],
        "Freeport 7's three white flashes"
    );
    let lists: usize = fuses.lists.values().map(Vec::len).sum();
    println!(
        "{} fuses on {} objects; {total} C++ draws over {} frames, {} here",
        lists,
        fuses.lists.len(),
        cpp.len(),
        port.values().sum::<usize>()
    );
    let differing: Vec<_> = cpp
        .keys()
        .chain(port.keys())
        .copied()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|f| cpp.get(f) != port.get(f))
        .map(|f| (f, cpp.get(&f).copied(), port.get(&f).copied()))
        .collect();
    assert!(
        differing.is_empty(),
        "frames whose fuse draws differ (frame, C++, port): {differing:?}"
    );
}

/// The opening's base and domes (M01A's `[MsnSolar]`s, created after the
/// system's load) in the order the client updates them, the partition's:
/// the first dome's removal moves the partition's last entry, the third
/// dome, into its place, ahead of the second. So C++ run bp1 starts the
/// third dome's `gf_piratestationexplode#1` before the second's in frame
/// 1462 (the scene records of dump `explosion-1470`, D1438); in link order
/// they took each other's random numbers.
#[test]
fn freeport_7s_domes_are_updated_in_the_partitions_order() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"RELAYSEVEN_system");
    world.load_system(system);
    let mut objects = ClientObjects::default();
    let register = |world: &World, objects: &mut ClientObjects, h| {
        let o = world.get(h).expect("the solar");
        let object = ClientObject {
            id: o.simple.id,
            kind: ClientObjectKind::Solar,
            archetype: o.archetype,
            handle: Some(h),
            remote_physics: false,
        };
        objects.register(object, world)
    };
    for h in world.load_system_solars(system) {
        register(&world, &mut objects, h);
    }
    objects.rebuild_spatial(&world);
    let keys: Vec<_> = [
        (&b"fp7base"[..], &b"freeport7"[..], 3600.0, -21000.0),
        (
            b"freeport7_space_dome1",
            b"freeport7_space_dome",
            4118.0,
            -21000.0,
        ),
        (
            b"freeport7_space_dome2",
            b"freeport7_space_dome",
            3080.0,
            -21000.0,
        ),
        (
            b"freeport7_space_dome3",
            b"freeport7_space_dome",
            3600.0,
            -20609.0,
        ),
    ]
    .into_iter()
    .map(|(nickname, arch, x, z)| {
        let spawn = SolarSpawn {
            archetype: create_id(arch),
            nickname: create_id(nickname),
            position: Vector::new(x, 1000.0, z),
            orientation: Matrix::IDENTITY,
            destructible: true,
            ..SolarSpawn::default()
        };
        let h = world.spawn_solar(system, &spawn).expect("the solar");
        register(&world, &mut objects, h)
    })
    .collect();
    // The opening's camera near the player's ship.
    objects.listener = Some(Vector::new(4495.0, 720.0, -21623.0));
    let order = |objects: &ClientObjects| -> Vec<usize> {
        objects
            .update_order()
            .into_iter()
            .filter_map(|k| keys.iter().position(|&x| x == k))
            .collect()
    };
    assert_eq!(order(&objects), [0, 1, 2, 3]);
    assert!(objects.unregister(keys[1]).is_some());
    assert_eq!(order(&objects), [0, 3, 2]);
}
