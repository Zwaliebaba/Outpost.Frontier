//! The camera-particles effect (`FCameraParticles`, `particle_effect.cpp`;
//! work package P5.6): the white screen flash of the camera-particles
//! factory (`G_CliEffectFactoryCameraParticles`), which a fuse's
//! `start_cam_particles` and the trade lanes start. It draws no particles.
//! The factory also gives the effect's sound a source without a place
//! ([`world_one_shot`]).
//!
//! - **Start** ([`CameraFlash::start`]): the listener camera's distance to
//!   the effect decides. Beyond 3000 m the effect is not made; within
//!   2000 m the flash starts opaque, and between the two its hold is the
//!   0.8 s timer scaled by how far. A made flash fades the screen out to
//!   white over 0.4 s (`FadeOutColoured`).
//! - **Each draw** ([`CameraFlash::tick`]): another camera than the one
//!   that started it holds the timer at 0.8 s. Once the fade is opaque, or
//!   the timer runs out, the screen fades back in from white over 0.4 s
//!   (`FadeInColoured`) and the effect ends.
//!
//! The fades are asked of the client ([`FlashFade`]), which owns the fade
//! (`ClientCore::cinema`); [`CameraFlashes::frame`] applies them after the
//! space update and before the frame's step of the fade.

use neuron_core::math::Vector;

use crate::cinema::FadeToBlack;
use crate::effect_arch::EffectArchDb;
use crate::effect_spawn::{SpawnOptions, wants_particle};
use crate::fx_host::FxHost;

/// `0.4f` (0x005d9a74): each fade's duration; the timer starts at twice it.
pub const FADE_TIME: f32 = 0.4;

/// Within this distance of the listener camera the flash starts opaque.
const NEAR_DISTANCE: f32 = 2000.0;

/// Beyond this distance no flash is made.
const FAR_DISTANCE: f32 = 3000.0;

/// The colour both fades take.
pub const WHITE: [f32; 3] = [1.0, 1.0, 1.0];

/// A fade a flash asks of the client.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlashFade {
    /// `FadeOutColoured(white, 0.4f)`.
    Out,
    /// `FadeInColoured(white, 0.4f, start_opaque)`.
    In {
        /// The flash started close enough to be opaque at once.
        start_opaque: bool,
    },
}

/// One live flash (`FCameraParticles`, 0x78 bytes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraFlash {
    /// +0x6c the hold before the fade back in.
    pub timer: f32,
    /// +0x70 the distance factor was at or below zero.
    pub start_opaque: bool,
    /// +0x74 the listener camera at the start (the space camera's mode
    /// key); `None` without one.
    pub camera: Option<u32>,
}

impl CameraFlash {
    /// `FCameraParticles::Start`: the effect at `at` with the listener
    /// camera `camera` (its key and position); `None` when the camera is
    /// beyond 3000 m (the effect is not made).
    #[must_use]
    pub fn start(at: Vector, camera: Option<(u32, Vector)>) -> Option<Self> {
        let mut flash = Self {
            timer: FADE_TIME + FADE_TIME,
            start_opaque: true,
            camera: camera.map(|(key, _)| key),
        };
        if let Some((_, position)) = camera {
            let dx = position.x - at.x;
            let dy = position.y - at.y;
            let dz = position.z - at.z;
            let distance = (dz * dz + dx * dx + dy * dy).sqrt();
            let factor = (distance - NEAR_DISTANCE) / (FAR_DISTANCE - NEAR_DISTANCE);
            flash.start_opaque = factor <= 0.0;
            if !flash.start_opaque {
                if factor > 1.0 {
                    return None;
                }
                flash.timer *= factor;
            }
        }
        Some(flash)
    }

    /// `FCameraParticles::TickDraw` with the drawing camera `camera` and
    /// whether the fade is opaque: true when the flash fades back in and
    /// ends.
    pub fn tick(&mut self, dt: f32, camera: Option<u32>, fade_opaque: bool) -> bool {
        if self.camera.is_some() && self.camera != camera {
            self.timer = FADE_TIME + FADE_TIME;
        }
        if !fade_opaque {
            // A timer not above zero (or NaN) holds; so does one still
            // above zero after the step.
            if self.timer.is_nan() || self.timer <= 0.0 {
                return false;
            }
            self.timer -= dt;
            if self.timer.is_nan() || self.timer > 0.0 {
                return false;
            }
        }
        true
    }
}

/// `CliCreateEffectWorldOneShotOn` with the camera-particles factory and
/// no companion out: with the `[EFFECTS]` option and a known archetype, the
/// flash at `at` for a named visual effect (the `PARTICLES` option), and
/// the `snd_effect` on a plain source (`CreateClientSoundSource`), which
/// the playing list alone keeps. The factory's light is not made: no
/// effect of the data that comes here has an `lgt_radius`.
pub fn world_one_shot(
    effect: u32,
    at: Vector,
    db: &EffectArchDb,
    options: SpawnOptions,
    flashes: &mut CameraFlashes,
    camera: Option<(u32, Vector)>,
    fx: &mut dyn FxHost,
) {
    if effect == 0 || !options.effects {
        return;
    }
    let Some(arch) = db.find(effect) else {
        return;
    };
    if wants_particle(db, arch, options) {
        flashes.start(at, camera);
    }
    if let Some(id) = arch.snd_effect
        && let Some(source) = fx.create_source_2d()
    {
        fx.set_looping(source, arch.flags & 1 != 0);
        fx.start(source, id, 0);
        fx.release(source);
    }
}

/// The space state's flashes and the fades they asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CameraFlashes {
    /// The live flashes, in the order they started.
    pub flashes: Vec<CameraFlash>,
    /// The fades asked for since the client last took them, in order.
    pub fades: Vec<FlashFade>,
}

impl CameraFlashes {
    /// A flash started at `at`: kept and its fade out asked for, unless
    /// the camera is too far.
    pub fn start(&mut self, at: Vector, camera: Option<(u32, Vector)>) -> bool {
        let Some(flash) = CameraFlash::start(at, camera) else {
            return false;
        };
        self.flashes.push(flash);
        self.fades.push(FlashFade::Out);
        true
    }

    /// The draw walk's ticks: each flash that ends asks for its fade in and
    /// leaves.
    pub fn tick(&mut self, dt: f32, camera: Option<u32>, fade_opaque: bool) {
        let fades = &mut self.fades;
        self.flashes.retain_mut(|f| {
            if f.tick(dt, camera, fade_opaque) {
                fades.push(FlashFade::In {
                    start_opaque: f.start_opaque,
                });
                false
            } else {
                true
            }
        });
    }

    /// One space frame after its update, in `UpdateSpaceState`'s order: the
    /// fades out the update's starts asked for, the scene's draw ticks with
    /// the fades in (with `draws`: the local server's tick is not skipped),
    /// then `UpdateFade` (with `steps`). A fade asked for in a frame so
    /// spends that frame's step (`FadeToBlack::skip_step`) and moves in the
    /// next.
    pub fn frame(
        &mut self,
        fade: &mut FadeToBlack,
        dt: f32,
        camera: Option<u32>,
        draws: bool,
        steps: bool,
    ) {
        if draws {
            self.apply(fade);
            self.tick(dt, camera, fade.opaque());
            self.apply(fade);
        }
        if steps {
            fade.update(dt);
        }
    }

    /// The fades asked for, in order (`FadeOutColoured`, `FadeInColoured`
    /// in white over 0.4 s).
    fn apply(&mut self, fade: &mut FadeToBlack) {
        for request in std::mem::take(&mut self.fades) {
            match request {
                FlashFade::Out => fade.fade_out_coloured(WHITE, FADE_TIME),
                FlashFade::In { start_opaque } => {
                    fade.fade_in_coloured(WHITE, FADE_TIME, start_opaque);
                }
            }
        }
    }

    /// Every flash dropped (the space state's end); the fades asked for
    /// stay for the client.
    pub fn clear(&mut self) {
        self.flashes.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_distance_decides_the_flash() {
        let at = Vector::ZERO;
        let near = CameraFlash::start(at, Some((1, Vector::new(1500.0, 0.0, 0.0)))).unwrap();
        assert!(near.start_opaque);
        assert_eq!(near.timer, 0.8);
        let mid = CameraFlash::start(at, Some((1, Vector::new(2500.0, 0.0, 0.0)))).unwrap();
        assert!(!mid.start_opaque);
        assert!((mid.timer - 0.4).abs() < 1e-6);
        assert!(CameraFlash::start(at, Some((1, Vector::new(3500.0, 0.0, 0.0)))).is_none());
        // No listener camera: opaque, the full hold.
        let none = CameraFlash::start(at, None).unwrap();
        assert!(none.start_opaque && none.camera.is_none());
    }

    #[test]
    fn the_flash_fades_back_in_when_opaque_or_timed_out() {
        let mut flashes = CameraFlashes::default();
        assert!(flashes.start(Vector::ZERO, Some((1, Vector::new(2500.0, 0.0, 0.0)))));
        assert_eq!(flashes.fades, [FlashFade::Out]);
        flashes.tick(0.3, Some(1), false);
        assert_eq!(flashes.flashes.len(), 1, "0.1 s of the hold left");
        flashes.tick(0.3, Some(1), false);
        assert!(flashes.flashes.is_empty());
        assert_eq!(
            flashes.fades,
            [
                FlashFade::Out,
                FlashFade::In {
                    start_opaque: false
                }
            ]
        );
        // An opaque fade ends a flash at once; another camera holds it.
        let mut f = CameraFlash::start(Vector::ZERO, Some((1, Vector::ZERO))).unwrap();
        for _ in 0..10 {
            assert!(
                !f.tick(0.5, Some(2), false),
                "another camera holds the timer"
            );
        }
        assert!(f.tick(0.0, Some(2), true));
    }

    /// The levels `DrawFade` draws from the frame a flash starts: the start
    /// spends its own frame's step, 12 steps of 1/12 follow at 30 frames a
    /// second, the opaque frame's successor turns the fade round and spends
    /// that step too.
    #[test]
    fn a_flash_steps_from_the_frame_after_its_start() {
        let (mut flashes, mut fade) = (CameraFlashes::default(), FadeToBlack::default());
        fade.set_immediate(0.0);
        let camera = Some((1, Vector::ZERO));
        assert!(flashes.start(Vector::ZERO, camera));
        let mut levels = Vec::new();
        for _ in 0..27 {
            flashes.frame(&mut fade, 1.0 / 30.0, Some(1), true, true);
            levels.push((fade.level * 12.0).round() as i32);
        }
        let expected: Vec<i32> = (0..=12).chain((0..=12).rev()).chain([0]).collect();
        assert_eq!(levels, expected);
        assert_eq!(fade.colour, WHITE);
        assert!(flashes.flashes.is_empty() && flashes.fades.is_empty());
        // A frame without a step (the server's tick paused) moves nothing.
        assert!(flashes.start(Vector::ZERO, camera));
        flashes.frame(&mut fade, 1.0 / 30.0, Some(1), true, true);
        flashes.frame(&mut fade, 1.0 / 30.0, Some(1), true, false);
        assert_eq!(fade.level, 0.0);
    }
}
