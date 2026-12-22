//! The asteroid billboards' draw (`BillboardDraw`, `asteroid_billboard.cpp`;
//! work package P5.8, pulled forward from P6.8 for PT42): each frame the
//! block's frame faces the camera (`Right`, `Up`), the rocks are placed
//! (the shared `rand()` draws, [`super::billboards::BillboardBlock::place_rocks`]),
//! hidden outside the field's zone and inside its exclusion zones, faded at
//! the rock sphere's edge and before the near fade planes, and each visible
//! rock is a triangle: the opaque ones first, then the translucent ones
//! blended (`BillboardEmitRock`). The rocks' colours are the block's
//! tinted diffuse, or with `LIGHTING` the ambient its field's pass left and the nearby
//! directional lights on the frame's five directions
//! (`BillboardComputeLighting`).

use super::billboards::{BillboardBlock, BillboardRock};

/// `kLightSideOffset`.
const LIGHT_SIDE_OFFSET: f32 = 1.0;
/// `kLightWrap`.
const LIGHT_WRAP: f32 = 0.5;
/// 1/255 as the reference stores it.
const INV_255: f32 = 0.003_921_569;
/// A rock below this alpha is not drawn.
const MIN_ALPHA: f32 = 0.02;

fn e(v: f32) -> f64 {
    f64::from(v)
}

#[allow(clippy::cast_possible_truncation)]
fn r(v: f64) -> f32 {
    v as f32
}

/// The inlined reciprocal square root (`BillboardInvSqrt`): the magic
/// guess, one Newton step, left unrounded.
#[must_use]
pub fn inv_sqrt(len_sq: f32) -> f64 {
    let bits = len_sq.to_bits().cast_signed();
    let guess = 0x5f37_59df_i32.wrapping_sub(bits >> 1);
    let y = f32::from_bits(guess.cast_unsigned());
    let step = 1.5 - e(y) * e(y) * e(len_sq) * 0.5;
    step * e(y)
}

/// The camera's view as the draw takes it: its position and its
/// orientation (row-major 3x3, the reference's `GetOrientation`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BillboardView {
    pub position: [f32; 3],
    pub orientation: [f32; 9],
}

impl BillboardView {
    /// `-(column 2)`, the view direction.
    #[must_use]
    pub fn forward(&self) -> [f32; 3] {
        let o = &self.orientation;
        [-o[2], -o[5], -o[8]]
    }
}

/// `BillboardDraw`'s frame: `Right = normalise(Forward x Up)`, then the
/// block's `Up = normalise(Right x Forward)`, written back.
pub fn face_camera(up: &mut [f32; 3], forward: [f32; 3]) -> [f32; 3] {
    let cross_x = e(forward[1]) * e(up[2]) - e(forward[2]) * e(up[1]);
    let cross_y = e(forward[2]) * e(up[0]) - e(forward[0]) * e(up[2]);
    let cross_z = r(e(forward[0]) * e(up[1]) - e(forward[1]) * e(up[0]));
    let right_len_sq = r((cross_x * cross_x + e(cross_z) * e(cross_z)) + cross_y * cross_y);
    let right_inv = r(inv_sqrt(right_len_sq));
    let right = [
        r(cross_x * e(right_inv)),
        r(cross_y * e(right_inv)),
        r(e(cross_z) * e(right_inv)),
    ];
    up[0] = r(e(right[1]) * e(forward[2]) - e(right[2]) * e(forward[1]));
    up[1] = r(e(right[2]) * e(forward[0]) - e(forward[2]) * e(right[0]));
    up[2] = r(e(forward[1]) * e(right[0]) - e(right[1]) * e(forward[0]));
    let up_len_sq = r((e(up[0]) * e(up[0]) + e(up[1]) * e(up[1])) + e(up[2]) * e(up[2]));
    let up_inv = inv_sqrt(up_len_sq);
    for u in up.iter_mut() {
        *u = r(up_inv * e(*u));
    }
    right
}

/// The five colours a frame's rocks take: the centre (the apex) and the
/// four corners the rocks' flips pick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BillboardColors {
    pub center: [f32; 3],
    pub corners: [[f32; 3]; 4],
}

/// One directional light as `EngineLightSample` gives it at the camera:
/// its direction, its ambient share and its colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightSample {
    pub direction: [f32; 3],
    pub ambient: [f32; 3],
    pub color: [f32; 3],
}

/// The colours without `LIGHTING`: the block's tinted diffuse everywhere.
#[must_use]
pub fn unlit_colors(block: &BillboardBlock) -> BillboardColors {
    let d = block.tinted_diffuse;
    BillboardColors {
        center: d,
        corners: [d; 4],
    }
}

fn normalise(v: &mut [f32; 3]) {
    let len = ((e(v[0]) * e(v[0]) + e(v[1]) * e(v[1])) + e(v[2]) * e(v[2])).sqrt();
    let inv = 1.0 / len;
    for c in v.iter_mut() {
        *c = r(inv * e(*c));
    }
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f64 {
    (e(a[2]) * e(b[2]) + e(a[1]) * e(b[1])) + e(a[0]) * e(b[0])
}

/// `LightWeight`: 0 below the wrap's negative, else `(dot + wrap) /
/// (wrap + 1)`.
fn light_weight(d: f64) -> f32 {
    if d < -e(LIGHT_WRAP) {
        return 0.0;
    }
    r((d + e(LIGHT_WRAP)) / e(LIGHT_WRAP + 1.0))
}

/// `AccumulateDirection`: `normalise(Forward + Side * offset)` weighed
/// against the light, then `Out += Ambient` and `Out += Weight * Color`.
fn accumulate(out: &mut [f32; 3], forward: [f32; 3], side: [f32; 3], light: &LightSample) {
    let mut dir = [0, 1, 2].map(|i| r(e(forward[i]) + e(r(e(side[i]) * e(LIGHT_SIDE_OFFSET)))));
    normalise(&mut dir);
    let weight = light_weight(dot(dir, light.direction));
    for i in 0..3 {
        out[i] = r(e(light.ambient[i]) + e(out[i]));
    }
    for i in 0..3 {
        out[i] = r(e(r(e(light.color[i]) * e(weight))) + e(out[i]));
    }
}

fn clamp_one(v: &mut [f32; 3]) {
    for c in v.iter_mut() {
        // Not below 1 (NaN included) is 1.
        if (*c).partial_cmp(&1.0) != Some(std::cmp::Ordering::Less) {
            *c = 1.0;
        }
    }
}

/// `BillboardComputeLighting`: the ambient render state's bytes times
/// `ambient_intensity / 255`, the tinted ambient and `color_shift`, in all
/// five colours; then each directional light (`lights`, as
/// `SpaceCollectNearbyLights` ordered them), up to the block's
/// `MaxLights`, its colour times the tinted diffuse, accumulated on
/// `Forward ± Right`, `Forward ± Up` and `Forward`; every colour clamped
/// to 1.
#[must_use]
pub fn lit_colors(
    block: &BillboardBlock,
    forward: [f32; 3],
    right: [f32; 3],
    ambient_bytes: [u8; 3],
    lights: &[LightSample],
) -> BillboardColors {
    let scale = r(e(block.params.ambient_intensity) * e(INV_255));
    let mut base = ambient_bytes.map(|b| r(e(scale) * e(f32::from(b))));
    for i in 0..3 {
        base[i] = r(e(base[i]) * e(block.tinted_ambient[i]));
    }
    for i in 0..3 {
        base[i] = r(e(base[i]) * e(block.params.color_shift[i]));
    }
    let mut corners = [base; 4];
    let mut center = base;
    let up = block.up;
    let neg = |v: [f32; 3]| v.map(|c| -c);
    for light in lights
        .iter()
        .take(usize::try_from(block.max_lights).unwrap_or(0))
    {
        let tinted = LightSample {
            color: [0, 1, 2].map(|i| r(e(light.color[i]) * e(block.tinted_diffuse[i]))),
            ..*light
        };
        accumulate(&mut corners[0], forward, right, &tinted);
        accumulate(&mut corners[1], forward, neg(right), &tinted);
        accumulate(&mut corners[2], forward, up, &tinted);
        accumulate(&mut corners[3], forward, neg(up), &tinted);
        accumulate(&mut center, forward, [0.0; 3], &tinted);
    }
    for c in &mut corners {
        clamp_one(c);
    }
    clamp_one(&mut center);
    BillboardColors { center, corners }
}

/// One vertex of a rock's triangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RockVertex {
    pub position: [f32; 3],
    pub uv: [f32; 2],
    /// `PackColor`: alpha, red, green, blue bytes, high to low.
    pub color: u32,
}

/// A rock's triangle (`BillboardEmitRock`): the base pair, then the apex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RockTriangle {
    pub vertices: [RockVertex; 3],
}

/// What a frame's billboards draw: the opaque triangles (alpha-tested at
/// 0x80, writing depth), then the translucent ones (blended, alpha-tested
/// at 5, without depth writes).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BillboardDrawList {
    pub opaque: Vec<RockTriangle>,
    pub blended: Vec<RockTriangle>,
}

/// `ftol(value * 255)`.
fn ftol_255(v: f32) -> u32 {
    neuron_core::num::trunc_to_i32(e(v) * 255.0).cast_unsigned()
}

/// `PackColor(alpha, rgb)`: the alpha shifted up unmasked, the others
/// masked to a byte.
#[must_use]
pub fn pack_color(alpha: f32, rgb: [f32; 3]) -> u32 {
    let mut packed = ftol_255(alpha);
    for c in rgb {
        packed = (packed << 8) | (ftol_255(c) & 0xff);
    }
    packed
}

/// `PickCorner`: an index 0 to 3, 4 to 7 less 4, else 0.
fn pick_corner(index: i32) -> usize {
    let mut i = index;
    if i > 3 {
        i -= 4;
        if !(0..=3).contains(&i) {
            i = 0;
        }
    }
    usize::try_from(i).unwrap_or(0)
}

/// `BillboardEmitRock`: the rock's size twice its half, `Right` and `Up`
/// scaled by it; the base UVs from its flips (`FlipU + 2 * FlipV`); the
/// base `P - A` and `P + A` in the corner colour and the apex `P + B` at
/// (0.5, 0.5) in the centre colour, `A` the up and `B` the right side (or
/// the other way round with `swap_axes`), `B` negated with
/// `negate_apex`.
#[must_use]
pub fn emit_rock(
    rock: &BillboardRock,
    right: [f32; 3],
    up: [f32; 3],
    corner: [f32; 3],
    center: [f32; 3],
) -> RockTriangle {
    let size = r(e(rock.half_size) + e(rock.half_size));
    let right_scaled = right.map(|c| r(e(c) * e(size)));
    let up_scaled = up.map(|c| r(e(c) * e(size)));
    let base_color = pack_color(rock.alpha, corner);
    let (uv0, uv1) = match i32::from(rock.flip_u) + i32::from(rock.flip_v) * 2 {
        0 => ([0.0, 0.0], [1.0, 0.0]),
        1 => ([1.0, 0.0], [1.0, 1.0]),
        2 => ([1.0, 1.0], [0.0, 1.0]),
        _ => ([0.0, 1.0], [0.0, 0.0]),
    };
    let (a, mut b) = if rock.swap_axes {
        (right_scaled, up_scaled)
    } else {
        (up_scaled, right_scaled)
    };
    if rock.negate_apex {
        b = b.map(|c| -c);
    }
    let p = rock.pos;
    let low = [0, 1, 2].map(|i| r(e(p[i]) - e(a[i])));
    let high = [0, 1, 2].map(|i| r(e(a[i]) + e(p[i])));
    let apex = [0, 1, 2].map(|i| r(e(b[i]) + e(p[i])));
    RockTriangle {
        vertices: [
            RockVertex {
                position: low,
                uv: uv0,
                color: base_color,
            },
            RockVertex {
                position: high,
                uv: uv1,
                color: base_color,
            },
            RockVertex {
                position: apex,
                uv: [0.5, 0.5],
                color: pack_color(rock.alpha, center),
            },
        ],
    }
}

/// The frame's triangles after [`BillboardBlock::place_rocks`] set the
/// rocks' visibility and alpha: every visible rock at alpha 1 in the
/// opaque list, then those between 0.02 and 1 in the blended list, each in
/// the corner colour the reference picks (rock 0's `flip_u`, as its
/// array-base read does, with this rock's `flip_v`).
#[must_use]
pub fn emit(
    block: &BillboardBlock,
    right: [f32; 3],
    colors: &BillboardColors,
) -> BillboardDrawList {
    let mut list = BillboardDrawList::default();
    let flip_u0 = block.rocks.first().is_some_and(|r| r.flip_u);
    let corner = |rock: &BillboardRock| {
        colors.corners[pick_corner(i32::from(flip_u0) + i32::from(rock.flip_v) * 2)]
    };
    for rock in block.rocks.iter().filter(|r| r.visible) {
        if rock.alpha.partial_cmp(&1.0) != Some(std::cmp::Ordering::Less) {
            list.opaque.push(emit_rock(
                rock,
                right,
                block.up,
                corner(rock),
                colors.center,
            ));
        }
    }
    for rock in &block.rocks {
        if rock.visible && rock.alpha < 1.0 && rock.alpha > MIN_ALPHA {
            list.blended.push(emit_rock(
                rock,
                right,
                block.up,
                corner(rock),
                colors.center,
            ));
        }
    }
    list
}

/// What the port-only `bbdraw` record keeps of one field's billboards in
/// a frame (D1724, PT42): its zone, whether the block was placed, its
/// texture (`None` before the lookup, `Some(None)` for a shape not found),
/// the rocks and how many are visible, the triangles drawn in each pass,
/// whether `LIGHTING` coloured them, the directional lights it took and
/// the centre and first corner colours.
#[derive(Clone, Debug, PartialEq)]
pub struct BillboardNote {
    pub zone: u32,
    pub placed: bool,
    /// The placement's gate ([`super::billboards::GATE_PLACED`] and on).
    pub gate: u8,
    /// The camera's distance from the zone's centre.
    pub distance: f32,
    pub texture: Option<Option<u32>>,
    pub rocks: usize,
    pub visible: usize,
    pub opaque: usize,
    pub blended: usize,
    pub lit: bool,
    pub lights: usize,
    pub center: [f32; 3],
    pub corner: [f32; 3],
    /// The four corners' colours and the fog they are drawn under, once the
    /// rocks were drawn: both clients' `bblight` record.
    pub light: Option<(
        [[f32; 3]; 4],
        Option<neuron_client::engine::light::ModelFog>,
    )>,
}

/// `D3DBLEND_SRCALPHA` and `D3DBLEND_INVSRCALPHA`.
const BLEND: (u32, u32) = (5, 6);

/// The draw list as the billboard passes' fans
/// ([`neuron_client::engine::BillboardFans`]): each triangle a three-vertex
/// fan with its vertices' colours, the opaque ones in the opaque pass and
/// the fading ones blended by alpha.
#[must_use]
pub fn fans(list: &BillboardDrawList, texture: u32) -> neuron_client::engine::BillboardFans {
    let unpack = |c: u32| {
        let [b, g, r, a] = c.to_le_bytes();
        [r, g, b, a].map(|v| f32::from(v) / 255.0)
    };
    let fan = |t: &RockTriangle| neuron_client::engine::SceneFan {
        texture,
        blend: BLEND,
        vertices: t
            .vertices
            .iter()
            .map(|v| neuron_client::engine::FanVertex {
                position: v.position,
                color: unpack(v.color),
                uv: v.uv,
            })
            .collect(),
    };
    neuron_client::engine::BillboardFans {
        opaque: list.opaque.iter().map(fan).collect(),
        blended: list.blended.iter().map(fan).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_inverse_square_root_is_one_newton_step() {
        let v = inv_sqrt(4.0);
        assert!((v - 0.5).abs() < 1e-3, "{v}");
    }

    #[test]
    fn the_frame_faces_the_camera() {
        let mut up = [0.0, 1.0, 0.0];
        let right = face_camera(&mut up, [0.0, 0.0, -1.0]);
        // Forward x Up for a view down -z is +x, at the one Newton step's
        // precision (0.9983 for a unit length, as the reference's).
        assert!((right[0] - 1.0).abs() < 2e-3, "{right:?}");
        assert!((up[1] - 1.0).abs() < 2e-3, "{up:?}");
    }

    #[test]
    fn a_colour_packs_alpha_red_green_blue() {
        assert_eq!(pack_color(1.0, [1.0, 0.5, 0.0]), 0xff_ff_7f_00);
        assert_eq!(pack_color(0.0, [0.0; 3]), 0);
    }

    #[test]
    fn the_corner_pick_wraps_past_three() {
        assert_eq!(
            [0, 1, 2, 3, 4, 5, 7, 8, -1].map(pick_corner),
            [0, 1, 2, 3, 0, 1, 3, 0, 0]
        );
    }

    #[test]
    fn a_rock_is_a_triangle_about_its_place() {
        let rock = BillboardRock {
            half_size: 5.0,
            alpha: 1.0,
            visible: true,
            flip_u: false,
            flip_v: false,
            swap_axes: false,
            negate_apex: false,
            phase: 0.0,
            pos: [100.0, 0.0, 0.0],
        };
        let t = emit_rock(&rock, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0; 3], [0.5; 3]);
        assert_eq!(t.vertices[0].position, [100.0, -10.0, 0.0]);
        assert_eq!(t.vertices[1].position, [100.0, 10.0, 0.0]);
        assert_eq!(t.vertices[2].position, [110.0, 0.0, 0.0]);
        assert_eq!(t.vertices[2].uv, [0.5, 0.5]);
        assert_eq!(t.vertices[0].color, 0xff_ff_ff_ff);
        assert_eq!(t.vertices[2].color, 0xff_7f_7f_7f);
    }

    #[test]
    fn a_light_brightens_the_corner_that_faces_it() {
        let mut block =
            BillboardBlock::new(super::super::asteroid_field::Billboards::default(), 1.0);
        let right = face_camera(&mut block.up, [0.0, 0.0, -1.0]);
        let light = LightSample {
            direction: [1.0, 0.0, 0.0],
            ambient: [0.0; 3],
            color: [1.0, 1.0, 1.0],
        };
        let colors = lit_colors(&block, [0.0, 0.0, -1.0], right, [0, 0, 0], &[light]);
        // `right` is +x here: the `Forward + Right` corner (0) leans to
        // the light.
        assert!(colors.corners[0][0] > colors.corners[1][0], "{colors:?}");
        let dark = lit_colors(&block, [0.0, 0.0, -1.0], right, [0, 0, 0], &[]);
        assert_eq!(dark.center, [0.0; 3]);
    }
}
