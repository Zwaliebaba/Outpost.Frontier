//! The suns' glows (`FStarSphere`, `star_sphere.cpp`; the owner's bug 12,
//! first increment): a solar whose system section names a `star` draws
//! that star of `solar\stararch.ini` instead of its model
//! (`FClientSolarGameobj::Slot188` → `DrawSimple`): the `star_glow`
//! billboard and, when the star has one, the `star_center` billboard, each
//! a triangle fan facing the camera (`DrawBillboard`,
//! `StarGlowDrawBillboard`), drawn without depth after the star sphere.
//!
//! The lens glow's corona, the spines, the lens flare and the fades are
//! [`crate::sun_effect`]'s; the draw inside a nebula with the field
//! controller's factors (`DrawBillboard(cam, A, B)` from
//! `DrainMeshAndAsteroids`) is [`crate::space_effects`]'s.

use neuron_client::engine::{FanVertex, SceneFan, StarShape};
use neuron_core::ini::IniReader;

/// The stararch file the stars read (`GetFileSysPath("solar\\stararch.ini")`).
pub const STAR_ARCH: &[u8] = b"solar\\stararch.ini";

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// `get_value_float`'s value as the reader's caller stores it.
fn f(v: f64) -> f32 {
    r(v)
}

/// `FStarGlowDesc`: a `[star_glow]` record (the star's glow, or its
/// centre).
#[derive(Clone, Debug, PartialEq)]
pub struct StarGlowDesc {
    /// `shape`, at most 31 bytes.
    pub shape: Vec<u8>,
    /// `inner_color`, the fan's centre.
    pub inner_color: [f32; 3],
    /// `outer_color`, its rim.
    pub outer_color: [f32; 3],
    /// `scale`, of the star's radius.
    pub scale: f32,
    /// `alpha` (read; the billboard takes the caller's alpha).
    pub alpha: f32,
}

impl Default for StarGlowDesc {
    /// `InitGlowDescDefaults`: no shape, white, scale and alpha 1.
    fn default() -> Self {
        Self {
            shape: Vec::new(),
            inner_color: [1.0; 3],
            outer_color: [1.0; 3],
            scale: 1.0,
            alpha: 1.0,
        }
    }
}

/// `FStarSphere` as far as the billboards go.
#[derive(Clone, Debug, PartialEq)]
pub struct StarSphere {
    /// `radius` (1000 by default).
    pub radius: f32,
    /// `star_glow` (the defaults when the star names none, or a missing
    /// one).
    pub glow: StarGlowDesc,
    /// `star_center`, when the star names one that loads.
    pub center: Option<StarGlowDesc>,
}

impl StarSphere {
    /// `StarSphereMaxGlowScale`: the larger of the glow's and the
    /// centre's scale (the glow's unless the centre's is strictly greater),
    /// times the radius: the sun's radius for `FClientSolarGameobj::Slot178`.
    #[must_use]
    pub fn max_glow_scale(&self) -> f32 {
        let glow = self.glow.scale;
        let center = self.center.as_ref().map_or(0.0, |c| c.scale);
        let scale = if center > glow { center } else { glow };
        r(e(scale) * e(self.radius))
    }
}

impl Default for StarSphere {
    fn default() -> Self {
        Self {
            radius: 1000.0,
            glow: StarGlowDesc::default(),
            center: None,
        }
    }
}

fn reader(text: &[u8]) -> Option<IniReader> {
    let mut reader = IniReader::new();
    reader.open(STAR_ARCH, text.to_vec()).then_some(reader)
}

/// `StarGlowLoadFromIni(desc, ini, nickname)`: the first `[star_glow]`
/// whose first `nickname` equals `nickname` (case aside) sets `shape`,
/// `scale`, `inner_color`, `outer_color` and `alpha`; `false` without one.
pub fn load_glow(text: &[u8], nickname: &[u8], desc: &mut StarGlowDesc) -> bool {
    let Some(mut reader) = reader(text) else {
        return false;
    };
    while reader.read_header() {
        if !reader.is_header(b"star_glow") {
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
        if !named {
            continue;
        }
        while reader.read_value() {
            if reader.is_value(b"shape") {
                let mut shape = reader.value_string();
                shape.truncate(0x1f);
                desc.shape = shape;
            } else if reader.is_value(b"scale") {
                desc.scale = f(reader.value_float(0));
            } else if reader.is_value(b"inner_color") {
                desc.inner_color = [
                    f(reader.value_float(0)),
                    f(reader.value_float(1)),
                    f(reader.value_float(2)),
                ];
            } else if reader.is_value(b"outer_color") {
                desc.outer_color = [
                    f(reader.value_float(0)),
                    f(reader.value_float(1)),
                    f(reader.value_float(2)),
                ];
            } else if reader.is_value(b"alpha") {
                desc.alpha = f(reader.value_float(0));
            }
        }
        return true;
    }
    false
}

impl StarSphere {
    /// `FStarSphere::Load(ini, nickname)`: the first `[star]` whose first
    /// `nickname` equals `nickname` sets `radius`, the first `star_glow`
    /// that loads and the last `star_center` (one that does not load
    /// leaves none). `None` without such a star (the reference's result
    /// 2, or 1 for a file that does not open): the sphere keeps its
    /// defaults then.
    #[must_use]
    pub fn load(text: &[u8], nickname: &[u8]) -> (Self, bool) {
        let mut star = Self::default();
        let Some(mut reader) = reader(text) else {
            return (star, false);
        };
        let mut found = false;
        while !found && reader.read_header() {
            if !reader.is_header(b"star") {
                continue;
            }
            while reader.read_value() {
                if !reader.is_value(b"nickname") {
                    continue;
                }
                found = reader.value_string().eq_ignore_ascii_case(nickname);
                break;
            }
        }
        if !found {
            return (star, false);
        }
        let mut glow_loaded = false;
        while reader.read_value() {
            if reader.is_value(b"radius") {
                star.radius = f(reader.value_float(0));
            } else if !glow_loaded && reader.is_value(b"star_glow") {
                glow_loaded = load_glow(text, &reader.value_string(), &mut star.glow);
            } else if reader.is_value(b"star_center") {
                let mut center = StarGlowDesc::default();
                star.center =
                    load_glow(text, &reader.value_string(), &mut center).then_some(center);
            }
        }
        (star, true)
    }
}

/// A star to draw this frame: where its owner is, its sphere and the
/// shapes of its glow and centre (`ResolveGlowDescShape`; `None` for a
/// shape the star sphere's database does not have, which draws nothing).
#[derive(Clone, Debug, PartialEq)]
pub struct StarBillboard {
    /// The owner's position (`Owner->get_position()`).
    pub position: [f32; 3],
    /// The star.
    pub star: StarSphere,
    /// The glow's shape.
    pub glow_shape: Option<StarShape>,
    /// The centre's shape.
    pub center_shape: Option<StarShape>,
    /// The bucket and the sort key its solar is queued at
    /// (`EnqueueObject`); `None` when the solar is not drawn itself and
    /// only `DrawScene`'s star list draws the star.
    pub node: Option<(neuron_client::engine::ModelPass, f32)>,
}

impl StarBillboard {
    /// `FStarSphere::DrawBillboard(cam, a, b)`'s fans: the unit direction
    /// from the camera to the star, the right vector its cross product
    /// with the orientation's second column (normalised), up the right's
    /// cross product with the direction; the glow's fan at the star's
    /// radius times `b` with alpha `a`, then the centre's with `a * a`.
    #[must_use]
    pub fn fans(
        &self,
        camera_position: [f32; 3],
        orientation: [f32; 9],
        a: f32,
        b: f32,
    ) -> Vec<SceneFan> {
        let pos = self.position;
        let dx = e(pos[0]) - e(camera_position[0]);
        let dy = e(pos[1]) - e(camera_position[1]);
        let dz_ext = e(pos[2]) - e(camera_position[2]);
        let dz = r(dz_ext);
        let sum_sq = dz_ext * e(dz) + dy * dy + dx * dx;
        let inv_len = r(1.0 / sum_sq.sqrt());
        let dir = [
            r(dx * e(inv_len)),
            r(dy * e(inv_len)),
            r(e(dz) * e(inv_len)),
        ];
        let (m1, m4, m7) = (e(orientation[1]), e(orientation[4]), e(orientation[7]));
        let rx_raw = r(e(dir[1]) * m7 - m4 * e(dir[2]));
        let ry_raw = r(e(dir[2]) * m1 - m7 * e(dir[0]));
        let rz_ext = m4 * e(dir[0]) - e(dir[1]) * m1;
        let sum_r = rz_ext * rz_ext + e(ry_raw) * e(ry_raw) + e(rx_raw) * e(rx_raw);
        let inv_r = 1.0 / sum_r.sqrt();
        let right = [
            r(e(rx_raw) * inv_r),
            r(e(ry_raw) * inv_r),
            r(rz_ext * inv_r),
        ];
        let up = [
            r(e(right[1]) * e(dir[2]) - e(right[2]) * e(dir[1])),
            r(e(right[2]) * e(dir[0]) - e(dir[2]) * e(right[0])),
            r(e(dir[1]) * e(right[0]) - e(right[1]) * e(dir[0])),
        ];
        let scale = r(e(self.star.radius) * e(b));
        let mut fans = Vec::new();
        if let Some(shape) = self.glow_shape {
            fans.push(glow_fan(&self.star.glow, shape, pos, scale, right, up, a));
        }
        if let (Some(center), Some(shape)) = (&self.star.center, self.center_shape) {
            let alpha = r(e(a) * e(a));
            fans.push(glow_fan(center, shape, pos, scale, right, up, alpha));
        }
        fans
    }
}

/// `Win3DSetBlendFunc`'s factors of a glow: source colour additive for a
/// shape without alpha (2, 4), alpha blending with one (5, 6).
#[must_use]
pub fn glow_blend(shape: &StarShape) -> (u32, u32) {
    if shape.has_alpha { (5, 6) } else { (2, 4) }
}

/// `StarGlowDrawBillboard`: the quad's half extents (`right` and `up`
/// times the scale times the glow's scale), its corners, centre and edge
/// midpoints; a fan from the centre (inner colour) round the rim (outer
/// colour), both with `alpha`, over the shape's UV rect.
fn glow_fan(
    desc: &StarGlowDesc,
    shape: StarShape,
    pos: [f32; 3],
    scale: f32,
    right: [f32; 3],
    up: [f32; 3],
    alpha: f32,
) -> SceneFan {
    let mul = |v: [f32; 3], s: f32| v.map(|c| r(e(c) * e(s)));
    let add = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| r(e(a[i]) + e(b[i])));
    let sub = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| r(e(a[i]) - e(b[i])));
    let half = |v: [f32; 3], k: f32| v.map(|c| c * k);
    let right_half = mul(mul(right, scale), desc.scale);
    let up_half = mul(mul(up, scale), desc.scale);
    let c0 = add(sub(pos, right_half), up_half);
    let c1 = add(add(pos, right_half), up_half);
    let c2 = sub(add(pos, right_half), up_half);
    let c3 = sub(sub(pos, right_half), up_half);
    let center = half(add(add(add(c0, c1), c2), c3), 0.25);
    let e01 = half(add(c1, c0), 0.5);
    let e12 = half(add(c2, c1), 0.5);
    let e23 = half(add(c3, c2), 0.5);
    let e30 = half(add(c3, c0), 0.5);
    let [u0, v0, u1, v1] = shape.uv;
    let um = (u0 + u1) * 0.5;
    let vm = (v0 + v1) * 0.5;
    let inner = [
        desc.inner_color[0],
        desc.inner_color[1],
        desc.inner_color[2],
        alpha,
    ];
    let outer = [
        desc.outer_color[0],
        desc.outer_color[1],
        desc.outer_color[2],
        alpha,
    ];
    let v = |position: [f32; 3], color: [f32; 4], u: f32, v: f32| FanVertex {
        position,
        color,
        uv: [u, v],
    };
    SceneFan {
        texture: shape.texture,
        blend: glow_blend(&shape),
        vertices: vec![
            v(center, inner, um, vm),
            v(c0, outer, u0, v0),
            v(e01, outer, um, v0),
            v(c1, outer, u1, v0),
            v(e12, outer, u1, vm),
            v(c2, outer, u1, v1),
            v(e23, outer, um, v1),
            v(c3, outer, u0, v1),
            v(e30, outer, u0, vm),
            v(c0, outer, u0, v0),
        ],
    }
}

/// The `star` values of a system file's `[Object]` sections, by the
/// object's `nickname` (`FClientSolarGameobj`'s init reads its own
/// section's `star`).
#[must_use]
pub fn system_stars(contents: &[u8], path: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut reader = IniReader::new();
    if !reader.open(path, contents.to_vec()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    while reader.read_header() {
        if !reader.is_header(b"Object") {
            continue;
        }
        let (mut nickname, mut star) = (Vec::new(), None);
        while reader.read_value() {
            if reader.is_value(b"nickname") {
                nickname = reader.value_string();
            } else if reader.is_value(b"star") {
                star = Some(reader.value_string());
            }
        }
        if let Some(star) = star {
            out.push((nickname, star));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `StarSphereMaxGlowScale`: the larger scale times the radius, the
    /// glow's on a tie.
    #[test]
    fn the_largest_glow_scale_times_the_radius() {
        let mut star = StarSphere {
            radius: 2000.0,
            ..StarSphere::default()
        };
        star.glow.scale = 3.0;
        assert_eq!(star.max_glow_scale(), 6000.0);
        star.center = Some(StarGlowDesc {
            scale: 4.5,
            ..StarGlowDesc::default()
        });
        assert_eq!(star.max_glow_scale(), 9000.0);
    }

    const ARCH: &[u8] = b"[star]\nnickname = edge_sun\nstar_glow = edge_starglow\nstar_center = yellow_starcenter\nlens_flare = x\nradius = 2000\n\
[star_glow]\nnickname = edge_starglow\nshape = glow2_ring\nscale = 5\ninner_color = 0.8, 1, 0.3\nouter_color = 0, 1, 0.2\n\
[star_glow]\nnickname = yellow_starcenter\nshape = suncircle\nscale = 1.5\n";

    #[test]
    fn a_star_reads_its_radius_glow_and_centre() {
        let (star, found) = StarSphere::load(ARCH, b"EDGE_SUN");
        assert!(found);
        assert_eq!(star.radius, 2000.0);
        assert_eq!(star.glow.shape, b"glow2_ring");
        assert_eq!(star.glow.scale, 5.0);
        assert_eq!(star.glow.inner_color, [0.8, 1.0, 0.3]);
        assert_eq!(star.glow.outer_color, [0.0, 1.0, 0.2]);
        let center = star.center.expect("the centre");
        assert_eq!(
            (center.shape.as_slice(), center.scale),
            (b"suncircle".as_slice(), 1.5)
        );
        assert!(!StarSphere::load(ARCH, b"other").1);
    }

    #[test]
    fn the_fan_faces_the_camera_around_the_star() {
        let (star, _) = StarSphere::load(ARCH, b"edge_sun");
        let shape = StarShape {
            texture: 7,
            uv: [0.0, 0.0, 1.0, 1.0],
            has_alpha: false,
        };
        let b = StarBillboard {
            position: [0.0, 0.0, -10000.0],
            star,
            glow_shape: Some(shape),
            center_shape: None,
            node: None,
        };
        let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let fans = b.fans([0.0; 3], identity, 1.0, 1.0);
        assert_eq!(fans.len(), 1, "no centre shape, no centre fan");
        let fan = &fans[0];
        assert_eq!(
            (fan.texture, fan.blend, fan.vertices.len()),
            (7, (2, 4), 10)
        );
        assert_eq!(fan.vertices[0].position, [0.0, 0.0, -10000.0]);
        assert_eq!(fan.vertices[0].color, [0.8, 1.0, 0.3, 1.0]);
        // Half extent: radius 2000 times the glow's scale 5, in the plane
        // facing the camera.
        for v in &fan.vertices[1..] {
            assert_eq!(v.position[2], -10000.0);
            assert!(v.position[0].abs() <= 10000.0 && v.position[1].abs() <= 10000.0);
        }
        assert_eq!(fan.vertices[1].position[0].abs(), 10000.0);
    }

    #[test]
    fn the_system_names_its_stars() {
        let text = b"[Object]\nnickname = FP7_Sun\nArchetype = sun_2000\nstar = edge_sun\n[Object]\nnickname = fp7base\n";
        assert_eq!(
            system_stars(text, b"fp7.ini"),
            vec![(b"FP7_Sun".to_vec(), b"edge_sun".to_vec())]
        );
    }
}
