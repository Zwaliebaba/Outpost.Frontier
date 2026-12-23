//! Walk mode in base rooms, the C++ client's port-only feature (decision
//! O7, work package P6.3): the arithmetic of `base_walk_math.h`. The player
//! walks the room with W, A, S and D (Shift runs), turns with the right
//! mouse button and orbits the camera with the left one; the interface
//! fades out while they look around.
//!
//! The panel with walk mode's toggle, and the toggle's place beside the
//! room toolbar, are [`super::base_walk`]'s. Nothing calls this yet: the
//! controller (`base_walk.cpp`), which takes the room's player character
//! and camera, comes next.

use neuron_core::num::trunc_to_i32;

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// `std::remainder(x, y)`: `x` less the nearest multiple of `y`, the even
/// one of two as near. Exact in `f64` for `f32` arguments of this size.
fn remainder(x: f32, y: f32) -> f32 {
    let (x, y) = (e(x), e(y).abs());
    let mut rest = x.abs() % (2.0 * y);
    if rest > y {
        rest -= 2.0 * y;
    }
    // Now in `(-y, y]`, a whole even number of `y` away.
    if rest > y / 2.0 {
        rest -= y;
    } else if rest < -y / 2.0 {
        rest += y;
    }
    r(if x < 0.0 { -rest } else { rest })
}

/// `EBaseWalkLookMode`: what a held mouse button does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LookMode {
    #[default]
    None,
    /// The left button: the camera turns about the player.
    Orbit,
    /// The right button: the player turns with the camera.
    Steer,
}

/// `FBaseWalkMouseLook`: which button looks around.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseLook {
    /// The buttons of the last frame (1 left, 2 right).
    pub previous_buttons: u32,
    left_blocked: bool,
}

impl MouseLook {
    /// The frame's mode. A left press on something to click (`target`), or
    /// while looking is not `available`, keeps the left button out until it
    /// is released; the right button comes first when both are held.
    pub fn update(&mut self, buttons: u32, available: bool, target: bool) -> LookMode {
        let left = buttons & 1 != 0;
        if !left {
            self.left_blocked = false;
        } else if self.previous_buttons & 1 == 0 {
            self.left_blocked = !available || target;
        }
        self.previous_buttons = buttons;
        if !available {
            LookMode::None
        } else if buttons & 2 != 0 {
            LookMode::Steer
        } else if left && !self.left_blocked {
            LookMode::Orbit
        } else {
            LookMode::None
        }
    }
}

/// `FBaseWalkInterfaceFade`: the interface goes in a second of looking
/// around and is back at once after it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InterfaceFade {
    elapsed: f32,
}

impl InterfaceFade {
    /// The frame's `dt`, with the interface `hidden` or not.
    pub fn tick(&mut self, dt: f32, hidden: bool) {
        self.elapsed = if hidden {
            r(e(self.elapsed) + e(dt.max(0.0))).min(1.0)
        } else {
            0.0
        };
    }

    /// 1 at the start, 0 after a second, with soft ends.
    #[must_use]
    pub fn opacity(&self) -> f32 {
        let t = e(self.elapsed);
        r(1.0 - t * t * (3.0 - 2.0 * t))
    }
}

/// `FBaseWalkInterfaceFade::FadeColor`: an ARGB colour at `opacity`: its
/// alpha times it, and for an additive draw its channels too, which the
/// alpha does not weaken there.
#[must_use]
pub fn fade_color(argb: u32, opacity: f32, additive: bool) -> u32 {
    let faded = |shift: u32| {
        let channel = f64::from((argb >> shift) & 0xff) * e(opacity);
        trunc_to_i32(channel).cast_unsigned() << shift
    };
    let color = if additive {
        faded(0) | faded(8) | faded(16)
    } else {
        argb & 0x00ff_ffff
    };
    color | faded(24)
}

/// The mouse look's radians for a pixel.
const LOOK_PER_PIXEL: f32 = 0.004;
/// The camera's pitch at the start and its limits.
const START_PITCH: f32 = 0.18;
const PITCH_LIMITS: (f32, f32) = (-0.45, 1.1);
const TWO_PI: f32 = 6.283_185_5;
/// Walking and running, in metres a second.
const WALK_SPEED: f32 = 1.65;
const RUN_SPEED: f32 = 4.2;
/// The camera's distance behind the player and height over the floor.
const CAMERA_DISTANCE: f32 = 3.0;
const CAMERA_HEIGHT: f32 = 1.35;

/// `FBaseWalkPose`: where the player stands and looks. The controller's
/// forward is +z; the characters' models and the cameras face along their
/// own -z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkPose {
    pub position: [f32; 3],
    pub yaw: f32,
    pub camera_yaw: f32,
    pub pitch: f32,
}

impl Default for WalkPose {
    fn default() -> Self {
        WalkPose {
            position: [0.0; 3],
            yaw: 0.0,
            camera_yaw: 0.0,
            pitch: START_PITCH,
        }
    }
}

impl WalkPose {
    /// The pose of a character standing at `position` with `orientation`
    /// (row-major), the camera behind it (`AcquirePlayer`).
    #[must_use]
    pub fn standing(position: [f32; 3], orientation: &[f32; 9]) -> Self {
        let yaw = r(e(orientation[2]).atan2(e(orientation[8])));
        WalkPose {
            position,
            yaw,
            camera_yaw: yaw,
            pitch: START_PITCH,
        }
    }

    /// The mouse moved by `dx`, `dy` pixels: the camera turns, and with
    /// `turn_character` the player with it.
    pub fn look(&mut self, dx: f32, dy: f32, turn_character: bool) {
        let turned = r(e(self.camera_yaw) - e(dx) * e(LOOK_PER_PIXEL));
        self.camera_yaw = remainder(turned, TWO_PI);
        if turn_character {
            self.yaw = self.camera_yaw;
        }
        let pitch = r(e(self.pitch) + e(dy) * e(LOOK_PER_PIXEL));
        self.pitch = pitch.clamp(PITCH_LIMITS.0, PITCH_LIMITS.1);
    }

    /// A step of `dt` seconds along the keys' direction (each of `forward`
    /// and `strafe` -1, 0 or 1), as fast along a diagonal as straight on.
    /// Answers whether the player moved.
    pub fn step(&mut self, forward: f32, strafe: f32, running: bool, dt: f32) -> bool {
        let (f, s) = (e(forward), e(strafe));
        let length = r((f * f + s * s).sqrt());
        if length == 0.0 || dt <= 0.0 {
            return false;
        }
        let speed = if running { RUN_SPEED } else { WALK_SPEED };
        let distance = e(r(e(speed) * e(dt) / e(length)));
        let (sin, cos) = sin_cos(self.yaw);
        self.position[0] = r(e(self.position[0]) + (sin * f - cos * s) * distance);
        self.position[2] = r(e(self.position[2]) + (cos * f + sin * s) * distance);
        true
    }

    /// The character's orientation, row-major.
    #[must_use]
    pub fn character_orientation(&self) -> [f32; 9] {
        let (sin, cos) = sin_cos(self.yaw);
        let (sin, cos) = (r(sin), r(cos));
        [-cos, 0.0, -sin, 0.0, 1.0, 0.0, sin, 0.0, -cos]
    }

    /// The room camera's transform: its orientation (row-major), then its
    /// position behind and above the player.
    #[must_use]
    pub fn camera_transform(&self) -> [f32; 12] {
        let (sin, cos) = sin_cos(self.camera_yaw);
        let (sin_pitch, cos_pitch) = sin_cos(self.pitch);
        let matrix = [
            r(-cos),
            r(sin * sin_pitch),
            r(-sin * cos_pitch),
            0.0,
            r(cos_pitch),
            r(sin_pitch),
            r(sin),
            r(cos * sin_pitch),
            r(-cos * cos_pitch),
        ];
        let behind = |i: usize| e(matrix[i]) * e(CAMERA_DISTANCE);
        let mut out = [0.0; 12];
        out[..9].copy_from_slice(&matrix);
        out[9] = r(e(self.position[0]) + behind(2));
        out[10] = r(e(self.position[1]) + e(CAMERA_HEIGHT) + behind(5));
        out[11] = r(e(self.position[2]) + behind(8));
        out
    }
}

/// `std::sin` and `std::cos` of a `float`, each rounded to one.
fn sin_cos(angle: f32) -> (f64, f64) {
    let (sin, cos) = e(angle).sin_cos();
    (e(r(sin)), e(r(cos)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn the_buttons_look_around() {
        let mut look = MouseLook::default();
        assert_eq!(look.update(0, true, false), LookMode::None);
        assert_eq!(look.update(1, true, false), LookMode::Orbit);
        // The right button comes first, and the left one goes on after it.
        assert_eq!(look.update(3, true, false), LookMode::Steer);
        assert_eq!(look.update(1, true, false), LookMode::Orbit);
        assert_eq!(look.update(0, true, false), LookMode::None);
        // Pressed on a button or a hotspot: a click until it is released.
        assert_eq!(look.update(1, true, true), LookMode::None);
        assert_eq!(look.update(1, true, false), LookMode::None);
        assert_eq!(look.update(0, true, false), LookMode::None);
        // Pressed while a script has the camera: not after it either.
        assert_eq!(look.update(1, false, false), LookMode::None);
        assert_eq!(look.update(1, true, false), LookMode::None);
        assert_eq!(look.update(2, true, false), LookMode::Steer);
    }

    #[test]
    fn the_interface_fades_in_a_second_and_is_back_at_once() {
        let mut fade = InterfaceFade::default();
        assert_eq!(fade.opacity(), 1.0);
        fade.tick(0.5, true);
        assert_eq!(fade.opacity(), 0.5);
        fade.tick(-1.0, true);
        assert_eq!(fade.opacity(), 0.5, "time does not go back");
        fade.tick(2.0, true);
        assert_eq!(fade.opacity(), 0.0);
        fade.tick(0.1, false);
        assert_eq!(fade.opacity(), 1.0);

        assert_eq!(fade_color(0x80ff_4020, 0.5, false), 0x40ff_4020);
        assert_eq!(fade_color(0x80ff_4020, 0.5, true), 0x407f_2010);
        assert_eq!(fade_color(0xffff_ffff, 1.0, true), 0xffff_ffff);
        assert_eq!(fade_color(0xffff_ffff, 0.0, true), 0);
    }

    #[test]
    fn the_player_walks_where_they_face() {
        let mut pose = WalkPose::default();
        assert!(!pose.step(0.0, 0.0, false, 1.0), "no key");
        assert!(!pose.step(1.0, 0.0, false, 0.0), "no time");
        assert!(pose.step(1.0, 0.0, false, 1.0));
        assert_eq!(pose.position, [0.0, 0.0, 1.65], "forward is +z");
        // To the right of +z is -x.
        let mut pose = WalkPose::default();
        assert!(pose.step(0.0, 1.0, true, 1.0));
        assert_eq!(pose.position, [-4.2, 0.0, 0.0]);
        // A diagonal is no faster.
        let mut pose = WalkPose::default();
        assert!(pose.step(1.0, 1.0, false, 1.0));
        let [x, _, z] = pose.position;
        assert!(close(x.hypot(z), 1.65), "{x} {z}");
        // A quarter turn to the left: forward is +x.
        let mut pose = WalkPose {
            yaw: std::f32::consts::FRAC_PI_2,
            ..WalkPose::default()
        };
        assert!(pose.step(1.0, 0.0, false, 1.0));
        assert!(close(pose.position[0], 1.65) && close(pose.position[2], 0.0));
    }

    #[test]
    fn the_mouse_turns_the_camera_and_the_player() {
        let mut pose = WalkPose::default();
        pose.look(100.0, 0.0, false);
        assert!(close(pose.camera_yaw, -0.4));
        assert_eq!(pose.yaw, 0.0, "an orbit leaves the player");
        pose.look(0.0, 0.0, true);
        assert_eq!(pose.yaw, pose.camera_yaw, "steering takes the camera's");
        // The pitch stops at its limits and the yaw stays within a turn.
        pose.look(0.0, 10_000.0, false);
        assert_eq!(pose.pitch, 1.1);
        pose.look(0.0, -10_000.0, false);
        assert_eq!(pose.pitch, -0.45);
        for _ in 0..50 {
            pose.look(100.0, 0.0, false);
            assert!(pose.camera_yaw.abs() <= TWO_PI / 2.0 + 1e-6);
        }
        let turned = remainder(r(-0.4 * 51.0), TWO_PI);
        assert!(close(pose.camera_yaw, turned), "{}", pose.camera_yaw);
    }

    #[test]
    fn the_remainder_is_the_nearest_multiples() {
        for (x, y, want) in [
            (0.0f32, 2.0f32, 0.0f32),
            (0.9, 2.0, 0.9),
            (1.0, 2.0, 1.0),
            (3.0, 2.0, -1.0),
            (-3.0, 2.0, 1.0),
            (5.0, 2.0, 1.0),
            (3.5, 2.0, -0.5),
            (-3.5, 2.0, 0.5),
            (4.0, 2.0, 0.0),
        ] {
            assert_eq!(remainder(x, y), want, "{x} by {y}");
        }
    }

    #[test]
    fn the_camera_stands_behind_the_player_and_looks_at_them() {
        let mut pose = WalkPose::standing(
            [1.0, 2.0, 3.0],
            &WalkPose::default().character_orientation(),
        );
        // The model's -z is the controller's +z.
        assert!(close(pose.yaw.abs(), std::f32::consts::PI));
        pose = WalkPose {
            position: [1.0, 2.0, 3.0],
            pitch: 0.0,
            ..WalkPose::default()
        };
        let camera = pose.camera_transform();
        assert_eq!(camera[9..], [1.0, 3.35, 0.0], "3 m behind, 1.35 m up");
        // Its own -z looks along the player's forward, +z.
        assert_eq!([camera[2], camera[5], camera[8]], [0.0, 0.0, -1.0]);
        // Looking down from above.
        pose.pitch = 1.1;
        let camera = pose.camera_transform();
        assert!(camera[10] > 3.35 && camera[11] > 0.0);
        let rows = |i: usize, j: usize| -> f32 {
            (0..3).map(|k| camera[i * 3 + k] * camera[j * 3 + k]).sum()
        };
        for i in 0..3 {
            for j in 0..3 {
                assert!(close(rows(i, j), if i == j { 1.0 } else { 0.0 }));
            }
        }
    }

    /// Two hundred frames of looking and walking against `base_walk_math.h`
    /// itself, compiled for the x87 and run on the
    /// same input.
    #[test]
    fn a_walk_ends_where_the_cpp_header_ends_it() {
        let mut pose = WalkPose {
            position: [1.0, 2.0, 3.0],
            ..WalkPose::default()
        };
        for i in 0..200_u8 {
            let i = i32::from(i);
            #[allow(clippy::cast_precision_loss)]
            let f = |v: i32| v as f32;
            pose.look(f((i * 37) % 61 - 20), f((i * 17) % 29 - 13), i % 3 == 0);
            pose.step(f(i % 3 - 1), f(i % 2), i % 5 == 0, 1.0 / 30.0);
        }
        let camera = pose.camera_transform();
        let got = [
            pose.position[0],
            pose.position[2],
            pose.yaw,
            pose.camera_yaw,
            pose.pitch,
            camera[0],
            camera[1],
            camera[2],
            camera[9],
            camera[10],
            camera[11],
        ];
        let cpp = [
            0.241_997_96,
            2.241_440_5,
            -1.412_815_1,
            -1.504_815_1,
            0.976_000_1,
            -0.065_933_36,
            -0.826_460_4,
            0.559_120_7,
            1.919_360_2,
            5.834_788_3,
            2.130_605_2,
        ];
        for (got, want) in got.iter().zip(cpp) {
            assert!((got - want).abs() < 2e-6, "{got} for {want}");
        }
    }
}
