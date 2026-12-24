//! The particle system as the space effects call it (`IFxEffect`, the
//! effect library and `IParticleFx`'s node calls), behind [`ParticleHost`],
//! which the client answers with its particle system and its visual-effect
//! archetypes' run time (the `.ale` load on a first reference).

/// A running particle effect the host made, by the host's number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FxHandle(pub usize);

/// A visual effect's numbers the particle effects read (`VisEffectArch`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParticleVis {
    /// +0x00, for the reports.
    pub nickname: Vec<u8>,
    /// +0x04 `effect_crc`, the effect library's key.
    pub effect_crc: u32,
    /// +0x08 `particlefx`, the `.ale` file the first reference loads.
    pub particlefx: Vec<u8>,
    /// +0x0c `textures`: the texture libraries the first reference
    /// resolves (`VisEffectArchLoadTextures`).
    pub textures: Vec<Vec<u8>>,
}

/// Why [`ParticleHost::create`] made nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FxCreateError {
    /// `CreateInstance({8, "FxNode"})` failed; nothing was referenced.
    NoNode,
    /// `CreateEffect` answered −8: the effect is not in the library. The
    /// node and the visual effect's reference are kept.
    NotFound,
    /// `CreateEffect` failed otherwise. The node and the reference are
    /// kept.
    Failed,
}

/// The calls of the particle effects, in the reference's terms.
pub trait ParticleHost {
    /// `ParticleEffectCreateParticleFxNodes` after its flag tests: an `FxNode`,
    /// the visual effect's `VisEffectArchAddRef` (whose answer is dropped),
    /// `CreateEffect(node, effect_crc)`, and the node attached under the
    /// particle system's root.
    ///
    /// # Errors
    ///
    /// As [`FxCreateError`] says.
    fn create(&mut self, vis: &ParticleVis) -> Result<FxHandle, FxCreateError>;
    /// `ParticleEffectCleanupParticleFx`: `Slot13(7)`, the effect's release,
    /// then its node detached and released.
    fn cleanup(&mut self, fx: FxHandle);
    /// The visual effect's reference dropped (the destructor, for an effect
    /// whose create took one).
    fn release_vis(&mut self, vis: &ParticleVis);
    /// `IFxEffect::Slot13(flags)`.
    fn dispatch(&mut self, fx: FxHandle, flags: u32);
    /// `IFxEffect::Slot11(flags)`: whether the effect has finished.
    fn finished(&mut self, fx: FxHandle, flags: u32) -> bool;
    /// `IFxEffect::Slot6`, the intensity (outer time).
    fn set_intensity(&mut self, fx: FxHandle, value: f32);
    /// `EffectArchAddRef`'s `VisEffectArchAddRef`: the visual effect
    /// referenced without an effect made, its `.ale` loaded by the first
    /// reference. Nothing on a host without files.
    fn reference_vis(&mut self, _vis: &ParticleVis) {}
    /// `ResolveMaterialEntry(path, true, -1)` for an archetype's companion:
    /// the file's entry of the material cache loaded or counted. False, the
    /// answer of a host without files, for none.
    fn reference_material_file(&mut self, _path: &[u8]) -> bool {
        false
    }
    /// `ReleaseMaterialEntrySlot` on an entry
    /// [`Self::reference_material_file`] gave.
    fn release_material_file(&mut self, _path: &[u8]) {}
    /// `IFxEffect::Slot14`, the LOD input.
    fn set_lod(&mut self, fx: FxHandle, value: f32);
    /// `IFxEffect::Slot3(0, xform)`.
    fn place(&mut self, fx: FxHandle, xform: &[f32; 12]);
    /// `IFxEffect::Slot7(0)`: the transforms composed.
    fn compose(&mut self, fx: FxHandle);
    /// `IFxEffect::Slot8(dt)`.
    fn update(&mut self, fx: FxHandle, dt: f32);
    /// `IFxEffect::Slot9(camera)`: the draw, with the frame's camera.
    fn draw(&mut self, fx: FxHandle);
    /// An `FDUMP` of the effects' code, as the reference formats it.
    fn report(&mut self, text: String);
}

/// A host without a particle system: nothing is made, and the calls on an
/// effect it never made are unreachable.
pub struct NoParticles;

impl ParticleHost for NoParticles {
    fn create(&mut self, _vis: &ParticleVis) -> Result<FxHandle, FxCreateError> {
        Err(FxCreateError::NoNode)
    }
    fn cleanup(&mut self, _fx: FxHandle) {}
    fn release_vis(&mut self, _vis: &ParticleVis) {}
    fn dispatch(&mut self, _fx: FxHandle, _flags: u32) {}
    fn finished(&mut self, _fx: FxHandle, _flags: u32) -> bool {
        true
    }
    fn set_intensity(&mut self, _fx: FxHandle, _value: f32) {}
    fn set_lod(&mut self, _fx: FxHandle, _value: f32) {}
    fn place(&mut self, _fx: FxHandle, _xform: &[f32; 12]) {}
    fn compose(&mut self, _fx: FxHandle) {}
    fn update(&mut self, _fx: FxHandle, _dt: f32) {}
    fn draw(&mut self, _fx: FxHandle) {}
    fn report(&mut self, _text: String) {}
}
