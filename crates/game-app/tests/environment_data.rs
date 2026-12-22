//! The environment's files on the original data (`outdir/`, decision O15;
//! work package P5.8).
//!
//! `every_asteroid_field_reads`: each `[Asteroids]` `file` of every system
//! file opens and reads; the totals of its sections are printed. Without
//! the data it prints a notice.

use std::path::{Path, PathBuf};

use game_app::environment::asteroid_field::AsteroidFieldFile;
use game_app::environment::nebula::NebulaFile;
use game_app::star_system::StarSystemFile;
use neuron_core::vfs::Host;

fn data_dir() -> PathBuf {
    std::env::var_os("OUTPOST_DATA_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir/data"),
        PathBuf::from,
    )
}

/// The system files: `UNIVERSE\SYSTEMS\<dir>\<dir>.ini`.
fn system_files(root: &Path) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let Ok(dirs) = std::fs::read_dir(root.join("UNIVERSE/SYSTEMS")) else {
        return out;
    };
    for dir in dirs.flatten() {
        let name = dir.file_name().to_string_lossy().into_owned();
        let Ok(files) = std::fs::read_dir(dir.path()) else {
            continue;
        };
        for file in files.flatten() {
            let file_name = file.file_name().to_string_lossy().into_owned();
            if file_name.eq_ignore_ascii_case(&format!("{name}.ini")) {
                out.push(format!("UNIVERSE\\SYSTEMS\\{name}\\{file_name}").into_bytes());
            }
        }
    }
    out.sort();
    out
}

#[test]
fn every_asteroid_field_reads() {
    let root = data_dir();
    let systems = system_files(&root);
    if systems.is_empty() {
        println!("notice: outdir/ has no system files; nothing was read");
        return;
    }
    let source = Host::new(root);
    let (mut fields, mut bands, mut exclusions, mut billboards, mut dynamic) = (0, 0, 0, 0, 0);
    for rel in &systems {
        let system = StarSystemFile::load(&source, rel).expect("the system file");
        for zone_file in &system.asteroids {
            let f = AsteroidFieldFile::load(&source, &zone_file.file);
            assert!(
                f.opened,
                "{}: {}",
                String::from_utf8_lossy(rel),
                String::from_utf8_lossy(&zone_file.file)
            );
            fields += 1;
            bands += usize::from(f.band.is_some());
            exclusions += f.exclusion_bands.len();
            billboards += usize::from(f.billboards.is_some());
            dynamic += f.dynamic.len();
            for b in f.band.iter().chain(&f.exclusion_bands) {
                assert!(b.render_parts >= 1 && b.vert_increase >= 1);
            }
        }
    }
    println!(
        "{} systems: {fields} asteroid fields, {bands} bands, {exclusions} exclusion bands, \
         {billboards} billboard sets, {dynamic} dynamic asteroid sets",
        systems.len()
    );
    assert!(fields > 20 && exclusions > 0 && billboards > 0 && dynamic > 0);
}

fn uint_field(line: &str, key: &str) -> Option<u32> {
    let start = line.find(&format!("\"{key}\":"))? + key.len() + 3;
    line[start..]
        .split([',', '}'])
        .next()
        .and_then(|v| v.parse().ok())
}

/// The system `environment_visit.txt`'s save starts in (the client-oracle
/// job's `SpaceSave` step).
const VISITED_SYSTEM: &[u8] = b"he01";

/// A system's `[Asteroids]` and `[Nebula]` files, in order.
struct VisitedFiles {
    fields: Vec<Vec<u8>>,
    nebulae: Vec<Vec<u8>>,
}

/// The `[Asteroids]` and `[Nebula]` files of [`VISITED_SYSTEM`] as the port
/// finds them: the system's file from the universe (`Universe::get_system`,
/// its `file` under the universe's directory), then the system file's
/// sections in order. `None` without the data.
fn visited_system_files() -> Option<VisitedFiles> {
    use game_sim::data::Reports;
    use game_sim::data::config::{DataConfig, GameData};
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let source = Host::new(data_dir());
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let id = data
        .universe
        .get_system_id(VISITED_SYSTEM, &mut Reports::default());
    let system = data.universe.systems.get(&id)?;
    let path = data
        .universe
        .system_file_path(data.strings.get(system.file));
    let file = StarSystemFile::load(&source, &path)?;
    Some(VisitedFiles {
        fields: file.asteroids.into_iter().map(|z| z.file).collect(),
        nebulae: file.nebulae.into_iter().map(|z| z.file).collect(),
    })
}

/// `asteroid_field_records_equal_the_cpp_client`
/// (`OUTPOST_CLIENT_ORACLE_DIR`): the C++ run's `asteroidfield` records, in
/// order, equal the port's reading of [`VISITED_SYSTEM`]'s `[Asteroids]`
/// files, each found from the port's own universe and system file (so a
/// wrong path in the port fails the comparison of the record's `path`),
/// and its `nebula` records the port's reading of the `[Nebula]` files. The
/// client-oracle job points it at run e1 of `environment_visit.txt`, a load
/// of a save in `he01`'s space; a run with no record of either kind fails.
/// Without the variable it prints a notice.
#[test]
fn asteroid_field_records_equal_the_cpp_client() {
    use game_app::oracle::environment::{asteroid_field_line, nebula_line};
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_DIR is not set; nothing was compared");
        return;
    };
    let VisitedFiles {
        fields,
        nebulae: nebula_files,
    } = visited_system_files().expect("the visited system's files");
    let source = Host::new(data_dir());
    let text = std::fs::read_to_string(dir.join("layout.jsonl")).expect("layout.jsonl");
    let records = |rec: &str| -> Vec<&str> {
        let tag = format!("\"rec\":\"{rec}\"");
        text.lines().filter(|l| l.contains(&tag)).collect()
    };
    let cpp_fields = records("asteroidfield");
    assert_eq!(
        cpp_fields.len(),
        fields.len(),
        "the C++ run read {} asteroid fields, the port finds {} in the system",
        cpp_fields.len(),
        fields.len()
    );
    for (cpp, path) in cpp_fields.iter().zip(&fields) {
        let frame = uint_field(cpp, "frame").expect("a frame");
        let file = AsteroidFieldFile::load(&source, path);
        assert_eq!(
            asteroid_field_line(frame, path, &file),
            *cpp,
            "the field {}",
            String::from_utf8_lossy(path)
        );
    }
    println!(
        "layout.jsonl: {} asteroid field records equal",
        cpp_fields.len()
    );
    let cpp_nebulae = records("nebula");
    assert_eq!(
        cpp_nebulae.len(),
        nebula_files.len(),
        "the C++ run read {} nebulae, the port finds {} in the system",
        cpp_nebulae.len(),
        nebula_files.len()
    );
    for (cpp, path) in cpp_nebulae.iter().zip(&nebula_files) {
        let frame = uint_field(cpp, "frame").expect("a frame");
        let file = NebulaFile::load(&source, path);
        assert_eq!(
            nebula_line(frame, path, &file),
            *cpp,
            "the nebula {}",
            String::from_utf8_lossy(path)
        );
    }
    println!("layout.jsonl: {} nebula records equal", cpp_nebulae.len());
    // With the oracle's files, a run that loaded no field or nebula proved
    // nothing (single_player.txt stays in FP7, which has none).
    assert!(!cpp_fields.is_empty(), "the run loaded no asteroid field");
    assert!(!cpp_nebulae.is_empty(), "the run loaded no nebula");
}

/// Whether a `[section]` of the text (any case) has a `key =` line.
fn has_key(text: &[u8], section: &str, key: &str) -> bool {
    let mut current = String::new();
    for line in String::from_utf8_lossy(text).lines() {
        let line = line
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = name.to_owned();
        } else if current == section && line.split('=').next().is_some_and(|k| k.trim() == key) {
            return true;
        }
    }
    false
}

/// `every_nebula_reads`: each `[Nebula]` `file` of every system file opens
/// and sets the values the nebula's constructor leaves unset (D1700).
#[test]
fn every_nebula_reads() {
    let root = data_dir();
    let systems = system_files(&root);
    if systems.is_empty() {
        println!("notice: outdir/ has no system files; nothing was read");
        return;
    }
    let source = Host::new(root);
    let (mut nebulae, mut clouds, mut exclusions) = (0, 0, 0);
    for rel in &systems {
        let system = StarSystemFile::load(&source, rel).expect("the system file");
        for zone_file in &system.nebulae {
            let n = NebulaFile::load(&source, &zone_file.file);
            let name = String::from_utf8_lossy(&zone_file.file);
            assert!(n.opened, "{name}");
            let text = std::fs::read(
                source
                    .locate(
                        &zone_file
                            .file
                            .iter()
                            .map(|&b| if b == b'\\' { b'/' } else { b })
                            .collect::<Vec<u8>>(),
                    )
                    .ok()
                    .flatten()
                    .expect("located")
                    .path,
            )
            .expect("reads");
            for (section, key) in [
                ("exterior", "bit_radius"),
                ("exterior", "color"),
                ("fog", "color"),
            ] {
                assert!(has_key(&text, section, key), "{name}: [{section}] {key}");
            }
            nebulae += 1;
            clouds += n.clouds.len();
            exclusions += n.exclusions.len();
        }
    }
    println!("{nebulae} nebulae: {clouds} cloud sets, {exclusions} exclusion zones");
    assert!(nebulae > 20 && clouds > 0);
}

/// A texture library that has every texture: the shapes load whatever the
/// archives hold.
struct AnyTextures;

impl neuron_client::ui::shape::ShapeTextures for AnyTextures {
    fn find(&mut self, _: &[u8]) -> Option<u32> {
        Some(1)
    }
    fn add_ref(&mut self, _: u32) {}
    fn release(&mut self, _: u32) {}
    fn load_group(&mut self, _: &[u8]) -> Option<i32> {
        Some(1)
    }
    fn garbage_collect(&mut self, _: i32) {}
    fn generic_slot_4(&mut self) -> u32 {
        0
    }
    fn set_generic_slot_4(&mut self, _: u32) {}
    fn frame_handle(&mut self, _: u32, _: i32) -> u32 {
        1
    }
    fn texture_dim(&mut self, _: u32) -> (u32, u32) {
        (256, 256)
    }
}

/// A shape database of the given panel files (each through `FShapeDB::Load`).
fn shapes(source: &Host, panels: &[Vec<u8>]) -> neuron_client::ui::shape::ShapeDb {
    let mut db = neuron_client::ui::shape::ShapeDb::new();
    for panel in panels {
        let rel: Vec<u8> = panel
            .iter()
            .map(|&b| if b == b'\\' { b'/' } else { b })
            .collect();
        let found = source.locate(&rel).ok().flatten().expect("a panel file");
        db.load(&std::fs::read(found.path).expect("reads"), &mut AnyTextures);
    }
    db
}

/// `every_named_shape_is_in_its_panels`: each shape a field's band,
/// exclusion bands and billboards name, and each shape a nebula's exterior
/// and clouds name, is in the shape database its own texture panels make
/// (the reference warns and stores no shape otherwise). The misses are
/// listed; there are none.
#[test]
fn every_named_shape_is_in_its_panels() {
    let root = data_dir();
    let systems = system_files(&root);
    if systems.is_empty() {
        println!("notice: outdir/ has no system files; nothing was read");
        return;
    }
    let source = Host::new(root);
    let mut misses = Vec::new();
    let mut named = 0;
    let mut check = |db: &neuron_client::ui::shape::ShapeDb, owner: &[u8], name: &[u8]| {
        named += 1;
        if db.find(name).is_none() {
            misses.push(format!(
                "{}: {}",
                String::from_utf8_lossy(owner),
                String::from_utf8_lossy(name)
            ));
        }
    };
    for rel in &systems {
        let system = StarSystemFile::load(&source, rel).expect("the system file");
        for z in &system.asteroids {
            let f = AsteroidFieldFile::load(&source, &z.file);
            let db = shapes(&source, &f.texture_panels);
            let bands = f.band.iter().chain(&f.exclusion_bands);
            for name in bands
                .filter_map(|b| b.shape.as_deref())
                .chain(f.billboards.iter().filter_map(|b| b.shape.as_deref()))
            {
                check(&db, &z.file, name);
            }
        }
        for z in &system.nebulae {
            let n = NebulaFile::load(&source, &z.file);
            let db = shapes(&source, &n.texture_panels);
            let exterior = n.exterior.shapes.iter().chain(&n.exterior.fill_shape);
            for name in exterior.chain(n.clouds.iter().flat_map(|c| &c.puff_shapes)) {
                check(&db, &z.file, name);
            }
        }
    }
    println!("{named} shapes named; misses: {misses:?}");
    assert!(misses.is_empty(), "{misses:?}");
}

/// `every_system_nebula_finds_its_zone`: each system's nebulae as
/// `StarSysLoadIni` makes them (`fields::system_nebulae`), found from the
/// port's universe and system files, all keep their zone (D1704 does not
/// apply to the shipped data), and each zone's centre is inside its own
/// nebula. Without the data it prints a notice.
#[test]
fn every_system_nebula_finds_its_zone() {
    use game_app::environment::fields::{FieldOptions, find_nebula, system_nebulae};
    use game_sim::data::Reports;
    use game_sim::data::config::{DataConfig, GameData};
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was read");
        return;
    };
    let source = Host::new(data_dir());
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let on = FieldOptions {
        effects: true,
        nebula: true,
    };
    let (mut systems, mut nebulae) = (0, 0);
    for system in data.universe.systems.values() {
        let path = data
            .universe
            .system_file_path(data.strings.get(system.file));
        let Some(file) = StarSystemFile::load(&source, &path) else {
            continue;
        };
        let made = system_nebulae(&data.universe, &file, &source, &mut Reports::default());
        assert_eq!(
            made.len(),
            file.nebulae.len(),
            "{}: a nebula lost its zone",
            String::from_utf8_lossy(&path)
        );
        for (i, n) in made.iter().enumerate() {
            let centre = [n.zone.pos.x, n.zone.pos.y, n.zone.pos.z];
            let (found, factor) = find_nebula(&made, on, centre, Some(i));
            assert_eq!((found, factor), (Some(i), 1.0), "the zone's centre");
        }
        systems += 1;
        nebulae += made.len();
    }
    println!("{systems} systems: {nebulae} nebulae, each in its zone");
    assert!(nebulae > 10);
}

/// The hex float words of `key`'s value (`"key":["3f800000",…]` or
/// `"key":"3f800000"`), in order.
fn hex_floats(line: &str, key: &str) -> Vec<f32> {
    let tag = format!("\"{key}\":");
    let Some(at) = line.find(&tag).map(|i| i + tag.len()) else {
        return Vec::new();
    };
    let rest = &line[at..];
    let end = if rest.starts_with('[') {
        rest.find(']').map_or(rest.len(), |i| i + 1)
    } else {
        rest.find([',', '}']).unwrap_or(rest.len())
    };
    rest[..end]
        .split('"')
        .filter(|w| w.len() == 8 && w.chars().all(|c| c.is_ascii_hexdigit()))
        .filter_map(|w| u32::from_str_radix(w, 16).ok().map(f32::from_bits))
        .collect()
}

/// `space_field_records_equal_the_cpp_client` (`OUTPOST_CLIENT_ORACLE_DIR`):
/// the C++ run's nebula updates and field controllers in [`VISITED_SYSTEM`],
/// replayed through the port's nebulae of that system
/// (`fields::system_nebulae`, from the port's universe and system files).
/// Each `nebulaupdate` record's camera position, cut flag and dt go to every
/// nebula's `update_fog`; each `spacefields` record then equals the port's
/// controller for its draw camera (`select_field_controllers`, the draw
/// range from the system's far clip) with the nebulae's fog. A run with no
/// `spacefields` record fails; without the variable it prints a notice.
#[test]
fn space_field_records_equal_the_cpp_client() {
    use game_app::environment::fields::{FieldOptions, select_field_controllers, system_nebulae};
    use game_app::oracle::environment::space_fields_line;
    use game_sim::data::Reports;
    use game_sim::data::config::{DataConfig, GameData};
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_DIR is not set; nothing was compared");
        return;
    };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini").expect("outdir/");
    let source = Host::new(data_dir());
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let id = data
        .universe
        .get_system_id(VISITED_SYSTEM, &mut Reports::default());
    let system = data.universe.systems.get(&id).expect("the system");
    let path = data
        .universe
        .system_file_path(data.strings.get(system.file));
    let file = StarSystemFile::load(&source, &path).expect("the system file");
    let draw_range = file
        .far_clip
        .map_or(20_000.0, |far| far.max(1000.0) - 1000.0);
    let mut nebulae = system_nebulae(&data.universe, &file, &source, &mut Reports::default());
    let on = FieldOptions {
        effects: true,
        nebula: true,
    };
    let text = std::fs::read_to_string(dir.join("layout.jsonl")).expect("layout.jsonl");
    let (mut updates, mut compared) = (0, 0);
    for line in text.lines() {
        if line.contains("\"rec\":\"nebulaupdate\"") {
            let c = hex_floats(line, "camera");
            let dt = hex_floats(line, "dt")[0];
            let cut = line.contains("\"cut\":true");
            for n in &mut nebulae {
                n.update_fog([c[0], c[1], c[2]], cut, dt);
            }
            updates += 1;
        } else if line.contains("\"rec\":\"spacefields\"") {
            let frame = uint_field(line, "frame").expect("a frame");
            let c = hex_floats(line, "camera");
            let camera = [c[0], c[1], c[2]];
            let (fields, _) = select_field_controllers(&nebulae, on, camera, draw_range);
            assert_eq!(
                space_fields_line(frame, camera, &fields, &nebulae),
                line,
                "frame {frame}"
            );
            compared += 1;
        }
    }
    assert!(compared > 0, "the run has no spacefields record");
    println!(
        "layout.jsonl: {updates} nebula updates replayed, {compared} spacefields records equal ({} nebulae)",
        nebulae.len()
    );
}

/// `space_dust_records_equal_the_cpp_client` (`OUTPOST_CLIENT_ORACLE_DIR`):
/// each `spacedust` record of the run's `layout.jsonl`, in order, equals the
/// port's `SpaceDust::update` on the record's camera transform, dust detail
/// and background option, in [`VISITED_SYSTEM`] with its `[Dust]` names
/// (set once per section, as `StarSysLoadIni` does) and its dust zones
/// found from the port's universe. The effects are stand-ins: the particle
/// system is P5.6's. A run with no record fails; without the variable it
/// prints a notice.
#[test]
fn space_dust_records_equal_the_cpp_client() {
    use game_app::environment::dust::{DustEffects, DustZone, SpaceDust};
    use game_app::oracle::environment::space_dust_line;
    use game_sim::data::Reports;
    use game_sim::data::config::{DataConfig, GameData};
    use neuron_core::math::{Matrix, Transform, Vector};

    struct Stub;
    impl DustEffects for Stub {
        type Effect = ();
        fn create(&mut self, _: &[u8]) {}
        fn place(&mut self, _: &mut (), _: &Transform, _: f32) {}
        fn release(&mut self, (): ()) {}
    }

    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_DIR is not set; nothing was compared");
        return;
    };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini").expect("outdir/");
    let source = Host::new(data_dir());
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let id = data
        .universe
        .get_system_id(VISITED_SYSTEM, &mut Reports::default());
    let system = data.universe.systems.get(&id).expect("the system");
    let path = data
        .universe
        .system_file_path(data.strings.get(system.file));
    let file = StarSystemFile::load(&source, &path).expect("the system file");
    let mut dust: SpaceDust<()> = SpaceDust::default();
    for name in &file.dust {
        dust.set_system_dust(name);
    }
    let text = std::fs::read_to_string(dir.join("layout.jsonl")).expect("layout.jsonl");
    let mut compared = 0;
    for line in text.lines().filter(|l| l.contains("\"rec\":\"spacedust\"")) {
        let frame = uint_field(line, "frame").expect("a frame");
        let c = hex_floats(line, "camera");
        let camera = Transform {
            rotation: Matrix::from_words([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7], c[8]]),
            translation: Vector::new(c[9], c[10], c[11]),
        };
        let detail = hex_floats(line, "detail")[0];
        let background = line.contains("\"background\":true");
        let universe = &data.universe;
        let strings = &data.strings;
        dust.update(
            &camera,
            detail,
            background,
            |p| {
                let z = universe
                    .smallest_zone_with_properties_at(id, p, 0x20_0000)
                    .and_then(|z| universe.zones.get(&z))?;
                Some(DustZone {
                    name: strings.get(z.spacedust).to_vec(),
                    particles: z.spacedust_max_particles,
                    immersion: z.immersion(p) as f32,
                })
            },
            &mut Stub,
        );
        assert_eq!(
            space_dust_line(frame, &camera, detail, background, &dust),
            line,
            "frame {frame}"
        );
        compared += 1;
    }
    assert!(compared > 0, "the run has no spacedust record");
    println!("layout.jsonl: {compared} spacedust records equal");
}

/// `gate_tunnel_records_equal_the_cpp_client` (`OUTPOST_CLIENT_ORACLE_DIR`):
/// the run's `gatetunnel` records of its first load (the tunnels made at
/// the space's start), in order, equal the port's reading of the
/// `[Data] gate_tunnels` file that `OutpostFrontier.ini` names. A run with
/// no record fails; without the variable it prints a notice.
#[test]
fn gate_tunnel_records_equal_the_cpp_client() {
    use game_app::environment::gate_tunnel::load_gate_tunnels;
    use game_app::oracle::environment::gate_tunnel_line;
    use game_app::startup_config::StartupConfig;
    let Some(dir) = std::env::var_os("OUTPOST_CLIENT_ORACLE_DIR").map(PathBuf::from) else {
        println!("notice: OUTPOST_CLIENT_ORACLE_DIR is not set; nothing was compared");
        return;
    };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let config = StartupConfig::load(std::fs::read(root.join("OutpostFrontier.ini")).ok(), &[]);
    let source = Host::new(data_dir());
    let mut rand = neuron_core::rng::CrtRand::default();
    let tunnels =
        load_gate_tunnels(&source, &config.gate_tunnels, &mut rand).expect("the tunnels file");
    let text = std::fs::read_to_string(dir.join("layout.jsonl")).expect("layout.jsonl");
    let cpp: Vec<&str> = text
        .lines()
        .filter(|l| l.contains("\"rec\":\"gatetunnel\""))
        .collect();
    assert!(!cpp.is_empty(), "the run has no gatetunnel record");
    let frame = uint_field(cpp[0], "frame").expect("a frame");
    let first: Vec<&str> = cpp
        .iter()
        .copied()
        .take_while(|l| uint_field(l, "frame") == Some(frame))
        .collect();
    let port: Vec<String> = tunnels
        .iter()
        .enumerate()
        .map(|(i, t)| gate_tunnel_line(frame, i, t))
        .collect();
    for (i, (c, p)) in first.iter().zip(&port).enumerate() {
        assert_eq!(p, c, "tunnel {i}");
    }
    assert_eq!(first.len(), port.len(), "the tunnel counts differ");
    println!("layout.jsonl: {} gatetunnel records equal", port.len());
}

/// What the shipped nebulae leave out of the reference's draw (D1724): no
/// file has a `[Lightning]` section, so `LightningDraw` never draws a bolt;
/// every cloud puff's texture has alpha, so the puffs' blend for a shape
/// without it, which leaves the last draw's destination factor, is never
/// set; and clouds that flash give their `lightning_gap` and
/// `lightning_color`, and all give their `puff_color`, which the reference
/// would otherwise read unset.
#[test]
fn the_nebulae_name_what_the_reference_would_read_unset() {
    use neuron_client::engine::{Engine, EngineConfig};
    use neuron_client::render::ff::device::RecordingBackend;
    use neuron_client::window::DisplayMode;
    let root = data_dir();
    let systems = system_files(&root);
    if systems.is_empty() {
        println!("notice: outdir/ has no system files; nothing was read");
        return;
    }
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let mut config = EngineConfig::new(&root, mode);
    config.engine_ini = std::fs::read(base.join("NeuronComponents.ini")).ok();
    config.client_ini = std::fs::read(base.join("OutpostFrontier.ini")).ok();
    config.audio_device = false;
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let source = Host::new(root);
    let mut puffs = 0;
    let mut misses = Vec::new();
    for rel in &systems {
        let system = StarSystemFile::load(&source, rel).expect("the system file");
        for z in &system.nebulae {
            let n = NebulaFile::load(&source, &z.file);
            let mut miss = |what: &str| {
                misses.push(format!("{}: {what}", String::from_utf8_lossy(&z.file)));
            };
            if n.lightning.is_some() {
                miss("[Lightning]");
            }
            for panel in &n.texture_panels {
                assert!(engine.load_nebula_shapes(panel), "a panel file");
            }
            for c in &n.clouds {
                if c.puff_colors.is_empty() {
                    miss("no puff_color");
                }
                if c.lightning_duration > 0.0
                    && (c.lightning_gap.is_none() || c.lightning_color.is_none())
                {
                    miss("a flash without its gap or colour");
                }
                for name in &c.puff_shapes {
                    puffs += 1;
                    let shape = engine.nebula_shape(name).expect("a puff shape");
                    assert_ne!(shape.texture, 0, "its texture");
                    if !shape.has_alpha {
                        miss(&String::from_utf8_lossy(name));
                    }
                }
            }
            engine.clear_nebula_shapes();
        }
    }
    println!("{puffs} puff shapes; misses: {misses:?}");
    assert!(puffs > 0 && misses.is_empty(), "{misses:?}");
}

/// `DrawExclusionShell` on the shipped data (D1724): in the pocket around
/// he01's station 04 in the Badlands nebula, 1500 from its centre, the
/// zone's shell is posed on the zone at its radius times 1.1 in its tint,
/// faded out toward the edge; its model draws in the drain, in the instance's
/// colour and opacity, blended, unfogged and without depth writes, and the
/// next draw has none of it once the camera is out.
#[test]
fn the_badlands_pocket_draws_its_shell() {
    use game_app::environment::fields::system_nebulae;
    use game_app::space_scene::SpaceScene;
    use neuron_client::engine::{
        Engine, EngineConfig, FrameInput, ModelId, SceneDrain, SceneDraw, SceneEffects, ViewCamera,
    };
    use neuron_client::render::appearance::Camera;
    use neuron_client::render::ff::device::RecordingBackend;
    use neuron_client::window::DisplayMode;

    struct Drain(Option<usize>);
    impl SceneEffects<RecordingBackend> for Drain {
        fn draw_phase(&mut self, _: &mut SceneDraw<'_, RecordingBackend>) {}
        fn scene_drain(&mut self, _: &mut dyn Camera) -> SceneDrain {
            SceneDrain {
                in_field: true,
                exclusion: self.0.map(ModelId::from_index),
                ..SceneDrain::default()
            }
        }
    }

    let root = data_dir();
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let Some(config) =
        game_sim::data::config::DataConfig::read(&Host::new(&base), b"OutpostFrontier.ini")
    else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.clone());
    let mut data = game_sim::data::config::GameData::new();
    data.load(&source, &config, None);
    let file = StarSystemFile::load(&source, b"UNIVERSE\\SYSTEMS\\LI01\\li01.ini").expect("he01");
    let mut nebulae = system_nebulae(
        &data.universe,
        &file,
        &source,
        &mut game_sim::data::Reports::default(),
    );
    let n = nebulae
        .iter_mut()
        .find(|n| n.zone.nickname == neuron_core::id::create_id(b"Zone_he01_Badlands_Nebula"))
        .expect("the Badlands");

    // Outside every pocket, then in station 04's.
    n.update_fog([-7460.0, 17.0, 63040.0], true, 0.03);
    assert_eq!(n.shell_pose(), None, "neb1's camera is in no pocket");
    let camera_at = [-10844.0, 0.0, 78091.0 + 1500.0];
    n.update_fog(camera_at, true, 0.03);
    let pose = n.shell_pose().expect("the pocket's shell");
    let shell = &n.shells[&pose.key];
    assert_eq!(shell.path, b"solar\\nebula\\exclu_generic_sphere.3db");
    println!("immersion {} pose {pose:?}", n.exclusion_immersion);
    // The zone's frame (turned about y) with each axis 3.3 long.
    let words = pose.transform.to_words();
    for c in 0..3 {
        let length: f64 = (0..3).map(|r| f64::from(words[r * 3 + c]).powi(2)).sum();
        assert!((length.sqrt() - 3000.0 * 1.1 * 0.001).abs() < 1e-5);
    }
    assert_eq!([words[9], words[10], words[11]], [-10844.0, 0.0, 78091.0]);
    let tint = [125.0, 70.0, 250.0].map(|c: f32| c / 255.0);
    for i in 0..3 {
        assert!((pose.user[i] - tint[i]).abs() < 1e-6);
    }
    assert_eq!(pose.user[3..], [1.0, 1.0], "full opacity well inside");
    // Toward the pocket's edge it fades out.
    let mut faded = 0;
    for from_centre in (2000..3000).step_by(50) {
        #[allow(clippy::cast_precision_loss)]
        n.update_fog([-10844.0, 0.0, 78091.0 + from_centre as f32], true, 0.03);
        let Some(p) = n.shell_pose() else { continue };
        let want = ((f64::from(n.exclusion_immersion) - 0.2) * 1.25).clamp(0.0, 1.0);
        assert!((f64::from(p.user[4]) - want).abs() < 1e-6);
        faded += usize::from(p.user[4] > 0.0 && p.user[4] < 1.0);
    }
    assert!(faded > 0, "some of it half faded");
    n.update_fog(camera_at, true, 0.03);
    let shell = &n.shells[&pose.key];

    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut engine_config = EngineConfig::new(&root, mode);
    engine_config.engine_ini = std::fs::read(base.join("NeuronComponents.ini")).ok();
    engine_config.client_ini = std::fs::read(base.join("OutpostFrontier.ini")).ok();
    engine_config.audio_device = false;
    let mut engine: Engine<RecordingBackend> =
        Engine::new(engine_config, RecordingBackend::default()).expect("the engine");
    let mut scene = SpaceScene::default();
    let model = scene.place_shell(&mut engine, Some((&shell.path, pose)));
    assert!(model.is_some(), "the shell's model loads");
    let mut camera = ViewCamera::new((640, 480), 35.0, 1.0, 20_000.0);
    camera.position = camera_at;
    let draws = |engine: &mut Engine<RecordingBackend>, camera: &mut ViewCamera, model| {
        let before = engine.render().stack.shading.device.backend.draws.len();
        engine.frame_scene(FrameInput::idle(0.0), camera, None, Some(&mut Drain(model)));
        engine.render().stack.shading.device.backend.draws[before..].to_vec()
    };
    let shown = draws(&mut engine, &mut camera, model);
    println!("{} draws", shown.len());
    assert!(!shown.is_empty(), "the shell is drawn");
    for d in &shown {
        assert!(d.key.blend.is_some(), "blended");
        assert!(d.constants.fog.is_none(), "unfogged");
    }
    assert_eq!(scene.place_shell(&mut engine, None), None);
    assert!(draws(&mut engine, &mut camera, None).is_empty());
}

/// D1730: the eight planet rings of the shipped systems load from their
/// solars' `ring` lines: a zone the system has, a shape and, where the file
/// names one, a detail shape with a texture, and eight pieces of eight
/// segments; and each of a ring's pieces is one blended, unlit strip
/// without culling or depth writes, its two textures in two stages.
#[test]
fn the_planets_rings_load_and_draw() {
    use game_app::environment::planet_ring::{PlanetRing, piece_key, system_rings};
    use neuron_client::engine::{
        Engine, EngineConfig, FrameInput, ModelPass, QueuedPanels, SceneDrain, SceneDraw,
        SceneEffects, ViewCamera,
    };
    use neuron_client::render::appearance::Camera;
    use neuron_client::render::ff::device::RecordingBackend;
    use neuron_client::render::ff::state::{Cull, TextureOp};
    use neuron_client::window::DisplayMode;

    struct Drain(Vec<QueuedPanels>);
    impl SceneEffects<RecordingBackend> for Drain {
        fn draw_phase(&mut self, _: &mut SceneDraw<'_, RecordingBackend>) {}
        fn scene_drain(&mut self, _: &mut dyn Camera) -> SceneDrain {
            SceneDrain {
                panels: self.0.clone(),
                ..SceneDrain::default()
            }
        }
    }

    let root = data_dir();
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../outdir");
    let Some(config) =
        game_sim::data::config::DataConfig::read(&Host::new(&base), b"OutpostFrontier.ini")
    else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.clone());
    let mut data = game_sim::data::config::GameData::new();
    data.load(&source, &config, None);
    let mode = DisplayMode {
        width: 640,
        height: 480,
        fullscreen: false,
    };
    let mut engine_config = EngineConfig::new(&root, mode);
    engine_config.engine_ini = std::fs::read(base.join("NeuronComponents.ini")).ok();
    engine_config.client_ini = std::fs::read(base.join("OutpostFrontier.ini")).ok();
    engine_config.audio_device = false;
    let mut engine: Engine<RecordingBackend> =
        Engine::new(engine_config, RecordingBackend::default()).expect("the engine");

    let mut names = Vec::new();
    for path in system_files(&root) {
        let Some(file) = StarSystemFile::load(&source, &path) else {
            continue;
        };
        for (_, zone, ini) in system_rings(&file.contents, &path) {
            let zone = &data.universe.zones[&neuron_core::id::create_id(&zone)];
            let mut rand = neuron_core::rng::CrtRand::with_seed(1);
            let mut ring = PlanetRing::load(&source, &ini, zone, 1.0, &mut rand);
            let name = String::from_utf8_lossy(&ini).to_ascii_lowercase();
            assert_eq!(ring.file.segments, 64, "{name}");
            for (i, p) in (0i32..).zip(&ring.pieces) {
                assert_eq!((p.first, p.last), (i * 8, i * 8 + 8), "{name}");
            }
            for file in &ring.file.texture_panels {
                assert!(engine.load_nebula_shapes(file), "{name}");
            }
            let shapes = ring.resolve(&mut |shape| engine.nebula_shape(shape));
            assert!(shapes.shape.is_some(), "{name}'s shape");
            let detailed = ring.file.detail_shape.is_some();
            assert_eq!(shapes.detail.is_some(), detailed, "{name}'s detail");

            // From the oracle's run rg1 (client-oracle.yml, `SpaceSave`)
            // the ring has pieces in both buckets, and the camera is out of
            // its dust: past its half height and its fade.
            if name.ends_with("aso.ini") {
                let at = [-37257.0, 2000.0, -30576.0];
                let far = |p| piece_key(p, at, 20_000.0).0 == ModelPass::Far;
                let count = ring.pieces.iter().filter(|p| far(p)).count();
                assert!((2..=6).contains(&count), "{count} far pieces");
                let local = neuron_core::math::inverse_transform(
                    &neuron_core::math::Transform {
                        rotation: zone.orientation,
                        translation: zone.pos,
                    },
                    neuron_core::math::Vector::new(at[0], at[1], at[2]),
                );
                println!("rg1's player in the ring's frame: {local:?}");
                assert!(local.y.abs() > zone.size.z + ring.file.transition_dist);
            }

            // Its first piece from 100 above the middle of its edge.
            let piece = ring.pieces[0];
            let [x, y, z] = piece.center;
            let mut camera = ViewCamera::new((640, 480), 35.0, 1.0, 20_000.0);
            camera.position = [x, y + 100.0, z];
            let (pass, key) = piece_key(&piece, camera.position, 20_000.0);
            assert_eq!((pass, key), (ModelPass::Near, 0.0), "inside its sphere");
            let strip = ring.strip(&piece).expect("a strip");
            assert_eq!(strip.vertices.len(), 18);
            let before = engine.render().stack.shading.device.backend.draws.len();
            engine.frame_scene(
                FrameInput::idle(0.0),
                &mut camera,
                None,
                Some(&mut Drain(vec![QueuedPanels { pass, key, strip }])),
            );
            let draws = engine.render().stack.shading.device.backend.draws[before..].to_vec();
            let [d] = &draws[..] else {
                panic!("{name}: {} draws", draws.len());
            };
            assert_eq!((d.vertex_count, d.primitive_count), (18, 16), "{name}");
            assert_eq!(d.key.cull, Cull::None);
            assert!(d.key.blend.is_some() && d.constants.lighting.is_none());
            assert!(d.key.depth.is_some_and(|(_, write)| !write), "tested only");
            assert!(d.textures[0].is_some());
            assert_eq!(d.constants.stages[0].color_op, TextureOp::Modulate);
            if detailed {
                assert!(d.textures[1].is_some());
                assert_eq!(d.constants.stages[1].color_op, TextureOp::Modulate2x);
                assert_eq!(d.constants.stages[1].coord.index, 1);
            } else {
                assert_eq!(d.constants.stages[1].color_op, TextureOp::Disable);
            }
            names.push(name.rsplit('\\').next().unwrap_or_default().to_owned());
        }
    }
    names.sort();
    assert_eq!(
        names,
        [
            "aso.ini",
            "ew05_ring.ini",
            "ew05_ring2.ini",
            "fuchu.ini",
            "lava.ini",
            "protoplanet.ini",
            "ross.ini",
            "weisser.ini"
        ]
    );
}
