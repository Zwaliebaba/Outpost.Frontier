//! The space script camera over the original data (`outdir/`, decision
//! O15; work package P5.4).
//!
//! - `the_openings_script_drives_the_camera_until_it_has_played`: the
//!   opening mission's first space script (`missions\m01a\m01a_fp7_01.thn`,
//!   which `Act_CallSceneScript` asks for on `fp7base`) is set up on a ship
//!   of Cinderwell (`he01`) and activated. It loads, its MONITOR entity
//!   binds the camera sink and its `main_object` entity the object sink,
//!   and the activation asks for the letterbox and the cinematic view.
//!   Ticked a frame at a time, it moves the camera and reports itself
//!   finished at the script's end; the deactivation takes the letterbox
//!   and the cinematic view back.
//!
//! Without the data it prints a notice.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use game_app::space_camera::GameCamera;
use game_app::space_camera_script::{ScriptCamera, ScriptEffect, ScriptRequest};
use game_sim::data::Reports;
use game_sim::data::config::{DataConfig, GameData};
use game_sim::object::World;
use game_sim::object::world::{Assets, ShipSpawn, WorldConfig};
use neuron_client::ui::widescreen::Surface;
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};
use neuron_core::vfs::Host;

fn outdir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../outdir")
}

const SCRIPT: &[u8] = b"missions\\m01a\\m01a_fp7_01.thn";

#[test]
fn the_openings_script_drives_the_camera_until_it_has_played() {
    let root = outdir();
    let Some(config) = DataConfig::read(&Host::new(&root), b"OutpostFrontier.ini") else {
        println!("notice: outdir/ has no data; nothing was played");
        return;
    };
    let mut data = GameData::new();
    data.load(&Host::new(root.join("data")), &config, None);
    let wc = WorldConfig {
        single_player: true,
        ..WorldConfig::default()
    };
    let mut world = World::new(Arc::new(data), wc).with_assets(Assets::new(root.join("data")));
    let system = create_id(b"he01");
    world.load_system(system);
    let spawn = ShipSpawn::new(
        create_id(b"ge_fighter"),
        create_id(b"msn_playerloadout"),
        Vector::new(100.0, 20.0, -300.0),
        Matrix::IDENTITY,
    );
    let ship = world.spawn_ship(system, &spawn).expect("the ship");

    let mut script = ScriptCamera::new();
    script.setup(&ScriptRequest {
        object: Some(ship),
        name: SCRIPT.to_vec(),
        transform: None,
    });
    assert_eq!(script.name, SCRIPT);
    assert!(script.is_finished(), "no script loaded yet");

    let mut camera = GameCamera::new(Surface::default());
    let mut reports = Reports::default();
    let mut effects = Vec::new();
    assert!(script.activate(
        &mut camera,
        [0, 0, 1023, 767],
        world.data_source(),
        &mut reports,
        &mut effects,
    ));
    assert!(reports.0.is_empty(), "{:?}", reports.0);
    assert!(script.loaded());
    assert_ne!(script.camera_entity, -1, "a MONITOR drives the camera");
    println!(
        "camera entity {}, object entity {}",
        script.camera_entity, script.object_entity
    );
    assert_eq!(
        effects,
        [
            ScriptEffect::Letterbox {
                target: 1.0,
                speed: 3.0
            },
            ScriptEffect::Cinematic(true)
        ]
    );
    assert!(!script.is_finished());

    let first = {
        script.update(&mut camera, &world, 1.0 / 30.0);
        camera.camera.world_pos
    };
    let mut frames = 1;
    let mut moved = false;
    while !script.is_finished() && frames < 30 * 120 {
        script.update(&mut camera, &world, 1.0 / 30.0);
        moved |= camera.camera.world_pos != first;
        frames += 1;
    }
    println!(
        "finished after {frames} frames at {:?}",
        camera.camera.world_pos
    );
    assert!(script.is_finished(), "the script plays to its end");
    assert!(moved, "the script moves the camera");

    effects.clear();
    script.deactivate(&mut effects);
    assert!(!script.loaded() && script.name.is_empty() && script.watched.is_none());
    assert_eq!(
        effects,
        [
            ScriptEffect::Cinematic(false),
            ScriptEffect::Letterbox {
                target: 0.0,
                speed: 3.0
            }
        ]
    );
}
