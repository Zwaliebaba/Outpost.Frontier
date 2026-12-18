//! The blinking light of a room's flashlight sets and a light equipment
//! item (`flash_light.cpp`'s `FFlashLight`, work package P5.9): its
//! explicit constructor, its frame and its blink. Shared with the space
//! objects' running lights (P5.4b), which build it from a light's
//! companion; the draws come with the room's drawing.

use neuron_core::math::{Matrix, Transform, Vector};

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// The `FLASHLIGHTS` game option (`kGameOptFlashlights`): above 0, the
/// rooms' flashlights blink (with the `[EFFECTS]` group on).
pub const OPT_FLASHLIGHTS: u32 = 0x29;

/// `FFlashLight`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlashLight {
    /// `+0x00`.
    pub color: Vector,
    /// `+0x0c`.
    pub min_color: Vector,
    /// `+0x18`: `min_color` plus the blink level times the difference
    /// (unset until the first update).
    pub blend_color: Vector,
    /// `+0x24`: the blink level times `color` (unset until the first
    /// update).
    pub glow_color: Vector,
    /// `+0x30`: the blinks per second, 0 without a period.
    pub rate: f32,
    /// `+0x34`: where in its period the light is, in [0, 1).
    pub phase: f32,
    /// `+0x38`.
    pub bulb_size: f32,
    /// `+0x3c`.
    pub glow_size: f32,
    /// `+0x40`: the lit part of the period, 1 without a period.
    pub blink_fraction: f32,
    /// `+0x44`: the flare cone's outer cosine.
    pub flare_cone_outer: f32,
    /// `+0x48`: its inner cosine.
    pub flare_cone_inner: f32,
    /// `+0x4c`.
    pub orient: Matrix,
    /// `+0x70`.
    pub pos: Vector,
}

impl FlashLight {
    /// The explicit constructor the room flashlights use: the colours,
    /// phase and sizes given, the identity frame, no flare cone; a
    /// positive period gives the rate (its inverse) and the lit fraction
    /// (the blink duration, at most the period, over the period). The
    /// blend and glow colours are not written; the port starts them at 0.
    #[must_use]
    pub fn new(
        color: Vector,
        min_color: Vector,
        period: f32,
        phase: f32,
        blink_duration: f32,
        bulb_size: f32,
        glow_size: f32,
    ) -> Self {
        let mut light = FlashLight {
            color,
            min_color,
            blend_color: Vector::ZERO,
            glow_color: Vector::ZERO,
            rate: 0.0,
            phase,
            bulb_size,
            glow_size,
            blink_fraction: 1.0,
            flare_cone_outer: 0.0,
            flare_cone_inner: 0.0,
            orient: Matrix::IDENTITY,
            pos: Vector::ZERO,
        };
        if period > 0.0 {
            let inverse = 1.0 / e(period);
            light.rate = r(inverse);
            let lit = if period < blink_duration {
                period
            } else {
                blink_duration
            };
            light.blink_fraction = r(inverse * e(lit));
        }
        light
    }

    /// `SetFrame`: the frame's orientation and position.
    pub fn set_frame(&mut self, frame: &Transform) {
        self.orient = frame.rotation;
        self.pos = frame.translation;
    }

    /// `Update(delta)`: the phase advanced by `delta` times the rate and
    /// wrapped into [0, 1), then both colours from the blink level (a
    /// triangle over the lit fraction, 0 after it). Without a rate both
    /// `FFlashLight(companion)`: the identity frame at the origin, the
    /// light companion's colour, minimum colour, sizes and flare cone; the
    /// period `avg_delay` jittered to 0.9 to 1.1 of itself by the first
    /// `rand()` (`period_rand`), whose positive value gives the rate (its
    /// inverse) and the lit fraction (`blink_duration`, at most the
    /// period, times the rate); the phase the second draw (`phase_rand`)
    /// over 32768. The blend and glow colours are not written; the port
    /// starts them at 0.
    #[must_use]
    pub fn from_companion(
        arch: &crate::equip_light::LightArch,
        period_rand: i32,
        phase_rand: i32,
    ) -> Self {
        let v = |c: [f32; 3]| Vector {
            x: c[0],
            y: c[1],
            z: c[2],
        };
        let mut light = FlashLight {
            color: v(arch.color),
            min_color: v(arch.min_color),
            blend_color: Vector::ZERO,
            glow_color: Vector::ZERO,
            rate: 0.0,
            phase: 0.0,
            bulb_size: arch.bulb_size,
            glow_size: arch.glow_size,
            blink_fraction: 1.0,
            flare_cone_outer: arch.flare_cone_cos[0],
            flare_cone_inner: arch.flare_cone_cos[1],
            orient: Matrix::IDENTITY,
            pos: Vector::ZERO,
        };
        // `kRandScale` (2^-15, exact in either width), `kJitterSpan` and
        // `kJitterBase`.
        let unit = 3.051_757_812_5e-5_f64;
        let period = (f64::from(period_rand) * unit * 0.200_000_047_683_715_82
            + 0.899_999_976_158_142_1)
            * e(arch.avg_delay);
        let period_f = r(period);
        if period > 0.0 {
            let inverse = 1.0 / e(period_f);
            light.rate = r(inverse);
            let lit = if arch.blink_duration <= period_f {
                arch.blink_duration
            } else {
                period_f
            };
            light.blink_fraction = r(inverse * e(lit));
        }
        light.phase = r(f64::from(phase_rand) * unit);
        light
    }

    /// What `DrawShine` and `DrawBulb` read: the position, the frame's third
    /// axis, the glow and blend colours, the sizes and the flare cone.
    #[must_use]
    pub fn flare(&self) -> neuron_client::engine::RoomFlare {
        let m = self.orient.m;
        let v = |c: Vector| [c.x, c.y, c.z];
        neuron_client::engine::RoomFlare {
            pos: v(self.pos),
            axis: [m[0][2], m[1][2], m[2][2]],
            glow: v(self.glow_color),
            blend: v(self.blend_color),
            glow_size: self.glow_size,
            bulb_size: self.bulb_size,
            cone_outer: self.flare_cone_outer,
            cone_inner: self.flare_cone_inner,
        }
    }

    /// colours are `color`.
    pub fn update(&mut self, delta: f32) {
        self.blend_color = self.color;
        self.glow_color = self.color;
        if self.rate == 0.0 {
            return;
        }
        let advanced = e(delta) * e(self.rate) + e(self.phase);
        self.phase = if advanced < 1.0 {
            r(advanced)
        } else {
            r(advanced - advanced.floor())
        };
        let mut level = 0.0f32;
        if self.phase <= self.blink_fraction {
            level = r(e(self.phase) * (2.0 / e(self.blink_fraction)));
            if level > 1.0 {
                level = r(2.0 - e(level));
            }
        }
        let c = self.color;
        let m = self.min_color;
        self.glow_color = Vector {
            x: r(e(level) * e(c.x)),
            y: r(e(level) * e(c.y)),
            z: r(e(level) * e(c.z)),
        };
        self.blend_color = Vector {
            x: r((e(c.x) - e(m.x)) * e(level) + e(m.x)),
            y: r((e(c.y) - e(m.y)) * e(level) + e(m.y)),
            z: r((e(c.z) - e(m.z)) * e(level) + e(m.z)),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Vector = Vector {
        x: 1.0,
        y: 1.0,
        z: 1.0,
    };

    #[test]
    fn the_period_gives_the_rate_and_the_lit_fraction() {
        let l = FlashLight::new(WHITE, Vector::ZERO, 2.0, -0.25, 0.5, 0.5, 2.0);
        assert_eq!((l.rate, l.blink_fraction, l.phase), (0.5, 0.25, -0.25));
        let long = FlashLight::new(WHITE, Vector::ZERO, 2.0, 0.0, 5.0, 0.5, 2.0);
        assert_eq!(long.blink_fraction, 1.0, "the blink is at most the period");
        let none = FlashLight::new(WHITE, Vector::ZERO, 0.0, 0.0, 5.0, 0.5, 2.0);
        assert_eq!((none.rate, none.blink_fraction), (0.0, 1.0));
    }

    #[test]
    fn the_blink_is_a_triangle_over_the_lit_fraction() {
        let mut l = FlashLight::new(WHITE, Vector::ZERO, 1.0, 0.0, 0.5, 0.5, 2.0);
        l.update(0.125);
        assert_eq!(l.glow_color.x, 0.5, "rising");
        l.update(0.25);
        assert_eq!(l.glow_color.x, 0.5, "falling");
        l.update(0.25);
        assert_eq!(l.glow_color.x, 0.0, "dark after the lit part");
        l.update(0.5);
        assert!(l.phase < 1.0 && l.phase >= 0.0, "wrapped");
    }

    #[test]
    fn the_flare_reads_the_frames_third_axis_and_the_glow() {
        let mut l = FlashLight::new(WHITE, Vector::ZERO, 1.0, 0.0, 0.5, 0.5, 2.0);
        l.pos = Vector {
            x: 1.0,
            y: 2.0,
            z: 3.0,
        };
        l.orient.m[0][2] = 0.5;
        l.orient.m[2][2] = 0.25;
        l.flare_cone_outer = 0.75;
        l.update(0.125);
        let f = l.flare();
        assert_eq!(f.pos, [1.0, 2.0, 3.0]);
        assert_eq!(f.axis, [0.5, 0.0, 0.25]);
        assert_eq!(f.glow, [l.glow_color.x, l.glow_color.y, l.glow_color.z]);
        assert_eq!((f.glow_size, f.bulb_size, f.cone_outer), (2.0, 0.5, 0.75));
    }

    #[test]
    fn a_companions_light_takes_its_period_from_the_draws() {
        let arch = crate::equip_light::LightArch {
            avg_delay: 2.0,
            blink_duration: 0.5,
            bulb_size: 0.25,
            glow_size: 3.0,
            flare_cone_cos: [0.5, 0.75],
            ..Default::default()
        };
        // The middle draw: the period exactly `avg_delay`.
        let l = FlashLight::from_companion(&arch, 16384, 8192);
        let period = ((0.5 * 0.200_000_047_683_715_82 + 0.899_999_976_158_142_1) * 2.0) as f32;
        assert_eq!(l.rate, (1.0 / f64::from(period)) as f32);
        assert_eq!(l.blink_fraction, (1.0 / f64::from(period) * 0.5) as f32);
        assert_eq!(l.phase, 0.25);
        assert_eq!((l.bulb_size, l.glow_size), (0.25, 3.0));
        assert_eq!((l.flare_cone_outer, l.flare_cone_inner), (0.5, 0.75));
        let steady = FlashLight::from_companion(&crate::equip_light::LightArch::default(), 0, 0);
        assert_eq!(
            (steady.rate, steady.blink_fraction),
            (0.0, 1.0),
            "no period"
        );
    }
}
