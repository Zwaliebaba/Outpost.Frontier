//! The client's fade to black (`fade_to_black.cpp`, `Client\cmn\FadeToBlack.cpp`)
//! and the cinematic letterbox (`space_letterbox.cpp`), work package P5.9:
//! the state the scene scripts' sequences, the gameflow's base frame and the
//! location changes drive. The fade's quad and the space camera's viewport
//! are drawn by their callers' passes.
//!
//! The negated compares keep the reference's unordered (NaN) outcomes.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use neuron_client::engine::camera::ViewCamera;
use neuron_core::num::trunc_to_i32;

/// `IsFadeOpaque`'s threshold (`.rdata` double 0.999).
const FADE_OPAQUE: f64 = 0.999;
/// The per-tick clamp (compared as the double 0.1, stored as 0.1f).
const MAX_FADE_STEP: f64 = 0.1;
/// The cinema aspect the bars converge on (0x3feccccd).
const CINEMA_ASPECT: f32 = 1.85;

/// The fade to black (`G_FadeLevel` and its kin).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FadeToBlack {
    /// The cover: 0 clear, 1 black.
    pub level: f32,
    pub target: f32,
    /// Per second.
    pub speed: f32,
    pub duration: f32,
    pub animating: bool,
    /// The frame a fade starts on advances it by nothing.
    pub skip_step: bool,
    pub colour: [f32; 3],
}

impl Default for FadeToBlack {
    /// The image's state: the screen covered and fading in.
    fn default() -> Self {
        FadeToBlack {
            level: 1.0,
            target: 0.0,
            speed: 1.0,
            duration: 1.0,
            animating: true,
            skip_step: false,
            colour: [0.0; 3],
        }
    }
}

impl FadeToBlack {
    /// `IsFadeOpaque`: at or above 0.999.
    #[must_use]
    pub fn opaque(&self) -> bool {
        f64::from(self.level) >= FADE_OPAQUE
    }

    /// `SetFadeTarget(target, speed)`: the fade redirected, the level and
    /// colour as they are.
    pub fn set_target(&mut self, target: f32, speed: f32) {
        self.target = target;
        self.animating = true;
        self.speed = speed;
        self.skip_step = true;
    }

    /// `SetFadeImmediate(level)`: level and target at once, no animation,
    /// the default colour and speed.
    pub fn set_immediate(&mut self, level: f32) {
        self.target = level;
        self.level = level;
        self.duration = 1.0;
        self.animating = false;
        self.colour = [0.0; 3];
        self.speed = 1.0;
    }

    /// `FadeIn(start_opaque)`.
    pub fn fade_in(&mut self, start_opaque: bool) {
        if start_opaque {
            self.level = 1.0;
        }
        self.duration = 1.0;
        self.colour = [0.0; 3];
        self.target = 0.0;
        self.animating = true;
        self.skip_step = true;
        self.speed = 1.0;
    }

    /// `FadeOut`.
    pub fn fade_out(&mut self) {
        self.duration = 1.0;
        self.colour = [0.0; 3];
        self.level = 0.0;
        self.target = 1.0;
        self.animating = true;
        self.skip_step = true;
        self.speed = 1.0;
    }

    /// `FadeInColoured(colour, duration, start_opaque)`: a duration above
    /// 0 is kept; the speed its inverse.
    pub fn fade_in_coloured(&mut self, colour: [f32; 3], duration: f32, start_opaque: bool) {
        if start_opaque {
            self.duration = 1.0;
            self.level = 1.0;
        }
        self.colour = colour;
        if duration > 0.0 {
            self.duration = duration;
        }
        self.target = 0.0;
        self.animating = true;
        self.skip_step = true;
        self.speed = (1.0 / f64::from(self.duration)) as f32;
    }

    /// `FadeOutColoured(colour, duration)`.
    pub fn fade_out_coloured(&mut self, colour: [f32; 3], duration: f32) {
        self.duration = 1.0;
        self.level = 0.0;
        self.colour = colour;
        if duration > 0.0 {
            self.duration = duration;
        }
        self.target = 1.0;
        self.animating = true;
        self.skip_step = true;
        self.speed = (1.0 / f64::from(self.duration)) as f32;
    }

    /// `UpdateFade(dt)`: no step on the frame a fade started, at most 0.1
    /// seconds otherwise; toward the target, landing on it.
    pub fn update(&mut self, dt: f32) {
        let mut dt = f64::from(dt);
        if self.skip_step {
            self.skip_step = false;
            dt = 0.0;
        } else if dt > MAX_FADE_STEP {
            dt = f64::from(0.1f32);
        }
        if !self.animating {
            return;
        }
        if self.level < self.target {
            self.level = (f64::from(self.speed) * dt + f64::from(self.level)) as f32;
            if !(self.level >= self.target) {
                return;
            }
            self.level = self.target;
            self.animating = false;
            return;
        }
        if !(self.level > self.target) {
            self.animating = false;
            return;
        }
        self.level = (f64::from(self.level) - f64::from(self.speed) * dt) as f32;
        if !(self.level <= self.target) {
            return;
        }
        self.level = self.target;
        self.animating = false;
    }
}

/// The letterbox (`G_LetterboxAmount` and its kin).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Letterbox {
    /// 0 no bars, 1 the cinema aspect.
    pub amount: f32,
    pub target: f32,
    /// Per second (3 in the image).
    pub speed: f32,
    pub animating: bool,
    /// The camera last updated (`G_LetterboxLastCamera`, one slot for the
    /// space and the room camera): its room, none for forgotten.
    pub last_camera: Option<u32>,
}

impl Default for Letterbox {
    fn default() -> Self {
        Letterbox {
            amount: 0.0,
            target: 0.0,
            speed: 3.0,
            animating: false,
            last_camera: None,
        }
    }
}

impl Letterbox {
    /// `SetLetterboxTarget(target, speed)`: under an opaque fade the bars
    /// land at once; the camera is forgotten.
    pub fn set_target(&mut self, target: f32, speed: f32, fade_opaque: bool) {
        if fade_opaque {
            self.amount = target;
        }
        self.target = target;
        self.speed = speed;
        self.animating = true;
        self.last_camera = None;
    }

    /// `IsLetterboxVisible`: a positive amount.
    #[must_use]
    pub fn visible(&self) -> bool {
        self.amount > 0.0
    }

    /// The updates' shared head: the amount stepped toward the target
    /// (compared unrounded); whether it was animating.
    fn step(&mut self, dt: f32) -> bool {
        if !self.animating {
            return false;
        }
        if self.amount < self.target {
            let sum = f64::from(self.speed) * f64::from(dt) + f64::from(self.amount);
            self.amount = sum as f32;
            if !(sum >= f64::from(self.target)) {
                return true;
            }
            self.amount = self.target;
        } else if self.amount > self.target {
            let difference = f64::from(self.amount) - f64::from(self.speed) * f64::from(dt);
            self.amount = difference as f32;
            if !(difference <= f64::from(self.target)) {
                return true;
            }
            self.amount = self.target;
        }
        self.animating = false;
        true
    }

    /// `GetLetterboxBarHeight(amount)` on a surface of `(width, height)`:
    /// each bar's height, rounded half up (none on a surface wider than
    /// the cinema aspect, as the port's widescreen build has it).
    #[must_use]
    pub fn bar_height(amount: f32, (width, height): (i32, i32)) -> i32 {
        let surface_aspect = f64::from(width) / f64::from(height);
        let divisor =
            (f64::from(CINEMA_ASPECT) - surface_aspect) * f64::from(amount) + surface_aspect;
        let bars = (f64::from(height) - f64::from(width) / divisor) * 0.5 + 0.5;
        trunc_to_i32(bars.floor()).max(0)
    }

    /// `UpdateRoomLetterbox(camera, dt)`: the amount stepped; with a
    /// camera (`room`'s), when it moved or the camera changed, the camera's
    /// viewport set between the bars.
    pub fn update_room(
        &mut self,
        camera: Option<(u32, &mut ViewCamera)>,
        surface: (i32, i32),
        dt: f32,
    ) {
        let stepped = self.step(dt);
        let Some((room, camera)) = camera else {
            return;
        };
        let changed = self.last_camera != Some(room);
        self.last_camera = Some(room);
        if !stepped && !changed {
            return;
        }
        let bars = Letterbox::bar_height(self.amount, surface);
        camera.apply_letterbox_rect(0, bars, surface.0, surface.1 - bars * 2);
    }
}

impl Letterbox {
    /// `UpdateLetterbox(camera, dt)` for a space camera: the amount
    /// stepped; with a camera (`key` names it in the slot the room camera
    /// shares), when the amount moved or the camera changed, its viewport
    /// set between the bars (`SpaceCameraSetViewportEx`).
    pub fn update_space(
        &mut self,
        camera: Option<(u32, &mut neuron_client::ui::camera::Camera)>,
        surface: (i32, i32),
        dt: f32,
    ) {
        let stepped = self.step(dt);
        let Some((key, camera)) = camera else {
            return;
        };
        let changed = self.last_camera != Some(key);
        self.last_camera = Some(key);
        if !stepped && !changed {
            return;
        }
        let bars = Letterbox::bar_height(self.amount, surface);
        // `Rect_to_ViewRect`: inclusive edges.
        let (width, height) = (surface.0, surface.1 - bars * 2);
        camera.set_viewport([0, bars, width - 1, bars + height - 1]);
    }
}

/// The key of a space camera in the letterbox's camera slot (room ids
/// stay below it).
#[must_use]
pub fn space_camera_key(mode: crate::space_camera::SpaceCameraMode) -> u32 {
    0xffff_ff00 | mode as u32
}

/// The fade and the letterbox the client keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cinema {
    pub fade: FadeToBlack,
    pub letterbox: Letterbox,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fade_skips_its_first_frame_and_lands_on_its_target() {
        let mut f = FadeToBlack::default();
        f.fade_out();
        f.update(0.5);
        assert_eq!(f.level, 0.0, "the starting frame does not step");
        f.update(0.5);
        assert!((f.level - 0.1).abs() < 1e-6, "clamped to 0.1 s");
        for _ in 0..20 {
            f.update(0.05);
        }
        assert_eq!((f.level, f.animating), (1.0, false));
        assert!(f.opaque());
        f.set_immediate(0.0);
        assert!(!f.opaque() && !f.animating);
    }

    #[test]
    fn the_bars_slide_in_and_reshape_the_room_camera() {
        let mut l = Letterbox::default();
        assert_eq!(Letterbox::bar_height(1.0, (1024, 768)), 107);
        assert_eq!(Letterbox::bar_height(0.0, (1024, 768)), 0);
        l.set_target(1.0, 3.0, false);
        let mut cam = ViewCamera::new((1024, 768), 35.0, 1.0, 1000.0);
        l.update_room(Some((7, &mut cam)), (1024, 768), 0.1);
        assert!(l.visible() && l.animating);
        let bars = Letterbox::bar_height(l.amount, (1024, 768));
        assert_eq!(cam.viewport, [0, bars, 1023, 767 - bars]);
        // Under an opaque fade the bars land at once.
        l.set_target(0.0, 3.0, true);
        assert_eq!(l.amount, 0.0);
        l.update_room(Some((7, &mut cam)), (1024, 768), 0.0);
        assert_eq!(cam.viewport, [0, 0, 1023, 767]);
    }
}
