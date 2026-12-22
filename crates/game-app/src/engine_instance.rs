//! The client's engine instances of model files (`misc_util.cpp`'s
//! `MiscUtilLoadEngineInstance`, `anim_script_set.cpp`'s `FAnimScriptSet`;
//! work package P5.9), shared by the room props and characters and by the
//! space objects (P5.4b). Its calls take no room or object types: the
//! caller hands the file, the extra material files, and where the script
//! names and material entries go.

use neuron_client::engine::{
    CharacterBody, DeformableId, Engine, EngineInstances, MaterialEntry, SceneHandle,
};
use neuron_client::render::ff::device::Backend;
use std::sync::Arc;

use neuron_core::anim::AnimScript;
use neuron_core::math::{Matrix, Transform, Vector};
use neuron_core::scene::{ArchetypeId, InstanceId};

use game_sim::data::Reports;
use game_sim::object::bounds::HardpointSummary;

/// The source file the loader's warnings name (`kMiscUtilCpp`).
const MISC_UTIL_CPP: &str = "Client\\cmn\\MiscUtil.cpp";

/// At most this many extra material files (`ResolveMaterialEntryList`'s
/// `Max`).
const MAX_EXTRA_MATERIALS: usize = 5;

/// A named-script table (`FAnimScriptSet`): the script and, in its order,
/// each name and its duration.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptSet {
    /// `+0x0c`: the script, `None` for -1.
    pub script: Option<Arc<AnimScript>>,
    /// `+0x04`: the names.
    pub names: Vec<Vec<u8>>,
    /// `+0x08`: each name's `GetNamedDuration` (0 where the port's answers
    /// none, D48).
    pub durations: Vec<f32>,
}

impl ScriptSet {
    /// `FAnimScriptSet::Load(script)`: the script taken, and its names in
    /// `EnumScriptNames` order (ascending by name CRC) with their
    /// durations; the count.
    pub fn load(&mut self, script: Option<Arc<AnimScript>>) -> usize {
        if let Some(s) = &script {
            self.names = s.entries().map(|(_, e)| e.name.clone()).collect();
            self.durations = self
                .names
                .iter()
                .map(|n| s.named_duration(n).unwrap_or(0.0))
                .collect();
        }
        self.script = script;
        self.names.len()
    }

    /// `FAnimScriptSet::Play(root, index)`: `PlayScript` of the name at
    /// `index` on the script under `root`; -1 (`None`) without a script.
    pub fn play(
        &self,
        engine: &mut dyn InstanceEngine,
        root: Option<InstanceId>,
        index: usize,
    ) -> Option<u32> {
        let script = self.script.as_ref()?;
        engine.play_script(script, root, self.names.get(index)?)
    }

    /// `FAnimScriptSet::Find`: the index of `name` (exact bytes), if any.
    #[must_use]
    pub fn find(&self, name: &[u8]) -> Option<usize> {
        self.names.iter().position(|n| n == name)
    }
}

/// What [`load_engine_instance`] made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadedInstance {
    /// The instance, `None` for the reference's -1.
    pub instance: Option<InstanceId>,
    /// `*OutHandle`: the archetype's handle, as found or loaded (its
    /// reference already released).
    pub archetype: Option<ArchetypeId>,
    /// The engine knew the archetype already.
    pub found: bool,
    /// The file did not open.
    pub missing: bool,
    /// For a fresh load, whether the file's own material entry and each
    /// extra one resolved (kept by the caller or released).
    pub materials: Option<Vec<bool>>,
}

/// The engine calls an object that owns a model makes, which the client's
/// engine answers ([`Engine`]); a caller without an engine passes none.
pub trait InstanceEngine {
    /// [`load_engine_instance`].
    fn load_instance(
        &mut self,
        file: &[u8],
        scripts: Option<&mut ScriptSet>,
        material_paths: &[Vec<u8>],
        entries: Option<&mut Vec<Option<MaterialEntry>>>,
        reports: &mut Reports,
    ) -> LoadedInstance;
    /// `SetInstanceMatrix(instance, transform)`, then
    /// `UpdateInstance(instance, 0, 0)`; nothing for -1.
    fn place_instance(&mut self, instance: Option<InstanceId>, transform: &Transform);
    /// `DestroyInstance`.
    fn destroy_instance(&mut self, instance: InstanceId);
    /// `ResolveMaterialEntry(path, true, -1)`: a reference to the material
    /// library `path` carries, loaded the first time; `None` for a file
    /// without one (no engine).
    fn resolve_material_entry(&mut self, _path: &[u8]) -> Option<MaterialEntry> {
        None
    }
    /// `ReleaseMaterialEntrySlot` on a non-null entry.
    fn release_material_entry(&mut self, entry: MaterialEntry);
    /// `HardpointSummary::analyze_instance`: every hardpoint of the tree
    /// under `instance` (none for -1).
    fn hardpoints(&mut self, instance: Option<InstanceId>) -> HardpointSummary;
    /// `GetInstanceTransform`: the instance's world transform.
    fn instance_transform(&mut self, instance: Option<InstanceId>) -> Transform;
    /// `GetInstanceName`: the instance's name, empty for none.
    fn instance_name(&mut self, _instance: Option<InstanceId>) -> Vec<u8> {
        Vec::new()
    }
    /// `PlayScript(script, root, name, 0, 0)`: the playback, -1 (`None`)
    /// for a name the script lacks.
    fn play_script(
        &mut self,
        script: &Arc<AnimScript>,
        root: Option<InstanceId>,
        name: &[u8],
    ) -> Option<u32>;
    /// `EvalPlayback(id, flags, start, speed, blend, scale, factor, 0)`.
    #[allow(clippy::too_many_arguments)]
    fn eval_playback(
        &mut self,
        id: u32,
        flags: u32,
        start: f32,
        speed: f32,
        blend: f32,
        scale: f32,
        factor: f32,
    ) -> u32;
    /// The shared scene and animation, which a scene script's objects
    /// keep (none for an engine that has no scene).
    fn scene_handle(&self) -> Option<SceneHandle> {
        None
    }
    /// `IHardpoint::ConnectHardpoints(a, key_a, b, key_b)` by the names'
    /// CRCs: 0 when joined (1 without an engine, as for `a`'s hardpoint
    /// missing).
    fn connect_hardpoints(
        &mut self,
        a: Option<InstanceId>,
        name_a: &[u8],
        b: Option<InstanceId>,
        name_b: &[u8],
    ) -> u32 {
        let handle = self.scene_handle();
        handle.map_or(1, |h| {
            h.connect_hardpoints(
                a,
                neuron_core::hash::name_crc32(name_a),
                b,
                neuron_core::hash::name_crc32(name_b),
            )
        })
    }
    /// `IEngine::CreateJoint(parent, child, payload)`: false without an
    /// engine, as for a missing instance.
    fn create_joint(
        &mut self,
        parent: Option<InstanceId>,
        child: Option<InstanceId>,
        payload: &neuron_core::scene::JointPayload,
    ) -> bool {
        self.scene_handle()
            .is_some_and(|h| h.create_joint(parent, child, payload))
    }
    /// A character's body ([`Engine::create_character_deformable`]); none
    /// for an engine without deformables.
    fn create_character(
        &mut self,
        _meshes: &[Option<Vec<u8>>; 4],
        _low_lod: bool,
    ) -> Option<CharacterBody> {
        None
    }
    /// `IDeformable::SetPosePos`, `SetPoseOri` and `SetHeight`, those
    /// given ([`Engine::set_deformable_pose`]).
    fn set_character_pose(
        &mut self,
        _body: DeformableId,
        _pos: Option<&[f32; 3]>,
        _orient: Option<&[f32; 9]>,
        _height: Option<f32>,
    ) {
    }
    /// `IDeformable::GetFirstBone`: the body's root bone instance, -1
    /// (`None`) for none.
    fn character_root(&self, _body: DeformableId) -> Option<InstanceId> {
        None
    }
    /// `IDeformable::GetListCount`: the body's list after a sweep, `None`
    /// for no body.
    fn character_list_count(&mut self, _body: DeformableId) -> Option<usize> {
        None
    }
    /// `IDeformable::GetBoundSphere`: the body's radius and centre, `None`
    /// for none.
    fn character_bounds(&mut self, _body: DeformableId) -> Option<(f32, [f32; 3])> {
        None
    }
    /// `IDeformable::Destroy`.
    fn destroy_character(&mut self, _body: DeformableId) {}
    /// Whether an interface control draws the body in its own pass (the
    /// comm's talking head) instead of the frame's deformable pass.
    fn set_character_ui(&mut self, _body: DeformableId, _ui: bool) {}
    /// The sound manager's reverb (`SetEaxPreview`, `GetEaxPreview`), which
    /// the scene scripts' scene objects set and read; none without a sound
    /// manager.
    fn scene_reverb(&self) -> Option<std::rc::Rc<neuron_client::engine::sound::SharedReverb>> {
        None
    }
    /// An `.anm` file's animations loaded (`OpenScript`): the script and
    /// its animations' names; `None` when the file does not load.
    fn load_character_animations(
        &mut self,
        _path: &[u8],
    ) -> Option<(neuron_client::engine::AnimationsId, Vec<Vec<u8>>)> {
        None
    }
    /// `IDeformable::Play` (slot 7): the animation `name` of `animations`
    /// played on the body; the playback handle, `None` when it did not
    /// start.
    fn play_character_motion(
        &mut self,
        _body: DeformableId,
        _animations: neuron_client::engine::AnimationsId,
        _name: &[u8],
        _play: &neuron_client::engine::DeformablePlay,
    ) -> Option<u32> {
        None
    }
    /// `IDeformable::DestroyHandle` (slot 10): the body's playback stopped.
    fn stop_character_motion(&mut self, _body: DeformableId, _handle: u32) {}
    /// `IAnimation2::RegisterHandle` (`on`) or `HasAnyHandle` of a part: it
    /// is blocked against aims, or no longer.
    fn block_part(&mut self, _part: InstanceId, _on: bool) {}
    /// `IDeformable::StartAim` (slot 11): the aim's node, `None` when it
    /// did not start.
    fn start_character_aim(
        &mut self,
        _body: DeformableId,
        _desc: &neuron_client::engine::AimDesc,
        _transition: f32,
    ) -> Option<u32> {
        None
    }
    /// The target the aim follows, moved.
    fn set_character_aim(
        &mut self,
        _body: DeformableId,
        _node: u32,
        _pos: [f32; 3],
        _orient: [f32; 9],
    ) {
    }
    /// `IDeformable::StopAim` (slot 12).
    fn stop_character_aim(&mut self, _body: DeformableId, _node: u32) {}
    /// `FCharacterObject::Update`'s walk of the body by `dt` seconds
    /// ([`neuron_client::engine::Engine::walk_character`]); whether the
    /// body was there to walk.
    fn walk_character(&mut self, _body: DeformableId, _dt: f32) -> bool {
        false
    }
    /// The room the frames that follow draw
    /// ([`neuron_client::engine::Engine::set_room_scene`]).
    fn set_room_scene(&mut self, _scene: neuron_client::engine::RoomScene) {}
    /// `LoadFlashlightTextures` and `ReleaseFlashlightTextures` (the
    /// gameflow base's entry and exit).
    fn load_flashlight_textures(&mut self) {}
    fn release_flashlight_textures(&mut self) {}
}

impl<B: Backend + 'static> InstanceEngine for EngineInstances<'_, B> {
    fn set_room_scene(&mut self, scene: neuron_client::engine::RoomScene) {
        EngineInstances::set_room_scene(self, scene);
    }
    fn load_flashlight_textures(&mut self) {
        EngineInstances::load_flashlight_textures(self);
    }
    fn release_flashlight_textures(&mut self) {
        EngineInstances::release_flashlight_textures(self);
    }
    fn create_character(
        &mut self,
        meshes: &[Option<Vec<u8>>; 4],
        low_lod: bool,
    ) -> Option<CharacterBody> {
        self.create_character_deformable(meshes, low_lod).ok()
    }
    fn set_character_pose(
        &mut self,
        body: DeformableId,
        pos: Option<&[f32; 3]>,
        orient: Option<&[f32; 9]>,
        height: Option<f32>,
    ) {
        self.set_deformable_pose(body, pos, orient, height);
    }
    fn character_root(&self, body: DeformableId) -> Option<InstanceId> {
        self.deformable_root(body)
    }
    fn character_list_count(&mut self, body: DeformableId) -> Option<usize> {
        EngineInstances::deformable_list_count(self, body)
    }
    fn character_bounds(&mut self, body: DeformableId) -> Option<(f32, [f32; 3])> {
        self.deformable_bounds(body)
    }
    fn destroy_character(&mut self, body: DeformableId) {
        self.destroy_deformable(body);
    }
    fn set_character_ui(&mut self, body: DeformableId, ui: bool) {
        self.set_deformable_ui(body, ui);
    }
    fn scene_reverb(&self) -> Option<std::rc::Rc<neuron_client::engine::sound::SharedReverb>> {
        Some(self.shared_reverb())
    }
    fn load_character_animations(
        &mut self,
        path: &[u8],
    ) -> Option<(neuron_client::engine::AnimationsId, Vec<Vec<u8>>)> {
        self.load_animations(path).ok()
    }
    fn play_character_motion(
        &mut self,
        body: DeformableId,
        animations: neuron_client::engine::AnimationsId,
        name: &[u8],
        play: &neuron_client::engine::DeformablePlay,
    ) -> Option<u32> {
        self.play_deformable(body, animations, name, play).ok()
    }
    fn stop_character_motion(&mut self, body: DeformableId, handle: u32) {
        self.destroy_deformable_motion(body, handle);
    }
    fn block_part(&mut self, part: InstanceId, on: bool) {
        self.block_animation_part(part, on);
    }
    fn start_character_aim(
        &mut self,
        body: DeformableId,
        desc: &neuron_client::engine::AimDesc,
        transition: f32,
    ) -> Option<u32> {
        self.start_deformable_aim(body, desc, transition.to_bits())
            .ok()
    }
    fn set_character_aim(
        &mut self,
        body: DeformableId,
        node: u32,
        pos: [f32; 3],
        orient: [f32; 9],
    ) {
        self.set_deformable_aim_targets(body, node, pos, orient);
    }
    fn stop_character_aim(&mut self, body: DeformableId, node: u32) {
        self.stop_deformable_aim(body, node);
    }
    fn walk_character(&mut self, body: DeformableId, dt: f32) -> bool {
        EngineInstances::walk_character(self, body, dt)
    }
    fn scene_handle(&self) -> Option<SceneHandle> {
        Some(EngineInstances::scene_handle(self))
    }
    fn load_instance(
        &mut self,
        file: &[u8],
        scripts: Option<&mut ScriptSet>,
        material_paths: &[Vec<u8>],
        entries: Option<&mut Vec<Option<MaterialEntry>>>,
        reports: &mut Reports,
    ) -> LoadedInstance {
        load_engine_instance(self, file, scripts, material_paths, entries, reports)
    }
    fn place_instance(&mut self, instance: Option<InstanceId>, transform: &Transform) {
        self.set_instance_matrix(instance, transform);
        self.update_instance(instance, 0);
    }
    fn destroy_instance(&mut self, instance: InstanceId) {
        EngineInstances::destroy_instance(self, instance);
    }
    fn resolve_material_entry(&mut self, path: &[u8]) -> Option<MaterialEntry> {
        EngineInstances::resolve_material_entry(self, path, true)
    }
    fn release_material_entry(&mut self, entry: MaterialEntry) {
        EngineInstances::release_material_entry(self, entry);
    }
    fn hardpoints(&mut self, instance: Option<InstanceId>) -> HardpointSummary {
        let mut summary = HardpointSummary::default();
        self.with_scene(|scene| summary.analyze_instance(scene, instance));
        summary
    }
    fn instance_transform(&mut self, instance: Option<InstanceId>) -> Transform {
        let mut out = Transform::IDENTITY;
        self.with_scene(|scene| out = scene.instance_transform(instance));
        out
    }
    fn instance_name(&mut self, instance: Option<InstanceId>) -> Vec<u8> {
        let mut out = Vec::new();
        self.with_scene(|scene| {
            out = scene.instance_name(instance).0.unwrap_or_default().to_vec();
        });
        out
    }
    fn play_script(
        &mut self,
        script: &Arc<AnimScript>,
        root: Option<InstanceId>,
        name: &[u8],
    ) -> Option<u32> {
        EngineInstances::play_script(self, script, root, name)
    }
    fn eval_playback(
        &mut self,
        id: u32,
        flags: u32,
        start: f32,
        speed: f32,
        blend: f32,
        scale: f32,
        factor: f32,
    ) -> u32 {
        EngineInstances::eval_playback(self, id, flags, start, speed, blend, scale, factor)
    }
}

impl<B: Backend + 'static> InstanceEngine for Engine<B> {
    fn scene_handle(&self) -> Option<SceneHandle> {
        Some(Engine::scene_handle(self))
    }
    fn scene_reverb(&self) -> Option<std::rc::Rc<neuron_client::engine::sound::SharedReverb>> {
        Some(self.shared_reverb())
    }
    fn create_character(
        &mut self,
        meshes: &[Option<Vec<u8>>; 4],
        low_lod: bool,
    ) -> Option<CharacterBody> {
        self.create_character_deformable(meshes, low_lod).ok()
    }
    fn set_character_pose(
        &mut self,
        body: DeformableId,
        pos: Option<&[f32; 3]>,
        orient: Option<&[f32; 9]>,
        height: Option<f32>,
    ) {
        self.set_deformable_pose(body, pos, orient, height);
    }
    fn character_root(&self, body: DeformableId) -> Option<InstanceId> {
        self.deformable_root(body)
    }
    fn character_list_count(&mut self, body: DeformableId) -> Option<usize> {
        Some(self.deformable_list_count(body))
    }
    fn character_bounds(&mut self, body: DeformableId) -> Option<(f32, [f32; 3])> {
        self.deformable_bounds(body)
    }
    fn destroy_character(&mut self, body: DeformableId) {
        self.destroy_deformable(body);
    }
    fn load_character_animations(
        &mut self,
        path: &[u8],
    ) -> Option<(neuron_client::engine::AnimationsId, Vec<Vec<u8>>)> {
        self.load_animations(path).ok()
    }
    fn play_character_motion(
        &mut self,
        body: DeformableId,
        animations: neuron_client::engine::AnimationsId,
        name: &[u8],
        play: &neuron_client::engine::DeformablePlay,
    ) -> Option<u32> {
        self.play_deformable(body, animations, name, play).ok()
    }
    fn stop_character_motion(&mut self, body: DeformableId, handle: u32) {
        self.destroy_deformable_motion(body, handle);
    }
    fn block_part(&mut self, part: InstanceId, on: bool) {
        self.block_animation_part(part, on);
    }
    fn start_character_aim(
        &mut self,
        body: DeformableId,
        desc: &neuron_client::engine::AimDesc,
        transition: f32,
    ) -> Option<u32> {
        self.start_deformable_aim(body, desc, transition.to_bits())
            .ok()
    }
    fn set_character_aim(
        &mut self,
        body: DeformableId,
        node: u32,
        pos: [f32; 3],
        orient: [f32; 9],
    ) {
        self.set_deformable_aim_targets(body, node, pos, orient);
    }
    fn stop_character_aim(&mut self, body: DeformableId, node: u32) {
        self.stop_deformable_aim(body, node);
    }
    fn walk_character(&mut self, body: DeformableId, dt: f32) -> bool {
        Engine::walk_character(self, body, dt)
    }
    fn set_room_scene(&mut self, scene: neuron_client::engine::RoomScene) {
        Engine::set_room_scene(self, scene);
    }
    fn load_instance(
        &mut self,
        file: &[u8],
        scripts: Option<&mut ScriptSet>,
        material_paths: &[Vec<u8>],
        entries: Option<&mut Vec<Option<MaterialEntry>>>,
        reports: &mut Reports,
    ) -> LoadedInstance {
        self.instances()
            .load_instance(file, scripts, material_paths, entries, reports)
    }
    fn place_instance(&mut self, instance: Option<InstanceId>, transform: &Transform) {
        self.instances().place_instance(instance, transform);
    }
    fn destroy_instance(&mut self, instance: InstanceId) {
        self.instances().destroy_instance(instance);
    }
    fn resolve_material_entry(&mut self, path: &[u8]) -> Option<MaterialEntry> {
        self.instances().resolve_material_entry(path, true)
    }
    fn release_material_entry(&mut self, entry: MaterialEntry) {
        self.instances().release_material_entry(entry);
    }
    fn hardpoints(&mut self, instance: Option<InstanceId>) -> HardpointSummary {
        self.instances().hardpoints(instance)
    }
    fn instance_transform(&mut self, instance: Option<InstanceId>) -> Transform {
        self.instances().instance_transform(instance)
    }
    fn instance_name(&mut self, instance: Option<InstanceId>) -> Vec<u8> {
        self.instances().instance_name(instance)
    }
    fn play_script(
        &mut self,
        script: &Arc<AnimScript>,
        root: Option<InstanceId>,
        name: &[u8],
    ) -> Option<u32> {
        self.instances().play_script(script, root, name)
    }
    fn eval_playback(
        &mut self,
        id: u32,
        flags: u32,
        start: f32,
        speed: f32,
        blend: f32,
        scale: f32,
        factor: f32,
    ) -> u32 {
        self.instances()
            .eval_playback(id, flags, start, speed, blend, scale, factor)
    }
}

/// An instance matrix (`FInstanceMatrix`) from a position and a 3x3
/// orientation given row by row.
#[must_use]
pub fn instance_matrix(pos: [f32; 3], orient: [f32; 9]) -> Transform {
    Transform {
        rotation: Matrix {
            m: [
                [orient[0], orient[1], orient[2]],
                [orient[3], orient[4], orient[5]],
                [orient[6], orient[7], orient[8]],
            ],
        },
        translation: Vector {
            x: pos[0],
            y: pos[1],
            z: pos[2],
        },
    }
}

/// `MiscUtilLoadEngineInstance(file, data, scripts, 0, material_paths,
/// entries, &handle)`.
///
/// An archetype the engine knows (by the file's name CRC) is instanced
/// and its reference released, and the scripts read from the file opened
/// again. Otherwise the file is opened (a warning and no instance when it
/// does not exist), its own material entry resolved and those of at most
/// five extra files, the archetype loaded (`Archetype::Load`, which never
/// fails), instanced and released, the scripts read, and the material
/// entries appended to `entries`, the file's own first, or released when
/// there is no `entries`.
pub fn load_engine_instance<B: Backend + 'static>(
    engine: &mut EngineInstances<'_, B>,
    file: &[u8],
    scripts: Option<&mut ScriptSet>,
    material_paths: &[Vec<u8>],
    entries: Option<&mut Vec<Option<MaterialEntry>>>,
    reports: &mut Reports,
) -> LoadedInstance {
    if let Some(found) = engine.find_archetype(file) {
        let instance = engine.create_instance(found);
        engine.release_archetype(found);
        if let Some(scripts) = scripts {
            let script = engine
                .open_file(file)
                .and_then(|mut fs| EngineInstances::<B>::open_anim_script(&mut fs));
            scripts.load(script.map(Arc::new));
        }
        return LoadedInstance {
            instance,
            archetype: Some(found),
            found: true,
            missing: false,
            materials: None,
        };
    }

    let Some(mut fs) = engine.open_file(file) else {
        reports.push(
            MISC_UTIL_CPP,
            0xbe,
            format!(
                "{MISC_UTIL_CPP}(190) : *** WARNING: file ({}) does not exist.",
                String::from_utf8_lossy(file)
            ),
        );
        return LoadedInstance {
            missing: true,
            ..LoadedInstance::default()
        };
    };

    let own = engine
        .open_file(file)
        .and_then(|own| engine.resolve_material_entry_from_fs(own, file, true));
    if material_paths.len() > MAX_EXTRA_MATERIALS {
        reports.push(
            "Client\\cmn\\MaterialLib.cpp",
            0x14a,
            "Client\\cmn\\MaterialLib.cpp(330) : *** ERROR: too many material files passed to the material loader\n",
        );
    }
    let extras: Vec<Option<MaterialEntry>> = material_paths
        .iter()
        .take(MAX_EXTRA_MATERIALS)
        .map(|p| engine.resolve_material_entry(p, true))
        .collect();

    let archetype = engine.load_archetype(&mut fs);
    let instance = archetype.and_then(|a| engine.create_instance(a));
    if let Some(a) = archetype {
        engine.release_archetype(a);
    }
    if let Some(scripts) = scripts {
        scripts.load(EngineInstances::<B>::open_anim_script(&mut fs).map(Arc::new));
    }

    let materials = Some(
        std::iter::once(own)
            .chain(extras.iter().copied())
            .map(|e| e.is_some())
            .collect(),
    );
    if let Some(entries) = entries {
        entries.push(own);
        entries.extend(extras);
    } else {
        for entry in std::iter::once(own).chain(extras).flatten() {
            engine.release_material_entry(entry);
        }
    }
    LoadedInstance {
        instance,
        archetype,
        found: false,
        missing: false,
        materials,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_set_without_a_script_keeps_no_names() {
        let mut set = ScriptSet {
            names: vec![b"Sc_loop".to_vec(), b"Sc_open".to_vec()],
            durations: vec![1.0, 2.0],
            script: None,
        };
        assert_eq!(set.find(b"Sc_open"), Some(1));
        assert_eq!(set.find(b"sc_open"), None, "strcmp");
        // -1 keeps the table as it was (`Load` counts nothing).
        assert_eq!(set.load(None), 2);
        assert_eq!(set.load(Some(Arc::new(AnimScript::new()))), 0);
        assert!(set.script.is_some() && set.durations.is_empty());
    }
}
