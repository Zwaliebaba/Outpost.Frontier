//! The asteroid billboards' rocks and the nebulae's clouds at system entry
//! over the original data (`outdir/`, decision O15; P5.8, D1421, D1724):
//! `StarSysLoadIni` makes, in the system file's order, a client field for
//! each `[Asteroids]` section (a field with `[AsteroidBillboards]` builds
//! its rocks, `BillboardEnsureRocks`: five `rand()` each) and a nebula for
//! each `[Nebula]` (each `[Clouds]` builds its puffs,
//! `LocalNebulaCloudsRebuildBits`: eleven `rand()` each with a lightning
//! duration: `random_inside_sphere`, `LocalNebulaCloudsFillPuff`, the
//! drift's `random_inside_sphere` and the lightning phase).
//!
//! - `he01s_rocks_and_clouds_draw_as_the_oracle_draws`: entering `he01`
//!   (the system `hud_target.txt` loads, run t1) draws runs of rock and
//!   cloud draws, in the same order and of the same lengths as the C++
//!   run's from its first billboard draw to its first light draw
//!   (`CliEquipLightInit`), and nothing else between them. A run without
//!   any fails.
//!
//! The run's details are the oracle job's: its `PerfOptions.ini` applies
//! the `Asteroids` and `Nebula` options at 0, so each field keeps a quarter
//! of its rocks and each cloud about half of its puffs.
//!
//! The port's side runs over `outdir/` alone and prints its runs;
//! `OUTPOST_CLIENT_ORACLE_ROOT` names the oracle job's output folder, and
//! without it the comparison is not made.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::environment::entry::EntryFields;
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

/// What a draw is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A billboard rock's.
    Rock,
    /// A cloud puff's.
    Cloud,
    /// Anything else.
    Other,
}

/// Consecutive draws of one kind, as (kind, count).
fn runs(kinds: impl IntoIterator<Item = Kind>) -> Vec<(Kind, usize)> {
    let mut out: Vec<(Kind, usize)> = Vec::new();
    for k in kinds {
        match out.last_mut() {
            Some((last, n)) if *last == k => *n += 1,
            _ => out.push((k, 1)),
        }
    }
    out
}

/// The C++ run's draws from its first billboard or cloud draw up to its
/// first light draw, by kind.
fn cpp_entry_runs(rand: &str) -> Vec<(Kind, usize)> {
    let mut kinds = Vec::new();
    for line in rand.lines() {
        let Some(f) = text(line, "fn") else { continue };
        if f.ends_with("CliEquipLightInit") || f == "FClientShipGameobj::FClientShipGameobj" {
            break;
        }
        let kind = if f.contains("Billboard") {
            Kind::Rock
        } else if f.contains("LocalNebulaClouds") || f.contains("random_inside_sphere") {
            Kind::Cloud
        } else {
            Kind::Other
        };
        if kind == Kind::Other && kinds.is_empty() {
            continue;
        }
        kinds.push(kind);
    }
    // Trailing draws of another kind (before the lights) are not the
    // fields'.
    while kinds.last() == Some(&Kind::Other) {
        kinds.pop();
    }
    runs(kinds)
}

#[test]
fn he01s_rocks_and_clouds_draw_as_the_oracle_draws() {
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
    // option is applied at its registry value, 0.
    let mut perf = PerfOptions::default();
    let applied = perf.load(
        Some(b"[PerfVersion]\nversion=5\nSkipMachineWarnings=TRUE\n".to_vec()),
        None,
    );
    assert!(applied.is_some(), "the oracle's file is current");
    let mut fields = EntryFields::default();
    fields.set_details(perf.applied(b"Asteroids"), perf.applied(b"Nebula"));
    assert_eq!((fields.asteroid_detail, fields.nebula_detail), (0.0, 0.0));
    log_draws(true);
    let file = game_app::star_system::enter_system(
        &mut world,
        &mut objects,
        &mut fields,
        create_id(b"he01"),
    );
    let draws = take_draws();
    log_draws(false);
    assert!(file.is_some(), "he01's file");
    // The lights' draws carry the system entry's place; the rocks' come
    // from the billboards and the clouds' from the clouds and the shared
    // sphere sampler.
    let first_light = draws
        .iter()
        .position(|d| d.at.file().ends_with("star_system.rs"))
        .unwrap_or(draws.len());
    let kinds = draws[..first_light].iter().map(|d| {
        let f = d.at.file();
        if f.ends_with("billboards.rs") {
            Kind::Rock
        } else if f.ends_with("clouds.rs") || f.ends_with("csys.rs") {
            Kind::Cloud
        } else {
            Kind::Other
        }
    });
    let port = runs(kinds);
    println!(
        "he01: {} fields, {} rocks; {} nebulae, {} puffs; runs here {port:?}",
        fields.fields.len(),
        fields.rock_count(),
        fields.nebulae.len(),
        fields.puff_count(),
    );
    // Pittsburgh's debris field has a band and an exclusion band about the
    // planet's zone (6000 by 10000, height 3000): `ftol(16000 pi / (1.15 *
    // 3000) + 0.5) * 2` = 30 points, its 12 parts, the height halved.
    let pittsburgh = fields
        .fields
        .iter()
        .find(|f| f.zone == create_id(b"Zone_he01_Pittsburgh_debris_001"))
        .expect("Pittsburgh's debris field");
    assert!(pittsburgh.band.is_some(), "its own band");
    let ex = pittsburgh
        .exclusion_bands
        .first()
        .expect("its exclusion band");
    assert_eq!(
        (ex.points.len(), ex.spokes.len(), ex.points[0].half_height),
        (30, 12, 1500.0)
    );
    assert!(
        pittsburgh.band_zone.is_some(),
        "the field's zone for the fraction"
    );
    let rock_draws: usize = port.iter().filter(|r| r.0 == Kind::Rock).map(|r| r.1).sum();
    assert_eq!(rock_draws, fields.rock_count() * 5, "five draws a rock");
    assert!(
        draws[first_light..]
            .iter()
            .all(|d| !d.at.file().ends_with("billboards.rs") && !d.at.file().ends_with("clouds.rs")),
        "the rocks and clouds draw before the solars' lights"
    );

    let Some(oracle) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("OUTPOST_CLIENT_ORACLE_ROOT is not set: the draws are not compared");
        return;
    };
    let rand =
        std::fs::read_to_string(oracle.join("t1").join("rand.jsonl")).expect("t1's rand.jsonl");
    let cpp = cpp_entry_runs(&rand);
    println!("he01: runs in the C++ run {cpp:?}");
    assert!(
        cpp.iter().any(|r| r.0 == Kind::Rock),
        "the C++ run draws for its billboards' rocks"
    );
    assert_eq!(port, cpp, "the rocks' and clouds' draws at system entry");
}
