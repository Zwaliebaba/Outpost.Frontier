//! The asteroid billboards' rocks at system entry over the original data
//! (`outdir/`, decision O15; P5.8, D1421, D1724): `StarSysLoadIni` makes a
//! client field for each `[Asteroids]` section, and a field with
//! `[AsteroidBillboards]` builds its rocks (`BillboardEnsureRocks`), five
//! `rand()` each: the size, then four flips (`BillboardRandomBool`).
//!
//! - `he01s_billboard_rocks_draw_as_the_oracle_draws`: entering `he01` (the
//!   system `hud_target.txt` loads, run t1) draws, for its fields' rocks, as
//!   many values as the C++ run's billboard functions draw before the
//!   player ship's constructor (`FClientShipGameobj::FClientShipGameobj`),
//!   and all of them before the solars' lights (`CliEquipLightInit`), on
//!   both sides. A run without any fails.
//!
//! The run's detail is the oracle job's: its `PerfOptions.ini` applies the
//! `Asteroids` option at 0, so each field keeps a quarter of its rocks.
//!
//! The port's side runs over `outdir/` alone and prints its counts;
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the oracle job's output folder, and
//! without it the comparison is not made.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::environment::billboards::ClientAsteroids;
use game_app::objects::ClientObjects;
use game_app::perf_options::PerfOptions;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, WorldConfig};
use neuron_core::id::create_id;
use neuron_core::rng::{log_draws, take_draws};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A string after `"key":"`.
fn text<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let at = line.find(&format!("\"{key}\":\""))? + key.len() + 4;
    let end = line[at..].find('"')?;
    Some(&line[at..at + end])
}

/// The C++ run's system-entry draws before the first `FClientShipGameobj`
/// constructor's: the billboards' draws, and how many of them come after
/// the first light's.
fn cpp_entry_rock_draws(rand: &str) -> (usize, usize) {
    let (mut rocks, mut after_lights, mut lights) = (0, 0, false);
    for line in rand.lines() {
        match text(line, "fn") {
            Some("FClientShipGameobj::FClientShipGameobj") => break,
            Some(f) if f.ends_with("CliEquipLightInit") => lights = true,
            Some(f) if f.contains("Billboard") => {
                rocks += 1;
                if lights {
                    after_lights += 1;
                }
            }
            _ => {}
        }
    }
    (rocks, after_lights)
}

#[test]
fn he01s_billboard_rocks_draw_as_the_oracle_draws() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        client_hand_over: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let mut objects = ClientObjects::default();
    // The oracle job's `PerfOptions.ini` (version 5, no options): every
    // option is applied at its registry value, the `Asteroids` detail 0
    // included (`CliAsteroidApplyGlobalDetail`).
    let mut perf = PerfOptions::default();
    let applied = perf.load(
        Some(b"[PerfVersion]\nversion=5\nSkipMachineWarnings=TRUE\n".to_vec()),
        None,
    );
    assert!(applied.is_some(), "the oracle's file is current");
    let mut asteroids = ClientAsteroids::default();
    asteroids.set_detail_from_option(perf.applied(b"Asteroids"));
    assert_eq!(asteroids.detail, 0.0);
    log_draws(true);
    let file = game_app::star_system::enter_system(
        &mut world,
        &mut objects,
        &mut asteroids,
        create_id(b"he01"),
    );
    let draws = take_draws();
    log_draws(false);
    assert!(file.is_some(), "he01's file");
    let rocks: Vec<usize> = draws
        .iter()
        .enumerate()
        .filter(|(_, d)| d.at.file().ends_with("billboards.rs"))
        .map(|(i, _)| i)
        .collect();
    let first_light = draws
        .iter()
        .position(|d| d.at.file().ends_with("star_system.rs"));
    let with_billboards = asteroids
        .fields
        .iter()
        .filter(|f| f.billboards.is_some())
        .count();
    println!(
        "he01: {} fields ({with_billboards} with billboards), {} rocks, {} rock draws here",
        asteroids.fields.len(),
        asteroids.rock_count(),
        rocks.len()
    );
    assert_eq!(rocks.len(), asteroids.rock_count() * 5, "five draws a rock");
    if let (Some(&last), Some(light)) = (rocks.last(), first_light) {
        assert!(last < light, "the rocks draw before the solars' lights");
    }

    let Some(oracle) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("OUTPOST_CLIENT_ORACLE_ROOT is not set: the rocks are not compared");
        return;
    };
    let rand =
        std::fs::read_to_string(oracle.join("t1").join("rand.jsonl")).expect("t1's rand.jsonl");
    let (cpp, cpp_after_lights) = cpp_entry_rock_draws(&rand);
    println!("he01: {cpp} rock draws in the C++ run");
    assert!(cpp > 0, "the C++ run draws for its billboards' rocks");
    assert_eq!(cpp_after_lights, 0, "the C++ rocks draw before the lights");
    assert_eq!(
        rocks.len(),
        cpp,
        "the billboards' rock draws at system entry"
    );
}
