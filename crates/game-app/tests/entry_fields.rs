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
//! - `the_first_cubes_take_the_clients_empty_cube_frequency` (PT122).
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

/// PT216: he01's sun (at the origin) from around Pittsburgh's debris field,
/// an ellipsoid about (47675, 0, -63380). `StarZoneOcclusionFactor` asks
/// `ZONE::Intersect` of the field's zone alone: the sun is hidden from
/// beyond the field, from within it, and from the planet, whose zone the
/// field excludes; not above the sun, where no field is.
#[test]
fn an_asteroid_field_hides_the_sun() {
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
    let system = create_id(b"he01");
    game_app::star_system::enter_system(&mut world, &mut objects, &mut fields, system)
        .expect("he01's file");
    let hidden = |fields: &EntryFields, x: f32, y: f32, z: f32| {
        let camera = neuron_core::math::Vector::new(x, y, z);
        let sun = neuron_core::math::Vector::ZERO;
        game_app::space_state::zone_hides_sun(&world, &[], fields, camera, sun)
    };
    assert!(
        hidden(&fields, 95350.0, 0.0, -126_760.0),
        "beyond the field"
    );
    assert!(hidden(&fields, 47675.0, 0.0, -63380.0), "within the field");
    let planet = create_id(b"Zone_he01_005_Planet_he01_02");
    let planet = world.data().universe.zones[&planet].pos;
    let excluded = (planet.x, planet.y, planet.z);
    assert_eq!(excluded, (54080.0, 0.0, -74878.0), "the excluded zone");
    assert!(
        hidden(&fields, planet.x, planet.y, planet.z),
        "at the planet, which the field excludes"
    );
    assert!(!hidden(&fields, 0.0, 20000.0, 0.0), "above the sun");
    fields.fields.clear();
    assert!(!hidden(&fields, 95350.0, 0.0, -126_760.0), "without fields");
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
            extended: None,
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

/// The `Nebula` and `Asteroids` options applied while in space
/// (`NebulaApplyGlobalDetail`, `CliAsteroidApplyGlobalDetail`; D1724): in
/// he01, entered at detail 0, both moved to 1 raise the camera's cut and
/// make the nebulae's clouds and anchors, then the fields' rocks, again
/// from the shared `rand`, leaving what an entry at detail 1 leaves; the
/// same values again draw nothing; and a nebula detail below 0.05 leaves
/// no anchor and keeps the base alpha.
#[test]
fn the_moved_detail_options_rebuild_the_fields_and_the_clouds() {
    use game_app::environment::clouds::NebulaClouds;
    use game_app::environment::fields::system_nebulae;
    use game_app::receiver::{ClientLink, ClientReceiver};
    use game_app::space_state::{SpaceApp, apply_field_details, entry_exteriors};
    use neuron_core::rng::CrtRand;

    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let data = Arc::new(data);
    let system = create_id(b"he01");
    let enter = |detail: f32| {
        let wc = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world =
            World::new(Arc::clone(&data), wc).with_assets(Assets::new(root.join("data")));
        let mut objects = ClientObjects::default();
        let mut fields = EntryFields::default();
        fields.set_details(Some(detail), Some(detail));
        let file =
            game_app::star_system::enter_system(&mut world, &mut objects, &mut fields, system);
        (world, fields, file.expect("he01's file"))
    };
    let (mut world, mut fields, file) = enter(0.0);
    let (_, full, _) = enter(1.0);
    let low = (fields.rock_count(), fields.puff_count());
    // Each field's own common field, which says whether the camera is near,
    // has the fill the shared world's has (PT241).
    let own = |fields: &EntryFields| {
        let common = |f: &game_app::environment::billboards::ClientAsteroidField| {
            let c = &f.common.field;
            (f.zone, c.fill_dist, c.empty_freq)
        };
        fields.fields.iter().map(common).collect::<Vec<_>>()
    };
    assert!(!fields.common_fills().is_empty());
    assert_eq!(own(&fields), fields.common_fills());
    assert_eq!(own(&full), full.common_fills());

    let (client, _server) = neuron_core::net::transport::loopback();
    let mut link = ClientLink::new(client, ClientReceiver::new(true));
    let surface = neuron_client::ui::widescreen::Surface::new(640, 480);
    let mut app = SpaceApp::new(surface, system);
    let _ = app.cameras.switch_mode(b"third_person");
    app.cameras.active_camera_mut().expect("a camera").cut = false;
    app.entry_exteriors = entry_exteriors(&fields);
    link.receiver.objects.rand = CrtRand::with_seed(77);

    log_draws(true);
    let _ = take_draws();
    apply_field_details(
        &mut app,
        &mut link,
        Some(&mut world),
        &mut fields,
        Some(1.0),
        Some(1.0),
        Some(0.25),
    );
    let drawn = take_draws();
    assert!(app.cameras.active_camera().expect("a camera").cut);
    assert_eq!((fields.asteroid_detail, fields.nebula_detail), (1.0, 1.0));
    // The rings a jump loads next read the textures' option (PT240).
    assert_eq!(fields.texture_detail, 0.25);
    assert!(fields.rock_count() > low.0 && fields.puff_count() > low.1);
    // The nebulae's draws come before the rocks' five each.
    let first_rock = drawn
        .iter()
        .position(|d| d.at.file().ends_with("billboards.rs"))
        .expect("the rocks' draws");
    assert_eq!(drawn.len() - first_rock, fields.rock_count() * 5);

    // Each nebula's clouds, then its anchors, in the system's order.
    let mut rand = CrtRand::with_seed(77);
    for (n, f) in fields.nebulae.iter().zip(&full.nebulae) {
        for c in &n.clouds {
            assert_eq!(*c, NebulaClouds::build(c.params.clone(), 1.0, &mut rand));
        }
        let mut exterior = n.exterior.clone();
        let anchors = exterior.rebuild_anchors(1.0, &mut rand);
        assert_eq!(anchors.len(), n.anchors.len());
        assert_eq!(n.anchors.len(), f.anchors.len());
        assert_eq!(n.base_alpha.to_bits(), f.base_alpha.to_bits());
    }
    assert_eq!(
        app.entry_exteriors,
        entry_exteriors(&fields),
        "the space state takes the rebuilt ones"
    );
    assert_eq!(own(&fields), own(&full), "the fill moves with the detail");
    for (a, b) in fields.fields.iter().zip(&full.fields) {
        assert_eq!(a.detail_scale.to_bits(), b.detail_scale.to_bits());
        assert_eq!(a.exclusion, b.exclusion);
        assert_eq!(a.billboards.is_some(), b.billboards.is_some());
        if let (Some(a), Some(b)) = (&a.billboards, &b.billboards) {
            assert_eq!((a.quality, a.start), (b.quality, b.start));
            assert_eq!(a.fade_planes, b.fade_planes);
            assert_eq!(a.rocks.len(), b.rocks.len());
        }
        for (a, b) in a.dynamic.iter().zip(&b.dynamic) {
            assert_eq!(a.slots.as_ref().map(Vec::len), Some(b.slot_count()));
        }
    }

    // The same values: no apply (the draws expected above are dropped).
    let _ = take_draws();
    app.cameras.active_camera_mut().expect("a camera").cut = false;
    apply_field_details(
        &mut app,
        &mut link,
        Some(&mut world),
        &mut fields,
        Some(1.0),
        Some(1.0),
        None,
    );
    assert!(take_draws().is_empty());
    assert!(!app.cameras.active_camera().expect("a camera").cut);

    // Once the space state has its nebulae, those are rebuilt.
    let mut nebulae = system_nebulae(
        &world.data().universe,
        &file,
        &source,
        &mut game_sim::data::Reports::default(),
    );
    for (n, (zone, exterior, _, clouds)) in nebulae.iter_mut().zip(&app.entry_exteriors) {
        assert_eq!(n.zone.nickname, *zone);
        n.exterior = Some(exterior.clone());
        n.clouds.clone_from(clouds);
    }
    app.nebulae = Some(nebulae);
    apply_field_details(
        &mut app,
        &mut link,
        None,
        &mut fields,
        None,
        Some(0.0),
        None,
    );
    let drawn = take_draws();
    log_draws(false);
    assert!(
        drawn
            .iter()
            .all(|d| !d.at.file().ends_with("billboards.rs")),
        "the Asteroids option did not move"
    );
    let nebulae = app.nebulae.as_ref().expect("the nebulae");
    let puffs: usize = nebulae
        .iter()
        .flat_map(|n| &n.clouds)
        .map(|c| c.puffs.len())
        .sum();
    assert_eq!(puffs, low.1);
    for (n, f) in nebulae.iter().zip(&full.nebulae) {
        let x = n.exterior.as_ref().expect("its exterior");
        assert!(x.anchors.is_empty(), "none below 0.05");
        assert_eq!(x.base_alpha.to_bits(), f.base_alpha.to_bits(), "kept");
    }
}

/// The player's place in the oracle's run rg2 (client-oracle.yml,
/// `SpaceSave`): in the planet Aso's ring, midway between its edges.
const RG2: [f32; 3] = [-38204.0, -2958.0, -37071.0];

/// D1730: entering or03 makes the planet Aso's ring from its solar's
/// `ring` line, which the space draw queues among the models, in both
/// buckets from the oracle's run rg1; within a nebula's core or with the
/// effects off nothing is queued, and entering another system drops the
/// ring. Its dust's 40 puffs are all made, whatever the `Nebula` option's
/// detail, and show with the camera in the ring (run rg2), outside every
/// nebula.
#[test]
fn a_ringed_planets_system_makes_its_ring_at_entry() {
    use game_app::space_state::{SpaceApp, regen_ring_dust, ring_dust, ring_pieces};
    use neuron_client::engine::{Engine, EngineConfig, ModelPass};
    use neuron_client::render::ff::device::RecordingBackend;
    use neuron_client::window::DisplayMode;
    use neuron_core::math::Vector;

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
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let mut objects = ClientObjects::default();
    let mut fields = EntryFields::default();
    fields.set_details(Some(0.0), Some(0.0));
    let system = create_id(b"or03");
    let _ = game_app::star_system::enter_system(&mut world, &mut objects, &mut fields, system);
    let puffs = |fields: &EntryFields| fields.rings[0].clouds[0].puffs.len();
    assert_eq!((fields.rings[0].clouds.len(), puffs(&fields)), (1, 40));
    let zones: Vec<u32> = fields.rings.iter().map(|r| r.zone).collect();
    assert_eq!(zones, [create_id(b"Zone_or03_Aso_ring")]);

    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut engine_config = EngineConfig::new(root.join("data"), mode);
    engine_config.engine_ini = std::fs::read(root.join("NeuronComponents.ini")).ok();
    engine_config.client_ini = std::fs::read(root.join("OutpostFrontier.ini")).ok();
    engine_config.audio_device = false;
    let mut engine: Engine<RecordingBackend> =
        Engine::new(engine_config, RecordingBackend::default()).expect("the engine");
    let surface = neuron_client::ui::widescreen::Surface::new(640, 480);
    let mut app = SpaceApp::new(surface, system);
    let _ = app.cameras.switch_mode(b"third_person");
    let camera = app.cameras.active_camera_mut().expect("a camera");
    camera.camera.world_pos = Vector::new(-37257.0, 2000.0, -30576.0);
    ring_pieces(&mut app, &mut fields, &mut engine);
    let of = |app: &SpaceApp, pass| {
        let pieces = &app.effects.ring_pieces;
        pieces.iter().filter(|q| q.pass == pass).count()
    };
    let counts = (of(&app, ModelPass::Near), of(&app, ModelPass::Far));
    println!("near and far pieces: {counts:?}");
    assert!(counts.0 > 0 && counts.1 > 0, "{counts:?}");
    let detailed = |q: &neuron_client::engine::QueuedPanels| q.strip.detail.is_some();
    assert!(app.effects.ring_pieces.iter().all(detailed));

    app.fields.enclosure = 2;
    ring_pieces(&mut app, &mut fields, &mut engine);
    assert!(app.effects.ring_pieces.is_empty(), "in a nebula's core");
    app.fields.enclosure = 0;
    app.asteroid_options.effects = false;
    ring_pieces(&mut app, &mut fields, &mut engine);
    assert!(app.effects.ring_pieces.is_empty(), "without effects");

    ring_dust(&mut app, &mut fields, &mut engine);
    assert!(app.effects.ring_dust.is_empty(), "above the ring");
    let camera = app.cameras.active_camera_mut().expect("a camera");
    let at = Vector::new(RG2[0], RG2[1], RG2[2]);
    camera.camera.world_pos = at;
    camera.cut = true;
    let transform = neuron_core::math::Transform {
        rotation: camera.camera.world,
        translation: at,
    };
    let rand = &mut objects.rand;
    fields.rings[0].update(&transform, 0.03, rand);
    assert_eq!(fields.rings[0].visibility, 1.0, "in the ring");
    let before = rand.clone();
    app.fields.enclosure = 1;
    regen_ring_dust(&app, &mut fields, rand);
    ring_dust(&mut app, &mut fields, &mut engine);
    assert!(app.effects.ring_dust.is_empty(), "in a nebula");
    assert_eq!(*rand, before);
    app.fields.enclosure = 0;
    regen_ring_dust(&app, &mut fields, rand);
    assert_ne!(*rand, before, "the cut places the dust afresh");
    ring_dust(&mut app, &mut fields, &mut engine);
    println!("{} puffs shown", app.effects.ring_dust.len());
    assert!(!app.effects.ring_dust.is_empty());

    let he01 = create_id(b"he01");
    let _ = game_app::star_system::enter_system(&mut world, &mut objects, &mut fields, he01);
    assert!(fields.rings.is_empty(), "he01 has none");
}

/// D1730: or03's entry draws from the shared `rand` as the C++ client's
/// run rg2 (at the owner's options): the fields' rocks and the nebula's
/// clouds, then the solars' lights in the file's order, and among them the
/// planet Aso's ring's dust, after that solar's own lights. Compared up to
/// the dust's last draw.
#[test]
fn or03s_ring_dust_draws_as_the_oracle_draws() {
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
    fields.set_details(Some(1.0), Some(1.0));
    log_draws(true);
    let _ = take_draws();
    let _ = game_app::star_system::enter_system(
        &mut world,
        &mut objects,
        &mut fields,
        create_id(b"or03"),
    );
    let draws = take_draws();
    log_draws(false);
    // Up to the last cloud draw, which is the ring's.
    let to_the_dust = |kinds: Vec<Kind>| {
        let first = kinds.iter().position(|k| *k != Kind::Other).unwrap_or(0);
        let last = kinds.iter().rposition(|k| *k == Kind::Cloud);
        runs(kinds[first..last.map_or(first, |l| l + 1)].iter().copied())
    };
    let port = to_the_dust(
        draws
            .iter()
            .map(|d| {
                let f = d.at.file();
                if f.ends_with("billboards.rs") {
                    Kind::Rock
                } else if f.ends_with("clouds.rs") || f.ends_with("csys.rs") {
                    Kind::Cloud
                } else {
                    Kind::Other
                }
            })
            .collect(),
    );
    println!("or03: runs here {port:?}");
    assert_eq!(
        port.last(),
        Some(&(Kind::Cloud, 40 * 10)),
        "the dust: ten draws a puff, no lightning"
    );

    let Some(oracle) = std::env::var_os("OUTPOST_CLIENT_ORACLE_ROOT").map(PathBuf::from) else {
        println!("OUTPOST_CLIENT_ORACLE_ROOT is not set: the draws are not compared");
        return;
    };
    let rand = std::fs::read_to_string(oracle.join("rg2").join("rand.jsonl"));
    let rand = rand.expect("run rg2's rand.jsonl");
    let cpp = to_the_dust(
        rand.lines()
            .filter_map(|line| text(line, "fn"))
            .take_while(|f| *f != "FClientShipGameobj::FClientShipGameobj")
            .map(|f| {
                if f.contains("Billboard") {
                    Kind::Rock
                } else if f.contains("LocalNebulaClouds") || f.contains("random_inside_sphere") {
                    Kind::Cloud
                } else {
                    Kind::Other
                }
            })
            .collect(),
    );
    println!("or03: runs in the C++ run {cpp:?}");
    assert_eq!(port, cpp, "the draws at system entry");
}

/// PT122: in single player the fields the server walks are the client's
/// (`SrvAsteroid_MapSystem`), so the cubes made about the ships in the first
/// step already leave some empty at the client's float frequency. In `fc06`
/// a ship near the place of run neb4's ship 12 looks along the cube at
/// (-12200, -200, 11800), which is empty at the Reppu field's 0.3: its rock,
/// which the server's truncated 0 would place, is not there.
#[test]
fn the_first_cubes_take_the_clients_empty_cube_frequency() {
    use game_sim::object::world::ShipSpawn;
    use neuron_core::math::{Matrix, Vector};

    const EMPTY_CUBES_ROCK: u32 = 0x9060_214d;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let data = Arc::new(data);
    let system = create_id(b"fc06");
    // Whether that rock is there, and how many rocks are.
    let rocks = |client: bool| {
        let wc = WorldConfig {
            single_player: true,
            ..WorldConfig::default()
        };
        let mut world =
            World::new(Arc::clone(&data), wc).with_assets(Assets::new(root.join("data")));
        if client {
            let mut objects = ClientObjects::default();
            let mut fields = EntryFields::default();
            let _ =
                game_app::star_system::enter_system(&mut world, &mut objects, &mut fields, system);
        }
        // The server's load after it keeps the client's fields.
        world.load_asteroid_fields(system);
        let spawn = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            Vector::new(-12380.0, -86.0, 12328.0),
            Matrix::IDENTITY,
        );
        world.spawn_ship(system, &spawn).expect("the ship");
        world.step(system, 1.0 / 30.0);
        let field_rocks: usize = world
            .asteroid_fields(system)
            .iter()
            .flat_map(|f| f.cubes.values())
            .map(|c| c.rocks.len())
            .sum();
        (
            world.find_field_rock(EMPTY_CUBES_ROCK).is_some(),
            field_rocks,
        )
    };
    let (server, client) = (rocks(false), rocks(true));
    println!("the server's own load: {server:?}, the client's fields: {client:?}");
    assert!(server.0, "the cube holds rocks at frequency 0");
    assert!(!client.0, "the cube is empty at the client's");
    assert!(client.1 > 0 && client.1 < server.1);
}

/// PT125: after a jump the new system's asteroid bands are baked in the
/// jump tunnel, with the tunnel's light. The C++ client's run jg1 (run
/// 51236108699) jumps from he01 to he03; its `band` records at the arrival
/// name one light more than the system's, first in each bake: direction
/// (0.0539636, -0.696142, 0.715873), colour (167, 167, 209). The four
/// fields' bands of he03 baked with that light have the C++'s two sides.
///
/// The first update counts, the second bakes; the bake stays when the light
/// goes.
#[test]
fn he03s_bands_keep_the_jump_tunnels_light() {
    use game_app::space_state::{SpaceApp, update_bands};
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
    let mut fields = EntryFields::default();
    let system = create_id(b"he03");
    let _ = game_app::star_system::enter_system(
        &mut world,
        &mut ClientObjects::default(),
        &mut fields,
        system,
    );
    let path = game_app::star_system::system_file_path(&world, system).expect("he03's path");
    let file = game_app::star_system::StarSystemFile::load(&source, &path).expect("he03's file");
    let mut app = SpaceApp::new(neuron_client::ui::widescreen::Surface::new(640, 480), 1);
    let _ = app.cameras.switch_mode(b"third_person");
    let igraph = std::fs::read(root.join("data/igraph.ini")).expect("igraph.ini");
    assert!(app.scene.graphs.load(b"igraph.ini", igraph) > 0);
    app.scene.set_system(Some(&file), &path);
    app.scene.lights.game = vec![game_app::scene_lights::tunnel_light(
        [0.053_963_6, -0.696_142, 0.715_873],
        [167, 167, 209],
        [6266.9, -193.5, 85650.0],
    )];
    app.scene.lights.rebuild_grid();

    let baked = |fields: &EntryFields| -> Vec<bool> {
        fields
            .fields
            .iter()
            .filter_map(|f| f.band.as_ref().map(|b| b.baked))
            .collect()
    };
    update_bands(&mut app, &mut fields, 0.0);
    assert_eq!(baked(&fields), [false; 4]);
    update_bands(&mut app, &mut fields, 0.0);
    assert_eq!(baked(&fields), [true; 4]);
    // Out of the tunnel the light is gone; the bands keep it.
    app.scene.lights.game.clear();
    app.scene.lights.rebuild_grid();
    update_bands(&mut app, &mut fields, 0.0);

    let cpp: [(u32, [f32; 3], [f32; 3]); 4] = [
        (
            0xafc1_a547,
            [0.204_537, 0.215_302, 0.419_839],
            [1.0, 1.0, 0.964_108],
        ),
        (
            0x9937_e8c7,
            [0.493_879, 0.4043, 0.470_626],
            [1.0, 0.893_095, 0.840_08],
        ),
        (
            0xb0e5_73c7,
            [0.874_559, 0.645_262, 0.478_556],
            [0.934_125, 0.873_362, 0.966_309],
        ),
        (
            0x9128_b144,
            [0.659_401, 0.507_193, 0.445_873],
            [1.0, 0.954_449, 0.999_101],
        ),
    ];
    for (zone, a, b) in cpp {
        let field = fields.fields.iter().find(|f| f.zone == zone).expect("zone");
        let point = field.band.as_ref().expect("its band").points[0];
        println!("{zone:x}: {:?} {:?}", point.side_a, point.side_b);
        for (got, want) in point
            .side_a
            .iter()
            .chain(&point.side_b)
            .zip(a.iter().chain(&b))
        {
            assert!((got - want).abs() < 2e-5, "{zone:x}: {got} for {want}");
        }
    }
}

/// PT130: a client on a remote server has a world of its own. A system it
/// leaves goes from there, so that a return makes the system's solars once;
/// in single player the world is the server's and keeps them.
#[test]
fn a_left_system_goes_from_a_remote_clients_world() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let data = Arc::new(data);
    let system = create_id(b"he01");
    for single_player in [false, true] {
        let wc = WorldConfig {
            single_player,
            server_physics: false,
            ..WorldConfig::default()
        };
        let mut world =
            World::new(Arc::clone(&data), wc).with_assets(Assets::new(root.join("data")));
        let mut solars = 0;
        for _ in 0..2 {
            let mut objects = ClientObjects::default();
            let mut fields = EntryFields::default();
            let _ =
                game_app::star_system::enter_system(&mut world, &mut objects, &mut fields, system);
            solars = objects.solar_count();
            game_app::star_system::leave_own_system(&mut world, system, None);
        }
        assert!(solars > 100, "he01's solars: {solars}");
        assert_eq!(world.system_loaded(system), single_player);
        if !single_player {
            let _ = game_app::star_system::enter_system(
                &mut world,
                &mut ClientObjects::default(),
                &mut EntryFields::default(),
                system,
            );
            assert_eq!(world.unload_system(system), solars, "made once");
        }
    }
}

/// PT293: a jump to another place of the same system in single player. The
/// client's leave takes the system's solars, its entry makes them once more,
/// and the server's unload after that takes the ships only.
#[test]
fn a_system_entered_anew_keeps_what_the_client_made() {
    use game_sim::object::ObjectKind;
    use game_sim::object::world::ShipSpawn;
    use neuron_core::math::{Matrix, Vector};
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
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    let count = |w: &World, kind| {
        let all = w.objects_in(system).into_iter();
        all.filter(|&h| w.get(h).is_some_and(|o| o.kind == kind))
            .count()
    };
    let enter = |w: &mut World| {
        let mut objects = ClientObjects::default();
        let mut fields = EntryFields::default();
        let _ = game_app::star_system::enter_system(w, &mut objects, &mut fields, system);
        objects.solar_count()
    };
    let solars = enter(&mut world);
    let mut spawn = |z| {
        let spawn = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            Vector::new(35329.0, 0.0, z),
            Matrix::IDENTITY,
        );
        world.spawn_ship(system, &spawn).expect("a ship")
    };
    let (players, others) = (spawn(75783.0), spawn(74783.0));
    let hole = create_id(b"he01b_to_he01a_hole");
    let first = world.find(hole).expect("the hole");

    assert!(world.leave_system(players).is_some());
    game_app::star_system::leave_own_system(&mut world, system, Some(system));
    assert_eq!(count(&world, ObjectKind::Solar), 0);
    assert!(
        world.get(others).is_some(),
        "the server's, until its unload"
    );
    assert_eq!(enter(&mut world), solars);
    assert_eq!(world.unload_system_entered_anew(system), 1);
    assert!(world.get(others).is_none());
    assert_eq!(count(&world, ObjectKind::Solar), solars, "made once");
    let second = world.find(hole).expect("the hole again");
    assert_ne!(first, second);
    assert!(world.system_loaded(system) && world.in_transit(players));
}

/// PT231: a remote client's own world has the solars' set that Common's
/// queries read (`FIObjDB::GetBucket`), so the player's scanner finds the
/// station next to the ship; it goes with the system.
#[test]
fn the_scanner_finds_the_stations_of_a_remote_clients_world() {
    use game_sim::ai::world::AiWorld;
    use game_sim::object::world::ShipSpawn;
    use neuron_core::math::{Matrix, Vector};
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player: false,
        server_physics: false,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    let _ = game_app::star_system::enter_system(
        &mut world,
        &mut ClientObjects::default(),
        &mut EntryFields::default(),
        system,
    );
    let station = world.find(create_id(b"he01_08")).expect("a station");
    let at = world.inspect(station).unwrap().position;
    let spawn = ShipSpawn::new(
        create_id(b"he_fighter"),
        create_id(b"li_p_he_fighter_loadout01"),
        Vector::new(at.x, at.y, at.z + 1500.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("a ship");
    let scan = |w: &mut World| AiWorld::scan_list(w, ship, 0xfdff, false).unwrap();
    assert!(scan(&mut world).contains(&station));
    let near = |w: &World| w.solars_in_sphere(system, at, 100.0);
    assert!(near(&world).expect("the set").contains(&station));
    assert!(world.leave_system(ship).is_some());
    game_app::star_system::leave_own_system(&mut world, system, None);
    assert!(near(&world).is_none());
}

/// PT242: a remote client fills the asteroid fields of its own world, about
/// every ship it knows, and has the server's rocks: the same ids at the same
/// places, from the cubes' ids alone. It arms no mine, which is the
/// server's part, and leaves nothing behind with the system.
#[test]
fn a_remote_clients_rocks_are_the_servers() {
    use game_app::environment::dynamic_asteroids::AsteroidOptions;
    use game_app::environment::field_rocks::fill;
    use game_sim::object::KindData;
    use game_sim::object::world::ShipSpawn;
    use neuron_core::math::{Matrix, Vector};
    use std::collections::BTreeMap;
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let data = Arc::new(data);
    let world = |server_physics: bool| {
        let wc = WorldConfig {
            single_player: false,
            server_physics,
            ..WorldConfig::default()
        };
        World::new(Arc::clone(&data), wc).with_assets(Assets::new(root.join("data")))
    };
    let spawn = |world: &mut World, system: u32, id: u32, at: Vector| {
        let mut spawn = ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            at,
            Matrix::IDENTITY,
        );
        spawn.id = Some(id);
        world.spawn_ship(system, &spawn).expect("the ship")
    };
    // Every rock of the fields: its id, its place and turn, and whether it is
    // an armed mine.
    let rocks = |world: &World, system: u32| -> BTreeMap<u32, (Vector, Matrix, bool)> {
        let fields = world.asteroid_fields(system).iter();
        fields
            .flat_map(|f| f.cubes.values())
            .flat_map(|c| &c.objects)
            .map(|&h| {
                let o = world.get(h).expect("a rock");
                assert_eq!(world.find_field_rock(o.simple.id), Some(h), "one of its id");
                let armed = matches!(&o.data, KindData::Asteroid(a) if a.armed.is_some());
                let e = &o.engine;
                (o.simple.id, (e.position, e.orientation, armed))
            })
            .collect()
    };
    // Keswick's ice field, and the Newgate minefield, each with a second
    // ship elsewhere in it.
    let places: [(&[u8], [Vector; 2], bool); 2] = [
        (
            b"ve03",
            [
                Vector::new(53637.0, 0.0, -25391.0),
                Vector::new(56637.0, 0.0, -25391.0),
            ],
            false,
        ),
        (
            b"fr02",
            [
                Vector::new(10702.0, 0.0, 10973.0),
                Vector::new(9000.0, 0.0, 9500.0),
            ],
            true,
        ),
    ];
    for (name, at, mines) in places {
        let system = create_id(name);
        let mut server = world(true);
        server.load_system(system);
        assert!(server.load_asteroid_fields(system) > 0);
        let mut client = world(false);
        let mut fields = EntryFields::default();
        let mut objects = ClientObjects::default();
        let _ = game_app::star_system::enter_system(&mut client, &mut objects, &mut fields, system);
        // The ore a shot small rock asks for (`MineAsteroid`) is the zone's,
        // which the fields' load set.
        let mut ore = 0;
        for field in &fields.fields {
            let on = |w: &World| {
                let mut all = w.asteroid_fields(system).iter();
                all.any(|f| f.field.zone == Some(field.zone))
            };
            assert!(on(&server) && on(&client), "zone {:#x}", field.zone);
            let loot = client.zone_lootable(field.zone);
            assert_eq!(loot, server.zone_lootable(field.zone));
            ore += usize::from(loot.is_some());
        }
        println!("{ore} fields with ore of {}", fields.fields.len());
        assert!(ore > 0 || mines, "a field with ore");
        let rand = objects.rand.clone();
        let mut few = 0;
        for (i, &at) in at.iter().enumerate() {
            let id = 0x4000_0000 + u32::try_from(i).unwrap();
            spawn(&mut server, system, id, at);
            spawn(&mut client, system, id, at);
            server.step(system, 1.0 / 30.0);
            client.update_client_asteroid_fields(system, 1.0 / 30.0);
            let (theirs, ours) = (rocks(&server, system), rocks(&client, system));
            println!(
                "ship {i}: the server's {}, the client's {}",
                theirs.len(),
                ours.len()
            );
            assert!(ours.len() > few, "rocks about ship {i}");
            few = ours.len();
            // The server's load truncates the empty-cube frequency, so it
            // fills cubes that are empty for the client (PT122).
            for (id, (at, turn, armed)) in &ours {
                let (there, turned, _) = theirs.get(id).expect("the server has it");
                assert_eq!((at, turn), (there, turned), "{id:#x}");
                assert!(!armed, "a mine the client armed: {id:#x}");
            }
            let armed = theirs.values().any(|r| r.2);
            assert_eq!(armed, mines, "the server's mines");
        }
        let mut after = objects.rand.clone();
        assert_eq!(after.rand(), rand.clone().rand(), "the walk draws nothing");
        // The ships gone from the field, its cubes go far.
        for h in client.objects_in(system) {
            if let Some(o) = client.get_mut(h)
                && o.as_ship().is_some()
            {
                o.engine.position = Vector::new(90_000.0, 90_000.0, 90_000.0);
            }
        }
        for _ in 0..100 {
            client.update_client_asteroid_fields(system, 1.0 / 30.0);
            client.reap();
        }
        assert!(rocks(&client, system).is_empty(), "culled");
        // With `ASTEROIDS` off nothing fills, and nothing goes.
        spawn(&mut client, system, 0x4000_0002, at[0]);
        let options = |asteroids| AsteroidOptions {
            asteroids,
            ..AsteroidOptions::default()
        };
        fill(&mut client, system, options(false), 1.0 / 30.0);
        assert!(rocks(&client, system).is_empty(), "the option is off");
        fill(&mut client, system, options(true), 1.0 / 30.0);
        let again = rocks(&client, system).len();
        assert!(again > 0, "again");
        client.destroy(client.find(0x4000_0002).expect("the ship"), 0);
        for _ in 0..100 {
            fill(&mut client, system, options(false), 1.0 / 30.0);
        }
        assert_eq!(rocks(&client, system).len(), again, "they stay");
        // The client's records of them. While `[OBJECTS]` is off nobody reads
        // the cubes' events: the rocks go, and their records with the next
        // reading.
        let records = |objects: &ClientObjects| {
            let rocks = objects.bucket(game_app::objects::ClientObjectKind::Asteroid);
            rocks.count()
        };
        let off = AsteroidOptions {
            objects: false,
            ..AsteroidOptions::default()
        };
        let read = |options, client: &World, fields: &mut EntryFields, o: &mut ClientObjects| {
            game_app::environment::field_rocks::update(
                &mut fields.fields,
                options,
                system,
                client,
                o,
            )
            .len()
        };
        spawn(&mut client, system, 0x4000_0003, at[1]);
        fill(&mut client, system, options(true), 1.0 / 30.0);
        assert_eq!(read(options(true), &client, &mut fields, &mut objects), 0);
        let count = records(&objects);
        assert!(count > 0, "the new cubes' records");
        client.destroy(client.find(0x4000_0003).expect("the ship"), 0);
        for _ in 0..100 {
            fill(&mut client, system, off, 1.0 / 30.0);
            assert_eq!(read(off, &client, &mut fields, &mut objects), 0);
            client.reap();
        }
        assert!(rocks(&client, system).is_empty());
        let ended = read(options(true), &client, &mut fields, &mut objects);
        assert_eq!(ended, count, "every record ends");
        assert_eq!(read(options(true), &client, &mut fields, &mut objects), 0);
        game_app::star_system::leave_own_system(&mut client, system, None);
        assert_eq!(client.census(), (0, 0));
        assert!(client.physics(system).is_none());
    }
}
