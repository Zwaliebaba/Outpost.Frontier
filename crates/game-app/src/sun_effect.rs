//! The suns' screen effects (`FStarSphere::Draw`, `star_sphere.cpp`; the
//! owner's bug 12, second increment): the lens glow's corona, a ring of
//! samples around the sun whose alphas fade with what blocks the view of
//! each (`SunBodyUpdateOcclusion`, rays through the physics world), the
//! zone occlusion that fades the effects inside a nebula or an asteroid
//! field or in a trade lane (`StarZoneOcclusionFactor`), and the intensity
//! the lens flare and spines take (`UpdateIntensity`).
//!
//! The star's `lens_glow`, `lens_flare` and `spines` sections load with the
//! star (`FStarSphere::Load`). Drawn here: the corona, in the screen pass
//! the engine runs after the scene's effects
//! ([`neuron_client::engine::SceneDraw::draw_screen_batches`]). Not yet
//! drawn (D1427): the spines (`SpinesDraw`) and the lens flare
//! (`LensFlareDraw`, `DrawFlare`).
//!
//! Everything runs only with the game options 0x25, 0x24 and 0x28 on and
//! a positive sun-effect quality (`ApplySunEffect` of the `SunEffect`
//! performance option).

// The reference's x87 comparisons send unordered operands (NaN) to one
// side; the port spells each as the comparison true exactly when the
// reference takes that side.
#![allow(
    clippy::neg_cmp_op_on_partial_ord,
    clippy::manual_clamp,
    clippy::needless_range_loop,
    clippy::if_same_then_else
)]

use neuron_client::engine::{FanVertex, ScreenBatch, StarShape};
use neuron_client::render::appearance::Camera;
use neuron_client::ui::immediate::primitive;
use neuron_core::ini::IniReader;
use neuron_core::math::{Transform, Vector, transform_xform};

use crate::star_sphere::STAR_ARCH;

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// `ftol`: truncation toward zero.
#[allow(clippy::cast_possible_truncation)]
fn ftol(v: f64) -> i32 {
    v as i32
}

/// The game option of the effects (`[EFFECTS]`).
pub const OPT_EFFECTS_GROUP: u32 = 0x25;
/// The game option of the suns.
pub const OPT_SUN: u32 = 0x24;
/// The game option of the suns' effects (`SUN_EFFECTS`).
pub const OPT_SUN_EFFECTS: u32 = 0x28;

/// `kTinyFade`: a fade time of 0 in the file becomes this.
const TINY_FADE: f32 = 1.0e-7;

/// One sample of the corona: its offset from the sun in units of the
/// corona's radius, its texture coordinates, its alpha and the flag the
/// occlusion pass sets on the samples it touched (`{x, y, u, v, alpha,
/// touched}`, 0x18 bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CoronaSlot {
    /// `x`, `y`.
    pub offset: [f32; 2],
    /// `u`, `v`.
    pub uv: [f32; 2],
    /// The alpha.
    pub alpha: f32,
    /// Touched by the last occlusion pass.
    pub touched: bool,
}

/// `FSunEffectBody`: the star's `lens_glow` and its corona.
#[derive(Clone, Debug, PartialEq)]
pub struct LensGlow {
    /// The centre (0) and the outer ring (1 to 12, +0x00).
    pub ring: [CoronaSlot; 13],
    /// The middle ring (0 to 11, +0x138), between the centre and the
    /// outer ring at `interior_tween`.
    pub mid: [CoronaSlot; 12],
    /// +0x258: per middle slot, which diagonal its quad takes.
    pub edge_flags: [i32; 12],
    /// `inner_color` (+0x288), the centre's.
    pub center_color: [f32; 3],
    /// +0x294: the middle ring's colour, `inner_color` to `outer_color` at
    /// `interior_tween`.
    pub mid_color: [f32; 3],
    /// `outer_color` (+0x2a0).
    pub outer_color: [f32; 3],
    /// `radius_scale` (+0x2ac), of the star's pixel radius.
    pub radius_scale: f32,
    /// +0x2b0: the level of detail of the last occlusion pass.
    pub lod: i32,
    /// `max_LOD` (+0x2b4).
    pub max_lod: i32,
    /// +0x2b8: the levels the sun-effect quality takes off.
    pub lod_drop: i32,
    /// `shape` (+0x2c0, at most 31 bytes).
    pub shape: Vec<u8>,
    /// `glow_fade_in_seconds` (+0x2e8).
    pub fade_in: f32,
    /// `glow_fade_out_seconds` (+0x2ec).
    pub fade_out: f32,
    /// `interior_tween` (+0x2f0).
    pub interior_tween: f32,
    /// `interior_ray_tween` (+0x2f4): the outer ring's samples' spread.
    pub interior_ray_tween: f32,
    /// +0x2f8: the pixel radii below which each level of detail is taken.
    pub lod_thresholds: [i32; 5],
}

impl Default for LensGlow {
    /// `SunEffectBodyInit`.
    fn default() -> Self {
        let slot = CoronaSlot {
            alpha: 1.0,
            ..CoronaSlot::default()
        };
        Self {
            ring: [slot; 13],
            mid: [slot; 12],
            edge_flags: [1; 12],
            center_color: [1.0; 3],
            mid_color: [1.0; 3],
            outer_color: [1.0; 3],
            radius_scale: 2.0,
            lod: 0,
            max_lod: 5,
            lod_drop: 0,
            shape: Vec::new(),
            fade_in: 0.25,
            fade_out: 0.25,
            interior_tween: 0.5,
            interior_ray_tween: 1.0,
            lod_thresholds: [8, 15, 25, 40, 60],
        }
    }
}

/// The lens flare (`lens_flare`): beads along the line from the sun
/// through the screen's middle.
#[derive(Clone, Debug, PartialEq)]
pub struct LensFlare {
    /// `bead`: position along the line, size, red, green, blue, alpha.
    pub beads: Vec<[f32; 6]>,
    /// `min_radius` (+0x38), the pixel radius's floor.
    pub min_radius: f32,
    /// `max_radius` (+0x3c).
    pub max_radius: f32,
    /// `shape`.
    pub shape: Vec<u8>,
}

impl Default for LensFlare {
    fn default() -> Self {
        Self {
            beads: Vec::new(),
            min_radius: 5.0,
            max_radius: 800.0,
            shape: Vec::new(),
        }
    }
}

/// The spines (`spines`): rays out of the sun.
#[derive(Clone, Debug, PartialEq)]
pub struct Spines {
    /// Per spine (0x2c bytes): cosine and sine of its angle, length,
    /// width, inner colour, outer colour, alpha.
    pub spines: Vec<[f32; 11]>,
    /// `min_radius` (+0x38).
    pub min_radius: f32,
    /// `max_radius` (+0x3c).
    pub max_radius: f32,
    /// `shape`.
    pub shape: Vec<u8>,
}

impl Default for Spines {
    fn default() -> Self {
        Self {
            spines: Vec::new(),
            min_radius: 1.0,
            max_radius: 1000.0,
            shape: Vec::new(),
        }
    }
}

fn reader(text: &[u8]) -> Option<IniReader> {
    let mut reader = IniReader::new();
    reader.open(STAR_ARCH, text.to_vec()).then_some(reader)
}

/// The first `[header]` whose first `nickname` equals `nickname` (case
/// aside), with the reader on its next value.
fn find_section(text: &[u8], header: &[u8], nickname: &[u8]) -> Option<IniReader> {
    let mut reader = reader(text)?;
    while reader.read_header() {
        if !reader.is_header(header) {
            continue;
        }
        let mut named = false;
        while reader.read_value() {
            if !reader.is_value(b"nickname") {
                continue;
            }
            named = reader.value_string().eq_ignore_ascii_case(nickname);
            break;
        }
        if named {
            return Some(reader);
        }
    }
    None
}

fn shape_name(reader: &mut IniReader) -> Vec<u8> {
    let mut shape = reader.value_string();
    shape.truncate(0x1f);
    shape
}

fn rgb(reader: &mut IniReader) -> [f32; 3] {
    [0, 1, 2].map(|k| r(reader.value_float(k)))
}

impl LensGlow {
    /// `LensGlowLoadFromIni`: the `[lens_glow]` named `nickname`, then the
    /// middle colour; `false` without one.
    pub fn load(&mut self, text: &[u8], nickname: &[u8]) -> bool {
        let Some(mut reader) = find_section(text, b"lens_glow", nickname) else {
            return false;
        };
        while reader.read_value() {
            if reader.is_value(b"shape") {
                self.shape = shape_name(&mut reader);
            } else if reader.is_value(b"radius_scale") {
                self.radius_scale = r(reader.value_float(0));
            } else if reader.is_value(b"inner_color") {
                self.center_color = rgb(&mut reader);
            } else if reader.is_value(b"outer_color") {
                self.outer_color = rgb(&mut reader);
            } else if reader.is_value(b"glow_fade_in_seconds") {
                self.fade_in = r(reader.value_float(0));
            } else if reader.is_value(b"glow_fade_out_seconds") {
                self.fade_out = r(reader.value_float(0));
            } else if reader.is_value(b"interior_tween") {
                self.interior_tween = r(reader.value_float(0));
            } else if reader.is_value(b"interior_ray_tween") {
                self.interior_ray_tween = r(reader.value_float(0));
            } else if reader.is_value(b"max_LOD") {
                // `(unsigned)get_value_float(0)`: the float stored, then
                // truncated.
                self.max_lod = ftol(e(r(reader.value_float(0))));
            }
        }
        let t = e(self.interior_tween);
        let one_minus = e(r(1.0 - t));
        self.mid_color =
            [0, 1, 2].map(|k| r(one_minus * e(self.center_color[k]) + t * e(self.outer_color[k])));
        true
    }

    /// `SunBodyBakeCorona`: the centre at the middle of the texture, the
    /// outer ring on the unit circle every 30 degrees from +x turning to
    /// -y, its texture coordinates the circle in the texture's square, and
    /// the middle ring between the centre and the outer ring at
    /// `interior_tween`.
    pub fn bake(&mut self) {
        self.ring[0].uv = [0.5, 0.5];
        self.ring[0].offset = [0.0, 0.0];
        for i in 1..13usize {
            #[allow(clippy::cast_precision_loss)]
            let angle = r(e((i - 1) as f32) * e(std::f32::consts::FRAC_PI_6));
            let c = r(e(angle).cos());
            let s = r(e(angle).sin());
            let slot = &mut self.ring[i];
            slot.offset = [c, -s];
            slot.uv = [r((e(c) + 1.0) * 0.5), r(0.5 - e(s) * 0.5)];
        }
        let t = e(self.interior_tween);
        let one_minus = e(r(1.0 - t));
        let center = self.ring[0];
        for i in 0..12 {
            let outer = self.ring[i + 1];
            let lerp = |a: f32, b: f32| r(one_minus * e(a) + t * e(b));
            self.mid[i].offset = [
                lerp(center.offset[0], outer.offset[0]),
                lerp(center.offset[1], outer.offset[1]),
            ];
            self.mid[i].uv = [
                lerp(center.uv[0], outer.uv[0]),
                lerp(center.uv[1], outer.uv[1]),
            ];
        }
    }

    /// `SunBodyComputeCoronaFactor`: the centre's alpha at level 0; else
    /// a fifth of it and four fifths of the outer ring's mean, and with
    /// the middle ring too above level 2, a tenth and nine tenths of the
    /// two rings' mean.
    #[must_use]
    pub fn corona_factor(&self) -> f32 {
        let center = self.ring[0].alpha;
        if self.lod == 0 {
            return center;
        }
        let mut sum = 0.0f32;
        for slot in &self.ring[1..] {
            sum = r(e(sum) + e(slot.alpha));
        }
        if self.lod < 3 {
            return r(e(center) * e(0.2f32) + e(sum) * e(1.0f32 / 12.0) * e(0.8f32));
        }
        for slot in &self.mid {
            sum = r(e(sum) + e(slot.alpha));
        }
        r(e(center) * e(0.1f32) + e(sum) * e(1.0f32 / 24.0) * e(0.9f32))
    }

    fn slots_mut(&mut self) -> impl Iterator<Item = &mut CoronaSlot> {
        self.ring.iter_mut().chain(self.mid.iter_mut())
    }
}

impl LensFlare {
    /// `LensFlareLoadFromIni`: the beads cleared, then the `[lens_flare]`
    /// named `nickname`; `false` without one. The reference then sorts the
    /// beads by their heap addresses; they stay in the file's order here
    /// (D1428).
    pub fn load(&mut self, text: &[u8], nickname: &[u8]) -> bool {
        self.beads.clear();
        let Some(mut reader) = find_section(text, b"lens_flare", nickname) else {
            return false;
        };
        while reader.read_value() {
            if reader.is_value(b"bead") {
                self.beads
                    .push([0, 1, 2, 3, 4, 5].map(|k| r(reader.value_float(k))));
            } else if reader.is_value(b"min_radius") {
                self.min_radius = r(reader.value_float(0));
            } else if reader.is_value(b"max_radius") {
                self.max_radius = r(reader.value_float(0));
            } else if reader.is_value(b"shape") {
                self.shape = shape_name(&mut reader);
            }
        }
        true
    }
}

impl Spines {
    /// `SpinesLoadFromIni`: the spines and the shape cleared, then the
    /// `[spines]` named `nickname`; each `spine`'s nine values after the
    /// angle's cosine and sine, the angles spread evenly from 0, the
    /// lengths and widths times `radius_scale`. `false` without one.
    pub fn load(&mut self, text: &[u8], nickname: &[u8]) -> bool {
        self.spines.clear();
        self.shape.clear();
        let Some(mut reader) = find_section(text, b"spines", nickname) else {
            return false;
        };
        let mut radius_scale = 1.0f32;
        while reader.read_value() {
            if reader.is_value(b"radius_scale") {
                radius_scale = r(reader.value_float(0));
            } else if reader.is_value(b"shape") {
                self.shape = shape_name(&mut reader);
            } else if reader.is_value(b"min_radius") {
                self.min_radius = r(reader.value_float(0));
            } else if reader.is_value(b"max_radius") {
                self.max_radius = r(reader.value_float(0));
            } else if reader.is_value(b"spine") {
                let mut spine = [0.0f32; 11];
                for k in 0..9u32 {
                    spine[2 + k as usize] = r(reader.value_float(k));
                }
                self.spines.push(spine);
            }
        }
        if !self.spines.is_empty() {
            #[allow(clippy::cast_precision_loss)]
            let step = r(e(r(e(std::f32::consts::PI) * 2.0)) / e(self.spines.len() as f32));
            let mut angle = 0.0f32;
            for spine in &mut self.spines {
                spine[0] = r(e(angle).cos());
                spine[1] = r(e(angle).sin());
                angle = r(e(angle) + e(step));
            }
            for spine in &mut self.spines {
                spine[2] = r(e(spine[2]) * e(radius_scale));
                spine[3] = r(e(spine[3]) * e(radius_scale));
            }
        }
        true
    }
}

/// The effects' part of `FStarSphere`, with the state its draws keep from
/// frame to frame.
#[derive(Clone, Debug, PartialEq)]
pub struct SunEffect {
    /// The lens glow and its corona (+0x14).
    pub glow: LensGlow,
    /// The lens flare (+0x18).
    pub flare: LensFlare,
    /// The spines (+0x1c).
    pub spines: Spines,
    /// `intensity_fade_in` (+0x20).
    pub intensity_fade_in: f32,
    /// `intensity_fade_out` (+0x24).
    pub intensity_fade_out: f32,
    /// +0x28.
    pub zone_fade_in: f32,
    /// +0x2c.
    pub zone_fade_out: f32,
    /// +0x34: how much a zone hides the sun, toward the zone occlusion
    /// factor.
    pub zone_occlusion: f32,
    /// +0x38: 1 less the corona factor of the last draw.
    pub hidden: f32,
    /// +0x60: the step of the last intensity update.
    pub dt: f32,
    /// +0x64: toward 1 less [`SunEffect::hidden`].
    pub intensity: f32,
    /// +0x68: the sun in the camera's view space at the last draw.
    pub view_pos: [f32; 3],
    /// +0x78: the projection's depth.
    pub screen_depth: f32,
    /// +0x7c, +0x80: the sun on the screen.
    pub screen: [f32; 2],
    /// +0x88: the star's radius in pixels.
    pub pixel_scale: f32,
}

impl Default for SunEffect {
    /// The constructor's part (`FStarSphere::FStarSphere`) without the
    /// quality's level drop ([`SunEffect::apply_quality`]).
    fn default() -> Self {
        Self {
            glow: LensGlow::default(),
            flare: LensFlare::default(),
            spines: Spines::default(),
            intensity_fade_in: 1.0,
            intensity_fade_out: 1.0,
            zone_fade_in: 2.0,
            zone_fade_out: 2.0,
            zone_occlusion: 0.0,
            hidden: 0.0,
            dt: 0.0,
            intensity: 1.0,
            view_pos: [0.0; 3],
            screen_depth: 0.0,
            screen: [0.0; 2],
            pixel_scale: 0.0,
        }
    }
}

/// `ApplySunEffect`'s quality from the `SunEffect` option's value:
/// `min(value * 1.33333, 1)`.
#[must_use]
pub fn sun_effect_quality(value: f32) -> f32 {
    let q = e(value) * 1.33333;
    r(if q > 1.0 { 1.0 } else { q })
}

/// `ApproachFloat`: `current` stepped toward `target`, not past it.
fn approach(current: f32, target: f32, up: f32, down: f32) -> f32 {
    if target > current {
        let next = r(e(current) + e(up));
        if next > target { target } else { next }
    } else if target < current {
        let next = r(e(current) - e(down));
        if next < target { target } else { next }
    } else {
        current
    }
}

/// `ApproachSlotAlpha`: the slot touched, its alpha stepped toward
/// `target` and kept in [0, 1].
fn approach_slot(slot: &mut CoronaSlot, target: f32, up: f32, down: f32) {
    slot.touched = true;
    let mut alpha = approach(slot.alpha, target, up, down);
    if alpha < 0.0 {
        alpha = 0.0;
    }
    if alpha > 1.0 {
        alpha = 1.0;
    }
    slot.alpha = alpha;
}

/// `CoronaSlotFadeToZero`.
fn fade_slot_to_zero(slot: &mut CoronaSlot, up: f64, down: f64) {
    slot.touched = true;
    if 0.0 > slot.alpha {
        let next = up + e(slot.alpha);
        slot.alpha = r(next);
        if next > 0.0 {
            slot.alpha = 0.0;
            return;
        }
    } else if 0.0 < slot.alpha {
        let next = e(slot.alpha) - down;
        slot.alpha = r(next);
        if next < 0.0 {
            slot.alpha = 0.0;
            return;
        }
    }
    if slot.alpha < 0.0 {
        slot.alpha = 0.0;
        return;
    }
    if slot.alpha > 1.0 {
        slot.alpha = 1.0;
    }
}

/// `CoronaBlendPair`.
fn blend_pair(own: f32, neighbour: f32) -> f32 {
    if !(own > neighbour) {
        r(e(neighbour) * 0.3 + e(own) * 0.7)
    } else {
        r(e(neighbour) * 0.7 + e(own) * 0.3)
    }
}

/// `CoronaAlphaSignBand`.
fn band(v: f32) -> i32 {
    if v > 0.999 {
        1
    } else if v < 0.001 {
        -1
    } else {
        0
    }
}

/// What a ray from the camera hits, for the corona's occlusion
/// (`PhySys::FindRayCollisions`' hits as `SunRayIsOccluded` reads them).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunRayHit {
    /// The object's id.
    pub object: u32,
    /// The hit is on a shield part (`is_shield_part`).
    pub shield: bool,
    /// The object's position.
    pub position: Vector,
    /// The object's radius.
    pub radius: f32,
}

/// What the sun's draw reads besides the camera.
pub struct SunWorld<'a> {
    /// The sun's position (`Owner->get_position()`).
    pub position: [f32; 3],
    /// The star's radius.
    pub radius: f32,
    /// The zone occlusion factor this frame (`StarZoneOcclusionFactor`):
    /// 1 when the player is in a trade lane or a nebula's or an asteroid
    /// field's zone lies between the camera and the sun.
    pub zone_target: f32,
    /// The objects a ray hits, at most six, nearest first
    /// (`FindRayCollisions(system, from, to, hits, 6)`).
    pub rays: &'a mut dyn FnMut(Vector, Vector) -> Vec<SunRayHit>,
    /// The objects the rays pass through: the sun's own solar, and from
    /// the cockpit the player's ship.
    pub excluded: [Option<u32>; 2],
    /// The corona's shape (`ResolveNamedShape` of the lens glow's name).
    pub corona_shape: Option<StarShape>,
}

impl SunEffect {
    /// `FStarSphere::Load`'s effect sections: the first `lens_flare`,
    /// `lens_glow` and `spines` that load, and the fades. The reference
    /// writes `zone_occlusion_fade_in` and `_out` into the intensity
    /// fades and tests the zone fades for 0 (kept). Then the corona is
    /// baked (`SunBodyBakeCorona`), whatever was found.
    pub fn load(&mut self, text: &[u8], nickname: &[u8]) {
        if let Some(mut reader) = find_section(text, b"star", nickname) {
            let (mut flare, mut glow, mut spines) = (false, false, false);
            while reader.read_value() {
                if !flare && reader.is_value(b"lens_flare") {
                    flare = self.flare.load(text, &reader.value_string());
                } else if !glow && reader.is_value(b"lens_glow") {
                    glow = self.glow.load(text, &reader.value_string());
                } else if !spines && reader.is_value(b"spines") {
                    spines = self.spines.load(text, &reader.value_string());
                } else if reader.is_value(b"intensity_fade_in") {
                    self.intensity_fade_in = r(reader.value_float(0));
                    if self.intensity_fade_in == 0.0 {
                        self.intensity_fade_in = TINY_FADE;
                    }
                } else if reader.is_value(b"intensity_fade_out") {
                    self.intensity_fade_out = r(reader.value_float(0));
                    if self.intensity_fade_out == 0.0 {
                        self.intensity_fade_out = TINY_FADE;
                    }
                } else if reader.is_value(b"zone_occlusion_fade_in") {
                    self.intensity_fade_in = r(reader.value_float(0));
                    if self.zone_fade_in == 0.0 {
                        self.zone_fade_in = TINY_FADE;
                    }
                } else if reader.is_value(b"zone_occlusion_fade_out") {
                    self.intensity_fade_out = r(reader.value_float(0));
                    if self.zone_fade_out == 0.0 {
                        self.zone_fade_out = TINY_FADE;
                    }
                }
            }
        }
        self.glow.bake();
    }

    /// The constructor's level drop: `ftol((1 - quality) * max_LOD + 0.5)`,
    /// as `ApplySunEffect` sets it again.
    pub fn apply_quality(&mut self, quality: f32) {
        self.glow.lod_drop = ftol((1.0 - e(quality)) * f64::from(self.glow.max_lod) + 0.5);
    }

    /// `FStarSphere::UpdateIntensity(dt)`: the step kept, the intensity
    /// stepped toward 1 less [`SunEffect::hidden`].
    pub fn update_intensity(&mut self, dt: f32) {
        self.dt = dt;
        let target = r(1.0 - e(self.hidden));
        self.intensity = approach(
            self.intensity,
            target,
            r(e(dt) / e(self.intensity_fade_in)),
            r(e(dt) / e(self.intensity_fade_out)),
        );
    }

    /// `FStarSphere::Draw` with the options and the quality already
    /// tested: the zone occlusion's step, the sun's projection, the
    /// occlusion of the corona's samples, and the corona's batches (the
    /// spines are not drawn yet, D1427). `camera` is the frame's.
    pub fn draw(&mut self, camera: &mut dyn Camera, world: &mut SunWorld<'_>) -> Vec<ScreenBatch> {
        let target = e(world.zone_target);
        if target > e(self.zone_occlusion) {
            let next = e(self.dt) / e(self.zone_fade_out) + e(self.zone_occlusion);
            self.zone_occlusion = r(next);
            if next > target {
                self.zone_occlusion = r(target);
            }
        } else if target < e(self.zone_occlusion) {
            let next = e(self.zone_occlusion) - e(self.dt) / e(self.zone_fade_in);
            self.zone_occlusion = r(next);
            if next < target {
                self.zone_occlusion = r(target);
            }
        }
        if !(self.zone_occlusion < 1.0) {
            return Vec::new();
        }
        let view = Transform::from_words(camera.view_transform());
        self.view_pos = transform_xform(&view, Vector::from_words(world.position)).to_words();
        self.hidden = r(1.0 - e(self.glow.corona_factor()));

        let mut out = [self.screen[0], self.screen[1], self.screen_depth];
        let projected = camera.project(world.position, &mut out);
        self.screen = [out[0], out[1]];
        self.screen_depth = out[2];
        if projected & 0xff == 0 {
            if !(self.hidden < 1.0) {
                return Vec::new();
            }
            let up = r(e(self.dt) / e(self.glow.fade_in));
            let down = r(e(self.dt) / e(self.glow.fade_out));
            for slot in self.glow.slots_mut() {
                approach_slot(slot, 0.0, up, down);
            }
            return Vec::new();
        }
        if self.screen_depth < 0.1 {
            self.screen_depth = 0.1;
        }
        let x_scale = r(camera.x_scale_over_near());
        let z_near = e(camera.z_near());
        self.pixel_scale = r((z_near * e(x_scale)) * (e(world.radius) / e(self.screen_depth)));
        let vp = camera.viewport();
        let (width, height) = (vp[2] - vp[0] + 1, vp[3] - vp[1] + 1);
        if self.view_pos[2] >= 0.0 {
            return Vec::new();
        }
        let [sx, sy] = self.screen;
        let on_screen = |extent: f64| {
            let mut radius = r(extent);
            if extent < 50.0 {
                radius = 50.0;
            }
            sx > -radius
                && f64::from(width) + e(radius) > e(sx)
                && sy > -radius
                && f64::from(height) + e(radius) > e(sy)
        };
        let body_on = on_screen(e(self.glow.radius_scale) * e(self.pixel_scale) * 2.0);
        let mut spines_max = 0.0f64;
        for spine in &self.spines.spines {
            let v = e(spine[2]);
            if !(spines_max > v) {
                spines_max = v;
            }
        }
        let spines_r = r(spines_max * e(self.pixel_scale));
        let spines_on = sx > -spines_r
            && f64::from(width) + e(spines_r) > e(sx)
            && sy > -spines_r
            && f64::from(height) + e(spines_r) > e(sy);
        if body_on {
            self.update_occlusion(camera, world, width, height);
        } else if !spines_on {
            if !(self.hidden < 1.0) {
                return Vec::new();
            }
            let up = 5.0 / e(self.glow.fade_in);
            let down = 5.0 / e(self.glow.fade_out);
            for slot in self.glow.slots_mut() {
                fade_slot_to_zero(slot, up, down);
            }
            return Vec::new();
        } else if self.hidden < 1.0 {
            let up = e(r(e(self.dt) / e(self.glow.fade_in)));
            let down = e(self.dt) / e(self.glow.fade_out);
            for slot in self.glow.slots_mut() {
                fade_slot_to_zero(slot, up, down);
            }
        }
        let mut batches = Vec::new();
        if body_on {
            let intensity = r(1.0 - e(self.zone_occlusion));
            batches.extend(self.corona(world.corona_shape, intensity));
        }
        batches
    }

    /// `SunRayIsOccluded`: whether an object the ray from `from` to `to`
    /// hits, outside a shield part and not excluded, covers more than
    /// 0.65 of the star's pixel radius on the screen.
    fn ray_blocked(
        &self,
        camera: &mut dyn Camera,
        world: &mut SunWorld<'_>,
        from: Vector,
        to: Vector,
    ) -> bool {
        let threshold = r(e(self.pixel_scale) * e(0.65f32));
        let hits = (world.rays)(from, to);
        for hit in hits.into_iter().take(6) {
            if hit.shield || world.excluded.contains(&Some(hit.object)) {
                continue;
            }
            let view = Transform::from_words(camera.view_transform());
            let mut z = transform_xform(&view, hit.position).z;
            if z > -0.1 {
                z = -0.1;
            }
            let term_2c = r(camera.x_scale_over_near());
            let term_20 = camera.z_near();
            let size = r(e(term_20) * e(term_2c) * (-1.0 / e(z)) * e(hit.radius));
            if size > threshold {
                return true;
            }
        }
        false
    }

    /// The ray of one sample: the camera's unprojected direction through
    /// the sample, as long as the distance to the sun.
    fn sample_blocked(
        &self,
        camera: &mut dyn Camera,
        world: &mut SunWorld<'_>,
        cam: Vector,
        dist: f32,
        sx: f32,
        sy: f32,
    ) -> bool {
        let mut dir = [0.0f32; 3];
        camera.unproject(&mut dir, sx, sy);
        let inv =
            1.0 / (e(dir[0]) * e(dir[0]) + e(dir[1]) * e(dir[1]) + e(dir[2]) * e(dir[2])).sqrt();
        let dir = dir.map(|c| r(e(c) * inv));
        let z_reach = r(e(dir[2]) * e(dist));
        let to = Vector::new(
            r(e(dir[0]) * e(dist) + e(cam.x)),
            r(e(dir[1]) * e(dist) + e(cam.y)),
            r(e(z_reach) + e(cam.z)),
        );
        self.ray_blocked(camera, world, cam, to)
    }

    /// `SunBodyUpdateOcclusion`: the level of detail from the pixel
    /// radius, then the samples the level reaches each stepped toward
    /// visible or hidden by a ray from the camera, and the samples between
    /// them filled from their neighbours.
    fn update_occlusion(
        &mut self,
        camera: &mut dyn Camera,
        world: &mut SunWorld<'_>,
        width: i32,
        height: i32,
    ) {
        let up = r(e(self.dt) / e(self.glow.fade_in));
        let down = r(e(self.dt) / e(self.glow.fade_out));
        let [sx0, sy0] = self.screen;
        let scale = self.pixel_scale;
        for slot in self.glow.slots_mut() {
            slot.touched = false;
        }
        let th = self.glow.lod_thresholds;
        let lod = (0..5)
            .find(|&k| f64::from(th[k]) > e(scale))
            .map_or(5, |k| i32::try_from(k).unwrap_or(5));
        let mut lod = if lod >= self.glow.lod_drop {
            lod - self.glow.lod_drop
        } else {
            0
        };
        if lod > self.glow.max_lod {
            lod = self.glow.max_lod;
        }
        self.glow.lod = lod;
        let margin_ext = e(scale) * e(self.glow.radius_scale);
        let mut margin = r(margin_ext);
        if margin_ext < 50.0 {
            margin = 50.0;
        }
        let neg = -margin;
        let on = |x: f32, y: f32| {
            x > neg
                && f64::from(width) + e(margin) > e(x)
                && y > neg
                && f64::from(height) + e(margin) > e(y)
        };
        let cam = Vector::from_words(camera.position());
        let sun = world.position;
        let (dx, dy, dz) = (
            e(sun[0]) - e(cam.x),
            e(sun[1]) - e(cam.y),
            e(sun[2]) - e(cam.z),
        );
        let dist = r(((dx * dx + dz * dz) + dy * dy).sqrt());

        // The centre.
        {
            let o = self.glow.ring[0].offset;
            let x = r(e(scale) * e(o[0]) + e(sx0));
            let y = r(e(scale) * e(o[1]) + e(sy0));
            let target = if on(x, y) {
                if self.sample_blocked(camera, world, cam, dist, x, y) {
                    0.0
                } else {
                    1.0
                }
            } else {
                0.0
            };
            approach_slot(&mut self.glow.ring[0], target, up, down);
        }
        let (stride_inner, stride_outer): (i32, i32) = match lod {
            1 => (4, 14),
            2 => (2, 14),
            3 => (2, 2),
            4 => (1, 2),
            5 => (1, 1),
            _ => (14, 14),
        };
        let main = self.glow.ring[0].alpha;
        // The middle ring's samples, spread by `interior_ray_tween`.
        if lod > 2 {
            let mul = r((e(main) + 1.0) * 0.5);
            let spread = e(self.glow.interior_ray_tween);
            let mut i = 0usize;
            while i < 12 {
                let o = self.glow.mid[i].offset;
                let x = r(e(scale) * e(o[0]) * spread + e(sx0));
                let y = r(e(scale) * e(o[1]) * spread + e(sy0));
                let target = if on(x, y) {
                    let blocked = self.sample_blocked(camera, world, cam, dist, x, y);
                    r(e(if blocked { 0.0f32 } else { 1.0 }) * e(mul))
                } else {
                    r(e(mul) * 0.0)
                };
                approach_slot(&mut self.glow.mid[i], target, up, down);
                i += usize::try_from(stride_outer).unwrap_or(12);
            }
        }
        // The outer ring's samples.
        if lod > 0 {
            let mut mul = r((e(main) + 1.0) * 0.5);
            let mut i = 1usize;
            while i < 13 {
                let o = self.glow.ring[i].offset;
                let x = r(e(scale) * e(o[0]) + e(sx0));
                if lod > 2 {
                    mul = r((e(self.glow.mid[i - 1].alpha) + 1.0) * 0.5);
                }
                let y = r(e(scale) * e(o[1]) + e(sy0));
                let target = if on(x, y) {
                    let blocked = self.sample_blocked(camera, world, cam, dist, x, y);
                    r(e(if blocked { 0.0f32 } else { 1.0 }) * e(mul))
                } else {
                    r(e(mul) * 0.0)
                };
                approach_slot(&mut self.glow.ring[i], target, up, down);
                i += usize::try_from(stride_inner).unwrap_or(12);
            }
        }
        let main = self.glow.ring[0].alpha;
        if lod == 0 {
            for slot in &mut self.glow.ring[1..] {
                slot.alpha = main;
            }
            return;
        }
        if !(1..=4).contains(&lod) {
            return;
        }
        // The outer ring's skipped samples, halfway between their
        // neighbours (slot numbers 1 to 12, wrapping past 12).
        let mut stride = stride_inner;
        while stride > 1 {
            let half = ftol(f64::from(stride) * 0.5);
            let mut i: i32 = 1;
            while i < 13 {
                let next = i + stride;
                let neighbour = if next > 12 { next - 12 } else { next };
                let neighbour = self.glow.ring[usize::try_from(neighbour).unwrap_or(0)].alpha;
                let dst = usize::try_from(i + half).unwrap_or(0);
                let own = self.glow.ring[usize::try_from(i).unwrap_or(0)].alpha;
                if dst < 13 {
                    self.glow.ring[dst].alpha = blend_pair(own, neighbour);
                }
                i = next;
            }
            stride = half;
        }
        if lod == 2 {
            let mut j = 0;
            while j < 12 {
                let inner = self.glow.ring[j + 1].alpha;
                self.glow.mid[j].alpha = r((e(inner) + e(main)) * 0.5);
                j += 2;
            }
        }
        if lod <= 2 || stride_outer <= 1 {
            return;
        }
        let mut stride = stride_outer;
        while stride > 1 {
            let half = ftol(f64::from(stride) * 0.5);
            let mut i: i32 = 0;
            while i < 12 {
                let next = i + stride;
                let neighbour = if next > 11 { next - 12 } else { next };
                let neighbour = self.glow.mid[usize::try_from(neighbour).unwrap_or(0)].alpha;
                let dst = usize::try_from(i + half).unwrap_or(0);
                let own = self.glow.mid[usize::try_from(i).unwrap_or(0)].alpha;
                if dst < 12 {
                    self.glow.mid[dst].alpha = blend_pair(own, neighbour);
                }
                i = next;
            }
            stride = half;
        }
    }

    /// `SunBodyDrawCorona`: below level 3 a fan of the centre and the outer
    /// ring; from level 3 the band between the middle and the outer ring
    /// as triangles, each quad's diagonal chosen by its corners' alphas,
    /// and a fan of the centre and the middle ring. Each vertex
    /// `Color4f(rgb, 0.5 * alpha * intensity)`, at the sun plus its offset
    /// times the corona's pixel radius.
    fn corona(&mut self, shape: Option<StarShape>, intensity: f32) -> Vec<ScreenBatch> {
        let Some(shape) = shape else {
            return Vec::new();
        };
        let blend = (if shape.has_alpha { 5 } else { 2 }, 2);
        let glow = &mut self.glow;
        let scale = r(e(glow.radius_scale) * e(self.pixel_scale));
        let [cx, cy] = self.screen;
        let vertex = |slot: &CoronaSlot, rgb: [f32; 3]| FanVertex {
            position: [
                r(e(scale) * e(slot.offset[0]) + e(cx)),
                r(e(scale) * e(slot.offset[1]) + e(cy)),
                0.0,
            ],
            color: [
                rgb[0],
                rgb[1],
                rgb[2],
                r(e(0.5f32) * e(slot.alpha) * e(intensity)),
            ],
            uv: slot.uv,
        };
        let mut batches = Vec::new();
        if glow.lod < 3 {
            let mut vertices = vec![vertex(&glow.ring[0], glow.center_color)];
            for slot in &glow.ring[1..] {
                vertices.push(vertex(slot, glow.outer_color));
            }
            vertices.push(vertex(&glow.ring[1], glow.outer_color));
            batches.push(ScreenBatch {
                texture: shape.texture,
                blend,
                primitive: primitive::TRIANGLE_FAN,
                vertices,
            });
            return batches;
        }
        let mut vertices = Vec::new();
        for i in 0..12usize {
            let local = i + 1;
            let a = if local <= 11 { local } else { local - 12 };
            let b = if local <= 12 { local } else { local - 12 };
            let c = if local < 12 {
                local + 1
            } else {
                local + 1 - 12
            };
            let (mid, mid_a) = (glow.mid[i], glow.mid[a]);
            let (ring_b, ring_c) = (glow.ring[b], glow.ring[c]);
            let (mut first, mut second) = (band(mid.alpha), band(mid_a.alpha));
            if first == second {
                first = band(ring_b.alpha);
                second = band(ring_c.alpha);
            }
            if first != second {
                if first == 1 {
                    glow.edge_flags[i] = 0;
                } else if first == -1 {
                    glow.edge_flags[i] = 1;
                } else if second == 1 {
                    glow.edge_flags[i] = 1;
                } else if second == -1 {
                    glow.edge_flags[i] = 0;
                }
            }
            let (m, o) = (glow.mid_color, glow.outer_color);
            if glow.edge_flags[i] == 0 {
                vertices.extend([
                    vertex(&mid_a, m),
                    vertex(&mid, m),
                    vertex(&ring_b, o),
                    vertex(&mid_a, m),
                    vertex(&ring_b, o),
                    vertex(&ring_c, o),
                ]);
            } else {
                vertices.extend([
                    vertex(&mid_a, m),
                    vertex(&mid, m),
                    vertex(&ring_c, o),
                    vertex(&mid, m),
                    vertex(&ring_b, o),
                    vertex(&ring_c, o),
                ]);
            }
        }
        batches.push(ScreenBatch {
            texture: shape.texture,
            blend,
            primitive: primitive::TRIANGLES,
            vertices,
        });
        let mut fan = vec![vertex(&glow.ring[0], glow.center_color)];
        for slot in &glow.mid {
            fan.push(vertex(slot, glow.mid_color));
        }
        fan.push(vertex(&glow.mid[0], glow.mid_color));
        batches.push(ScreenBatch {
            texture: shape.texture,
            blend,
            primitive: primitive::TRIANGLE_FAN,
            vertices: fan,
        });
        batches
    }
}

#[cfg(test)]
mod tests;
