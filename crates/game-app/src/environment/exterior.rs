//! A nebula's exterior, what a camera outside its fog sees (`cli_nebula.cpp`;
//! work package P5.8, D1724): the two fill sheets crossing the zone
//! (`FNebulaEffect::DrawFogShell`, `NebulaUpdateBoltCamera`) and the
//! exterior billboards on the zone's surface (`DrawBoltsPass`,
//! `NebulaDrawBolts`), whose anchors `NebulaRebuild` made at the system
//! entry and `NebulaOrientBolts` re-aims at the camera.
//!
//! Each part is built here as world-space quads; the space effects hand
//! them to the engine's backdrop pass (blended, without depth test or depth
//! writes).
//!
//! The comparisons keep the reference's unordered cases (a NaN goes the
//! way its `TEST AH` branch sends it), hence the negated comparisons.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use game_sim::data::zone::Zone;
use neuron_core::math::{Transform, Vector, inverse_transform};

use super::nebula::{BoltAnchor, Exterior};

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// `D3DBLEND_ONE`.
pub const BLEND_ONE: u32 = 2;
/// `D3DBLEND_SRCALPHA`.
pub const BLEND_SRC_ALPHA: u32 = 5;
/// `D3DBLEND_INVSRCALPHA`.
pub const BLEND_INV_SRC_ALPHA: u32 = 6;

/// A shape the exterior draws with: its texture's frame-0 handle, its UV
/// box (`U0`, `V0`, `U1`, `V1`) and whether its format has alpha
/// (the shape's alpha cache, `+0x04`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExteriorShape {
    pub texture: u32,
    pub uv: [f32; 4],
    pub has_alpha: bool,
}

/// One quad of the exterior: four corners with their texture coordinates,
/// one colour, the texture and the blend factors.
#[derive(Clone, Debug, PartialEq)]
pub struct ExteriorQuad {
    pub texture: u32,
    /// `Win3DSetBlendFunc(src, dest)`.
    pub blend: (u32, u32),
    /// Red, green, blue and alpha (`Win3DColor4f`, or the premultiplied
    /// `Win3DColor3f` of the additive path with alpha 1).
    pub color: [f32; 4],
    pub corners: [[f32; 3]; 4],
    pub uvs: [[f32; 2]; 4],
}

/// What the oracle's `nebext` record keeps of one nebula's exterior draw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExteriorNote {
    /// The zone's id.
    pub zone: u32,
    /// `+0x294`.
    pub fade: f32,
    /// The fill sheets' alphas (`FaceA`, `FaceB`); `None` without a fill
    /// shape or past the fade.
    pub sheets: Option<[f32; 2]>,
    /// Whether the zone's sphere was in view (`ClassifySphere` at 3 or
    /// more); the bolts are drawn only then.
    pub in_view: bool,
    /// Each drawn bolt: its world position, radius and alpha.
    pub bolts: Vec<([f32; 3], f32, f32)>,
}

/// `NebulaRebuild` when the `Nebula` option is applied after the load:
/// the anchors dropped, then, at a detail of at least 0.05, the base alpha
/// at `detail`, the anchors drawn from `rand` and placed on `zone`. Below
/// 0.05 the base alpha keeps its value.
pub fn rebuild(
    exterior: &mut Exterior,
    anchors: &mut Vec<BoltAnchor>,
    base_alpha: &mut f32,
    detail: f32,
    zone: &Zone,
    rand: &mut neuron_core::rng::CrtRand,
) {
    anchors.clear();
    if f64::from(detail) < 0.05 {
        return;
    }
    *base_alpha = exterior.base_alpha(detail);
    let mut made = exterior.rebuild_anchors(detail, rand);
    exterior.place_anchors(&mut made, detail, zone.pos, |p| zone.surface_point(p));
    *anchors = made;
}

/// A nebula's exterior state in space: the entry's anchors and exterior.
#[derive(Clone, Debug, PartialEq)]
pub struct NebulaExterior {
    /// `+0xe0`: the bolt anchors, placed on the zone's surface.
    pub anchors: Vec<BoltAnchor>,
    /// `[Exterior]`.
    pub exterior: Exterior,
    /// `+0xb8`: the base alpha at the detail.
    pub base_alpha: f32,
    /// `+0xd8`: the facing mode, 1 from the constructor and never changed.
    pub facing_mode: i32,
}

impl NebulaExterior {
    #[must_use]
    pub fn new(anchors: Vec<BoltAnchor>, exterior: Exterior, base_alpha: f32) -> Self {
        NebulaExterior {
            anchors,
            exterior,
            base_alpha,
            facing_mode: 1,
        }
    }

    /// `NebulaRebuild` when the `Nebula` option is applied after the load
    /// ([`rebuild`]).
    pub fn rebuild(&mut self, detail: f32, zone: &Zone, rand: &mut neuron_core::rng::CrtRand) {
        rebuild(
            &mut self.exterior,
            &mut self.anchors,
            &mut self.base_alpha,
            detail,
            zone,
            rand,
        );
    }

    /// `NebulaOrientBolts(target)`: each anchor's axis re-aimed square to
    /// the direction from the anchor to `target` when it is more than
    /// 0.25 along it.
    pub fn orient(&mut self, zone_pos: Vector, target: [f32; 3]) {
        let rel = [
            r(e(target[0]) - e(zone_pos.x)),
            r(e(target[1]) - e(zone_pos.y)),
            r(e(target[2]) - e(zone_pos.z)),
        ];
        for a in &mut self.anchors {
            let s = a.pos;
            let o = a.axis;
            let ax = e(rel[0]) - e(s[0]);
            let by = e(rel[1]) - e(s[1]);
            let c = e(rel[2]) - e(s[2]);
            let cf = r(c);
            let inv = r(e(1.0_f32) / ((c * e(cf) + by * by) + ax * ax).sqrt());
            let dx = r(ax * e(inv));
            let dy = by * e(inv);
            let dz_ext = e(cf) * e(inv);
            let dzf = r(dz_ext);
            let dot = ((dz_ext * e(o[2]) + dy * e(o[1])) + e(dx) * e(o[0])).abs();
            if dot > 0.25 {
                let cx = dy * e(o[2]) - e(dzf) * e(o[1]);
                let cy = e(dzf) * e(o[0]) - e(dx) * e(o[2]);
                let cz = e(dx) * e(o[1]) - dy * e(o[0]);
                let czf = r(cz);
                let cinv = r(e(1.0_f32) / ((cz * e(czf) + cy * cy) + cx * cx).sqrt());
                let ncx = r(cx * e(cinv));
                let ncy = cy * e(cinv);
                let ncz = e(czf) * e(cinv);
                a.axis = [
                    r(ncy * e(dzf) - ncz * dy),
                    r(ncz * e(dx) - e(dzf) * e(ncx)),
                    r(dy * e(ncx) - ncy * e(dx)),
                ];
            }
        }
    }

    /// `NebulaDrawBolts`' back-to-front bubble sort by the squared
    /// distance to the camera: a pair swaps only when the later anchor is
    /// farther by more than 10; the previous distance is kept only right
    /// after a swap.
    pub fn sort(&mut self, zone_pos: Vector, cam: [f32; 3]) {
        let dist_sq = |s: &[f32; 3]| {
            let d = [
                r(e(zone_pos.x) + e(s[0])) - cam[0],
                r(e(zone_pos.y) + e(s[1])) - cam[1],
                r(e(zone_pos.z) + e(s[2])) - cam[2],
            ];
            e(d[0]) * e(d[0]) + e(d[1]) * e(d[1]) + e(d[2]) * e(d[2])
        };
        loop {
            let mut swapped = 0;
            if self.anchors.len() <= 1 {
                break;
            }
            let mut prev_cached = false;
            let mut prev = 0.0;
            for i in 1..self.anchors.len() {
                if !prev_cached {
                    prev = dist_sq(&self.anchors[i - 1].pos);
                }
                let cur = dist_sq(&self.anchors[i].pos);
                if !(prev < cur) {
                    prev_cached = false;
                    continue;
                }
                if !((prev - cur).abs() > 10.0) {
                    continue;
                }
                swapped += 1;
                self.anchors.swap(i - 1, i);
                prev_cached = true;
            }
            if swapped == 0 {
                break;
            }
        }
    }

    /// `NebulaUpdateBoltCamera(camera)`: the two fill sheets through the
    /// zone in the fog's colour, each faded by how square the camera looks
    /// at it; none without a fill shape.
    #[must_use]
    pub fn sheets(
        zone: &Zone,
        cam: [f32; 3],
        fog_color: [f32; 3],
        shape: Option<ExteriorShape>,
    ) -> (Vec<ExteriorQuad>, Option<[f32; 2]>) {
        let Some(shape) = shape else {
            return (Vec::new(), None);
        };
        let size = zone.size;
        let pos = zone.pos;
        let m = &zone.orientation.m;
        let col0 = [m[0][0], m[1][0], m[2][0]];
        let mut col1 = [m[0][1], m[1][1], m[2][1]];
        let col2 = [m[0][2], m[1][2], m[2][2]];
        let (mut axis_a, ext_a, axis_b) = if size.x > size.z {
            (col0, size.x, col2)
        } else {
            (col2, size.z, col0)
        };
        let mut look = [cam[0] - pos.x, cam[1] - pos.y, cam[2] - pos.z];
        let len_sq =
            r((e(look[1]) * e(look[1]) + e(look[0]) * e(look[0])) + e(look[2]) * e(look[2]));
        let inv = inv_sqrt(len_sq);
        for v in &mut look {
            *v = r(e(*v) * inv);
        }
        let dot = |a: &[f32; 3]| {
            ((e(a[1]) * e(look[1]) + e(a[0]) * e(look[0])) + e(a[2]) * e(look[2])).abs()
        };
        let face_a_raw = ((1.0 - dot(&axis_a)) - e(0.0001_f32)) * e(204.081_63_f32);
        let mut face_a = r(face_a_raw);
        if face_a_raw > 1.0 {
            face_a = 1.0;
        } else if face_a < 0.0 {
            face_a = 0.0;
        }
        let mut edge_a = [
            r(e(axis_a[2]) * e(look[1]) - e(look[2]) * e(axis_a[1])),
            r(e(look[2]) * e(axis_a[0]) - e(axis_a[2]) * e(look[0])),
            r(e(axis_a[1]) * e(look[0]) - e(look[1]) * e(axis_a[0])),
        ];
        sheet_edge(zone, &mut edge_a);
        let axis_scale = e(ext_a) * e(1.15_f32);
        for v in &mut axis_a {
            *v = r(e(*v) * axis_scale);
        }
        let face_b_raw = ((1.0 - dot(&col1)) - e(0.2_f32)) * e(5.0_f32);
        let mut face_b = r(face_b_raw);
        if face_b_raw > 1.0 {
            face_b = 1.0;
        } else if face_b < 0.0 {
            face_b = 0.0;
        }
        if face_b > 0.0 {
            let refined = ((1.0 - dot(&axis_b)) - e(0.2_f32)) * e(face_b) * e(5.0_f32);
            face_b = r(refined);
            if refined < 0.0 {
                face_b = 0.0;
            }
        }
        let mut edge_b = [
            r(e(col1[2]) * e(look[1]) - e(col1[1]) * e(look[2])),
            r(e(look[2]) * e(col1[0]) - e(col1[2]) * e(look[0])),
            r(e(col1[1]) * e(look[0]) - e(look[1]) * e(col1[0])),
        ];
        sheet_edge(zone, &mut edge_b);
        let scale_y = r(e(size.y) * e(1.15_f32));
        for v in &mut col1 {
            *v *= scale_y;
        }
        let [u0, v0, u1, v1] = shape.uv;
        let uvs = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        let p = [pos.x, pos.y, pos.z];
        let quad = |edge: [f32; 3], axis: [f32; 3], alpha: f32| {
            let t = [p[0] + edge[0], p[1] + edge[1], p[2] + edge[2]];
            let b = [p[0] - edge[0], p[1] - edge[1], p[2] - edge[2]];
            ExteriorQuad {
                texture: shape.texture,
                blend: (BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA),
                color: [fog_color[0], fog_color[1], fog_color[2], alpha],
                corners: [
                    [t[0] - axis[0], t[1] - axis[1], t[2] - axis[2]],
                    [t[0] + axis[0], t[1] + axis[1], t[2] + axis[2]],
                    [b[0] + axis[0], b[1] + axis[1], b[2] + axis[2]],
                    [b[0] - axis[0], b[1] - axis[1], b[2] - axis[2]],
                ],
                uvs,
            }
        };
        let mut quads = Vec::new();
        if face_a > 0.0 {
            quads.push(quad(edge_a, axis_a, face_a));
        }
        if face_b > 0.0 {
            quads.push(quad(edge_b, col1, face_b));
        }
        (quads, Some([face_a, face_b]))
    }

    /// `NebulaDrawBolts(camera)`: nothing without anchors or once the
    /// camera is fully inside (`fade` 1), nor while the zone's sphere is
    /// out of view. Otherwise each anchor in front of the camera becomes a
    /// quad facing it around its axis, in the exterior's colour with the
    /// base alpha faded over the fog's second half, at the fog's edge
    /// (`fog_span`, the frame's fog near distance less the fog's `near`:
    /// 0 below 7000, 1 from 10000), by its facing and when nearer than its
    /// radius. `camera` is the camera's orientation block (orientation and
    /// position) and `in_view` the zone sphere's classification.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn bolts(
        &self,
        zone: &Zone,
        camera: &Transform,
        fade: f32,
        fog_span: f32,
        in_view: bool,
        shape: &dyn Fn(usize) -> Option<ExteriorShape>,
        note: Option<&mut ExteriorNote>,
    ) -> Vec<ExteriorQuad> {
        let mut quads = Vec::new();
        if self.anchors.is_empty() || !(fade < 1.0) || !in_view {
            return quads;
        }
        let zone_pos = zone.pos;
        let cam = camera.translation;
        let mut base = self.base_alpha;
        if fade > 0.5 {
            base = r((1.0 - ((e(fade) - 0.5) + (e(fade) - 0.5))) * e(base));
        }
        let edge_fade = if !(fade <= 0.0) || fog_span < 7000.0 {
            0.0
        } else if fog_span < 10000.0 {
            r(1.0 - e(10000.0 - fog_span) * e(0.000_333_333_33_f32))
        } else {
            1.0
        };
        let mut to_cam = [cam.x - zone_pos.x, cam.y - zone_pos.y, cam.z - zone_pos.z];
        let inv =
            1.0 / (to_cam[0] * to_cam[0] + to_cam[2] * to_cam[2] + to_cam[1] * to_cam[1]).sqrt();
        for v in &mut to_cam {
            *v *= inv;
        }
        let mut drawn = Vec::new();
        for a in &self.anchors {
            let mut alpha = base;
            let s = a.pos;
            let p = [zone_pos.x + s[0], zone_pos.y + s[1], zone_pos.z + s[2]];
            let v = [p[0] - cam.x, p[1] - cam.y, p[2] - cam.z];
            let view = inverse_transform(camera, Vector::new(p[0], p[1], p[2]));
            let depth = -view.z;
            if depth <= 0.0 {
                continue;
            }
            if self.facing_mode != 0 || edge_fade < 1.0 {
                let inv = 1.0 / (s[0] * s[0] + s[2] * s[2] + s[1] * s[1]).sqrt();
                let dot =
                    to_cam[0] * (s[0] * inv) + to_cam[2] * (s[2] * inv) + to_cam[1] * (s[1] * inv);
                if self.facing_mode == 0 {
                    if dot < 0.1 {
                        alpha = edge_fade * base;
                    }
                } else {
                    if dot < 0.0 {
                        continue;
                    }
                    if f64::from(dot) < 0.05 {
                        alpha = r(e(dot) * e(base) * 20.0);
                    }
                }
            }
            let radius = a.radius;
            let axis = a.axis;
            let mut q = [
                v[1] * axis[2] - v[2] * axis[1],
                v[2] * axis[0] - v[0] * axis[2],
                v[0] * axis[1] - v[1] * axis[0],
            ];
            let qs = radius / (q[0] * q[0] + q[2] * q[2] + q[1] * q[1]).sqrt();
            for c in &mut q {
                *c *= qs;
            }
            let mut h = [
                q[1] * v[2] - q[2] * v[1],
                q[2] * v[0] - v[2] * q[0],
                v[1] * q[0] - q[1] * v[0],
            ];
            let hs = radius / (h[2] * h[2] + h[1] * h[1] + h[0] * h[0]).sqrt();
            for c in &mut h {
                *c *= hs;
            }
            if depth < radius {
                alpha *= depth / radius;
            }
            if f64::from(alpha) < 0.01 {
                continue;
            }
            drawn.push((p, radius, alpha));
            let Some(sh) = a.shape.and_then(shape) else {
                continue;
            };
            let c = self.exterior.color;
            let (color, blend) = if sh.has_alpha {
                (
                    [c[0], c[1], c[2], alpha],
                    (BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA),
                )
            } else {
                (
                    [c[0] * alpha, c[1] * alpha, c[2] * alpha, 1.0],
                    (BLEND_ONE, BLEND_ONE),
                )
            };
            let [u0, v0, u1, v1] = sh.uv;
            quads.push(ExteriorQuad {
                texture: sh.texture,
                blend,
                color,
                corners: [
                    [
                        (p[0] + q[0]) + h[0],
                        (p[1] + q[1]) + h[1],
                        (p[2] + q[2]) + h[2],
                    ],
                    [
                        (p[0] + q[0]) - h[0],
                        (p[1] + q[1]) - h[1],
                        (p[2] + q[2]) - h[2],
                    ],
                    [
                        (p[0] - q[0]) - h[0],
                        (p[1] - q[1]) - h[1],
                        (p[2] - q[2]) - h[2],
                    ],
                    [
                        (p[0] - q[0]) + h[0],
                        (p[1] - q[1]) + h[1],
                        (p[2] - q[2]) + h[2],
                    ],
                ],
                uvs: [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
            });
        }
        if let Some(n) = note {
            n.bolts = drawn;
        }
        quads
    }
}

/// `NebulaInvSqrt`: the bit-trick estimate with one Newton step.
fn inv_sqrt(x: f32) -> f64 {
    let y = f32::from_bits(0x5f37_59df_u32.wrapping_sub(x.to_bits() >> 1));
    (e(1.5_f32) - e(y) * e(y) * e(x) * e(0.5_f32)) * e(y)
}

/// `NebulaSheetEdge`: `edge` normalised, then scaled to the zone's reach
/// along it times 1.15.
fn sheet_edge(zone: &Zone, edge: &mut [f32; 3]) {
    let len_sq = r((e(edge[0]) * e(edge[0]) + e(edge[2]) * e(edge[2])) + e(edge[1]) * e(edge[1]));
    let inv = inv_sqrt(len_sq);
    for v in edge.iter_mut() {
        *v = r(e(*v) * inv);
    }
    let reach = r(zone.radius_along(Vector::new(edge[0], edge[1], edge[2])) * e(1.15_f32));
    let len =
        ((e(edge[0]) * e(edge[0]) + e(edge[1]) * e(edge[1])) + e(edge[2]) * e(edge[2])).sqrt();
    let scale = e(reach) / len;
    for v in edge.iter_mut() {
        *v = r(e(*v) * scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(pos: [f32; 3], axis: [f32; 3]) -> BoltAnchor {
        BoltAnchor {
            radius: 100.0,
            sin: 0.0,
            cos: 1.0,
            shape: Some(0),
            pos,
            axis,
        }
    }

    /// The sort puts the farther anchor first when its squared distance
    /// is greater by more than 10; within 10 the order stays.
    #[test]
    fn the_bolts_sort_back_to_front() {
        let mut x = NebulaExterior::new(
            vec![
                anchor([10.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                anchor([1000.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                anchor([1000.0005, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ],
            Exterior::default(),
            0.5,
        );
        x.sort(Vector::ZERO, [-5000.0, 0.0, 0.0]);
        let xs: Vec<f32> = x.anchors.iter().map(|a| a.pos[0]).collect();
        assert_eq!(xs, [1000.0, 1000.0005, 10.0]);
    }

    /// An axis more than 0.25 along the direction to the target is
    /// re-aimed square to it ((0.6, 0.8, 0) towards +x becomes (0, 1, 0));
    /// one already square is kept.
    #[test]
    fn the_bolts_turn_square_to_the_camera() {
        let mut x = NebulaExterior::new(
            vec![
                anchor([0.0, 0.0, 0.0], [0.6, 0.8, 0.0]),
                anchor([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ],
            Exterior::default(),
            0.5,
        );
        x.orient(Vector::ZERO, [100.0, 0.0, 0.0]);
        let a = x.anchors[0].axis;
        assert!(
            a[0].abs() < 1e-6 && (a[1] - 1.0).abs() < 1e-6 && a[2].abs() < 1e-6,
            "{a:?}"
        );
        assert_eq!(x.anchors[1].axis, [0.0, 1.0, 0.0]);
    }

    fn sphere(radius: f32) -> Zone {
        let mut zone = Zone::new(0);
        zone.shape = game_sim::data::zone::ZoneShape::Sphere;
        zone.size = Vector::new(radius, radius, radius);
        zone
    }

    /// `NebulaRebuild`'s points: on a sphere of 1000 each anchor sits on
    /// the surface pulled in by half of `bit_radius` (950 from the
    /// centre), the last two at the poles.
    #[test]
    fn the_anchors_sit_on_the_zone_pulled_in() {
        let mut ext = Exterior {
            plane_slices: 3,
            min_bits: 3,
            max_bits: 8,
            bit_radius: 100.0,
            move_bit_percent: 0.5,
            equator_bias: 0.5,
            shapes: vec![b"a".to_vec()],
            ..Exterior::default()
        };
        let zone = sphere(1000.0);
        let mut rand = neuron_core::rng::CrtRand::with_seed(1);
        let mut anchors = ext.rebuild_anchors(1.0, &mut rand);
        assert!(anchors.len() > 2);
        ext.place_anchors(&mut anchors, 1.0, zone.pos, |p| zone.surface_point(p));
        for a in &anchors {
            let len = (a.pos[0] * a.pos[0] + a.pos[1] * a.pos[1] + a.pos[2] * a.pos[2]).sqrt();
            assert!((len - 950.0).abs() < 0.01, "{a:?}");
        }
        let n = anchors.len();
        assert!((anchors[n - 2].pos[1] - 950.0).abs() < 0.01);
        assert!((anchors[n - 1].pos[1] + 950.0).abs() < 0.01);
    }

    /// `NebulaUpdateBoltCamera` from +x on a sphere: the sheet across the
    /// view (along z) at full alpha, the other faded out, each 1.15 times
    /// the zone's reach.
    #[test]
    fn the_fill_sheets_face_the_camera() {
        let zone = sphere(1000.0);
        let shape = ExteriorShape {
            texture: 7,
            uv: [0.0, 0.0, 1.0, 1.0],
            has_alpha: true,
        };
        let (quads, faces) =
            NebulaExterior::sheets(&zone, [5000.0, 0.0, 0.0], [0.1, 0.2, 0.3], Some(shape));
        assert_eq!(faces, Some([1.0, 0.0]));
        assert_eq!(quads.len(), 1);
        let q = &quads[0];
        assert_eq!(q.color, [0.1, 0.2, 0.3, 1.0]);
        assert_eq!(q.blend, (BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA));
        for c in q.corners {
            assert!(
                c[0].abs() < 1e-3 && (c[1].abs() - 1150.0).abs() < 0.5,
                "{c:?}"
            );
            assert!((c[2].abs() - 1150.0).abs() < 0.5, "{c:?}");
        }
        assert_eq!(
            NebulaExterior::sheets(&zone, [5000.0, 0.0, 0.0], [0.0; 3], None).1,
            None,
            "no fill shape"
        );
    }
}
