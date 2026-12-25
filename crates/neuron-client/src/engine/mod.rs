//! The engine (work package P4.16, decisions T9 and T10): one [`Engine`]
//! value owns the client's subsystems in place of the reference's
//! component manager, system container and `NeuronRuntime` globals
//! (`CppSource/neuroncomponents`, `CppSource/system`,
//! `CppSource/NeuronRuntime`), and of the engine half of the client's
//! `InitializeEngine` and `ClientAtExitTeardown`.
//!
//! [`Engine::new`] builds the subsystems in the reference's order
//! ([`order::CREATION_ORDER`]) from the engine INI (`NeuronComponents.ini`)
//! and `OutpostFrontier.ini`, over a render backend the caller makes: the
//! Direct3D 12 backend on Windows ([`windows`]), the recording backend
//! anywhere. Dropping the engine tears them down in the reference's order
//! ([`order::TEARDOWN_ORDER`]). Each step is written to the
//! [`Lifecycle`] log, which outlives the engine.
//!
//! The `[Libraries]`, `[System]` and `[Engine]` lists lose their function
//! under static composition (decision T22): the order is compiled in. The
//! engine still reads them and keeps a notice when they differ from it.
//! Per-subsystem sections (`[RenderPipeline]`, `[TextureLibrary]`,
//! `[MaterialMap]`, `[BatchedMaterials]`, `[MaterialBatcher]`,
//! `[RenderManager]`, `[TriMesh]`, `[Deformable]`, `[ParticleFx]`,
//! `[SoundManager]`, `[AudioProperties]`) are read by their subsystems.
//!
//! The engine is complete when [`Engine::new`] returns, before the caller
//! plays the startup movies; the reference loads the fonts and starts the
//! UI manager after them (divergence D450).
//!
//! [`Engine::frame`] runs one frame in the reference's order (see
//! [`frame`]). The engine also loads what the frame draws: the libraries
//! of an archive ([`Engine::load_archive`]), models through the scene
//! engine ([`Engine::create_model`]), deformable models
//! ([`Engine::create_deformable`]), particle effects
//! ([`Engine::load_effects`], [`Engine::create_effect`]) and scene scripts
//! ([`Engine::load_scene_script`]), animations and aim events on
//! deformable models through `IDeformable` ([`Engine::load_animations`],
//! [`Engine::play_deformable_animation`], [`Engine::play_deformable`],
//! [`Engine::start_deformable_aim`]; [`deform_anim`]) and the client's
//! sounds: the sound tables and voice profiles ([`Engine::load_sound_tables`]),
//! played through the client's playing list and the frame's sound tick
//! ([`Engine::play_sound`]; [`sound`]). The frame's
//! camera is any [`Camera`](crate::render::appearance::Camera);
//! [`camera::ViewCamera`] is a perspective one.

pub mod bodies;
pub mod camera;
pub mod deform_anim;
mod effects;
pub mod field_mesh;
mod frame;
mod instances;
pub mod light;
pub mod lights;
pub mod loading_frame;
mod marker;
pub mod options;
pub mod order;
mod room_flares;
mod scene_fx;
mod scene_host;
pub mod screen_image;
mod shapes;
pub mod sound;
mod space_fx;
mod tick_overlay;
pub mod ui_host;
pub mod ui_meshes;
pub use instances::{EngineInstances, MaterialEntry, SceneHandle};
#[cfg(windows)]
pub mod windows;

use std::cell::{RefCell, RefMut};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use neuron_core::fx_data::{self as fx, AleFile, NodeClass};
use neuron_core::ini::{EngineIni, EngineIniError, IniReader, NoIncludes};
use neuron_core::math::Transform;
use neuron_core::scene::{Animation, ArchetypeId, Engine as SceneEngine, Hardpoints, InstanceId};
use neuron_core::util::slots::Slots;
use neuron_core::vfs::{FileSystem, FsDesc, Host, UtfFileSystem};

use crate::audio::config::{AudioConfig, CLIENT_STARTUP_FLAGS, stream_buffer_seconds};
use crate::audio::mixer::Mixer;
use crate::input::mouse::Mouse;
use crate::render::appearance::Appearance;
use crate::render::deformable::{
    DeformInstance, Deformable, EyeFactory, LodDesc, PartDesc, bind_eye_materials,
};
use crate::render::ff::defaults::Defaults;
use crate::render::ff::device::{Backend, Device};
use crate::render::material::{
    GroupId, MaterialAnimations, MaterialBatcher, Shading, ShadingFactory, SurfaceFactory,
};
use crate::render::mesh::manager::plugin_names;
use crate::render::mesh::{
    RenderComponent, RenderManager, SpherePlugin, TriMeshPlugin, VMeshLibraryLoad, VMeshPlugin,
    VMeshRegistry, VMeshWire,
};
use crate::render::particles::{Effect, NodeId, ParticleFx};
use crate::render::stack::{RenderStack, StackAppearance, StackDeform};
use crate::render::texture::{FormatClasses, LibraryConfig, TextureLibrary};
use crate::scene_script::playback::Player;
use crate::scene_script::{BuildState, Vm, build, load};
use crate::text::font::{FontBackend, FontEnv, FontSystem, config::read_fonts_ini};
use crate::text_input::ime::ImeContext;
use crate::text_input::ime_font::SharedFontBackend;
use crate::ui::controls::scroll::ScrollShapes;
use crate::ui::cursor::Cursors;
use crate::ui::ime::{ImeBoxes, ImeServices};
use crate::ui::shape::ShapeDb;
use crate::ui::tree::Ui;
use crate::ui::widescreen::Surface;
use crate::window::DisplayMode;

pub use crate::render::deformable::AimDesc;
/// The joints an aim's chain may hold.
pub use crate::render::deformable::ik::MAX_JOINTS as AIM_MAX_JOINTS;
pub use camera::ViewCamera;
pub use deform_anim::DeformablePlay;
pub use effects::{EffectServices, FxMeshes, mesh_path};
pub use frame::{CameraClear, FadeOverlay, FrameInput, FrameMouse, FrameReport, InterfaceLook};
pub use marker::ModelMarker;
pub use order::{
    CREATION_ORDER, LIBRARIES, LifeEvent, Lifecycle, Phase, Reference, Stage, TEARDOWN_ORDER,
};
pub use scene_fx::{
    BACKDROP_FAR, BillboardFans, CockpitDraw, CockpitLighting, FanFog, FanRun, FanVertex,
    PanelStrip, PanelVertex, QueuedFans, QueuedPanels, SceneDrain, SceneDraw, SceneEffects,
    SceneFan, SceneImmediate, ScreenBatch,
};
pub use scene_host::{
    DeformSink, DeformableEvent, Links, Names, RenderLink, RenderSide, SceneDeformHost, SceneHost,
    SharedAnimation, SharedDeformHost, SharedDeformables, SharedLinks, SharedScene, channel_key,
    pull_bones, sink_token, typed_id, walk_deformable,
};
pub use shapes::StackShapes;
pub use sound::{SoundId, SoundInfo, SoundTables};
pub use space_fx::{EngineFx, StarShape};

/// The interface's shared mesh and material file (`Win3DStartupManager`).
const INTERFACE_GENERIC: &[u8] = b"interface\\interface.generic.vms";

/// The engine's stack type over a backend.
pub type Stack<B> = RenderStack<B>;

/// What the engine is built from.
pub struct EngineConfig {
    /// The engine INI's contents (`NeuronComponents.ini`); `None` builds
    /// with the subsystems' built-in defaults (divergence D454).
    pub engine_ini: Option<Vec<u8>>,
    /// `OutpostFrontier.ini`'s contents, for its `[Data]` font keys.
    pub client_ini: Option<Vec<u8>>,
    /// The data directory (`OpenData`'s path, resolved by the caller).
    pub data_root: PathBuf,
    /// The display mode: the back buffer is its size
    /// ([`DisplayMode::back_buffer`]).
    pub mode: DisplayMode,
    /// The font backend; `None` takes DirectWrite on Windows (with the
    /// font files under the data's `fonts_dir`, decision O29) and the
    /// deterministic metrics backend elsewhere.
    pub font_backend: Option<Box<dyn FontBackend>>,
    /// The system double-click time the mouse model latches, in
    /// milliseconds (`GetDoubleClickTime`).
    pub double_click_ms: u32,
    /// Open the audio device (XAudio2; Windows only).
    pub audio_device: bool,
}

impl EngineConfig {
    /// A configuration with no INI files, no audio device and the default
    /// double-click time.
    #[must_use]
    pub fn new(data_root: impl Into<PathBuf>, mode: DisplayMode) -> EngineConfig {
        EngineConfig {
            engine_ini: None,
            client_ini: None,
            data_root: data_root.into(),
            mode,
            font_backend: None,
            double_click_ms: 500,
            audio_device: false,
        }
    }
}

/// Why the engine could not be built or could not load something.
#[derive(Debug)]
pub enum EngineError {
    /// The data directory does not exist (`could not find DATA directory`).
    NoData(PathBuf),
    /// The engine INI does not parse.
    Ini(EngineIniError),
    /// A file of the data could not be opened or read.
    Open(String),
    /// The scene engine refused an archive.
    Scene(String),
    /// A particle effect could not be made.
    Effect(String),
    /// A scene script could not be loaded.
    Script(String),
    /// A deformable model could not be made.
    Deformable(String),
    /// An animation could not be loaded or played.
    Animation(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoData(p) => write!(f, "could not find the data directory ({})", p.display()),
            Self::Ini(e) => write!(f, "the engine INI: {e}"),
            Self::Open(p) => write!(f, "could not open {p}"),
            Self::Scene(p) => write!(f, "the scene engine refused {p}"),
            Self::Effect(e) => write!(f, "particle effect: {e}"),
            Self::Script(e) => write!(f, "scene script: {e}"),
            Self::Deformable(p) => write!(f, "deformable model {p} could not be made"),
            Self::Animation(e) => write!(f, "animation: {e}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// `BindRendererLods(instance, level, nullptr)` (`part_cache.cpp`) for one
/// model: which of the call's two clamps its root instance takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LodBind {
    /// The instance the call names: at most its last level.
    Root(i32),
    /// An instance below it (a mounted item of the ship): at most its level
    /// count, past its last level, where it is not drawn.
    Child(i32),
}

/// A model made through the scene engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ModelId(usize);

impl ModelId {
    /// The id at `index` of the engine's model table, for a host that
    /// keeps its models in a table of its own.
    #[must_use]
    pub const fn from_index(index: usize) -> Self {
        Self(index)
    }

    /// The id's index in the engine's model table.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0
    }
}

/// A live particle effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EffectId(usize);

impl EffectId {
    /// The effect's slot, for a caller that keeps effects by number.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0
    }
    /// The effect of a slot [`EffectId::index`] gave; a slot whose effect
    /// was destroyed names none, and the calls on it do nothing.
    #[must_use]
    pub const fn from_index(index: usize) -> Self {
        Self(index)
    }
}

/// A deformable model.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DeformableId(usize);

impl DeformableId {
    /// The model at `index` of the engine's list (for hosts and tests that
    /// name one).
    #[must_use]
    pub fn from_index(index: usize) -> Self {
        Self(index)
    }
    pub(super) fn new(index: usize) -> Self {
        Self(index)
    }
    pub(super) fn index(self) -> usize {
        self.0
    }
}

/// What [`Engine::create_character_deformable`] made.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharacterBody {
    /// The model.
    pub id: DeformableId,
    /// Per body part (body, head, left hand, right hand), the levels
    /// loaded; 0 for a part without a mesh.
    pub counts: [i32; 4],
    /// Per body part, each level's `Fractions` value.
    pub fractions: [[f32; 16]; 4],
}

/// One record of a model's part cache ([`Engine::model_wire_parts`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WirePart {
    /// The part's name CRC (0 for the root of a single-part model).
    pub name_crc: u32,
    /// The record of its parent instance (`None` for the root).
    pub parent: Option<usize>,
    /// The welded vertices, in the root's space.
    pub vertices: Vec<neuron_core::math::Vector>,
    /// The line list's indices into them.
    pub indices: Vec<u16>,
}

/// A loaded scene script.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SceneScriptId(usize);

/// A loaded animation script (an `.anm` file's animations).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AnimationsId(usize);

/// What [`Engine::load_archive`] loaded from one archive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArchiveLoad {
    /// The texture group of its `Texture library`.
    pub textures: Option<i32>,
    /// The material group of its `Material library`.
    pub materials: Option<u32>,
    /// The material animation group of its `MaterialAnim`.
    pub animations: bool,
    /// The meshes of its `VMeshLibrary`.
    pub meshes: usize,
}

#[derive(Clone, Debug)]
struct Model {
    root: InstanceId,
    archetype: ArchetypeId,
    /// Left out of the frame's draw ([`Engine::set_model_visible`]).
    hidden: bool,
    /// The lights it is drawn with ([`Engine::set_model_lighting`]).
    lighting: Option<light::ModelLighting>,
    /// Its pass and sort key ([`Engine::set_model_pass`]).
    pass: Option<(ModelPass, f32)>,
    /// The extra material files resolved for it
    /// ([`Engine::create_model_with_materials`]), released with it.
    materials: Vec<MaterialEntry>,
    /// The material that replaces every face group's in its draw
    /// (`RenderInstance`'s `Extra`, [`Engine::set_model_cloak`]).
    extra: Option<crate::render::material::MaterialId>,
    /// `RenderInstance`'s flags for its draw ([`Engine::set_model_draw`]).
    draw_flags: u32,
    /// The level bound right before its draw.
    lod_bind: Option<LodBind>,
    /// Drawn as the waypoint marker instead ([`Engine::set_model_marker`]).
    marker: Option<ModelMarker>,
}

/// One room object of [`Engine::set_room_scene`]: an engine instance's
/// root, its layer (`FRoomObject::Layer`, signed: background layers below
/// 0 come first), its fog enable and its lights (`ApplyObjectLighting`'s
/// `FOGENABLE`, `AMBIENT` and registered lights).
#[derive(Clone, Debug)]
pub struct RoomObjectDraw {
    pub root: InstanceId,
    pub layer: i8,
    /// Its place in `G_RoomObjects`: the room pass walks its objects and
    /// characters by signed layer, then by this.
    pub order: u64,
    /// `FRoomObject::RenderMode`: 0 the instance's own draw, 1 a star
    /// sphere (`DrawStarsphere`), 2 a backdrop (`DrawBackdrop`).
    pub render: i32,
    pub fog: bool,
    pub lighting: Option<light::ModelLighting>,
    /// `RoomControlDrawShadow(room, instance, height, 0)` before the
    /// object's draw: its fading blob shadow (`DrawFadingShadows`) at this
    /// height; `None` for none (an object without a shadow, or the
    /// `SHADOWS` option, the `shadow_glare` slider or the room's shadow
    /// light off).
    pub shadow: Option<f32>,
    /// `RoomControlDrawObject`'s environment map (render mode 0, the
    /// object's `bEnvMap` and perf slot 0 above 0): with the appearance's
    /// override 4 (`EnvMapMaterial`), "envmapbasic" stored as the
    /// instance's value and the override passed to its draw.
    pub envmap: bool,
    /// `RoomControlDrawObject`'s glare: with the `shadow_glare` slider and
    /// the room's glare light, the direction and colour the appearance
    /// takes for the object's draw (`SetDirectionalLight`); `None` turns
    /// its directional light off (`SetDirectionalLightEnabled(0)`).
    pub glare: Option<([f32; 3], [f32; 3])>,
    /// `DrawTranslucent`'s flashlights (`FObjectShip`'s
    /// `Visuals.DrawFlashLights` under `Flag14`): drawn after the batcher's
    /// flush, layer by layer, each object's set through
    /// `DrawFlashlightFlares`; empty for none.
    pub flares: Vec<RoomFlare>,
}

/// The room fog's states (`GfFogApply`): `FOGCOLOR`, `FOGSTART`, `FOGEND`,
/// `FOGDENSITY`, `FOGTABLEMODE` and `FOGVERTEXMODE`, with `FOGENABLE` on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoomFog {
    pub color: u32,
    pub start: f32,
    pub end: f32,
    pub density: f32,
    pub table_mode: u32,
    pub vertex_mode: u32,
}

/// What [`Engine::set_room_scene`] draws: the room's objects and its fog
/// (`None`: the fog disabled, `Win3DDisable(FOG)`).
#[derive(Clone, Debug, Default)]
pub struct RoomScene {
    pub objects: Vec<RoomObjectDraw>,
    pub fog: Option<RoomFog>,
    /// The room's characters (`FCharacterObject::DrawOpaque`): each body in
    /// the room camera's view has its levels set (`IDeformable::SetLod`
    /// with the frame's time) and is drawn. `None` draws every deformable
    /// model as it is (no room).
    pub characters: Option<Vec<RoomCharacterDraw>>,
    /// The room's flashlights (`FRoomRuntime` `+0x81c`), which
    /// `RoomControlDraw` draws after the translucent pass with the
    /// `[EFFECTS]` group on and `FLASHLIGHTS` above 0
    /// (`DrawFlashlightFlares`); empty without them.
    pub flashlights: Vec<RoomFlare>,
}

/// What `FFlashLight::DrawShine` and `DrawBulb` read of a light: its
/// world position and third axis, its glow and blend colours (black draws
/// nothing), the glow and bulb sizes and the flare cone's cosines
/// (`+0x44` outer, `+0x48` inner).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RoomFlare {
    pub pos: [f32; 3],
    pub axis: [f32; 3],
    pub glow: [f32; 3],
    pub blend: [f32; 3],
    pub glow_size: f32,
    pub bulb_size: f32,
    pub cone_outer: f32,
    pub cone_inner: f32,
}

/// A character of the room: its body and the level of each part
/// (`PickLods`; -1 for none), or `None` when its bounding sphere is out
/// of the room camera's view (`MiscUtilSphereInView`) and it is not drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomCharacterDraw {
    pub body: DeformableId,
    pub lods: Option<[i32; 4]>,
    /// The character's layer and its place in `G_RoomObjects`: the room
    /// pass draws it among the room's objects (`FCharacterObject` is a room
    /// object).
    pub layer: i8,
    pub order: u64,
    /// `RoomControlDrawShadow(room, instance, height, 1)` before the
    /// lights: the body's first bone and the height of its fixed blob
    /// shadow (`DrawFixedShadows`); `None` for none (the `SHADOWS` option,
    /// the `shadow_glare` slider or the room's shadow light off).
    pub shadow: Option<(InstanceId, f32)>,
    /// `RoomControlLightObject` (`ApplyObjectLighting`) before the body's
    /// draw: its fog enable, then its ambient and lights; `None` leaves
    /// the room pass's white ambient and no lights.
    pub fog: bool,
    pub lighting: Option<light::ModelLighting>,
}

/// A model's pass in the scene (`DrawScene`'s buckets), each drawn far to
/// near by its keys; [`SceneDrain::in_field`] says in which order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelPass {
    /// Bucket 2: the far solars, drawn first without depth through the far
    /// pass's plane (`DrainBucket2Special`).
    Far,
    /// Bucket 0: the near objects, drawn with depth through the near
    /// pass's plane (`DrainMeshAndAsteroids`), as the ones below.
    Near,
    /// Bucket 1: the near objects in the field controller's nebula, and
    /// those close to a camera in a field.
    Inside,
    /// Bucket 3: bucket 0's Veilborn objects.
    NearVeilborn,
    /// Bucket 4: bucket 1's Veilborn objects.
    InsideVeilborn,
}

/// The far planes of the scene's two passes (`CameraSetNearFar`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScenePlanes {
    /// The far pass's (`kDefaultZFar`, 250000).
    pub far_pass: f32,
    /// The near pass's (the system's draw far, `G_DrawCtxZFar`).
    pub near_pass: f32,
}

struct LiveEffect {
    parent: NodeId,
    effect: Effect,
    /// Who steps and draws it: the engine's frame, or the space effects'
    /// walk through [`EngineFx`] (one owner per effect).
    owner: FxOwner,
    /// The calls it had in the frame `ran.0`, to find a second one.
    ran: (u64, FxRan),
}

/// Who steps and draws a live effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FxOwner {
    /// Made by [`Engine::create_effect`]: the frame composes, updates and
    /// draws it.
    Engine,
    /// Made through [`EngineFx`]: only the space effects' walk does.
    Space,
    /// Made by [`Engine::create_effect_crc`] for a scene script's particle
    /// system: the script's tick composes and updates it
    /// ([`Engine::tick_effect`], `FSceneScriptPsys::Tick`), the frame
    /// draws it while [`Engine::set_room_effects`] lists it.
    Script,
}

/// The calls an effect had in one frame.
#[derive(Clone, Copy, Debug, Default)]
struct FxRan {
    compose: u8,
    update: u8,
    draw: u8,
}

/// One of the per-frame calls on an effect.
#[derive(Clone, Copy, Debug)]
enum FxCall {
    Compose,
    Update,
    Draw,
}

impl LiveEffect {
    fn new(parent: NodeId, effect: Effect, owner: FxOwner) -> Self {
        Self {
            parent,
            effect,
            owner,
            ran: (u64::MAX, FxRan::default()),
        }
    }

    /// Counts `call` in `frame`; true when it is the frame's second.
    fn mark(&mut self, frame: u64, call: FxCall) -> bool {
        if self.ran.0 != frame {
            self.ran = (frame, FxRan::default());
        }
        let slot = match call {
            FxCall::Compose => &mut self.ran.1.compose,
            FxCall::Update => &mut self.ran.1.update,
            FxCall::Draw => &mut self.ran.1.draw,
        };
        *slot = slot.saturating_add(1);
        *slot > 1
    }
}

/// `ParticleEffectCleanupParticleFx`: the effect stopped (`Slot13(7)`) and
/// released, its folder detached and released.
fn cleanup_effect(
    particles: &mut ParticleFx,
    mut live: LiveEffect,
    svc: &mut dyn crate::render::particles::ParticleServices,
) {
    live.effect.dispatch(particles, 7, svc);
    live.effect.release(particles, svc);
    particles.detach(live.parent, svc);
    particles.release(live.parent, svc);
}

/// The groups the engine loaded, freed at the teardown.
#[derive(Default)]
struct Loaded {
    textures: Vec<i32>,
    materials: Vec<u32>,
    animations: Vec<GroupId>,
    meshes: Vec<VMeshLibraryLoad>,
}

/// The `[Data]` keys of `OutpostFrontier.ini` the engine reads
/// (`LoadClientIniData`'s `fonts`, `rich_fonts`, `sounds` and `voices`, and
/// `fonts_dir`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClientData {
    /// Each key in file order: `true` for `rich_fonts`.
    pub fonts: Vec<(bool, Vec<u8>)>,
    /// `fonts_dir`: the font files' directory under the data.
    pub fonts_dir: Option<Vec<u8>>,
    /// `sounds`: the sound tables, in file order.
    pub sounds: Vec<Vec<u8>>,
    /// `voices`: the voice profiles, in file order.
    pub voices: Vec<Vec<u8>>,
}

impl ClientData {
    /// The keys of `OutpostFrontier.ini`'s `[Data]` sections.
    #[must_use]
    pub fn read(contents: Option<&[u8]>) -> ClientData {
        let mut out = ClientData::default();
        let Some(contents) = contents else {
            return out;
        };
        let mut reader = IniReader::new();
        if !reader.open(b"OutpostFrontier.ini", contents.to_vec()) {
            return out;
        }
        while reader.read_header() {
            if !reader.is_header(b"Data") {
                continue;
            }
            while reader.read_value() {
                if reader.is_value(b"fonts") {
                    out.fonts.push((false, reader.value_string()));
                } else if reader.is_value(b"rich_fonts") {
                    out.fonts.push((true, reader.value_string()));
                } else if reader.is_value(b"fonts_dir") {
                    out.fonts_dir = Some(reader.value_string());
                } else if reader.is_value(b"sounds") {
                    out.sounds.push(reader.value_string());
                } else if reader.is_value(b"voices") {
                    out.voices.push(reader.value_string());
                }
            }
        }
        out
    }
}

/// How many of its things the engine holds ([`Engine::kept`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// The scene's instances.
    pub instances: usize,
    /// The vertex and index buffers with a number.
    pub numbered_buffers: usize,
    /// The material animations that play.
    pub animations: usize,
    /// The sound sources.
    pub sounds: usize,
    /// The particle systems.
    pub effects: usize,
}

/// The client engine. `B` is the render backend.
pub struct Engine<B: Backend + 'static> {
    lifecycle: Lifecycle,
    ini: EngineIni,
    /// What construction and loading reported (a missing INI, lists that
    /// differ from the compiled order, files that did not load).
    pub notices: Vec<String>,
    registry: crate::render::mesh::vmesh::SharedRegistry,
    render: Rc<RefCell<RenderSide<B>>>,
    /// The sound manager's mixer; its play keys are the client's sources
    /// ([`Engine::client_sound`]).
    pub mixer: Mixer<u32>,
    /// The sound manager's INI settings.
    pub audio: AudioConfig,
    /// The streamer's buffer length in seconds.
    pub stream_seconds: f32,
    #[cfg(windows)]
    audio_device: Option<crate::platform::audio::AudioDevice>,
    /// The particle system.
    pub particles: ParticleFx,
    /// The game option `BATCH_PARTICLES` (0 by default), which the frame's
    /// effect draw hands to `SetUseMaterialBatcher`.
    pub particle_batcher: bool,
    /// The client's mesh factory, bound to the particle system
    /// (`WarmUpEffectShapes`).
    fx_meshes: FxMeshes,
    /// The volumetric nebulae's renderer (P6.4).
    #[cfg(feature = "volumetric-nebula")]
    volume: crate::render::volume::VolumeRenderer,
    scene: SharedScene,
    links: SharedLinks,
    /// The animation system.
    animation: SharedAnimation,
    deform: Deformable,
    deform_host: SharedDeformHost,
    /// What the deformable models' caller sinks received, oldest first.
    deformable_events: Vec<DeformableEvent>,
    appearance: Option<Appearance>,
    effects: Slots<LiveEffect>,
    /// The scene scripts' effects of the current room in draw order
    /// ([`Engine::set_room_effects`]).
    room_effects: Vec<EffectId>,
    /// The visual effects' references (`VisEffectArchAddRef`): by
    /// nickname, the use count and the texture libraries' material entries.
    vis_refs: std::collections::HashMap<Vec<u8>, VisRef>,
    /// `G_AleLib`: the `.ale` files loaded, by lower-cased name, with their
    /// use counts (a release unloads nothing).
    ale_lib: std::collections::HashMap<Vec<u8>, i32>,
    /// The files it loaded since [`Engine::take_ale_loads`] was last asked.
    ale_loads: Vec<Vec<u8>>,
    /// The frames run, numbering the effects' per-frame calls.
    frame_index: u64,
    /// Second compose, update or draw calls on one effect in one frame.
    fx_double_calls: usize,
    scripts: Vec<Option<Player>>,
    /// The client's sounds.
    sound: sound::EngineSound,
    data: Option<Host>,
    mode: DisplayMode,
    /// `G_RenderGamma`: the gamma `RenderMgrApplyGamma` applies, again at
    /// each new mode.
    gamma: f32,
    fonts: Option<FontSystem>,
    mouse: Option<Mouse>,
    ui: Option<Ui>,
    cursors: Cursors,
    /// The game's look around with a held mouse button.
    pub look: Option<Box<dyn InterfaceLook>>,
    ui_shape_db: ShapeDb,
    /// `G_EffectShapeDB`: the `[Data] effect_shapes` files' shapes
    /// (`WarmUpEffectShapes`), which the beams' texture comes from.
    effect_shape_db: ShapeDb,
    /// `G_StarSphereShapeDB`: `solar\\StarArch.ini`'s shapes, the suns'
    /// glows and centres ([`Engine::load_star_shapes`]).
    star_shape_db: ShapeDb,
    /// The nebulae's `[TexturePanels]` shapes (`NebulaShapes`), which their
    /// exteriors draw with ([`Engine::load_nebula_shapes`]).
    nebula_shape_db: ShapeDb,
    ime: Option<ImeBoxes>,
    /// The game options the draw reads, at the reference's defaults until
    /// the game sets them (P5).
    pub options: options::GameOptions,
    /// The engine lights' registered list.
    pub lights: lights::EngineLights,
    models: Slots<Model>,
    /// The asteroid fields' merged cube meshes ([`Engine::create_field_mesh`]).
    field_meshes: Vec<Option<field_mesh::FieldMesh>>,
    /// The room's objects the frame draws after the models
    /// ([`Engine::set_room_scene`]).
    room_scene: std::cell::RefCell<RoomScene>,
    deformables: SharedDeformables,
    backdrop: Option<ModelId>,
    /// `G_FlashlightShineTexture` and `G_FlashlightBulbTexture`: the "shine"
    /// and "bulb" records of `fx\efx.txm` ([`Engine::load_flashlight_textures`]).
    flashlight_textures: (Option<u32>, Option<u32>),
    /// The star sphere's layers, drawn in order.
    starspheres: Vec<ModelId>,
    /// The scene passes' far planes ([`Engine::set_scene_planes`]).
    scene_planes: Option<ScenePlanes>,
    loaded: Rc<RefCell<Loaded>>,
    /// What [`Engine::load_archive`] loaded, by the archive's lower-cased
    /// path, with its material animations' group: all of it is in `loaded`.
    archives: BTreeMap<Vec<u8>, (ArchiveLoad, Option<GroupId>)>,
    material_cache: instances::SharedMaterialCache,
    win3d: crate::ui::win3d_immediate::Win3dLayer,
    batchers: crate::ui::win3d_renderables::LineBatchers,
    quads: crate::ui::quad_batch::QuadBatcher,
    /// The full-screen picture (`Image`: the intro menu's logo).
    screen_image: screen_image::ScreenImage,
    /// The tick profile's overlay, made at its first draw.
    tick_overlay: Option<tick_overlay::TickOverlay>,
    /// The client clock of the frames run, for the cursor's animation.
    elapsed: f64,
    ui_meshes: Rc<std::cell::Cell<usize>>,
    late_models: ui_meshes::SharedLateModels,
    frames: u64,
    torn_down: bool,
}

/// The render manager's plugins.
type Plugins<B> = Vec<Box<dyn RenderComponent<RenderStack<B>>>>;

/// The `[RenderManager]` plugins in the section's order.
fn render_plugins<B: Backend + 'static>(
    ini: &EngineIni,
    registry: &crate::render::mesh::vmesh::SharedRegistry,
    notices: &mut Vec<String>,
) -> (Plugins<B>, Vec<FaceSlot>) {
    let lines: Vec<Vec<u8>> = ini
        .section(b"RenderManager")
        .map(|s| (0..s.entries.len()).filter_map(|i| s.line(i)).collect())
        .unwrap_or_else(|| {
            vec![
                b"VMesh".to_vec(),
                b"TriMesh".to_vec(),
                b"SphereMesh".to_vec(),
            ]
        });
    let refs: Vec<&[u8]> = lines.iter().map(Vec::as_slice).collect();
    let tristrips = ini
        .section(b"TriMesh")
        .and_then(|s| s.value(b"tristrips"))
        .is_none_or(|v| crate::render::ff::defaults::profile_number(v) != 0);
    let mut plugins: Plugins<B> = Vec::new();
    let mut faces = Vec::new();
    for name in plugin_names(&refs) {
        let eq = |n: &[u8]| neuron_core::hash::eq_ignore_case(&name, n);
        if eq(b"VMesh") {
            let plugin = VMeshPlugin::new(Rc::clone(registry));
            faces.push(FaceSlot::VMesh(plugins.len(), plugin.faces()));
            plugins.push(Box::new(plugin));
        } else if eq(b"TriMesh") {
            let plugin = TriMeshPlugin::new(tristrips);
            faces.push(FaceSlot::TriMesh(plugins.len(), plugin.faces()));
            plugins.push(Box::new(plugin));
        } else if eq(b"SphereMesh") {
            plugins.push(Box::new(SpherePlugin::new()));
        } else if !name.is_empty() {
            notices.push(format!(
                "[RenderManager] {}: no such plugin",
                String::from_utf8_lossy(&name)
            ));
        }
    }
    (plugins, faces)
}

/// A plugin whose faces the render manager hands out.
enum FaceSlot {
    VMesh(usize, crate::render::mesh::VMeshFaces),
    TriMesh(usize, crate::render::mesh::TriMeshFaces),
}

/// The notices for `[System]` and `[Engine]` lists that differ from the
/// compiled order.
fn check_lists(ini: &EngineIni, notices: &mut Vec<String>) {
    for (section, expect) in [
        (&b"System"[..], &CREATION_ORDER[1..9]),
        (&b"Engine"[..], &CREATION_ORDER[11..17]),
    ] {
        let names = order::component_lines(ini.section(section));
        match order::stages_of(&names) {
            Ok(stages) if stages == expect => {}
            Ok(stages) => notices.push(format!(
                "[{}] lists {stages:?}; the engine builds {expect:?} (decision T22)",
                String::from_utf8_lossy(section)
            )),
            Err(name) => notices.push(format!(
                "[{}] names {}, which the engine does not have (decision T22)",
                String::from_utf8_lossy(section),
                String::from_utf8_lossy(&name)
            )),
        }
    }
}

/// The font backend when the caller gives none.
fn default_font_backend(data_root: &Path, fonts_dir: Option<&[u8]>) -> Box<dyn FontBackend> {
    #[cfg(windows)]
    {
        let dir = fonts_dir.map_or_else(
            || data_root.join("FONTS"),
            |d| data_root.join(String::from_utf8_lossy(d).replace('\\', "/")),
        );
        if let Ok(backend) = crate::platform::dwrite::DWriteBackend::with_font_dir(&dir) {
            return Box::new(backend);
        }
    }
    let _ = (data_root, fonts_dir);
    Box::new(crate::text::font::fake::FakeBackend::default())
}

fn lossy(path: &[u8]) -> String {
    String::from_utf8_lossy(path).into_owned()
}

/// `G_RenderGamma`'s seed (`.data` 0x3fa66666, 1.3).
pub const DEFAULT_GAMMA: f32 = 1.3;

/// `RenderMgrApplyGamma`'s calls on the device.
fn apply_gamma<B: Backend>(
    device: &mut crate::render::ff::device::Device<B>,
    fullscreen: bool,
    gamma: f32,
) {
    device.set_gamma_enabled(fullscreen);
    device.set_gamma_function(7, gamma, 0.0, 1.0, 0.0);
}

impl<B: Backend + 'static> Engine<B> {
    /// `NeuronRuntime::Startup` and the engine half of `InitializeEngine`
    /// over `backend`: every subsystem in [`CREATION_ORDER`].
    ///
    /// # Errors
    ///
    /// The engine INI does not parse, or the data directory does not exist
    /// (the reference's `InitializeEngine` fails on both).
    #[allow(clippy::too_many_lines)]
    pub fn new(config: EngineConfig, backend: B) -> Result<Engine<B>, EngineError> {
        let lifecycle = Lifecycle::new();
        let log = |stage| lifecycle.record(stage, Phase::Create);
        let mut notices = Vec::new();
        let EngineConfig {
            engine_ini,
            client_ini,
            data_root,
            mode,
            font_backend,
            double_click_ms,
            audio_device: want_audio,
        } = config;
        let client = ClientData::read(client_ini.as_deref());
        let (width, height) = mode.back_buffer();

        // NeuronRuntime::Startup: the component manager and its INI.
        let mut ini = EngineIni::new();
        match &engine_ini {
            Some(bytes) => ini
                .load_buffer(bytes, &mut NoIncludes)
                .map_err(EngineError::Ini)?,
            None => notices.push("no engine INI: the subsystems' built-in defaults".to_owned()),
        }
        if engine_ini.is_some() {
            check_lists(&ini, &mut notices);
        }
        log(Stage::Config);

        // [System], in order.
        let registry = VMeshRegistry::shared();
        log(Stage::VMeshLibrary);
        let device = Device::new(
            Defaults::from_section(ini.section(b"RenderPipeline")),
            width,
            height,
            backend,
        );
        log(Stage::RenderDevice);
        let mut mixer: Mixer<u32> = Mixer::new();
        log(Stage::SoundManager);
        let stream_seconds = stream_buffer_seconds(0.0);
        log(Stage::SoundStreamer);
        let textures = TextureLibrary::new(LibraryConfig::from_engine_ini(&ini));
        log(Stage::TextureLibrary);
        let animations = MaterialAnimations::new();
        log(Stage::MaterialAnimation);
        let mut shading = Shading::new(device, textures, FormatClasses::builtin());
        shading.animations = Some(animations);
        let mut batcher: MaterialBatcher<RenderStack<B>> = MaterialBatcher::new(
            Box::new(ShadingFactory::with_fallback(Box::new(
                EyeFactory::with_fallback(Box::new(SurfaceFactory::new())),
            ))),
            Some(&ini),
        );
        bind_eye_materials(batcher.library_mut());
        let links = Links::shared();
        let mut stack = RenderStack::new(
            shading,
            batcher,
            Rc::clone(&registry),
            Box::new(SceneHost::detached(Rc::clone(&links))),
        );
        log(Stage::MaterialBatcher);
        let mut particles = ParticleFx::new();
        particles.configure(ini.section(b"ParticleFx"));
        log(Stage::ParticleFx);

        // StartupDevice: the sound manager's INI settings and the device.
        let audio = AudioConfig::read(&ini, CLIENT_STARTUP_FLAGS);
        mixer.max_channels = audio.max_sound_channels;
        mixer.max_3d_pan = audio.max_3d_pan;
        mixer.never_set_start_pos = audio.never_set_start_pos;
        #[cfg(windows)]
        let audio_device = if want_audio {
            match crate::platform::audio::AudioDevice::new(stream_seconds) {
                Ok(device) => Some(device),
                Err(e) => {
                    notices.push(format!("the audio device did not start: {e}"));
                    None
                }
            }
        } else {
            None
        };
        #[cfg(not(windows))]
        let _ = want_audio;
        log(Stage::SoundDevice);

        // The scene engine and its [Engine] components, in order.
        let scene: SharedScene = Rc::new(RefCell::new(SceneEngine::new()));
        stack.engine = Box::new(SceneHost::new(Rc::downgrade(&scene), Rc::clone(&links)));
        log(Stage::SceneEngine);
        let animation: SharedAnimation = Rc::new(RefCell::new(Animation::new()));
        let deformables: SharedDeformables = Rc::new(RefCell::new(Vec::new()));
        log(Stage::Animation);
        scene
            .borrow_mut()
            .add_component(Box::new(Hardpoints::new()));
        log(Stage::Hardpoint);
        let deform = Deformable::new(
            ini.section(b"Deformable")
                .and_then(|s| s.value(b"DeformRate")),
        );
        let deform_host: SharedDeformHost = Rc::new(RefCell::new(SceneDeformHost::new(
            Rc::clone(&scene),
            Rc::clone(&links),
            Rc::clone(&animation),
            &deformables,
        )));
        log(Stage::Deformable);
        let (plugins, faces) = render_plugins::<B>(&ini, &registry, &mut notices);
        let mut manager = RenderManager::new(plugins);
        for slot in faces {
            match slot {
                FaceSlot::VMesh(i, f) => manager.set_faces(i, Rc::new(f)),
                FaceSlot::TriMesh(i, f) => manager.set_faces(i, Rc::new(f)),
            }
        }
        stack.set_directory(manager.directory());
        let render = Rc::new(RefCell::new(RenderSide { stack, manager }));
        scene.borrow_mut().add_component(Box::new(RenderLink::new(
            Rc::clone(&render),
            Rc::clone(&links),
        )));
        log(Stage::RenderManager);
        let mut appearance = {
            let mut side = render.borrow_mut();
            let RenderSide { stack, manager } = &mut *side;
            Appearance::create(&mut StackAppearance { stack, manager })
        }
        .map_err(|e| notices.push(format!("FLAppearance was not created ({e})")))
        .ok();
        log(Stage::Appearance);
        render.borrow_mut().stack.wires = VMeshWire::new();
        log(Stage::VMeshWire);
        // The engine's second pass: a component whose Initialize fails is
        // removed from the aggregate.
        if let Some(mut a) = appearance.take() {
            let mut side = render.borrow_mut();
            let RenderSide { stack, manager } = &mut *side;
            let mut services = StackAppearance { stack, manager };
            if a.initialize(&mut services) >= 0 {
                appearance = Some(a);
            } else {
                notices.push("FLAppearance's Initialize failed: removed".to_owned());
                a.release(&mut services);
            }
        }
        log(Stage::EngineInitialize);
        let effects = Slots::new();
        log(Stage::Effects);
        let scripts = Vec::new();
        log(Stage::SceneScripts);

        // InitializeEngine.
        if !data_root.is_dir() {
            return Err(EngineError::NoData(data_root));
        }
        let data = Host::new(&data_root);
        log(Stage::Data);
        {
            // RenderMgrCreateBuffers: the device has the mode's back buffer;
            // the gamma ramp (RenderMgrApplyGamma) and the full viewport.
            let mut side = render.borrow_mut();
            let device = &mut side.stack.shading.device;
            device.set_gamma_fullscreen(mode.fullscreen);
            apply_gamma(device, mode.fullscreen, DEFAULT_GAMMA);
            device.set_viewport(0, 0, width, height);
        }
        log(Stage::RenderBuffers);
        // One backend for the font system and the IME's box fonts, as the
        // C++'s GDI is one.
        let backend = SharedFontBackend::new(
            font_backend
                .unwrap_or_else(|| default_font_backend(&data_root, client.fonts_dir.as_deref())),
        );
        let ime_backend = backend.clone();
        let backend: Box<dyn FontBackend> = Box::new(backend);
        let surface_height = i32::try_from(height).unwrap_or(i32::MAX);
        let surface_width = i32::try_from(width).unwrap_or(i32::MAX);
        let mut fonts = FontSystem::new(backend, FontEnv::new(surface_width, surface_height));
        fonts
            .rich
            .initialize(fonts.backend.as_mut(), surface_height);
        fonts.rich.reinitialize_fonts(fonts.backend.as_mut());
        fonts.device_reset();
        log(Stage::RichText);
        let mut mouse = Mouse::new(double_click_ms, mode);
        mouse.set_display(mode);
        log(Stage::Input);
        particles.create_vertex_buffer(&mut render.borrow_mut().stack);
        log(Stage::ParticleVertexBuffer);
        // `InitializeEngine`: `ChatRegisterTextStyles`, then
        // `LoadClientIniData`, which loads the fonts, so a style that
        // `rich_fonts.ini` names is the file's (PT151).
        fonts.register_chat_styles();
        for (rich, path) in &client.fonts {
            match data.read_file(path) {
                Ok(file) if *rich => fonts.load_rich_fonts(&file.data),
                Ok(file) => {
                    fonts.load_fonts(&read_fonts_ini(&file.data));
                }
                Err(_) => notices.push(format!("{}: not loaded", lossy(path))),
            }
        }
        log(Stage::Fonts);
        let mut ui = Ui::new(Surface::new(surface_width, surface_height));
        ui.fonts = Some(fonts);
        let mut cursors = Cursors::new();
        let mut ui_shape_db = ShapeDb::new();
        {
            let mut side = render.borrow_mut();
            let mut lib = StackShapes::new(&mut side.stack, &data);
            match data.read_file(b"mouse.ini") {
                Ok(file) => cursors.init(&file.data, &mut lib),
                Err(_) => notices.push("mouse.ini: not loaded".to_owned()),
            }
            if crate::input::mouse::trace_enabled() {
                println!(
                    "mouse-trace: cursors ready={} selected={}",
                    cursors.ready,
                    cursors.current().is_some()
                );
            }
            match data.read_file(b"Interface\\UI\\UITextures.ini") {
                Ok(file) => {
                    ui_shape_db.load(&file.data, &mut lib);
                    ui.ui_shapes = ScrollShapes::from_db(&ui_shape_db);
                }
                Err(_) => notices.push("Interface\\UI\\UITextures.ini: not loaded".to_owned()),
            }
            // `LoadButtonMontage`, which the reference runs on first use
            // (divergence D511).
            let textures = data.read_file(crate::ui::montage::BUTTON_TEXTURES_INI).ok();
            let montage = data.read_file(crate::ui::montage::BUTTON_MONTAGE_INI).ok();
            if montage.is_none() {
                notices.push("interface\\ButtonMontage.ini: not loaded".to_owned());
            }
            ui.montage.load(
                textures.as_ref().map(|f| f.data.as_slice()),
                montage.as_ref().map(|f| f.data.as_slice()),
                &mut lib,
            );
        }
        // `Win3DStartupManager`'s material entry: the interface's shared
        // meshes, materials and textures (`interface\interface.generic.vms`),
        // which the control meshes reference.
        let loaded: Rc<RefCell<Loaded>> = Rc::default();
        match UtfFileSystem::open(
            &data,
            &FsDesc::read(INTERFACE_GENERIC).with_implementation(b"UTF"),
        ) {
            Ok(fs) => {
                load_libraries(&render, &registry, &mut loaded.borrow_mut(), fs);
            }
            Err(_) => notices.push(format!("{}: not loaded", lossy(INTERFACE_GENERIC))),
        }
        log(Stage::Ui);
        // EnsureClientIMEFocus: the focus manager, on no IME until the
        // window's is given (`set_ime_context`); "ConfirmPlayerText" for its
        // strings and its boxes' LOGFONTA; the edit windows reach it through
        // the services.
        let ime = ImeBoxes::without_ime(ime_backend);
        if let Some(fonts) = ui.fonts.as_mut()
            && let Some(id) = fonts.find_font(b"ConfirmPlayerText")
        {
            let log_font = fonts
                .font_cx(id)
                .map(|(font, mut cx)| font.log_font(&mut cx));
            ime.set_confirm_font(Some(id), log_font);
        }
        ui.services = Box::new(ImeServices(ime.clone()));
        log(Stage::ImeFocus);
        if let Some(fonts) = ui.fonts.as_mut() {
            fonts
                .rich
                .initialize(fonts.backend.as_mut(), surface_height);
            fonts.rich.reinitialize_fonts(fonts.backend.as_mut());
            fonts
                .rich
                .set_image_root(data_root.to_string_lossy().as_bytes());
        }
        log(Stage::ImageRoot);
        apply_extents(&scene, &links);
        let ui_meshes = Rc::new(std::cell::Cell::new(0));
        let late_models = ui_meshes::SharedLateModels::default();
        let material_cache = instances::SharedMaterialCache::default();
        // The control meshes through the scene engine (`ClientMeshLoadFromPath`).
        ui.mesh_loader = Some(Box::new(ui_meshes::EngineMeshLoader {
            data: data.clone(),
            registry: Rc::clone(&registry),
            render: Rc::clone(&render),
            scene: Rc::clone(&scene),
            links: Rc::clone(&links),
            material_cache: Rc::clone(&material_cache),
            made: Rc::clone(&ui_meshes),
            late: Rc::clone(&late_models),
            user_floats: render.borrow().stack.user_floats.clone(),
            cache: Vec::new(),
            animation: Rc::clone(&animation),
        }));

        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut sound = sound::EngineSound::new(
            &audio.reverb,
            audio.force_frequency_to_software,
            client.sounds.clone(),
            client.voices.clone(),
        );
        // A device asked for that did not start makes no voice, as the
        // reference's manager without DirectSound.
        #[cfg(windows)]
        {
            sound.device_failed = want_audio && audio_device.is_none();
        }
        let mut engine = Engine {
            lifecycle,
            ini,
            notices,
            registry,
            render,
            mixer,
            audio,
            stream_seconds,
            #[cfg(windows)]
            audio_device,
            particles,
            vis_refs: std::collections::HashMap::new(),
            ale_lib: std::collections::HashMap::new(),
            ale_loads: Vec::new(),
            particle_batcher: false,
            fx_meshes: FxMeshes::default(),
            #[cfg(feature = "volumetric-nebula")]
            volume: crate::render::volume::VolumeRenderer::default(),
            scene,
            links,
            animation,
            deform,
            deform_host,
            deformable_events: Vec::new(),
            appearance,
            effects,
            room_effects: Vec::new(),
            frame_index: 0,
            fx_double_calls: 0,
            scripts,
            sound,
            data: Some(data),
            mode,
            gamma: DEFAULT_GAMMA,
            fonts: None,
            mouse: Some(mouse),
            ui: Some(ui),
            cursors,
            look: None,
            ui_shape_db,
            effect_shape_db: ShapeDb::new(),
            star_shape_db: ShapeDb::new(),
            nebula_shape_db: ShapeDb::new(),
            ime: Some(ime),
            options: options::GameOptions::default(),
            lights: lights::EngineLights::default(),
            models: Slots::new(),
            field_meshes: Vec::new(),
            room_scene: std::cell::RefCell::new(RoomScene::default()),
            deformables,
            backdrop: None,
            flashlight_textures: (None, None),
            starspheres: Vec::new(),
            scene_planes: None,
            loaded,
            archives: BTreeMap::new(),
            material_cache,
            win3d: crate::ui::win3d_immediate::Win3dLayer::new(width, height),
            batchers: crate::ui::win3d_renderables::LineBatchers::new(),
            quads: crate::ui::quad_batch::QuadBatcher::new(),
            screen_image: screen_image::ScreenImage::default(),
            tick_overlay: None,
            elapsed: 0.0,
            ui_meshes,
            late_models,
            frames: 0,
            torn_down: false,
        };
        // StartupDevice's SetEaxPreview of the [AudioProperties] reverb.
        engine.apply_reverb();
        Ok(engine)
    }

    /// The lifecycle log (shared: it can be read after the engine drops).
    #[must_use]
    pub fn lifecycle(&self) -> Lifecycle {
        self.lifecycle.clone()
    }

    /// The engine INI as parsed.
    #[must_use]
    pub fn ini(&self) -> &EngineIni {
        &self.ini
    }

    /// The display mode.
    #[must_use]
    pub fn mode(&self) -> DisplayMode {
        self.mode
    }

    /// The render stack and the render manager.
    pub fn render(&self) -> RefMut<'_, RenderSide<B>> {
        self.render.borrow_mut()
    }

    /// The `high_detail_textures` performance option
    /// ([`RenderStack::apply_high_detail_textures`]); the port's devices
    /// do not answer the video memory query, so it is never low.
    pub fn apply_high_detail_textures(&self, value: f32) {
        self.render
            .borrow_mut()
            .stack
            .apply_high_detail_textures(value, false);
    }

    /// A material record performance option (`AtmosphereMaterialConfig`,
    /// record 1; `HUDAnimConfig`, record 4;
    /// [`RenderStack::apply_material_record_option`]).
    pub fn apply_material_record_option(&self, record: u32, value: f32) {
        self.render
            .borrow_mut()
            .stack
            .apply_material_record_option(record, value);
    }

    /// The render device (through the render side).
    pub fn device(&self) -> RefMut<'_, Device<B>> {
        RefMut::map(self.render.borrow_mut(), |s| &mut s.stack.shading.device)
    }

    /// How many of its things the engine holds, for the memory's record of a
    /// soak (P6.6).
    #[must_use]
    pub fn kept(&self) -> Kept {
        let render = self.render.borrow();
        let shading = &render.stack.shading;
        let (vertex, index) = shading.numbered_buffers();
        Kept {
            instances: self.scene.borrow().instances().count(),
            numbered_buffers: vertex + index,
            animations: shading.animations.as_ref().map_or(0, |a| a.live()),
            sounds: usize::try_from(self.sound.client.alive()).unwrap_or(0),
            effects: self.effects.iter().count(),
        }
    }

    /// The scene engine.
    #[must_use]
    pub fn scene(&self) -> &SharedScene {
        &self.scene
    }

    /// The links between the scene engine and the render side.
    #[must_use]
    pub fn links(&self) -> &SharedLinks {
        &self.links
    }

    /// The data file system's host.
    #[must_use]
    pub fn data(&self) -> Option<&Host> {
        self.data.as_ref()
    }

    /// The UI manager (which holds the fonts).
    pub fn ui_mut(&mut self) -> Option<&mut Ui> {
        self.ui.as_mut()
    }

    /// `f` with the UI manager taken out of the engine for the call and the
    /// engine itself beside it: a game step that acts on the interface and
    /// on the engine's other parts (the effects host, which borrows the
    /// whole engine) at once, as the HUD's fire commands do inside the
    /// dispatch. The manager is put back when `f` returns; nothing the
    /// engine does in `f` can reach it. `None` without a manager.
    pub fn with_ui_taken<R>(&mut self, f: impl FnOnce(&mut Ui, &mut Self) -> R) -> Option<R> {
        let mut ui = self.ui.take()?;
        let r = f(&mut ui, self);
        self.ui = Some(ui);
        Some(r)
    }

    /// `f` on the UI manager beside `PrintScreen` on the render device
    /// ([`Device::screenshot`]): the oracle mode's dump walks the interface
    /// and takes its screenshot in the same step. Between frames the
    /// device's target still holds the scene the last frame presented.
    pub fn with_ui_and_screenshot<R>(
        &mut self,
        f: impl FnOnce(
            Option<&mut Ui>,
            &mut dyn FnMut(&str) -> Result<Vec<u8>, crate::render::ff::screenshot::ScreenshotError>,
        ) -> R,
    ) -> R {
        let render = Rc::clone(&self.render);
        let mut shot = |name: &str| render.borrow_mut().stack.shading.device.screenshot(name);
        f(self.ui.as_mut(), &mut shot)
    }

    /// `PrintScreen` on the render device, apart from the engine's other
    /// parts (it holds the device's shared handle): the oracle mode takes
    /// screenshots while the rest of the engine is lent elsewhere
    /// ([`Engine::with_ui_taken`]).
    pub fn screenshotter(
        &self,
    ) -> impl FnMut(&str) -> Result<Vec<u8>, crate::render::ff::screenshot::ScreenshotError> + use<B>
    {
        let render = Rc::clone(&self.render);
        move |name: &str| render.borrow_mut().stack.shading.device.screenshot(name)
    }

    /// The UI manager.
    #[must_use]
    pub fn ui(&self) -> Option<&Ui> {
        self.ui.as_ref()
    }

    /// The font system.
    #[must_use]
    pub fn fonts(&self) -> Option<&FontSystem> {
        self.ui.as_ref().and_then(|u| u.fonts.as_ref())
    }

    /// The mouse model.
    pub fn mouse_mut(&mut self) -> Option<&mut Mouse> {
        self.mouse.as_mut()
    }

    /// The control meshes the interface made through the engine so far.
    #[must_use]
    pub fn ui_meshes_made(&self) -> usize {
        self.ui_meshes.get()
    }

    /// How many of the interface's models were first asked for inside its
    /// draw, where none can load: each is there one frame late.
    #[must_use]
    pub fn late_models(&self) -> usize {
        self.late_models.borrow().asked
    }

    /// The `mouse.ini` cursors, to choose the one in use
    /// (`MouseSetCursor`).
    pub fn cursors_mut(&mut self) -> &mut Cursors {
        &mut self.cursors
    }

    /// Applies the Ui's queued `MouseSetCursor` calls to the cursors, in
    /// the order the controls and screens made them.
    pub fn apply_cursor_requests(&mut self) {
        apply_cursor_requests(self.ui.as_mut(), &mut self.cursors);
    }

    /// The `mouse.ini` cursors.
    #[must_use]
    pub fn cursors(&self) -> &Cursors {
        &self.cursors
    }

    /// The client's IME boxes and their focus manager.
    #[must_use]
    pub fn ime_boxes(&self) -> Option<&ImeBoxes> {
        self.ime.as_ref()
    }

    /// The window's IME for the boxes the interface registers
    /// (`IMEFocus`'s window): on Windows the game window's
    /// (`platform::ime::WindowIme`), which `engine::windows::create_engine`
    /// gives a window's engine.
    pub fn set_ime_context(&mut self, context: Box<dyn ImeContext>) {
        if let Some(ime) = &self.ime {
            ime.set_context(context);
        }
    }

    /// `IMEFocus::OnChar` (`GSendChar`): a unit of the IME's result string
    /// for the focused box, whose window then shows the box's text.
    pub fn ime_char(&mut self, unit: u16) -> bool {
        let taken = self.ime.as_ref().is_some_and(|ime| ime.on_char(unit));
        self.apply_ime_texts();
        taken
    }

    /// `IMEFocus::OnSetFocus` (`gained`) or `OnKillFocus`: the window's
    /// keyboard focus changed.
    pub fn ime_window_focus(&mut self, gained: bool) {
        if let Some(ime) = &self.ime {
            ime.on_window_focus(gained);
        }
        self.apply_ime_texts();
    }

    /// The texts the boxes handed their windows outside the windows' own
    /// calls, set into the windows (`FLImeInputBox::UpdatedText`, D553).
    pub fn apply_ime_texts(&mut self) {
        let (Some(ime), Some(ui)) = (self.ime.as_ref(), self.ui.as_mut()) else {
            return;
        };
        for (owner, text) in ime.take_owner_texts() {
            crate::ui::controls::rich_text_edit::set_ime_owner_text(ui, owner, &text);
        }
    }

    /// `FLAppearance`.
    #[must_use]
    pub fn appearance(&self) -> Option<&Appearance> {
        self.appearance.as_ref()
    }

    /// The audio device, when it started.
    #[cfg(windows)]
    #[must_use]
    pub fn audio_device(&self) -> Option<&crate::platform::audio::AudioDevice> {
        self.audio_device.as_ref()
    }

    /// The audio device, when it started, to take its failure reports.
    #[cfg(windows)]
    pub fn audio_device_mut(&mut self) -> Option<&mut crate::platform::audio::AudioDevice> {
        self.audio_device.as_mut()
    }

    /// The frames run so far.
    #[must_use]
    pub fn frames(&self) -> u64 {
        self.frames
    }

    fn open_archive(&self, path: &[u8]) -> Result<UtfFileSystem, EngineError> {
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| EngineError::Open(lossy(path)))?;
        UtfFileSystem::open(data, &FsDesc::read(path).with_implementation(b"UTF"))
            .map_err(|_| EngineError::Open(lossy(path)))
    }

    /// The libraries of one archive of the data, as the client loads an
    /// archetype's files: its `Texture library` into the texture library,
    /// its `Material library` into the material library (verified and
    /// resolved), its material animations and its `VMeshLibrary` into the
    /// shared registry. The groups are freed at the teardown, so an
    /// archive that is loaded again gives what it has: only its materials
    /// are verified and resolved once more (`ResolveMaterialEntry` on an
    /// entry the cache has) and its material animations read again, which
    /// another archive's unload takes out of the map by their names.
    ///
    /// # Errors
    ///
    /// The archive does not open.
    pub fn load_archive(&mut self, path: &[u8]) -> Result<ArchiveLoad, EngineError> {
        let mut fs = self.open_archive(path)?;
        let key = path.to_ascii_lowercase();
        let Some((load, animations)) = self.archives.get_mut(&key) else {
            let load = self.load_libraries(fs);
            let animations = self.loaded.borrow().animations.last().copied();
            let animations = animations.filter(|_| load.animations);
            self.archives.insert(key, (load, animations));
            return Ok(load);
        };
        let load = *load;
        let mut side = self.render.borrow_mut();
        let stack = &mut side.stack;
        if let (Some(library), Some(old)) = (stack.shading.animations.as_mut(), *animations) {
            let mut loaded = self.loaded.borrow_mut();
            loaded.animations.retain(|g| *g != old);
            library.unload_group(old);
            *animations = library.load_group(&mut fs);
            loaded.animations.extend(*animations);
        }
        apply_materials(stack, load.materials);
        Ok(load)
    }

    /// [`Engine::load_archive`] over an open archive.
    fn load_libraries(&mut self, fs: UtfFileSystem) -> ArchiveLoad {
        load_libraries(
            &self.render,
            &self.registry,
            &mut self.loaded.borrow_mut(),
            fs,
        )
    }

    /// A model through the scene engine: the archive's libraries (its entry
    /// of the material cache, `ResolveMaterialEntry`, which the model holds:
    /// a name another loaded file has too keeps that one's material until
    /// both have gone), its archetype (a compound's parts each offered to
    /// the render manager and the `VMeshWire` component) and an instance
    /// tree at the origin.
    ///
    /// # Errors
    ///
    /// The archive does not open, or the scene engine makes no archetype
    /// or instance from it.
    pub fn create_model(&mut self, path: &[u8]) -> Result<ModelId, EngineError> {
        let fs = self.open_archive(path)?;
        let entry = self.instances().resolve_material_entry(path, true);
        let made = self.create_model_in(path, fs);
        match (&made, entry) {
            (Ok(id), Some(entry)) => {
                if let Some(m) = self.models.get_mut(id.0) {
                    m.materials.push(entry);
                }
            }
            (Err(_), Some(entry)) => {
                self.instances().release_material_entry(entry);
            }
            (_, None) => {}
        }
        made
    }

    /// [`Engine::create_model`] from an archive's bytes instead of a file
    /// of the data (a model made by a tool or a test); `path` names it.
    ///
    /// # Errors
    ///
    /// The bytes are not an archive, or the scene engine makes no
    /// archetype or instance from it.
    pub fn create_model_from_bytes(
        &mut self,
        path: &[u8],
        bytes: Arc<[u8]>,
    ) -> Result<ModelId, EngineError> {
        let open = |bytes: Arc<[u8]>| {
            UtfFileSystem::from_bytes(bytes, path).map_err(|_| EngineError::Open(lossy(path)))
        };
        let fs = open(Arc::clone(&bytes))?;
        self.load_libraries(fs);
        let fs = open(bytes)?;
        self.create_model_in(path, fs)
    }

    fn create_model_in(
        &mut self,
        path: &[u8],
        mut fs: UtfFileSystem,
    ) -> Result<ModelId, EngineError> {
        // Named by the whole relative path, as the client's mesh loader
        // names its archetypes: the shipped data has models of one file
        // name in several folders.
        let name = path.to_vec();
        let archetype = self
            .scene
            .borrow_mut()
            .create_archetype_handle(&name, Some(&mut fs))
            .map_err(|e| EngineError::Scene(format!("{}: {e}", lossy(path))))?
            .ok_or_else(|| EngineError::Scene(lossy(path)))?;
        self.links.borrow_mut().take_made();
        let root = self.scene.borrow_mut().create_instance(archetype);
        self.links.borrow_mut().take_made();
        apply_extents(&self.scene, &self.links);
        let Some(root) = root else {
            self.scene.borrow_mut().release_handle(archetype);
            return Err(EngineError::Scene(lossy(path)));
        };
        let id = self.models.push(Model {
            root,
            archetype,
            hidden: false,
            lighting: None,
            pass: None,
            materials: Vec::new(),
            extra: None,
            draw_flags: 0,
            lod_bind: None,
            marker: None,
        });
        Ok(ModelId(id))
    }

    /// [`Engine::create_model`] after the archetype's extra material files
    /// (its `material_library` lines, at most five, as
    /// `MiscUtilLoadEngineInstance` takes them) are resolved into the
    /// material cache (`ResolveMaterialEntry` with the textures applied),
    /// so the model's face groups find their materials when its meshes
    /// load. The entries are kept with the model and released with it; on
    /// a failed load they are released at once.
    pub fn create_model_with_materials(
        &mut self,
        path: &[u8],
        materials: &[Vec<u8>],
    ) -> Result<ModelId, EngineError> {
        const MAX_EXTRA_MATERIALS: usize = 5;
        let entries: Vec<MaterialEntry> = {
            let mut instances = self.instances();
            materials
                .iter()
                .take(MAX_EXTRA_MATERIALS)
                .filter_map(|m| instances.resolve_material_entry(m, true))
                .collect()
        };
        match self.create_model(path) {
            Ok(id) => {
                if let Some(m) = self.models.get_mut(id.0) {
                    m.materials.extend(entries);
                }
                Ok(id)
            }
            Err(e) => {
                let mut instances = self.instances();
                for entry in entries {
                    instances.release_material_entry(entry);
                }
                Err(e)
            }
        }
    }

    /// Places a model's root instance: `SetInstanceMatrix`, then
    /// `UpdateInstance`, so its parts' world transforms follow the root
    /// (without the update they keep the pose they were made with).
    pub fn set_model_transform(&mut self, model: ModelId, transform: &Transform) {
        if let Some(m) = self.models.get(model.0) {
            let mut scene = self.scene.borrow_mut();
            scene.set_instance_matrix(Some(m.root), transform);
            scene.update_instance(Some(m.root), 0);
        }
    }

    /// `SetJointParams(instance, 0, params)` on each instance below the
    /// model's root in the tree's depth-first order (`GetRelatedInstance`
    /// with flags 0), each joint's own parameters (`GetJointParams` with
    /// index 0; none for a fixed joint); the walk stops at the shorter of
    /// the tree and the list. The parts' world transforms follow at the
    /// model's next [`Self::set_model_transform`].
    pub fn set_model_joint_params(&mut self, model: ModelId, params: &[Vec<f32>]) {
        let Some(m) = self.models.get(model.0) else {
            return;
        };
        let root = Some(m.root);
        let mut scene = self.scene.borrow_mut();
        let mut cursor = scene.related_instance(root, 0, None);
        for values in params {
            let Some(node) = cursor else {
                break;
            };
            if !values.is_empty() {
                scene.set_joint_params(Some(node), 0, values);
            }
            cursor = scene.related_instance(root, 0, Some(node));
        }
    }

    /// `SetJointParams(part, 0, params)` on each part of the model named by
    /// its CRC; a name the model has no part of is passed over. The parts'
    /// world transforms follow at the model's next
    /// [`Self::set_model_transform`].
    pub fn set_model_part_joints(&mut self, model: ModelId, parts: &[(u32, Vec<f32>)]) {
        let Some(m) = self.models.get(model.0) else {
            return;
        };
        let root = Some(m.root);
        let mut scene = self.scene.borrow_mut();
        let mut cursor = scene.related_instance(root, 0, None);
        while let Some(node) = cursor {
            let (_, name) = scene.instance_name(Some(node));
            if let Some((_, params)) = parts.iter().find(|(part, _)| *part == name) {
                scene.set_joint_params(Some(node), 0, params);
            }
            cursor = scene.related_instance(root, 0, Some(node));
        }
    }

    /// The world transform of the model's part of the CRC `part`; `None`
    /// without the model or the part.
    #[must_use]
    pub fn model_part_transform(&self, model: ModelId, part: u32) -> Option<Transform> {
        let root = Some(self.models.get(model.0)?.root);
        let scene = self.scene.borrow();
        let mut cursor = scene.related_instance(root, 0, None);
        while let Some(node) = cursor {
            if scene.instance_name(Some(node)).1 == part {
                return Some(scene.instance_transform(Some(node)));
            }
            cursor = scene.related_instance(root, 0, Some(node));
        }
        None
    }

    /// `FindHardpoint_PS(model's root, name)`: the hardpoint on the model's
    /// root instance or the first of its descendants (depth first) that
    /// has it, in the root's space; `None` without it (or without the
    /// hardpoints component).
    #[must_use]
    pub fn model_hardpoint_ps(&self, model: ModelId, name: &[u8]) -> Option<Transform> {
        use neuron_core::math::{Vector, mul_transform, transpose_transform};
        let root = self.models.get(model.0)?.root;
        let crc = neuron_core::hash::name_crc32(name);
        let scene = self.scene.borrow();
        let hardpoints = scene.component::<Hardpoints>()?;
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            if let Some(arch) = scene.instance_archetype(i)
                && let Some(data) = hardpoints.get(arch, crc)
            {
                let local = Transform::new(data.orientation(), data.position());
                if i == root {
                    return Some(local);
                }
                let world = mul_transform(&scene.instance_transform(Some(i)), &local);
                let space = scene.instance_transform(Some(root));
                let rotated = transpose_transform(&space.rotation, space.translation);
                let inverse = Transform::new(
                    space.rotation.transpose(),
                    Vector::new(-rotated.x, -rotated.y, -rotated.z),
                );
                return Some(mul_transform(&inverse, &world));
            }
            let mut children = Vec::new();
            let mut cursor = None;
            while let Some(c) = scene.related_instance(Some(i), 1, cursor) {
                children.push(c);
                cursor = Some(c);
            }
            stack.extend(children.into_iter().rev());
        }
        None
    }

    /// `PhySys_SplitInstance`'s engine half for a client model
    /// (`DetachInstance`): the part of `model`'s instance tree named by the
    /// CRC `part` (the first in the tree's depth-first order, not the root)
    /// leaves its parent's joint and becomes a model of its own, with its
    /// subtree. The new model holds its own references to the archetype and
    /// the material files, so it outlives the model it left. `None` when
    /// the model is gone or has no such part.
    pub fn detach_model_part(&mut self, model: ModelId, part: u32) -> Option<ModelId> {
        let (root, archetype, materials) = {
            let m = self.models.get(model.0)?;
            (m.root, m.archetype, m.materials.clone())
        };
        let found = {
            let scene = self.scene.borrow();
            let mut stack = vec![root];
            let mut found = None;
            while let Some(i) = stack.pop() {
                if i != root && scene.instance_name(Some(i)).1 == part {
                    found = Some(i);
                    break;
                }
                let mut children = Vec::new();
                let mut cursor = None;
                while let Some(c) = scene.related_instance(Some(i), 1, cursor) {
                    children.push(c);
                    cursor = Some(c);
                }
                stack.extend(children.into_iter().rev());
            }
            found
        }?;
        {
            let mut scene = self.scene.borrow_mut();
            scene.destroy_joint(Some(found));
            scene.add_ref_handle(archetype);
        }
        for &entry in &materials {
            self.add_material_entry_ref(entry);
        }
        let id = self.models.push(Model {
            root: found,
            archetype,
            hidden: false,
            lighting: None,
            pass: None,
            materials,
            extra: None,
            draw_flags: 0,
            lod_bind: None,
            marker: None,
        });
        Some(ModelId(id))
    }

    /// `EquippedObjSubmitDraw`'s cloak (`CloakPercent` above 0): the
    /// opacity's bits stored as the instance value of the model's root
    /// (`SetAppearanceInstanceValue(get_index, 1 - CloakPercent)`), which
    /// the Veilborn and cloak materials read, and with `cloak_material`
    /// the appearance's override 3 (`CloakMaterial`) replacing every face
    /// group's material in the model's draw. `None` removes the value
    /// (`RemoveAppearanceInstanceValue`) and the override.
    pub fn set_model_cloak(&mut self, model: ModelId, opacity: Option<f32>, cloak_material: bool) {
        let cloak = self
            .appearance
            .as_ref()
            .and_then(|a| a.override_material(3).ok());
        let Some(m) = self.models.get_mut(model.0) else {
            return;
        };
        let id = m.root.index().cast_signed();
        m.extra = opacity.and(cloak).filter(|_| cloak_material);
        let mut side = self.render.borrow_mut();
        let values = &mut side.stack.shading.values;
        match opacity {
            Some(o) => {
                values.set(
                    id,
                    crate::render::material::surface::InstanceValue::Word(o.to_bits()),
                );
            }
            None => {
                values.remove(id);
            }
        }
    }

    /// `GameobjSubmitDraw`'s flags for the model's `RenderInstance`
    /// (`DRAW_PICK_SWITCH` picks each level by its switch distances;
    /// `DRAW_KEEP_CURRENT` draws the level bound last), after the binding
    /// `bind`. The binding is made at the draw: the bound level is the mesh
    /// archetype's, which other models share, and their draws change it.
    pub fn set_model_draw(&mut self, model: ModelId, flags: u32, bind: Option<LodBind>) {
        if let Some(m) = self.models.get_mut(model.0) {
            m.draw_flags = flags;
            m.lod_bind = bind;
        }
    }

    /// `FClientSolarGameobj::Slot188`'s waypoint branch: with `Some` the
    /// model is drawn as the marker ([`ModelMarker`]) in place of its own
    /// draw, at its place in its pass; `None` draws it as itself.
    pub fn set_model_marker(&mut self, model: ModelId, marker: Option<ModelMarker>) {
        if let Some(m) = self.models.get_mut(model.0) {
            m.marker = marker;
        }
    }

    /// `GameobjSubmitDraw`'s environment map (perf slot 0 above 0, the
    /// near band, no override from the cloak): with `Some(name)` and the
    /// appearance's override 4 (`EnvMapMaterial`), the name stored as the
    /// model root's instance value (`SetAppearanceInstanceValue(get_index,
    /// name)`), which the material reads, and the override replacing every
    /// face group's material in the model's draw. `None` draws the model
    /// without it, leaving the value as the reference leaves it. A model
    /// whose draw the cloak overrides keeps the cloak's.
    pub fn set_model_envmap(&mut self, model: ModelId, name: Option<&[u8]>) {
        let envmap = self
            .appearance
            .as_ref()
            .and_then(|a| a.override_material(4).ok());
        let Some(m) = self.models.get_mut(model.0) else {
            return;
        };
        match (name, envmap) {
            (Some(name), Some(envmap)) if m.extra.is_none() || m.extra == Some(envmap) => {
                m.extra = Some(envmap);
                let id = m.root.index().cast_signed();
                let mut side = self.render.borrow_mut();
                side.stack.shading.values.set(
                    id,
                    crate::render::material::surface::InstanceValue::Name(name.to_vec()),
                );
            }
            _ => {
                if envmap.is_some() && m.extra == envmap {
                    m.extra = None;
                }
            }
        }
    }

    /// `RenderMgrApplyGamma` with `G_RenderGamma` = `gamma` (the
    /// `gamma_ramp` option's `ApplyGammaRampOption`): the enable bit from
    /// the mode's full screen, then `SetGammaFunction(7, gamma, 0, 1, 0)`.
    pub fn apply_gamma(&mut self, gamma: f32) {
        self.gamma = gamma;
        let fullscreen = self.mode().fullscreen;
        let mut side = self.render.borrow_mut();
        apply_gamma(&mut side.stack.shading.device, fullscreen, gamma);
    }

    /// The scene instance at a model's root.
    #[must_use]
    pub fn model_root(&self, model: ModelId) -> Option<InstanceId> {
        self.models.get(model.0).map(|m| m.root)
    }

    /// Draws `model` as the backdrop (`DrawBackdrop`) or the star sphere
    /// (`DrawStarsphere`) of each frame instead of with the models; `None`
    /// clears the slot. A star sphere set here replaces every layer
    /// [`Engine::set_starspheres`] set.
    pub fn set_backdrop(&mut self, model: Option<ModelId>, starsphere: bool) {
        if starsphere {
            self.starspheres = model.into_iter().collect();
        } else {
            self.backdrop = model;
        }
    }

    /// The star sphere's layers, each drawn with `DrawStarsphere` in this
    /// order after the backdrop and before the models (`StarSphereRender`
    /// draws up to three).
    pub fn set_starspheres(&mut self, models: &[ModelId]) {
        self.starspheres = models.to_vec();
    }

    /// The pass the frame draws `model` in and its sort key (its squared
    /// distance; each pass is drawn far to near); `None` draws it after the
    /// passes, in model order.
    pub fn set_model_pass(&mut self, model: ModelId, pass: Option<(ModelPass, f32)>) {
        if let Some(m) = self.models.get_mut(model.0) {
            m.pass = pass;
        }
    }

    /// The passes' far planes; `None` draws them through the frame's
    /// camera as it is.
    pub fn set_scene_planes(&mut self, planes: Option<ScenePlanes>) {
        self.scene_planes = planes;
    }

    /// The lights the frame draws `model` with: before its draw the
    /// registered list is cleared, the `AMBIENT` state set and each light
    /// set on the pipeline and linked (`StarSysApplyObjectLighting`'s
    /// `EngineLightSetAmbientRgbBytes` and `EngineLightApplyList`); `None`
    /// draws it with the state the models before it left.
    pub fn set_model_lighting(&mut self, model: ModelId, lighting: Option<light::ModelLighting>) {
        if let Some(m) = self.models.get_mut(model.0) {
            m.lighting = lighting;
        }
    }

    /// The room for the frames that follow (`RoomControlDraw`'s opaque
    /// pass), replacing the one before; a scene without objects draws
    /// nothing. The frame draws the objects after the models and before the
    /// deformables: the pass's states and the room's fog first, then each
    /// object by its signed layer (the list's order within a layer) with
    /// its fog enable and its lights as a model's; then the states again,
    /// `LoadFlashlightTextures` ([`EngineInstances::load_flashlight_textures`]).
    pub fn load_flashlight_textures(&mut self) {
        self.instances().load_flashlight_textures();
    }

    /// `ReleaseFlashlightTextures` ([`EngineInstances::release_flashlight_textures`]).
    pub fn release_flashlight_textures(&mut self) {
        self.instances().release_flashlight_textures();
    }

    /// a white ambient and no lights.
    pub fn set_room_scene(&mut self, scene: RoomScene) {
        *self.room_scene.borrow_mut() = scene;
    }

    /// The effects `RoomControlDraw`'s effects pass draws, in its order: the
    /// current room's objects' (the player's ship's engine flames), then its
    /// playing scenes' particle systems (`FGfScriptManager::DrawEffects`).
    /// Of the effects [`Engine::create_effect_crc`] made the frame draws
    /// these alone, each while its bounding sphere touches the camera's view
    /// (`FLightsCameraParticles::Draw`). They stay for the next frames until
    /// they are replaced.
    pub fn set_room_effects(&mut self, effects: Vec<EffectId>) {
        self.room_effects = effects;
    }

    /// The mesh parts `ComputeLodPick` walks for a model: each part's name
    /// (`FindArchetypeChild`; "Root" for a model of one part), its render
    /// archetype handle and its level count (`GetArchetypeLodCount`, 0
    /// without levels). A compound's children in part order
    /// (`EnumerateArchetypeChildren`).
    #[must_use]
    pub fn model_lod_parts(&self, model: ModelId) -> Vec<(Vec<u8>, i32, i32)> {
        let Some(m) = self.models.get(model.0) else {
            return Vec::new();
        };
        self.archetype_lod_parts(m.archetype)
    }

    /// [`Engine::model_lod_parts`] of an archetype.
    #[must_use]
    pub fn archetype_lod_parts(
        &self,
        archetype: neuron_core::scene::ArchetypeId,
    ) -> Vec<(Vec<u8>, i32, i32)> {
        instances::archetype_lod_parts(&self.scene, &self.render, archetype)
    }

    /// The part cache's records of a model (`PartCacheBuild`'s walk with
    /// `PartCacheBuildFromWire`): the root, then every instance of its
    /// subtree in depth-first order, each with its part's name CRC, its
    /// parent's record and, when its archetype has a wireframe whose mesh
    /// is known, the wireframe's vertices welded in first-use order and put
    /// in the root's space, and its line-list indices into them. A part
    /// without a wireframe has no lines (the mesh path,
    /// `PartCacheBuildFromMesh`, is the characters' and not made).
    #[must_use]
    pub fn model_wire_parts(&self, model: ModelId) -> Vec<WirePart> {
        let Some(root) = self.model_root(model) else {
            return Vec::new();
        };
        let scene = self.scene.borrow();
        let root_xform = scene.instance_transform(Some(root));
        let mut instances = vec![(root, None)];
        let mut cursor = None;
        while let Some(i) = scene.related_instance(Some(root), 0, cursor) {
            cursor = Some(i);
            let parent = scene
                .instance_parent(Some(i))
                .and_then(|p| instances.iter().position(|(q, _)| *q == p));
            instances.push((i, parent));
        }
        let side = self.render.borrow();
        let registry = self.registry.borrow();
        instances
            .into_iter()
            .map(|(instance, parent)| {
                let name_crc = scene.instance_name(Some(instance)).1;
                let mut part = WirePart {
                    name_crc,
                    parent,
                    vertices: Vec::new(),
                    indices: Vec::new(),
                };
                let handle = scene
                    .instance_archetype(instance)
                    .and_then(|a| i32::try_from(a.index()).ok());
                let wire = handle.and_then(|h| side.stack.wires.wire(h).cloned());
                let positions = wire.as_ref().and_then(|w| {
                    let id = registry.find(w.mesh_crc)?;
                    registry.entry(id)?.data.positions().ok().flatten()
                });
                if let (Some(wire), Some(positions)) = (wire, positions) {
                    let xform = scene.instance_transform(Some(instance));
                    let mut remap = std::collections::BTreeMap::new();
                    for &raw in &wire.indices {
                        let next = u16::try_from(part.vertices.len()).unwrap_or(u16::MAX);
                        let mapped = *remap.entry(raw).or_insert_with(|| {
                            let at = usize::from(wire.index_bias.wrapping_add(raw));
                            let p = positions.get(at).copied().unwrap_or([0.0; 3]);
                            let world = neuron_core::math::transform_xform(
                                &xform,
                                neuron_core::math::Vector::new(p[0], p[1], p[2]),
                            );
                            part.vertices
                                .push(neuron_core::math::inverse_transform(&root_xform, world));
                            next
                        });
                        part.indices.push(mapped);
                    }
                }
                part
            })
            .collect()
    }

    /// `GetArchetypeLodRange(mesh, level)`: the level's near and far
    /// distances, `None` for a mesh or a level that is not there.
    #[must_use]
    pub fn archetype_lod_range(&self, handle: i32, level: i32) -> Option<(f32, f32)> {
        let side = self.render.borrow();
        side.manager.archetype_lod_range(handle, level).ok()
    }

    /// `SetArchetypeLodRange(mesh, level, near, far)` and
    /// `SetArchetypeRootLodSelection(mesh, -1, flags)` on a render archetype.
    pub fn set_archetype_lod_range(
        &mut self,
        handle: i32,
        level: i32,
        near: f32,
        far: f32,
        flags: u32,
    ) {
        let mut side = self.render.borrow_mut();
        side.manager
            .set_archetype_lod_range(handle, level, near, far);
        side.manager.set_archetype_root_selection(handle, flags);
    }

    /// `SolarSpheresApplyDetail`'s calls on a planet's sphere: the largest
    /// tessellation level and the distance scale of its levels. Nothing for
    /// a model whose root is no sphere, or whose archetype has no level
    /// picked (`IEngine::QueryInstance` fails).
    pub fn set_model_sphere_detail(&mut self, model: ModelId, max_level: i32, lod_scale: f32) {
        let Some(root) = self.model_root(model) else {
            return;
        };
        let instance = root.index() as usize;
        let mut side = self.render.borrow_mut();
        let RenderSide { stack, manager, .. } = &mut *side;
        let picked = manager.instance_current_lod(stack, instance);
        if picked.is_err() || picked == manager.instance_lod_count(stack, instance) {
            return;
        }
        if let Some(sphere) = manager.find_sphere_instance(instance) {
            sphere.set_max_level(max_level);
            sphere.set_lod_scale(lod_scale);
        }
    }

    /// `CliAsteroidMergeCubeMesh`: every rock's model is made (with its
    /// material files) and kept hidden; face group 0 of its first part
    /// gives the material (the first rock with one) and the primitive type
    /// (the last rock's), its archetype's level is set to `lod` clamped to
    /// its levels (the clamp carried to the next rock), and its vertices
    /// in [`field_mesh::FIELD_FVF`] and its indices are copied, turned and
    /// moved ([`field_mesh::place_rock`]) and merged in order. `None`
    /// without any rock's mesh.
    pub fn create_field_mesh(
        &mut self,
        rocks: &[field_mesh::FieldMeshRock],
        lod: i32,
    ) -> Option<field_mesh::FieldMeshId> {
        let mut lod = lod;
        let mut material = None;
        let mut primitive = 0;
        let mut chunks = Vec::new();
        let mut models = Vec::new();
        for rock in rocks {
            let Ok(model) = self.create_model_with_materials(&rock.path, &rock.materials) else {
                continue;
            };
            self.set_model_visible(model, false);
            models.push(model);
            let Some(&(_, handle, _)) = self.model_lod_parts(model).first() else {
                continue;
            };
            let mut side = self.render.borrow_mut();
            let side = &mut *side;
            let Ok(face) = side.manager.directory().archetype_face(handle) else {
                continue;
            };
            let _ = face.open_face_group(0, 1);
            if material.is_none() {
                material = face.face_group_material(&mut side.stack).ok().flatten();
            }
            if let Ok(p) = face.primitive_type() {
                primitive = p;
            }
            let _ = face.close_face_group();
            let count = side.manager.archetype_lod_count(handle).unwrap_or(0);
            if lod + 1 > count {
                lod = count - 1;
            }
            if lod < 0 {
                lod = 0;
            }
            side.manager.set_archetype_lod(handle, lod);
            let vertex_count = face.vertex_count().max(0).cast_unsigned();
            let mut bytes = vec![0u8; vertex_count as usize * field_mesh::FIELD_STRIDE];
            face.copy_vertex_data(
                &mut side.stack,
                &mut bytes,
                field_mesh::FIELD_FVF,
                0,
                vertex_count,
            );
            let indices = face
                .total_index_count()
                .and_then(|n| face.copy_indices(n))
                .unwrap_or_default();
            field_mesh::place_rock(&mut bytes, &rock.orient, rock.offset);
            chunks.push((bytes, vertex_count, indices));
        }
        if chunks.is_empty() {
            for model in models {
                self.destroy_model(model);
            }
            return None;
        }
        let (vertices, vertex_count, indices) = field_mesh::merge(chunks);
        let mesh = field_mesh::FieldMesh {
            vertices,
            vertex_count,
            indices,
            material,
            primitive,
            models,
        };
        let slot = self.field_meshes.iter().position(Option::is_none);
        let index = match slot {
            Some(i) => {
                self.field_meshes[i] = Some(mesh);
                i
            }
            None => {
                self.field_meshes.push(Some(mesh));
                self.field_meshes.len() - 1
            }
        };
        Some(field_mesh::FieldMeshId(index))
    }

    /// A field mesh ([`Engine::create_field_mesh`]).
    #[must_use]
    pub fn field_mesh(&self, id: field_mesh::FieldMeshId) -> Option<&field_mesh::FieldMesh> {
        self.field_meshes.get(id.0).and_then(Option::as_ref)
    }

    /// Releases a field mesh: its material reference and its rocks' models.
    pub fn destroy_field_mesh(&mut self, id: field_mesh::FieldMeshId) {
        let Some(mesh) = self.field_meshes.get_mut(id.0).and_then(Option::take) else {
            return;
        };
        if let Some(material) = mesh.material {
            let mut side = self.render.borrow_mut();
            crate::render::mesh::MeshServices::release_material(&mut side.stack, material);
        }
        for model in mesh.models {
            self.destroy_model(model);
        }
    }

    /// Whether the frame draws `model` (a hidden model keeps its instance
    /// tree and its place).
    pub fn set_model_visible(&mut self, model: ModelId, visible: bool) {
        if let Some(m) = self.models.get_mut(model.0) {
            m.hidden = !visible;
        }
    }

    /// `SetInstanceUserData(root, floats)`: the five floats the model's
    /// materials read from its root (`ExclusionZoneMaterial`'s colour and
    /// opacity).
    pub fn set_model_user_floats(&mut self, model: ModelId, floats: [f32; 5]) {
        let Some(root) = self.model_root(model) else {
            return;
        };
        self.render
            .borrow()
            .stack
            .user_floats
            .borrow_mut()
            .entry(root.index() as usize)
            .or_default()
            .set(floats);
    }

    /// `GetInstanceExtent(root, 0)`: the radius and centre of the sphere
    /// around the model's instance tree; -1 and the origin for a model
    /// that is gone.
    pub fn model_extent(&mut self, model: ModelId) -> (f32, neuron_core::math::Vector) {
        let root = self.model_root(model);
        self.scene.borrow_mut().instance_extent(root, 0)
    }

    /// Destroys a model: its instance tree and its archetype reference.
    pub fn destroy_model(&mut self, model: ModelId) {
        let Some(m) = self.models.take(model.0) else {
            return;
        };
        if self.backdrop == Some(model) {
            self.backdrop = None;
        }
        self.starspheres.retain(|&m| m != model);
        {
            let mut scene = self.scene.borrow_mut();
            scene.destroy_instance(m.root);
            scene.release_handle(m.archetype);
        }
        // The appearance's `DestroyInstance` face: the root's instance value
        // goes with it.
        self.render
            .borrow_mut()
            .stack
            .shading
            .values
            .remove(m.root.index().cast_signed());
        self.render
            .borrow()
            .stack
            .user_floats
            .borrow_mut()
            .remove(&(m.root.index() as usize));
        let mut instances = self.instances();
        for entry in m.materials {
            instances.release_material_entry(entry);
        }
    }

    /// The node and effect libraries of a `.ale` file of the data, into
    /// the particle system: the names of the effects it holds.
    ///
    /// # Errors
    ///
    /// The file cannot be read or is not an effect archive.
    pub fn load_effects(&mut self, path: &[u8]) -> Result<Vec<Vec<u8>>, EngineError> {
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| EngineError::Open(lossy(path)))?;
        let file = data
            .read_file(path)
            .map_err(|_| EngineError::Open(lossy(path)))?;
        let ale = AleFile::parse(file.data)
            .map_err(|e| EngineError::Effect(format!("{}: {e}", lossy(path))))?;
        let names = ale
            .effects
            .effects()
            .iter()
            .map(|e| e.name.clone())
            .collect();
        self.particles.load(&ale);
        Ok(names)
    }

    /// An effect of the effect library by name, under a folder node of
    /// its own (`CreateEffect`).
    ///
    /// # Errors
    ///
    /// The library has no such effect, or one of its nodes is missing.
    pub fn create_effect(&mut self, name: &[u8]) -> Result<EffectId, EngineError> {
        let hash = fx::name_hash(name);
        let mut side = self.render.borrow_mut();
        let mut services = EffectServices {
            stack: &mut side.stack,
            manager: None,
            scene: &self.scene,
            data: self.data.as_ref(),
            meshes: Some(&mut self.fx_meshes),
        };
        let parent = self.particles.create_node(NodeClass::Node);
        match self.particles.create_effect(parent, hash, &mut services) {
            Ok(effect) => {
                let live = LiveEffect::new(parent, effect, FxOwner::Engine);
                Ok(EffectId(self.effects.push(live)))
            }
            Err(e) => {
                self.particles.release(parent, &mut services);
                Err(EngineError::Effect(format!("{}: {e:?}", lossy(name))))
            }
        }
    }

    /// Places an effect (transform slot 0 of its folder).
    pub fn set_effect_transform(&mut self, effect: EffectId, transform: &[f32; 12]) {
        self.set_effect_transform_slot(effect, 0, transform);
    }

    /// An effect of the loaded libraries by its key (a visual effect's
    /// `effect_crc`), under a folder node of its own, which the frame
    /// draws while [`Engine::set_room_effects`] lists it and
    /// [`Engine::tick_effect`] steps (`ParticleEffectCreateParticleFx`
    /// for a scene script's particle system, `FSceneScriptPsys::Start`). The
    /// visual effect's libraries are the caller's ([`Engine::vis_add_ref`]).
    ///
    /// # Errors
    ///
    /// The libraries have no such effect, or one of its nodes is missing.
    pub fn create_effect_crc(&mut self, effect_crc: u32) -> Result<EffectId, EngineError> {
        let mut side = self.render.borrow_mut();
        let mut services = EffectServices {
            stack: &mut side.stack,
            manager: None,
            scene: &self.scene,
            data: self.data.as_ref(),
            meshes: Some(&mut self.fx_meshes),
        };
        let parent = self.particles.create_node(NodeClass::Node);
        match self
            .particles
            .create_effect(parent, effect_crc, &mut services)
        {
            Ok(effect) => {
                let live = LiveEffect::new(parent, effect, FxOwner::Script);
                Ok(EffectId(self.effects.push(live)))
            }
            Err(e) => {
                self.particles.release(parent, &mut services);
                Err(EngineError::Effect(format!("{effect_crc:#x}: {e:?}")))
            }
        }
    }

    /// Places an effect through one of its folder's transform slots
    /// (`IFxEffect::Slot3(slot, transform)`).
    pub fn set_effect_transform_slot(
        &mut self,
        effect: EffectId,
        slot: u32,
        transform: &[f32; 12],
    ) {
        if let Some(live) = self.effects.get(effect.0) {
            live.effect
                .set_transform(&mut self.particles, slot, transform);
        }
    }

    /// A script particle system's step (`FSceneScriptPsys::Tick`'s
    /// `Slot7(dt)` then `Slot8(dt)`): the effect composed, then updated by
    /// `dt`, at the transform its last placing gave. The script ticks it
    /// at each of its entity updates, sub-steps and the closing zero step
    /// included, so the frame does not.
    pub fn tick_effect(&mut self, effect: EffectId, dt: f32) {
        let Some(live) = self.effects.get_mut(effect.0) else {
            return;
        };
        let mut side = self.render.borrow_mut();
        let mut services = EffectServices {
            stack: &mut side.stack,
            manager: None,
            scene: &self.scene,
            data: self.data.as_ref(),
            meshes: Some(&mut self.fx_meshes),
        };
        live.effect.compose(&mut self.particles, &mut services);
        live.effect.update(&mut self.particles, dt, &mut services);
    }

    /// `IFxEffect::Slot13(flags)` on an effect: its live nodes of the named
    /// families submitted (1 stops its emitters).
    pub fn dispatch_effect(&mut self, effect: EffectId, flags: u32) {
        let Some(live) = self.effects.get_mut(effect.0) else {
            return;
        };
        let mut side = self.render.borrow_mut();
        let mut services = EffectServices {
            stack: &mut side.stack,
            manager: None,
            scene: &self.scene,
            data: self.data.as_ref(),
            meshes: Some(&mut self.fx_meshes),
        };
        live.effect
            .dispatch(&mut self.particles, flags, &mut services);
    }

    /// `IFxEffect::Slot11(flags)`: whether the effect has finished (true for
    /// one that is gone).
    #[must_use]
    pub fn effect_finished(&self, effect: EffectId, flags: u32) -> bool {
        match self.effects.get(effect.0) {
            Some(live) => live.effect.finished(&self.particles, flags),
            None => true,
        }
    }

    /// An effect's outer time (`IFxEffect::Slot6`, a script particle
    /// system's `sparam`).
    pub fn set_effect_outer_time(&mut self, effect: EffectId, value: f32) {
        if let Some(live) = self.effects.get_mut(effect.0) {
            live.effect.set_outer_time(&mut self.particles, value);
        }
    }

    /// The effect, for its `IFxEffect` calls.
    #[must_use]
    pub fn effect(&self, effect: EffectId) -> Option<&Effect> {
        self.effects.get(effect.0).map(|l| &l.effect)
    }

    /// Stops and releases an effect and its folder, as the client's
    /// `ParticleEffectCleanupParticleFx` does: `Slot13(7)` (its live roots
    /// submitted, its records released), the effect's `Release`, then the
    /// folder detached and released.
    pub fn destroy_effect(&mut self, effect: EffectId) {
        let Some(live) = self.effects.take(effect.0) else {
            return;
        };
        {
            let mut side = self.render.borrow_mut();
            let mut services = EffectServices {
                stack: &mut side.stack,
                manager: None,
                scene: &self.scene,
                data: self.data.as_ref(),
                meshes: Some(&mut self.fx_meshes),
            };
            cleanup_effect(&mut self.particles, live, &mut services);
        }
        self.settle_fx_meshes();
    }

    /// How many times an effect was composed, updated or drawn a second
    /// time in one frame since the engine started: zero while every effect
    /// has one owner.
    #[must_use]
    pub fn fx_double_calls(&self) -> usize {
        self.fx_double_calls
    }

    /// The meshes of the client's mesh factory still held by the effects'
    /// mesh appearances, and how many of them have an engine instance.
    #[must_use]
    pub fn fx_mesh_count(&self) -> (usize, usize) {
        (self.fx_meshes.live(), self.fx_meshes.instanced())
    }

    /// What the mesh factory left for after the particle walk (D493): the
    /// instances of released meshes destroyed, then the new meshes'
    /// archetypes loaded (`Archetype::Load`: the archive's libraries the
    /// first time, the archetype found or made) and instances made, placed
    /// and posed.
    fn settle_fx_meshes(&mut self) {
        for instance in self.fx_meshes.take_doomed() {
            self.scene.borrow_mut().destroy_instance(instance);
        }
        for (mesh, path) in self.fx_meshes.take_pending() {
            let instance = self.load_fx_mesh(&path);
            self.fx_meshes.bind(mesh, instance, &self.scene);
        }
    }

    /// `Archetype::Load(path)` and `ClientMeshHolderBindInstance` for a
    /// mesh of the mesh factory: the instance, whose archetype it holds.
    fn load_fx_mesh(&mut self, path: &[u8]) -> Option<InstanceId> {
        if self.fx_meshes.first_load(path) {
            let _ = self.load_archive(path);
        }
        let mut fs = self.open_archive(path).ok()?;
        let archetype = self
            .scene
            .borrow_mut()
            .create_archetype_handle(path, Some(&mut fs))
            .ok()
            .flatten()?;
        self.links.borrow_mut().take_made();
        let instance = self.scene.borrow_mut().create_instance(archetype);
        self.links.borrow_mut().take_made();
        self.scene.borrow_mut().release_handle(archetype);
        instance
    }

    /// A deformable model (`IDeformable::Create`) from one `.dfm` file of
    /// the data, its skeleton and instances made through the scene engine.
    ///
    /// # Errors
    ///
    /// The deformable component could not make it.
    pub fn create_deformable(&mut self, path: &[u8]) -> Result<DeformableId, EngineError> {
        let data = self
            .data
            .clone()
            .ok_or_else(|| EngineError::Open(lossy(path)))?;
        let mut desc = [PartDesc {
            lod_count: 8,
            lods: vec![LodDesc::default(); 8],
            path: Some(path.to_vec()),
            flags: 0,
            lod_limit: 8,
        }];
        let mut open = |d: &PartDesc| -> Option<Box<dyn FileSystem>> {
            let p = d.path.clone()?;
            UtfFileSystem::open(&data, &FsDesc::read(&p).with_implementation(b"UTF"))
                .ok()
                .map(|fs| Box::new(fs) as Box<dyn FileSystem>)
        };
        let index = self.deformables.borrow().len();
        let made = {
            let mut side = self.render.borrow_mut();
            let mut host = self.deform_host.borrow_mut();
            host.set_current(Some(index));
            let mut services = StackDeform::new(&mut side.stack, &mut *host);
            self.deform
                .create(&mut desc, 0, 0, &mut open, &mut services)
        };
        self.deform_host.borrow_mut().set_current(None);
        self.links.borrow_mut().take_made();
        apply_extents(&self.scene, &self.links);
        let instance = made.map_err(|_| EngineError::Deformable(lossy(path)))?;
        self.deformables.borrow_mut().push(Some(instance));
        Ok(DeformableId(index))
    }

    /// A character's body (`BuildCharacterDeformable` through
    /// `IDeformable::Create`): one part per body part with a mesh (body,
    /// head, left hand, right hand, in that order, the absent ones left
    /// out), each of sixteen levels opened by its file; `low_lod`
    /// (`low_character_lod`) skips level 0 and lets the parts after the
    /// body compose three levels' bones instead of two. The model and, per
    /// body part, the levels loaded and each one's `Fractions` value.
    ///
    /// # Errors
    ///
    /// The deformable component could not make it.
    pub fn create_character_deformable(
        &mut self,
        meshes: &[Option<Vec<u8>>; 4],
        low_lod: bool,
    ) -> Result<CharacterBody, EngineError> {
        self.instances()
            .create_character_deformable(meshes, low_lod)
    }

    /// `IDeformable::SetPosePos` (slot 19), `SetPoseOri` (slot 20) and
    /// `SetHeight` (slot 24) on a model, those given, in that order.
    pub fn set_deformable_pose(
        &mut self,
        id: DeformableId,
        pos: Option<&[f32; 3]>,
        orient: Option<&[f32; 9]>,
        height: Option<f32>,
    ) {
        self.instances()
            .set_deformable_pose(id, pos, orient, height);
    }

    /// A deformable model, for its `IDeformable` calls.
    pub fn deformable_mut(&mut self, id: DeformableId) -> Option<RefMut<'_, DeformInstance>> {
        RefMut::filter_map(self.deformables.borrow_mut(), |models| {
            models.get_mut(id.0).and_then(Option::as_mut)
        })
        .ok()
    }

    /// `IDeformable::SetLod(instance, dt, lods)`: each part's level (the
    /// game picks them, as `hud_comm.cpp` and `gf_character_object.cpp`
    /// do every frame) and the skin rate's countdown.
    pub fn set_deformable_lod(&mut self, id: DeformableId, dt: f32, lods: &[i32]) {
        let rate = self.deform.rate;
        if let Some(instance) = self
            .deformables
            .borrow_mut()
            .get_mut(id.0)
            .and_then(Option::as_mut)
        {
            instance.set_lod(dt, lods, rate);
        }
    }

    /// Destroys a deformable model (`IDeformable::Destroy`: its list of
    /// animations and aim events first).
    pub fn destroy_deformable(&mut self, id: DeformableId) {
        self.instances().destroy_deformable(id);
    }

    /// A scene script (`.thn`) of the data, loaded, built and started.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or its chunk does not load or build.
    pub fn load_scene_script(&mut self, path: &[u8]) -> Result<SceneScriptId, EngineError> {
        let data = self
            .data
            .as_ref()
            .ok_or_else(|| EngineError::Open(lossy(path)))?;
        let bytes = data
            .read_file(path)
            .map_err(|_| EngineError::Open(lossy(path)))?
            .data;
        let mut vm = Vm::new();
        let mut state = BuildState::new();
        let summary = load(&mut vm, &bytes)
            .map_err(|e| EngineError::Script(format!("{}: {e}", lossy(path))))?;
        let duration = summary.duration_ms;
        let scene = build(&mut vm, &mut state, &bytes, summary, true)
            .map_err(|e| EngineError::Script(format!("{}: {e}", lossy(path))))?;
        let mut player = Player::new();
        player.load(&scene, duration);
        // The scene root answers the reverb events through the sound
        // manager, as the game's scene object does.
        sound::attach_scene_reverb(&mut player, &self.sound.reverb);
        player.start(0);
        self.scripts.push(Some(player));
        Ok(SceneScriptId(self.scripts.len() - 1))
    }

    /// A playing scene script.
    pub fn scene_script_mut(&mut self, id: SceneScriptId) -> Option<&mut Player> {
        self.scripts.get_mut(id.0).and_then(Option::as_mut)
    }

    /// Stops and removes a scene script.
    pub fn remove_scene_script(&mut self, id: SceneScriptId) {
        if let Some(mut player) = self.scripts.get_mut(id.0).and_then(Option::take) {
            player.stop();
        }
    }

    /// The bounding sphere of a model's instance tree (`GetInstanceExtent`
    /// of its root over the subtree): the radius and the centre.
    #[must_use]
    pub fn model_bounds(&self, model: ModelId) -> Option<(f32, [f32; 3])> {
        let root = self.model_root(model)?;
        let (radius, centre) = self.scene.borrow_mut().instance_extent(Some(root), 0);
        (radius > 0.0).then_some((radius, centre.to_words()))
    }

    /// The scene instance of a deformable model's root bone
    /// (`FirstBoneInstance`), which places the model and under which its
    /// animations bind.
    #[must_use]
    pub fn deformable_root(&self, id: DeformableId) -> Option<InstanceId> {
        let models = self.deformables.borrow();
        let instance = models.get(id.0)?.as_ref()?;
        u32::try_from(instance.first_bone())
            .ok()
            .map(InstanceId::from_index)
    }

    /// A deformable model's bounding sphere (`GetBoundSphere`): the radius
    /// and the centre of its first part.
    pub fn deformable_bounds(&mut self, id: DeformableId) -> Option<(f32, [f32; 3])> {
        self.instances().deformable_bounds(id)
    }

    /// Places a deformable model: its root bone's transform, the tree
    /// updated and the bones' world transforms handed to the model.
    pub fn set_deformable_transform(&mut self, id: DeformableId, transform: &Transform) {
        let Some(root) = self.deformable_root(id) else {
            return;
        };
        let mut scene = self.scene.borrow_mut();
        scene.set_instance_matrix(Some(root), transform);
        scene.update_instance(Some(root), 0);
        if let Some(Some(instance)) = self.deformables.borrow_mut().get_mut(id.0) {
            pull_bones(instance, &scene);
        }
    }

    /// Every step of [`TEARDOWN_ORDER`]; [`Drop`] runs it.
    #[allow(clippy::too_many_lines)]
    fn teardown(&mut self) {
        if self.torn_down {
            return;
        }
        self.torn_down = true;
        let lifecycle = self.lifecycle.clone();
        let log = |stage| lifecycle.record(stage, Phase::Teardown);

        // ClientAtExitTeardown, up to NeuronRuntime::Shutdown.
        let mut montage = crate::ui::montage::ButtonMontage::default();
        if let Some(mut ui) = self.ui.take() {
            ui.shutdown();
            self.fonts = ui.fonts.take();
            montage = std::mem::take(&mut ui.montage);
        }
        if let Some(data) = self.data.as_ref() {
            let mut side = self.render.borrow_mut();
            let mut lib = StackShapes::new(&mut side.stack, data);
            // `ClearButtonMontage`.
            montage.clear(&mut lib);
            self.ui_shape_db.clear(&mut lib);
            self.effect_shape_db.clear(&mut lib);
            self.star_shape_db.clear(&mut lib);
            self.nebula_shape_db.clear(&mut lib);
            self.cursors.shapes.clear(&mut lib);
        }
        log(Stage::Ui);
        if let Some(fonts) = self.fonts.as_mut() {
            let mut side = self.render.borrow_mut();
            let mut pipeline = side.stack.shading.pipeline();
            fonts.shutdown(&mut pipeline);
        }
        log(Stage::Fonts);
        if let Some(mut fonts) = self.fonts.take() {
            fonts.rich.shutdown(fonts.backend.as_mut());
        }
        log(Stage::RichText);
        log(Stage::RenderBuffers);
        self.data = None;
        log(Stage::Data);

        // NeuronRuntime::Shutdown.
        {
            let mut side = self.render.borrow_mut();
            let mut services = EffectServices {
                stack: &mut side.stack,
                manager: None,
                scene: &self.scene,
                data: None,
                meshes: Some(&mut self.fx_meshes),
            };
            for live in self.effects.take_all() {
                cleanup_effect(&mut self.particles, live, &mut services);
            }
        }
        self.settle_fx_meshes();
        log(Stage::Effects);
        for player in self.scripts.iter_mut().flatten() {
            player.stop();
        }
        self.scripts.clear();
        log(Stage::SceneScripts);
        // The engine's destructor: its instances and archetypes, then its
        // components in [Engine] order. The deformable models go first, each
        // with its list of animations and aim events.
        let models = std::mem::take(&mut *self.deformables.borrow_mut());
        for (index, instance) in models.into_iter().enumerate() {
            let Some(instance) = instance else { continue };
            let mut side = self.render.borrow_mut();
            let mut host = self.deform_host.borrow_mut();
            host.set_current(Some(index));
            let mut services = StackDeform::new(&mut side.stack, &mut *host);
            self.deform.destroy(instance, &mut services);
        }
        self.deform_host.borrow_mut().set_current(None);
        for id in 0..self.models.given() {
            self.destroy_model(ModelId(id));
        }
        self.models = Slots::new();
        log(Stage::SceneEngine);
        *self.animation.borrow_mut() = Animation::new();
        log(Stage::Animation);
        log(Stage::Hardpoint);
        self.deform = Deformable::new(None);
        log(Stage::Deformable);
        let mut empty = RenderManager::new(Vec::new());
        {
            let mut side = self.render.borrow_mut();
            let RenderSide { stack, manager } = &mut *side;
            std::mem::replace(manager, RenderManager::new(Vec::new())).destroy(stack);
        }
        log(Stage::RenderManager);
        if let Some(appearance) = self.appearance.take() {
            let mut side = self.render.borrow_mut();
            appearance.release(&mut StackAppearance {
                stack: &mut side.stack,
                manager: &mut empty,
            });
        }
        log(Stage::Appearance);
        self.render.borrow_mut().stack.wires = VMeshWire::new();
        log(Stage::VMeshWire);

        // The libraries the system container keeps (D451): meshes,
        // materials and material animations before the textures they hold.
        self.flush_material_cache();
        {
            let mut side = self.render.borrow_mut();
            let stack = &mut side.stack;
            let mut loaded = self.loaded.borrow_mut();
            for list in std::mem::take(&mut loaded.meshes) {
                self.registry.borrow_mut().unload_library(stack, list);
            }
            log(Stage::VMeshLibrary);
            for group in std::mem::take(&mut loaded.materials) {
                stack.with_batcher(|b, s| b.library_mut().delete_group(s, group.cast_signed()));
            }
            log(Stage::MaterialBatcher);
            if let Some(animations) = stack.shading.animations.as_mut() {
                for group in std::mem::take(&mut loaded.animations) {
                    animations.unload_group(group);
                }
            }
            log(Stage::MaterialAnimation);
            let (textures, mut pipeline) = stack.shading.texture_parts();
            for group in std::mem::take(&mut loaded.textures) {
                textures.garbage_collect(group, &mut pipeline);
            }
            log(Stage::TextureLibrary);
            self.particles.clear_node_library(stack);
            log(Stage::ParticleFx);
            self.particles.release_vertex_buffer(stack);
            log(Stage::ParticleVertexBuffer);
        }
        log(Stage::SoundStreamer);
        // The client's sounds stop and their archetypes go before the
        // device (`StopAllClientSounds`, `ShutdownClientSoundArch`).
        self.shutdown_sounds();
        #[cfg(windows)]
        {
            self.audio_device = None;
        }
        log(Stage::SoundDevice);
        self.mixer = Mixer::new();
        log(Stage::SoundManager);
        self.render
            .borrow_mut()
            .stack
            .shading
            .device
            .sync_resources();
        log(Stage::RenderDevice);
        self.ini = EngineIni::new();
        log(Stage::Config);

        // The rest of ClientAtExitTeardown.
        self.ime = None;
        log(Stage::ImeFocus);
        self.mouse = None;
        log(Stage::Input);
    }
}

/// The libraries of an open archive into the render side (the engine's
/// [`Engine::load_archive`] and the interface's mesh loads): its `Texture
/// library` into the texture library, its `Material library` into the
/// material library (verified and resolved), its material animations and
/// its `VMeshLibrary` into the shared registry, each group kept in
/// `loaded` for the teardown.
fn load_libraries<B: Backend + 'static>(
    render: &RefCell<RenderSide<B>>,
    registry: &crate::render::mesh::vmesh::SharedRegistry,
    loaded: &mut Loaded,
    mut fs: UtfFileSystem,
) -> ArchiveLoad {
    let mut out = ArchiveLoad::default();
    let mut side = render.borrow_mut();
    let stack = &mut side.stack;
    if fs.open_node(b"Texture library").is_ok() {
        let _ = fs.open_node(b"..");
        let (textures, mut pipeline) = stack.shading.texture_parts();
        out.textures = textures.load_group(&mut fs, &mut pipeline, true).group;
        loaded.textures.extend(out.textures);
    }
    if fs.open_node(b"Material library").is_ok() {
        let _ = fs.open_node(b"..");
        let load = stack.with_batcher(|b, s| b.library_mut().load_library(s, &mut fs, true));
        if let Some(load) = load
            && load.result >= 0
            && let Some(group) = load.group
        {
            out.materials = Some(group);
            loaded.materials.push(group);
        }
    }
    if let Some(animations) = stack.shading.animations.as_mut()
        && let Some(group) = animations.load_group(&mut fs)
    {
        out.animations = true;
        loaded.animations.push(group);
    }
    let mut root: Box<dyn FileSystem> = Box::new(fs);
    let list = registry.borrow_mut().load_library(stack, root.as_mut(), -1);
    out.meshes = list.as_ref().map_or(0, Vec::len);
    if list.is_some() {
        loaded.meshes.push(list);
    }
    // `ApplyVerifyGroup` and `ResolveTexturesGroup` once the file's
    // material animations and meshes are loaded too, as
    // `ResolveMaterialEntryFromFs` orders them (`client_cliobj.cpp`): a
    // material's verify binds the animation of its name
    // (`CreateAnimationInstance`), which must be loaded by then (D2033).
    apply_materials(stack, out.materials);
    out
}

/// `ApplyVerifyGroup` and `ResolveTexturesGroup` on an archive's materials.
fn apply_materials<B: Backend + 'static>(stack: &mut RenderStack<B>, group: Option<u32>) {
    if let Some(group) = group {
        stack.with_batcher(|b, s| {
            b.library_mut().apply_verify_group(s, group.cast_signed());
            b.library_mut()
                .resolve_textures_group(s, group.cast_signed(), 0.0);
        });
    }
}

/// Applies the extent writes the scene engine could not take while it was
/// busy.
fn apply_extents(scene: &SharedScene, links: &SharedLinks) {
    let pending = links.borrow_mut().take_extents();
    if pending.is_empty() {
        return;
    }
    let mut scene = scene.borrow_mut();
    for (id, radius, centre) in pending {
        scene.set_instance_extent(
            Some(id),
            1,
            radius,
            neuron_core::math::Vector::from_words(centre),
        );
    }
}

impl<B: Backend + crate::render::pass::ExBackend + 'static> Engine<B> {
    /// `RenderMgrCreateBuffers` for a new `mode` (the client's
    /// `SetRenderModeWithFallback`, once the window has its layout): the
    /// back buffer and every scaled target at the mode's size
    /// (`CreateBuffers`), the gamma applied again with the mode's full
    /// screen (`RenderMgrApplyGamma`, `G_RenderGamma`), the full viewport
    /// (`Win3DSetViewportRect`), the rich text and the fonts for the new
    /// height (`InitializeRichText`, `ReinitializeRichTextFonts`,
    /// `FontDeviceReset`), the interface's scene camera over the new surface
    /// (`SpaceCameraSetViewportEx(GetWin3DSceneCamera(), {0, 0, w - 1,
    /// h - 1})`) and the mouse's display (`MouseSetEnabled`). The client
    /// state's `Resize` is the caller's.
    pub fn set_display_mode(&mut self, mode: DisplayMode) {
        let (width, height) = mode.back_buffer();
        {
            let mut side = self.render.borrow_mut();
            let device = &mut side.stack.shading.device;
            device.resize(width, height);
            device.set_gamma_fullscreen(mode.fullscreen);
            apply_gamma(device, mode.fullscreen, self.gamma);
            device.set_viewport(0, 0, width, height);
        }
        self.mode = mode;
        self.win3d.resize_surface(width, height);
        let surface_width = i32::try_from(width).unwrap_or(i32::MAX);
        let surface_height = i32::try_from(height).unwrap_or(i32::MAX);
        if let Some(ui) = self.ui.as_mut() {
            if let Some(fonts) = ui.fonts.as_mut() {
                fonts.env.surface_width = surface_width;
                fonts.env.surface_height = surface_height;
                fonts
                    .rich
                    .initialize(fonts.backend.as_mut(), surface_height);
                fonts.rich.reinitialize_fonts(fonts.backend.as_mut());
                fonts.device_reset();
            }
            ui.set_surface(Surface::new(surface_width, surface_height));
        }
        if let Some(mouse) = self.mouse.as_mut() {
            mouse.set_display(mode);
        }
    }
}

impl<B: Backend + 'static> Drop for Engine<B> {
    fn drop(&mut self) {
        self.teardown();
    }
}

impl<B: Backend + 'static> fmt::Debug for Engine<B> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine")
            .field("mode", &self.mode)
            .field("frames", &self.frames)
            .field("notices", &self.notices)
            .finish_non_exhaustive()
    }
}

/// The Ui's queued `MouseSetCursor` calls applied to the cursors, oldest
/// first.
fn apply_cursor_requests(ui: Option<&mut Ui>, cursors: &mut Cursors) {
    let Some(ui) = ui else {
        return;
    };
    for (name, set_default) in std::mem::take(&mut ui.cursor_requests) {
        cursors.set_cursor(Some(&name), set_default);
        if crate::input::mouse::trace_enabled() {
            println!(
                "mouse-trace: cursor {} default={set_default} selected={}",
                String::from_utf8_lossy(&name),
                cursors.current().is_some()
            );
        }
    }
    ui.current_cursor = cursors.current().map(|c| c.name.clone());
}

/// A visual effect's run time (`FVisEffectArch`'s `RefCount` and
/// `TextureSlots`).
#[derive(Debug, Default)]
struct VisRef {
    count: i32,
    textures: Vec<instances::MaterialEntry>,
}

impl<B: Backend + 'static> Engine<B> {
    /// `VisEffectArchAddRef`: a referenced visual effect only counts up;
    /// the first reference resolves its texture libraries
    /// (`VisEffectArchLoadTextures`: `ResolveMaterialEntry(name, true, -1)`
    /// each, a name that does not resolve reported and left out) and loads
    /// its `.ale` (`AleLibLoad`). The reports, in order.
    pub fn vis_add_ref(&mut self, vis: &crate::render::effects::host::ParticleVis) -> Vec<String> {
        let mut reports = Vec::new();
        if let Some(entry) = self.vis_refs.get_mut(&vis.nickname)
            && entry.count > 0
        {
            entry.count += 1;
            return reports;
        }
        let mut textures = Vec::new();
        for name in &vis.textures {
            match self.instances().resolve_material_entry(name, true) {
                Some(entry) => textures.push(entry),
                None => reports.push(format!(
                    "Client\\cmn\\VisEffectArch.cpp(358) : *** ERROR: [VisEffect] temp: Failed to load texture library: {}.  Removing from txm list.",
                    lossy(name)
                )),
            }
        }
        if vis.particlefx.is_empty() {
            reports.push(
                "Client\\cmn\\VisEffectArch.cpp(314) : *** ERROR: [VisEffect]: Missing ale file name!"
                    .to_owned(),
            );
        } else if let Some(report) = self.ale_lib_load(&vis.particlefx) {
            reports.push(report);
        }
        let entry = self.vis_refs.entry(vis.nickname.clone()).or_default();
        entry.textures = textures;
        entry.count += 1;
        reports
    }

    /// `VisEffectArchRelease`: one reference fewer; the last gives its
    /// texture libraries back and its `.ale`'s use (`AleLibRelease`, which
    /// unloads nothing).
    pub fn vis_release(&mut self, vis: &crate::render::effects::host::ParticleVis) {
        let Some(entry) = self.vis_refs.get_mut(&vis.nickname) else {
            return;
        };
        entry.count -= 1;
        if entry.count != 0 {
            return;
        }
        let textures = std::mem::take(&mut entry.textures);
        for t in textures {
            self.instances().release_material_entry(t);
        }
        if let Some(count) = self.ale_lib.get_mut(&vis.particlefx.to_ascii_lowercase()) {
            *count -= 1;
        }
    }

    /// The `.ale` files loaded since the last call, in order, as the visual
    /// effects name them (the oracle's `aleload` records).
    pub fn take_ale_loads(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.ale_loads)
    }

    /// `AleLibLoad`: a loaded `.ale` gains a use; otherwise its node and
    /// effect libraries go into the particle system and it is registered
    /// with one. The report of a file that does not load.
    fn ale_lib_load(&mut self, path: &[u8]) -> Option<String> {
        let key = path.to_ascii_lowercase();
        if let Some(count) = self.ale_lib.get_mut(&key) {
            *count += 1;
            return None;
        }
        match self.load_effects(path) {
            Ok(_) => {
                self.ale_loads.push(path.to_vec());
                self.ale_lib.insert(key, 1);
                None
            }
            Err(_) => Some(format!(
                "Client\\cmn\\ALELib.cpp(92) : *** ERROR: Failed to load {}.",
                lossy(path)
            )),
        }
    }
}
