//! The calls on the engine's deformable models that need no more of it than
//! its shared parts ([`EngineBodies`]): the `IDeformable` pose writes,
//! plays, aims and their stops, the bones blocked against aims
//! (`IAnimation2`) and `FCharacterObject::Update`'s walk. A
//! [`SceneHandle`](super::SceneHandle) carries them ([`CharacterBodies`]),
//! so a scene script's object makes them on its character's body inside the
//! script's step, as the reference's does.

use std::rc::Rc;
use std::sync::Arc;

use neuron_core::anim::AnimScript;
use neuron_core::scene::InstanceId;
use neuron_core::vfs::{FsDesc, Host, UtfFileSystem};

use crate::render::deformable::{AimDesc, DeformInstance, DeformServices};
use crate::render::ff::device::Backend;
use crate::render::stack::StackDeform;

use super::scene_host::{
    RenderSide, SharedAnimation, SharedDeformHost, SharedDeformables, SharedScene, pull_bones,
    walk_deformable,
};
use super::{AnimationsId, DeformableId, DeformablePlay, EngineError};

/// The body calls a scene script's objects make.
pub trait CharacterBodies {
    /// `OpenScript` of an `.anm` file: the script and its animations'
    /// names, `None` when it does not open.
    fn load_animations(&self, path: &[u8]) -> Option<(AnimationsId, Vec<Vec<u8>>)>;
    /// `SetPosePos`, `SetPoseOri` and `SetHeight`, those given, in that
    /// order: the root bone moves at once, the bones under it at the next
    /// walk.
    fn set_pose(
        &self,
        body: DeformableId,
        pos: Option<&[f32; 3]>,
        orient: Option<&[f32; 9]>,
        height: Option<f32>,
    );
    /// `IDeformable::Play`: the playback's handle, `None` when it did not
    /// start.
    fn play(
        &self,
        body: DeformableId,
        animations: AnimationsId,
        name: &[u8],
        play: &DeformablePlay,
    ) -> Option<u32>;
    /// `IDeformable::DestroyHandle`.
    fn stop(&self, body: DeformableId, handle: u32);
    /// `RegisterHandle` (`on`) or `HasAnyHandle` of a part: it is blocked
    /// against aims, or no longer.
    fn block_part(&self, part: InstanceId, on: bool);
    /// `IDeformable::StartAim`: the aim's node, `None` when it did not
    /// start.
    fn start_aim(&self, body: DeformableId, desc: &AimDesc, transition: f32) -> Option<u32>;
    /// The target the aim follows, moved.
    fn set_aim_targets(&self, body: DeformableId, node: u32, pos: [f32; 3], orient: [f32; 9]);
    /// `IDeformable::StopAim`.
    fn stop_aim(&self, body: DeformableId, node: u32);
    /// `FCharacterObject::Update`'s walk by `dt` seconds.
    fn walk(&self, body: DeformableId, dt: f32);
    /// `UpdateInstance` of the body's root bone: the bones under it placed
    /// again from where a write to the scene has left the root, and every
    /// bone handed its new transform, which the body is drawn with.
    fn update(&self, body: DeformableId);
    /// `IDeformable::GetFirstBone`.
    fn root(&self, body: DeformableId) -> Option<InstanceId>;
}

/// The engine's shared parts the body calls touch.
pub struct EngineBodies<B: Backend + 'static> {
    pub(super) scene: SharedScene,
    pub(super) animation: SharedAnimation,
    pub(super) render: Rc<std::cell::RefCell<RenderSide<B>>>,
    pub(super) deform_host: SharedDeformHost,
    pub(super) deformables: SharedDeformables,
    pub(super) data: Option<Host>,
}

impl<B: Backend + 'static> EngineBodies<B> {
    /// `f` on the model with its services, the model current for them;
    /// `None` without the model.
    pub(super) fn with_model<R>(
        &self,
        id: DeformableId,
        f: impl FnOnce(&mut DeformInstance, &mut dyn DeformServices) -> R,
    ) -> Option<R> {
        let mut models = self.deformables.borrow_mut();
        let instance = models.get_mut(id.index())?.as_mut()?;
        let mut side = self.render.borrow_mut();
        let mut host = self.deform_host.borrow_mut();
        host.set_current(Some(id.index()));
        let mut services = StackDeform::new(&mut side.stack, &mut *host);
        let out = f(instance, &mut services);
        drop(services);
        host.set_current(None);
        Some(out)
    }

    /// `f` on the model, without services; `None` without the model.
    fn model<R>(&self, id: DeformableId, f: impl FnOnce(&mut DeformInstance) -> R) -> Option<R> {
        let mut models = self.deformables.borrow_mut();
        Some(f(models.get_mut(id.index())?.as_mut()?))
    }

    /// `SetPosePos`, `SetPoseOri` and `SetHeight`, those given. False
    /// without the model.
    pub(super) fn write_pose(
        &self,
        id: DeformableId,
        pos: Option<&[f32; 3]>,
        orient: Option<&[f32; 9]>,
        height: Option<f32>,
    ) -> bool {
        self.with_model(id, |instance, services| {
            if let Some(p) = pos {
                instance.set_pose_pos(p, services);
            }
            if let Some(o) = orient {
                instance.set_pose_ori(o, services);
            }
            if let Some(h) = height {
                instance.set_height(h, services);
            }
        })
        .is_some()
    }

    /// The model's instance updated (`UpdateInstance`) and its bones handed
    /// their world transforms, as the engine's `IInstanceTransform` calls
    /// give the bone runtimes.
    pub(super) fn update_model(&self, id: DeformableId) {
        let _ = self.model(id, |instance| {
            let root = u32::try_from(instance.first_bone())
                .ok()
                .map(InstanceId::from_index);
            let mut scene = self.scene.borrow_mut();
            scene.update_instance(root, 0);
            pull_bones(instance, &scene);
        });
    }

    /// `FCharacterObject::Update`'s walk; what the body's sinks forward
    /// goes nowhere (no character body is listened to). False without the
    /// model.
    pub(super) fn walk_model(&self, id: DeformableId, dt: f32) -> bool {
        let listed = self.model(id, |i| !i.list.is_empty()).unwrap_or(false);
        let mut events = Vec::new();
        let walked = walk_deformable(
            &self.scene,
            &self.animation,
            &self.deformables,
            &mut self.deform_host.borrow_mut().names,
            &mut events,
            id.index(),
            dt,
        );
        if listed {
            let _ = self.with_model(id, |instance, services| instance.list_count(services));
        }
        walked
    }

    /// `OpenScript` ([`super::Engine::load_animations`]).
    pub(super) fn open_animations(
        &self,
        path: &[u8],
    ) -> Result<(AnimationsId, Vec<Vec<u8>>), EngineError> {
        let lossy = |p: &[u8]| String::from_utf8_lossy(p).into_owned();
        let names = |script: &AnimScript| script.entries().map(|(_, e)| e.name.clone()).collect();
        let mut host = self.deform_host.borrow_mut();
        if let Some(handle) = host.file_script(path)
            && let Some(script) = host.script(handle)
        {
            return Ok((AnimationsId(handle as usize), names(script)));
        }
        let mut fs = self
            .data
            .as_ref()
            .and_then(|data| {
                UtfFileSystem::open(data, &FsDesc::read(path).with_implementation(b"UTF")).ok()
            })
            .ok_or_else(|| EngineError::Open(lossy(path)))?;
        let script = AnimScript::open(&mut fs)
            .map_err(|e| EngineError::Animation(format!("{}: {e:?}", lossy(path))))?
            .ok_or_else(|| EngineError::Animation(format!("{}: no animations", lossy(path))))?;
        let names = names(&script);
        let handle = host.add_file_script(path, Arc::new(script));
        Ok((AnimationsId(handle as usize), names))
    }

    /// `IDeformable::Play` ([`super::Engine::play_deformable`]).
    pub(super) fn play_model(
        &self,
        id: DeformableId,
        animations: AnimationsId,
        name: &[u8],
        play: &DeformablePlay,
    ) -> Result<u32, EngineError> {
        let script = u32::try_from(animations.0).unwrap_or(0);
        let anim = {
            let mut host = self.deform_host.borrow_mut();
            if host.script(script).is_none() {
                return Err(EngineError::Animation(
                    "no such animation script".to_owned(),
                ));
            }
            host.names.intern(name)
        };
        let handle = self
            .with_model(id, |instance, services| {
                instance.play(
                    script,
                    anim,
                    play.time,
                    play.blend.to_bits(),
                    play.speed,
                    play.scale.to_bits(),
                    play.flags,
                    play.twist,
                    0,
                    services,
                )
            })
            .ok_or_else(|| EngineError::Animation("no such deformable model".to_owned()))?;
        if handle == -1 {
            return Err(EngineError::Animation(format!(
                "{} did not start",
                String::from_utf8_lossy(name)
            )));
        }
        Ok(handle.cast_unsigned())
    }

    /// `IDeformable::StartAim` ([`super::Engine::start_deformable_aim`]).
    pub(super) fn aim_model(
        &self,
        id: DeformableId,
        desc: &AimDesc,
        play_extra: u32,
    ) -> Result<u32, EngineError> {
        let node = self
            .with_model(id, |instance, services| {
                instance.start_aim(desc, play_extra, services)
            })
            .ok_or_else(|| EngineError::Animation("no such deformable model".to_owned()))?;
        u32::try_from(node).map_err(|_| EngineError::Animation("the aim did not start".to_owned()))
    }
}

impl<B: Backend + 'static> CharacterBodies for EngineBodies<B> {
    fn load_animations(&self, path: &[u8]) -> Option<(AnimationsId, Vec<Vec<u8>>)> {
        self.open_animations(path).ok()
    }
    fn set_pose(
        &self,
        body: DeformableId,
        pos: Option<&[f32; 3]>,
        orient: Option<&[f32; 9]>,
        height: Option<f32>,
    ) {
        self.write_pose(body, pos, orient, height);
    }
    fn play(
        &self,
        body: DeformableId,
        animations: AnimationsId,
        name: &[u8],
        play: &DeformablePlay,
    ) -> Option<u32> {
        self.play_model(body, animations, name, play).ok()
    }
    fn stop(&self, body: DeformableId, handle: u32) {
        let _ = self.with_model(body, |instance, services| {
            instance.destroy_handle(handle.cast_signed(), services);
        });
    }
    fn block_part(&self, part: InstanceId, on: bool) {
        let mut animation = self.animation.borrow_mut();
        if on {
            animation.register_handle(part.index());
        } else {
            animation.has_any_handle(part.index());
        }
    }
    fn start_aim(&self, body: DeformableId, desc: &AimDesc, transition: f32) -> Option<u32> {
        self.aim_model(body, desc, transition.to_bits()).ok()
    }
    fn set_aim_targets(&self, body: DeformableId, node: u32, pos: [f32; 3], orient: [f32; 9]) {
        let _ = self.model(body, |instance| {
            if let Some(event) = instance.aim_mut(node) {
                event.set_targets(pos, orient);
            }
        });
    }
    fn stop_aim(&self, body: DeformableId, node: u32) {
        let _ = self.with_model(body, |instance, services| instance.stop_aim(node, services));
    }
    fn walk(&self, body: DeformableId, dt: f32) {
        self.walk_model(body, dt);
    }
    fn update(&self, body: DeformableId) {
        self.update_model(body);
    }
    fn root(&self, body: DeformableId) -> Option<InstanceId> {
        self.model(body, |i| i.first_bone())
            .and_then(|bone| u32::try_from(bone).ok())
            .map(InstanceId::from_index)
    }
}
