//! The death camera (`space_camera_death.cpp`, `FDeathCamera`; PT85): the
//! view when the player's ship is destroyed. It stays where the last
//! camera was, shakes, drifts along the ship's last velocity and is
//! finished when its time runs out, which opens the ship-lost message
//! ([`crate::space_state::update`]). `SpaceAppArmDeathCamera`'s other
//! parts are [`crate::space_state::SpaceApp::arm_death_camera`].

use neuron_core::math::{Matrix, Vector};
use neuron_core::rng::CrtRand;

use crate::space_camera::GameCamera;

/// `kShakeWindowSeconds`: the shake lives in the first two seconds.
const SHAKE_WINDOW: f64 = 2.0;
/// `kShakeAmplitudeScale`.
const SHAKE_AMPLITUDE: f64 = 0.03;
/// `kRandToUnit`: 1/32768.
const RAND_TO_UNIT: f64 = 3.051_757_812_5e-5;
/// `kDeathShipMaxDriftSpeed`, for a ship inside an atmosphere.
const ATMOSPHERE_MAX_DRIFT: f32 = 50.0;
/// `kDeathDriftDamping`.
const DRIFT_DAMPING: f32 = 0.85;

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
    /// The orientation the shake turns.
    pub orientation: Matrix,
    /// The drift's velocity.
    pub direction: Vector,
    /// The drifting position.
    pub position: Vector,
    /// How much of `direction` a second moves it, decaying.
    pub drift_speed: f32,
    /// `drift_speed`'s loss a second.
    pub drift_damping: f32,
    /// `direction`'s greatest length.
    pub max_drift: f32,
    /// The time left; 0 is finished.
    pub timer: f32,
    /// The time an armed camera runs.
    pub duration: f32,
}

impl Default for DeathCamera {
    /// `DeathCameraConstruct`, with the time left at 0 (the C++ leaves it
    /// unset until the camera is armed).
    fn default() -> Self {
        Self {
            orientation: Matrix::IDENTITY,
            direction: Vector::ZERO,
            position: Vector::ZERO,
            drift_speed: 1.0,
            drift_damping: DRIFT_DAMPING,
            max_drift: 100.0,
            timer: 0.0,
            duration: 1.5,
        }
    }
}

/// The ship an attached death camera reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeathShip {
    /// Its velocity.
    pub velocity: Vector,
    /// It is a ship inside an atmosphere (`CShip::AtmosphereSolar`).
    pub in_atmosphere: bool,
}

impl DeathCamera {
    /// `SpaceAppArmDeathCamera`'s camera part: from the listener camera's
    /// frame, with the drift capped at 100 when something is close
    /// (`crowded`), else at 200.
    pub fn arm(&mut self, orientation: Matrix, position: Vector, crowded: bool) {
        self.max_drift = if crowded { 100.0 } else { 200.0 };
        self.drift_damping = 0.5;
        self.orientation = orientation;
        self.position = position;
        self.timer = self.duration;
        self.drift_speed = 1.0;
    }

    /// `DeathCameraAttach`'s own part: the drift along the ship's velocity,
    /// capped; along −X without a ship.
    pub fn attach(&mut self, ship: Option<DeathShip>) {
        let Some(ship) = ship else {
            self.direction = Vector::new(-1.0, 0.0, 0.0);
            return;
        };
        if ship.in_atmosphere {
            self.max_drift = ATMOSPHERE_MAX_DRIFT;
            self.drift_damping = DRIFT_DAMPING;
        }
        let v = ship.velocity;
        self.direction = v;
        let length = ((e(v.x) * e(v.x) + e(v.y) * e(v.y)) + e(v.z) * e(v.z)).sqrt();
        if length > e(self.max_drift) {
            let inv = 1.0 / length;
            let cap = e(self.max_drift);
            self.direction = Vector::new(
                r(inv * e(v.x) * cap),
                r(e(r(inv * e(v.y))) * cap),
                r(e(r(inv * e(v.z))) * cap),
            );
        }
    }

    /// `DeathCameraIsFinished`: the time left is exactly 0.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.timer == 0.0
    }

    /// `DeathCameraUpdate(dt)`: nothing once finished. The time runs down;
    /// in its first two seconds the view turns about y and then z by a
    /// random angle each (a `rand()` each), less and less; the drift slows
    /// and moves the camera one step.
    pub fn update(&mut self, cam: &mut GameCamera, rand: &mut CrtRand, dt: f32) {
        if self.is_finished() {
            return;
        }
        if self.timer > 0.0 {
            let left = e(self.timer) - e(dt);
            self.timer = if left < 0.0 { 0.0 } else { r(left) };
        }
        let elapsed = e(self.duration) - e(self.timer);
        if elapsed < SHAKE_WINDOW {
            let scaled = (SHAKE_WINDOW - elapsed) * 0.5;
            let amplitude = r(scaled * scaled * SHAKE_AMPLITUDE);
            let mut angle = || {
                let low = -e(amplitude);
                f64::from(rand.rand()) * RAND_TO_UNIT * (e(amplitude) - low) + low
            };
            let (y, z) = (angle(), angle());
            let m = &mut self.orientation.m;
            // `RotateRowsAboutY`: rows 0 and 2.
            let (cos, sin) = (e(r(y.cos())), y.sin());
            for i in 0..3 {
                let (a, b) = (e(m[0][i]), e(m[2][i]));
                m[0][i] = r(sin * b + a * cos);
                m[2][i] = r(cos * b - a * sin);
            }
            // `RotateRowsAboutZ`: rows 0 and 1.
            let (cos, sin) = (e(r(z.cos())), z.sin());
            for i in 0..3 {
                let (a, b) = (e(m[0][i]), e(m[1][i]));
                m[0][i] = r(cos * a - sin * b);
                m[1][i] = r(cos * b + a * sin);
            }
        }
        let speed = e(self.drift_speed) - e(dt) * e(self.drift_damping);
        self.drift_speed = if speed < 0.0 { 0.0 } else { r(speed) };
        let step = e(dt) * e(self.drift_speed);
        let d = self.direction;
        let p = self.position;
        self.position = Vector::new(
            r(step * e(d.x) + e(p.x)),
            r(e(r(step * e(d.y))) + e(p.y)),
            r(e(r(step * e(d.z))) + e(p.z)),
        );
        cam.camera.set_world(self.orientation, self.position);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuron_client::ui::widescreen::Surface;

    /// Armed in the open and following a ship at 300 along z: the drift is
    /// capped at 200, slows by half its speed a second, the view shakes by
    /// two draws a frame and the camera is finished after 1.5 s, where it
    /// stays.
    #[test]
    fn it_shakes_drifts_and_finishes() {
        let mut cam = GameCamera::new(Surface::new(1024, 768));
        let mut rand = CrtRand::default();
        let mut death = DeathCamera::default();
        assert!(death.is_finished(), "not armed");
        death.arm(Matrix::IDENTITY, Vector::new(0.0, 0.0, 10.0), false);
        death.attach(Some(DeathShip {
            velocity: Vector::new(0.0, 0.0, -300.0),
            in_atmosphere: false,
        }));
        assert_eq!(death.direction, Vector::new(0.0, 0.0, -200.0));
        let mut frames = 0;
        while !death.is_finished() {
            let mut drawn = rand.clone();
            death.update(&mut cam, &mut rand, 1.0 / 30.0);
            let _ = (drawn.rand(), drawn.rand());
            assert_eq!(drawn, rand, "two draws a frame");
            frames += 1;
            assert!(frames < 60);
        }
        assert!((45..=46).contains(&frames), "{frames} frames");
        // ∫ 200 (1 − t/2) dt over 1.5 s is 187.5; the steps lag a little.
        let gone = 10.0 - cam.camera.world_pos.z;
        assert!((180.0..190.0).contains(&gone), "{gone}");
        assert_ne!(cam.camera.world, Matrix::IDENTITY, "it shook");
        let (at, before) = (cam.camera.world_pos, rand.clone());
        death.update(&mut cam, &mut rand, 1.0 / 30.0);
        assert_eq!((cam.camera.world_pos, rand), (at, before), "it stays");
    }

    /// The caps: 100 with something close, 50 inside an atmosphere (with
    /// the slower damping), a slow ship's own velocity, and −X without a
    /// ship.
    #[test]
    fn the_drift_is_capped() {
        let fast = DeathShip {
            velocity: Vector::new(0.0, 0.0, -300.0),
            in_atmosphere: false,
        };
        let mut death = DeathCamera::default();
        death.arm(Matrix::IDENTITY, Vector::ZERO, true);
        death.attach(Some(fast));
        assert_eq!(death.direction, Vector::new(0.0, 0.0, -100.0));
        assert_eq!(death.drift_damping, 0.5);
        death.attach(Some(DeathShip {
            in_atmosphere: true,
            ..fast
        }));
        assert_eq!(death.direction, Vector::new(0.0, 0.0, -50.0));
        assert_eq!(death.drift_damping, 0.85);
        let slow = Vector::new(3.0, 0.0, 0.0);
        death.attach(Some(DeathShip {
            velocity: slow,
            in_atmosphere: false,
        }));
        assert_eq!(death.direction, slow);
        death.attach(None);
        assert_eq!(death.direction, Vector::new(-1.0, 0.0, 0.0));
    }
}
