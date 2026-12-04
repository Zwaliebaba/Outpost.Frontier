//! The docking camera (`space_camera_docking.cpp`, `FDockingCamera`; work
//! package P5.4b): where the player's landing at a dock puts the view
//! (`FClientShipGameobj::RequestLand`): the dock's `HPDockCamA` hardpoint
//! (`SetDockingCameraTransform`), from where it turns to follow the
//! player's ship, and its fade out timed to end with the landing's run
//! (`BeginDockingCameraSequence(3.0f)`).
//!
//! What the camera asks of the client goes out through the script
//! camera's [`ScriptEffects`]: the letterbox target and the fade out.

use neuron_core::math::Vector;

use crate::space_camera::GameCamera;
use crate::space_camera_script::{LETTERBOX_SPEED, ScriptEffect, ScriptEffects};

/// `kDockingElapsedSeed`: the sequence's clock starts at a tenth of a
/// second.
const ELAPSED_SEED: f32 = 0.1;

/// `FDockingCamera`'s own fields.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DockingCamera {
    /// The fade out is armed.
    pub fade_pending: bool,
    /// The sequence's length.
    pub total: f32,
    /// The sequence's clock.
    pub elapsed: f32,
}

impl DockingCamera {
    /// `DockingCameraActivate`'s own part: the bars in
    /// (`SetLetterboxTarget(1, 3)`) and the fade disarmed (the times kept).
    pub fn activate(&mut self, effects: &mut ScriptEffects) {
        effects.push(ScriptEffect::Letterbox {
            target: 1.0,
            speed: LETTERBOX_SPEED,
        });
        self.fade_pending = false;
    }

    /// `DockingCameraDeactivate`: the bars out and the fade disarmed.
    pub fn deactivate(&mut self, effects: &mut ScriptEffects) {
        effects.push(ScriptEffect::Letterbox {
            target: 0.0,
            speed: LETTERBOX_SPEED,
        });
        self.fade_pending = false;
    }

    /// `DockingCameraBeginSequence(seconds)`: the fade armed, the sequence
    /// `seconds` long, its clock at 0.1 s.
    pub fn begin_sequence(&mut self, seconds: f32) {
        self.fade_pending = true;
        self.total = seconds;
        self.elapsed = ELAPSED_SEED;
    }

    /// `DockingCameraUpdate(dt)`. With the player's ship (`ship`, its
    /// position), the camera keeps its position and turns to it
    /// (`LookMatrixYup` of the ship less the camera). Then, armed, the
    /// clock runs by `dt`; once the sequence's remaining time is below the
    /// fade's duration (`GetFadeDuration`, `fade_duration`) the fade is
    /// disarmed and `FadeOut` asked for.
    pub fn update(
        &mut self,
        cam: &mut GameCamera,
        ship: Option<Vector>,
        dt: f32,
        fade_duration: f32,
        effects: &mut ScriptEffects,
    ) {
        if let Some(at) = ship {
            let p = cam.camera.world_pos;
            let direction = Vector::new(
                (f64::from(at.x) - f64::from(p.x)) as f32,
                (f64::from(at.y) - f64::from(p.y)) as f32,
                (f64::from(at.z) - f64::from(p.z)) as f32,
            );
            let look = game_sim::ai::dock::look_matrix_yup(direction);
            cam.camera.set_world(look, p);
        }
        if !self.fade_pending {
            return;
        }
        let sum = f64::from(dt) + f64::from(self.elapsed);
        self.elapsed = sum as f32;
        let remaining = f64::from(self.total) - sum;
        // Only an ordered "less" starts the fade.
        if remaining.partial_cmp(&f64::from(fade_duration)) != Some(std::cmp::Ordering::Less) {
            return;
        }
        self.fade_pending = false;
        effects.push(ScriptEffect::FadeOut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::ui::widescreen::Surface;
    use neuron_core::math::Matrix;

    /// The 3 s sequence with a 1 s fade: the clock starts at 0.1 s, the fade
    /// out is asked for once, on the frame the remaining time drops below 1
    /// s; meanwhile the camera stays put and turns to the ship.
    #[test]
    fn the_fade_out_ends_with_the_sequence() {
        let mut cam = GameCamera::new(Surface::new(1024, 768));
        cam.camera
            .set_world(Matrix::IDENTITY, Vector::new(0.0, 0.0, 100.0));
        let mut docking = DockingCamera::default();
        let mut effects = ScriptEffects::new();
        docking.activate(&mut effects);
        assert_eq!(
            effects,
            [ScriptEffect::Letterbox {
                target: 1.0,
                speed: 3.0
            }]
        );
        effects.clear();
        docking.begin_sequence(3.0);
        let mut fade_frame = None;
        for frame in 0..90 {
            docking.update(&mut cam, Some(Vector::ZERO), 1.0 / 30.0, 1.0, &mut effects);
            if fade_frame.is_none() && effects.contains(&ScriptEffect::FadeOut) {
                fade_frame = Some(frame);
            }
        }
        // 0.1 + n/30 > 2.0 first at n = 58 (the 58th update, index 57).
        assert_eq!(fade_frame, Some(57));
        assert_eq!(effects, [ScriptEffect::FadeOut], "once");
        assert_eq!(
            cam.camera.world_pos,
            Vector::new(0.0, 0.0, 100.0),
            "it stays"
        );
        // Looking down −Z at the ship below along −Z.
        let m = cam.camera.world.m;
        assert!((m[2][2] - 1.0).abs() < 1e-6, "{m:?}");
        docking.deactivate(&mut effects);
        assert!(!docking.fade_pending);
    }
}
