//! IVP's ray test against a compact surface in the object's space
//! (`IVP_Ray_Solver_Os`, `CppSource/IVP/ivp_collision/ivp_ray_solver.cpp`):
//! the ledge tree's sphere and line culling, then per terminal ledge the
//! walk across its triangles (`check_ray_against_compact_ledge_os`), in the
//! reference's rounding points (T11).

use super::math::{IvpMatrix, e, r};
use crate::sur::compact::{CompactLedge, CompactSurface, EdgeRef};

/// A ray in an object's space (`IVP_Ray_Solver_Os`'s start, direction,
/// end, centre and length).
#[derive(Clone, Copy, Debug)]
pub struct OsRay {
    start: [f32; 3],
    dir: [f32; 3],
    end: [f32; 3],
    center: [f32; 3],
    length: f32,
}

/// A ledge the ray hits: the ledge's index in [`CompactSurface::ledges`],
/// the distance along the ray and the object-space surface normal
/// (`IVP_Ray_Hit`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OsHit {
    /// Index into [`CompactSurface::ledges`].
    pub ledge: usize,
    /// `hit_distance`.
    pub distance: f32,
    /// `hit_surface_direction_os`, normalised.
    pub normal: [f32; 3],
}

impl OsRay {
    /// `IVP_Ray_Solver_Os::IVP_Ray_Solver_Os`: the world ray through the
    /// object's frame `m_world_f_object` (the start through `vimult4`, the
    /// direction through `vimult`), then the end and the centre.
    #[must_use]
    pub fn new(m_world_f_object: &IvpMatrix, start: [f32; 3], dir: [f32; 3], length: f32) -> Self {
        let start = m_world_f_object.vimult4(start);
        let dir = m_world_f_object.vimult(dir);
        let along = |scale: f64| [0, 1, 2].map(|k| r(scale * e(dir[k]) + e(start[k])));
        Self {
            start,
            dir,
            end: along(e(length)),
            center: along(e(length) * 0.5),
            length,
        }
    }

    /// `check_ray_against_compact_surface`: every terminal ledge the ledge
    /// tree lets through and `attached` accepts (the masked surface
    /// manager's detached parts, `common_physys_build.cpp:179-185`) and
    /// the ray hits, in tree order. `inside` is set when the start is
    /// behind every face of a tested ledge.
    pub fn hits(
        &self,
        surface: &CompactSurface,
        attached: &dyn Fn(&CompactLedge) -> bool,
        inside: &mut bool,
    ) -> Vec<OsHit> {
        let mut out = Vec::new();
        if !surface.nodes.is_empty() {
            self.node(surface, 0, attached, inside, &mut out);
        }
        out
    }

    /// `check_ray_against_ledge_tree_node`.
    fn node(
        &self,
        surface: &CompactSurface,
        mut index: usize,
        attached: &dyn Fn(&CompactLedge) -> bool,
        inside: &mut bool,
        out: &mut Vec<OsHit>,
    ) {
        loop {
            let Some(node) = surface.nodes.get(index) else {
                return;
            };
            let radius = node.radius;
            let reach = r(e(self.length) * 0.5 + e(radius));
            let c = node.center.to_words();
            let delta = [0, 1, 2].map(|k| r(e(c[k]) - e(self.center[k])));
            let quad = quad_length(delta);
            if quad >= e(reach) * e(reach) {
                return;
            }
            let radius_sq = r(e(radius) * e(radius));
            if quad >= e(radius_sq) {
                let cross = cross(self.dir, delta);
                if !(e(radius_sq) - quad_length(cross) >= e(-0.01f32)) {
                    return;
                }
            }
            if node.is_terminal() {
                if let Some(li) = node.ledge
                    && let Some(ledge) = surface.ledges.get(li)
                    && attached(ledge)
                {
                    match self.ledge(ledge) {
                        LedgeResult::Hit(distance, normal) => out.push(OsHit {
                            ledge: li,
                            distance,
                            normal,
                        }),
                        LedgeResult::Inside => *inside = true,
                        LedgeResult::Miss => {}
                    }
                }
                return;
            }
            let (Some(left), Some(right)) = (node.left, node.right) else {
                return;
            };
            self.node(surface, left, attached, inside, out);
            index = right;
        }
    }

    /// `check_ray_against_compact_ledge_os` (`:391-505`).
    fn ledge(&self, ledge: &CompactLedge) -> LedgeResult {
        let n_triangles = ledge.triangles.len();
        let start = self.start.map(e);
        let end = self.end.map(e);
        if n_triangles == 2 {
            // A two-sided single triangle: one plane, either side.
            let edge = EdgeRef {
                triangle: 0,
                edge: 0,
            };
            let mut normal = hesse(ledge, edge);
            let plane = dot_zyx(normal, point(ledge, edge).map(e));
            let start_dist = r(dot_zyx(normal, start) - plane);
            let end_dist = dot_zyx(normal, end) - plane;
            if end_dist * e(start_dist) >= 0.0 {
                return LedgeResult::Miss;
            }
            let fraction = r(e(start_dist) / (e(start_dist) - end_dist));
            let hit = interpolate(self.start, self.end, fraction);
            let qr = unscaled_qr(ledge, edge, hit);
            if qr.iter().any(|c| c.is_sign_negative()) {
                return LedgeResult::Miss;
            }
            if !(start_dist >= 0.0) {
                normal = normal.map(|c| -c);
            }
            normize(&mut normal);
            return LedgeResult::Hit(r(e(fraction) * e(self.length)), normal);
        }

        // The first triangle that faces the ray with the start strictly in
        // front of it.
        let dir = self.dir.map(e);
        let facing_limit = e(-1e-6f32);
        let mut entry = None;
        for triangle in 0..n_triangles {
            let edge = EdgeRef { triangle, edge: 0 };
            let normal = hesse(ledge, edge);
            if !(dot_zyx(normal, dir) > facing_limit) {
                let plane = dot_zyx(normal, point(ledge, edge).map(e));
                if dot_zyx(normal, start) - plane > 0.0 {
                    entry = Some((edge, normal, plane));
                    break;
                }
            }
        }
        let Some((mut edge, normal, plane)) = entry else {
            return if starts_inside(ledge, start) {
                LedgeResult::Inside
            } else {
                LedgeResult::Miss
            };
        };
        // The end must not be in front of that plane too.
        if dot_zyx(normal, end) - plane > 0.0 {
            return LedgeResult::Miss;
        }

        // Walk across the hull: the current triangle's plane, then across
        // the first edge whose opposite vertex weight is not positive.
        for _ in 0..n_triangles {
            let mut normal = hesse(ledge, edge);
            if dot_zyx(normal, dir) > facing_limit {
                return LedgeResult::Miss;
            }
            let plane = dot_zyx(normal, point(ledge, edge).map(e));
            let start_dist = r(dot_zyx(normal, start) - plane);
            let end_dist = dot_zyx(normal, end) - plane;
            if end_dist * e(start_dist) >= 0.0 {
                return LedgeResult::Miss;
            }
            let fraction = r(e(start_dist) / (e(start_dist) - end_dist));
            let hit = interpolate(self.start, self.end, fraction);
            let qr = unscaled_qr(ledge, edge, hit);
            let mut cross_edge = edge;
            let mut check = 0;
            while check < 3 {
                if !(qr[check] > 0.0) {
                    break;
                }
                cross_edge = CompactLedge::next_edge(cross_edge);
                check += 1;
            }
            if check == 3 {
                normize(&mut normal);
                return LedgeResult::Hit(r(e(fraction) * e(self.length)), normal);
            }
            edge = ledge.edge(cross_edge).opposite;
            if edge.triangle >= n_triangles {
                return LedgeResult::Miss;
            }
        }
        LedgeResult::Miss
    }
}

enum LedgeResult {
    Hit(f32, [f32; 3]),
    Inside,
    Miss,
}

/// Whether `start` is behind (or on) every face of the ledge (diagnostic:
/// such a ray finds no entry face).
fn starts_inside(ledge: &CompactLedge, start: [f64; 3]) -> bool {
    (0..ledge.triangles.len()).all(|triangle| {
        let edge = EdgeRef { triangle, edge: 0 };
        let normal = hesse(ledge, edge);
        !(dot_zyx(normal, start) - dot_zyx(normal, point(ledge, edge).map(e)) > 0.0)
    })
}

fn point(ledge: &CompactLedge, edge: EdgeRef) -> [f32; 3] {
    ledge.start_point(edge).position.to_words()
}

/// `(x*x + y*y) + z*z`.
fn quad_length(v: [f32; 3]) -> f64 {
    (e(v[0]) * e(v[0]) + e(v[1]) * e(v[1])) + e(v[2]) * e(v[2])
}

/// `IVP_RayCrossProduct`: `a x b`, each component stored.
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    let (a, b) = (a.map(e), b.map(e));
    [
        r(a[1] * b[2] - a[2] * b[1]),
        r(b[0] * a[2] - a[0] * b[2]),
        r(a[0] * b[1] - a[1] * b[0]),
    ]
}

/// `IVP_RayDotZYX`: `(n.z*p.z + n.y*p.y) + n.x*p.x`.
fn dot_zyx(n: [f32; 3], p: [f64; 3]) -> f64 {
    (e(n[2]) * p[2] + e(n[1]) * p[1]) + e(n[0]) * p[0]
}

/// `calc_hesse_vec_object_not_normized` (`ivp_mindist_solve.cpp:18-37`).
fn hesse(ledge: &CompactLedge, edge: EdgeRef) -> [f32; 3] {
    let p0 = point(ledge, edge).map(e);
    let p1 = point(ledge, CompactLedge::next_edge(edge)).map(e);
    let p2 = point(ledge, CompactLedge::prev_edge(edge)).map(e);
    let b = [0, 1, 2].map(|k| e(r(p2[k] - p0[k])));
    let a = [0, 1, 2].map(|k| p1[k] - p0[k]);
    [
        r(a[1] * b[2] - a[2] * b[1]),
        r(a[2] * b[0] - a[0] * b[2]),
        r(a[0] * b[1] - a[1] * b[0]),
    ]
}

/// `calc_unscaled_qr_vals_F_space` (`ivp_mindist_solve.cpp:48-94`): the
/// three unscaled barycentric weights, each in the slot of the edge
/// opposite its vertex as seen from `edge`.
fn unscaled_qr(ledge: &CompactLedge, edge: EdgeRef, p: [f32; 3]) -> [f32; 3] {
    const SLOTS: [usize; 5] = [0, 2, 1, 0, 2];
    let vertex = |k: u8| {
        point(
            ledge,
            EdgeRef {
                triangle: edge.triangle,
                edge: k,
            },
        )
        .map(e)
    };
    let (t0, t1, t2) = (vertex(0), vertex(1), vertex(2));
    let a = [0, 1, 2].map(|k| t0[k] - t1[k]);
    let b = [0, 1, 2].map(|k| e(r(t2[k] - t1[k])));
    let aa = r((a[2] * a[2] + a[0] * a[0]) + a[1] * a[1]);
    let bb = r((b[2] * b[2] + b[1] * b[1]) + b[0] * b[0]);
    let d = [0, 1, 2].map(|k| e(r(e(p[k]) - t1[k])));
    let ab = r((b[2] * a[2] + b[1] * a[1]) + b[0] * a[0]);
    let det = r(e(bb) * e(aa) - e(ab) * e(ab));
    let da = r((d[2] * a[2] + d[1] * a[1]) + d[0] * a[0]);
    let db = r((d[2] * b[2] + d[1] * b[1]) + d[0] * b[0]);
    let x = e(da) * e(bb) - e(db) * e(ab);
    let y = e(db) * e(aa) - e(da) * e(ab);
    let w1 = (e(det) - x) - y;
    let k = usize::from(edge.edge);
    let mut out = [0.0f32; 3];
    out[SLOTS[k]] = r(y);
    out[SLOTS[k + 1]] = r(w1);
    out[SLOTS[k + 2]] = r(x);
    out
}

/// `IVP_U_Point::set_interpolate`: `p1 * (1 - t) + p2 * t`, z from its two
/// stored products.
fn interpolate(p1: [f32; 3], p2: [f32; 3], t: f32) -> [f32; 3] {
    let s = 1.0 - e(t);
    let z1 = r(s * e(p1[2]));
    let z2 = r(e(t) * e(p2[2]));
    let y = s * e(p1[1]) + e(t) * e(p2[1]);
    let x = s * e(p1[0]) + e(t) * e(p2[0]);
    [r(x), r(y), r(e(z2) + e(z1))]
}

/// `IVP_U_Point::normize`: unchanged below a squared length of `1e-10`.
fn normize(v: &mut [f32; 3]) {
    let quad = (e(v[0]) * e(v[0]) + e(v[1]) * e(v[1])) + e(v[2]) * e(v[2]);
    if !(quad >= e(1e-10f32)) {
        return;
    }
    let inv = 1.0 / quad.sqrt();
    *v = v.map(|c| r(inv * e(c)));
}
