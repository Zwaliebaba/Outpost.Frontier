//! The frame owner's scene effects (work package P5.6): the space state's
//! `SpaceEffectsDrawFrame` runs in the engine's draw phase through
//! [`SceneEffects`], with the particle pass around its walks
//! ([`SceneDraw::particle_pass`]) and the beams' flush
//! ([`SceneDraw::flush_beams`]).
//!
//! The particle pass is the one the engine's own effects draw in:
//! `LESSEQUAL` and no dithering around `BeginDraw` and `EndDraw`, with the
//! `BATCH_PARTICLES` option handed to `SetUseMaterialBatcher`.

use crate::render::appearance::{Camera, MeshView};
use crate::render::effects::batch::EffectVertexBatch;
use crate::render::effects::flush::flush;
use crate::render::ff::device::{Backend, ClearFlags};
use crate::render::material::MaterialServices;
use crate::render::mesh::manager::{DRAW_NO_CULL, DrawRequest};
use crate::render::particles::ParticleDraw;
use crate::ui::quad_batch::QuadDevice;
use crate::ui::win3d_immediate::{FfPipeline, FuzzyQuad, Win3dLayer};

use super::frame::{
    ClippedCamera, RS_AMBIENT, RS_ZENABLE, RS_ZWRITEENABLE, apply_camera, apply_model_lighting,
};
use super::light::ModelLighting;
use super::space_fx::EngineFx;
use super::{EffectServices, Engine, ModelId, RenderSide};

/// `D3DRS_ZFUNC`.
const RS_ZFUNC: u32 = 23;
/// `D3DRS_DITHERENABLE`.
const RS_DITHERENABLE: u32 = 26;

/// The scene effects of a frame's owner, drawn in the engine's draw phase
/// (step 5 of [`Engine::frame`], after the deformables). The reference has
/// no other step for them: `SpaceEffectsDrawFrame`'s walk creates, places,
/// composes, updates and draws each effect in one pass.
pub trait SceneEffects<B: Backend + 'static> {
    /// The owner's effects for this frame.
    fn draw_phase(&mut self, scene: &mut SceneDraw<'_, B>);

    /// What the owner puts among the models for this frame
    /// ([`SceneDrain`]): the fans queued in the models' passes, the field
    /// controller's exterior and fog, and the order of the passes.
    /// `camera` is the frame's camera.
    fn scene_drain(&mut self, camera: &mut dyn Camera) -> SceneDrain {
        let _ = camera;
        SceneDrain::default()
    }

    /// The owner's field fans for this frame, drawn after the models'
    /// passes ([`SceneFan`]), depth-tested against them without depth
    /// writes, with no culling and under the fog given (`None` for none):
    /// the nebula's cloud puffs (`NebulaDrawCloudsPanels` at the end of
    /// `DrawScene`'s in-field path). `camera` is the frame's camera.
    fn field_fans(
        &mut self,
        camera: &mut dyn Camera,
    ) -> (Vec<SceneFan>, Option<super::light::ModelFog>) {
        let _ = camera;
        (Vec::new(), None)
    }

    /// The volumetric nebulae for this frame, farthest first, drawn over
    /// the finished opaque scene against its depth and before the effects
    /// (`NebulaVolume::Draw`). `camera` is the frame's camera.
    #[cfg(feature = "volumetric-nebula")]
    fn volumes(&mut self, camera: &mut dyn Camera) -> Vec<crate::render::volume::VolumeDraw> {
        let _ = camera;
        Vec::new()
    }

    /// The engine could not draw a volumetric nebula and will not try
    /// again: the owner draws the plain ones.
    #[cfg(feature = "volumetric-nebula")]
    fn volumes_refused(&mut self) {}

    /// The owner's asteroid fields for this frame
    /// ([`super::field_mesh::AsteroidFieldDraw`]), each drawn whole before
    /// the next, as `CliAsteroidTickFields` walks them in `DrawScene`'s
    /// depth-tested drain. `camera` is the frame's camera.
    fn asteroid_fields(
        &mut self,
        camera: &mut dyn Camera,
    ) -> Vec<super::field_mesh::AsteroidFieldDraw> {
        let _ = camera;
        Vec::new()
    }
}

/// The owner's part of `DrawScene`'s drain. With the camera outside every
/// field the passes run [`ModelPass::Far`], the `shell`,
/// [`ModelPass::Inside`], the `bolts`, [`ModelPass::Near`], the `dust`, the
/// asteroid fields and [`ModelPass::NearVeilborn`]; in one (`in_field`) `Far`,
/// `Near`, `NearVeilborn`, the `shell`, the `overlay`, the `stars`, the
/// `bolts`, `Inside`, the `exclusion` shell, the asteroid fields,
/// `InsideVeilborn` and the field fans (`DrainBucket2Special`, `DrainMeshAndAsteroids`).
///
/// [`ModelPass::Far`]: super::ModelPass::Far
/// [`ModelPass::Inside`]: super::ModelPass::Inside
/// [`ModelPass::Near`]: super::ModelPass::Near
/// [`ModelPass::NearVeilborn`]: super::ModelPass::NearVeilborn
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneDrain {
    /// The camera is in a field (`G_FieldEnclosure` not 0).
    pub in_field: bool,
    /// The fans drawn among the models of their pass, by their keys; at
    /// equal keys before the models, in this order (the nebulae and the
    /// fields' pieces are queued before the objects).
    pub queued: Vec<QueuedFans>,
    /// The volumetric nebulae drawn among the [`super::ModelPass::Far`]
    /// models by their keys, after `queued` at equal keys, without the
    /// scene's depth (`NebulaVolume::DrawBackground`).
    #[cfg(feature = "volumetric-nebula")]
    pub volumes: Vec<(f32, crate::render::volume::VolumeDraw)>,
    /// The planet rings' pieces among them, after `queued` at equal keys.
    pub panels: Vec<QueuedPanels>,
    /// Outside every field, the dust of the planet rings the camera is in
    /// (`TexturePanelsDrawAll`), drawn after [`super::ModelPass::Near`] as
    /// [`SceneEffects::field_fans`] are but under the fog the draw before
    /// left.
    pub dust: Vec<SceneFan>,
    /// The field controller's `DrawFogShell`.
    pub shell: Option<FanRun>,
    /// Its `DrawFogOverlay`: a quad of this colour and alpha over the
    /// camera's viewport.
    pub overlay: Option<[f32; 4]>,
    /// In a field, the star list's suns, drawn after the overlay; the
    /// suns' own draws are among [`Self::queued`].
    pub stars: Vec<SceneFan>,
    /// The field controller's `DrawBoltsPass`.
    pub bolts: Option<FanRun>,
    /// In a field, the controller's `DrawExclusionShell` after
    /// [`super::ModelPass::Inside`]: a model placed and tinted by its owner
    /// ([`Engine::set_model_user_floats`]) and hidden from the passes.
    pub exclusion: Option<super::ModelId>,
}

/// Fans queued in a pass as one node (`FZItemNebula`,
/// `FZItemAsteroidField`).
#[derive(Clone, Debug, PartialEq)]
pub struct QueuedFans {
    /// The pass.
    pub pass: super::ModelPass,
    /// The sort key: a squared distance, as a model's.
    pub key: f32,
    /// What it draws, in order.
    pub runs: Vec<FanRun>,
}

/// A planet ring's piece queued in a pass (`FZItemPlanetRing`).
#[derive(Clone, Debug, PartialEq)]
pub struct QueuedPanels {
    /// The pass.
    pub pass: super::ModelPass,
    /// The sort key: a squared distance, as a model's.
    pub key: f32,
    /// What it draws.
    pub strip: PanelStrip,
}

/// A planet ring's piece (`FTexturePanels::DrawPiece`): a triangle strip
/// in world space of one colour, blended by its alpha, its texture times
/// a detail texture and doubled where it has one, without culling, light
/// or depth writes.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelStrip {
    /// The texture's handle.
    pub texture: u32,
    /// The detail texture's.
    pub detail: Option<u32>,
    /// Red, green, blue and alpha.
    pub color: [u8; 4],
    /// The strip's vertices.
    pub vertices: Vec<PanelVertex>,
}

impl PanelStrip {
    /// The vertices' format: position, diffuse and two texture
    /// coordinates.
    pub(super) const FVF: u32 = 0x242;

    /// The vertices in [`Self::FVF`].
    pub(super) fn bytes(&self) -> Vec<u8> {
        let [r, g, b, a] = self.color;
        let mut out = Vec::with_capacity(self.vertices.len() * 0x20);
        for v in &self.vertices {
            out.extend(v.position.iter().flat_map(|w| w.to_le_bytes()));
            out.extend([b, g, r, a]);
            out.extend(
                v.uv.iter()
                    .chain(&v.detail_uv)
                    .flat_map(|w| w.to_le_bytes()),
            );
        }
        out
    }
}

/// A vertex of a [`PanelStrip`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelVertex {
    /// The world position.
    pub position: [f32; 3],
    /// The texture's coordinates.
    pub uv: [f32; 2],
    /// The detail texture's.
    pub detail_uv: [f32; 2],
}

/// Fans drawn as a backdrop fan is ([`SceneFan`]: no culling, depth test or
/// depth writes, the far plane at [`BACKDROP_FAR`]), with their own fog and
/// alpha reference.
#[derive(Clone, Debug, PartialEq)]
pub struct FanRun {
    /// The fans.
    pub fans: Vec<SceneFan>,
    /// Their fog.
    pub fog: FanFog,
    /// Their alpha reference, put back after them; `None` keeps the one
    /// set.
    pub alpha_ref: Option<u32>,
    /// It turns every light off and the ambient light to white, which
    /// neither pass puts back (a nebula's `DrawFogShell` and
    /// `DrawBoltsPass`, `cli_nebula.cpp:2215-2222`, `:2265-2269`): what is
    /// drawn next without lights of its own, the waypoint's marker, shows
    /// its full colour.
    pub leaves_white: bool,
}

/// The fog of a [`FanRun`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FanFog {
    /// The fog the draw before left.
    Keep,
    /// This one (`FogApplyColorAndRange`), and none after the run.
    Linear(super::light::ModelFog),
}

/// The asteroid billboards' two passes (`BillboardDraw`), each fan a rock's
/// triangle, drawn through the frame's camera with depth testing and no
/// culling: the `opaque` rocks without blending, alpha-tested at `0x80`
/// and writing depth; then the `blended` ones (alpha between 0.02 and 1)
/// blended by their factors, alpha-tested at 5, without depth writes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BillboardFans {
    /// The rocks drawn whole.
    pub opaque: Vec<SceneFan>,
    /// The rocks fading in or out.
    pub blended: Vec<SceneFan>,
}

impl BillboardFans {
    /// Whether neither pass has a rock.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.opaque.is_empty() && self.blended.is_empty()
    }

    /// How many rocks the two passes draw.
    #[must_use]
    pub fn len(&self) -> usize {
        self.opaque.len() + self.blended.len()
    }
}

/// A textured triangle fan in world space (a sun's glow, a nebula's
/// exterior, a field's band piece): drawn as `Win3DBegin(TRIANGLE_FAN)`
/// with blending on and the given blend factors, through the frame's
/// camera with its far plane at [`BACKDROP_FAR`], without culling, depth
/// test or depth writes.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneFan {
    /// The texture's handle (`Win3DBindTexture`).
    pub texture: u32,
    /// `Win3DSetBlendFunc(src, dest)`.
    pub blend: (u32, u32),
    /// The fan's vertices, the centre first.
    pub vertices: Vec<FanVertex>,
}

/// A vertex of a [`SceneFan`]: `Win3DColor4f`, `Win3DTexCoord2f` and
/// `Win3DVertex3f`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FanVertex {
    /// The world position.
    pub position: [f32; 3],
    /// Red, green, blue and alpha.
    pub color: [f32; 4],
    /// The texture coordinates.
    pub uv: [f32; 2],
}

/// A batch of textured, coloured vertices in screen pixels for
/// [`SceneDraw::draw_screen_batches`] (the suns' corona, spines and lens
/// flare, `FStarSphere::Draw` and `DrawFlare`): `Win3DBindTexture`,
/// `Win3DSetBlendFunc` and `Win3DBegin(primitive)` with its vertices.
#[derive(Clone, Debug, PartialEq)]
pub struct ScreenBatch {
    /// The texture's handle.
    pub texture: u32,
    /// `Win3DSetBlendFunc(src, dest)`.
    pub blend: (u32, u32),
    /// The primitive (`crate::ui::immediate::primitive`).
    pub primitive: u32,
    /// The vertices in the pixel box: `z` 0, or for
    /// [`SceneDraw::draw_depth_tested_screen_batches`] the depth.
    pub vertices: Vec<FanVertex>,
}

/// The far plane such fans draw with (`DrawBillboard`'s 250000).
pub const BACKDROP_FAR: f32 = 250_000.0;

/// What a [`SceneEffects`] draw phase reaches: the engine's particle
/// system, the frame's camera and its time.
pub struct SceneDraw<'f, B: Backend + 'static> {
    pub(super) engine: &'f mut Engine<B>,
    pub(super) camera: &'f mut dyn Camera,
    /// The frame's capped time (`GetClientFrameTimeCapped`), unclamped: the
    /// walk clamps it.
    pub dt: f32,
    /// Effects drawn, for the frame's report.
    pub(super) drawn: usize,
}

/// The cockpit mesh of the first-person view for a frame
/// ([`SceneDraw::cockpit_pass`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CockpitDraw {
    /// The mesh's model; `None` (a cockpit whose mesh did not load) runs
    /// the pass's camera, lights and depth range alone. The model is kept
    /// hidden, so the frame's own model passes leave it.
    pub model: Option<ModelId>,
    /// How the mesh is lit.
    pub lighting: CockpitLighting,
}

/// The cockpit mesh's lighting.
#[derive(Clone, Debug, PartialEq)]
pub enum CockpitLighting {
    /// `SpaceApplyObjectLighting` about the mesh.
    Object(ModelLighting),
    /// The jump tunnel's: no registered light, and the jump effect's packed
    /// ambient when it has one (the state left as it is otherwise).
    Tunnel(Option<u32>),
}

/// The cockpit pass's near and far planes.
const COCKPIT_PLANES: (f32, f32) = (0.05, 500.0);
/// The cockpit's part of the depth range, and the one the pass leaves to
/// what is drawn after it, in front of the cockpit.
const COCKPIT_DEPTH: (f32, f32) = (0.75, 1.0);
const AFTER_COCKPIT_DEPTH: (f32, f32) = (0.0, 0.75);

/// The render states the particle pass saved.
pub(super) struct PassStates {
    z_func: Option<u32>,
    dither: u32,
}

impl<B: Backend + 'static> Engine<B> {
    /// The camera applied to the Win3D layer outside a pass of the frame's.
    pub(super) fn apply_scene_camera(&mut self, camera: &mut dyn Camera) {
        let mut side = self.render.borrow_mut();
        let shading = &mut side.stack.shading;
        let mut pipe = FfPipeline {
            device: &mut shading.device,
            handles: &shading.handles,
        };
        apply_camera(&mut self.win3d, &mut pipe, camera);
    }

    /// The particle pass's start: `ZFUNC` set to `z_func` when one is given
    /// (`SpaceEffectsDrawFrame`'s 4, where `RoomControlDraw`'s effects pass
    /// leaves the room pass's) and no dithering (the old values kept), the
    /// batcher option, then `BeginDraw`. A failed `BeginDraw` restores the
    /// states at once and answers `None`.
    pub(super) fn particle_pass_begin(&mut self, z_func: Option<u32>) -> Option<PassStates> {
        let mut side = self.render.borrow_mut();
        let RenderSide { stack, manager } = &mut *side;
        let z_func = z_func.map(|value| {
            let old = ParticleDraw::render_state(stack, RS_ZFUNC);
            ParticleDraw::set_render_state(stack, RS_ZFUNC, value);
            old
        });
        let dither = ParticleDraw::render_state(stack, RS_DITHERENABLE);
        ParticleDraw::set_render_state(stack, RS_DITHERENABLE, 0);
        self.particles
            .set_use_material_batcher(self.particle_batcher);
        let mut services = EffectServices {
            stack,
            manager: Some(manager),
            scene: &self.scene,
            data: self.data.as_ref(),
            meshes: Some(&mut self.fx_meshes),
        };
        if self.particles.begin_draw(&mut services) >= 0 {
            Some(PassStates { z_func, dither })
        } else {
            ParticleDraw::set_render_state(stack, RS_DITHERENABLE, dither);
            if let Some(old) = z_func {
                ParticleDraw::set_render_state(stack, RS_ZFUNC, old);
            }
            None
        }
    }

    /// The particle pass's end: `EndDraw` when `begun`, then the states
    /// restored.
    pub(super) fn particle_pass_end(
        &mut self,
        camera: &mut dyn Camera,
        saved: PassStates,
        begun: bool,
    ) {
        let mut side = self.render.borrow_mut();
        let RenderSide { stack, manager } = &mut *side;
        if begun {
            let mut services = EffectServices {
                stack,
                manager: Some(manager),
                scene: &self.scene,
                data: self.data.as_ref(),
                meshes: Some(&mut self.fx_meshes),
            };
            self.particles.end_draw(camera, &mut services);
        }
        ParticleDraw::set_render_state(stack, RS_DITHERENABLE, saved.dither);
        if let Some(old) = saved.z_func {
            ParticleDraw::set_render_state(stack, RS_ZFUNC, old);
        }
    }
}

impl<B: Backend + 'static> SceneDraw<'_, B> {
    /// The frame's camera.
    pub fn camera(&mut self) -> &mut dyn Camera {
        &mut *self.camera
    }

    /// `SpaceEffectsDrawFrame`'s particle part: the material batcher's bin
    /// order `(1, -1)`, then the particle pass with `walk` inside it, whose
    /// host draws (`Slot9`) with the frame's camera. Answers false, without
    /// calling `walk`, when `BeginDraw` fails.
    pub fn particle_pass(&mut self, walk: impl FnOnce(&mut EngineFx<'_, B>)) -> bool {
        {
            let mut side = self.engine.render.borrow_mut();
            let _ = side.stack.with_batcher(|b, _| b.set_bin_order(1, -1));
        }
        let Some(saved) = self.engine.particle_pass_begin(Some(4)) else {
            return false;
        };
        let drawn = {
            let mut fx = self.engine.drawing_host(&mut *self.camera);
            walk(&mut fx);
            fx.drawn()
        };
        self.drawn += drawn;
        self.engine
            .particle_pass_end(&mut *self.camera, saved, true);
        true
    }

    /// The beams' batch through `EffectVertexBatchFlush` with the frame's
    /// view and the beams' texture.
    pub fn flush_beams(&mut self, batch: &EffectVertexBatch, view: &[f32; 12], texture: u32) {
        let mut side = self.engine.render.borrow_mut();
        flush(batch, view, texture, &mut side.stack);
    }

    /// `ITextureLibrary2::GetTextureFrame`'s handle of an effect shape's
    /// frame (`None` without the shape).
    pub fn effect_shape_handle(&mut self, name: &[u8], frame: i32) -> Option<u32> {
        self.engine.effect_shape_handle(name, frame)
    }

    /// The effect shape's texture frame 0 (`GetTextureFrame`): its handle
    /// and UV rect.
    pub fn effect_shape_frame(&mut self, name: &[u8]) -> Option<(u32, [f32; 4])> {
        self.engine.effect_shape_frame(name)
    }

    /// The fog the space camera's `DrawScene` puts around the effects
    /// (`FogApplyColorAndRange` as a device with W-fog takes it: linear
    /// table fog, by each pixel's depth), or none (`Win3DDisable(0xb60)`).
    pub fn set_fog(&mut self, fog: Option<super::light::ModelFog>) {
        let mut side = self.engine.render.borrow_mut();
        let stack = &mut side.stack;
        super::frame::set_table_fog(fog, &mut |state, value| {
            MaterialServices::set_render_state(stack, state, value);
        });
    }

    /// `ClearWin3DBuffers(depth)`: the whole depth range, then the clear.
    pub fn clear_depth(&mut self) {
        let mut side = self.engine.render.borrow_mut();
        let device = &mut side.stack.shading.device;
        device.set_depth_range(0.0, 1.0);
        device.clear(ClearFlags::DEPTH, None);
    }

    /// `FirstPersonCameraSceneDraw`'s cockpit mesh pass, after
    /// [`Self::clear_depth`]: the camera between 0.05 and 500, the mesh's
    /// lights, then the mesh without a view cull (`RenderInstance` with
    /// flags 0x100) in the far quarter of the depth range, and the near
    /// three quarters left for what follows; the camera's own planes last
    /// (`HudCameraDraw`'s `Win3DApplyCamera`). Answers whether a mesh was
    /// drawn.
    pub fn cockpit_pass(&mut self, draw: &CockpitDraw) -> bool {
        let root = draw.model.and_then(|m| self.engine.model_root(m));
        let engine = &mut *self.engine;
        let mut side = engine.render.borrow_mut();
        let RenderSide { stack, manager } = &mut *side;
        let view = neuron_core::math::Transform::from_words(self.camera.view_transform());
        let mut near = ClippedCamera {
            inner: &mut *self.camera,
            near: Some(COCKPIT_PLANES.0),
            far: Some(COCKPIT_PLANES.1),
        };
        {
            let shading = &mut stack.shading;
            let mut pipe = FfPipeline {
                device: &mut shading.device,
                handles: &shading.handles,
            };
            apply_camera(&mut engine.win3d, &mut pipe, &mut near);
        }
        match &draw.lighting {
            CockpitLighting::Object(lighting) => {
                apply_model_lighting(&mut engine.lights, stack, lighting, &view);
            }
            CockpitLighting::Tunnel(ambient) => {
                engine
                    .lights
                    .clear_registered(&mut stack.shading.device.lights);
                if let Some(ambient) = ambient {
                    MaterialServices::set_render_state(stack, RS_AMBIENT, *ambient);
                }
            }
        }
        let (min, max) = COCKPIT_DEPTH;
        stack.shading.device.set_depth_range(min, max);
        if let Some(root) = root {
            // The states the scene's effects end with.
            MaterialServices::set_render_state(stack, RS_ZENABLE, 1);
            MaterialServices::set_render_state(stack, RS_ZWRITEENABLE, 1);
            let request = DrawRequest {
                flags: DRAW_NO_CULL,
                matrix: None,
                extra: None,
            };
            manager.render_instance(
                stack,
                &mut MeshView(&mut near),
                root.index() as usize,
                1.0,
                &request,
            );
        }
        let (min, max) = AFTER_COCKPIT_DEPTH;
        stack.shading.device.set_depth_range(min, max);
        let shading = &mut stack.shading;
        let mut pipe = FfPipeline {
            device: &mut shading.device,
            handles: &shading.handles,
        };
        apply_camera(&mut engine.win3d, &mut pipe, &mut *self.camera);
        root.is_some()
    }

    /// The Win3D immediate layer in the scene, the frame's camera applied
    /// first (`Win3DApplyCamera`): an immediate-strip entry for the
    /// owners that draw their geometry vertex by vertex in the scene (the
    /// gate tunnel's strips).
    pub fn immediate<R>(&mut self, f: impl FnOnce(&mut SceneImmediate<'_, B>) -> R) -> R {
        let engine = &mut *self.engine;
        let mut side = engine.render.borrow_mut();
        let shading = &mut side.stack.shading;
        let mut pipe = FfPipeline {
            device: &mut shading.device,
            handles: &shading.handles,
        };
        super::frame::apply_camera(&mut engine.win3d, &mut pipe, &mut *self.camera);
        f(&mut SceneImmediate {
            layer: &mut engine.win3d,
            pipe,
        })
    }

    /// The screen pass of `FStarSphere::Draw` and `DrawFlare`:
    /// blending on, no culling or depth test, the projection the
    /// camera's viewport box (`Win3DSetProjection(l, r, b, t, -1, 0)`),
    /// each batch drawn, then depth test and culling back on, blending
    /// off and the camera applied again (`Win3DApplyCamera`). Answers the
    /// batches drawn.
    pub fn draw_screen_batches(&mut self, batches: &[ScreenBatch]) -> usize {
        self.draw_screen_pass(batches, false)
    }

    /// `ScreenQuadFlush` of the effects list in `SpaceEffectsDrawFrame`
    /// (the equipment flares, `ScreenQuadEnqueueFlare`): the screen pass
    /// with the depth test on, `ZFUNC` 4 (less or equal) and no depth
    /// write, each vertex's `z` its depth in the buffer (FVF 0x1c4's
    /// pre-transformed `Z`), so a hull drawn in front hides it. The
    /// projection's depth range is `(0, -2)`, which through the modelview's
    /// z flip passes `z` through as the clip depth (`(0, 2)` would give
    /// `-z`, outside the depth range).
    pub fn draw_depth_tested_screen_batches(&mut self, batches: &[ScreenBatch]) -> usize {
        self.draw_screen_pass(batches, true)
    }

    fn draw_screen_pass(&mut self, batches: &[ScreenBatch], depth_tested: bool) -> usize {
        use crate::ui::immediate::capability;
        use crate::ui::win3d_immediate::FfPipeline;
        if batches.is_empty() {
            return 0;
        }
        let viewport = self.camera.viewport();
        let mut side = self.engine.render.borrow_mut();
        let shading = &mut side.stack.shading;
        let mut pipe = FfPipeline {
            device: &mut shading.device,
            handles: &shading.handles,
        };
        let layer = &mut self.engine.win3d;
        layer.enable(&mut pipe, capability::BLEND);
        layer.disable(&mut pipe, capability::CULL_FACE);
        #[allow(clippy::cast_precision_loss)]
        let [l, t, r, b] = viewport.map(|v| v as f32);
        let saved_depth = (layer.depth_func, layer.depth_write);
        if depth_tested {
            layer.set_depth_func(&mut pipe, 4);
            layer.set_depth_write(&mut pipe, 0);
            layer.enable(&mut pipe, capability::DEPTH_TEST);
            layer.set_projection(&mut pipe, [l, r, b, t, 0.0, -2.0]);
        } else {
            layer.disable(&mut pipe, capability::DEPTH_TEST);
            layer.set_projection(&mut pipe, [l, r, b, t, -1.0, 0.0]);
        }
        for batch in batches {
            layer.set_blend_func(&mut pipe, batch.blend.0, batch.blend.1);
            layer.bind_texture(batch.texture);
            layer.begin(batch.primitive);
            for v in &batch.vertices {
                layer.color4f(v.color[0], v.color[1], v.color[2], v.color[3]);
                layer.tex_coord(v.uv[0], v.uv[1]);
                layer.vertex(v.position[0], v.position[1], v.position[2]);
            }
            layer.end(&mut pipe);
        }
        if depth_tested {
            layer.set_depth_func(&mut pipe, saved_depth.0);
            layer.set_depth_write(&mut pipe, saved_depth.1);
        }
        layer.enable(&mut pipe, capability::DEPTH_TEST);
        layer.enable(&mut pipe, capability::CULL_FACE);
        layer.disable(&mut pipe, capability::BLEND);
        super::frame::apply_camera(layer, &mut pipe, &mut *self.camera);
        batches.len()
    }

    /// `GetGameOption(index)`: the engine's game options.
    #[must_use]
    pub fn game_option(&self, index: u32) -> i32 {
        self.engine.options.get(index)
    }

    /// `ScreenQuadSetMaterialKey(key)`.
    pub fn set_quad_material_key(&mut self, key: u32) {
        self.engine.quads.set_material_key(key);
    }

    /// The particle system's host outside the particle pass (no draws).
    pub fn host(&mut self) -> EngineFx<'_, B> {
        self.engine.effects_host()
    }
}

/// The Win3D immediate calls a scene owner makes ([`SceneDraw::immediate`]),
/// one method per function of the reference's layer.
pub struct SceneImmediate<'a, B: Backend> {
    layer: &'a mut Win3dLayer,
    pipe: FfPipeline<'a, B>,
}

impl<B: Backend> SceneImmediate<'_, B> {
    /// `Win3DEnable`.
    pub fn enable(&mut self, capability: u32) {
        self.layer.enable(&mut self.pipe, capability);
    }
    /// `Win3DDisable`.
    pub fn disable(&mut self, capability: u32) {
        self.layer.disable(&mut self.pipe, capability);
    }
    /// `Win3DSetDepthWrite`.
    pub fn set_depth_write(&mut self, on: bool) {
        self.layer.set_depth_write(&mut self.pipe, u32::from(on));
    }
    /// `Win3DSetBlendFunc(src, dest)`.
    pub fn set_blend_func(&mut self, src: u32, dest: u32) {
        self.layer.set_blend_func(&mut self.pipe, src, dest);
    }
    /// The pipeline's `SetTextureStageState`.
    pub fn set_stage_state(&mut self, stage: u32, state: u32, value: u32) {
        self.pipe.set_stage_state(stage, state, value);
    }
    /// `Win3DBindTexture`.
    pub fn bind_texture(&mut self, handle: u32) {
        self.layer.bind_texture(handle);
    }
    /// `Win3DBegin`.
    pub fn begin(&mut self, primitive: u32) {
        self.layer.begin(primitive);
    }
    /// `Win3DTexCoord2f`.
    pub fn tex_coord(&mut self, u: f32, v: f32) {
        self.layer.tex_coord(u, v);
    }
    /// `Win3DColor4f`.
    pub fn color4f(&mut self, r: f32, g: f32, b: f32, a: f32) {
        self.layer.color4f(r, g, b, a);
    }
    /// `Win3DVertex3f`.
    pub fn vertex(&mut self, x: f32, y: f32, z: f32) {
        self.layer.vertex(x, y, z);
    }
    /// `Win3DEnd`.
    pub fn end(&mut self) {
        self.layer.end(&mut self.pipe);
    }
    /// `Win3DDrawFuzzyLine` of a textured line whose quads are made
    /// ([`FuzzyLine::quads`]): its colour, additive blending, the quads.
    ///
    /// [`FuzzyLine::quads`]: crate::ui::win3d_immediate::FuzzyLine::quads
    pub fn fuzzy_quads(&mut self, handle: u32, color: [f32; 3], quads: &[FuzzyQuad]) {
        self.layer.color3f(color[0], color[1], color[2]);
        self.layer.draw_fuzzy_quads(&mut self.pipe, handle, quads);
    }
}
