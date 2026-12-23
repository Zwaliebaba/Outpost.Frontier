//! The space state's effects in the frame (`SpaceEffectsDrawFrame`,
//! `space_scene_obj_draw.cpp`; work package P5.6): the live particle
//! effects and beams in their type buckets, walked in the engine's draw
//! phase through [`SceneEffects`].
//!
//! The reference has no other step for them: the bucket walk creates,
//! places, composes, updates and draws each effect in one pass, between
//! the particle system's `BeginDraw` and `EndDraw`; the beams are walked
//! after it into one vertex batch, flushed with the `code_beam` texture.
//! The space camera's `DrawScene` around the call (its lights, fog and
//! near and far planes, the jump tunnel's two typed calls) is P5.4's and
//! not ported (D1405).

use std::collections::HashMap;

use neuron_client::engine::{
    FanFog, FanRun, QueuedFans, SceneDrain, SceneDraw, SceneEffects, SceneFan,
};
use neuron_client::render::effects::batch::EffectVertexBatch;
use neuron_client::render::effects::beam::BeamEffect;
use neuron_client::render::effects::particle::ParticleEffect;
use neuron_client::render::effects::set::{
    EFFECT_TYPE_BUCKETS, EffectCamera, EffectHost, EffectSet, EffectTypeParams, WalkFrame,
};
use neuron_client::render::ff::device::Backend;
use neuron_core::hash::name_crc32;
use neuron_core::math::{Transform, Vector};

use crate::effect_arch::{
    EFFECT_LOD_TABLE_ROWS, EFFECT_TYPE_COUNT, EffectLodSizes, EffectTypeInfo, LodCamera,
    type_lod_blend,
};
use crate::objects::{ClientObjects, ObjectView};
use neuron_core::scene::InstanceId;

use crate::audio::SoundSources;
use neuron_client::audio::client::SourceKey;

/// `kGameOptEffectsGroup` (`[EFFECTS]`).
pub const OPT_EFFECTS: u32 = 0x25;
/// `kGameOptParticles` (`PARTICLES`).
pub const OPT_PARTICLES: u32 = 0x26;
/// `kGameOptParticleFxLod` (`PARTICLEFX_LOD`).
pub const OPT_PARTICLEFX_LOD: u32 = 0x40;

/// The particle buckets: `SpaceEffectsDrawFrame(-1)` walks types below
/// this inside the particle pass.
pub const PARTICLE_TYPES: usize = 0x2b;
/// The beam types the walk visits after the particle pass.
pub const BEAM_TYPES: std::ops::RangeInclusive<usize> = 0x2c..=0x2e;

/// The space state's live effects.
#[derive(Debug)]
pub struct SpaceEffects {
    /// The particle effects (`FParticleEffect`).
    pub particles: EffectSet<ParticleEffect>,
    /// The beams (`FBeamEffect`).
    pub beams: EffectSet<BeamEffect>,
    /// `G_EffectVertexBatch`.
    pub batch: EffectVertexBatch,
    /// `G_EffectTypeTable` as the walk reads it.
    pub types: [EffectTypeParams; EFFECT_TYPE_BUCKETS],
    /// The frame's camera as the effects read it; `None` draws nothing
    /// (no space camera is active).
    pub camera: Option<EffectCamera>,
    /// The tractor beams' lines this frame ([`crate::tractor_beam`]).
    pub tractor_beams: Vec<crate::tractor_beam::BeamDraw>,
    /// `G_BeamEffectTexture`'s frame 0, once the `code_beam` shape is
    /// loaded.
    pub beam_texture: Option<u32>,
    /// The frame's state the walk reads.
    pub walk: WalkState,
    /// The LOD blend's tables and the active camera's numbers; `None`
    /// without an active camera.
    pub lod: Option<LodTable>,
    /// The frame's space fields as the star system's update left them
    /// (P5.8's nebulae and `SelectFieldControllers`); `None` before the
    /// first or without an active camera, when no field rule applies.
    pub field_frame: Option<FieldFrame>,
    /// The instances the effects' attached sounds follow.
    pub sound_frames: SoundFrames,
    /// Each client object's effect list (`FClientGameobj` +0x28), by the
    /// object's watch: the effects spawned on it that it owns.
    pub object_lists: std::collections::BTreeMap<u32, crate::effect_spawn::EffectList>,
    /// The suns to draw as billboards this frame
    /// ([`crate::space_scene::SpaceScene::star_billboards`]), drawn in the
    /// engine's backdrop pass.
    pub star_billboards: Vec<crate::star_sphere::StarBillboard>,
    /// Their `DrawBillboard` alpha and scale
    /// ([`crate::space_scene::SpaceScene::star_factors`]).
    pub star_factors: (f32, f32),
    /// The nebulae's exteriors drawn this frame, for the oracle's
    /// `nebext` records; `None` outside an oracle run.
    pub exterior_notes: Option<Vec<crate::environment::exterior::ExteriorNote>>,
    /// The pieces of the asteroid fields' bands this frame (D1724,
    /// [`crate::environment::band`]), queued among the models.
    pub band_pieces: Vec<QueuedFans>,
    /// The planet rings' pieces this frame (D1730,
    /// [`crate::environment::planet_ring`]), queued among the models.
    pub ring_pieces: Vec<neuron_client::engine::QueuedPanels>,
    /// The dust of the rings the camera is in this frame (D1730), drawn
    /// outside every nebula between the near models and the fields.
    pub ring_dust: Vec<SceneFan>,
    /// The asteroid fields this frame (D1724), one entry per client field
    /// in the system file's order: its billboards' rocks
    /// ([`crate::environment::billboard_draw`]), its cubes
    /// ([`crate::environment::cube_field`]) and its dynamic asteroids, each
    /// field drawn whole before the next.
    pub asteroid_fields: Vec<neuron_client::engine::field_mesh::AsteroidFieldDraw>,
    /// The model of the exclusion zone's shell the camera is in this frame
    /// ([`crate::space_scene::SpaceScene::place_shell`]).
    pub exclusion_shell: Option<usize>,
    /// The field controller's cloud puffs this frame (D1724,
    /// [`crate::environment::clouds::fans`]) and their nebula's fog, drawn
    /// after the models and tested against their depth.
    pub cloud_fans: (
        Vec<SceneFan>,
        Option<neuron_client::engine::light::ModelFog>,
    ),
    /// The fields' billboards this frame, for the port-only `bbdraw`
    /// records; `None` outside an oracle run.
    pub billboard_notes: Option<Vec<crate::environment::billboard_draw::BillboardNote>>,
    /// The fields' bands after their update this frame, for the `band`
    /// records; `None` outside an oracle run.
    pub band_notes: Option<Vec<crate::environment::band::BandNote>>,
    /// The field controller's clouds as its draw leaves them this frame,
    /// for the `clouds` records; `None` outside an oracle run.
    pub cloud_notes: Option<Vec<crate::environment::clouds::CloudsNote>>,
    /// The volumetric nebulae to draw this frame (P6.4).
    #[cfg(feature = "volumetric-nebula")]
    pub volumes: crate::environment::volume::VolumeDraws,
    /// The engine could not draw one.
    #[cfg(feature = "volumetric-nebula")]
    pub volumes_refused: bool,
    /// The suns' effects (`FStarSphere`'s lens glow, flare and spines),
    /// by their solar's id, with the state they keep between frames.
    pub suns: std::collections::BTreeMap<u32, crate::sun_effect::SunEffect>,
    /// The suns this frame (the star list's order), for their draw.
    pub sun_frame: Vec<SunFrame>,
    /// The sun effects' frame-wide inputs.
    pub sun_inputs: SunInputs,
    /// The running lights ([`crate::equip_light`]), in the order they were
    /// made.
    pub equip_lights: Vec<crate::equip_light::EquipLight>,
    /// The oracle's `eqflare` records of the flares drawn this frame
    /// (`None` outside the oracle mode).
    pub flare_notes: Option<Vec<crate::equip_light::FlareNote>>,
    /// The light archetypes' companions.
    pub light_db: Option<std::rc::Rc<crate::equip_light::LightArchDb>>,
    /// The objects whose effect lists the frame swept (drawn this frame).
    pub swept: Vec<crate::objects::GameobjKey>,
    /// The objects whose effect lists the frame's draw sweeps
    /// (`GameobjSweepEffectList`: enqueued, the LOD's high word below 1).
    pub list_swept: Vec<crate::objects::GameobjKey>,
    /// The player's ship (`GetPlayerObjRW`), whose lights are real light
    /// sources.
    pub player: Option<crate::objects::GameobjKey>,
    /// The effects' game lights (`G_GameLightHead` without the system's
    /// lights, which the scene keeps).
    pub game_lights: crate::game_light::GameLights,
    /// The light animations (`fx\lightanim.ini`).
    pub light_anims: Option<std::rc::Rc<crate::game_light::LightAnimDb>>,
    /// The first-person view's draw this frame, with an object watched;
    /// `None` from every other camera.
    pub first_person: Option<crate::cockpit_pass::FirstPersonDraw>,
}

/// One sun of the frame: where its solar is and what its draw reads
/// besides its kept state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunFrame {
    /// The solar's id.
    pub id: u32,
    /// The solar's position.
    pub position: [f32; 3],
    /// The star's radius.
    pub radius: f32,
    /// `StarZoneOcclusionFactor` this frame.
    pub zone_target: f32,
    /// The corona's shape.
    pub corona_shape: Option<neuron_client::engine::StarShape>,
    /// The spines' shape.
    pub spines_shape: Option<neuron_client::engine::StarShape>,
    /// The lens flare's shape.
    pub flare_shape: Option<neuron_client::engine::StarShape>,
}

/// The sun effects' frame-wide inputs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SunInputs {
    /// `G_SunEffectQuality`.
    pub quality: f32,
    /// The physics system the rays are cast in.
    pub system: u32,
    /// From the cockpit, the player's ship, which the rays pass through.
    pub cockpit_player: Option<u32>,
    /// `G_FieldEnclosure` is 2: the camera is fully inside a field.
    pub enclosed: bool,
}

impl SpaceEffects {
    /// `f` on the effects and the effect list of the object `watch` (made
    /// empty on first use), the list taken out while `f` runs.
    pub fn with_object_list<R>(
        &mut self,
        watch: u32,
        f: impl FnOnce(&mut SpaceEffects, &mut crate::effect_spawn::EffectList) -> R,
    ) -> R {
        let mut list = self.object_lists.remove(&watch).unwrap_or_default();
        let out = f(self, &mut list);
        self.object_lists.insert(watch, list);
        out
    }

    /// The lists of objects that are gone (`live` answers false) are
    /// cleared (`~FClientGameobj`'s `CliEffectListClear(list, none)`: every
    /// node stopped and released) and dropped. An effect on an instance of
    /// an object the world no longer has is detached first (D1416). So is
    /// any other effect left on an instance of a gone object, such as a
    /// splash one-shot (`CliCreateEffectOneShot` on the struck object, in
    /// no list), whose freeze would otherwise find no object (D1404).
    pub fn prune_object_lists(
        &mut self,
        live: &dyn Fn(u32) -> bool,
        host: &dyn EffectHost,
        fx: &mut dyn crate::fx_host::FxHost,
    ) {
        let gone: Vec<u32> = self
            .object_lists
            .keys()
            .copied()
            .filter(|&w| !live(w))
            .collect();
        for watch in gone {
            self.clear_object_list(watch, host, fx);
        }
        self.detach_orphans(host);
    }

    /// The effects left on an instance whose object the world no longer
    /// has, whether or not the client still holds its record (a munition
    /// the world ended on its hit lives a frame longer as a client object,
    /// PT80), are put in the world where the last walk saw them (D1416):
    /// their freeze would find no object (D1404). The reference's watcher
    /// is the client object, which keeps its instance until it goes.
    pub fn detach_orphans(&mut self, host: &dyn EffectHost) {
        let orphaned = |base: &neuron_client::render::effects::set::EffectBase| {
            base.instance != -1 && base.watch.is_some() && !base.watching(host)
        };
        let particles: Vec<_> = self
            .particles
            .iter()
            .filter(|(_, p)| orphaned(&p.base))
            .map(|(id, _)| id)
            .collect();
        for id in particles {
            if let Some(p) = self.particles.get_mut(id) {
                p.base.detach_at_last_world();
            }
        }
        let beams: Vec<_> = self
            .beams
            .iter()
            .filter(|(_, b)| orphaned(&b.base))
            .map(|(id, _)| id)
            .collect();
        for id in beams {
            if let Some(b) = self.beams.get_mut(id) {
                b.base.detach_at_last_world();
            }
        }
    }

    /// `~FClientGameobj`'s `CliEffectListClear(list, none)` on the object
    /// `watch`'s list, which is dropped: every node stopped (frozen to the
    /// world at its pose) and released. When the world removed the object
    /// first, its effects leave its instances at the world transform the
    /// last walk saw (D1416), which spares the stop's freeze the gone
    /// object (D1404).
    pub fn clear_object_list(
        &mut self,
        watch: u32,
        host: &dyn EffectHost,
        fx: &mut dyn crate::fx_host::FxHost,
    ) {
        let Some(mut list) = self.object_lists.remove(&watch) else {
            return;
        };
        if !host.watched(watch) {
            for node in &list.nodes {
                if let Some(p) = node.particle.and_then(|id| self.particles.get_mut(id)) {
                    p.base.detach_at_last_world();
                }
                if let Some(b) = node.beam.and_then(|id| self.beams.get_mut(id)) {
                    b.base.detach_at_last_world();
                }
            }
        }
        list.clear(None, self, host, fx);
        // The effects the object holds outside its list (an engine
        // nozzle's flame and cruise effects, which `~FCliEngineEquipFx`
        // kills before the base destructor runs): put in the world at the
        // pose they have while the object is still there, so their kill
        // when the wrapper ends finds them there.
        let watched = host.watched(watch);
        let held: Vec<_> = self
            .particles
            .iter()
            .filter(|(_, p)| p.base.watch == Some(watch) && p.base.instance != -1)
            .map(|(id, _)| id)
            .collect();
        for id in held {
            if let Some(p) = self.particles.get_mut(id) {
                if watched {
                    p.base.freeze_to_world(host);
                } else {
                    p.base.detach_at_last_world();
                }
            }
        }
    }
}

/// An instance's frame for its sounds: its world transform (the 3x3 row
/// by row, then the translation) and its object's velocity.
pub type SoundFrame = ([f32; 12], [f32; 3]);

/// The engine instances the effects' sounds are attached to
/// (`SetPose(engine_index, ..)`), which are the world's: the client's
/// sounds follow each one's frame as the game sets it every frame
/// ([`SoundSources::set_instance_frame`]), where the reference's sound
/// manager asks the engine (`GetInstanceTransform` and the instance's game
/// object's velocity).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoundFrames {
    /// Each instance's owner (the watched object, whose velocity the
    /// sounds take) and the sources attached to it.
    pub attached: std::collections::BTreeMap<u32, (Option<u32>, Vec<SourceKey>)>,
}

impl SoundFrames {
    /// `source` was attached to `instance` of `owner`.
    pub fn note(&mut self, instance: u32, owner: Option<u32>, source: SourceKey) {
        let entry = self.attached.entry(instance).or_insert((owner, Vec::new()));
        entry.0 = owner;
        if !entry.1.contains(&source) {
            entry.1.push(source);
        }
    }

    /// The frame's update: each instance's sources that still play and are
    /// still attached to it are kept; an instance with none left, or whose
    /// frame `frame` no longer answers (its owner gone), is forgotten
    /// (`set_instance_frame(.., None)`); every other gets its frame.
    pub fn update(
        &mut self,
        sounds: &mut dyn SoundSources,
        frame: &dyn Fn(u32, Option<u32>) -> Option<SoundFrame>,
    ) {
        let i32_of = |i: u32| i32::try_from(i).unwrap_or(-1);
        self.attached.retain(|&instance, (owner, sources)| {
            sources.retain(|&s| sounds.is_active(s) && sounds.attach_handle(s) == i32_of(instance));
            let now = if sources.is_empty() {
                None
            } else {
                frame(instance, *owner)
            };
            let keep = now.is_some();
            sounds.set_instance_frame(InstanceId::from_index(instance), now);
            keep
        });
    }
}

/// The space fields of one frame, for the particle effects' field rules:
/// the system's nebulae, the camera's field controller, the options and
/// the camera's position.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldFrame {
    /// The system's nebulae (`G_Nebulae`).
    pub nebulae: Vec<crate::environment::fields::SpaceNebula>,
    /// `SelectFieldControllers`' answer.
    pub fields: crate::environment::fields::SpaceFields,
    /// The `[EFFECTS]` and `NEBULA` options.
    pub options: crate::environment::fields::FieldOptions,
    /// The camera's position.
    pub camera: Vector,
    /// The nebulae `SelectFieldControllers` queued for the far pass
    /// (`PushNebulaZItem`), with their scores.
    pub queue: Vec<(f32, usize)>,
    /// The controller's `DrawFogOverlay` this frame.
    pub overlay: Option<[f32; 4]>,
    /// What the volumetric nebula draws in the nebulae's place (P6.4).
    pub replaced: crate::environment::replaced::Replaced,
}

impl FieldFrame {
    /// The fog the space camera's `DrawScene` draws the effects under
    /// (`space_scene_obj_draw.cpp:2929-2943`): in a field black, from the
    /// controller's near distance (`GetFloat2AC`) to its fog end at the
    /// camera (`FogFactor`), so that they fade out with their distance;
    /// none outside.
    #[must_use]
    pub fn effect_fog(&self) -> Option<neuron_client::engine::light::ModelFog> {
        if self.fields.enclosure == 0 {
            return None;
        }
        let n = self.nebulae.get(self.fields.controller?)?;
        Some(neuron_client::engine::light::ModelFog {
            color: 0xff00_0000,
            start: n.fog_near_now,
            end: n.fog_end_at(self.camera.to_words()),
        })
    }
}

/// [`EffectFields`] over a [`FieldFrame`] and the client's objects. An
/// object's own field is `StarSysFindNebula` at its position, which the
/// reference's game object keeps from its last update with its previous
/// field as the hint; the port asks without the hint, which differs only
/// where nebulae overlap (D1405).
pub struct FrameFields<'a> {
    /// The frame's fields.
    pub frame: &'a FieldFrame,
    /// Where the objects' positions are read.
    pub view: &'a dyn ObjectView,
}

impl EffectFields for FrameFields<'_> {
    fn controller(&self) -> Option<usize> {
        self.frame.fields.controller
    }
    fn enclosure(&self) -> i32 {
        self.frame.fields.enclosure
    }
    fn radius_sq(&self) -> f32 {
        self.frame.fields.radius_sq
    }
    fn object_field(&self, object: &crate::objects::ClientObject) -> Option<usize> {
        let p = self.view.pose(object)?.position;
        crate::environment::fields::find_nebula(
            &self.frame.nebulae,
            self.frame.options,
            [p.x, p.y, p.z],
            None,
        )
        .0
    }
    fn camera_position(&self) -> Vector {
        self.frame.camera
    }
}

/// The values of [`WalkFrame`] the space state sets each frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkState {
    /// `GenericEffectPerf` (the performance options' generic effects).
    pub generic_effect_perf: f32,
    /// The camera is the cockpit's.
    pub first_person: bool,
    /// The single-player server is paused.
    pub server_paused: bool,
    /// The `PARTICLE_LOD` option.
    pub particle_lod: bool,
}

impl Default for WalkState {
    fn default() -> Self {
        Self {
            generic_effect_perf: 1.0,
            first_person: false,
            server_paused: false,
            particle_lod: false,
        }
    }
}

/// The type table's rows as the walk reads them (one per bucket).
#[must_use]
pub fn walk_types(
    table: &[EffectTypeInfo; EFFECT_TYPE_COUNT],
) -> [EffectTypeParams; EFFECT_TYPE_BUCKETS] {
    let mut types = [EffectTypeParams {
        priority: 0.0,
        generic_priority: 0.0,
        radius: 0.0,
        visibility_offscreen: false,
        update_offscreen: false,
        run_time: 0.0,
        pbubble_near: 0.0,
        pbubble_far: 0.0,
    }; EFFECT_TYPE_BUCKETS];
    for (row, info) in types.iter_mut().zip(table) {
        *row = EffectTypeParams {
            priority: info.priority,
            generic_priority: info.generic_priority,
            radius: info.radius,
            visibility_offscreen: info.visibility_offscreen,
            update_offscreen: info.update_offscreen,
            run_time: info.run_time,
            pbubble_near: info.pbubble_near,
            pbubble_far: info.pbubble_far,
        };
    }
    types
}

impl Default for SpaceEffects {
    fn default() -> Self {
        Self {
            particles: EffectSet::default(),
            beams: EffectSet::default(),
            batch: EffectVertexBatch::default(),
            types: walk_types(&crate::effect_arch::EFFECT_TYPES),
            camera: None,
            tractor_beams: Vec::new(),
            beam_texture: None,
            walk: WalkState::default(),
            lod: None,
            field_frame: None,
            sound_frames: SoundFrames::default(),
            object_lists: std::collections::BTreeMap::new(),
            star_billboards: Vec::new(),
            #[cfg(feature = "volumetric-nebula")]
            volumes: Default::default(),
            #[cfg(feature = "volumetric-nebula")]
            volumes_refused: false,
            exterior_notes: None,
            band_pieces: Vec::new(),
            ring_pieces: Vec::new(),
            ring_dust: Vec::new(),
            exclusion_shell: None,
            asteroid_fields: Vec::new(),
            cloud_fans: (Vec::new(), None),
            billboard_notes: None,
            band_notes: None,
            cloud_notes: None,
            star_factors: (1.0, 1.0),
            suns: std::collections::BTreeMap::new(),
            sun_frame: Vec::new(),
            sun_inputs: SunInputs::default(),
            equip_lights: Vec::new(),
            flare_notes: None,
            light_db: None,
            swept: Vec::new(),
            list_swept: Vec::new(),
            player: None,
            game_lights: crate::game_light::GameLights::default(),
            light_anims: None,
            first_person: None,
        }
    }
}

/// The effects' answers about the world. The client's objects are not
/// wired yet: every effect stands free.
pub(crate) struct FreeStanding;

impl EffectHost for FreeStanding {
    fn instance_transform(&self, _instance: i32) -> Transform {
        Transform::IDENTITY
    }
    fn instance_velocity(&self, _instance: i32) -> Option<Vector> {
        None
    }
    fn watched(&self, _watch: u32) -> bool {
        false
    }
}

/// The walk's frame for a start or a kill outside the draw phase, with the
/// `PARTICLES` option `particles`.
pub(crate) fn walk_frame<'a>(
    types: &'a [EffectTypeParams; EFFECT_TYPE_BUCKETS],
    walk: WalkState,
    beam_texture: bool,
    particles: bool,
    host: &'a dyn EffectHost,
) -> WalkFrame<'a> {
    WalkFrame {
        host,
        types,
        generic_effect_perf: walk.generic_effect_perf,
        particles,
        first_person: walk.first_person,
        server_paused: walk.server_paused,
        beam_texture,
        particle_lod: walk.particle_lod,
    }
}

/// The effects' answers through the client's objects (P5.4a's
/// [`ClientObjects`] and [`ObjectView`]): an effect's watch is its client
/// object's key ([`crate::objects::GameobjKey::watch`]), alive while the view gives the object a pose; the instance
/// reads go to the view's scene (`GetInstanceTransform`, and
/// `GetInstanceUserData` then `get_velocity`). The game's particle-hiding
/// rules (the cloak and the fields) and the LOD blend keep the defaults
/// until the spawns wire them (D1405).
pub struct ObjectEffects<'a> {
    /// The client's objects.
    pub objects: &'a ClientObjects,
    /// Where their state is read.
    pub view: &'a dyn ObjectView,
    /// The LOD blend's tables and camera; `None` draws every effect whole.
    pub lod: Option<LodTable>,
    /// The space fields; `None` without them (no field rule applies, as
    /// without a field controller).
    pub fields: Option<&'a dyn EffectFields>,
}

/// The space fields the particle effects' visibility test reads (P5.8's
/// `SelectFieldControllers` globals and each object's own field from
/// `StarSysFindNebula`, stream C's `game-app::environment::fields`). A
/// field is its index in the star system's nebula list.
pub trait EffectFields {
    /// `GetSpaceFieldController`: the field the camera is in.
    fn controller(&self) -> Option<usize>;
    /// `GetSpaceFieldEnclosure`: 0 outside, 1 partly, 2 fully inside.
    fn enclosure(&self) -> i32;
    /// `GetSpaceFieldRadiusSq`.
    fn radius_sq(&self) -> f32;
    /// The object's own field (`Gameobj` slot 0x18c's answer, which the
    /// object sets from `StarSysFindNebula` in its update).
    fn object_field(&self, object: &crate::objects::ClientObject) -> Option<usize>;
    /// The camera's position (its slot 0x0c).
    fn camera_position(&self) -> Vector;
}

/// What `EffectTypeLodBlend` reads: the type table, the `[EffectLOD]` rows
/// and the frame's camera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodTable {
    /// `G_EffectTypeTable`.
    pub types: [EffectTypeInfo; EFFECT_TYPE_COUNT],
    /// `G_EffectLodTable`.
    pub lods: [EffectLodSizes; EFFECT_LOD_TABLE_ROWS],
    /// The camera's numbers.
    pub cam: LodCamera,
}

/// The bit that marks the watch of a dynamic asteroid ([`rock_watch`]). The
/// client objects' watches count up from 0 and never reach it.
const ROCK_WATCH: u32 = 1 << 31;

/// The watch of the dynamic asteroid on the engine instance `instance`
/// (`FCliDynamicAsteroidGameobj`, which the effects on it follow): the rocks
/// are the world's objects without a client object (D1729), so the watch
/// names the instance, and lives while the instance has its object. `None`
/// without an instance.
#[must_use]
pub fn rock_watch(instance: i32) -> Option<u32> {
    u32::try_from(instance).ok().map(|i| i | ROCK_WATCH)
}

/// `EffectWatchedObject`: a client object the world still has, or a dynamic
/// asteroid ([`rock_watch`]).
#[must_use]
pub fn watch_lives(watch: u32, objects: &ClientObjects, view: &dyn ObjectView) -> bool {
    if watch & ROCK_WATCH != 0 {
        return view
            .instance_object_velocity(InstanceId::from_index(watch & !ROCK_WATCH))
            .is_some();
    }
    objects
        .iter()
        .any(|(k, o)| k.watch() == watch && view.pose(o).is_some())
}

impl ObjectEffects<'_> {
    fn instance(instance: i32) -> Option<InstanceId> {
        u32::try_from(instance).ok().map(InstanceId::from_index)
    }
}

impl EffectHost for ObjectEffects<'_> {
    /// An instance that is gone answers the identity, as the engine's
    /// `GetInstanceTransform` does.
    fn instance_transform(&self, instance: i32) -> Transform {
        Self::instance(instance)
            .and_then(|i| self.view.instance_transform(i))
            .unwrap_or(Transform::IDENTITY)
    }
    fn instance_velocity(&self, instance: i32) -> Option<Vector> {
        self.view
            .instance_object_velocity(Self::instance(instance)?)
    }
    fn watched(&self, watch: u32) -> bool {
        watch_lives(watch, self.objects, self.view)
    }
    /// `FParticleEffect::UpdateVisibility`'s first part, for a watched ship
    /// or solar (bucket 1 or 2): fully cloaked (+0x140 at least 1.0; a NaN
    /// does not hide), or, with a field controller, outside every field
    /// while the camera is fully inside one, inside another field, or
    /// strictly beyond the field's radius from the camera.
    fn hides_particles(&self, watch: u32, world: Vector) -> bool {
        let Some((_, object)) = self
            .objects
            .iter()
            .find(|(k, o)| k.watch() == watch && matches!(o.kind.bucket(), 1 | 2))
        else {
            return false;
        };
        if self.view.cloak_percent(object).is_some_and(|c| c >= 1.0) {
            return true;
        }
        let Some(fields) = self.fields else {
            return false;
        };
        let Some(controller) = fields.controller() else {
            return false;
        };
        match fields.object_field(object) {
            // Outside every field while the camera is fully inside one.
            None => fields.enclosure() == 2,
            // Inside another field than the camera's.
            Some(field) if field != controller => true,
            // Strictly beyond the field's radius from the camera; each
            // difference rounded to a float, the sum on the x87.
            Some(_) => {
                let cam = fields.camera_position();
                let dx = f64::from(world.x - cam.x);
                let dy = f64::from(world.y - cam.y);
                let dz = f64::from(world.z - cam.z);
                (dz * dz + dy * dy) + dx * dx > f64::from(fields.radius_sq())
            }
        }
    }
    /// `EffectTypeLodBlend(type, camera, distance)`; the walk asks only
    /// with the `PARTICLEFX_LOD` option on.
    fn lod_blend(&self, type_id: usize, distance: f32) -> Option<f32> {
        match &self.lod {
            Some(t) => type_lod_blend(&t.types, &t.lods, type_id, t.cam, distance),
            None => Some(1.0),
        }
    }
}

impl SpaceEffects {
    /// Live effects of both kinds.
    #[must_use]
    pub fn live(&self) -> usize {
        self.particles.iter().count() + self.beams.iter().count()
    }
}

impl SpaceEffects {
    /// `GameobjSweepEffectList` on the effect list of each object the frame
    /// swept (`GameobjSubmitDraw` of an object in view whose LOD's high
    /// word is below 1, [`Self::list_swept`]): each node whose particle effect is live has the
    /// effect's head flag set (`+0x08 |= 1`) and the effect linked into its
    /// type's bucket (`EffectTypeListLink`). The sweep's other half, which
    /// unlinks and frees the nodes with nothing alive, is not ported: those
    /// nodes stay until the owner's list is cleared (D1435).
    pub fn sweep_object_lists(&mut self) {
        let swept: Vec<u32> = self.list_swept.iter().map(|k| k.watch()).collect();
        for watch in swept {
            let Some(list) = self.object_lists.get(&watch) else {
                continue;
            };
            let live: Vec<_> = list
                .nodes
                .iter()
                .filter_map(|node| node.particle)
                .filter(|&id| self.particles.get(id).is_some_and(|p| !p.base.dead()))
                .collect();
            for id in live {
                if let Some(p) = self.particles.get_mut(id) {
                    p.base.flags |= 1;
                }
                self.particles.link(id);
            }
        }
    }

    /// The lights after the seeds of the objects: one whose owner or
    /// wrapper is gone, or that was switched off, is dropped, and one is
    /// made for each new seed, at the end and in the seeds' order. A
    /// system's solars have thousands of them, so a new seed is looked for
    /// among its owner's lights only (PT146).
    fn follow_light_seeds(&mut self, objects: &ClientObjects) {
        use crate::equip_light::EquipLight;
        let seeds = &objects.light_seeds;
        let (kept, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.equip_lights)
            .into_iter()
            .partition(|l| seeds.get(&l.owner).is_some_and(|s| s.contains(&l.seed)));
        self.equip_lights = kept;
        for mut light in gone {
            light.drop_game_light(&mut self.game_lights);
        }
        // No two lights have one seed: as many lights as seeds are all.
        if self.equip_lights.len() == seeds.values().map(Vec::len).sum::<usize>() {
            return;
        }
        let Some(db) = self.light_db.clone() else {
            return;
        };
        let mut lit: HashMap<_, Vec<_>> = HashMap::new();
        for light in &self.equip_lights {
            lit.entry(light.owner).or_default().push(light.seed);
        }
        for (&key, seeds) in seeds {
            let lit = lit.entry(key).or_default();
            for seed in seeds {
                if lit.contains(seed) {
                    continue;
                }
                lit.push(*seed);
                let arch = db.records.get(&seed.arch).copied().unwrap_or_default();
                let mut light = EquipLight::new(key, *seed, arch);
                light.make_game_light(self.player == Some(key), &mut self.game_lights);
                self.equip_lights.push(light);
            }
        }
    }

    /// The running lights' part of the frame. The lights follow the
    /// objects' light wrappers ([`SpaceEffects::follow_light_seeds`]). Each
    /// light of an owner the frame swept ticks its blink by the walk's clamped `dt` (`TickDraw`) and,
    /// with the `FLASHLIGHTS` option at 1, draws its flare with the
    /// "shine" texture (`BuildGeometry`, `CliEquipLightDrawFlare`) at its
    /// world frame (its instance's transform times the hardpoint's), faded
    /// by the effects' `fog` ([`crate::equip_light::fog_flare`]).
    pub fn draw_lights<B: Backend + 'static>(
        &mut self,
        scene: &mut SceneDraw<'_, B>,
        objects: &ClientObjects,
        view: &dyn ObjectView,
        fog: Option<neuron_client::engine::light::ModelFog>,
    ) {
        self.follow_light_seeds(objects);
        if self.swept.is_empty() {
            return;
        }
        let option = scene.game_option(crate::flash_light::OPT_FLASHLIGHTS);
        let dt = scene.dt.min(0.1);
        let shine = if option == 1 {
            scene.effect_shape_frame(b"shine")
        } else {
            None
        };
        let mut batches = Vec::new();
        for light in &mut self.equip_lights {
            if !self.swept.contains(&light.owner) {
                continue;
            }
            light.tick(dt);
            let Some(shine) = shine else {
                continue;
            };
            let parent = light
                .seed
                .instance
                .and_then(|i| {
                    view.instance_transform(neuron_core::scene::InstanceId::from_index(i))
                })
                .unwrap_or(Transform::IDENTITY);
            let world = neuron_core::math::mul_transform(&parent, &light.seed.local);
            let camera = scene.camera();
            let mut batch = light.flare(&world, camera, shine, self.flare_notes.as_mut());
            if let (Some(batch), Some(fog)) = (batch.as_mut(), fog.as_ref()) {
                crate::equip_light::fog_flare(batch, camera, world.translation, fog);
            }
            batches.extend(batch);
        }
        if !batches.is_empty() {
            scene.draw_depth_tested_screen_batches(&batches);
        }
    }
}

impl SpaceEffects {
    /// `FCliEquipGameLight::Tick` after the list's tick: each running
    /// light's real light placed at the light's world frame (its
    /// instance's transform times the hardpoint's).
    pub fn place_equip_game_lights(&mut self, view: &dyn ObjectView) {
        for light in &self.equip_lights {
            let Some(id) = light.game_light else {
                continue;
            };
            let parent = light
                .seed
                .instance
                .and_then(|i| {
                    view.instance_transform(neuron_core::scene::InstanceId::from_index(i))
                })
                .unwrap_or(Transform::IDENTITY);
            let world = neuron_core::math::mul_transform(&parent, &light.seed.local);
            self.game_lights.set_world(id, &world);
        }
    }
}

impl SpaceEffects {
    /// The suns' billboards for the frame's camera (`DrawSimple`:
    /// `DrawBillboard(cam, 1, 1)`).
    #[must_use]
    pub fn star_fans(
        &self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<SceneFan> {
        if self.star_billboards.is_empty() {
            return Vec::new();
        }
        let position = camera.position();
        let orientation = camera.orientation();
        self.star_billboards
            .iter()
            .flat_map(|b| {
                b.fans(
                    position,
                    orientation,
                    self.star_factors.0,
                    self.star_factors.1,
                )
            })
            .collect()
    }
}

impl SpaceEffects {
    /// The camera is in the field controller's nebula (`G_FieldEnclosure`
    /// 1 or 2).
    fn in_field(&self) -> bool {
        self.field_frame
            .as_ref()
            .is_some_and(|f| f.fields.enclosure != 0 && f.fields.controller.is_some())
    }

    /// The suns' billboards for the backdrop pass: outside every field.
    /// In one `DrawScene` draws them after its fog overlay
    /// ([`Self::drain`]).
    fn backdrop_stars(
        &self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<SceneFan> {
        if self.in_field() {
            return Vec::new();
        }
        self.star_fans(camera)
    }

    /// The suns' own draws in a field (`FClientSolarGameobj::Slot188`'s
    /// `DrawSimple`, whole and at full strength), each at its solar's node:
    /// partly inside a nebula a far sun is drawn in the far bucket, under
    /// the fog overlay, and again by the star list after it.
    fn own_stars(
        &self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<QueuedFans> {
        let position = camera.position();
        let orientation = camera.orientation();
        self.star_billboards
            .iter()
            .filter_map(|b| {
                let (pass, key) = b.node?;
                Some(QueuedFans {
                    pass,
                    key,
                    runs: vec![FanRun {
                        fans: b.fans(position, orientation, 1.0, 1.0),
                        fog: FanFog::Keep,
                        alpha_ref: None,
                    }],
                })
            })
            .collect()
    }

    /// The owner's part of `DrawScene`'s drain (D1724): the nebulae's
    /// exteriors, the asteroid fields' band pieces, the planet rings'
    /// pieces, and in a field the suns' own draws, the fog overlay and the
    /// star list's suns.
    pub fn drain(
        &mut self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> SceneDrain {
        let in_field = self.in_field();
        let (mut queued, shell, bolts) = self.exteriors(camera);
        if in_field {
            queued.extend(self.own_stars(camera));
        }
        queued.extend(self.band_pieces.iter().cloned());
        SceneDrain {
            in_field,
            queued,
            #[cfg(feature = "volumetric-nebula")]
            volumes: self.background_volumes(),
            panels: self.ring_pieces.clone(),
            dust: self.ring_dust.clone(),
            shell,
            overlay: self.field_frame.as_ref().and_then(|f| f.overlay),
            stars: if in_field {
                self.star_fans(camera)
            } else {
                Vec::new()
            },
            bolts,
            exclusion: self
                .exclusion_shell
                .filter(|_| in_field)
                .map(neuron_client::engine::ModelId::from_index),
        }
    }

    /// The volumetric nebulae beyond the opaque scene, each at its node of
    /// the far pass.
    #[cfg(feature = "volumetric-nebula")]
    fn background_volumes(&self) -> Vec<(f32, neuron_client::render::volume::VolumeDraw)> {
        let queue = self.field_frame.as_ref().map_or(&[][..], |f| &f.queue);
        self.volumes
            .background
            .iter()
            .filter_map(|(nebula, draw)| {
                let (key, _) = queue.iter().find(|(_, i)| i == nebula)?;
                Some((*key, draw.clone()))
            })
            .collect()
    }

    /// The nebulae's exteriors (D1724): the far pass's nebulae, each a node
    /// by its score, then the field controller's unless it fully encloses
    /// the camera, each `DrawFogShell`'s fill sheets
    /// (`NebulaUpdateBoltCamera`), under the fog the draw before left, then
    /// `DrawBoltsPass`' exterior billboards (`NebulaDrawBolts`) under the
    /// nebula's own fog at alpha reference 4, both only before the camera
    /// is fully inside the fog. The nodes, the controller's shell and its
    /// billboards.
    fn exteriors(
        &mut self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> (Vec<QueuedFans>, Option<FanRun>, Option<FanRun>) {
        use crate::environment::exterior::{ExteriorNote, NebulaExterior};
        let Some(frame) = self.field_frame.as_ref() else {
            return (Vec::new(), None, None);
        };
        if !frame.options.effects || !frame.options.nebula {
            return (Vec::new(), None, None);
        }
        let mut queue = frame.queue.clone();
        queue.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut order: Vec<(Option<f32>, usize)> =
            queue.into_iter().map(|(key, i)| (Some(key), i)).collect();
        if frame.fields.enclosure != 2
            && let Some(c) = frame.fields.controller
        {
            order.push((None, c));
        }
        let block = camera.orientation_block();
        let cam_t = neuron_core::math::Transform::from_words(block);
        let cam = [block[9], block[10], block[11]];
        let mut notes = Vec::new();
        let mut queued = Vec::new();
        let (mut shell, mut bolts) = (None, None);
        for (key, i) in order {
            let Some(n) = frame.nebulae.get(i) else {
                continue;
            };
            let Some(x) = n.exterior.as_ref() else {
                continue;
            };
            let (shapes, fill) = n
                .exterior_shapes
                .as_ref()
                .map_or((&[][..], None), |(s, f)| (s.as_slice(), *f));
            let replaced = frame.replaced.of(i);
            // `DrawFogShell`: only before the camera is fully inside.
            let (sheets, faces) = if n.fog_amount < 1.0 && !replaced.sheets {
                NebulaExterior::sheets(&n.zone, cam, n.fog_color, fill)
            } else {
                (Vec::new(), None)
            };
            // `NebulaDrawBolts` classifies the zone only with anchors and
            // before the camera is fully inside.
            let in_view = !x.anchors.is_empty() && n.fog_amount < 1.0 && !replaced.bolts && {
                let centre = neuron_core::math::inverse_transform(&cam_t, n.zone.pos);
                camera.classify_sphere([centre.x, centre.y, centre.z], n.zone.radius()) >= 3
            };
            let mut note = ExteriorNote {
                zone: n.zone.nickname,
                fade: n.fog_amount,
                sheets: faces,
                in_view,
                bolts: Vec::new(),
            };
            let fog_span = n.fog_near_now - n.fog_near;
            let quads = x.bolts(
                &n.zone,
                &cam_t,
                n.fog_amount,
                fog_span,
                in_view,
                &|j| shapes.get(j).copied().flatten(),
                Some(&mut note),
            );
            notes.push(note);
            let sheets = FanRun {
                fans: quad_fans(sheets),
                fog: FanFog::Keep,
                alpha_ref: None,
            };
            let billboards = FanRun {
                fans: quad_fans(quads),
                fog: FanFog::Linear(n.exterior_fog()),
                alpha_ref: Some(4),
            };
            match key {
                Some(key) => queued.push(QueuedFans {
                    pass: neuron_client::engine::ModelPass::Far,
                    key,
                    runs: vec![sheets, billboards],
                }),
                None => (shell, bolts) = (Some(sheets), Some(billboards)),
            }
        }
        if let Some(out) = self.exterior_notes.as_mut() {
            *out = notes;
        }
        (queued, shell, bolts)
    }
}

/// An exterior's quads as fans.
fn quad_fans(quads: Vec<crate::environment::exterior::ExteriorQuad>) -> Vec<SceneFan> {
    quads
        .into_iter()
        .map(|q| SceneFan {
            texture: q.texture,
            blend: q.blend,
            vertices: (0..4)
                .map(|k| neuron_client::engine::FanVertex {
                    position: q.corners[k],
                    color: q.color,
                    uv: q.uvs[k],
                })
                .collect(),
        })
        .collect()
}

impl<B: Backend + 'static> SceneEffects<B> for SpaceEffects {
    #[cfg(feature = "volumetric-nebula")]
    fn volumes(
        &mut self,
        _camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<neuron_client::render::volume::VolumeDraw> {
        self.volumes.scene.clone()
    }
    #[cfg(feature = "volumetric-nebula")]
    fn volumes_refused(&mut self) {
        self.volumes_refused = true;
    }
    /// Without the client's objects every effect stands free.
    fn draw_phase(&mut self, scene: &mut SceneDraw<'_, B>) {
        self.draw_frame(scene, &FreeStanding);
    }
    fn backdrop_fans(
        &mut self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<SceneFan> {
        self.backdrop_stars(camera)
    }
    fn scene_drain(
        &mut self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> SceneDrain {
        self.drain(camera)
    }
    fn field_fans(
        &mut self,
        _camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> (
        Vec<SceneFan>,
        Option<neuron_client::engine::light::ModelFog>,
    ) {
        self.cloud_fans.clone()
    }
    fn asteroid_fields(
        &mut self,
        _camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<neuron_client::engine::field_mesh::AsteroidFieldDraw> {
        self.asteroid_fields.clone()
    }
}

/// The frame's space effects with the client's objects they follow: what
/// the run loop hands the engine's draw phase each frame.
pub struct SpaceScene<'a> {
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The client's objects.
    pub objects: &'a ClientObjects,
    /// Where their state is read (`Session::world_ref`).
    pub view: &'a dyn ObjectView,
    /// The player's gate tunnel while the jump carries the ship through it
    /// ([`crate::jump::Jumps::player_tunnel`]).
    pub tunnel: Option<&'a crate::environment::gate_tunnel::GateTunnel>,
    /// Whether the player's jump is in the tunnel (jump states 2 and 3,
    /// [`crate::jump::Jumps::player_in_tunnel`]), with or without a
    /// tunnel to draw.
    pub in_tunnel: bool,
}

impl<B: Backend + 'static> SceneEffects<B> for SpaceScene<'_> {
    #[cfg(feature = "volumetric-nebula")]
    fn volumes(
        &mut self,
        _camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<neuron_client::render::volume::VolumeDraw> {
        // The jump arm draws none of it.
        if self.in_tunnel {
            return Vec::new();
        }
        self.effects.volumes.scene.clone()
    }
    #[cfg(feature = "volumetric-nebula")]
    fn volumes_refused(&mut self) {
        self.effects.volumes_refused = true;
    }
    fn backdrop_fans(
        &mut self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<SceneFan> {
        self.effects.backdrop_stars(camera)
    }
    fn scene_drain(
        &mut self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> SceneDrain {
        // The jump arm draws none of it.
        if self.in_tunnel {
            return SceneDrain::default();
        }
        self.effects.drain(camera)
    }
    fn field_fans(
        &mut self,
        _camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> (
        Vec<SceneFan>,
        Option<neuron_client::engine::light::ModelFog>,
    ) {
        self.effects.cloud_fans.clone()
    }
    fn asteroid_fields(
        &mut self,
        _camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<neuron_client::engine::field_mesh::AsteroidFieldDraw> {
        self.effects.asteroid_fields.clone()
    }
    fn draw_phase(&mut self, scene: &mut SceneDraw<'_, B>) {
        // `SpaceObjDrawPass`'s jump arm: the tunnel before the effects.
        if let Some(draw) = self.tunnel.and_then(|t| t.geometry()) {
            let textures: Vec<u32> = self
                .tunnel
                .map(|t| {
                    t.layers
                        .iter()
                        .map(|l| {
                            l.texture
                                .as_deref()
                                .and_then(|name| scene.effect_shape_handle(name, 0))
                                .unwrap_or(0)
                        })
                        .collect()
                })
                .unwrap_or_default();
            scene.immediate(|im| draw_tunnel(im, &draw, &textures));
        }
        let frame = self.effects.field_frame.take();
        let fields = frame.as_ref().map(|frame| FrameFields {
            frame,
            view: self.view,
        });
        let host = ObjectEffects {
            objects: self.objects,
            view: self.view,
            lod: self.effects.lod,
            fields: fields.as_ref().map(|f| f as &dyn EffectFields),
        };
        if self.in_tunnel {
            // The jump arm draws types 0x25 and 0x1b with `[EFFECTS]` and
            // returns before the rest of `DrawScene`: no other effects and
            // no suns (`ScaleEnvironmentEffects`). The running lights keep
            // to the objects drawn, the player's ship alone.
            self.effects.sweep_object_lists();
            for type_id in TUNNEL_TYPES {
                self.effects.draw_frame_of(scene, &host, Some(type_id));
            }
            self.effects.field_frame = frame;
            self.effects
                .draw_lights(scene, self.objects, self.view, None);
            // The first-person view's own draw runs the suns' effects in
            // the tunnel too.
            if self.effects.first_person.is_some() {
                self.effects.draw_after_scene(scene, self.view);
            }
            return;
        }
        self.effects.sweep_object_lists();
        // The effects' fog, and none after them. The running lights'
        // flares, the last part of `SpaceEffectsDrawFrame`, take theirs
        // themselves.
        let fog = frame.as_ref().and_then(FieldFrame::effect_fog);
        scene.set_fog(fog);
        self.effects.draw_frame(scene, &host);
        scene.set_fog(None);
        self.effects.field_frame = frame;
        self.effects
            .draw_lights(scene, self.objects, self.view, fog);
        self.effects.draw_after_scene(scene, self.view);
    }
}

impl SpaceEffects {
    /// What a camera draws over the scene. `GameCamera`'s
    /// `ScaleEnvironmentEffects`: the suns' effects, then their flares. The
    /// first-person camera's is empty; its scene draw
    /// (`FirstPersonCameraSceneDraw`) clears the depth buffer, with the
    /// `cockpit` option on or the HUD's, then draws the suns' effects, the
    /// cockpit mesh and the flares over it.
    fn draw_after_scene<B: Backend + 'static>(
        &mut self,
        scene: &mut SceneDraw<'_, B>,
        view: &dyn ObjectView,
    ) {
        let first_person = self.first_person.take();
        let cockpit = first_person.as_ref().and_then(|f| f.cockpit.as_ref());
        if first_person.is_some() && (cockpit.is_some() || scene.game_option(OPT_HUD) != 0) {
            scene.clear_depth();
        }
        self.draw_suns(scene, view);
        if let Some(cockpit) = cockpit {
            scene.cockpit_pass(cockpit);
        }
        self.draw_sun_flares(scene);
        self.first_person = first_person;
    }

    /// `SpaceEnvFxBeginCockpitPass`: with the options 0x25, 0x24 and
    /// 0x28 on, every sun's `Draw`, or fully inside a field its zone
    /// occlusion set to 1; each `Draw` returns at once without a positive
    /// sun-effect quality. The batches go through the engine's screen pass.
    pub fn draw_suns<B: Backend + 'static>(
        &mut self,
        scene: &mut SceneDraw<'_, B>,
        view: &dyn ObjectView,
    ) {
        use crate::sun_effect::SunWorld;
        if !sun_effects_on(scene) {
            return;
        }
        let inputs = self.sun_inputs;
        let mut batches = Vec::new();
        for sun in &self.sun_frame {
            let Some(effect) = self.suns.get_mut(&sun.id) else {
                continue;
            };
            if inputs.enclosed {
                effect.zone_occlusion = 1.0;
                continue;
            }
            if inputs.quality <= 0.0 {
                continue;
            }
            let mut rays = |from: Vector, to: Vector| view.sun_ray_hits(inputs.system, from, to);
            let mut world = SunWorld {
                position: sun.position,
                radius: sun.radius,
                zone_target: sun.zone_target,
                rays: &mut rays,
                excluded: [Some(sun.id), inputs.cockpit_player],
                corona_shape: sun.corona_shape,
                spines_shape: sun.spines_shape,
            };
            batches.extend(effect.draw(scene.camera(), &mut world));
        }
        scene.draw_screen_batches(&batches);
    }

    /// `SpaceEnvFxEndCockpitPass`: with the same options, every sun's
    /// `DrawFlare(cam, 1)`.
    pub fn draw_sun_flares<B: Backend + 'static>(&mut self, scene: &mut SceneDraw<'_, B>) {
        if !sun_effects_on(scene) {
            return;
        }
        let inputs = self.sun_inputs;
        let viewport = scene.camera().viewport();
        let flares: Vec<_> = self
            .sun_frame
            .iter()
            .filter_map(|sun| {
                let effect = self.suns.get(&sun.id)?;
                effect.draw_flare(inputs.quality, viewport, 1.0, sun.flare_shape)
            })
            .collect();
        scene.draw_screen_batches(&flares);
    }
}

/// `kGameOptHud`.
const OPT_HUD: u32 = 0xa;

/// The options 0x25, 0x24 and 0x28 the suns' effects need.
fn sun_effects_on<B: Backend + 'static>(scene: &SceneDraw<'_, B>) -> bool {
    use crate::sun_effect::{OPT_EFFECTS_GROUP, OPT_SUN, OPT_SUN_EFFECTS};
    [OPT_EFFECTS_GROUP, OPT_SUN, OPT_SUN_EFFECTS]
        .iter()
        .all(|&o| scene.game_option(o) != 0)
}

/// The effect types the jump arm draws, in order
/// (`SpaceEffectsDrawFrame(cam, dt, 0x25)`, then `0x1b`).
const TUNNEL_TYPES: [usize; 2] = [0x25, 0x1b];

/// The run loop's frame of space effects: with the client's objects when
/// there is a session and a link, free-standing otherwise.
pub enum Frame<'a> {
    /// No objects to follow.
    Free(&'a mut SpaceEffects),
    /// With the client's objects.
    Objects(SpaceScene<'a>),
}

impl<B: Backend + 'static> SceneEffects<B> for Frame<'_> {
    #[cfg(feature = "volumetric-nebula")]
    fn volumes(
        &mut self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<neuron_client::render::volume::VolumeDraw> {
        match self {
            Frame::Free(effects) => SceneEffects::<B>::volumes(*effects, camera),
            Frame::Objects(space) => SceneEffects::<B>::volumes(space, camera),
        }
    }
    #[cfg(feature = "volumetric-nebula")]
    fn volumes_refused(&mut self) {
        match self {
            Frame::Free(effects) => SceneEffects::<B>::volumes_refused(*effects),
            Frame::Objects(space) => SceneEffects::<B>::volumes_refused(space),
        }
    }
    fn backdrop_fans(
        &mut self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<SceneFan> {
        match self {
            Frame::Free(effects) => effects.backdrop_stars(camera),
            Frame::Objects(space) => space.effects.backdrop_stars(camera),
        }
    }
    fn scene_drain(
        &mut self,
        camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> SceneDrain {
        match self {
            Frame::Free(effects) => effects.drain(camera),
            Frame::Objects(space) => SceneEffects::<B>::scene_drain(space, camera),
        }
    }
    fn field_fans(
        &mut self,
        _camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> (
        Vec<SceneFan>,
        Option<neuron_client::engine::light::ModelFog>,
    ) {
        match self {
            Frame::Free(effects) => effects.cloud_fans.clone(),
            Frame::Objects(space) => space.effects.cloud_fans.clone(),
        }
    }
    fn asteroid_fields(
        &mut self,
        _camera: &mut dyn neuron_client::render::appearance::Camera,
    ) -> Vec<neuron_client::engine::field_mesh::AsteroidFieldDraw> {
        match self {
            Frame::Free(effects) => effects.asteroid_fields.clone(),
            Frame::Objects(space) => space.effects.asteroid_fields.clone(),
        }
    }
    fn draw_phase(&mut self, scene: &mut SceneDraw<'_, B>) {
        match self {
            Frame::Free(effects) => effects.draw_frame(scene, &FreeStanding),
            Frame::Objects(space) => SceneEffects::<B>::draw_phase(space, scene),
        }
    }
}

/// `Win3DBlendFactor`: one, source alpha, inverse source alpha.
const BLEND_ONE: u32 = 2;
const BLEND_SRC_ALPHA: u32 = 5;
const BLEND_INV_SRC_ALPHA: u32 = 6;
/// `D3DTSS_ADDRESSU` and `D3DTSS_ADDRESSV`, and `D3DTADDRESS_WRAP`.
const TSS_ADDRESSU: u32 = 0xd;
const TSS_ADDRESSV: u32 = 0xe;
const TADDRESS_WRAP: u32 = 1;

/// `FGateTunnel::Draw`'s calls on the immediate layer (the camera already
/// applied): no culling, the depth writes as the tunnel says, blending on,
/// wrapped texture coordinates; each layer's blend (alpha for layer 0,
/// premultiplied for layer 1) and each strip its layer's texture (frame 0,
/// `textures` by layer), its vertices' coordinates, colours and positions;
/// then culling, depth writes and no blending again.
pub fn draw_tunnel<B: Backend>(
    im: &mut neuron_client::engine::SceneImmediate<'_, B>,
    draw: &crate::environment::gate_tunnel::TunnelDraw,
    textures: &[u32],
) {
    use crate::environment::gate_tunnel::TunnelBlend;
    use neuron_client::ui::immediate::{capability, primitive};
    im.disable(capability::CULL_FACE);
    im.set_depth_write(draw.write_depth);
    im.enable(capability::BLEND);
    im.set_stage_state(0, TSS_ADDRESSU, TADDRESS_WRAP);
    im.set_stage_state(0, TSS_ADDRESSV, TADDRESS_WRAP);
    let mut layer = None;
    for strip in &draw.strips {
        if layer != Some(strip.layer) {
            layer = Some(strip.layer);
            match strip.blend {
                TunnelBlend::Alpha => im.set_blend_func(BLEND_SRC_ALPHA, BLEND_INV_SRC_ALPHA),
                TunnelBlend::Premultiplied => im.set_blend_func(BLEND_ONE, BLEND_INV_SRC_ALPHA),
            }
        }
        im.bind_texture(textures.get(strip.layer).copied().unwrap_or(0));
        im.begin(primitive::TRIANGLE_STRIP);
        for v in &strip.vertices {
            im.tex_coord(v.uv[0], v.uv[1]);
            im.color4f(v.colour[0], v.colour[1], v.colour[2], v.colour[3]);
            im.vertex(v.position.x, v.position.y, v.position.z);
        }
        im.end();
    }
    im.enable(capability::CULL_FACE);
    im.set_depth_write(true);
    im.disable(capability::BLEND);
}

impl SpaceEffects {
    /// `SpaceEffectsDrawFrame(camera, frame time, -1)`: every particle
    /// bucket inside the particle pass, then the beams into one batch and
    /// its flush, with `host` answering for the world.
    pub fn draw_frame<B: Backend + 'static>(
        &mut self,
        scene: &mut SceneDraw<'_, B>,
        host: &dyn EffectHost,
    ) {
        self.draw_frame_of(scene, host, None);
    }

    /// `SpaceEffectsDrawFrame(camera, frame time, type)`: with a type below
    /// the particle types only that bucket inside the particle pass and no
    /// beams; with `None` (-1) every bucket and the beams.
    pub fn draw_frame_of<B: Backend + 'static>(
        &mut self,
        scene: &mut SceneDraw<'_, B>,
        host: &dyn EffectHost,
        only: Option<usize>,
    ) {
        if scene.game_option(OPT_EFFECTS) == 0 {
            return;
        }
        let Some(cam) = self.camera else {
            return;
        };
        scene.set_quad_material_key(name_crc32(b"effects"));
        let dt = scene.dt.min(0.1);
        let particles_on = scene.game_option(OPT_PARTICLES) != 0;
        let frame = WalkFrame {
            host,
            types: &self.types,
            generic_effect_perf: self.walk.generic_effect_perf,
            particles: particles_on,
            first_person: self.walk.first_person,
            server_paused: self.walk.server_paused,
            beam_texture: self.beam_texture.is_some(),
            particle_lod: self.walk.particle_lod,
        };
        if particles_on {
            let (set, batch) = (&mut self.particles, &mut self.batch);
            scene.particle_pass(|fx| match only {
                Some(type_id) => set.walk(type_id, dt, &cam, &frame, batch, fx),
                None => {
                    for type_id in 0..PARTICLE_TYPES {
                        set.walk(type_id, dt, &cam, &frame, batch, fx);
                    }
                }
            });
        }
        if only.is_some() {
            return;
        }
        let flush = self.beams.iter().next().is_some() && self.beam_texture.is_some();
        if flush {
            self.batch.reset();
        }
        {
            let mut fx = scene.host();
            for type_id in BEAM_TYPES {
                self.beams
                    .walk(type_id, dt, &cam, &frame, &mut self.batch, &mut fx);
            }
        }
        // The tractor beams (type 0x2d) draw at once in the walk.
        if !self.tractor_beams.is_empty()
            && let Some(texture) = scene.effect_shape_handle(crate::tractor_beam::LINE_SHAPE, 0)
        {
            scene.immediate(|im| crate::tractor_beam::draw(im, &self.tractor_beams, texture));
        }
        if flush && let Some(texture) = self.beam_texture {
            scene.flush_beams(&self.batch, &cam.view.to_words(), texture);
        }
    }
}

/// The space dust's effects ([`crate::environment::dust::DustEffects`])
/// in the space state's particle effects: `ParticleEffectCreate` and
/// `Start` on the archetype the name gives (an unknown name is reported
/// and the effect stays unstarted), the placement on the dust frame with
/// the intensity, the mark and the link (`PlaceDustEffect`), and the kill
/// and release.
pub struct DustFx<'a> {
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a crate::effect_arch::EffectArchDb,
    /// The engine's particle system.
    pub fx: &'a mut dyn crate::fx_host::FxHost,
    /// The `PARTICLES` option.
    pub particles: bool,
}

impl crate::environment::dust::DustEffects for DustFx<'_> {
    type Effect = neuron_client::render::effects::set::EffectId;

    fn create(&mut self, name: &[u8]) -> Self::Effect {
        use neuron_client::render::effects::particle::{ParticleEffect, start_particle};
        let id = self.effects.particles.insert(ParticleEffect::new(0));
        let arch = self
            .db
            .find(neuron_core::id::create_id(name))
            .map(|a| crate::effect_spawn::particle_arch(self.db, a));
        if arch.is_none() {
            self.fx.report(format!(
                "*** ERROR: no archetype found for effect named \"{}\" in space dust",
                String::from_utf8_lossy(name)
            ));
            return id;
        }
        let SpaceEffects {
            particles,
            types,
            walk,
            beam_texture,
            ..
        } = &mut *self.effects;
        let frame = walk_frame(
            types,
            *walk,
            beam_texture.is_some(),
            self.particles,
            &FreeStanding,
        );
        let _ = start_particle(particles, id, arch.as_ref(), &frame, &mut *self.fx, |p| p);
        id
    }

    fn place(&mut self, effect: &mut Self::Effect, frame: &Transform, intensity: f32) {
        use neuron_client::render::effects::set::SpaceEffect;
        let id = *effect;
        if let Some(p) = self.effects.particles.get_mut(id) {
            p.base.local = *frame;
            p.set_intensity(intensity, &mut *self.fx);
            p.base.flags |= 1;
        }
        self.effects.particles.link(id);
    }

    fn release(&mut self, effect: Self::Effect) {
        let SpaceEffects {
            particles,
            types,
            walk,
            beam_texture,
            ..
        } = &mut *self.effects;
        let frame = walk_frame(
            types,
            *walk,
            beam_texture.is_some(),
            self.particles,
            &FreeStanding,
        );
        particles.kill(effect, &frame, &mut *self.fx);
        particles.release(effect, &mut *self.fx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lights as they were followed before PT146, one search through
    /// all of them for each seed: the same lights in the same order, over
    /// seeds that come, go and are switched off and on.
    #[test]
    fn the_lights_follow_their_seeds_in_the_same_order() {
        use crate::equip_light::{EquipLight, LightSeed};
        use crate::objects::GameobjKey;
        use neuron_core::rng::CrtRand;
        let mut rand = CrtRand::default();
        let mut pick = |n: usize| usize::try_from(rand.rand()).unwrap_or(0) % n;
        let mut effects = SpaceEffects {
            light_db: Some(std::rc::Rc::default()),
            ..SpaceEffects::default()
        };
        let mut objects = ClientObjects::default();
        let mut slow: Vec<EquipLight> = Vec::new();
        let mut keys: Vec<GameobjKey> = Vec::new();
        let ship = |id| crate::objects::ClientObject {
            id,
            kind: crate::objects::ClientObjectKind::Ship,
            archetype: 0,
            handle: None,
            remote_physics: false,
        };
        for round in 0..200 {
            if round % 3 == 0 {
                keys.push(objects.register(ship(round), &()));
            }
            let key = keys[pick(keys.len())];
            let seeds = objects.light_seeds.entry(key).or_default();
            match pick(5) {
                0 if !seeds.is_empty() => {
                    seeds.remove(pick(seeds.len()));
                }
                1 => {
                    objects.light_seeds.remove(&key);
                }
                2 if !seeds.is_empty() => {
                    // Off and on again: at the end, with new draws.
                    let mut again = seeds.remove(0);
                    again.period_rand += 1;
                    seeds.push(again);
                }
                _ => {
                    for equip in 0..4 {
                        seeds.push(LightSeed {
                            equip,
                            arch: 0,
                            instance: None,
                            local: Transform::IDENTITY,
                            // Now and then one seed twice.
                            period_rand: i32::try_from(pick(3)).unwrap_or(0),
                            phase_rand: 0,
                        });
                    }
                }
            }
            slow.retain(|l| {
                let seeds = objects.light_seeds.get(&l.owner);
                seeds.is_some_and(|s| s.contains(&l.seed))
            });
            for (&key, seeds) in &objects.light_seeds {
                for seed in seeds {
                    if !slow.iter().any(|l| l.owner == key && l.seed == *seed) {
                        slow.push(EquipLight::new(key, *seed, Default::default()));
                    }
                }
            }
            effects.follow_light_seeds(&objects);
            let lights =
                |l: &[EquipLight]| -> Vec<_> { l.iter().map(|l| (l.owner, l.seed)).collect() };
            assert_eq!(lights(&effects.equip_lights), lights(&slow), "{round}");
        }
        assert!(slow.len() > 100, "{}", slow.len());
    }

    /// `GameobjSweepEffectList` on a swept object's list: its live particle
    /// effect gets the head flag and is linked; a dead one and an unswept
    /// object's are left alone.
    #[test]
    fn a_swept_objects_live_particles_get_the_head_flag() {
        use crate::objects::{ClientObject, ClientObjectKind, ClientObjects};
        use neuron_client::render::effects::particle::ParticleEffect;
        let mut objects = ClientObjects::default();
        let ship = |id| ClientObject {
            id,
            kind: ClientObjectKind::Ship,
            archetype: 0,
            handle: None,
            remote_physics: false,
        };
        let swept = objects.register(ship(1), &());
        let other = objects.register(ship(2), &());
        let mut effects = SpaceEffects::default();
        let live = effects.particles.insert(ParticleEffect::new(3));
        let dead = effects.particles.insert(ParticleEffect::new(3));
        if let Some(p) = effects.particles.get_mut(dead) {
            p.base.flags |= 2;
        }
        let unswept = effects.particles.insert(ParticleEffect::new(3));
        let node = |id| crate::effect_spawn::Companion {
            particle: Some(id),
            ..crate::effect_spawn::Companion::default()
        };
        effects.object_lists.insert(
            swept.watch(),
            crate::effect_spawn::EffectList {
                nodes: vec![node(live), node(dead)],
            },
        );
        effects.object_lists.insert(
            other.watch(),
            crate::effect_spawn::EffectList {
                nodes: vec![node(unswept)],
            },
        );
        effects.list_swept = vec![swept];
        effects.sweep_object_lists();
        let flags = |id| {
            effects
                .particles
                .get(id)
                .map(|p| (p.base.flags, p.base.linked))
        };
        assert_eq!(flags(live), Some((1, true)));
        assert_eq!(flags(dead), Some((2, false)));
        assert_eq!(flags(unswept), Some((0, false)));
        assert_eq!(
            effects
                .particles
                .bucket(3)
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            vec![live]
        );
    }

    /// D1724: the run loop's frame draws the nebulae's exteriors in its
    /// drain, as the space state's own effects do: the field
    /// controller's fill sheets and its `nebext` note, with the second
    /// sheet's alpha the refined `FaceB`, unclamped above 1.
    #[test]
    fn the_run_loops_frame_draws_the_nebula_exteriors() {
        use crate::environment::exterior::{ExteriorShape, NebulaExterior};
        use neuron_client::render::ff::device::RecordingBackend;
        let mut zone = game_sim::data::zone::Zone::new(1);
        zone.nickname = 7;
        zone.pos = Vector {
            x: 0.0,
            y: 0.0,
            z: -5000.0,
        };
        zone.size = Vector {
            x: 1000.0,
            y: 1000.0,
            z: 1000.0,
        };
        let mut n = crate::environment::fields::SpaceNebula::new(zone, 100.0, 0.0);
        n.fog_amount = 0.0;
        n.exterior = Some(NebulaExterior::new(
            Vec::new(),
            crate::environment::nebula::Exterior::default(),
            0.0,
        ));
        let fill = ExteriorShape {
            texture: 1,
            uv: [0.0, 0.0, 1.0, 1.0],
            has_alpha: true,
        };
        n.exterior_shapes = Some((Vec::new(), Some(fill)));
        let mut effects = SpaceEffects::default();
        effects.field_frame = Some(FieldFrame {
            replaced: Default::default(),
            nebulae: vec![n],
            fields: crate::environment::fields::SpaceFields {
                controller: Some(0),
                ..Default::default()
            },
            options: crate::environment::fields::FieldOptions {
                effects: true,
                nebula: true,
            },
            camera: Vector::ZERO,
            queue: Vec::new(),
            overlay: None,
        });
        effects.exterior_notes = Some(Vec::new());
        let mut camera = crate::cameras::StillCamera::new((640, 480));
        let drain = SceneEffects::<RecordingBackend>::scene_drain(
            &mut Frame::Free(&mut effects),
            &mut camera,
        );
        assert!(!drain.in_field && drain.queued.is_empty());
        assert_eq!(drain.shell.unwrap().fans.len(), 2, "both sheets");
        let notes = effects.exterior_notes.take().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].zone, 7);
        // `FaceA` from the fast inverse square root's look (not quite on
        // the axis), `FaceB` refined above 1.
        let [face_a, face_b] = notes[0].sheets.unwrap();
        assert!(face_a > 0.0 && face_a < 1.0, "{face_a}");
        assert_eq!(face_b, 4.0);
        assert!(!notes[0].in_view, "no anchors");

        // A far sun: outside the field its solar's draw alone, in the
        // backdrop; partly inside, at its node under the overlay and again
        // by the star list, with the controller's factors.
        let shape = neuron_client::engine::StarShape {
            texture: 1,
            has_alpha: false,
            uv: [0.0, 0.0, 1.0, 1.0],
        };
        let far = neuron_client::engine::ModelPass::Far;
        effects.star_billboards = vec![crate::star_sphere::StarBillboard {
            position: [0.0, 0.0, -50000.0],
            star: crate::star_sphere::StarSphere {
                radius: 100.0,
                glow: crate::star_sphere::StarGlowDesc {
                    scale: 2.0,
                    ..Default::default()
                },
                ..Default::default()
            },
            glow_shape: Some(shape),
            center_shape: None,
            node: Some((far, 2.5e9)),
        }];
        effects.star_factors = (0.25, 1.75);
        let mut frame = |effects: &mut SpaceEffects, enclosure| {
            effects.field_frame.as_mut().unwrap().fields.enclosure = enclosure;
            SceneEffects::<RecordingBackend>::scene_drain(&mut Frame::Free(effects), &mut camera)
        };
        let drain = frame(&mut effects, 0);
        assert!(drain.queued.is_empty() && drain.stars.is_empty());
        let drain = frame(&mut effects, 1);
        assert_eq!(drain.queued.len(), 1);
        assert_eq!((drain.queued[0].pass, drain.queued[0].key), (far, 2.5e9));
        let own = &drain.queued[0].runs[0].fans[0].vertices;
        let list = &drain.stars[0].vertices;
        assert_eq!((own[0].color[3], list[0].color[3]), (1.0, 0.25));
        let reach = |v: &[neuron_client::engine::FanVertex]| {
            v.iter().map(|v| v.position[0].abs()).fold(0.0, f32::max)
        };
        assert!(reach(list) > reach(own) * 1.7, "the list's is larger");
        // Its solar not drawn (`SUN` off): the list alone.
        effects.star_billboards[0].node = None;
        let drain = frame(&mut effects, 1);
        assert!(drain.queued.is_empty());
        assert_eq!(drain.stars.len(), 1);
    }

    /// `DrawScene`'s fog around the effects: black, from the field
    /// controller's near distance to its fog end at the camera, while the
    /// camera is in it, partly or fully; none outside.
    #[test]
    fn the_effects_fade_to_black_in_a_nebula() {
        let mut zone = game_sim::data::zone::Zone::new(1);
        zone.shape = game_sim::data::zone::ZoneShape::Ellipsoid;
        zone.size = Vector::new(1.0e6, 1.0e6, 1.0e6);
        let mut n = crate::environment::fields::SpaceNebula::new(zone, 100.0, 0.0);
        n.fog_color = [0.5, 0.25, 0.125];
        n.fog_near_now = 20.0;
        n.fog_far = 2000.0;
        let mut frame = FieldFrame {
            replaced: Default::default(),
            nebulae: vec![n],
            fields: crate::environment::fields::SpaceFields {
                controller: Some(0),
                ..Default::default()
            },
            options: crate::environment::fields::FieldOptions {
                effects: true,
                nebula: true,
            },
            camera: Vector::ZERO,
            queue: Vec::new(),
            overlay: None,
        };
        assert_eq!(frame.effect_fog(), None, "outside");
        for enclosure in [1, 2] {
            frame.fields.enclosure = enclosure;
            let fog = frame.effect_fog().expect("in the nebula");
            assert_eq!(fog.color, 0xff00_0000);
            assert_eq!((fog.start, fog.end), (20.0, 2000.0));
        }
        frame.fields.controller = None;
        assert_eq!(frame.effect_fog(), None);
    }

    /// A host whose objects are all gone.
    struct NoObjects;

    impl EffectHost for NoObjects {
        fn instance_transform(&self, _instance: i32) -> Transform {
            Transform::IDENTITY
        }
        fn instance_velocity(&self, _instance: i32) -> Option<Vector> {
            None
        }
        fn watched(&self, _watch: u32) -> bool {
            false
        }
    }

    /// A host that has the object `.0` and no other.
    struct Watching(u32);

    impl EffectHost for Watching {
        fn instance_transform(&self, _instance: i32) -> Transform {
            Transform::IDENTITY
        }
        fn instance_velocity(&self, _instance: i32) -> Option<Vector> {
            None
        }
        fn watched(&self, watch: u32) -> bool {
            watch == self.0
        }
    }

    /// D1416: a one-shot left on an instance of an object that is gone (no
    /// list holds it, as a splash on a struck missile) is put in the world
    /// where the last walk saw it, so its freeze finds no instance; an
    /// effect watching a live record is left alone.
    #[test]
    fn a_gone_objects_one_shot_is_put_in_the_world() {
        let mut effects = SpaceEffects::default();
        let mut orphan = ParticleEffect::new(13);
        let seen = Transform::new(
            neuron_core::math::Matrix::IDENTITY,
            Vector::new(1.0, 2.0, 3.0),
        );
        orphan.base.attach(Some(338), 2110, Transform::IDENTITY);
        orphan.base.last_world = Some(seen);
        let orphan = effects.particles.insert(orphan);
        let mut kept = ParticleEffect::new(13);
        kept.base.attach(Some(7), 12, Transform::IDENTITY);
        let kept = effects.particles.insert(kept);
        effects.prune_object_lists(&|w| w == 7, &Watching(7), &mut crate::fx_host::no_fx());
        let base = &effects.particles.get(orphan).expect("the one-shot").base;
        assert_eq!((base.instance, base.watch), (-1, None));
        assert_eq!(base.local.translation, seen.translation);
        let base = &effects.particles.get(kept).expect("the live one").base;
        assert_eq!((base.instance, base.watch), (12, Some(7)));
        // Its freeze now finds nothing to recurse on.
        effects
            .particles
            .get_mut(orphan)
            .expect("the one-shot")
            .base
            .freeze_to_world(&NoObjects);
    }

    /// PT80: an effect on an instance whose client record is still held
    /// while the world no longer has its object (a munition ended on its
    /// hit) is put in the world as well, so the walk's freeze of the
    /// effect once it is out of view finds no gone object (D1404).
    #[test]
    fn a_held_records_gone_object_frees_its_effects() {
        let mut effects = SpaceEffects::default();
        let mut effect = ParticleEffect::new(13);
        let seen = Transform::new(
            neuron_core::math::Matrix::IDENTITY,
            Vector::new(4.0, 5.0, 6.0),
        );
        effect.base.attach(Some(394), 2286, Transform::IDENTITY);
        effect.base.last_world = Some(seen);
        let id = effects.particles.insert(effect);
        // The record 394 is live, but the world has no object for it.
        effects.prune_object_lists(&|w| w == 394, &NoObjects, &mut crate::fx_host::no_fx());
        let base = &mut effects.particles.get_mut(id).expect("the effect").base;
        assert_eq!((base.instance, base.watch), (-1, None));
        assert_eq!(base.local.translation, seen.translation);
        base.freeze_to_world(&NoObjects);
    }

    #[test]
    fn the_walk_reads_the_type_table() {
        let types = walk_types(&crate::effect_arch::EFFECT_TYPES);
        let first = crate::effect_arch::EFFECT_TYPES[0];
        assert_eq!(types[0].radius, first.radius);
        assert_eq!(types[0].run_time, first.run_time);
        let last = crate::effect_arch::EFFECT_TYPES[EFFECT_TYPE_BUCKETS - 1];
        assert_eq!(types[EFFECT_TYPE_BUCKETS - 1].priority, last.priority);
    }

    /// D1438: the walk and the LOD blend read the effect types and LOD rows
    /// the data loaded (`effect_types.ini`: `EFT_EXPLOSION_LARGE`'s radius
    /// 500 and run time 20 over the seeds' 100 and 15), not the seeds.
    #[test]
    fn the_walk_reads_the_loaded_effect_types() {
        let surface = neuron_client::ui::widescreen::Surface::default();
        let mut app = crate::space_state::SpaceApp::new(surface, 1);
        let large = crate::effect_arch::effect_type_index(b"EFT_EXPLOSION_LARGE");
        assert_eq!(app.effects.types[large].radius, 100.0, "the seed");
        let mut db = crate::effect_arch::EffectArchDb::default();
        db.types[large].radius = 500.0;
        db.types[large].run_time = 20.0;
        db.lods[1].max_lod_screen_size = 7.0;
        app.weapon_data.effects = std::rc::Rc::new(db);
        let _ = app.cameras.switch_mode(b"player");
        app.refresh_effect_camera();
        assert_eq!(app.effects.types[large].radius, 500.0);
        assert_eq!(app.effects.types[large].run_time, 20.0);
        let lod = app.effects.lod.as_ref().expect("the player camera");
        assert_eq!(lod.types[large].radius, 500.0);
        assert_eq!(lod.lods[1].max_lod_screen_size, 7.0);
    }

    #[test]
    fn the_space_controller_hands_its_camera_to_the_effects() {
        let surface = neuron_client::ui::widescreen::Surface::default();
        let mut app = crate::space_state::SpaceApp::new(surface, 1);
        app.refresh_effect_camera();
        assert!(app.effects.camera.is_none(), "no camera is active");
        let _ = app.cameras.switch_mode(b"player");
        app.refresh_effect_camera();
        let cam = app.effects.camera.expect("the player camera");
        let active = app.cameras.active_camera().expect("active");
        assert_eq!(cam.z_near, active.camera.z_near);
        assert_eq!(cam.plane_x, active.camera.plane_x);
    }

    #[test]
    fn no_objects_watch_nothing_and_place_at_the_origin() {
        use game_sim::object::world::WorldConfig;
        let world = game_sim::object::World::new(
            std::sync::Arc::new(game_sim::data::config::GameData::default()),
            WorldConfig::default(),
        );
        let objects = ClientObjects::default();
        let host = ObjectEffects {
            objects: &objects,
            view: &world,
            lod: None,
            fields: None,
        };
        assert!(!host.watched(1));
        assert_eq!(host.instance_velocity(-1), None);
        assert_eq!(host.instance_velocity(0), None);
        assert_eq!(host.instance_transform(-1), Transform::IDENTITY);
    }

    #[test]
    fn a_new_set_holds_nothing() {
        let effects = SpaceEffects::default();
        assert_eq!(effects.live(), 0);
        assert!(effects.camera.is_none());
    }

    #[test]
    fn a_fully_cloaked_ship_hides_its_particles() {
        use crate::objects::{ClientObject, ClientObjectKind, ObjectPose};
        struct Cloaked(f32);
        impl ObjectView for Cloaked {
            fn pose(&self, _: &ClientObject) -> Option<ObjectPose> {
                Some(ObjectPose {
                    position: Vector::ZERO,
                    orientation: neuron_core::math::Matrix::IDENTITY,
                    radius: 1.0,
                    type_bits: None,
                    vibe: None,
                })
            }
            fn cloak_percent(&self, _: &ClientObject) -> Option<f32> {
                Some(self.0)
            }
        }
        let object = |id, kind| ClientObject {
            id,
            kind,
            archetype: 0,
            handle: None,
            remote_physics: false,
        };
        for (cloak, hidden) in [(1.0, true), (0.99, false), (f32::NAN, false)] {
            let view = Cloaked(cloak);
            let mut objects = ClientObjects::default();
            let ship = objects.register(object(5, ClientObjectKind::Ship), &view);
            let loot = objects.register(object(6, ClientObjectKind::Loot), &view);
            let host = ObjectEffects {
                objects: &objects,
                view: &view,
                lod: None,
                fields: None,
            };
            assert_eq!(
                host.hides_particles(ship.watch(), Vector::ZERO),
                hidden,
                "cloak {cloak}"
            );
            assert!(
                !host.hides_particles(loot.watch(), Vector::ZERO),
                "only ships and solars"
            );
        }
    }

    #[test]
    fn the_field_rules_hide_particles_across_fields() {
        use crate::objects::{ClientObject, ClientObjectKind, ObjectPose};
        struct Plain;
        impl ObjectView for Plain {
            fn pose(&self, _: &ClientObject) -> Option<ObjectPose> {
                None
            }
        }
        struct Fields {
            controller: Option<usize>,
            enclosure: i32,
            object: Option<usize>,
        }
        impl EffectFields for Fields {
            fn controller(&self) -> Option<usize> {
                self.controller
            }
            fn enclosure(&self) -> i32 {
                self.enclosure
            }
            fn radius_sq(&self) -> f32 {
                100.0
            }
            fn object_field(&self, _: &ClientObject) -> Option<usize> {
                self.object
            }
            fn camera_position(&self) -> Vector {
                Vector::ZERO
            }
        }
        let mut objects = ClientObjects::default();
        let ship = objects.register(
            ClientObject {
                id: 5,
                kind: ClientObjectKind::Ship,
                archetype: 0,
                handle: None,
                remote_physics: false,
            },
            &Plain,
        );
        let hides = |f: Fields, at: Vector| {
            ObjectEffects {
                objects: &objects,
                view: &Plain,
                lod: None,
                fields: Some(&f),
            }
            .hides_particles(ship.watch(), at)
        };
        let near = Vector::new(0.0, 0.0, 10.0);
        let far = Vector::new(0.0, 0.0, 10.5);
        let f = |controller, enclosure, object| Fields {
            controller,
            enclosure,
            object,
        };
        assert!(!hides(f(None, 2, None), near), "no field controller");
        assert!(
            hides(f(Some(1), 2, None), near),
            "outside while the camera is inside"
        );
        assert!(
            !hides(f(Some(1), 1, None), near),
            "the camera only partly inside"
        );
        assert!(hides(f(Some(1), 2, Some(0)), near), "another field");
        assert!(
            !hides(f(Some(1), 2, Some(1)), near),
            "at the radius exactly"
        );
        assert!(hides(f(Some(1), 2, Some(1)), far), "beyond the radius");
    }
}
