//! The room's flashlight flares (`flash_light.cpp`'s `DrawFlashlightFlares`,
//! `FFlashLight::DrawShine` and `DrawBulb`), which `RoomControlDraw` draws
//! after the translucent pass: every light's shine quad over the "shine"
//! texture, then every light's bulb quad over the "bulb" texture, facing the
//! room camera, additive and without depth writes.

use crate::render::appearance::Camera;
use crate::render::ff::device::Backend;
use crate::ui::immediate::primitive;
use crate::ui::win3d_immediate::{FfPipeline, Win3dLayer, capability};

use super::RoomFlare;

/// `kWin3DBlendOne`, `kWin3DBlendSrcAlpha`, `kWin3DBlendInvSrcAlpha`.
const BLEND_ONE: u32 = 2;
const BLEND_SRC_ALPHA: u32 = 5;
const BLEND_INV_SRC_ALPHA: u32 = 6;
/// `Win3DSetDepthFunc`'s `LESSEQUAL` and `LESS`.
const CMP_LESS_EQUAL: u32 = 4;
const CMP_LESS: u32 = 2;

fn r(v: f64) -> f32 {
    v as f32
}

fn e(v: f32) -> f64 {
    f64::from(v)
}

/// `ScaleVec3`: each component times `scalar`, stored as a float.
fn scale(v: [f32; 3], scalar: f32) -> [f32; 3] {
    v.map(|c| r(e(scalar) * e(c)))
}

/// `FlashLightNormalizeFast`: the inverse square root's bit guess and one
/// Newton step over the float length squared.
fn normalize_fast(v: [f32; 3]) -> [f32; 3] {
    let len_sq = r((e(v[0]) * e(v[0]) + e(v[1]) * e(v[1])) + e(v[2]) * e(v[2]));
    let guess_bits = 0x5f37_59df_i32.wrapping_sub(len_sq.to_bits().cast_signed() >> 1);
    let guess = f32::from_bits(guess_bits.cast_unsigned());
    let scale = (1.5 - e(guess) * e(guess) * e(len_sq) * 0.5) * e(guess);
    v.map(|c| r(scale * e(c)))
}

/// The camera's first two orientation columns (its right and up).
fn right_up(camera: &mut dyn Camera) -> ([f32; 3], [f32; 3]) {
    let o = camera.orientation();
    ([o[0], o[3], o[6]], [o[1], o[4], o[7]])
}

/// `EmitFlareQuad`: the corners `c - r + u`, `c + r + u`, `c + r - u` and
/// `c - r - u` at (0, 0), (1, 0), (1, 1) and (0, 1), rounded as the
/// reference rounds them.
fn emit_quad(layer: &mut Win3dLayer, c: [f32; 3], rv: [f32; 3], u: [f32; 3]) {
    let add = |a: f32, b: f32| r(e(a) + e(b));
    let sub = |a: f32, b: f32| r(e(a) - e(b));
    layer.tex_coord(0.0, 0.0);
    let left = [sub(c[0], rv[0]), sub(c[1], rv[1]), sub(c[2], rv[2])];
    layer.vertex(add(left[0], u[0]), add(left[1], u[1]), add(left[2], u[2]));
    layer.tex_coord(1.0, 0.0);
    let right = [add(c[0], rv[0]), add(c[1], rv[1]), add(c[2], rv[2])];
    layer.vertex(
        add(u[0], right[0]),
        add(u[1], right[1]),
        add(u[2], right[2]),
    );
    layer.tex_coord(1.0, 1.0);
    layer.vertex(
        sub(right[0], u[0]),
        sub(right[1], u[1]),
        sub(right[2], u[2]),
    );
    layer.tex_coord(0.0, 1.0);
    let left_z = sub(c[2], rv[2]);
    layer.vertex(
        r((e(c[0]) - e(rv[0])) - e(u[0])),
        r((e(c[1]) - e(rv[1])) - e(u[1])),
        sub(left_z, u[2]),
    );
}

/// `FFlashLight::DrawShine`: nothing for a black glow; the glow colour
/// times the flare cone's term (1 outside a cone; else 0 below its inner
/// cosine, the ramp up to its outer one, 1 beyond), the quad the camera's
/// right and up times the glow size.
fn draw_shine(layer: &mut Win3dLayer, camera: &mut dyn Camera, light: &RoomFlare) {
    if light.glow == [0.0; 3] {
        return;
    }
    let mut level = 1.0f64;
    if light.cone_outer > light.cone_inner {
        let p = camera.position();
        let dir = normalize_fast([
            r(e(light.pos[0]) - e(p[0])),
            r(e(light.pos[1]) - e(p[1])),
            r(e(light.pos[2]) - e(p[2])),
        ]);
        let a = light.axis;
        let dot_wide = (e(dir[2]) * e(a[2]) + e(dir[1]) * e(a[1])) + e(dir[0]) * e(a[0]);
        let dot = r(dot_wide);
        if dot_wide < e(light.cone_inner) {
            level = 0.0;
        } else if dot < light.cone_outer {
            level = (e(dot) - e(light.cone_inner)) / (e(light.cone_outer) - e(light.cone_inner));
        }
    }
    let shade = scale(light.glow, r(level));
    layer.color3f(shade[0], shade[1], shade[2]);
    let (right, up) = right_up(camera);
    emit_quad(
        layer,
        light.pos,
        scale(right, light.glow_size),
        scale(up, light.glow_size),
    );
}

/// `FFlashLight::DrawBulb`: nothing for a black blend colour; the blend
/// colour, the quad the camera's right and up times the bulb size.
fn draw_bulb(layer: &mut Win3dLayer, camera: &mut dyn Camera, light: &RoomFlare) {
    if light.blend == [0.0; 3] {
        return;
    }
    layer.color3f(light.blend[0], light.blend[1], light.blend[2]);
    let (right, up) = right_up(camera);
    emit_quad(
        layer,
        light.pos,
        scale(right, light.bulb_size),
        scale(up, light.bulb_size),
    );
}

/// `DrawFlashlightFlares(lights, count, camera)` with the GPU handles of
/// the "shine" and "bulb" records' frame 0 (0 without one, as the
/// reference's zeroed frame binds): the camera's viewport and transforms,
/// no culling, additive blending, no depth write, `LESSEQUAL` and no fog;
/// the shine quads, then the bulb quads; then the room pass's states
/// (`LESS`, depth test and write, culling, `SRCALPHA` / `INVSRCALPHA`).
pub fn draw_flashlight_flares<B: Backend>(
    layer: &mut Win3dLayer,
    pipe: &mut FfPipeline<'_, B>,
    camera: &mut dyn Camera,
    lights: &[RoomFlare],
    (shine, bulb): (u32, u32),
) {
    if lights.is_empty() {
        return;
    }
    let viewport = camera.viewport();
    layer.set_viewport(pipe, Some(viewport));
    super::frame::apply_camera(layer, pipe, camera);
    layer.disable(pipe, capability::CULL_FACE);
    layer.enable(pipe, capability::BLEND);
    layer.set_blend_func(pipe, BLEND_ONE, BLEND_ONE);
    layer.set_depth_write(pipe, 0);
    layer.enable(pipe, capability::DEPTH_TEST);
    layer.set_depth_func(pipe, CMP_LESS_EQUAL);
    layer.disable(pipe, capability::FOG);
    layer.bind_texture(shine);
    layer.begin(primitive::QUADS);
    for light in lights {
        draw_shine(layer, camera, light);
    }
    layer.end(pipe);
    layer.bind_texture(bulb);
    layer.begin(primitive::QUADS);
    for light in lights {
        draw_bulb(layer, camera, light);
    }
    layer.end(pipe);
    layer.set_depth_func(pipe, CMP_LESS);
    layer.enable(pipe, capability::DEPTH_TEST);
    layer.set_depth_write(pipe, 1);
    layer.enable(pipe, capability::CULL_FACE);
    layer.enable(pipe, capability::BLEND);
    layer.set_blend_func(pipe, BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fast_normalise_is_near_the_unit_vector() {
        let n = normalize_fast([3.0, 0.0, 4.0]);
        assert!((n[0] - 0.6).abs() < 2e-3 && (n[2] - 0.8).abs() < 2e-3);
        assert_eq!(n[1], 0.0);
    }

    #[test]
    fn the_quad_spans_the_scaled_axes() {
        let mut layer = Win3dLayer::new(640, 480);
        layer.begin(primitive::QUADS);
        emit_quad(
            &mut layer,
            [1.0, 2.0, 3.0],
            [0.5, 0.0, 0.0],
            [0.0, 0.25, 0.0],
        );
        let at = |i| {
            let v = layer.vertex_at(i).expect("the corner");
            [v.x, v.y, v.z]
        };
        assert_eq!(at(0), [0.5, 2.25, 3.0]);
        assert_eq!(at(1), [1.5, 2.25, 3.0]);
        assert_eq!(at(2), [1.5, 1.75, 3.0]);
        assert_eq!(at(3), [0.5, 1.75, 3.0]);
    }
}
