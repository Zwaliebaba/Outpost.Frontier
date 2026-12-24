//! The engine's particle system as the space effects call it
//! ([`ParticleHost`], work package P5.6): an effect of the effect library
//! made by its hash under a folder node of its own, and the `IFxEffect`
//! calls on it, with the engine's services.
//!
//! The visual effect's reference and the `.ale` load on its first
//! reference (`VisEffectArchAddRef`, `VisEffectArchRelease`) are the
//! game's: the client's host wraps this one. The draw (`Slot9`) needs the
//! frame's camera and the particle system's `BeginDraw`: it draws only in
//! the frame's particle pass ([`super::SceneDraw::particle_pass`]).

use neuron_core::fx_data::NodeClass;

use crate::render::effects::host::{FxCreateError, FxHandle, ParticleHost, ParticleVis};
use crate::render::ff::device::Backend;
use crate::render::ff::state::PipelineProperty;
use crate::render::particles::EffectError;
use neuron_core::image::format::PixelFormat;

use crate::render::appearance::Camera;

use super::shapes::StackShapes;
use super::{EffectServices, Engine, FxCall, FxOwner, LiveEffect, RenderSide, cleanup_effect};
use crate::render::texture::pipeline::TexturePipeline as _;

/// A shape of the star sphere's database ([`Engine::star_shape`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StarShape {
    /// The texture's frame-0 handle (`TexShapeGetGpuHandle(shape, 0)`).
    pub texture: u32,
    /// `U0`, `V0`, `U1`, `V1`.
    pub uv: [f32; 4],
    /// The texture's format has alpha (`ProbeShapeAlpha`).
    pub has_alpha: bool,
}

/// The engine's particle system for the space effects' calls. Dropping it
/// settles the mesh factory's meshes, as the engine does after its effect
/// walk (D493).
pub struct EngineFx<'e, B: Backend + 'static> {
    engine: &'e mut Engine<B>,
    reports: Vec<String>,
    /// The frame's camera inside the particle pass, where the host draws.
    camera: Option<&'e mut dyn Camera>,
    drawn: usize,
}

impl<B: Backend + 'static> Engine<B> {
    /// `WarmUpEffectShapes`' loads: each `[Data] effect_shapes` file, in
    /// order, into the effects' shape database (`G_EffectShapeDB.Load`).
    /// The answer names each file that does not open.
    pub fn warm_up_effect_shapes(&mut self, files: &[Vec<u8>]) -> Vec<String> {
        let mut notices = Vec::new();
        let Some(data) = self.data.as_ref() else {
            return notices;
        };
        let mut side = self.render.borrow_mut();
        let mut lib = StackShapes::new(&mut side.stack, data);
        for path in files {
            match data.read_file(path) {
                Ok(file) => {
                    self.effect_shape_db.load(&file.data, &mut lib);
                }
                Err(_) => notices.push(format!("{}: not loaded", String::from_utf8_lossy(path))),
            }
        }
        notices
    }

    /// `TexShapeGetGpuHandle(G_EffectShapeDB.Find(name), frame)`: the
    /// effect shape's texture frame handle; `None` without the shape.
    pub fn effect_shape_handle(&mut self, name: &[u8], frame: i32) -> Option<u32> {
        let shape = *self.effect_shape_db.find(name)?;
        let data = self.data.as_ref()?;
        let mut side = self.render.borrow_mut();
        let mut lib = StackShapes::new(&mut side.stack, data);
        Some(shape.gpu_handle(&mut lib, frame))
    }

    /// `G_EffectShapeDB.Find(name)` then `TextureLib::GetTextureFrame(
    /// record's texture, 0)`: the frame's texture handle and its UV rect
    /// (`u0, v0, u1, v1`). `None` without the shape, its texture or the
    /// data.
    pub fn effect_shape_frame(&mut self, name: &[u8]) -> Option<(u32, [f32; 4])> {
        let shape = *self.effect_shape_db.find(name)?;
        let record = shape.texture?;
        self.data.as_ref()?;
        let side = self.render.borrow();
        let (_, frame) = side
            .stack
            .shading
            .textures
            .texture_frame(Some(record as usize), 0);
        Some((frame.handle, frame.uv.map(f32::from_bits)))
    }

    /// `LoadSolarStarArchIni`: the star sphere's shape database loaded from
    /// `path` (`solar\\StarArch.ini`, `G_StarSphereShapeDB.Load`); false
    /// when the file does not open. The load runs with pipeline state 4
    /// (`TextureAllow32Bit`) on and restores it after, as the reference
    /// does: the suns' textures keep their 32-bit formats (the glows'
    /// A8R8G8B8) whatever the `high_detail_textures` option set.
    pub fn load_star_shapes(&mut self, path: &[u8]) -> bool {
        let Some(data) = self.data.as_ref() else {
            return false;
        };
        let Ok(file) = data.read_file(path) else {
            return false;
        };
        let mut side = self.render.borrow_mut();
        let state = &mut side.stack.shading.device.state;
        let saved = state.pipeline(PipelineProperty::TextureAllow32Bit);
        state.set_pipeline(PipelineProperty::TextureAllow32Bit, 1);
        let mut lib = StackShapes::new(&mut side.stack, data);
        self.star_shape_db.load(&file.data, &mut lib);
        side.stack
            .shading
            .device
            .state
            .set_pipeline(PipelineProperty::TextureAllow32Bit, saved);
        true
    }

    /// `ClearSolarStarArchShapes`: the star sphere's shapes released.
    pub fn clear_star_shapes(&mut self) {
        let Some(data) = self.data.as_ref() else {
            return;
        };
        let mut side = self.render.borrow_mut();
        let mut lib = StackShapes::new(&mut side.stack, data);
        self.star_shape_db.clear(&mut lib);
    }

    /// `G_StarSphereShapeDB.Find(name)` with the alpha probe the glows
    /// keep (`ProbeShapeAlpha`): the texture's frame-0 handle, its UV
    /// rect and whether its format has alpha (formats 10 to 14, else the
    /// format's descriptor). `None` without the shape.
    pub fn star_shape(&mut self, name: &[u8]) -> Option<StarShape> {
        let shape = *self.star_shape_db.find(name)?;
        let data = self.data.as_ref()?;
        let mut side = self.render.borrow_mut();
        let mut lib = StackShapes::new(&mut side.stack, data);
        let texture = shape.gpu_handle(&mut lib, 0);
        let has_alpha = side
            .stack
            .shading
            .pipeline()
            .texture_format(texture)
            .is_ok_and(|f| (10..=14).contains(&f.0) || f.has_alpha());
        Some(StarShape {
            texture,
            uv: [shape.u0, shape.v0, shape.u1, shape.v1],
            has_alpha,
        })
    }

    /// A nebula file's `[TexturePanels]` shapes (`FNebulaEffect::Load`'s
    /// shape database), loaded into the nebulae's shapes; false without
    /// the file.
    pub fn load_nebula_shapes(&mut self, path: &[u8]) -> bool {
        let Some(data) = self.data.as_ref() else {
            return false;
        };
        let Ok(file) = data.read_file(path) else {
            return false;
        };
        let mut side = self.render.borrow_mut();
        let mut lib = StackShapes::new(&mut side.stack, data);
        self.nebula_shape_db.load(&file.data, &mut lib);
        true
    }

    /// The nebulae's shapes released (`StarSysLeave`'s nebulae).
    pub fn clear_nebula_shapes(&mut self) {
        let Some(data) = self.data.as_ref() else {
            return;
        };
        let mut side = self.render.borrow_mut();
        let mut lib = StackShapes::new(&mut side.stack, data);
        self.nebula_shape_db.clear(&mut lib);
    }

    /// `NebulaShapes(nebula)->Find(name)` with the alpha probe the
    /// exterior keeps (the shape's `+0x04` cache): the texture's frame-0
    /// handle, its UV box and whether its format has alpha.
    pub fn nebula_shape(&mut self, name: &[u8]) -> Option<StarShape> {
        let shape = *self.nebula_shape_db.find(name)?;
        let data = self.data.as_ref()?;
        let mut side = self.render.borrow_mut();
        let mut lib = StackShapes::new(&mut side.stack, data);
        let texture = shape.gpu_handle(&mut lib, 0);
        let has_alpha = side
            .stack
            .shading
            .pipeline()
            .texture_format(texture)
            .is_ok_and(|f| (10..=14).contains(&f.0) || f.has_alpha());
        Some(StarShape {
            texture,
            uv: [shape.u0, shape.v0, shape.u1, shape.v1],
            has_alpha,
        })
    }

    /// The pixel format the pipeline gave a star shape's frame-0 texture
    /// (what the oracle's `texformat` record reads in `ProbeShapeAlpha`);
    /// `None` without the shape or its texture.
    pub fn star_shape_format(&mut self, name: &[u8]) -> Option<PixelFormat> {
        let shape = *self.star_shape_db.find(name)?;
        let data = self.data.as_ref()?;
        let mut side = self.render.borrow_mut();
        let mut lib = StackShapes::new(&mut side.stack, data);
        let texture = shape.gpu_handle(&mut lib, 0);
        side.stack.shading.pipeline().texture_format(texture).ok()
    }

    /// The particle system for the space effects' calls.
    pub fn effects_host(&mut self) -> EngineFx<'_, B> {
        EngineFx {
            engine: self,
            reports: Vec::new(),
            camera: None,
            drawn: 0,
        }
    }

    /// The host inside the particle pass, drawing with `camera`.
    pub(super) fn drawing_host<'e>(&'e mut self, camera: &'e mut dyn Camera) -> EngineFx<'e, B> {
        EngineFx {
            engine: self,
            reports: Vec::new(),
            camera: Some(camera),
            drawn: 0,
        }
    }
}

impl<B: Backend + 'static> EngineFx<'_, B> {
    /// [`Engine::with_client_sound`] through this host: the effects'
    /// sounds, which a spawn makes beside its particle.
    pub fn with_client_sound<R>(
        &mut self,
        f: impl FnOnce(&mut crate::audio::client::ClientSound, crate::audio::client::SoundEnv<'_>) -> R,
    ) -> R {
        self.engine.with_client_sound(f)
    }

    /// The client's sounds, for the questions that change nothing.
    #[must_use]
    pub fn client_sound(&self) -> &crate::audio::client::ClientSound {
        &self.engine.sound.client
    }

    /// Effects drawn through this host.
    #[must_use]
    pub fn drawn(&self) -> usize {
        self.drawn
    }

    /// The reports the effects made, in order.
    pub fn take_reports(&mut self) -> Vec<String> {
        std::mem::take(&mut self.reports)
    }

    /// Runs `f` on a live effect with the particle system and the services.
    fn with_live<R>(
        &mut self,
        fx: FxHandle,
        f: impl FnOnce(
            &mut LiveEffect,
            &mut crate::render::particles::ParticleFx,
            &mut EffectServices<'_, B>,
        ) -> R,
    ) -> Option<R> {
        let engine = &mut *self.engine;
        let live = engine
            .effects
            .get_mut(fx.0)
            .filter(|live| live.owner == FxOwner::Space)?;
        let mut side = engine.render.borrow_mut();
        let mut services = EffectServices {
            stack: &mut side.stack,
            manager: None,
            scene: &engine.scene,
            data: engine.data.as_ref(),
            meshes: Some(&mut engine.fx_meshes),
        };
        Some(f(live, &mut engine.particles, &mut services))
    }
}

impl<B: Backend + 'static> Drop for EngineFx<'_, B> {
    fn drop(&mut self) {
        self.engine.settle_fx_meshes();
    }
}

impl<B: Backend + 'static> ParticleHost for EngineFx<'_, B> {
    /// A folder node, then `CreateEffect(folder, effect_crc)`. A failed
    /// create releases the folder, which the reference keeps until the
    /// effect is deleted and then leaks; nothing reads it.
    fn create(&mut self, vis: &ParticleVis) -> Result<FxHandle, FxCreateError> {
        // `VisEffectArchAddRef` before `CreateEffect`: the first reference
        // loads the `.ale` and the texture libraries.
        let reports = self.engine.vis_add_ref(vis);
        self.reports.extend(reports);
        let engine = &mut *self.engine;
        let mut side = engine.render.borrow_mut();
        let mut services = EffectServices {
            stack: &mut side.stack,
            manager: None,
            scene: &engine.scene,
            data: engine.data.as_ref(),
            meshes: Some(&mut engine.fx_meshes),
        };
        let parent = engine.particles.create_node(NodeClass::Node);
        match engine
            .particles
            .create_effect(parent, vis.effect_crc, &mut services)
        {
            Ok(effect) => {
                let live = LiveEffect::new(parent, effect, FxOwner::Space);
                Ok(FxHandle(engine.effects.push(live)))
            }
            Err(error) => {
                engine.particles.release(parent, &mut services);
                Err(match error {
                    EffectError::UnknownEffect => FxCreateError::NotFound,
                    _ => FxCreateError::Failed,
                })
            }
        }
    }

    fn cleanup(&mut self, fx: FxHandle) {
        let engine = &mut *self.engine;
        let live = engine.effects.get(fx.0);
        if live.is_none_or(|l| l.owner != FxOwner::Space) {
            return;
        }
        let Some(live) = engine.effects.take(fx.0) else {
            return;
        };
        let mut side = engine.render.borrow_mut();
        let mut services = EffectServices {
            stack: &mut side.stack,
            manager: None,
            scene: &engine.scene,
            data: engine.data.as_ref(),
            meshes: Some(&mut engine.fx_meshes),
        };
        cleanup_effect(&mut engine.particles, live, &mut services);
    }
    fn reference_vis(&mut self, vis: &ParticleVis) {
        let reports = self.engine.vis_add_ref(vis);
        self.reports.extend(reports);
    }

    /// The game's: the client's host releases the visual effect.
    /// `VisEffectArchRelease`.
    fn release_vis(&mut self, vis: &ParticleVis) {
        self.engine.vis_release(vis);
    }

    fn reference_material_file(&mut self, path: &[u8]) -> bool {
        let mut instances = self.engine.instances();
        instances.resolve_material_entry(path, true).is_some()
    }

    fn release_material_file(&mut self, path: &[u8]) {
        let entry = super::MaterialEntry::of_path(path);
        self.engine.instances().release_material_entry(entry);
    }

    fn dispatch(&mut self, fx: FxHandle, flags: u32) {
        self.with_live(fx, |live, particles, svc| {
            live.effect.dispatch(particles, flags, svc);
        });
    }

    fn finished(&mut self, fx: FxHandle, flags: u32) -> bool {
        self.with_live(fx, |live, particles, _| {
            live.effect.finished(particles, flags)
        })
        .unwrap_or(true)
    }

    fn set_intensity(&mut self, fx: FxHandle, value: f32) {
        self.with_live(fx, |live, particles, _| {
            live.effect.set_outer_time(particles, value);
        });
    }

    fn set_lod(&mut self, fx: FxHandle, value: f32) {
        self.with_live(fx, |live, particles, _| {
            live.effect.set_lod_input(particles, value);
        });
    }

    fn place(&mut self, fx: FxHandle, xform: &[f32; 12]) {
        self.with_live(fx, |live, particles, _| {
            live.effect.set_transform(particles, 0, xform);
        });
    }

    fn compose(&mut self, fx: FxHandle) {
        let frame = self.engine.frame_index;
        let doubled = self.with_live(fx, |live, particles, svc| {
            live.effect.compose(particles, svc);
            live.mark(frame, FxCall::Compose)
        });
        self.engine.fx_double_calls += usize::from(doubled == Some(true));
    }

    fn update(&mut self, fx: FxHandle, dt: f32) {
        let frame = self.engine.frame_index;
        let doubled = self.with_live(fx, |live, particles, svc| {
            live.effect.update(particles, dt, svc);
            live.mark(frame, FxCall::Update)
        });
        self.engine.fx_double_calls += usize::from(doubled == Some(true));
    }

    /// `Slot9` with the frame's camera, inside the particle pass
    /// ([`super::SceneDraw::particle_pass`]); outside it there is no camera
    /// and nothing is drawn.
    fn draw(&mut self, fx: FxHandle) {
        let Some(camera) = self.camera.as_deref_mut() else {
            return;
        };
        let engine = &mut *self.engine;
        let frame = engine.frame_index;
        let Some(live) = engine
            .effects
            .get_mut(fx.0)
            .filter(|live| live.owner == FxOwner::Space)
        else {
            return;
        };
        let mut side = engine.render.borrow_mut();
        let RenderSide { stack, manager } = &mut *side;
        let mut services = EffectServices {
            stack,
            manager: Some(manager),
            scene: &engine.scene,
            data: engine.data.as_ref(),
            meshes: Some(&mut engine.fx_meshes),
        };
        engine.fx_double_calls += usize::from(live.mark(frame, FxCall::Draw));
        live.effect
            .draw(&mut engine.particles, camera, &mut services);
        self.drawn += 1;
    }

    fn report(&mut self, text: String) {
        self.reports.push(text);
    }
}
