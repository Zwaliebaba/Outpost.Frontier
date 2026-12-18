//! The rear-view camera (`space_camera_rear.cpp`, `FRearViewCamera`; work
//! package P5.7, D2045): with a watched ship, the ship's orientation turned
//! by pi about its y axis, shaken as the HUD cameras are, and placed at the
//! view position through that orientation from the ship; then the HUD
//! camera's update.
//!
//! Not here: the cockpit file's `[RearViewCamera]` `view_position`
//! (`RearViewCameraLoad`), which the port does not read, as it reads no
//! cockpit file; the constructor's position is the one the game data's
//! only such section gives.

use game_sim::object::ObjectKind;
use neuron_core::math::{Vector, transform_matrix};

use crate::space_camera::GameCamera;
use crate::space_camera_third::ChaseCx;

/// `.rdata 0x005dbf48`: `(double)(float)pi`, the turn of the rear view.
const REAR_VIEW_YAW: f64 = 3.141_592_741_012_573_2;

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// `FRearViewCamera` +0x100: the view position in the ship's turned frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RearViewCamera {
    pub view_position: Vector,
}

impl Default for RearViewCamera {
    /// `RearViewCameraConstruct`: `(0, 5, 20)`.
    fn default() -> Self {
        Self {
            view_position: Vector::new(0.0, 5.0, 20.0),
        }
    }
}

impl RearViewCamera {
    /// `RearViewCameraUpdate` (slot 0x6c): with a watched ship, its
    /// orientation's rows turned (`x' = x cos - z sin`, `z' = x sin + z
    /// cos`, each stored as a float), the shake applied
    /// (`HudCameraApplyShake`), and the camera at the ship's position plus
    /// the view position through the shaken orientation (each sum stored);
    /// then the HUD camera's update.
    pub fn update(&self, cam: &mut GameCamera, cx: &mut ChaseCx<'_>, dt: f32) {
        let view = cam
            .watched
            .filter(|h| cx.world.get(*h).is_some_and(|o| o.kind == ObjectKind::Ship))
            .and_then(|h| cx.world.inspect(h));
        if let Some(view) = view {
            let mut orientation = view.orientation;
            let (cos, sin) = (REAR_VIEW_YAW.cos(), REAR_VIEW_YAW.sin());
            for row in &mut orientation.m {
                let x = e(row[0]);
                let z = e(row[2]);
                row[0] = r(x * cos - sin * z);
                row[2] = r(x * sin + cos * z);
            }
            cx.shake.apply(&mut orientation, true, cx.hits, cx.rand);
            let offset = transform_matrix(&orientation, self.view_position);
            let position = Vector::new(
                r(e(offset.x) + e(view.position.x)),
                r(e(offset.y) + e(view.position.y)),
                r(e(offset.z) + e(view.position.z)),
            );
            cam.camera.set_world(orientation, position);
        }
        cam.update(dt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_constructor_sits_behind_and_above() {
        assert_eq!(
            RearViewCamera::default().view_position,
            Vector::new(0.0, 5.0, 20.0)
        );
    }

    /// The turn by pi flips the rows' x and z (to the float rounding of
    /// the reference's pi).
    #[test]
    fn the_yaw_flips_x_and_z() {
        let (cos, sin) = (REAR_VIEW_YAW.cos(), REAR_VIEW_YAW.sin());
        assert_eq!(r(cos), -1.0);
        assert!(sin.abs() < 1e-7);
    }
}
