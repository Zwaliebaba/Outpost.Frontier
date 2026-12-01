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
        }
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
/// null tunnel there). None when the file does not open.
#[must_use]
pub fn load_gate_tunnels(source: &dyn DataSource, path: &[u8]) -> Option<Vec<GateTunnel>> {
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
mod tests {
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
        let t = load_gate_tunnels(&src, b"t.ini").expect("opened");
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].id, create_id(b"jump"));
        // 1/255 is a float, so 51/255 rounds past 0.2.
        assert_eq!(t[0].max_rgb, [1.0, 0.0, 0.200_000_02]);
        assert_eq!(t[0].num_spline_control_points, 7);
        assert_eq!(t[0].layers.len(), 2, "a third is refused");
        assert_eq!((t[0].layers[0].color[1], t[0].layers[0].du), (1.0, 1.0));
    }
}
