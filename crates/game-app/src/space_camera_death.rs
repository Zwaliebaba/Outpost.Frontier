//! The death camera (`space_camera_death.cpp`, `FDeathCamera`; P6.1): where
//! the view goes when the player's ship is destroyed. For 1.5 s it shakes,
//! two random turns a frame that fade with the square of the time left, and
//! drifts on along the ship's last velocity while the drift dies away; then
//! it is finished, and the client says that the ship is lost.

use game_sim::object::{ObjHandle, World};
use neuron_core::math::{Matrix, Vector};
use neuron_core::rng::CrtRand;

use crate::space_camera::GameCamera;

/// The drift's speed factor as the camera is armed.
const DRIFT_SPEED: f32 = 1.0;
/// `kDeathShakeDuration`.
const DURATION: f32 = 1.5;
/// `kDeathDriftDamping`, the constructor's and a ship's in an atmosphere.
const DAMPING: f32 = 0.85;
/// The damping `SpaceAppArmDeathCamera` writes.
const ARMED_DAMPING: f32 = 0.5;
/// `kDeathMaxDriftSpeed`, the constructor's.
const MAX_DRIFT: f32 = 100.0;
/// The drift's limit as the camera is armed: near a solar, and in the open.
const MAX_DRIFT_NEAR: f32 = 100.0;
const MAX_DRIFT_OPEN: f32 = 200.0;
/// `kDeathShipMaxDriftSpeed`: a ship's in an atmosphere.
const MAX_DRIFT_ATMOSPHERE: f32 = 50.0;
/// `kShakeWindowSeconds`: the shake dies away over two seconds.
const SHAKE_WINDOW: f32 = 2.0;
/// `kShakeTimeScale`.
const SHAKE_TIME_SCALE: f32 = 0.5;
/// `kShakeAmplitudeScale`.
const SHAKE_AMPLITUDE: f64 = 0.03;
/// `kRandToUnit`.
const RAND_TO_UNIT: f32 = 1.0 / 32768.0;

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// `FDeathCamera`'s own fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeathCamera {
    /// +0x104 the drift's direction: the ship's velocity, limited.
    pub drift_direction: Vector,
    /// +0x110 the orientation the shake turns, row-major.
    pub shake: [f32; 9],
    /// +0x134 where the drift has come to.
    pub drift_position: Vector,
    /// +0x140 the drift's speed factor.
    pub drift_speed: f32,
    /// +0x144 the time left; 0 is finished.
    pub timer: f32,
    /// +0x148 the camera's time.
    pub duration: f32,
    /// +0x14c the drift's damping per second.
    pub damping: f32,
    /// +0x150 the drift's limit.
    pub max_drift: f32,
}

impl Default for DeathCamera {
    /// `DeathCameraConstruct`: four numbers; the rest is 0.
    fn default() -> Self {
        Self {
            drift_direction: Vector::ZERO,
            shake: [0.0; 9],
            drift_position: Vector::ZERO,
            drift_speed: DRIFT_SPEED,
            timer: 0.0,
            duration: DURATION,
            damping: DAMPING,
            max_drift: MAX_DRIFT,
        }
    }
}

impl DeathCamera {
    /// `SpaceAppArmDeathCamera`'s part: from the view the player had (the
    /// sound listener's camera), its time started; `near` a solar the drift
    /// is slower.
    pub fn arm(&mut self, cam: &mut GameCamera, orientation: Matrix, at: Vector, near: bool) {
        self.max_drift = if near { MAX_DRIFT_NEAR } else { MAX_DRIFT_OPEN };
        self.damping = ARMED_DAMPING;
        cam.camera.set_world(orientation, at);
        self.shake = orientation.to_words();
        self.drift_position = at;
        self.timer = self.duration;
        self.drift_speed = DRIFT_SPEED;
    }

    /// `DeathCameraAttach` (slot 0x58): the drift along the object's
    /// velocity, no faster than the limit; along -X without one.
    pub fn attach(&mut self, cam: &mut GameCamera, world: &World, object: Option<ObjHandle>) {
        cam.attach(object);
        let Some((h, o)) = object.and_then(|h| Some((h, world.get(h)?))) else {
            self.drift_direction = Vector::new(-1.0, 0.0, 0.0);
            return;
        };
        if o.as_ship().is_some_and(|s| s.atmosphere_solar.is_some()) {
            self.max_drift = MAX_DRIFT_ATMOSPHERE;
            self.damping = DAMPING;
        }
        let v = world.velocity(h);
        self.drift_direction = v;
        let length = ((e(v.x) * e(v.x) + e(v.y) * e(v.y)) + e(v.z) * e(v.z)).sqrt();
        if length > e(self.max_drift) {
            let (inverse, cap) = (1.0 / length, e(self.max_drift));
            let (y, z) = (r(inverse * e(v.y)), r(inverse * e(v.z)));
            self.drift_direction =
                Vector::new(r(inverse * e(v.x) * cap), r(e(y) * cap), r(e(z) * cap));
        }
    }

    /// `DeathCameraIsFinished` (slot 0x60): the time is up (exactly 0).
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.timer == 0.0
    }

    /// `DeathCameraUpdate(dt)` (slot 0x6c): nothing once finished.
    pub fn update(&mut self, cam: &mut GameCamera, rand: &mut CrtRand, dt: f32) {
        if self.is_finished() {
            return;
        }
        if self.timer > 0.0 {
            let left = e(self.timer) - e(dt);
            self.timer = if left < 0.0 { 0.0 } else { r(left) };
        }
        let elapsed = e(self.duration) - e(self.timer);
        if elapsed < e(SHAKE_WINDOW) {
            let scaled = (e(SHAKE_WINDOW) - elapsed) * e(SHAKE_TIME_SCALE);
            let amplitude = r(scaled * scaled * SHAKE_AMPLITUDE);
            let angle = shake_angle(rand, amplitude);
            turn_about_y(&mut self.shake, r(angle.cos()), angle.sin());
            let angle = shake_angle(rand, amplitude);
            turn_about_z(&mut self.shake, r(angle.cos()), angle.sin());
        }
        let speed = e(self.drift_speed) - e(dt) * e(self.damping);
        self.drift_speed = if speed < 0.0 { 0.0 } else { r(speed) };
        let step = e(dt) * e(self.drift_speed);
        let (direction, at) = (self.drift_direction, self.drift_position);
        let (y, z) = (r(step * e(direction.y)), r(step * e(direction.z)));
        self.drift_position = Vector::new(
            r(step * e(direction.x) + e(at.x)),
            r(e(y) + e(at.y)),
            r(e(z) + e(at.z)),
        );
        cam.camera
            .set_world(Matrix::from_words(self.shake), self.drift_position);
    }
}

/// `RandomShakeAngle`: between `-amplitude` and `amplitude`.
fn shake_angle(rand: &mut CrtRand, amplitude: f32) -> f64 {
    let low = -amplitude;
    let fraction = f64::from(rand.rand()) * e(RAND_TO_UNIT);
    fraction * (e(amplitude) - e(low)) + e(low)
}

/// `RotateRowsAboutY`: the rows 0 and 2.
fn turn_about_y(m: &mut [f32; 9], cosine: f32, sine: f64) {
    for i in 0..3 {
        let (a, b) = (e(m[i]), e(m[i + 6]));
        m[i] = r(sine * b + a * e(cosine));
        m[i + 6] = r(e(cosine) * b - a * sine);
    }
}

/// `RotateRowsAboutZ`: the rows 0 and 1.
fn turn_about_z(m: &mut [f32; 9], cosine: f32, sine: f64) {
    for i in 0..3 {
        let (a, b) = (e(m[i]), e(m[i + 3]));
        m[i] = r(e(cosine) * a - sine * b);
        m[i + 3] = r(e(cosine) * b + a * sine);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::ui::widescreen::Surface;

    const DT: f32 = 1.0 / 30.0;

    /// Armed at a pose, it drifts on for its second and a half with the
    /// speed dying away, shakes less and less, and stops where it is.
    #[test]
    fn it_shakes_and_drifts_until_its_time_is_up() {
        let mut cam = GameCamera::new(Surface::new(1024, 768));
        let mut death = DeathCamera::default();
        assert!(death.is_finished(), "never armed");
        death.arm(
            &mut cam,
            Matrix::IDENTITY,
            Vector::new(10.0, 0.0, 0.0),
            false,
        );
        death.drift_direction = Vector::new(0.0, 0.0, -60.0);
        let mut rand = CrtRand::with_seed(1);
        let mut frames = 0;
        let mut steps = Vec::new();
        while !death.is_finished() {
            let before = cam.camera.world_pos;
            death.update(&mut cam, &mut rand, DT);
            steps.push(before.z - cam.camera.world_pos.z);
            frames += 1;
            assert!(frames < 100);
        }
        assert!((45..=46).contains(&frames), "1.5 s at 30 fps: {frames}");
        // The first step at almost the full speed, the last at a quarter.
        assert!((steps[0] - 60.0 * DT * (1.0 - 0.5 * DT)).abs() < 1e-3);
        assert!(steps.windows(2).all(|w| w[1] < w[0]));
        assert_eq!(cam.camera.world_pos.x, 10.0);
        // The turns are small and keep the rows' lengths.
        let m = cam.camera.world.to_words();
        assert_ne!(m, Matrix::IDENTITY.to_words());
        for row in m.chunks(3) {
            let length: f32 = row.iter().map(|v| v * v).sum();
            assert!((length - 1.0).abs() < 1e-4, "{m:?}");
        }
        let still = (cam, rand);
        death.update(&mut cam, &mut rand, DT);
        assert_eq!(
            (cam.camera.world_pos, rand),
            (still.0.camera.world_pos, still.1)
        );
    }
}
