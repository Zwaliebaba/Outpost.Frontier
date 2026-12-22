//! The engine calls the client's model loaders make
//! (`MiscUtilLoadEngineInstance` and its kin, work package P5.9): the
//! material cache of `client_cliobj.cpp` (`FCliMaterialEntry`, keyed by the
//! path's name CRC and counted), `Archetype::Load` over an open archive,
//! and the scene engine's archetypes, instances and animation scripts.
//!
//! The calls are made on [`EngineInstances`], the engine's parts they
//! touch borrowed apart from the UI and the sound
//! ([`Engine::instances`], [`Engine::with_ui_sound_and_instances`]), so a
//! game step can hold all three.
//!
//! The material cache's entry holds the groups its archive's libraries
//! loaded; its last release unloads them, and the engine's teardown
//! unloads those of the entries left (`FlushMaterialCache`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use neuron_core::anim::AnimScript;
use neuron_core::hash::name_crc32;
use neuron_core::math::Transform;
use neuron_core::scene::{ArchetypeId, InstanceId};
use neuron_core::vfs::{FileSystem, FsDesc, Host, UtfFileSystem};

use super::scene_host::{
    RenderSide, SceneDeformHost, SharedAnimation, SharedDeformables, SharedLinks, SharedScene,
    pull_bones,
};
use super::{AnimationsId, CharacterBody, DeformableId, DeformablePlay, EngineError};
use super::{ArchiveLoad, Engine, Loaded, apply_extents, load_libraries};
use crate::render::deformable::{
    AimDesc, DeformInstance, DeformServices, Deformable, LodDesc, PartDesc,
};
use crate::render::ff::device::Backend;
use crate::render::mesh::vmesh::SharedRegistry;
use crate::render::stack::StackDeform;
use crate::ui::shape::ShapeTextures;

/// A material cache entry (`FCliMaterialEntry*`), named by its path's CRC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct MaterialEntry(u32);

impl MaterialEntry {
    /// The entry the cache keeps for `path`.
    #[must_use]
    pub fn of_path(path: &[u8]) -> Self {
        MaterialEntry(name_crc32(path))
    }

    /// The path's name CRC (`+0x00`).
    #[must_use]
    pub fn path_crc(self) -> u32 {
        self.0
    }
}

/// One cached entry: the groups its archive's libraries loaded, and its
/// count.
#[derive(Default)]
pub(super) struct CachedMaterial {
    load: ArchiveLoad,
    groups: Loaded,
    refs: i32,
}

/// The material cache (`GMaterialCacheByCrc`).
#[derive(Default)]
pub(super) struct MaterialCache {
    entries: BTreeMap<u32, CachedMaterial>,
}

/// `GetFileSysPath`'s buffer (`0x100` characters).
const FILE_SYS_PATH: usize = 0x100;

/// The engine's parts the instance calls touch, borrowed.
pub struct EngineInstances<'a, B: Backend + 'static> {
    /// The sound manager's reverb ([`Engine::shared_reverb`]).
    pub(super) reverb: Rc<super::sound::SharedReverb>,
    pub(super) scene: &'a SharedScene,
    pub(super) links: &'a SharedLinks,
    pub(super) animation: &'a SharedAnimation,
    pub(super) render: &'a Rc<RefCell<RenderSide<B>>>,
    pub(super) registry: &'a SharedRegistry,
    pub(super) data: Option<&'a Host>,
    pub(super) material_cache: &'a mut MaterialCache,
    /// The engine's room scene list ([`Engine::set_room_scene`]).
    pub(super) room_scene: &'a std::cell::RefCell<super::RoomScene>,
    /// The deformable component, its host and the models it made: a base's
    /// characters are made while its location changes, through these.
    pub(super) deform: &'a mut Deformable,
    pub(super) deform_host: &'a mut SceneDeformHost,
    pub(super) deformables: &'a SharedDeformables,
    /// The flashlights' "shine" and "bulb" records
    /// ([`EngineInstances::load_flashlight_textures`]).
    pub(super) flashlight_textures: &'a mut (Option<u32>, Option<u32>),
}

/// The scene engine and its animation system, shared (`NeuronRuntime::Engine`
/// and `NeuronRuntime::Anim` as a scene script's objects call them): a
/// clone stays valid while the engine lives, so an object attached to a
/// script's entity can hold one.
#[derive(Clone)]
pub struct SceneHandle {
    scene: SharedScene,
    animation: SharedAnimation,
}

impl SceneHandle {
    /// A handle on `scene` and `animation`.
    pub(super) fn new(scene: SharedScene, animation: SharedAnimation) -> Self {
        Self { scene, animation }
    }

    /// A handle on a scene engine of its own, with a new animation system
    /// (for hosts and tests that have no [`Engine`]).
    #[must_use]
    pub fn of_scene(scene: neuron_core::scene::Engine) -> Self {
        Self::new(Rc::new(RefCell::new(scene)), Rc::default())
    }
}

impl std::fmt::Debug for SceneHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SceneHandle")
    }
}

impl PartialEq for SceneHandle {
    /// The same engine.
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.scene, &other.scene)
    }
}

impl SceneHandle {
    /// `f` on the scene engine (a hardpoint summary's walk).
    pub fn with_scene<R>(&self, f: impl FnOnce(&neuron_core::scene::Engine) -> R) -> R {
        f(&self.scene.borrow())
    }

    /// `IHardpoint::ConnectHardpoints(a, key_a, b, key_b)`: `b` joined to
    /// `a` at the hardpoints of those name CRCs; 0 on success (see
    /// [`neuron_core::scene::connect_hardpoints`]).
    pub fn connect_hardpoints(
        &self,
        a: Option<InstanceId>,
        crc_a: u32,
        b: Option<InstanceId>,
        crc_b: u32,
    ) -> u32 {
        neuron_core::scene::connect_hardpoints(&mut self.scene.borrow_mut(), a, crc_a, b, crc_b)
    }

    /// `IEngine::DestroyInstance`.
    pub fn destroy_instance(&self, instance: InstanceId) {
        self.scene.borrow_mut().destroy_instance(instance);
    }

    /// `IEngine::CreateJoint(parent, child, payload)`: `child` joined to
    /// `parent` by the joint; false when either is missing or `child`
    /// has a parent already.
    pub fn create_joint(
        &self,
        parent: Option<InstanceId>,
        child: Option<InstanceId>,
        payload: &neuron_core::scene::JointPayload,
    ) -> bool {
        self.scene.borrow_mut().create_joint(parent, child, payload)
    }

    /// `IEngine::DestroyJoint(parent, child)`: `child` taken off its
    /// parent; true when it was joined (the reference's 1).
    pub fn destroy_joint(&self, child: Option<InstanceId>) -> bool {
        self.scene.borrow_mut().destroy_joint(child)
    }

    /// `IEngine::GetInstancePosition` (the origin for -1).
    #[must_use]
    pub fn instance_position(&self, instance: Option<InstanceId>) -> neuron_core::math::Vector {
        self.scene.borrow().instance_position(instance)
    }

    /// `IEngine::GetInstanceOrientation` (the identity for -1).
    #[must_use]
    pub fn instance_orientation(&self, instance: Option<InstanceId>) -> neuron_core::math::Matrix {
        self.scene.borrow().instance_orientation(instance)
    }

    /// `IEngine::SetInstancePosition`.
    pub fn set_instance_position(
        &self,
        instance: Option<InstanceId>,
        position: neuron_core::math::Vector,
    ) {
        self.scene
            .borrow_mut()
            .set_instance_position(instance, position);
    }

    /// `IEngine::SetInstanceOrientation`.
    pub fn set_instance_orientation(
        &self,
        instance: Option<InstanceId>,
        rows: &neuron_core::math::Matrix,
    ) {
        self.scene
            .borrow_mut()
            .set_instance_orientation(instance, rows);
    }

    /// `IEngine::UpdateInstance(instance, flags, 0)`.
    pub fn update_instance(&self, instance: Option<InstanceId>, flags: u32) {
        self.scene.borrow_mut().update_instance(instance, flags);
    }

    /// `IAnimation2::MixerWalk(instance, dt)`: the playbacks bound under
    /// `instance` advanced by `dt` and written to the scene; their channel
    /// events have no sink (a room prop registers none).
    pub fn mixer_walk(&self, instance: Option<InstanceId>, dt: f32) {
        let mut scene = self.scene.borrow_mut();
        let _ = self.animation.borrow_mut().mixer_walk(
            &mut scene,
            neuron_core::scene::MixerKey::of(instance),
            dt,
        );
    }

    /// `IAnimation2::PlayScript(script, root, name, 0, 0)`: the playback,
    /// `None` (-1) when the script has no such animation.
    pub fn play_script(
        &self,
        script: &std::sync::Arc<AnimScript>,
        root: Option<InstanceId>,
        name: &[u8],
    ) -> Option<u32> {
        let scene = self.scene.borrow();
        self.animation
            .borrow_mut()
            .play_script(&scene, script, root, name, 0, 0)
    }

    /// `IAnimation2::EvalPlayback(id, flags, start, speed, blend, scale,
    /// factor, 0)`.
    #[allow(clippy::too_many_arguments)]
    pub fn eval_playback(
        &self,
        id: u32,
        flags: u32,
        start: f32,
        speed: f32,
        blend: f32,
        scale: f32,
        factor: f32,
    ) -> u32 {
        let scene = self.scene.borrow();
        self.animation
            .borrow_mut()
            .eval_playback(&scene, id, flags, start, speed, blend, scale, factor, None)
    }

    /// `IAnimation2::StopPlayback`.
    pub fn stop_playback(&self, id: u32) {
        let scene = self.scene.borrow();
        self.animation.borrow_mut().stop_playback(&scene, id);
    }

    /// `IAnimation2::DestroyScript` on a playback.
    pub fn destroy_playback(&self, id: u32) {
        let scene = self.scene.borrow();
        self.animation.borrow_mut().destroy_script(&scene, id);
    }
}

impl<B: Backend + 'static> Engine<B> {
    /// The shared scene and animation (`SceneHandle`).
    #[must_use]
    pub fn scene_handle(&self) -> SceneHandle {
        SceneHandle {
            scene: self.scene.clone(),
            animation: self.animation.clone(),
        }
    }

    /// The instance calls' parts of the engine.
    pub fn instances(&mut self) -> EngineInstances<'_, B> {
        EngineInstances {
            reverb: Rc::clone(&self.sound.reverb),
            scene: &self.scene,
            links: &self.links,
            animation: &self.animation,
            render: &self.render,
            registry: &self.registry,
            data: self.data.as_ref(),
            material_cache: &mut self.material_cache,
            room_scene: &self.room_scene,
            deform: &mut self.deform,
            deform_host: &mut self.deform_host,
            deformables: &self.deformables,
            flashlight_textures: &mut self.flashlight_textures,
        }
    }
}

impl<B: Backend + 'static> EngineInstances<'_, B> {
    /// The sound manager's reverb, shared ([`Engine::shared_reverb`]).
    #[must_use]
    pub fn shared_reverb(&self) -> Rc<super::sound::SharedReverb> {
        Rc::clone(&self.reverb)
    }

    /// A character's body ([`Engine::create_character_deformable`]): each
    /// body part's mesh (body, head, left hand, right hand; `None` leaves it
    /// out), each of sixteen levels opened by its file; `low_lod`
    /// (`low_character_lod`) skips level 0 and lets the parts after the
    /// body compose three levels' bones instead of two.
    ///
    /// # Errors
    ///
    /// The deformable component could not make it.
    pub fn create_character_deformable(
        &mut self,
        meshes: &[Option<Vec<u8>>; 4],
        low_lod: bool,
    ) -> Result<CharacterBody, EngineError> {
        let data = self
            .data
            .cloned()
            .ok_or_else(|| EngineError::Open(String::new()))?;
        let (flags, child_limit) = if low_lod { (2, 3) } else { (0, 2) };
        let mut desc: Vec<PartDesc> = Vec::new();
        let mut owner = Vec::new();
        for (index, mesh) in meshes.iter().enumerate() {
            let Some(path) = mesh.as_ref().filter(|m| !m.is_empty()) else {
                continue;
            };
            desc.push(PartDesc {
                lod_count: 16,
                lods: vec![LodDesc::default(); 16],
                path: Some(path.clone()),
                flags,
                lod_limit: if index == 0 { u32::MAX } else { child_limit },
            });
            owner.push(index);
        }
        let mut open = |d: &PartDesc| -> Option<Box<dyn FileSystem>> {
            let p = d.path.clone()?;
            UtfFileSystem::open(&data, &FsDesc::read(&p).with_implementation(b"UTF"))
                .ok()
                .map(|fs| Box::new(fs) as Box<dyn FileSystem>)
        };
        let index = self.deformables.borrow().len();
        let made = {
            let mut side = self.render.borrow_mut();
            self.deform_host.set_current(Some(index));
            let mut services = StackDeform::new(&mut side.stack, &mut *self.deform_host);
            self.deform
                .create(&mut desc, 0, 0, &mut open, &mut services)
        };
        self.deform_host.set_current(None);
        self.links.borrow_mut().take_made();
        apply_extents(self.scene, self.links);
        let instance = made.map_err(|_| EngineError::Deformable(String::new()))?;
        self.deformables.borrow_mut().push(Some(instance));
        self.deform_host.characters.insert(index);
        let mut body = CharacterBody {
            id: DeformableId::new(index),
            counts: [0; 4],
            fractions: [[0.0; 16]; 4],
        };
        for (d, &part) in desc.iter().zip(&owner) {
            body.counts[part] = d.lod_count;
            for (slot, lod) in d.lods.iter().enumerate().take(16) {
                body.fractions[part][slot] = lod.fraction;
            }
        }
        Ok(body)
    }

    /// `IDeformable::SetPosePos`, `SetPoseOri` and `SetHeight`, those
    /// given, in that order ([`Engine::set_deformable_pose`]).
    pub fn set_deformable_pose(
        &mut self,
        id: DeformableId,
        pos: Option<&[f32; 3]>,
        orient: Option<&[f32; 9]>,
        height: Option<f32>,
    ) {
        let mut models = self.deformables.borrow_mut();
        let Some(Some(instance)) = models.get_mut(id.index()) else {
            return;
        };
        let mut side = self.render.borrow_mut();
        self.deform_host.set_current(Some(id.index()));
        let mut services = StackDeform::new(&mut side.stack, &mut *self.deform_host);
        if let Some(p) = pos {
            instance.set_pose_pos(p, &mut services);
        }
        if let Some(o) = orient {
            instance.set_pose_ori(o, &mut services);
        }
        if let Some(h) = height {
            instance.set_height(h, &mut services);
        }
        drop(services);
        drop(side);
        self.deform_host.set_current(None);
        // The body's instance updated (`UpdateInstance`) and its bones
        // handed their world transforms, as the engine's
        // `IInstanceTransform` calls give the bone runtimes: what the
        // script DEFORMABLE's `AdvanceTime` makes of a moved pose (D1713).
        let root = u32::try_from(instance.first_bone())
            .ok()
            .map(InstanceId::from_index);
        let mut scene = self.scene.borrow_mut();
        scene.update_instance(root, 0);
        pull_bones(instance, &scene);
    }

    /// A character body's walk ([`Engine::walk_character`]) while a base's
    /// location changes; what the body's sinks forward goes nowhere (no
    /// character body is listened to). False without the model.
    pub fn walk_character(&mut self, id: DeformableId, dt: f32) -> bool {
        let listed = self
            .deformables
            .borrow()
            .get(id.index())
            .and_then(Option::as_ref)
            .is_some_and(|i| !i.list.is_empty());
        let mut events = Vec::new();
        let walked = super::scene_host::walk_deformable(
            self.scene,
            self.animation,
            self.deformables,
            &mut self.deform_host.names,
            &mut events,
            id.index(),
            dt,
        );
        if !listed {
            return walked;
        }
        let mut models = self.deformables.borrow_mut();
        if let Some(Some(instance)) = models.get_mut(id.index()) {
            let mut side = self.render.borrow_mut();
            self.deform_host.set_current(Some(id.index()));
            let mut services = StackDeform::new(&mut side.stack, &mut *self.deform_host);
            let _ = instance.list_count(&mut services);
            self.deform_host.set_current(None);
        }
        true
    }

    /// `IDeformable::Destroy` ([`Engine::destroy_deformable`]).
    pub fn destroy_deformable(&mut self, id: DeformableId) {
        let taken = self
            .deformables
            .borrow_mut()
            .get_mut(id.index())
            .and_then(Option::take);
        self.deform_host.characters.remove(&id.index());
        self.deform_host.ui_bodies.remove(&id.index());
        let Some(instance) = taken else {
            return;
        };
        let mut side = self.render.borrow_mut();
        self.deform_host.set_current(Some(id.index()));
        let mut services = StackDeform::new(&mut side.stack, &mut *self.deform_host);
        self.deform.destroy(instance, &mut services);
        self.deform_host.set_current(None);
    }

    /// `LoadFlashlightTextures` (the gameflow base's entry): `fx\efx.txm`
    /// loaded, its "bulb" and "shine" records taken (`FindTextureByCrc`, a
    /// reference each) and the group garbage-collected at once. Records
    /// already held are released first.
    pub fn load_flashlight_textures(&mut self) {
        self.release_flashlight_textures();
        let Some(data) = self.data else {
            return;
        };
        let mut side = self.render.borrow_mut();
        let mut shapes = super::StackShapes::new(&mut side.stack, data);
        let group = shapes.load_group(b"fx\\efx.txm");
        let mut take = |name: &[u8]| {
            let record = shapes.find(name);
            if let Some(r) = record {
                shapes.add_ref(r);
            }
            record
        };
        let bulb = take(b"bulb");
        let shine = take(b"shine");
        if let Some(g) = group {
            shapes.garbage_collect(g);
        }
        *self.flashlight_textures = (shine, bulb);
    }

    /// `ReleaseFlashlightTextures` (the gameflow base's exit): both records
    /// released.
    pub fn release_flashlight_textures(&mut self) {
        let (shine, bulb) = std::mem::take(&mut *self.flashlight_textures);
        let Some(data) = self.data else {
            return;
        };
        let mut side = self.render.borrow_mut();
        let mut shapes = super::StackShapes::new(&mut side.stack, data);
        for record in [bulb, shine].into_iter().flatten() {
            shapes.release(record);
        }
    }

    /// Whether the flashlights' records are held.
    #[must_use]
    pub fn flashlight_textures_loaded(&self) -> (bool, bool) {
        (
            self.flashlight_textures.0.is_some(),
            self.flashlight_textures.1.is_some(),
        )
    }

    /// Whether an interface control draws the body in its own pass
    /// ([`crate::ui::tree::DrawHost::draw_deformable`]) instead of the
    /// frame's deformable pass.
    pub fn set_deformable_ui(&mut self, id: DeformableId, ui: bool) {
        if ui {
            self.deform_host.ui_bodies.insert(id.index());
        } else {
            self.deform_host.ui_bodies.remove(&id.index());
        }
    }

    /// The animations of an `.anm` file of the data (`OpenScript`,
    /// [`Engine::load_animations`]): the script and the names of its
    /// animations. A file is read once: opened again, it gives the script
    /// it gave before, so the bases and the comm, which each keep a
    /// database of the characters' animations, hold them once.
    ///
    /// # Errors
    ///
    /// The file does not open or holds no `Animation` node.
    pub fn load_animations(
        &mut self,
        path: &[u8],
    ) -> Result<(AnimationsId, Vec<Vec<u8>>), EngineError> {
        let lossy = |p: &[u8]| String::from_utf8_lossy(p).into_owned();
        let names = |script: &neuron_core::anim::AnimScript| {
            script.entries().map(|(_, e)| e.name.clone()).collect()
        };
        if let Some(handle) = self.deform_host.file_script(path)
            && let Some(script) = self.deform_host.script(handle)
        {
            return Ok((AnimationsId(handle as usize), names(script)));
        }
        let mut fs = self
            .open_file(path)
            .ok_or_else(|| EngineError::Open(lossy(path)))?;
        let script = neuron_core::anim::AnimScript::open(&mut fs)
            .map_err(|e| EngineError::Animation(format!("{}: {e:?}", lossy(path))))?
            .ok_or_else(|| EngineError::Animation(format!("{}: no animations", lossy(path))))?;
        let names = names(&script);
        let handle = self
            .deform_host
            .add_file_script(path, std::sync::Arc::new(script));
        Ok((AnimationsId(handle as usize), names))
    }

    /// `IDeformable::Play` (`PlayInstanceAnim`, [`Engine::play_deformable`]):
    /// the animation `name` of `animations` played on the model's skeleton
    /// under its root bone and put on the model's list. The playback
    /// handle.
    ///
    /// # Errors
    ///
    /// No such model or script; the script has no such animation, or it
    /// did not start.
    pub fn play_deformable(
        &mut self,
        id: DeformableId,
        animations: AnimationsId,
        name: &[u8],
        play: &DeformablePlay,
    ) -> Result<u32, EngineError> {
        let script = u32::try_from(animations.0).unwrap_or(0);
        if self.deform_host.script(script).is_none() {
            return Err(EngineError::Animation(
                "no such animation script".to_owned(),
            ));
        }
        let anim = self.deform_host.names.intern(name);
        let mut models = self.deformables.borrow_mut();
        let Some(Some(instance)) = models.get_mut(id.index()) else {
            return Err(EngineError::Animation(
                "no such deformable model".to_owned(),
            ));
        };
        let mut side = self.render.borrow_mut();
        self.deform_host.set_current(Some(id.index()));
        let mut services = StackDeform::new(&mut side.stack, &mut *self.deform_host);
        let handle = instance.play(
            script,
            anim,
            play.time,
            play.blend.to_bits(),
            play.speed,
            play.scale.to_bits(),
            play.flags,
            play.twist,
            0,
            &mut services,
        );
        drop(services);
        self.deform_host.set_current(None);
        if handle == -1 {
            return Err(EngineError::Animation(format!(
                "{} did not start",
                String::from_utf8_lossy(name)
            )));
        }
        Ok(handle.cast_unsigned())
    }

    /// `IDeformable::GetListCount` (slot 26): the model's list after a
    /// sweep, `None` without the model.
    pub fn deformable_list_count(&mut self, id: DeformableId) -> Option<usize> {
        let mut models = self.deformables.borrow_mut();
        let Some(Some(instance)) = models.get_mut(id.index()) else {
            return None;
        };
        let mut side = self.render.borrow_mut();
        self.deform_host.set_current(Some(id.index()));
        let mut services = StackDeform::new(&mut side.stack, &mut *self.deform_host);
        let count = instance.list_count(&mut services);
        drop(services);
        self.deform_host.set_current(None);
        Some(count)
    }

    /// `IDeformable::DestroyHandle` (slot 10): the model's animation with
    /// the playback handle stops and leaves its list.
    pub fn destroy_deformable_motion(&mut self, id: DeformableId, handle: u32) {
        let mut models = self.deformables.borrow_mut();
        let Some(Some(instance)) = models.get_mut(id.index()) else {
            return;
        };
        let mut side = self.render.borrow_mut();
        self.deform_host.set_current(Some(id.index()));
        let mut services = StackDeform::new(&mut side.stack, &mut *self.deform_host);
        instance.destroy_handle(handle.cast_signed(), &mut services);
        drop(services);
        self.deform_host.set_current(None);
    }

    /// `IAnimation2::RegisterHandle` (`on`) or `HasAnyHandle` of a part
    /// ([`Engine::block_animation_part`]).
    pub fn block_animation_part(&mut self, part: InstanceId, on: bool) {
        let mut animation = self.animation.borrow_mut();
        if on {
            animation.register_handle(part.index());
        } else {
            animation.has_any_handle(part.index());
        }
    }

    /// `f` on the model with its services, the model current for them;
    /// `None` without the model.
    fn with_deformable<R>(
        &mut self,
        id: DeformableId,
        f: impl FnOnce(&mut DeformInstance, &mut dyn DeformServices) -> R,
    ) -> Option<R> {
        let mut models = self.deformables.borrow_mut();
        let instance = models.get_mut(id.index())?.as_mut()?;
        let mut side = self.render.borrow_mut();
        self.deform_host.set_current(Some(id.index()));
        let mut services = StackDeform::new(&mut side.stack, &mut *self.deform_host);
        let out = f(instance, &mut services);
        drop(services);
        self.deform_host.set_current(None);
        Some(out)
    }

    /// `IDeformable::StartAim` ([`Engine::start_deformable_aim`]).
    ///
    /// # Errors
    ///
    /// No such model, or the aim did not start.
    pub fn start_deformable_aim(
        &mut self,
        id: DeformableId,
        desc: &AimDesc,
        play_extra: u32,
    ) -> Result<u32, EngineError> {
        let node = self
            .with_deformable(id, |instance, services| {
                instance.start_aim(desc, play_extra, services)
            })
            .ok_or_else(|| EngineError::Animation("no such deformable model".to_owned()))?;
        u32::try_from(node).map_err(|_| EngineError::Animation("the aim did not start".to_owned()))
    }

    /// The targets of an aim event ([`Engine::set_deformable_aim_targets`]).
    pub fn set_deformable_aim_targets(
        &mut self,
        id: DeformableId,
        node: u32,
        position: [f32; 3],
        orientation: [f32; 9],
    ) {
        if let Some(Some(instance)) = self.deformables.borrow_mut().get_mut(id.index())
            && let Some(event) = instance.aim_mut(node)
        {
            event.set_targets(position, orientation);
        }
    }

    /// `IDeformable::StopAim` ([`Engine::stop_deformable_aim`]).
    pub fn stop_deformable_aim(&mut self, id: DeformableId, node: u32) {
        let _ = self.with_deformable(id, |instance, services| instance.stop_aim(node, services));
    }

    /// A deformable model's bounding sphere (`GetBoundSphere`,
    /// [`Engine::deformable_bounds`]).
    pub fn deformable_bounds(&mut self, id: DeformableId) -> Option<(f32, [f32; 3])> {
        let models = self.deformables.borrow();
        let instance = models.get(id.index())?.as_ref()?;
        instance.bound_sphere(&mut self.deform.meshes)
    }

    /// `IDeformable::GetFirstBone`: the body's root bone instance
    /// ([`Engine::deformable_root`]).
    #[must_use]
    pub fn deformable_root(&self, id: DeformableId) -> Option<InstanceId> {
        let models = self.deformables.borrow();
        let instance = models.get(id.index())?.as_ref()?;
        u32::try_from(instance.first_bone())
            .ok()
            .map(InstanceId::from_index)
    }
}

impl<B: Backend + 'static> Engine<B> {
    /// The count of the cache's entry, if it holds one.
    #[must_use]
    pub fn material_entry_refs(&self, entry: MaterialEntry) -> Option<i32> {
        self.material_cache.entries.get(&entry.0).map(|e| e.refs)
    }

    /// One more count on the cache's entry (a part detached from a model
    /// keeps the model's material files, [`Engine::detach_model_part`]);
    /// nothing for an entry the cache does not hold.
    pub(super) fn add_material_entry_ref(&mut self, entry: MaterialEntry) {
        if let Some(cached) = self.material_cache.entries.get_mut(&entry.0) {
            cached.refs += 1;
        }
    }

    /// `FlushMaterialCache` at the teardown: every entry's groups handed
    /// to the engine's own list, which the teardown unloads next.
    pub(super) fn flush_material_cache(&mut self) {
        let mut loaded = self.loaded.borrow_mut();
        for (_, cached) in std::mem::take(&mut self.material_cache.entries) {
            let g = cached.groups;
            loaded.meshes.extend(g.meshes);
            loaded.materials.extend(g.materials);
            loaded.animations.extend(g.animations);
            loaded.textures.extend(g.textures);
        }
    }
}

impl<B: Backend + 'static> EngineInstances<'_, B> {
    /// [`Engine::set_room_scene`] through the shared list.
    pub fn set_room_scene(&mut self, scene: super::RoomScene) {
        *self.room_scene.borrow_mut() = scene;
    }

    /// The shared scene and animation (`SceneHandle`).
    #[must_use]
    pub fn scene_handle(&self) -> SceneHandle {
        SceneHandle {
            scene: self.scene.clone(),
            animation: self.animation.clone(),
        }
    }

    /// An archive of the data opened by its path
    /// (`DAEngine_create_filesystem`), if it opens.
    #[must_use]
    pub fn open_file(&self, path: &[u8]) -> Option<UtfFileSystem> {
        UtfFileSystem::open(self.data?, &FsDesc::read(path).with_implementation(b"UTF")).ok()
    }

    /// `ResolveMaterialEntryFromFs(fs, path, force_apply, -1)`: the cache's
    /// entry for `path`, which gains a count, or a new one loaded from
    /// `fs`'s libraries (none loaded: no entry); with `force_apply` the
    /// entry's material group is verified and its textures resolved, hit
    /// or new. The texture group argument only matters below the perf
    /// option's full texture quality, which the port does not set.
    pub fn resolve_material_entry_from_fs(
        &mut self,
        fs: UtfFileSystem,
        path: &[u8],
        force_apply: bool,
    ) -> Option<MaterialEntry> {
        self.resolve_material_entry_with(path, force_apply, |_| Some(fs))
    }

    /// `ResolveMaterialEntry(path, force_apply, -1)`: as
    /// [`Engine::resolve_material_entry_from_fs`], opening `path` for a new
    /// entry; an archive that does not open leaves an empty entry in the
    /// cache, which is returned.
    pub fn resolve_material_entry(
        &mut self,
        path: &[u8],
        force_apply: bool,
    ) -> Option<MaterialEntry> {
        self.resolve_material_entry_with(path, force_apply, |engine| engine.open_file(path))
    }

    fn resolve_material_entry_with(
        &mut self,
        path: &[u8],
        force_apply: bool,
        open: impl FnOnce(&Self) -> Option<UtfFileSystem>,
    ) -> Option<MaterialEntry> {
        let crc = name_crc32(path);
        if let Some(entry) = self.material_cache.entries.get_mut(&crc) {
            entry.refs += 1;
        } else {
            let mut entry = CachedMaterial {
                refs: 1,
                ..CachedMaterial::default()
            };
            if let Some(fs) = open(self) {
                let load = load_libraries(self.render, self.registry, &mut entry.groups, fs);
                if load.textures.is_none()
                    && load.materials.is_none()
                    && !load.animations
                    && entry.groups.meshes.is_empty()
                {
                    return None;
                }
                entry.load = load;
            }
            self.material_cache.entries.insert(crc, entry);
        }
        if force_apply && let Some(group) = self.material_cache.entries[&crc].load.materials {
            let mut side = self.render.borrow_mut();
            side.stack.with_batcher(|b, s| {
                b.library_mut().apply_verify_group(s, group.cast_signed());
                b.library_mut()
                    .resolve_textures_group(s, group.cast_signed(), 0.0);
            });
        }
        Some(MaterialEntry(crc))
    }

    /// `ReleaseMaterialEntrySlot`: one count less; the last unloads the
    /// entry's groups and takes it out of the cache. The count left, -1
    /// for an entry the cache does not hold.
    pub fn release_material_entry(&mut self, entry: MaterialEntry) -> i32 {
        let Some(cached) = self.material_cache.entries.get_mut(&entry.0) else {
            return -1;
        };
        cached.refs -= 1;
        let left = cached.refs;
        if left <= 0
            && let Some(cached) = self.material_cache.entries.remove(&entry.0)
        {
            self.unload_entry(cached);
        }
        left
    }

    /// `DestroyMaterialEntryResources`: the entry's groups unloaded,
    /// meshes, materials and material animations before the textures.
    fn unload_entry(&mut self, cached: CachedMaterial) {
        let mut side = self.render.borrow_mut();
        let stack = &mut side.stack;
        let mut groups = cached.groups;
        for list in std::mem::take(&mut groups.meshes) {
            self.registry.borrow_mut().unload_library(stack, list);
        }
        for group in std::mem::take(&mut groups.materials) {
            stack.with_batcher(|b, s| b.library_mut().delete_group(s, group.cast_signed()));
        }
        if let Some(animations) = stack.shading.animations.as_mut() {
            for group in std::mem::take(&mut groups.animations) {
                animations.unload_group(group);
            }
        }
        let (textures, mut pipeline) = stack.shading.texture_parts();
        for group in std::mem::take(&mut groups.textures) {
            textures.garbage_collect(group, &mut pipeline);
        }
    }

    /// `f` on the scene engine (for a read such as a hardpoint summary).
    pub fn with_scene<R>(&self, f: impl FnOnce(&neuron_core::scene::Engine) -> R) -> R {
        f(&self.scene.borrow())
    }

    /// `IAnimation2::PlayScript(script, root, name, 0, 0)`: the playback,
    /// `None` (-1) when the script has no such animation.
    pub fn play_script(
        &mut self,
        script: &std::sync::Arc<AnimScript>,
        root: Option<InstanceId>,
        name: &[u8],
    ) -> Option<u32> {
        let scene = self.scene.borrow();
        self.animation
            .borrow_mut()
            .play_script(&scene, script, root, name, 0, 0)
    }

    /// `IAnimation2::EvalPlayback(id, flags, start, speed, blend, scale,
    /// factor, 0)`.
    #[allow(clippy::too_many_arguments)]
    pub fn eval_playback(
        &mut self,
        id: u32,
        flags: u32,
        start: f32,
        speed: f32,
        blend: f32,
        scale: f32,
        factor: f32,
    ) -> u32 {
        let scene = self.scene.borrow();
        self.animation
            .borrow_mut()
            .eval_playback(&scene, id, flags, start, speed, blend, scale, factor, None)
    }

    /// `IEngine::FindArchetype` by name: the archetype named `name` (its
    /// name CRC), taking a reference.
    pub fn find_archetype(&mut self, name: &[u8]) -> Option<ArchetypeId> {
        self.scene.borrow_mut().find_archetype(name_crc32(name))
    }

    /// `Archetype::Load(fs, &handle, null)`: the archetype named by the
    /// archive's own path, found (taking a reference) or made from it.
    /// The reference answers true either way; `None` is its -1 handle.
    pub fn load_archetype(&mut self, fs: &mut UtfFileSystem) -> Option<ArchetypeId> {
        let path = fs.file_sys_path(FILE_SYS_PATH);
        if let Some(found) = self.find_archetype(&path) {
            return Some(found);
        }
        let made = self
            .scene
            .borrow_mut()
            .create_archetype_handle(&path, Some(fs))
            .ok()
            .flatten();
        self.links.borrow_mut().take_made();
        made
    }

    /// `IEngine::CreateInstance(archetype, 0)`.
    pub fn create_instance(&mut self, archetype: ArchetypeId) -> Option<InstanceId> {
        self.links.borrow_mut().take_made();
        let instance = self.scene.borrow_mut().create_instance(archetype);
        self.links.borrow_mut().take_made();
        apply_extents(self.scene, self.links);
        instance
    }

    /// `IEngine::ReleaseHandle`.
    pub fn release_archetype(&mut self, archetype: ArchetypeId) -> u32 {
        self.scene.borrow_mut().release_handle(archetype)
    }

    /// `IEngine::SetInstanceMatrix` (nothing for -1).
    pub fn set_instance_matrix(&mut self, instance: Option<InstanceId>, transform: &Transform) {
        self.scene
            .borrow_mut()
            .set_instance_matrix(instance, transform);
    }

    /// `IEngine::UpdateInstance(instance, flags, 0)` (nothing for -1).
    pub fn update_instance(&mut self, instance: Option<InstanceId>, flags: u32) {
        self.scene.borrow_mut().update_instance(instance, flags);
    }

    /// `IEngine::DestroyInstance`.
    pub fn destroy_instance(&mut self, instance: InstanceId) {
        self.scene.borrow_mut().destroy_instance(instance);
    }

    /// `IAnimation2::OpenScript(fs)`: the archive's animation script,
    /// `None` for the reference's -1 (no `Animation` node, or a malformed
    /// one).
    #[must_use]
    pub fn open_anim_script(fs: &mut dyn FileSystem) -> Option<AnimScript> {
        AnimScript::open(fs).ok().flatten()
    }
}
