//! An asteroid field's band (`[Band]`, D1724, PT42): the ring of textured
//! quads around the field's zone that shows from afar (`cli_asteroid.cpp`:
//! `BandApplyTints`, `BandSetAmbientIncrease`, `BandBuildExclusionRings`,
//! `BandBakeLighting`, `BandUpdate`, `BandUpdateSpokeFade`,
//! `BandDrawPiece`). Arithmetic follows T11: each `float` store of the
//! reference rounds an `f64` evaluation.

use game_sim::data::zone::Zone;
use neuron_core::math::{Vector, transform_matrix};
use neuron_core::num::trunc_to_i32;

use super::asteroid_field::Band;

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// `FloatToIntTrunc`: the argument rounded to a `float`, then truncated.
fn ftrunc(v: f64) -> i32 {
    trunc_to_i32(e(r(v)))
}

/// `1.0f / sqrtf(x)`: the root of the stored sum, stored as `sqrtf`
/// returns it, then its reciprocal stored.
fn inv_sqrtf(sum: f64) -> f32 {
    r(1.0 / e(r(e(r(sum)).sqrt())))
}

/// `a < b`, false when unordered (the reference's x87 tests).
fn below(a: f32, b: f32) -> bool {
    a < b
}

/// `kBandLightSoft`: the two-sided light's soft threshold.
const LIGHT_SOFT: f32 = 0.75;

/// One point of the ring (a 0x3c-byte particle): its position, half
/// height (`+0x0c`), outward normal (`+0x10`), the lit colours of its two
/// sides (`+0x1c`, `+0x28`), fade (`+0x34`) and whether the camera is on
/// its normal's side (`+0x38`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandPoint {
    pub pos: [f32; 3],
    pub half_height: f32,
    pub normal: [f32; 3],
    pub side_a: [f32; 3],
    pub side_b: [f32; 3],
    pub fade: f32,
    pub facing: bool,
}

impl Default for BandPoint {
    /// The constructor's loop.
    fn default() -> Self {
        BandPoint {
            pos: [0.0; 3],
            half_height: 1000.0,
            normal: [0.0; 3],
            side_a: [1.0; 3],
            side_b: [0.2; 3],
            fade: 1.0,
            facing: true,
        }
    }
}

/// One render part (a 0x18-byte spoke): its points `[start, end)`, the
/// piece's position and radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandSpoke {
    pub start: i32,
    pub end: i32,
    pub pos: [f32; 3],
    pub radius: f32,
}

/// The lights the bake takes (`SpaceCollectNearbyLights(16, zone, 100)`
/// and `EngineLightSample`): `None` when no light is near; otherwise the
/// system's ambient bytes and up to four directional lights' unit
/// directions and colours.
#[derive(Clone, Debug, PartialEq)]
pub struct BandLights {
    pub ambient: [u8; 3],
    pub lights: Vec<([f32; 3], [f32; 3])>,
}

/// One quad of a piece: the points' corners with their colours, alpha and
/// texture columns (`BandDrawPiece`'s two triangles).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandQuad {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub half_height: [f32; 2],
    pub color_a: [f32; 4],
    pub color_b: [f32; 4],
    pub u: [f32; 2],
}

/// A band built about its zone.
#[derive(Clone, Debug, PartialEq)]
pub struct BandRing {
    /// The texture shape's name.
    pub shape: Option<Vec<u8>>,
    /// `+0x0c`, `+0x18`: the tinted diffuse and ambient.
    pub tinted_diffuse: [f32; 3],
    pub tinted_ambient: [f32; 3],
    /// `+0x30`: the field's `ambient_increase` over 255.
    pub ambient_increase: [f32; 3],
    /// `+0x08`: `ambient_intensity`.
    pub ambient_intensity: f32,
    /// `+0x64..+0x70`: the fade distances times the height.
    pub fade: [f32; 4],
    /// `+0x4c`: `vert_increase`.
    pub vert_increase: i32,
    /// `+0x50`: `cull_mode`.
    pub cull_mode: i32,
    /// `+0x54`: the fraction that caps the alphas; 1.
    pub max_alpha: f32,
    pub points: Vec<BandPoint>,
    pub spokes: Vec<BandSpoke>,
    /// `+0x7c`: the lighting was baked.
    pub baked: bool,
    /// `+0x80`: the updates before the bake.
    pub updates: i32,
    /// The quads the draws emitted since the last `band` record.
    pub quads_drawn: u32,
    /// The zone's position, where the bake takes its lights.
    pub zone_pos: [f32; 3],
    /// The shape's frame-0 texture once looked up: `Some(None)` for a
    /// shape not found.
    pub texture: Option<Option<u32>>,
    /// What the last bake took, for the `band` record: the ambient bytes,
    /// the ambient before and after the scale with the scale between, then
    /// each light's direction and colour.
    pub bake_inputs: Vec<f32>,
}

/// What the `band` record keeps of a field's band after its update (D1724,
/// PT42): the points and parts, the bake, the half height, the fade
/// distances, each point's fade and facing, the first point's colours and
/// the quads drawn since the last record.
#[derive(Clone, Debug, PartialEq)]
pub struct BandNote {
    pub zone: u32,
    pub parts: usize,
    pub baked: bool,
    pub half_height: f32,
    pub fade: [f32; 4],
    pub fades: Vec<f32>,
    pub facing: Vec<bool>,
    pub side_a: [f32; 3],
    pub side_b: [f32; 3],
    pub bake: Vec<f32>,
    pub quads: u32,
}

impl BandRing {
    /// The record's note, the drawn quads counted afresh.
    pub fn note(&mut self, zone: u32) -> BandNote {
        let first = self.points.first().copied().unwrap_or_default();
        let note = BandNote {
            zone,
            parts: self.spokes.len(),
            baked: self.baked,
            half_height: first.half_height,
            fade: self.fade,
            fades: self.points.iter().map(|p| p.fade).collect(),
            facing: self.points.iter().map(|p| p.facing).collect(),
            side_a: first.side_a,
            side_b: first.side_b,
            bake: self.bake_inputs.clone(),
            quads: self.quads_drawn,
        };
        self.quads_drawn = 0;
        note
    }
}

impl BandRing {
    /// `BandApplyTints`, `BandSetAmbientIncrease` and
    /// `BandBuildExclusionRings` for `band` about `zone`.
    #[must_use]
    pub fn build(
        band: &Band,
        diffuse: [f32; 3],
        ambient: [f32; 3],
        increase: [u8; 3],
        zone: &Zone,
    ) -> Self {
        let cs = band.color_shift;
        let tint = |t: [f32; 3]| [0, 1, 2].map(|i| r(e(cs[i]) * e(t[i])).min(1.0));
        let mut ring = BandRing {
            shape: band.shape.clone(),
            tinted_diffuse: tint(diffuse),
            tinted_ambient: tint(ambient),
            ambient_increase: increase.map(|b| r(e(f32::from(b)) * e(1.0_f32 / 255.0))),
            ambient_intensity: band.ambient_intensity,
            fade: band.fade,
            vert_increase: i32::try_from(band.vert_increase).unwrap_or(i32::MAX),
            cull_mode: band.cull_mode.cast_signed(),
            max_alpha: 1.0,
            points: Vec::new(),
            spokes: Vec::new(),
            baked: false,
            updates: 0,
            quads_drawn: 0,
            zone_pos: [zone.pos.x, zone.pos.y, zone.pos.z],
            texture: None,
            bake_inputs: Vec::new(),
        };
        ring.build_rings(band, zone);
        ring
    }

    /// `BandBuildExclusionRings`.
    fn build_rings(&mut self, band: &Band, zone: &Zone) {
        let (sx, sz) = {
            let z = if zone.size.z < 0.1 {
                zone.size.x
            } else {
                zone.size.z
            };
            (zone.size.x, z)
        };
        let mut height = band.height;
        let count_f = r((e(sx) + e(sz)) * e(std::f32::consts::PI)
            / (e(band.texture_aspect) * e(height))
            + e(0.5_f32));
        let count = ftrunc(e(count_f)) * self.vert_increase;
        let n = usize::try_from(count).unwrap_or(0);
        self.points = vec![BandPoint::default(); n];
        self.fade = self.fade.map(|f| r(e(f) * e(height)));
        height = r(e(height) * 0.5);
        let offset = band.offset;
        let radius = |s: f32| {
            if band.offset_percent {
                r(e(s) * e(offset))
            } else {
                r(e(s) - e(offset))
            }
        };
        let (rx, rz) = (radius(sx), radius(sz));
        let pos = zone.pos;
        for (i, p) in self.points.iter_mut().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let angle = r(e(r(i as f64)) / e(r(n as f64)) * e(std::f32::consts::TAU));
            let cos = r(e(angle).cos());
            let sin = r(e(angle).sin());
            let local = Vector::new(r(e(cos) * e(rx)), 0.0, r(e(sin) * e(rz)));
            let world = transform_matrix(&zone.orientation, local);
            p.pos = [
                r(e(world.x) + e(pos.x)),
                r(e(world.y) + e(pos.y)),
                r(e(world.z) + e(pos.z)),
            ];
            p.half_height = height;
        }
        self.build_normals();
        self.build_spokes(band.render_parts);
    }

    /// The points' normals from their neighbours (`0054cb81..0054cd43`),
    /// with the reference's products by 0.
    fn build_normals(&mut self) {
        let n = self.points.len();
        if n == 0 {
            return;
        }
        for c in 0..n {
            let prev = (c + n - 1) % n;
            let next = (c + 1) % n;
            let cur = self.points[c].pos;
            let np = self.points[next].pos;
            let pp = self.points[prev].pos;
            let dn = [0, 1, 2].map(|i| r(e(np[i]) - e(cur[i])));
            let dp = [0, 1, 2].map(|i| r(e(cur[i]) - e(pp[i])));
            let n1y0 = r(e(dn[1]) * 0.0);
            let mut n1z = r(e(dn[2]) - e(n1y0));
            let mut n1x = r(e(dn[0]) * 0.0 - e(dn[2]) * 0.0);
            let mut n1y = r(e(n1y0) - e(dn[0]));
            let inv1 = inv_sqrtf(e(n1x) * e(n1x) + e(n1y) * e(n1y) + e(n1z) * e(n1z));
            n1z = r(e(n1z) * e(inv1));
            n1x = r(e(n1x) * e(inv1));
            n1y = r(e(n1y) * e(inv1));
            let mut n2z = r(e(dp[2]) - e(dp[1]) * 0.0);
            let mut n2x = r(e(dp[0]) * 0.0 - e(dp[2]) * 0.0);
            let mut n2y = r(e(dp[1]) * 0.0 - e(dp[0]));
            let inv2 = inv_sqrtf(e(n2x) * e(n2x) + e(n2y) * e(n2y) + e(n2z) * e(n2z));
            n2z = r(e(n2z) * e(inv2));
            n2x = r(e(n2x) * e(inv2));
            n2y = r(e(n2y) * e(inv2));
            let nx = r(e(n2z) + e(n1z));
            let ny = r(e(n2x) + e(n1x));
            let nz = r(e(n2y) + e(n1y));
            let inv = inv_sqrtf(e(nx) * e(nx) + e(ny) * e(ny) + e(nz) * e(nz));
            self.points[c].normal = [r(e(nx) * e(inv)), r(e(ny) * e(inv)), r(e(nz) * e(inv))];
        }
    }

    /// The render parts: at most half the points, each a run of points with
    /// its middle and the larger distance to its ends.
    fn build_spokes(&mut self, render_parts: u32) {
        let count = i32::try_from(self.points.len()).unwrap_or(i32::MAX);
        let mut parts = i32::try_from(render_parts).unwrap_or(i32::MAX);
        let half = r(f64::from(count) * 0.5);
        if r(f64::from(parts)) > half {
            parts = ftrunc(e(half));
        }
        self.spokes.clear();
        if parts <= 0 {
            return;
        }
        let step = r(f64::from(count) / f64::from(parts));
        let mut acc = 0.0_f32;
        let mut start = 0;
        for _ in 0..parts {
            acc = r(e(acc) + e(step));
            let end = ftrunc(e(acc) + e(0.0001_f32));
            self.spokes.push(BandSpoke {
                start,
                end,
                pos: [0.0; 3],
                radius: 0.0,
            });
            start = end;
        }
        if count <= 0 {
            return;
        }
        let at = |i: i32| self.points[usize::try_from(i).unwrap_or(0)].pos;
        let wrap = |i: i32| if i >= count { i - count } else { i };
        for s in 0..self.spokes.len() {
            let (i0, i1) = (self.spokes[s].start, self.spokes[s].end);
            let diff = i1 - i0;
            let mid_off = ftrunc(f64::from(diff) * -0.5);
            let idx = wrap(i0 - mid_off);
            let pos = if diff % 2 == 0 {
                let (a, b) = (at(idx), at(wrap(idx + 1)));
                [0, 1, 2].map(|i| r((e(a[i]) + e(b[i])) * 0.5))
            } else {
                at(idx)
            };
            let dist = |p: [f32; 3]| {
                let d = [0, 1, 2].map(|i| r(e(pos[i]) - e(p[i])));
                r(e(r(e(d[0]) * e(d[0]) + e(d[1]) * e(d[1]) + e(d[2]) * e(d[2]))).sqrt())
            };
            let (d0, d1) = (dist(at(wrap(i0))), dist(at(wrap(i1))));
            self.spokes[s].pos = pos;
            self.spokes[s].radius = if d0 < d1 { d1 } else { d0 };
        }
    }

    /// `BandBakeLighting`: without a near light nothing is baked; otherwise
    /// each point's two sides take the ambient and the directional lights
    /// (wrapped by [`LIGHT_SOFT`]), clamped to 1.
    pub fn bake(&mut self, lights: Option<&BandLights>) {
        let Some(lights) = lights else {
            return;
        };
        // `(float(byte) * 0.003921569f + increase) * tint`, kept on the FPU
        // and stored once (li01's red byte 30 with an increase of 20 gives
        // 0x3e48c8c9, Jersey's band in run 49782612570, PT42). A band the
        // reference bakes inside its draw does it in 24 bits (D11).
        let amb = [0, 1, 2].map(|i| {
            r((e(f32::from(lights.ambient[i])) * e(0.003_921_569_f32)
                + e(self.ambient_increase[i]))
                * e(self.tinted_ambient[i]))
        });
        let before = amb;
        let amb = amb.map(|a| r(e(a) * e(self.ambient_intensity)));
        self.bake_inputs = lights.ambient.map(f32::from).to_vec();
        self.bake_inputs.extend(before);
        self.bake_inputs.push(self.ambient_intensity);
        self.bake_inputs.extend(amb);
        for (dir, color) in lights.lights.iter().take(4) {
            self.bake_inputs.extend(dir);
            self.bake_inputs.extend(color);
        }
        let diff = self.tinted_diffuse;
        let soft = e(LIGHT_SOFT);
        for p in &mut self.points {
            // The reference reads the normal's last two components and
            // the first lit colour (`Particles + 5`).
            let nrm = [p.normal[1], p.normal[2], p.side_a[0]];
            let mut a = amb;
            let mut b = amb;
            for (dir, color) in lights.lights.iter().take(4) {
                let dot = r(e(dir[0]) * e(nrm[0]) + e(dir[1]) * e(nrm[1]) + e(dir[2]) * e(nrm[2]));
                if -soft < e(dot) {
                    let t = r((soft + e(dot)) / (soft + 1.0));
                    for i in 0..3 {
                        b[i] = r(e(b[i]) + e(color[i]) * e(diff[i]) * e(t));
                    }
                }
                if -soft < -e(dot) {
                    let t = r((-e(dot) + soft) / (soft + 1.0));
                    for i in 0..3 {
                        a[i] = r(e(a[i]) + e(color[i]) * e(diff[i]) * e(t));
                    }
                }
            }
            p.side_a = a.map(|c| c.min(1.0));
            p.side_b = b.map(|c| c.min(1.0));
        }
        self.baked = true;
    }

    /// `BandUpdate`: the bake at the second update, then, unless the cap is
    /// below 0.001, each point's fade and facing about the camera.
    pub fn update(&mut self, camera: [f32; 3], lights: &dyn Fn() -> Option<BandLights>) {
        if !self.baked {
            self.updates += 1;
            if self.updates > 1 {
                self.bake(lights().as_ref());
            }
        }
        if e(self.max_alpha) < 0.001 {
            return;
        }
        let sq = self.fade.map(|f| r(e(f) * e(f)));
        for p in &mut self.points {
            update_point_fade(p, camera, sq);
        }
    }

    /// `BandDrawPiece(piece)`: the bake when not made, then the piece's quads
    /// in its two passes (the camera's back side first).
    pub fn draw_piece(
        &mut self,
        piece: usize,
        lights: &dyn Fn() -> Option<BandLights>,
    ) -> Vec<BandQuad> {
        if !self.baked {
            self.bake(lights().as_ref());
        }
        let piece = if piece < self.spokes.len() { piece } else { 0 };
        let mut out = Vec::new();
        if self.max_alpha < 0.01 {
            return out;
        }
        let Some(spoke) = self.spokes.get(piece).copied() else {
            return out;
        };
        let inv_vert = r(1.0 / f64::from(self.vert_increase));
        let count = i32::try_from(self.points.len()).unwrap_or(i32::MAX);
        let (mut u_cursor, mut u_next) = (0_i32, 1_i32);
        for pass in 0..2 {
            if pass + 1 == self.cull_mode || spoke.start >= spoke.end {
                continue;
            }
            let mut idx = spoke.start;
            let mut remaining = spoke.end - spoke.start;
            let mut part = spoke.start;
            loop {
                idx += 1;
                if u_next > self.vert_increase {
                    u_cursor -= self.vert_increase;
                    u_next -= self.vert_increase;
                }
                let wrap = if idx >= count { idx - count } else { idx };
                let pa = self.points[usize::try_from(part).unwrap_or(0)];
                let pb = self.points[usize::try_from(wrap).unwrap_or(0)];
                let draw = if pass == 0 {
                    !pa.facing || !pb.facing
                } else {
                    pa.facing && pb.facing
                };
                if draw {
                    let side = |p: &BandPoint| {
                        let mut alpha = p.fade;
                        if p.facing {
                            if self.cull_mode == 2 {
                                alpha = 0.0;
                            }
                            (p.side_a, alpha)
                        } else {
                            if self.cull_mode == 1 {
                                alpha = 0.0;
                            }
                            (p.side_b, alpha)
                        }
                    };
                    let (ca, mut aa) = side(&pa);
                    let (cb, mut ab) = side(&pb);
                    if !below(aa, 0.01) || !below(ab, 0.01) {
                        if self.max_alpha < aa {
                            aa = self.max_alpha;
                        }
                        if self.max_alpha < ab {
                            ab = self.max_alpha;
                        }
                        out.push(BandQuad {
                            a: pa.pos,
                            b: pb.pos,
                            half_height: [pa.half_height, pa.half_height],
                            color_a: [ca[0], ca[1], ca[2], aa],
                            color_b: [cb[0], cb[1], cb[2], ab],
                            u: [
                                r(f64::from(u_cursor) * e(inv_vert)),
                                r(f64::from(u_next) * e(inv_vert)),
                            ],
                        });
                    }
                }
                part += 1;
                u_cursor += 1;
                u_next += 1;
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }
        }
        self.quads_drawn += u32::try_from(out.len()).unwrap_or(u32::MAX);
        out
    }
}

/// `BandUpdateSpokeFade` for one point: its fade between the four squared
/// distances, then its facing and the fade of a point seen edge on.
fn update_point_fade(p: &mut BandPoint, camera: [f32; 3], sq: [f32; 4]) {
    let [inner, near, far, outer] = sq.map(e);
    let d = [0, 1, 2].map(|i| r(e(camera[i]) - e(p.pos[i])));
    let dist_sq = (e(d[0]) * e(d[0]) + e(d[2]) * e(d[2])) + e(d[1]) * e(d[1]);
    let mut inside = false;
    if dist_sq > near {
        if dist_sq < far {
            p.fade = 1.0;
        } else if dist_sq > outer {
            p.fade = 0.0;
        } else {
            p.fade = r((outer - dist_sq) / (outer - far));
        }
    } else if dist_sq < inner {
        p.fade = 0.0;
        inside = true;
    } else {
        p.fade = r((dist_sq - inner) / (near - inner));
    }
    if !below(0.0, p.fade) && !inside {
        return;
    }
    let inv = 1.0 / dist_sq.sqrt();
    let axis = p.normal;
    let dot =
        (e(d[2]) * inv * e(axis[2]) + e(d[1]) * inv * e(axis[1])) + e(d[0]) * inv * e(axis[0]);
    p.facing = dot > 0.0;
    let abs_dot = r(dot.abs());
    if abs_dot < 0.3 {
        p.fade = 0.0;
        return;
    }
    if abs_dot < 0.5 {
        p.fade = r((e(abs_dot) - e(0.3_f32)) * e(p.fade) * 5.0);
    }
}

/// `D3DBLEND_SRCALPHA` and `D3DBLEND_INVSRCALPHA`.
const BLEND: (u32, u32) = (5, 6);

/// `EnqueueAsteroidFarHelpers`' node of one piece of a field with several:
/// far beyond the draw range by its squared distance; nearer in the near
/// bucket, a piece within a quarter of the range pushed back to just
/// beyond that quarter.
#[must_use]
pub fn piece_key(
    at: [f32; 3],
    camera: [f32; 3],
    draw_range: f32,
) -> (neuron_client::engine::ModelPass, f32) {
    use neuron_client::engine::ModelPass;
    let (range_sq, near) = range_squares(draw_range);
    let [x, y, z] = [0, 1, 2].map(|i| e(at[i]) - e(camera[i]));
    let mut dist_sq = (z * z + x * x) + y * y;
    if e(range_sq) < dist_sq {
        return (ModelPass::Far, r(dist_sq));
    }
    if e(near) > dist_sq {
        dist_sq = (e(near) - dist_sq) * e(0.05) + e(near);
    }
    (ModelPass::Near, r(dist_sq))
}

/// `EnqueueAsteroidFarHelpers`' node of a field with one piece: by the
/// squared distance beyond its zone's surface toward the camera, at least
/// a quarter of the draw range squared.
#[must_use]
pub fn zone_key(
    zone: &game_sim::data::zone::Zone,
    camera: [f32; 3],
    draw_range: f32,
) -> (neuron_client::engine::ModelPass, f32) {
    use neuron_client::engine::ModelPass;
    let (range_sq, near) = range_squares(draw_range);
    let [x, y, z] = [
        zone.pos.x - camera[0],
        zone.pos.y - camera[1],
        zone.pos.z - camera[2],
    ];
    let sum = (e(y) * e(y) + e(z) * e(z)) + e(x) * e(x);
    // One Newton step of the reference's inverse square root estimate.
    let estimate = e(f32::from_bits(
        0x5f37_59df_u32.wrapping_sub(
            r(sum)
                .to_bits()
                .cast_signed()
                .wrapping_shr(1)
                .cast_unsigned(),
        ),
    ));
    let length = r((1.5 - estimate * estimate * sum * 0.5) * estimate * sum);
    let inv = 1.0 / e(length);
    let dir = neuron_core::math::Vector::new(r(e(x) * inv), r(e(y) * inv), r(e(z) * inv));
    let surface = r(zone.radius_along(dir));
    let mut score = near;
    // Unordered counts as beyond.
    if length > surface || length.is_nan() || surface.is_nan() {
        let over = e(length) - e(surface);
        score = r(over * over);
    }
    if score < near {
        score = near;
    }
    let pass = if score < range_sq {
        ModelPass::Near
    } else {
        ModelPass::Far
    };
    (pass, score)
}

/// The draw range squared, and its quarter squared.
fn range_squares(draw_range: f32) -> (f32, f32) {
    let quarter = e(draw_range) * 0.25;
    (r(e(draw_range) * e(draw_range)), r(quarter * quarter))
}

/// The quads as the backdrop pass's fans: each a fan of its four corners
/// (the reference's two triangles cover the same corners).
#[must_use]
pub fn fans(quads: &[BandQuad], texture: u32) -> Vec<neuron_client::engine::SceneFan> {
    use neuron_client::engine::FanVertex;
    quads
        .iter()
        .map(|q| {
            let at = |p: [f32; 3], h: f32, up: bool| {
                let y = if up {
                    r(e(p[1]) + e(h))
                } else {
                    r(e(p[1]) - e(h))
                };
                [p[0], y, p[2]]
            };
            let h = q.half_height[0];
            neuron_client::engine::SceneFan {
                texture,
                blend: BLEND,
                vertices: vec![
                    FanVertex {
                        position: at(q.a, h, true),
                        color: q.color_a,
                        uv: [q.u[0], 1.0],
                    },
                    FanVertex {
                        position: at(q.a, h, false),
                        color: q.color_a,
                        uv: [q.u[0], 0.0],
                    },
                    FanVertex {
                        position: at(q.b, h, false),
                        color: q.color_b,
                        uv: [q.u[1], 0.0],
                    },
                    FanVertex {
                        position: at(q.b, h, true),
                        color: q.color_b,
                        uv: [q.u[1], 1.0],
                    },
                ],
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Detroit's debris field's band (li01) about an unrotated ellipsoid of
    /// 17000 by 26000 at the origin.
    fn detroit() -> BandRing {
        let band = Band {
            shape: Some(b"debris_belt_04".to_vec()),
            render_parts: 10,
            height: 6000.0,
            offset: 2500.0,
            fade: [1.1, 1.45, 10.0, 11.0],
            texture_aspect: (f64::from(1.0_f32) * 1.15) as f32,
            vert_increase: 2,
            ..Band::default()
        };
        let mut zone = Zone::new(0);
        zone.shape = game_sim::data::zone::ZoneShape::Ellipsoid;
        zone.size = Vector::new(17000.0, 9000.0, 26000.0);
        BandRing::build(&band, [1.0; 3], [1.0; 3], [0; 3], &zone)
    }

    /// `EnqueueAsteroidFarHelpers`' nodes: a piece beyond the draw range in
    /// the far bucket by its squared distance, a nearer one in the near
    /// bucket, within a quarter of the range pushed back; a one-piece
    /// field by the way to its zone's surface, at least a quarter.
    #[test]
    fn the_pieces_are_queued_by_their_distance() {
        use neuron_client::engine::ModelPass;
        let at = |x: f32| piece_key([x, 0.0, 0.0], [0.0; 3], 20_000.0);
        assert_eq!(at(30_000.0), (ModelPass::Far, 9e8));
        assert_eq!(at(20_000.0), (ModelPass::Near, 4e8), "at the range");
        assert_eq!(at(10_000.0), (ModelPass::Near, 1e8));
        // 5000 squared is the quarter's; 25e6 - 1e6 by 0.05 beyond it.
        assert_eq!(at(1000.0), (ModelPass::Near, 26_200_000.0));

        let mut zone = Zone::new(0);
        zone.shape = game_sim::data::zone::ZoneShape::Sphere;
        zone.size = Vector::new(4000.0, 4000.0, 4000.0);
        zone.pos = Vector::new(30_000.0, 0.0, 0.0);
        let (pass, key) = zone_key(&zone, [0.0; 3], 20_000.0);
        assert_eq!(pass, ModelPass::Far);
        // 26000 beyond the surface, by the one-step length.
        assert!((key.sqrt() - 26_000.0).abs() < 60.0, "{key}");
        zone.pos = Vector::new(1000.0, 0.0, 0.0);
        assert_eq!(
            zone_key(&zone, [0.0; 3], 20_000.0),
            (ModelPass::Near, 25_000_000.0),
            "inside the zone"
        );
    }

    /// `BandBuildExclusionRings`: `ftol((17000 + 26000) * pi / (1.15 *
    /// 6000) + 0.5) * 2` = 40 points on the radii less the offset, ten
    /// parts of four, the fade distances times the height and the height
    /// halved.
    #[test]
    fn the_ring_takes_its_points_from_the_zone() {
        let ring = detroit();
        assert_eq!(ring.points.len(), 40);
        assert_eq!(ring.spokes.len(), 10);
        assert_eq!((ring.spokes[0].start, ring.spokes[0].end), (0, 4));
        assert_eq!(ring.spokes[9].end, 40);
        assert_eq!(ring.points[0].half_height, 3000.0);
        assert_eq!(ring.fade[1], (f64::from(1.45_f32) * 6000.0) as f32);
        let p = ring.points[0].pos;
        assert_eq!(p, [14500.0, 0.0, 0.0]);
        let q = ring.points[10].pos;
        assert!(q[0].abs() < 1e-2 && (q[2] - 23500.0).abs() < 1e-2, "{q:?}");
        // The first part's middle is between its points 2 and 3.
        let s = ring.spokes[0];
        assert!(s.radius > 0.0, "{s:?}");
    }

    /// `BandUpdate` from 38,600 away: the points nearer than the far fade
    /// distance face the camera fully unless seen edge on; the far side's
    /// points beyond 66000 are hidden. The second update bakes (no light:
    /// nothing).
    #[test]
    fn the_points_fade_by_distance_and_angle() {
        let mut ring = detroit();
        let camera = [20499.0, -93.0, -32777.0];
        ring.update(camera, &|| None);
        ring.update(camera, &|| None);
        assert!(!ring.baked);
        assert_eq!(ring.updates, 2);
        let shown = ring.points.iter().filter(|p| p.fade > 0.0).count();
        assert!(shown > 0 && shown < 40, "{shown}");
        let quads: usize = (0..ring.spokes.len())
            .map(|piece| ring.draw_piece(piece, &|| None).len())
            .sum();
        assert!(quads > 0, "{quads}");
        let note = ring.note(7);
        assert_eq!((note.zone, note.parts, note.fades.len()), (7, 10, 40));
        assert_eq!(note.quads, u32::try_from(quads).unwrap());
        assert_eq!(ring.quads_drawn, 0);
    }

    /// `BandBakeLighting`: a light facing the normals lights side B, the
    /// other side keeps the ambient.
    #[test]
    fn the_bake_lights_the_two_sides() {
        let mut ring = detroit();
        let lights = BandLights {
            ambient: [0, 0, 0],
            lights: vec![([1.0, 0.0, 0.0], [1.0, 1.0, 1.0])],
        };
        ring.bake(Some(&lights));
        assert!(ring.baked);
        let p = ring.points[0];
        // Point 0's normal reads (normal.y, normal.z, side_a.r = 1): its
        // dot with +x is normal.y.
        assert!(
            p.side_a
                .iter()
                .chain(&p.side_b)
                .all(|c| (0.0..=1.0).contains(c))
        );
    }

    /// The ambient side of a point no light reaches: li01's red ambient
    /// byte 30 over 255 plus the increase of 20 over 255, stored once, the
    /// reference's 0x3e48c8c9 for Jersey's band (run 49782612570, PT42);
    /// the bake's inputs are kept for the record.
    #[test]
    fn the_ambient_is_the_scaled_byte_and_the_increase_stored_once() {
        let band = Band {
            render_parts: 1,
            ..Band::default()
        };
        let mut zone = Zone::new(0);
        zone.size = Vector::new(1000.0, 1000.0, 1000.0);
        let mut ring = BandRing::build(&band, [1.0; 3], [1.0; 3], [20, 20, 30], &zone);
        ring.bake(Some(&BandLights {
            ambient: [30, 50, 80],
            lights: Vec::new(),
        }));
        let p = ring.points[0];
        assert_eq!(
            p.side_b.map(f32::to_bits),
            [0x3e48_c8c9, 0x3e8c_8c8d, 0x3edc_dcde]
        );
        assert_eq!(p.side_a, p.side_b);
        assert_eq!(ring.bake_inputs.len(), 10);
        assert_eq!(&ring.bake_inputs[..3], &[30.0, 50.0, 80.0]);
    }

    /// The fans: each quad's corners up and down at the half height, the
    /// texture columns across.
    #[test]
    fn a_quad_is_a_fan_of_four_corners() {
        let quad = BandQuad {
            a: [0.0, 10.0, 0.0],
            b: [5.0, 10.0, 0.0],
            half_height: [2.0, 2.0],
            color_a: [1.0, 1.0, 1.0, 0.5],
            color_b: [1.0, 1.0, 1.0, 0.25],
            u: [0.0, 0.5],
        };
        let fan = &fans(&[quad], 9)[0];
        assert_eq!(fan.texture, 9);
        let pos: Vec<_> = fan.vertices.iter().map(|v| v.position).collect();
        assert_eq!(
            pos,
            [
                [0.0, 12.0, 0.0],
                [0.0, 8.0, 0.0],
                [5.0, 8.0, 0.0],
                [5.0, 12.0, 0.0]
            ]
        );
        assert_eq!(fan.vertices[2].uv, [0.5, 0.0]);
    }
}
