use std::sync::Arc;

use game_sim::data::config::GameData;
use game_sim::object::world::WorldConfig;
use neuron_core::math::Matrix;

use super::*;

fn camera() -> Camera {
    let mut cam = Camera::new(Surface::new(800, 600));
    cam.set_viewport([0, 0, 799, 599]);
    cam.set_world(Matrix::IDENTITY, Vector::new(10.0, 20.0, 30.0));
    cam
}

fn world() -> World {
    World::new(Arc::new(GameData::default()), WorldConfig::default())
}

#[test]
fn the_cursor_ray_at_the_centre_runs_down_the_view_axis() {
    let cam = camera();
    let centre = (
        neuron_core::num::trunc_to_i32(f64::from(cam.screen_center_x)),
        neuron_core::num::trunc_to_i32(f64::from(cam.screen_center_y)),
    );
    let p = along_cursor(&cam, centre, 100.0);
    assert!(
        (p.x - 10.0).abs() < 1e-3 && (p.y - 20.0).abs() < 1e-3,
        "{p:?}"
    );
    assert!((p.z - (30.0 - 100.0)).abs() < 1e-3, "{p:?}");
    // Off centre the point stays at the reach from the camera.
    let p = along_cursor(&cam, (700, 100), 100.0);
    let d = ((p.x - 10.0).powi(2) + (p.y - 20.0).powi(2) + (p.z - 30.0).powi(2)).sqrt();
    assert!((d - 100.0).abs() < 1e-3, "{d}");
}

#[test]
fn an_empty_world_has_no_ray_hit_markers_or_aim() {
    let mut world = world();
    let cam = camera();
    let hit = camera_ray_pick(&world, &cam, 1, (400.0, 300.0), None, true);
    assert_eq!(hit, CameraRayHit::default());
    let objects = ClientObjects::default();
    assert!(
        collect_lead_markers(&mut world, None, &cam, Surface::new(800, 600), &objects).is_empty()
    );
    let frame = AimFrame {
        player: None,
        camera: &cam,
        surface: Surface::new(800, 600),
        cursor: (400, 300),
        auto_aim_5: false,
        objects: &objects,
    };
    assert_eq!(update_aim_point(&mut world, &frame, &[], &hit), None);
}
