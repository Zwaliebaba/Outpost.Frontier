//! What the target view's draw reads of a ship of the original data
//! (`outdir/`, decision O15; P6.8, D1125).
//!
//! - `a_ship_s_view_has_its_hardpoints_and_radius`: the scan sweep's
//!   hardpoints (`HUD_Target::Slot16`'s names, found from the root and put
//!   through their instances' transforms) lie about the viewed fighter, and
//!   its physical radius is set for a wire-sphere view.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::hud::target_view::view_geometry;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use game_sim::object::{ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

/// A world over `outdir/` with he01 loaded and two fighters 200 apart.
fn world() -> Option<(World, ObjHandle, ObjHandle)> {
    let root = outdir();
    let config = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let mut world = World::new(Arc::new(data), WorldConfig::default())
        .with_assets(Assets::new(root.join("data")));
    let he01 = create_id(b"he01");
    world.load_system(he01);
    let spawn = |at: Vector| {
        ShipSpawn::new(
            create_id(b"he_fighter"),
            create_id(b"li_p_he_fighter_loadout01"),
            at,
            Matrix::IDENTITY,
        )
    };
    let me = world
        .spawn_ship(he01, &spawn(Vector::new(15000.0, 3000.0, -25000.0)))
        .ok()?;
    let other = world
        .spawn_ship(he01, &spawn(Vector::new(15000.0, 3000.0, -25200.0)))
        .ok()?;
    Some((world, me, other))
}

#[test]
fn a_ship_s_view_has_its_hardpoints_and_radius() {
    let Some((mut world, me, other)) = world() else {
        eprintln!("outdir/ data not found; skipping");
        return;
    };
    let g = view_geometry(&mut world, me, other, 0);
    assert!(g.physical_radius > 0.0);
    assert!(!g.hardpoints.is_empty());
    let centre = Vector::new(15000.0, 3000.0, -25200.0);
    for p in g.hardpoints.iter().flatten() {
        let d =
            ((p.x - centre.x).powi(2) + (p.y - centre.y).powi(2) + (p.z - centre.z).powi(2)).sqrt();
        assert!(d < 50.0, "hardpoint at {p:?}");
    }
    assert!(g.hardpoints.iter().all(Option::is_some));
    // No sub-target, no centre of mass.
    assert_eq!(g.sub_target_center, None);
}

/// The first ship archetype of the data whose mesh file exists: its mesh
/// and companion material paths.
fn a_ship_mesh(data: &GameData) -> Option<(Vec<u8>, Vec<Vec<u8>>)> {
    let root = outdir().join("data");
    data.archetypes.ships.values().find_map(|ship| {
        let mesh = data.strings.get(ship.eq_obj.root.da_archetype).to_vec();
        let path = String::from_utf8_lossy(&mesh).replace('\\', "/");
        Host::new(root.clone())
            .locate(path.as_bytes())
            .ok()
            .flatten()?;
        let materials = ship
            .eq_obj
            .root
            .material_paths
            .iter()
            .map(|&(p, _)| data.strings.get(p).to_vec())
            .collect();
        Some((mesh, materials))
    })
}

/// - `a_ship_model_has_a_wireframe_for_the_part_cache`: the engine's part
///   cache records of a ship's model (`PartCacheBuild` over the parts'
///   `VMeshWire`s): the root first, every part's parent before it, the
///   welded line lists' indices in pairs within their vertices, and the
///   cache built from them draws every line.
#[test]
fn a_ship_model_has_a_wireframe_for_the_part_cache() {
    use game_app::hud::target::part_cache::{PartCache, PartKey, SourcePart, ViewWires};
    use neuron_client::engine::{Engine, EngineConfig};
    use neuron_client::render::ff::device::RecordingBackend;
    use neuron_client::window::DisplayMode;
    let base = outdir();
    let (Ok(engine_ini), Ok(client_ini)) = (
        std::fs::read(base.join("NeuronComponents.ini")),
        std::fs::read(base.join("OutpostFrontier.ini")),
    ) else {
        println!("notice: outdir has no INI files: nothing to run");
        return;
    };
    let data_dir = base.join("data");
    let Some(config) = DataConfig::read(&Host::new(base.clone()), b"OutpostFrontier.ini") else {
        println!("notice: outdir has no client INI: nothing to run");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(data_dir.clone()), &config, None);
    let (mesh, materials) = a_ship_mesh(&data).expect("a ship with a mesh");
    let mode = DisplayMode {
        width: 1024,
        height: 768,
        fullscreen: false,
    };
    let mut config = EngineConfig::new(&data_dir, mode);
    config.engine_ini = Some(engine_ini);
    config.client_ini = Some(client_ini);
    let mut engine: Engine<RecordingBackend> =
        Engine::new(config, RecordingBackend::default()).expect("the engine");
    let model = engine
        .create_model_with_materials(&mesh, &materials)
        .expect("the ship's model");
    let parts = engine.model_wire_parts(model);
    assert!(!parts.is_empty());
    assert_eq!(parts[0].parent, None);
    let mut lines = 0;
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            assert!(p.parent.is_some_and(|q| q < i), "part {i}");
        }
        assert_eq!(p.indices.len() % 2, 0);
        assert!(p.indices.iter().all(|&x| usize::from(x) < p.vertices.len()));
        lines += p.indices.len() / 2;
    }
    assert!(lines > 0, "the ship has no wireframe");
    let wires = std::sync::Arc::new(ViewWires {
        id: 1,
        parts: parts
            .into_iter()
            .map(|p| SourcePart {
                key: PartKey::Part(p.name_crc),
                parent: p.parent,
                vertices: p.vertices,
                indices: p.indices,
            })
            .collect(),
    });
    let mut cache = PartCache::default();
    assert!(cache.build(&wires, 0xff00_ff00));
    let (vertices, indices) = cache.lines();
    assert_eq!(indices.len(), lines * 2);
    assert!(indices.iter().all(|&x| usize::from(x) < vertices.len()));
    assert!(vertices.iter().all(|&(_, c)| c == 0xff00_ff00));
}
