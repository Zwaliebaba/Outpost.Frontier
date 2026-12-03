//! The static solars' equipment lights at system entry over the original
//! data (`outdir/`, decision O15; P5.6, D1421): `StarSysLoadIni` makes each
//! `[Object]` solar and its equip-FX wrappers, and every active light's
//! `CliEquipLightInit` draws two `rand()` (the blink period's jitter, then
//! its phase).
//!
//! - `he01s_solar_lights_draw_as_the_oracle_draws`: entering `he01` (the
//!   system `hud_target.txt` loads, run t1) draws, for its solars' lights,
//!   as many values as the C++ run's `CliEquipLightInit` draws at system
//!   entry: the frame's draws before the player ship's constructor
//!   (`FClientShipGameobj::FClientShipGameobj`). A run without any fails.
//!
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the oracle job's output folder;
//! without it, or without the data, the test prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::environment::billboards::ClientAsteroids;
use game_app::objects::ClientObjects;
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

/// The C++ run's light draws at system entry: `CliEquipLightInit` draws
/// before the first `FClientShipGameobj` constructor's draw.
fn cpp_entry_light_draws(rand: &str) -> usize {
    let mut count = 0;
    for line in rand.lines() {
        match text(line, "fn") {
            Some("FClientShipGameobj::FClientShipGameobj") => break,
            Some(f) if f.ends_with("CliEquipLightInit") => count += 1,
            _ => {}
        }
    }
    count
}

#[test]
fn he01s_solar_lights_draw_as_the_oracle_draws() {
    let Some(oracle) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("OUTPOST_CLIENT_ORACLE_ROOT is not set: the lights are not compared");
        return;
    };
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let rand =
        std::fs::read_to_string(oracle.join("t1").join("rand.jsonl")).expect("t1's rand.jsonl");
    let cpp = cpp_entry_light_draws(&rand);
    assert!(cpp > 0, "the C++ run draws for its solars' lights");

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
    log_draws(true);
    let mut asteroids = ClientAsteroids::default();
    let file = game_app::star_system::enter_system(
        &mut world,
        &mut objects,
        &mut asteroids,
        create_id(b"he01"),
    );
    let draws = take_draws();
    log_draws(false);
    assert!(file.is_some(), "he01's file");
    // `activate_lights` tracks its caller: its draws carry the system
    // entry's place.
    let lights = draws
        .iter()
        .filter(|d| d.at.file().ends_with("star_system.rs"))
        .count();
    println!(
        "he01: {} solars, {lights} light draws here, {cpp} in the C++ run",
        objects.solar_count()
    );
    assert_eq!(lights, cpp, "the solars' light draws at system entry");
}
