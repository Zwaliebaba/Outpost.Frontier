//! The space scene's waypoint marker (`FClientSolarGameobj::Slot188`'s
//! waypoint branch): a model drawn twice, always over the scene's depth,
//! with the appearance's Colorize material in the marker's colour and then
//! with its wire material as an outline.

use neuron_core::material_data::PropertyValue;
use neuron_core::math::{Matrix, Transform, Vector};

use crate::render::appearance::{Appearance, AppearanceServices, Camera, MeshView};
use crate::render::ff::device::Backend;
use crate::render::material::MaterialId;
use crate::render::mesh::manager::DrawRequest;
use crate::render::stack::StackAppearance;
use crate::ui::win3d_immediate::rs;

/// `D3DCMP_ALWAYS`.
const CMP_ALWAYS: u32 = 8;
/// `SubmitWin3DMaterialEngineInstance`'s flag with its front-cull byte set:
/// no culling by the view.
const MATERIAL_FLAGS: u32 = 0x100;
/// `SubmitWin3DTintedEngineInstanceWrapped`'s flags.
const TINTED_FLAGS: u32 = 0x8200;
/// The matrix of the request turns and scales the instance's own.
const SCALED_FLAGS: u32 = 0x30;
/// `RenderInstance`'s answer from which the outline is drawn: in view.
const RANK_IN_VIEW: i32 = 3;

/// What draws a model as the waypoint marker instead of its own draw
/// ([`super::Engine::set_model_marker`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelMarker {
    /// The Colorize material's colour bytes (red, green, blue, alpha).
    pub color: [u8; 4],
    /// The wire material's colour; `None` with `SHIP_WIRES` off.
    pub outline: Option<[u8; 4]>,
    /// The size of the draw over the model's.
    pub size: f32,
}

/// The identity scaled by `scale`, each product rounded to a float.
pub(super) fn scaled_identity(scale: f32) -> Transform {
    let mut m = Matrix::IDENTITY;
    for (i, row) in m.m.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = ((if i == j { 1.0f64 } else { 0.0 }) * f64::from(scale)) as f32;
        }
    }
    Transform::new(m, Vector::ZERO)
}

/// The colour bytes over 255, as the materials' parameter 0 takes them.
pub(super) fn colour_words(rgba: [u8; 4]) -> [u32; 4] {
    rgba.map(|b| ((f64::from(b) * 0.003_921_568_627_450_98) as f32).to_bits())
}

/// The marker's two submits, each with `ZFUNC` `ALWAYS` and depth writes
/// and the states back after it. The first one's answer: below 3 there is
/// no outline.
pub(super) fn draw_marker<B: Backend + 'static>(
    services: &mut StackAppearance<'_, B>,
    camera: &mut dyn Camera,
    appearance: Option<&Appearance>,
    instance: usize,
    marker: &ModelMarker,
) -> i32 {
    let material = |index| appearance.and_then(|a| a.override_material(index).ok());
    let rank = submit(
        services,
        camera,
        instance,
        (material(0), marker.color, true),
        MATERIAL_FLAGS,
        marker.size,
    );
    if rank >= RANK_IN_VIEW
        && let Some(outline) = marker.outline
    {
        submit(
            services,
            camera,
            instance,
            (material(1), outline, false),
            TINTED_FLAGS,
            marker.size,
        );
    }
    rank
}

/// One submit with an override material, its colour and whether its
/// parameter 0xA is set to 0.
fn submit<B: Backend + 'static>(
    services: &mut StackAppearance<'_, B>,
    camera: &mut dyn Camera,
    instance: usize,
    (material, colour, clear_param_10): (Option<MaterialId>, [u8; 4], bool),
    flags: u32,
    size: f32,
) -> i32 {
    let saved = [rs::ZFUNC, rs::ZWRITEENABLE].map(|s| (s, services.render_state(s)));
    services.set_render_state(rs::ZFUNC, CMP_ALWAYS);
    services.set_render_state(rs::ZWRITEENABLE, 1);
    if let Some(id) = material {
        let value = PropertyValue {
            kind: 4,
            words: colour_words(colour),
            text: None,
        };
        let _ = services.stack.set_material_parameter(id, 0, &value);
        if clear_param_10 {
            let value = PropertyValue {
                kind: 1,
                words: [0; 4],
                text: None,
            };
            let _ = services.stack.set_material_parameter(id, 0xA, &value);
        }
    }
    let scaled = size != 1.0;
    let request = DrawRequest {
        flags: if scaled { flags | SCALED_FLAGS } else { flags },
        matrix: scaled.then(|| scaled_identity(size)),
        extra: material,
    };
    let rank = services.manager.render_instance(
        &mut *services.stack,
        &mut MeshView(camera),
        instance,
        1.0,
        &request,
    );
    for (state, value) in saved {
        services.set_render_state(state, value);
    }
    rank
}
