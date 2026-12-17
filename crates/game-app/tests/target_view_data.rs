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
