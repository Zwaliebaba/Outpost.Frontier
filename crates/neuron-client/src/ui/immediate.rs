//! The calls controls make to the Win3D immediate-mode layer
//! (`win3d_immediate.h`, `Win3DBindModelview` of `star_sphere.cpp`, and the
//! render states some draws set on the pipeline directly).
//!
//! The reference's controls draw their frames, arrows, rules and thumbs
//! through an OpenGL-like layer: `Win3DBegin` with a primitive, colours,
//! texture coordinates and vertices, `Win3DEnd`; capabilities switched with
//! `Win3DEnable` and `Win3DDisable`; a 2D projection pushed around screen
//! space draws. The layer turns them into batched vertex lists for the
//! pipeline (`win3d_immediate.cpp`, `win3d_renderables.cpp`). Here the
//! controls make the same calls on an [`Immediate`] the draw host hands
//! them ([`super::tree::DrawHost::immediate`]); the layer that turns them
//! into draws is [`super::win3d_immediate::Win3dLayer`], with the line
//! batchers of [`super::win3d_renderables`]. [`ImmediateLog`] records the
//! calls.

use neuron_core::math::{Transform, Vector};

/// `EWin3DPrimitive`.
pub mod primitive {
    pub const POINTS: u32 = 1;
    pub const LINES: u32 = 2;
    pub const LINE_STRIP: u32 = 3;
    pub const TRIANGLES: u32 = 4;
    pub const TRIANGLE_STRIP: u32 = 5;
    pub const TRIANGLE_FAN: u32 = 6;
    pub const LINE_LOOP: u32 = 7;
    pub const QUADS: u32 = 8;
    pub const POLYGON: u32 = 9;
}

/// `EWin3DCapability`.
pub mod capability {
    pub const CULL_FACE: u32 = 0xB44;
    pub const LIGHTING: u32 = 0xB50;
    pub const FOG: u32 = 0xB60;
    pub const DEPTH_TEST: u32 = 0xB71;
    pub const BLEND: u32 = 0xBE2;
    pub const TEXTURE_2D: u32 = 0xDE1;
}

/// The Direct3D 8 render states the control draws set.
pub mod render_state {
    pub const ZENABLE: u32 = 7;
    pub const ZWRITEENABLE: u32 = 14;
    pub const SRCBLEND: u32 = 19;
    pub const DESTBLEND: u32 = 20;
    pub const CULLMODE: u32 = 22;
    pub const ZFUNC: u32 = 23;
    pub const ALPHABLENDENABLE: u32 = 27;
    pub const LIGHTING: u32 = 137;
}

/// The immediate-mode calls, one method per function of the reference.
pub trait Immediate {
    /// `Win3DBegin`.
    fn begin(&mut self, primitive: u32);
    /// `Win3DEnd`.
    fn end(&mut self);
    /// `Win3DVertex3f`.
    fn vertex(&mut self, x: f32, y: f32, z: f32);
    /// `Win3DColor3ub` (the alpha byte 0xFF).
    fn color3ub(&mut self, r: u8, g: u8, b: u8);
    /// `Win3DColor4ubv`: the four bytes of a little-endian `0xAABBGGRR`
    /// word, R first.
    fn color4ubv(&mut self, rgba: [u8; 4]);
    /// `Win3DTexCoord2f`.
    fn tex_coord(&mut self, u: f32, v: f32);
    /// `Win3DEnable`.
    fn enable(&mut self, capability: u32);
    /// `Win3DDisable`.
    fn disable(&mut self, capability: u32);
    /// `Win3DBindTexture` with a GPU handle (0: none).
    fn bind_texture(&mut self, handle: u32);
    /// `Win3DPushProjection`.
    fn push_projection(&mut self);
    /// `Win3DPopProjection`.
    fn pop_projection(&mut self);
    /// `Win3DSetOrtho2D`: the surface in pixels.
    fn set_ortho_2d(&mut self);
    /// `Win3DBindModelview(nullptr, xform)`: the model-view from an
    /// object's orientation and position.
    fn bind_modelview(&mut self, transform: &Transform);
    /// The pipeline's `SetRenderState`.
    fn set_render_state(&mut self, state: u32, value: u32);
    /// `ImmedBatchAddLine(&G_ImmedBatchA, from, to, argb, rgb, width)`: a
    /// thick line of the line batcher (the wire controls' edges).
    fn batch_line(&mut self, from: Vector, to: Vector, argb: u32, rgb: u32, width: f32) {
        let _ = (from, to, argb, rgb, width);
    }
    /// `Win3DImmedBatchFlushAll` and `Win3DImmedBatchReset`.
    fn flush_batches(&mut self) {}
    /// `Win3DSetDepthWrite`.
    fn set_depth_write(&mut self, on: bool) {
        let _ = on;
    }
    /// `Win3DImmedDrawLine(from, to, argb, rgb, width)`: a thick line of
    /// the second line batcher (`G_ImmedBatchB`), flushed in screen
    /// pixels (the HUD's 2D lines).
    fn immed_draw_line(&mut self, from: Vector, to: Vector, argb: u32, rgb: u32, width: f32) {
        let _ = (from, to, argb, rgb, width);
    }
    /// `Win3DSetBlendFunc(src, dest)`, with the blend enable re-applied.
    fn set_blend_func(&mut self, src: u32, dest: u32) {
        let _ = (src, dest);
    }
    /// `Win3DGetViewport(GL_VIEWPORT)`: the left, flipped top, width and
    /// height the layer last set (`None` without a layer).
    fn viewport(&mut self) -> Option<[i32; 4]> {
        None
    }
    /// `Win3DSetDepthFunc(func)`.
    fn set_depth_func(&mut self, func: u32) {
        let _ = func;
    }
    /// `Win3DSetViewportRect(x, y, width, height)`: `y` is the flipped
    /// origin, as [`Immediate::viewport`] reads it.
    fn set_viewport_rect(&mut self, rect: [i32; 4]) {
        let _ = rect;
    }
    /// `Win3DSetViewport(camera)`: a camera's view rectangle (inclusive
    /// corners), or with `None` the whole surface.
    fn set_viewport(&mut self, rect: Option<[i32; 4]>) {
        let _ = rect;
    }
    /// `Win3DSetPerspective(fov_y, aspect, near, far)`, which
    /// `Win3DApplyCameraPerspective` calls with a camera's values.
    fn set_perspective(&mut self, fov_y_deg: f32, aspect: f32, near: f32, far: f32) {
        let _ = (fov_y_deg, aspect, near, far);
    }
    /// `Win3DApplyCamera(Win3DGetCamera())`: the interface camera's
    /// perspective and view put back.
    fn apply_interface_camera(&mut self) {}
    /// `Win3DSetOrtho2DForCamera`: the 2D box of a camera's view
    /// rectangle.
    fn set_ortho_2d_for(&mut self, rect: [i32; 4]) {
        let _ = rect;
    }
    /// `Win3DBindModelview(camera, xform)`: the modelview is the camera's
    /// view transform `view` times `transform`.
    fn bind_modelview_in(&mut self, view: &Transform, transform: &Transform) {
        let _ = (view, transform);
    }
    /// `PartCacheDraw(cache, camera, xform)`: lighting, specular and alpha
    /// blending off, stage 0 untextured, the vertex colour as the diffuse
    /// source; with any vertices, the line list of `vertices` (each with
    /// its `0xAARRGGBB` colour) and `indices` drawn with the modelview the
    /// camera's view `view` times `xform`, then the vertex colour off.
    fn draw_part_lines(
        &mut self,
        view: &Transform,
        xform: &Transform,
        vertices: &[(Vector, u32)],
        indices: &[u16],
    ) {
        let _ = (view, xform, vertices, indices);
    }
}

/// A part line list's coloured vertices and indices
/// ([`Immediate::draw_part_lines`]).
pub type PartLines = (Vec<(Vector, u32)>, Vec<u16>);

/// One recorded call.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Call {
    Begin(u32),
    End,
    Vertex(f32, f32, f32),
    Color3ub(u8, u8, u8),
    Color4ubv([u8; 4]),
    TexCoord(f32, f32),
    Enable(u32),
    Disable(u32),
    BindTexture(u32),
    PushProjection,
    PopProjection,
    SetOrtho2D,
    BindModelview(Transform),
    SetRenderState(u32, u32),
    BatchLine(Vector, Vector, u32, u32, f32),
    FlushBatches,
    SetDepthWrite(bool),
    ImmedLine(Vector, Vector, u32, u32, f32),
    SetBlendFunc(u32, u32),
    SetDepthFunc(u32),
    SetViewportRect([i32; 4]),
    SetViewport(Option<[i32; 4]>),
    SetPerspective(f32, f32, f32, f32),
    ApplyInterfaceCamera,
    SetOrtho2DFor([i32; 4]),
    BindModelviewIn(Transform, Transform),
    /// [`Immediate::draw_part_lines`] with its vertex and index counts
    /// (the lists are in [`ImmediateLog::part_lines`]; a replay draws
    /// nothing).
    PartLines(Transform, Transform, usize, usize),
}

impl Call {
    /// The recorded call made again on `to`.
    pub fn replay(&self, to: &mut dyn Immediate) {
        match *self {
            Call::Begin(p) => to.begin(p),
            Call::End => to.end(),
            Call::Vertex(x, y, z) => to.vertex(x, y, z),
            Call::Color3ub(r, g, b) => to.color3ub(r, g, b),
            Call::Color4ubv(rgba) => to.color4ubv(rgba),
            Call::TexCoord(u, v) => to.tex_coord(u, v),
            Call::Enable(c) => to.enable(c),
            Call::Disable(c) => to.disable(c),
            Call::BindTexture(h) => to.bind_texture(h),
            Call::PushProjection => to.push_projection(),
            Call::PopProjection => to.pop_projection(),
            Call::SetOrtho2D => to.set_ortho_2d(),
            Call::BindModelview(t) => to.bind_modelview(&t),
            Call::SetRenderState(s, v) => to.set_render_state(s, v),
            Call::BatchLine(a, b, argb, rgb, w) => to.batch_line(a, b, argb, rgb, w),
            Call::FlushBatches => to.flush_batches(),
            Call::SetDepthWrite(on) => to.set_depth_write(on),
            Call::ImmedLine(a, b, argb, rgb, w) => to.immed_draw_line(a, b, argb, rgb, w),
            Call::SetBlendFunc(s, d) => to.set_blend_func(s, d),
            Call::SetDepthFunc(f) => to.set_depth_func(f),
            Call::SetViewportRect(r) => to.set_viewport_rect(r),
            Call::SetViewport(r) => to.set_viewport(r),
            Call::SetPerspective(f, a, n, z) => to.set_perspective(f, a, n, z),
            Call::ApplyInterfaceCamera => to.apply_interface_camera(),
            Call::SetOrtho2DFor(r) => to.set_ortho_2d_for(r),
            Call::BindModelviewIn(v, t) => to.bind_modelview_in(&v, &t),
            Call::PartLines(..) => {}
        }
    }
}

/// An [`Immediate`] that records every call.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImmediateLog {
    pub calls: Vec<Call>,
    /// What [`Immediate::viewport`] answers: the last
    /// [`Immediate::set_viewport_rect`], zero at first.
    pub viewport: [i32; 4],
    /// Each [`Immediate::draw_part_lines`]'s vertices and indices.
    pub part_lines: Vec<PartLines>,
}

impl Immediate for ImmediateLog {
    fn begin(&mut self, primitive: u32) {
        self.calls.push(Call::Begin(primitive));
    }
    fn end(&mut self) {
        self.calls.push(Call::End);
    }
    fn vertex(&mut self, x: f32, y: f32, z: f32) {
        self.calls.push(Call::Vertex(x, y, z));
    }
    fn color3ub(&mut self, r: u8, g: u8, b: u8) {
        self.calls.push(Call::Color3ub(r, g, b));
    }
    fn color4ubv(&mut self, rgba: [u8; 4]) {
        self.calls.push(Call::Color4ubv(rgba));
    }
    fn tex_coord(&mut self, u: f32, v: f32) {
        self.calls.push(Call::TexCoord(u, v));
    }
    fn enable(&mut self, capability: u32) {
        self.calls.push(Call::Enable(capability));
    }
    fn disable(&mut self, capability: u32) {
        self.calls.push(Call::Disable(capability));
    }
    fn bind_texture(&mut self, handle: u32) {
        self.calls.push(Call::BindTexture(handle));
    }
    fn push_projection(&mut self) {
        self.calls.push(Call::PushProjection);
    }
    fn pop_projection(&mut self) {
        self.calls.push(Call::PopProjection);
    }
    fn set_ortho_2d(&mut self) {
        self.calls.push(Call::SetOrtho2D);
    }
    fn bind_modelview(&mut self, transform: &Transform) {
        self.calls.push(Call::BindModelview(*transform));
    }
    fn set_render_state(&mut self, state: u32, value: u32) {
        self.calls.push(Call::SetRenderState(state, value));
    }
    fn batch_line(&mut self, from: Vector, to: Vector, argb: u32, rgb: u32, width: f32) {
        self.calls.push(Call::BatchLine(from, to, argb, rgb, width));
    }
    fn flush_batches(&mut self) {
        self.calls.push(Call::FlushBatches);
    }
    fn set_depth_write(&mut self, on: bool) {
        self.calls.push(Call::SetDepthWrite(on));
    }
    fn immed_draw_line(&mut self, from: Vector, to: Vector, argb: u32, rgb: u32, width: f32) {
        self.calls.push(Call::ImmedLine(from, to, argb, rgb, width));
    }
    fn set_blend_func(&mut self, src: u32, dest: u32) {
        self.calls.push(Call::SetBlendFunc(src, dest));
    }
    fn viewport(&mut self) -> Option<[i32; 4]> {
        Some(self.viewport)
    }
    fn set_depth_func(&mut self, func: u32) {
        self.calls.push(Call::SetDepthFunc(func));
    }
    fn set_viewport_rect(&mut self, rect: [i32; 4]) {
        self.viewport = rect;
        self.calls.push(Call::SetViewportRect(rect));
    }
    fn set_viewport(&mut self, rect: Option<[i32; 4]>) {
        self.calls.push(Call::SetViewport(rect));
    }
    fn set_perspective(&mut self, fov_y_deg: f32, aspect: f32, near: f32, far: f32) {
        self.calls
            .push(Call::SetPerspective(fov_y_deg, aspect, near, far));
    }
    fn apply_interface_camera(&mut self) {
        self.calls.push(Call::ApplyInterfaceCamera);
    }
    fn set_ortho_2d_for(&mut self, rect: [i32; 4]) {
        self.calls.push(Call::SetOrtho2DFor(rect));
    }
    fn bind_modelview_in(&mut self, view: &Transform, transform: &Transform) {
        self.calls.push(Call::BindModelviewIn(*view, *transform));
    }
    fn draw_part_lines(
        &mut self,
        view: &Transform,
        xform: &Transform,
        vertices: &[(Vector, u32)],
        indices: &[u16],
    ) {
        self.calls.push(Call::PartLines(
            *view,
            *xform,
            vertices.len(),
            indices.len(),
        ));
        self.part_lines.push((vertices.to_vec(), indices.to_vec()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replay_records_the_same_calls() {
        let calls = [
            Call::Begin(primitive::QUADS),
            Call::Color4ubv([1, 2, 3, 4]),
            Call::Vertex(1.0, 2.0, 3.0),
            Call::End,
            Call::ImmedLine(
                Vector::ZERO,
                Vector::new(1.0, 0.0, 0.0),
                0xff00_0000,
                0,
                2.0,
            ),
            Call::SetBlendFunc(5, 6),
        ];
        let mut log = ImmediateLog::default();
        for c in &calls {
            c.replay(&mut log);
        }
        assert_eq!(log.calls, calls);
    }
}
