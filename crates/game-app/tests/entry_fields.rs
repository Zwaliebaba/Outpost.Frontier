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

/// neb1's camera inside he01's Badlands asteroid fields (run 50426260583,
/// the C++ client's renderer trace at frame 500): the camera at
/// (-7460.0, 17.23, 63040.4), looking down -z with a horizontal half angle
/// of 35 degrees at 4:3, sits in both `Zone_he01_Badlands_Asteroids` and
/// `Zone_he01_Badlands_low_density_asteroids`. The first field excludes the
/// second's zone, so once its exclusion zones are sorted about the camera
/// every cube near it is excluded; `CliAsteroidDrawNearField` draws the
/// low-density field's cube mesh 20 times, at these view offsets and
/// material alphas, in this order (x, then y, then z).
#[test]
fn neb1s_badlands_cubes_are_the_cpp_clients() {
    use game_app::environment::cube_field::{WalkCamera, WalkField, walk};
    const CPP: [([i32; 3], f32); 20] = [
        ([-528, -195, -737], 0.972),
        ([-528, -195, -382], 1.0),
        ([-528, 161, -737], 0.972),
        ([-173, -550, -737], 0.972),
        ([-173, -195, -737], 0.972),
        ([-173, -195, -27], 1.0),
        ([-173, 161, -737], 0.972),
        ([-173, 161, -382], 1.0),
        ([-173, 161, -27], 1.0),
        ([182, -550, -737], 0.972),
        ([182, -195, -737], 0.972),
        ([182, -195, -27], 1.0),
        ([182, 161, -737], 0.972),
        ([182, 161, -382], 1.0),
        ([182, 161, -27], 1.0),
        ([537, -550, -737], 0.972),
        ([537, -195, -382], 1.0),
        ([537, 161, -737], 0.972),
        ([537, 161, -382], 1.0),
        ([537, 516, -737], 0.972),
    ];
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
    let mut fields = EntryFields::default();
    fields.set_details(Some(0.0), Some(0.0));
    let file = game_app::star_system::enter_system(
        &mut world,
        &mut objects,
        &mut fields,
        create_id(b"he01"),
    );
    assert!(file.is_some(), "he01's file");
    let aspect = 4.0_f32 / 3.0;
    let half_fov_y = (35.0_f64.to_radians().tan() / f64::from(aspect))
        .atan()
        .to_degrees() as f32;
    let camera = WalkCamera {
        orientation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        position: [-7460.0, 17.23, 63040.4],
        half_fov_y_deg: half_fov_y,
        aspect,
    };
    let observer = neuron_core::math::Vector::new(-7460.0, 17.23, 63040.4);
    let mut drawn = Vec::new();
    for zone in [
        b"Zone_he01_Badlands_Asteroids".as_slice(),
        b"Zone_he01_Badlands_low_density_asteroids".as_slice(),
    ] {
        let field = fields
            .fields
            .iter_mut()
            .find(|f| f.zone == create_id(zone))
            .expect("a Badlands field");
        if let Some(mgr) = field.exclusion.as_mut() {
            mgr.sort(observer);
        }
        let params = &field.file.field;
        let walk_field = WalkField {
            common: &field.common,
            zone: field.field_zone.as_ref().expect("its zone"),
            exclusion: field.exclusion.as_ref(),
            cube_size: params.cube_size,
            fill_dist: params.fill_dist,
            detail_scale: field.detail_scale,
            empty_cube_frequency: params.empty_cube_frequency,
            max_alpha: params.max_alpha,
        };
        let out = walk(&walk_field, &camera);
        println!(
            "{}: visited {}, drawn {}",
            String::from_utf8_lossy(zone),
            out.visited,
            out.cubes.len()
        );
        drawn.push(out.cubes);
    }
    assert!(
        drawn[0].is_empty(),
        "the large field is excluded about the camera"
    );
    let got: Vec<([i32; 3], f32)> = drawn[1]
        .iter()
        .map(|c| {
            let t = c.transform.translation;
            (
                [
                    (t.x - camera.position[0]).round() as i32,
                    (t.y - camera.position[1]).round() as i32,
                    (t.z - camera.position[2]).round() as i32,
                ],
                c.alpha,
            )
        })
        .collect();
    assert_eq!(got.len(), CPP.len(), "{got:?}");
    for ((o, a), (co, ca)) in got.iter().zip(CPP) {
        assert_eq!(*o, co, "{got:?}");
        assert!(
            (a - ca).abs() < 1e-3,
            "{o:?}: alpha {a} against the C++'s {ca}"
        );
    }
}

/// The low-density Badlands field's merged cube mesh (run 50426260583, the
/// C++ client's renderer trace at frame 500): `CliAsteroidMergeCubeMesh`
/// merges its three `[Cube]` rocks (badlands_medium2 and badlands_small1
/// twice) into one mesh of 282 vertices, drawn with a 128 x 128 texture.
#[test]
fn the_low_density_badlands_mesh_has_the_cpp_clients_vertices() {
    use neuron_client::engine::{Engine, EngineConfig};
    use neuron_client::render::ff::device::RecordingBackend;
    use neuron_client::window::DisplayMode;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut world = World::new(Arc::new(data), WorldConfig::default())
        .with_assets(Assets::new(root.join("data")));
    let mut objects = ClientObjects::default();
    let mut fields = EntryFields::default();
    fields.set_details(Some(0.0), Some(0.0));
    let _ = game_app::star_system::enter_system(
        &mut world,
        &mut objects,
        &mut fields,
        create_id(b"he01"),
    );
    let field = fields
        .fields
        .iter()
        .find(|f| f.zone == create_id(b"Zone_he01_Badlands_low_density_asteroids"))
        .expect("the low-density field");
    assert_eq!(field.cube_rocks.len(), 3, "its three rocks");
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut engine_config = EngineConfig::new(root.join("data"), mode);
    engine_config.engine_ini = std::fs::read(root.join("NeuronComponents.ini")).ok();
    engine_config.client_ini = std::fs::read(root.join("OutpostFrontier.ini")).ok();
    engine_config.audio_device = false;
    let mut engine: Engine<RecordingBackend> =
        Engine::new(engine_config, RecordingBackend::default()).expect("the engine");
    let id = engine
        .create_field_mesh(&field.cube_rocks, field.file.field.lod)
        .expect("the merged mesh");
    let mesh = engine.field_mesh(id).expect("kept");
    println!(
        "low density: {} vertices, {} indices, primitive {}, material {:?}",
        mesh.vertex_count,
        mesh.indices.len(),
        mesh.primitive,
        mesh.material
    );
    assert_eq!(mesh.vertex_count, 282, "the C++ client's vertex count");
    assert!(mesh.material.is_some(), "face group 0's material");
}

/// The low-density Badlands field's dynamic asteroids (run 50426260583,
/// the C++ client's renderer trace at frame 500): `CliDynamicAsteroidDraw`
/// draws each rock with the manager's mesh, `dasteroid_badlands_small1`'s
/// at level 0, 93 vertices and 120 indices.
#[test]
fn the_badlands_dynamic_rock_mesh_has_the_cpp_clients_vertices() {
    use neuron_client::engine::{Engine, EngineConfig};
    use neuron_client::render::ff::device::RecordingBackend;
    use neuron_client::window::DisplayMode;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let mut world = World::new(Arc::new(data), WorldConfig::default())
        .with_assets(Assets::new(root.join("data")));
    let mut objects = ClientObjects::default();
    let mut fields = EntryFields::default();
    fields.set_details(Some(0.0), Some(0.0));
    let _ = game_app::star_system::enter_system(
        &mut world,
        &mut objects,
        &mut fields,
        create_id(b"he01"),
    );
    let field = fields
        .fields
        .iter()
        .find(|f| f.zone == create_id(b"Zone_he01_Badlands_low_density_asteroids"))
        .expect("the low-density field");
    let model = field
        .dynamic
        .first()
        .and_then(|m| m.model.clone())
        .expect("its dynamic asteroids' model");
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut engine_config = EngineConfig::new(root.join("data"), mode);
    engine_config.engine_ini = std::fs::read(root.join("NeuronComponents.ini")).ok();
    engine_config.client_ini = std::fs::read(root.join("OutpostFrontier.ini")).ok();
    engine_config.audio_device = false;
    let mut engine: Engine<RecordingBackend> =
        Engine::new(engine_config, RecordingBackend::default()).expect("the engine");
    let id = engine
        .create_field_mesh(std::slice::from_ref(&model), 0)
        .expect("the rock mesh");
    let mesh = engine.field_mesh(id).expect("kept");
    println!(
        "dynamic rock: {} vertices, {} indices",
        mesh.vertex_count,
        mesh.indices.len()
    );
    assert_eq!(
        (mesh.vertex_count, mesh.indices.len()),
        (93, 120),
        "the C++ client's counts"
    );
}
