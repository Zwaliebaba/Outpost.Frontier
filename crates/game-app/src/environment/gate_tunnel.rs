//! The jump tunnels (`gate_tunnel.cpp`, work package P5.8): the
//! `[Data] gate_tunnels` file as `GateTunnelIniLoad` reads it, and the
//! random cubic splines the tunnel's path, radius, rotation, brightness
//! and colour offsets are made of (`GateTunnelSolveSpline`,
//! `FGateTunnelCurve`).
//!
//! The tunnel's states, its update and its draw come with the jump effect
//! that flies a ship through it (P5.6).

use game_sim::data::{DataSource, open_ini};
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;
use neuron_core::rng::CrtRand;

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// `1/255` as the reference keeps it, a `float`.
const INV_255: f32 = 1.0 / 255.0;
/// `1/32767`, the draw's unit.
const RAND_UNIT: f32 = 1.0 / 32767.0;

/// One cubic segment: `((c3 t + c2) t + c1) t + c0`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Coeff {
    /// `C0`.
    pub c0: f32,
    /// `C1`.
    pub c1: f32,
    /// `C2`.
    pub c2: f32,
    /// `C3`.
    pub c3: f32,
}

impl Coeff {
    /// `GateTunnelCoeffEval`: the cubic at `t`, unrounded.
    #[must_use]
    pub fn eval(&self, t: f32) -> f64 {
        ((e(t) * e(self.c3) + e(self.c2)) * e(t) + e(self.c1)) * e(t) + e(self.c0)
    }
}

/// `GateTunnelSolveSpline(y, n)`: the natural-end cubic spline through
/// `y[0..=n]`, `n` segments (the tridiagonal solve for the tangents, each
/// value rounded to `float` where the reference stores it).
#[must_use]
pub fn solve_spline(y: &[f32], n: usize) -> Vec<Coeff> {
    if n == 0 || y.len() <= n {
        return Vec::new();
    }
    let mut gamma = vec![0.0f32; n + 1];
    let mut delta = vec![0.0f32; n + 1];
    let mut d = vec![0.0f32; n + 1];
    gamma[0] = 0.5;
    for i in 1..n {
        gamma[i] = r(1.0 / (4.0 - e(gamma[i - 1])));
    }
    gamma[n] = r(1.0 / (2.0 - e(gamma[n - 1])));
    delta[0] = r((e(y[1]) - e(y[0])) * e(gamma[0]) * 3.0);
    for i in 1..n {
        delta[i] = r(((e(y[i + 1]) - e(y[i - 1])) * 3.0 - e(delta[i - 1])) * e(gamma[i]));
    }
    delta[n] = r(((e(y[n]) - e(y[n - 1])) * 3.0 - e(delta[n - 1])) * e(gamma[n]));
    d[n] = delta[n];
    for i in (0..n).rev() {
        d[i] = r(e(delta[i]) - e(d[i + 1]) * e(gamma[i]));
    }
    (0..n)
        .map(|i| Coeff {
            c0: y[i],
            c1: d[i],
            c2: r((e(y[i + 1]) - e(y[i])) * 3.0 - (e(d[i]) + e(d[i])) - e(d[i + 1])),
            c3: r((e(y[i]) - e(y[i + 1])) * 2.0 + e(d[i]) + e(d[i + 1])),
        })
        .collect()
}

/// A random spline (`FGateTunnelCurve`): its control values, their
/// segments and the range new values are drawn from.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    /// The control values.
    pub samples: Vec<f32>,
    /// The segments.
    pub coeffs: Vec<Coeff>,
    /// `+0x20`.
    pub minimum: f32,
    /// `+0x24`.
    pub maximum: f32,
}

impl Default for Curve {
    fn default() -> Self {
        Curve {
            samples: Vec::new(),
            coeffs: Vec::new(),
            minimum: 0.0,
            maximum: 1.0,
        }
    }
}

/// A draw in `[minimum, maximum]` (`rand() / 32767`).
fn random_in_range(rand: &mut CrtRand, minimum: f32, maximum: f32) -> f32 {
    let v = rand.rand();
    r(f64::from(v) * e(RAND_UNIT) * (e(maximum) - e(minimum)) + e(minimum))
}

impl Curve {
    /// `Sample(t)`: the last control value at `t == 1`, else the segment
    /// `floor(count * t)` at the fraction. A curve without segments, or a
    /// `t` past its segments, answers 0 (the reference reads outside its
    /// storage there).
    #[must_use]
    pub fn sample(&self, t: f32) -> f64 {
        let count = self.coeffs.len();
        if t == 1.0 {
            return self.samples.get(count).map_or(0.0, |&v| e(v));
        }
        let x = f64::from(u32::try_from(count).unwrap_or(u32::MAX)) * e(t);
        let int = x.trunc();
        let frac = x - int;
        neuron_core::num::trunc_to_i32_via_i64(int)
            .try_into()
            .ok()
            .and_then(|i: usize| self.coeffs.get(i))
            .map_or(0.0, |c| {
                ((frac * e(c.c3) + e(c.c2)) * frac + e(c.c1)) * frac + e(c.c0)
            })
    }

    /// `Randomize(count, minimum, maximum, zero_head, zero_tail)`: `count`
    /// values drawn from the new range, the first `zero_head` and the last
    /// `zero_tail` set to 0, then the spline.
    pub fn randomize(
        &mut self,
        rand: &mut CrtRand,
        count: usize,
        minimum: f32,
        maximum: f32,
        zero_head: usize,
        zero_tail: usize,
    ) {
        self.minimum = minimum;
        self.maximum = maximum;
        let mut values: Vec<f32> = (0..count)
            .map(|_| random_in_range(rand, minimum, maximum))
            .collect();
        for v in values.iter_mut().take(zero_head) {
            *v = 0.0;
        }
        for v in values.iter_mut().skip(count.saturating_sub(zero_tail)) {
            *v = 0.0;
        }
        self.samples = values;
        self.coeffs = solve_spline(&self.samples, count.saturating_sub(1));
    }

    /// `Scroll(shift)`: with a shift and a count of at least 8, the last
    /// `shift` values move to the front, the rest are drawn again, the
    /// spline is rebuilt, and `-((count - shift) / (count - 1))` (integer
    /// division) comes back; otherwise 0.
    pub fn scroll(&mut self, rand: &mut CrtRand, shift: usize) -> f64 {
        let count = self.samples.len();
        if shift < 8 || count < 8 {
            return 0.0;
        }
        for i in 0..shift.min(count) {
            self.samples[i] = self.samples[count - shift + i];
        }
        for i in shift..count {
            self.samples[i] = random_in_range(rand, self.minimum, self.maximum);
        }
        self.coeffs = solve_spline(&self.samples, count - 1);
        let q = (count - shift.min(count)) / (count - 1);
        -f64::from(u32::try_from(q).unwrap_or(u32::MAX))
    }

    /// `EmitLayer`'s inlined sample (`SampleWithFloatFraction`): as
    /// [`Curve::sample`], but the fraction is rounded to a float before the
    /// segment is evaluated.
    #[must_use]
    pub fn sample_float_fraction(&self, t: f32) -> f64 {
        let count = self.coeffs.len();
        if t == 1.0 {
            return self.samples.get(count).map_or(0.0, |&v| e(v));
        }
        let x = f64::from(u32::try_from(count).unwrap_or(u32::MAX)) * e(t);
        let int = x.trunc();
        let frac = r(x - int);
        neuron_core::num::trunc_to_i32_via_i64(int)
            .try_into()
            .ok()
            .and_then(|i: usize| self.coeffs.get(i))
            .map_or(0.0, |c| c.eval(frac))
    }

    /// `SetFromSamples(count, source, stride)`.
    pub fn set_from_samples(&mut self, count: usize, source: &[f32], stride: usize) {
        self.samples = (0..count)
            .map(|i| source.get(i * stride).copied().unwrap_or(0.0))
            .collect();
        self.coeffs = solve_spline(&self.samples, count.saturating_sub(1));
    }
}

/// A tunnel's render layer (`[layer]`, `FGateTunnelLayer`).
#[derive(Clone, Debug, PartialEq)]
pub struct TunnelLayer {
    /// `texture`: the effect shape's name, when given.
    pub texture: Option<Vec<u8>>,
    /// `color` over 255 (0.5 each).
    pub color: [f32; 3],
    /// `near_alpha` (1).
    pub near_alpha: f32,
    /// `far_alpha` (0).
    pub far_alpha: f32,
    /// `radius_factor` (1).
    pub radius_factor: f32,
    /// `u_offset` (0).
    pub u_offset: f32,
    /// `v_offset` (0).
    pub v_offset: f32,
    /// `du` (0.09).
    pub du: f32,
    /// `dv` (0.07).
    pub dv: f32,
    /// `v_scale` (10).
    pub v_scale: f32,
}

impl Default for TunnelLayer {
    fn default() -> Self {
        TunnelLayer {
            texture: None,
            color: [0.5; 3],
            near_alpha: 1.0,
            far_alpha: 0.0,
            radius_factor: 1.0,
            u_offset: 0.0,
            v_offset: 0.0,
            du: 0.09,
            dv: 0.07,
            v_scale: 10.0,
        }
    }
}

/// A `[gate_tunnel]` as `GateTunnelIniLoad` reads it, over the
/// constructor's defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct GateTunnel {
    /// `nickname`'s id (`"default"`'s without one).
    pub id: u32,
    /// The `[layer]` sections after it, at most two.
    pub layers: Vec<TunnelLayer>,
    /// `write_depth_buffer` (1; only an exact 0 clears it).
    pub write_depth_buffer: bool,
    /// `num_spline_control_points` (11).
    pub num_spline_control_points: i32,
    /// `x_range`, `y_range`, `z_range` (0).
    pub range: [f32; 3],
    /// `min_radius` (50).
    pub min_radius: f32,
    /// `max_radius` (50).
    pub max_radius: f32,
    /// `far_radius_factor` (1).
    pub far_radius_factor: f32,
    /// `min_speed` (3e-5).
    pub min_speed: f32,
    /// `max_speed` (0.06).
    pub max_speed: f32,
    /// `time_to_max_speed` (8).
    pub time_to_max_speed: f32,
    /// `num_t_steps` (200).
    pub num_t_steps: f32,
    /// `num_s_steps` (12).
    pub num_s_steps: f32,
    /// `min_rotation` (-pi).
    pub min_rotation: f32,
    /// `max_rotation` (pi).
    pub max_rotation: f32,
    /// `min_rgb` over 255 (0).
    pub min_rgb: [f32; 3],
    /// `max_rgb` over 255 (0).
    pub max_rgb: [f32; 3],
    /// The path's curves, X, Y and Z (`+0x38`, `+0x68`, `+0x98`).
    pub path: [Curve; 3],
    /// The radius curve.
    pub radius: Curve,
    /// The rotation curve.
    pub rotation: Curve,
    /// The colour offsets' curves, red, green and blue.
    pub color_offset: [Curve; 3],
    /// The brightness curve.
    pub brightness: Curve,
    /// The tunnel's run while a jump drives it ([`GateTunnel::set_state`]).
    pub run: TunnelRun,
}

impl Default for GateTunnel {
    fn default() -> Self {
        GateTunnel {
            id: create_id(b"default"),
            layers: Vec::new(),
            write_depth_buffer: true,
            num_spline_control_points: 11,
            range: [0.0; 3],
            min_radius: 50.0,
            max_radius: 50.0,
            far_radius_factor: 1.0,
            min_speed: 3.0e-5,
            max_speed: 0.06,
            time_to_max_speed: 8.0,
            num_t_steps: 200.0,
            num_s_steps: 12.0,
            min_rotation: -std::f32::consts::PI,
            max_rotation: std::f32::consts::PI,
            min_rgb: [0.0; 3],
            max_rgb: [0.0; 3],
            path: Default::default(),
            radius: Curve::default(),
            rotation: Curve::default(),
            color_offset: Default::default(),
            brightness: Curve::default(),
            run: TunnelRun::default(),
        }
    }
}

/// `kScrollHead + kScrollPad + kScrollTail + 1`, the shift `Update` and
/// `RebuildColorOffsets` scroll by.
pub const SCROLL_SHIFT: usize = 8;
/// `kScrollPad + kScrollHead + 1`: `Update` scrolls once the ship's segment
/// is within this of the path's end.
pub const SCROLL_LIMIT_PAD: i32 = 5;
/// `kShipLookAhead`: how far ahead `Update` samples the path for the
/// ship's heading.
pub const SHIP_LOOK_AHEAD: f32 = 0.02;
/// `kLightDirWeight`: the light direction's weight against its jitter.
pub const LIGHT_DIR_WEIGHT: f32 = 6.0;
/// `1/32768`, the light's draws onto `[0, 1)`.
const RAND_HALF_UNIT: f32 = 1.0 / 32768.0;

/// The tunnel's directional light (`FGateTunnel::Light`): its direction
/// and whether it is switched on (`Flags & 8`; `Draw` switches it on).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TunnelLight {
    /// `LightDirection`.
    pub direction: neuron_core::math::Vector,
    /// The colour bytes the flicker set (red, green, blue, alpha).
    pub colour: [u8; 4],
    /// Switched on.
    pub enabled: bool,
}

/// `FGateTunnel`'s run state (+0x18c..): the state, the ship's segment and
/// phase on the path, the speed clock, the frame the path hangs in, the
/// ship's pose on the path and the light.
#[derive(Clone, Debug, PartialEq)]
pub struct TunnelRun {
    /// `State`, 0 to 3.
    pub state: u8,
    /// `SegmentIndex`.
    pub segment_index: i32,
    /// `Phase`, the ship's fraction along the path.
    pub phase: f32,
    /// `SpeedClock`.
    pub speed_clock: f32,
    /// `Frame` (+0x230): the jump effect's frame at the gate.
    pub frame: neuron_core::math::Transform,
    /// The ship's pose on the path (`ShipPosition`, `ShipOrientation`)
    /// after the last update that moved it.
    pub ship_pose: Option<(neuron_core::math::Vector, neuron_core::math::Matrix)>,
    /// The light, made in state 1 and released in state 3.
    pub light: Option<TunnelLight>,
}

impl Default for TunnelRun {
    fn default() -> Self {
        TunnelRun {
            state: 0,
            segment_index: 0,
            phase: 0.0,
            speed_clock: 0.0,
            frame: neuron_core::math::Transform::IDENTITY,
            ship_pose: None,
            light: None,
        }
    }
}

fn vlen(v: neuron_core::math::Vector) -> f64 {
    (e(v.x) * e(v.x) + e(v.y) * e(v.y) + e(v.z) * e(v.z)).sqrt()
}

fn normalized(v: neuron_core::math::Vector, length_sq: f64) -> neuron_core::math::Vector {
    let inv = 1.0 / length_sq.sqrt();
    neuron_core::math::Vector::new(r(inv * e(v.x)), r(inv * e(v.y)), r(inv * e(v.z)))
}

impl GateTunnel {
    /// `FGateTunnel::SetState(state)`: the state stored, then its entry:
    /// - 0: the ship's segment, phase and speed clock back to 0 and no
    ///   ship pose;
    /// - 1: every curve rebuilt ([`GateTunnel::build_curves`]) and the
    ///   directional light made, switched off until the draw, its
    ///   direction `(2u - 1, -5, 2v - 1)` normalised (two draws, `z`'s
    ///   first);
    /// - 2: the speed clock back to 0;
    /// - 3: the light released.
    #[track_caller]
    pub fn set_state(&mut self, rand: &mut CrtRand, state: u8) {
        self.run.state = state;
        match state {
            0 => {
                self.run.segment_index = 0;
                self.run.phase = 0.0;
                self.run.speed_clock = 0.0;
                self.run.ship_pose = None;
            }
            1 => {
                self.run.speed_clock = 0.0;
                self.build_curves(rand);
                let rand_z = f64::from(rand.rand()) * e(RAND_HALF_UNIT);
                let x = r(f64::from(rand.rand()) * e(RAND_HALF_UNIT) * 2.0 - 1.0);
                let z = r(rand_z * 2.0 - 1.0);
                let d = neuron_core::math::Vector::new(x, -5.0, z);
                let sq = e(d.y) * e(d.y) + e(d.z) * e(d.z) + e(d.x) * e(d.x);
                self.run.light = Some(TunnelLight {
                    direction: normalized(d, sq),
                    colour: [0xff, 0xff, 0xff, 0xff],
                    enabled: false,
                });
            }
            2 => self.run.speed_clock = 0.0,
            3 => self.run.light = None,
            _ => {}
        }
    }

    /// The start of `FGateTunnel::Draw`: nothing in state 0; a light that
    /// is off is switched on for the draw (and stays on). [`GateTunnel::draw`]
    /// is the whole draw.
    pub fn draw_begin(&mut self) {
        if self.run.state == 0 {
            return;
        }
        if let Some(light) = self.run.light.as_mut() {
            light.enabled = true;
        }
    }

    /// `FGateTunnel::Update(dt)`: nothing in state 0. In states 2 and 3 the
    /// speed ramps up over `time_to_max_speed`, the phase advances between
    /// the minimum and maximum speeds and the segment follows it; near the
    /// path's end every curve scrolls by [`SCROLL_SHIFT`] (drawing new
    /// values) and the ship moves back three segments; the ship's pose is
    /// the path at the phase, turned to look [`SHIP_LOOK_AHEAD`] further on
    /// ([`TunnelRun::ship_pose`], which the caller beams the ship to). A
    /// switched-on light flickers in colour and direction (five draws).
    /// The layers' textures scroll.
    #[track_caller]
    #[allow(clippy::too_many_lines)]
    pub fn update(&mut self, rand: &mut CrtRand, dt: f32) {
        use neuron_core::math::{Matrix, Vector};
        if self.run.state == 0 {
            return;
        }
        if self.run.state == 2 || self.run.state == 3 {
            let clock = e(dt) + e(self.run.speed_clock);
            self.run.speed_clock = r(clock);
            let mut ratio = clock / e(self.time_to_max_speed);
            if 1.0 < ratio {
                ratio = 1.0;
            }
            let count = self.num_spline_control_points;
            let new_phase = (ratio * (e(self.max_speed) - e(self.min_speed)) + e(self.min_speed))
                * e(dt)
                + e(self.run.phase);
            self.run.phase = r(new_phase);
            self.run.segment_index =
                neuron_core::num::trunc_to_i32(f64::from(count - 1) * new_phase);
            let limit = count - SCROLL_LIMIT_PAD;
            if self.run.segment_index >= limit {
                self.rebuild_path(rand, SCROLL_SHIFT);
                let _ = self.rotation.scroll(rand, SCROLL_SHIFT);
                let _ = self.radius.scroll(rand, SCROLL_SHIFT);
                self.rebuild_color_offsets(rand, SCROLL_SHIFT);
                let _ = self.brightness.scroll(rand, SCROLL_SHIFT);
                let segments = f64::from(count - 1);
                self.run.segment_index = 3;
                self.run.phase =
                    r(e(self.run.phase) - f64::from(limit) / segments + 3.0 / segments);
            }
            let here = self.run.phase;
            let ahead = r(e(SHIP_LOOK_AHEAD) + e(here));
            let sample = |t: f32, path: &[Curve; 3]| {
                Vector::new(
                    r(path[0].sample(t)),
                    r(path[1].sample(t)),
                    r(path[2].sample(t)),
                )
            };
            let frame = self.run.frame;
            let point = neuron_core::math::transform_xform(&frame, sample(here, &self.path));
            let ahead_point = neuron_core::math::transform_xform(&frame, sample(ahead, &self.path));
            let dir = Vector::new(
                r(e(ahead_point.x) - e(point.x)),
                r(e(ahead_point.y) - e(point.y)),
                r(e(ahead_point.z) - e(point.z)),
            );
            let inv = 1.0 / vlen(dir);
            let dir = Vector::new(r(e(dir.x) * inv), r(e(dir.y) * inv), r(e(dir.z) * inv));
            let back = Vector::new(-dir.x, -dir.y, -dir.z);
            let cross = Vector::new(
                r(e(back.y) * 0.0 - e(back.z)),
                r(e(back.z) * 0.0 - e(back.x) * 0.0),
                r(e(back.x) - e(back.y) * 0.0),
            );
            let right = Vector::new(-cross.x, -cross.y, -cross.z);
            let up = Vector::new(
                r(e(right.z) * e(back.y) - e(right.y) * e(back.z)),
                r(e(back.z) * e(right.x) - e(right.z) * e(back.x)),
                r(e(right.y) * e(back.x) - e(back.y) * e(right.x)),
            );
            let mut m = Matrix::IDENTITY;
            for (col, v) in [right, up, back].into_iter().enumerate() {
                let inv = 1.0 / vlen(v);
                m.m[0][col] = r(e(v.x) * inv);
                m.m[1][col] = r(e(v.y) * inv);
                m.m[2][col] = r(e(v.z) * inv);
            }
            self.run.ship_pose = Some((point, m));
        }
        if let Some(light) = self.run.light.as_mut()
            && light.enabled
        {
            let rand_a = r(f64::from(rand.rand()) * e(RAND_HALF_UNIT));
            let dim = 1.0 - f64::from(rand.rand()) * e(rand_a) * e(RAND_HALF_UNIT);
            let colour = [0.8f32, 0.8, 1.0].map(|c| r(e(c) * dim));
            let byte = |c: f32| {
                let v = neuron_core::num::trunc_to_i32(e(r(e(c) * 255.0)));
                v.clamp(0, 0xff) as u8
            };
            light.colour = [byte(colour[0]), byte(colour[1]), byte(colour[2]), 0xff];
            let w = e(LIGHT_DIR_WEIGHT);
            let d = light.direction;
            let d = Vector::new(r(w * e(d.x)), r(w * e(d.y)), r(w * e(d.z)));
            let rand_z = f64::from(rand.rand()) * e(RAND_HALF_UNIT);
            let rand_y = f64::from(rand.rand()) * e(RAND_HALF_UNIT);
            let jitter_x = f64::from(rand.rand()) * e(RAND_HALF_UNIT) * 2.0 - 1.0;
            let jitter_y = rand_y * 2.0 - 1.0;
            let jitter_z = r(rand_z * 2.0 - 1.0);
            let d = Vector::new(
                r(jitter_x + e(d.x)),
                r(jitter_y + e(d.y)),
                r(e(jitter_z) + e(d.z)),
            );
            let sq = e(d.x) * e(d.x) + e(d.y) * e(d.y) + e(d.z) * e(d.z);
            light.direction = normalized(d, sq);
        }
        for layer in &mut self.layers {
            layer.u_offset = r(e(dt) * e(layer.du) + e(layer.u_offset));
            layer.v_offset = r(e(dt) * e(layer.dv) + e(layer.v_offset));
        }
    }
}

/// How a tunnel layer's strips blend (`EmitLayer`'s blend function).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TunnelBlend {
    /// Layer 0: source alpha over inverse source alpha.
    Alpha,
    /// Layer 1: one over inverse source alpha (a premultiplied blend, not
    /// one over one).
    Premultiplied,
}

/// A vertex of a tunnel strip, as `EmitLayer` gives it to the immediate
/// renderer: the texture coordinates, the colour and the position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TunnelVertex {
    /// The position in the world.
    pub position: neuron_core::math::Vector,
    /// `u`, `v`.
    pub uv: [f32; 2],
    /// Red, green, blue and alpha.
    pub colour: [f32; 4],
}

/// One triangle strip around the tunnel between two path parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct TunnelStrip {
    /// The layer whose texture (frame 0) it binds.
    pub layer: usize,
    /// The layer's blend.
    pub blend: TunnelBlend,
    /// The strip's vertices, two per step around the ring.
    pub vertices: Vec<TunnelVertex>,
}

/// A tunnel's draw (`FGateTunnel::Draw`): no culling, blending on, depth
/// writes by `write_depth_buffer`, the strips in order.
#[derive(Clone, Debug, PartialEq)]
pub struct TunnelDraw {
    /// `write_depth_buffer`.
    pub write_depth: bool,
    /// Every layer's strips.
    pub strips: Vec<TunnelStrip>,
}

/// `BuildFrame`'s look-ahead along the path (a double).
const FRAME_EPS: f64 = 5e-6;
/// `EmitLayer`'s per-strip growth of the path step.
const STEP_GROWTH: f32 = 1.1;
/// `EmitLayer`'s alpha ramp bias.
const ALPHA_BIAS: f32 = 0.05;
/// 2 pi as a float.
const TWO_PI: f32 = 6.283_185_5;

impl GateTunnel {
    /// `FGateTunnel::Draw`: nothing in state 0; otherwise the light is
    /// switched on ([`GateTunnel::draw_begin`]) and each layer is emitted
    /// from 0.1 behind to 0.01 ahead of the ship, the step count negated
    /// (the strips run backwards along the path).
    pub fn draw(&mut self) -> Option<TunnelDraw> {
        self.draw_begin();
        self.geometry()
    }

    /// The geometry of [`GateTunnel::draw`] without its light switch
    /// (`None` in state 0).
    #[must_use]
    pub fn geometry(&self) -> Option<TunnelDraw> {
        if self.run.state == 0 {
            return None;
        }
        let mut strips = Vec::new();
        let steps = -self.num_t_steps;
        for index in 0..self.layers.len() {
            self.emit_layer(0.1, -0.01, index, steps, &mut strips);
        }
        Some(TunnelDraw {
            write_depth: self.write_depth_buffer,
            strips,
        })
    }

    /// `FGateTunnel::BuildFrame(t)`: the path's point at `t` in the frame,
    /// turned so its third column looks back along the path (the
    /// look-ahead steps back when stepping forward passes 1), its first
    /// the unnormalised left axis `-(forward x (0, 1, 0))` and its second
    /// `forward x left`.
    #[must_use]
    pub fn build_frame(&self, t: f32) -> neuron_core::math::Transform {
        use neuron_core::math::{Matrix, Transform, Vector};
        let ahead_sum = e(t) + FRAME_EPS;
        let ahead = if ahead_sum > 1.0 {
            r(e(t) - FRAME_EPS)
        } else {
            r(ahead_sum)
        };
        let at = |t: f32| {
            let local = Vector::new(
                r(self.path[0].sample(t)),
                r(self.path[1].sample(t)),
                r(self.path[2].sample(t)),
            );
            neuron_core::math::transform_xform(&self.run.frame, local)
        };
        let point = at(t);
        let ahead_point = at(ahead);
        let delta = Vector::new(
            r(e(ahead_point.x) - e(point.x)),
            r(e(ahead_point.y) - e(point.y)),
            r(e(ahead_point.z) - e(point.z)),
        );
        let inv = 1.0 / vlen(delta);
        let forward = Vector::new(
            r(-(e(delta.x) * inv)),
            r(-(e(delta.y) * inv)),
            r(-(e(delta.z) * inv)),
        );
        let cross = Vector::new(
            r(e(forward.y) * 0.0 - e(forward.z)),
            r(e(forward.z) * 0.0 - e(forward.x) * 0.0),
            r(e(forward.x) - e(forward.y) * 0.0),
        );
        let left = Vector::new(-cross.x, -cross.y, -cross.z);
        let up = Vector::new(
            r(e(left.z) * e(forward.y) - e(left.y) * e(forward.z)),
            r(e(forward.z) * e(left.x) - e(left.z) * e(forward.x)),
            r(e(left.y) * e(forward.x) - e(forward.y) * e(left.x)),
        );
        let rotation = Matrix {
            m: [
                [left.x, up.x, forward.x],
                [left.y, up.y, forward.y],
                [left.z, up.z, forward.z],
            ],
        };
        Transform::new(rotation, point)
    }

    /// `FGateTunnel::EmitLayer(t0, t1, layer)` with the step count `steps`
    /// as `Draw` sets it: the window `[t0, t1]` around the ship's phase,
    /// clamped to `[0, 1]`, cut into strips whose step grows by
    /// [`STEP_GROWTH`]; each strip's two rings take the radius curve
    /// blended toward `far_radius_factor` with distance from the ship, the
    /// path frames, the layer's alpha ramp (cubed), the layer colour plus
    /// the offset curves (blue reads the red curve, as the C++ does) times
    /// the brightness, and go around in `num_s_steps` steps. A third layer
    /// is refused (the loader keeps two).
    #[allow(clippy::too_many_lines)]
    fn emit_layer(&self, t0: f32, t1: f32, index: usize, steps: f32, out: &mut Vec<TunnelStrip>) {
        use neuron_core::math::Vector;
        use std::cmp::Ordering;
        let Some(layer) = self.layers.get(index) else {
            return;
        };
        let blend = match index {
            0 => TunnelBlend::Alpha,
            1 => TunnelBlend::Premultiplied,
            _ => return,
        };
        let mut step = r(1.0 / e(steps));
        let ring_step = r(1.0 / e(self.num_s_steps));
        let phase = e(self.run.phase);
        let start_sum = (e(t0) + phase).clamp(0.0, 1.0);
        let start = r(start_sum);
        let end = r((e(t1) + phase).clamp(0.0, 1.0));
        let span = r((e(end) - start_sum).abs());
        let fraction = |t: f32| r(((e(t) - phase).abs() / e(span)).clamp(0.0, 1.0));
        let progress = |t: f32| {
            let p = (e(t) - e(start)).abs() / e(span) + e(ALPHA_BIAS);
            if p < 1.0 { p } else { 1.0 }
        };
        let mut t = start;
        loop {
            // Forward steps run while `t < end`, backward ones while
            // `t > end`; a NaN stops either.
            let wanted = if step > 0.0 {
                Ordering::Less
            } else {
                Ordering::Greater
            };
            if t.partial_cmp(&end) != Some(wanted) {
                break;
            }
            let grown = e(STEP_GROWTH) * e(step);
            step = r(grown);
            let unclamped = r(e(t) + grown);
            let mut next = unclamped;
            if 0.0 > unclamped {
                next = 0.0;
            }
            if grown > 0.0 {
                if end < next {
                    next = end;
                }
            } else if end > next {
                next = end;
            }
            let size = |t: f32, f: f32| {
                let radius = self.radius.sample(t) * e(layer.radius_factor);
                r((radius * e(self.far_radius_factor) - radius) * e(f) + radius)
            };
            let size0 = size(t, fraction(t));
            let size1 = size(next, fraction(next));
            let frame0 = self.build_frame(t);
            let frame1 = self.build_frame(next);

            let (from, to) = if step < 0.0 {
                (layer.far_alpha, layer.near_alpha)
            } else {
                (layer.near_alpha, layer.far_alpha)
            };
            let range = e(to) - e(from);
            let base0 = r(range * progress(t) + e(from));
            let alpha0 = r(e(base0) * e(base0) * e(base0));
            let base1 = progress(next) * e(r(range)) + e(from);
            let alpha1 = r(base1 * base1 * base1);

            let red = &self.color_offset[0];
            let green = &self.color_offset[1];
            let c = layer.color;
            let mut colour0 = [
                r(e(c[0]) + e(r(red.sample(t)))),
                r(e(c[1]) + e(r(green.sample(t)))),
                r(e(c[2]) + e(r(red.sample(t)))),
            ];
            let mut colour1 = [
                r(e(c[0]) + e(r(red.sample(next)))),
                r(e(c[1]) + e(r(green.sample(next)))),
                r(e(c[2]) + red.sample(next)),
            ];
            let b0 = self.brightness.sample_float_fraction(t);
            let b1 = self.brightness.sample_float_fraction(next);
            for v in &mut colour0 {
                *v = r(e(*v) * b0);
            }
            for v in &mut colour1 {
                *v = r(e(*v) * b1);
            }

            let mut vertices = Vec::new();
            let mut angle = 0.0f32;
            loop {
                let radians = e(angle) * e(TWO_PI);
                let (sin, cos) = radians.sin_cos();
                let ring0 = Vector::new(r(e(size0) * cos), r(e(size0) * sin), 0.0);
                let ring1 = Vector::new(r(e(size1) * cos), r(e(size1) * sin), 0.0);
                let rotated0 = neuron_core::math::rotate(&frame0, ring0);
                let rotated1 = neuron_core::math::rotate(&frame1, ring1);
                let u = r(e(angle) + e(layer.u_offset));
                let place = |f: &neuron_core::math::Transform, v: Vector| {
                    Vector::new(
                        r(e(f.translation.x) + e(v.x)),
                        r(e(f.translation.y) + e(v.y)),
                        r(e(f.translation.z) + e(v.z)),
                    )
                };
                vertices.push(TunnelVertex {
                    position: place(&frame0, rotated0),
                    uv: [u, r(e(t) * e(layer.v_scale) + e(layer.v_offset))],
                    colour: [colour0[0], colour0[1], colour0[2], alpha0],
                });
                vertices.push(TunnelVertex {
                    position: place(&frame1, rotated1),
                    uv: [u, r(e(next) * e(layer.v_scale) + e(layer.v_offset))],
                    colour: [colour1[0], colour1[1], colour1[2], alpha1],
                });
                let angle_sum = e(angle) + e(ring_step);
                angle = r(angle_sum);
                // Above 1 or NaN stops.
                if angle_sum.partial_cmp(&1.0).is_none_or(Ordering::is_gt) {
                    break;
                }
            }
            out.push(TunnelStrip {
                layer: index,
                blend,
                vertices,
            });
            t = unclamped;
        }
    }
}

impl GateTunnel {
    /// The control-point count as the curves take it (none when not
    /// positive).
    fn count(&self) -> usize {
        usize::try_from(self.num_spline_control_points).unwrap_or(0)
    }

    /// `RebuildPath(shift)`: with a shift, X and Y scroll by it and Z
    /// stays. Otherwise X is drawn from `[-x_range/2, x_range/2]` with its
    /// first three values zeroed, Y from `[-y_range/2, y_range/2]` with its
    /// first three zeroed, and Z falls away linearly,
    /// `-(i * z_range / count) - 5`.
    #[track_caller]
    pub fn rebuild_path(&mut self, rand: &mut CrtRand, shift: usize) {
        if shift > 0 {
            let _ = self.path[0].scroll(rand, shift);
            let _ = self.path[1].scroll(rand, shift);
            return;
        }
        let count = self.count();
        let [x_range, y_range, z_range] = self.range;
        let x = &mut self.path[0];
        x.minimum = r(e(x_range) * -0.5);
        x.maximum = r(e(x_range) * 0.5);
        let (minimum, maximum) = (x.minimum, x.maximum);
        let mut values: Vec<f32> = (0..count)
            .map(|_| random_in_range(rand, minimum, maximum))
            .collect();
        for v in values.iter_mut().take(3) {
            *v = 0.0;
        }
        x.set_from_samples(count, &values, 1);
        self.path[1].randomize(rand, count, r(e(y_range) * -0.5), r(e(y_range) * 0.5), 3, 0);
        let n = f64::from(self.num_spline_control_points);
        let z: Vec<f32> = (0..self.num_spline_control_points)
            .map(|i| r(-(f64::from(i) * e(z_range) / n) - 5.0))
            .collect();
        self.path[2].set_from_samples(count, &z, 1);
    }

    /// `RebuildColorOffsets(shift)`: with a shift, the three curves scroll
    /// by [`SCROLL_SHIFT`] (the reference's constant, not the argument);
    /// otherwise each is drawn from its channel of `min_rgb`..`max_rgb`.
    #[track_caller]
    pub fn rebuild_color_offsets(&mut self, rand: &mut CrtRand, shift: usize) {
        if shift > 0 {
            for curve in &mut self.color_offset {
                let _ = curve.scroll(rand, SCROLL_SHIFT);
            }
            return;
        }
        let count = self.count();
        for (i, curve) in self.color_offset.iter_mut().enumerate() {
            curve.randomize(rand, count, self.min_rgb[i], self.max_rgb[i], 0, 0);
        }
    }

    /// The build `GateTunnelIniLoad` (and the state-1 entry) makes of every
    /// curve: the path, the radius, the rotation (its first three zeroed),
    /// the colour offsets and the brightness in `[0.5, 1]`.
    #[track_caller]
    pub fn build_curves(&mut self, rand: &mut CrtRand) {
        let count = self.count();
        self.rebuild_path(rand, 0);
        self.radius
            .randomize(rand, count, self.min_radius, self.max_radius, 0, 0);
        self.rotation
            .randomize(rand, count, self.min_rotation, self.max_rotation, 3, 0);
        self.rebuild_color_offsets(rand, 0);
        self.brightness.randomize(rand, count, 0.5, 1.0, 0, 0);
    }
}

/// The client's tunnels (`G_GateTunnels`) and the file they come from
/// (`g_display.gate_tunnels`, `[Data] gate_tunnels`).
#[derive(Clone, Debug, Default)]
pub struct GateTunnels {
    /// The data-relative path; empty reads nothing.
    pub path: Vec<u8>,
    /// `[Data] jump_effect`, which the space scene's load reads with the
    /// tunnels (`LoadSpaceSceneSlice`, [`crate::jump::load_jump_effects`]);
    /// empty reads nothing.
    pub jump_effect_path: Vec<u8>,
    /// The loaded tunnels.
    pub tunnels: Vec<GateTunnel>,
}

impl GateTunnels {
    /// The space entry's `GateTunnelIniLoad(GetFileSysPath(path))`: the
    /// tunnels replaced by the file's (none when it does not open, as after
    /// `GateTunnelsClear`), each with its curves built from `rand`.
    #[track_caller]
    pub fn load(&mut self, source: Option<&dyn DataSource>, rand: &mut CrtRand) {
        self.tunnels = source
            .filter(|_| !self.path.is_empty())
            .and_then(|s| load_gate_tunnels(s, &self.path, rand))
            .unwrap_or_default();
    }
}

/// Three byte values over 255, read as the reference reads them (the
/// third first).
fn rgb(reader: &mut IniReader) -> [f32; 3] {
    let channel = |reader: &mut IniReader, i| r(f64::from(reader.value_int(i)) * e(INV_255));
    let b = channel(reader, 2);
    let g = channel(reader, 1);
    let red = channel(reader, 0);
    [red, g, b]
}

/// `GateTunnelIniLoad(path)`: every `[gate_tunnel]` in order with the
/// `[layer]` sections after it; a third layer is reported and skipped. A
/// `[layer]` before any tunnel is skipped (the reference writes through a
/// null tunnel there). A tunnel with control points has its curves built
/// from `rand` when its section's values are read. None when the file does
/// not open.
#[must_use]
#[track_caller]
pub fn load_gate_tunnels(
    source: &dyn DataSource,
    path: &[u8],
    rand: &mut CrtRand,
) -> Option<Vec<GateTunnel>> {
    let mut reader = open_ini(source, path)?;
    let mut out: Vec<GateTunnel> = Vec::new();
    while reader.read_header() {
        if reader.is_header(b"gate_tunnel") {
            let mut t = GateTunnel::default();
            while reader.read_value() {
                let f = |reader: &mut IniReader| r(reader.value_float(0));
                if reader.is_value(b"nickname") {
                    t.id = create_id(&reader.value_string());
                } else if reader.is_value(b"write_depth_buffer") {
                    t.write_depth_buffer = f(&mut reader) != 0.0;
                } else if reader.is_value(b"num_spline_control_points") {
                    t.num_spline_control_points =
                        neuron_core::num::trunc_to_i32_via_i64(e(f(&mut reader)));
                } else if reader.is_value(b"x_range") {
                    t.range[0] = f(&mut reader);
                } else if reader.is_value(b"y_range") {
                    t.range[1] = f(&mut reader);
                } else if reader.is_value(b"z_range") {
                    t.range[2] = f(&mut reader);
                } else if reader.is_value(b"min_radius") {
                    t.min_radius = f(&mut reader);
                } else if reader.is_value(b"max_radius") {
                    t.max_radius = f(&mut reader);
                } else if reader.is_value(b"far_radius_factor") {
                    t.far_radius_factor = f(&mut reader);
                } else if reader.is_value(b"min_speed") {
                    t.min_speed = f(&mut reader);
                } else if reader.is_value(b"max_speed") {
                    t.max_speed = f(&mut reader);
                } else if reader.is_value(b"time_to_max_speed") {
                    t.time_to_max_speed = f(&mut reader);
                } else if reader.is_value(b"num_t_steps") {
                    t.num_t_steps = f(&mut reader);
                } else if reader.is_value(b"num_s_steps") {
                    t.num_s_steps = f(&mut reader);
                } else if reader.is_value(b"min_rotation") {
                    t.min_rotation = f(&mut reader);
                } else if reader.is_value(b"max_rotation") {
                    t.max_rotation = f(&mut reader);
                } else if reader.is_value(b"min_rgb") {
                    t.min_rgb = rgb(&mut reader);
                } else if reader.is_value(b"max_rgb") {
                    t.max_rgb = rgb(&mut reader);
                }
            }
            if t.num_spline_control_points > 0 {
                t.build_curves(rand);
            }
            out.push(t);
        } else if reader.is_header(b"layer") {
            let Some(t) = out.last_mut() else {
                continue;
            };
            if t.layers.len() >= 2 {
                neuron_core::diag::dump(
                    neuron_core::diag::DumpFlags::WARNING,
                    &format!(
                        "Client\\Space\\GateTunnel.cpp(233) : *** WARNING: more than two layers specified in gate tunnel {}",
                        t.id
                    ),
                );
                continue;
            }
            let mut layer = TunnelLayer::default();
            while reader.read_value() {
                if reader.is_value(b"color") {
                    layer.color = rgb(&mut reader);
                }
                if reader.is_value(b"near_alpha") {
                    layer.near_alpha = r(reader.value_float(0));
                } else if reader.is_value(b"far_alpha") {
                    layer.far_alpha = r(reader.value_float(0));
                } else if reader.is_value(b"radius_factor") {
                    layer.radius_factor = r(reader.value_float(0));
                } else if reader.is_value(b"u_offset") {
                    layer.u_offset = r(reader.value_float(0));
                } else if reader.is_value(b"v_offset") {
                    layer.v_offset = r(reader.value_float(0));
                } else if reader.is_value(b"du") {
                    layer.du = r(reader.value_float(0));
                } else if reader.is_value(b"dv") {
                    layer.dv = r(reader.value_float(0));
                } else if reader.is_value(b"v_scale") {
                    layer.v_scale = r(reader.value_float(0));
                } else if reader.is_value(b"texture") {
                    layer.texture = Some(reader.value_string());
                }
            }
            t.layers.push(layer);
        }
    }
    Some(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_spline_passes_through_its_values_with_natural_ends() {
        let y = [0.0f32, 1.0, 0.0, 1.0];
        let c = solve_spline(&y, 3);
        assert_eq!(c.len(), 3);
        for (i, seg) in c.iter().enumerate() {
            assert!((seg.eval(0.0) - f64::from(y[i])).abs() < 1e-6);
            assert!((seg.eval(1.0) - f64::from(y[i + 1])).abs() < 1e-5);
        }
        // Continuous slopes at the joints.
        let slope = |s: &Coeff, t: f64| {
            f64::from(s.c1) + 2.0 * f64::from(s.c2) * t + 3.0 * f64::from(s.c3) * t * t
        };
        assert!((slope(&c[0], 1.0) - slope(&c[1], 0.0)).abs() < 1e-5);
    }

    #[test]
    fn a_random_curve_keeps_its_range_and_zeroed_ends() {
        let mut rand = CrtRand::default();
        let mut curve = Curve::default();
        curve.randomize(&mut rand, 11, -2.0, 3.0, 3, 1);
        assert_eq!(curve.samples.len(), 11);
        assert_eq!(&curve.samples[..3], &[0.0; 3]);
        assert_eq!(curve.samples[10], 0.0);
        assert!(curve.samples.iter().all(|&v| (-2.0..=3.0).contains(&v)));
        assert_eq!(curve.sample(1.0), 0.0, "the last value");
        assert_eq!(curve.coeffs.len(), 10);
        let tail = curve.samples[9];
        assert_eq!(curve.scroll(&mut rand, 9), 0.0, "(11 - 9) / 10 is 0");
        assert_eq!(curve.samples[0], curve.samples[0]);
        assert_ne!(curve.samples[8], tail, "redrawn past the shift");
    }

    #[test]
    fn the_file_reads_over_the_defaults() {
        struct One(&'static [u8]);
        impl DataSource for One {
            fn read(&self, _: &[u8]) -> Option<Vec<u8>> {
                Some(self.0.to_vec())
            }
        }
        let src = One(b"[layer]\n[gate_tunnel]\nnickname = jump\nmax_rgb = 255, 0, 51\n\
            num_spline_control_points = 7.9\n[layer]\ncolor = 0, 255, 0\ndu = 1\n[layer]\n[layer]\n");
        let mut rand = CrtRand::default();
        let t = load_gate_tunnels(&src, b"t.ini", &mut rand).expect("opened");
        assert_eq!(t.len(), 1);
        // Seven control points: X, Y, radius, rotation, three colour
        // offsets and brightness draw seven each; Z is drawn from nothing.
        let mut fresh = CrtRand::default();
        for _ in 0..7 * 8 {
            let _ = fresh.rand();
        }
        assert_eq!(rand.rand(), fresh.rand(), "56 draws");
        assert_eq!(&t[0].path[0].samples[..3], &[0.0; 3]);
        assert_eq!(&t[0].rotation.samples[..3], &[0.0; 3]);
        assert_eq!(t[0].path[2].samples[1], r(-(0.0 / 7.0) - 5.0));
        assert_eq!(t[0].max_rgb[2], t[0].color_offset[2].maximum);
        assert_eq!(t[0].id, create_id(b"jump"));
        // 1/255 is a float, so 51/255 rounds past 0.2.
        assert_eq!(t[0].max_rgb, [1.0, 0.0, 0.200_000_02]);
        assert_eq!(t[0].num_spline_control_points, 7);
        assert_eq!(t[0].layers.len(), 2, "a third is refused");
        assert_eq!((t[0].layers[0].color[1], t[0].layers[0].du), (1.0, 1.0));
    }

    struct Src(&'static [u8]);
    impl DataSource for Src {
        fn read(&self, _: &[u8]) -> Option<Vec<u8>> {
            Some(self.0.to_vec())
        }
    }

    /// One tunnel of nine control points, as the shipped file has.
    pub(crate) fn one_tunnel(rand: &mut CrtRand) -> GateTunnel {
        let src = Src(
            b"[gate_tunnel]\nnickname = jump\nnum_spline_control_points = 9\n\
            x_range = 50\ny_range = 50\nz_range = 1000\nmin_speed = 0.1\nmax_speed = 0.2\n\
            time_to_max_speed = 1\n[layer]\n",
        );
        load_gate_tunnels(&src, b"t.ini", rand)
            .expect("opened")
            .remove(0)
    }

    #[test]
    fn a_running_tunnel_carries_the_ship_and_lights_its_draw() {
        let mut rand = CrtRand::default();
        let mut t = one_tunnel(&mut rand);
        let mut fresh = rand.clone();
        t.set_state(&mut rand, 1);
        // State 1 redraws the eight curves' nine values and aims the light.
        for _ in 0..9 * 8 + 2 {
            let _ = fresh.rand();
        }
        assert_eq!(rand, fresh, "74 draws");
        assert!(!t.run.light.as_ref().expect("the light").enabled);
        t.draw_begin();
        assert!(t.run.light.as_ref().expect("the light").enabled);

        t.set_state(&mut rand, 2);
        let mut last = 0.0;
        let mut scrolls = 0;
        for _ in 0..60 {
            t.update(&mut rand, 0.05);
            if t.run.phase < last {
                // Near the end the curves scroll and the ship moves back.
                assert_eq!(t.run.segment_index, 3);
                scrolls += 1;
            }
            last = t.run.phase;
            let (p, o) = t.run.ship_pose.expect("the ship's pose");
            assert!(p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
            assert!(o.m.iter().flatten().all(|v| v.is_finite()), "{o:?}");
        }
        assert!(scrolls > 0, "the path scrolled");
        t.set_state(&mut rand, 3);
        assert!(t.run.light.is_none(), "state 3 releases the light");
        t.set_state(&mut rand, 0);
        assert_eq!(
            (t.run.phase, t.run.segment_index, t.run.ship_pose),
            (0.0, 0, None)
        );
        let before = rand.clone();
        t.update(&mut rand, 0.05);
        assert_eq!(rand, before, "state 0 does nothing");
        assert!(t.draw().is_none(), "nor draws");
    }

    #[test]
    fn the_draw_rings_the_path_behind_the_ship() {
        let mut rand = CrtRand::default();
        let mut t = one_tunnel(&mut rand);
        t.layers.push(TunnelLayer::default());
        t.set_state(&mut rand, 1);
        t.set_state(&mut rand, 2);
        for _ in 0..20 {
            t.update(&mut rand, 0.05);
        }
        let before = rand.clone();
        let draw = t.draw().expect("a running tunnel draws");
        assert_eq!(rand, before, "the draw makes no draws");
        assert!(draw.write_depth);
        assert!(t.run.light.as_ref().is_some_and(|l| l.enabled));
        let blends: Vec<_> = draw.strips.iter().map(|s| (s.layer, s.blend)).collect();
        assert!(blends.contains(&(0, TunnelBlend::Alpha)));
        assert!(blends.contains(&(1, TunnelBlend::Premultiplied)));
        let first = blends.iter().filter(|b| b.0 == 0).count();
        assert!(first > 1, "{first} strips");
        // Twelve steps around: 0 to 1 inclusive, two vertices each.
        for strip in &draw.strips {
            assert_eq!(strip.vertices.len(), 2 * 13);
            for v in &strip.vertices {
                assert!(v.position.x.is_finite() && v.position.z.is_finite());
            }
        }
        // The ring's vertices sit off the path's point (the frame's left
        // axis is not normalised, as the C++'s is not).
        let strip = &draw.strips[0];
        let centre = t.build_frame(t.run.phase + 0.1).translation;
        let v = strip.vertices[0].position;
        let d =
            ((v.x - centre.x).powi(2) + (v.y - centre.y).powi(2) + (v.z - centre.z).powi(2)).sqrt();
        let radius = t.radius.sample(t.run.phase + 0.1) as f32;
        assert!(d > 0.0 && radius > 0.0, "{d} {radius}");
        // The first strip starts at the layer's scrolled `u` and its alpha
        // ramps from the far end (a backward step).
        assert_eq!(strip.vertices[0].uv[0], t.layers[0].u_offset);
        assert!(strip.vertices[0].colour[3] < 1.0);
    }
}
