//! A ship's mounted items as the space scene draws them, over the original
//! data (`outdir/`, decision O15; D1418, the owner's PT5).
//!
//! - `the_convoy_transports_items_have_models_on_its_tree`: Mission
//!   01a's large transport (`MSN01a_Large_Transport`) carries five turrets
//!   and four cargo pods; each is an attached item with a root instance in
//!   the world's scene, which [`ObjectView::equipment_models`] lists with
//!   its archetype's model file. A turret's tree below its root has the
//!   joints the world turns, and its root sits at its hardpoint on the
//!   ship. The equipment files' `LODranges` load with the other
//!   archetypes' (`ArchLodDb::from_config`): the red pod's `0, 1500`.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::objects::{ClientObject, ClientObjectKind, ObjectView};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

#[test]
fn the_convoy_transports_items_have_models_on_its_tree() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was run");
        return;
    };
    let source = Host::new(root.join("data"));
    let lods = game_app::arch_lod::ArchLodDb::from_config(&source, &config);
    let pod = &lods.archetypes[&create_id(b"cargopod_red")].nodes[0];
    assert_eq!(
        &pod.ranges[..3],
        &[0.0, 1500.0, -1.0],
        "LODranges = 0, 1500"
    );
    let mut data = GameData::new();
    data.load(&source, &config, None);
    let wc = WorldConfig {
        single_player: true,
        server_physics: false,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"fp7");
    world.load_system(system);
    let at = Vector::new(3000.0, 0.0, 3000.0);
    let spawn = ShipSpawn::new(
        create_id(b"ge_large_transport"),
        create_id(b"MSN01a_Large_Transport"),
        at,
        Matrix::IDENTITY,
    );
    let ship = world
        .spawn_ship(system, &spawn)
        .expect("the transport spawns");
    let object = ClientObject {
        id: world.get(ship).expect("the ship").simple.id,
        kind: ClientObjectKind::Ship,
        archetype: create_id(b"ge_large_transport"),
        handle: Some(ship),
        remote_physics: false,
    };
    let items = world.equipment_models(&object);
    let files: Vec<String> = items
        .iter()
        .map(|i| String::from_utf8_lossy(&i.file).to_ascii_lowercase())
        .collect();
    let turrets = files.iter().filter(|f| f.contains("turret")).count();
    let pods = files.iter().filter(|f| f.contains("pod_red")).count();
    assert_eq!((turrets, pods), (5, 4), "{files:?}");

    let turret = items
        .iter()
        .find(|i| {
            i.archetype == create_id(b"co_transport_turret01_mark01")
                && !world.instance_joint_params(i.instance).is_empty()
        })
        .expect("a turret with a tree below its root");
    let joints = world.instance_joint_params(turret.instance);
    assert!(
        joints.iter().any(|j| j.len() == 1),
        "a revolute joint in the turret: {joints:?}"
    );
    // Its root on the ship, near the ship's origin (the transport is about
    // 250 m long).
    let t = world
        .instance_transform(turret.instance)
        .expect("the turret's instance");
    let dx = f64::from(t.translation.x) - f64::from(at.x);
    let dz = f64::from(t.translation.z) - f64::from(at.z);
    assert!(dx.hypot(dz) < 200.0, "{:?}", t.translation);
}
