//! The live effects (`effect_base.cpp`, `effect_type_list.cpp` and
//! `EffectTypeBucketWalk` of `space_scene_obj_draw.cpp`): the effect head
//! every kind shares ([`EffectBase`]), the 47 per-type buckets the frame
//! walks, newest first ([`EffectSet`]), and the walk itself.
//!
//! The reference links an effect into its type's bucket with a reference
//! of its own and drops that reference when it unlinks it; the effect is
//! deleted when its count falls to zero. [`EffectSet`] holds the effects
//! and keeps the same counts, so an effect lives exactly as long.
//!
//! What the reference reads from the engine (an instance's transform, the
//! velocity of its object, whether the watched object still lives) comes
//! from the caller's [`EffectHost`].

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};

use neuron_core::math::{Transform, Vector, mul_transform};

use super::batch::EffectVertexBatch;
use super::host::ParticleHost;

/// `kEffectTypeBucketCount`: one bucket per effect type.
pub const EFFECT_TYPE_BUCKETS: usize = 0x2f;

/// The effects that lost their object since the start (D1404).
static LOST_OBJECTS: AtomicUsize = AtomicUsize::new(0);

/// How many effects lost their object since the start: each stayed where it
/// was last seen, where the reference's process ends (D1404).
#[must_use]
pub fn lost_objects() -> usize {
    LOST_OBJECTS.load(Ordering::Relaxed)
}

/// An effect in an [`EffectSet`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EffectId(usize);

/// What the effects read from the scene engine.
pub trait EffectHost {
    /// `IEngine::GetInstanceTransform`.
    fn instance_transform(&self, instance: i32) -> Transform;
    /// `GetInstanceUserData` then `CObject::get_velocity`: `None` when the
    /// instance has no object.
    fn instance_velocity(&self, instance: i32) -> Option<Vector>;
    /// `EffectWatchedObject`: whether the watched object still lives.
    fn watched(&self, watch: u32) -> bool;
    /// The game's reasons a particle effect on a live watched object is
    /// not drawn (`FParticleEffect::UpdateVisibility`'s first part): a
    /// cloaked equipped object, or a field the object and the camera do
    /// not share (outside every field while the camera is inside one,
    /// inside another field, or beyond the field's radius from the camera,
    /// with `world` the effect's position). None by default.
    fn hides_particles(&self, _watch: u32, _world: Vector) -> bool {
        false
    }
    /// `EffectTypeLodBlend(type, camera, distance, &blend)` with the
    /// `PARTICLEFX_LOD` option on: the blend, or `None` when the effect is
    /// out of its LOD range. The full effect by default.
    fn lod_blend(&self, _type_id: usize, _distance: f32) -> Option<f32> {
        Some(1.0)
    }
}

/// The camera as the effects read it (`FSpaceCamera`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectCamera {
    /// Slot 0x40, the view transform.
    pub view: Transform,
    /// Slot 0x20.
    pub z_near: f32,
    /// +0x80, `normalise(1, 0, tan(half_fov_x))`.
    pub plane_x: [f32; 3],
    /// +0x8c, `normalise(0, 1, 0.75 tan(half_fov_x))`.
    pub plane_y: [f32; 3],
    /// The camera's world position (slot 0x0c).
    pub position: Vector,
    /// It is one of the in-flight controller's first-person, third-person
    /// or turret cameras, the only ones a tunnel effect shows in
    /// (`FParticleTunnel::UpdateVisibility`).
    pub flight_view: bool,
}

/// An effect type's numbers that the walk and the kinds read
/// (`FEffectTypeInfo`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectTypeParams {
    /// +0x04.
    pub priority: f32,
    /// +0x08, the generic visual effect's priority.
    pub generic_priority: f32,
    /// +0x10, a particle effect's culling radius.
    pub radius: f32,
    /// +0x14 `EXIST_OFFSCREEN`: an effect off screen keeps running.
    pub visibility_offscreen: bool,
    /// +0x15 `UPDATE_OFFSCREEN`: a particle effect off screen keeps
    /// updating.
    pub update_offscreen: bool,
    /// +0x18, a particle effect's run time (negative: until it finishes).
    pub run_time: f32,
    /// `pbubble`'s near distance.
    pub pbubble_near: f32,
    /// `pbubble`'s far distance.
    pub pbubble_far: f32,
}

/// The frame's inputs to the walk besides the camera.
pub struct WalkFrame<'a> {
    /// The scene engine.
    pub host: &'a dyn EffectHost,
    /// The type table, indexed by an effect's type.
    pub types: &'a [EffectTypeParams],
    /// `GetPerfGenericEffectPerf()`.
    pub generic_effect_perf: f32,
    /// `GetGameOption(0x26) != 0`.
    pub particles: bool,
    /// `IsFirstPersonCameraCurrent()`.
    pub first_person: bool,
    /// `ShouldSkipLocalServerTick()`: single player with the server paused.
    pub server_paused: bool,
    /// Whether `G_BeamEffectTexture` (`code_beam`) was found.
    pub beam_texture: bool,
    /// `GetGameOption(0x40)`, `PARTICLEFX_LOD`.
    pub particle_lod: bool,
}

/// `FEffectBase` (+0x04..+0x6b), the head every kind shares.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectBase {
    /// +0x08 bit 0 live (lights), bit 1 dead.
    pub flags: u8,
    /// +0x0c.
    pub priority: f32,
    /// +0x10 the transform in the instance's frame, or in the world.
    pub local: Transform,
    /// +0x40 the engine instance, −1 for none.
    pub instance: i32,
    /// +0x44 the watched object, as the caller's handle.
    pub watch: Option<u32>,
    /// +0x4c the velocity the walk moves a free effect by.
    pub velocity: Vector,
    /// +0x58.
    pub ref_count: i32,
    /// +0x5c.
    pub type_id: usize,
    /// +0x68 non-null: linked into its bucket.
    pub linked: bool,
    /// The world transform the last walk saw while the watched object
    /// lived (not in the reference, which reads the instance at the
    /// freeze): an effect whose object the world removed first is frozen
    /// there (D1416).
    pub last_world: Option<Transform>,
}

impl EffectBase {
    /// `EffectBaseConstruct`: priority 1, the identity, no instance, one
    /// reference.
    #[must_use]
    pub fn new(type_id: usize) -> Self {
        Self {
            flags: 0,
            priority: 1.0,
            local: Transform::IDENTITY,
            instance: -1,
            watch: None,
            velocity: Vector::new(0.0, 0.0, 0.0),
            ref_count: 1,
            type_id,
            linked: false,
            last_world: None,
        }
    }

    /// Bit 1 of +0x08.
    #[must_use]
    pub fn dead(&self) -> bool {
        self.flags & 2 != 0
    }

    /// `FEffectBase::Attach`: the watched object, the instance and the
    /// local transform; the velocity zeroed.
    pub fn attach(&mut self, watch: Option<u32>, instance: i32, local: Transform) {
        self.watch = watch;
        self.instance = instance;
        self.local = local;
        self.velocity = Vector::new(0.0, 0.0, 0.0);
    }

    /// Detached from a watched object the world has already removed: free
    /// in the world at the transform the last walk saw while it lived, else
    /// at its local frame (D1416).
    pub fn detach_at_last_world(&mut self) {
        let at = self.last_world.unwrap_or(self.local);
        self.attach(None, -1, at);
    }

    /// `EffectBakeInstance` with the pose and velocity its instance had
    /// (`frame`, `velocity`), for an effect whose object the caller has
    /// moved or removed already: the reference freezes it first.
    pub fn freeze_at(&mut self, frame: &Transform, velocity: Vector) {
        if self.instance == -1 {
            return;
        }
        self.velocity = velocity;
        self.local = mul_transform(frame, &self.local);
        self.instance = -1;
    }

    /// `EffectWatchedObject` is non-null.
    #[must_use]
    pub fn watching(&self, host: &dyn EffectHost) -> bool {
        self.watch.is_some_and(|w| host.watched(w))
    }

    /// `EffectGetWorldTransform`: the instance's transform times the local
    /// one while the watched object lives and the instance is set,
    /// otherwise the local one.
    #[must_use]
    pub fn world_transform(&self, host: &dyn EffectHost) -> Transform {
        if self.watching(host) && self.instance != -1 {
            mul_transform(&host.instance_transform(self.instance), &self.local)
        } else {
            self.local
        }
    }

    /// `EffectBakeInstance`: the object's velocity, then the world
    /// transform kept as the local one, and the instance dropped.
    fn bake_instance(&mut self, host: &dyn EffectHost) {
        self.velocity = host
            .instance_velocity(self.instance)
            .unwrap_or(Vector::new(0.0, 0.0, 0.0));
        self.local = self.world_transform(host);
        self.instance = -1;
    }

    /// `EffectFreezeToWorld` for a linked effect: an effect on an instance
    /// leaves it, keeping its world pose and its object's velocity.
    ///
    /// On an instance whose watched object is gone the reference calls
    /// itself until its stack runs out; here the effect stays where it was
    /// last seen and is counted in [`lost_objects`] (D1404).
    ///
    /// # Panics
    ///
    /// In a build with debug assertions, on such an instance (D1404).
    pub fn freeze_to_world(&mut self, host: &dyn EffectHost) {
        if self.instance == -1 {
            return;
        }
        if self.watching(host) {
            self.bake_instance(host);
            return;
        }
        debug_assert!(
            false,
            "EffectFreezeToWorld on instance {} without its object (watch {:?}, type {}): the reference recurses without end",
            self.instance, self.watch, self.type_id
        );
        self.lose_object();
    }

    /// An effect whose object is gone stays where the last walk saw it,
    /// and is counted (D1404).
    fn lose_object(&mut self) {
        self.detach_at_last_world();
        LOST_OBJECTS.fetch_add(1, Ordering::Relaxed);
    }

    /// `FEffectBase::Kill` for a linked effect: frozen to the world and
    /// marked dead.
    ///
    /// # Panics
    ///
    /// As [`Self::freeze_to_world`], with debug assertions only (D1404).
    pub fn kill(&mut self, host: &dyn EffectHost) {
        self.freeze_to_world(host);
        self.flags |= 2;
    }
}

/// One kind of effect (the virtual slots of `FEffectBase`).
pub trait SpaceEffect {
    /// The shared head.
    fn base(&self) -> &EffectBase;
    /// The shared head.
    fn base_mut(&mut self) -> &mut EffectBase;
    /// Slot +0x04, after the set has linked the effect.
    fn kill(&mut self, frame: &WalkFrame<'_>, fx: &mut dyn ParticleHost);
    /// Slot +0x10.
    fn is_alive(&self) -> bool;
    /// Slot +0x14: whether the effect is visible this frame.
    fn update_visibility(&mut self, dt: f32, cam: &EffectCamera, frame: &WalkFrame<'_>) -> bool;
    /// Slot +0x18: false when the effect has finished.
    fn tick_draw(
        &mut self,
        dt: f32,
        cam: &EffectCamera,
        frame: &WalkFrame<'_>,
        fx: &mut dyn ParticleHost,
    ) -> bool;
    /// Slot +0x1c.
    fn build_geometry(
        &mut self,
        cam: &EffectCamera,
        frame: &WalkFrame<'_>,
        batch: &mut EffectVertexBatch,
        fx: &mut dyn ParticleHost,
    );
    /// Slot +0x0c, `SetIntensity`; nothing in the base.
    fn set_intensity(&mut self, _intensity: f32, _fx: &mut dyn ParticleHost) {}
    /// The destructor's calls, before the effect is dropped.
    fn destroy(&mut self, _fx: &mut dyn ParticleHost) {}
    /// `FParticleEffect`'s fields the oracle's `fxobj` record reads (the
    /// visual effect's nickname, radius, run time left, flags and LOD
    /// blend); `None` for other kinds.
    fn particle_fields(&self) -> Option<ParticleFields<'_>> {
        None
    }
}

/// [`SpaceEffect::particle_fields`]: `FParticleEffect`'s `+0x04` nickname,
/// `+0x74`, `+0x78`, `+0x7c` and `+0x80`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleFields<'a> {
    pub vis: &'a [u8],
    pub radius: f32,
    pub run_time: f32,
    pub flags: u8,
    pub lod: f32,
}

/// What the oracle's `fxobj` record says of a particle effect the walk
/// looked at (the combat scene's explosion, D2036): its bucket and type,
/// visual effect, local translation and engine index, the visibility
/// answer, the head's flags and the particle effect's fields.
#[derive(Clone, Debug, PartialEq)]
pub struct WalkNote {
    pub bucket: usize,
    pub type_id: usize,
    pub vis: Vec<u8>,
    pub pos: [f32; 3],
    pub instance: i32,
    pub visible: bool,
    pub flags: u8,
    pub radius: f32,
    pub run_time: f32,
    pub pflags: u8,
    pub lod: f32,
}

/// The live effects and `G_EffectTypeBuckets`.
#[derive(Debug)]
pub struct EffectSet<K> {
    effects: Vec<Option<K>>,
    free: Vec<usize>,
    buckets: Vec<VecDeque<EffectId>>,
    /// With `Some`, the walk notes each particle effect it looks at
    /// ([`WalkNote`]); the caller takes them.
    pub notes: Option<Vec<WalkNote>>,
}

impl<K> Default for EffectSet<K> {
    fn default() -> Self {
        Self {
            effects: Vec::new(),
            free: Vec::new(),
            buckets: vec![VecDeque::new(); EFFECT_TYPE_BUCKETS],
            notes: None,
        }
    }
}

impl<K: SpaceEffect> EffectSet<K> {
    /// A new effect with the caller's reference (its count as made).
    pub fn insert(&mut self, effect: K) -> EffectId {
        if let Some(i) = self.free.pop() {
            self.effects[i] = Some(effect);
            EffectId(i)
        } else {
            self.effects.push(Some(effect));
            EffectId(self.effects.len() - 1)
        }
    }

    /// The effect, while it lives.
    #[must_use]
    pub fn get(&self, id: EffectId) -> Option<&K> {
        self.effects.get(id.0).and_then(Option::as_ref)
    }

    /// The effect, while it lives.
    pub fn get_mut(&mut self, id: EffectId) -> Option<&mut K> {
        self.effects.get_mut(id.0).and_then(Option::as_mut)
    }

    /// The live effects.
    pub fn iter(&self) -> impl Iterator<Item = (EffectId, &K)> {
        self.effects
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.as_ref().map(|e| (EffectId(i), e)))
    }

    /// A bucket's effects, head first.
    #[must_use]
    pub fn bucket(&self, type_id: usize) -> &VecDeque<EffectId> {
        &self.buckets[type_id]
    }

    fn live(&mut self, id: EffectId) -> &mut K {
        self.get_mut(id)
            .unwrap_or_else(|| panic!("effect {} used after its release", id.0))
    }

    /// `FEffectBase::AddRef`.
    pub fn add_ref(&mut self, id: EffectId) {
        self.live(id).base_mut().ref_count += 1;
    }

    /// `FEffectBase::Release`: the effect is deleted when no reference is
    /// left; the answer is the count after.
    pub fn release(&mut self, id: EffectId, fx: &mut dyn ParticleHost) -> i32 {
        let base = self.live(id).base_mut();
        base.ref_count -= 1;
        let left = base.ref_count;
        if left < 1 {
            self.live(id).destroy(fx);
            self.effects[id.0] = None;
            self.free.push(id.0);
        }
        left
    }

    /// Every effect destroyed, whoever still holds a reference: the space
    /// state's end, after which no holder is left (`EffectTypeListKillAll`
    /// and the objects' destructors before it).
    pub fn destroy_all(&mut self, fx: &mut dyn ParticleHost) {
        for mut effect in std::mem::take(&mut self.effects).into_iter().flatten() {
            effect.destroy(fx);
        }
        self.free.clear();
        for bucket in &mut self.buckets {
            bucket.clear();
        }
    }

    /// `EffectTypeListLink`: a live, unlinked effect goes to the front of
    /// its type's bucket with a reference.
    ///
    /// # Panics
    ///
    /// On a type beyond the buckets, which the reference does not test.
    pub fn link(&mut self, id: EffectId) {
        let base = self.live(id).base_mut();
        if base.linked || base.dead() {
            return;
        }
        base.linked = true;
        base.ref_count += 1;
        let type_id = base.type_id;
        self.buckets[type_id].push_front(id);
    }

    /// `EffectTypeListUnlinkAndRelease`: a linked effect leaves its bucket
    /// and the link's reference is dropped.
    pub fn unlink_and_release(&mut self, id: EffectId, fx: &mut dyn ParticleHost) {
        let base = self.live(id).base_mut();
        if !base.linked {
            return;
        }
        base.linked = false;
        let type_id = base.type_id;
        let bucket = &mut self.buckets[type_id];
        if let Some(at) = bucket.iter().position(|&e| e == id) {
            bucket.remove(at);
        }
        self.release(id, fx);
    }

    /// Slot +0x04 from outside a walk: the effect is linked first, as each
    /// kind's kill does.
    pub fn kill(&mut self, id: EffectId, frame: &WalkFrame<'_>, fx: &mut dyn ParticleHost) {
        self.link(id);
        self.live(id).kill(frame, fx);
    }

    /// `EffectTypeListKillAll`: every bucket emptied, each head killed then
    /// unlinked.
    pub fn kill_all(&mut self, frame: &WalkFrame<'_>, fx: &mut dyn ParticleHost) {
        for type_id in 0..EFFECT_TYPE_BUCKETS {
            while let Some(&id) = self.buckets[type_id].front() {
                self.live(id).kill(frame, fx);
                self.unlink_and_release(id, fx);
            }
        }
    }

    /// `EffectTypeBucketWalk`: each effect of a type, head first. A dead one
    /// is unlinked. A free one moves by its velocity. Then its visibility:
    /// one that is not visible, of a type that does not run off screen, is
    /// frozen and marked dead; any other ticks, and builds its geometry when
    /// it is visible and still drawing. Last, a dead or finished effect is
    /// unlinked.
    ///
    /// # Panics
    ///
    /// On a type beyond `frame.types`, which the reference does not test.
    pub fn walk(
        &mut self,
        type_id: usize,
        dt: f32,
        cam: &EffectCamera,
        frame: &WalkFrame<'_>,
        batch: &mut EffectVertexBatch,
        fx: &mut dyn ParticleHost,
    ) {
        let order: Vec<EffectId> = self.buckets[type_id].iter().copied().collect();
        let recording = self.notes.is_some();
        for id in order {
            let effect = self.live(id);
            if effect.base().dead() {
                self.unlink_and_release(id, fx);
                continue;
            }
            let base = effect.base_mut();
            if base.instance == -1 {
                // The x and y products stay on the FPU; z is stored first.
                let (v, p) = (base.velocity, &mut base.local.translation);
                let step_z = (f64::from(dt) * f64::from(v.z)) as f32;
                p.x = (f64::from(dt) * f64::from(v.x) + f64::from(p.x)) as f32;
                p.y = (f64::from(dt) * f64::from(v.y) + f64::from(p.y)) as f32;
                p.z = (f64::from(step_z) + f64::from(p.z)) as f32;
            }
            let base = effect.base_mut();
            if base.instance != -1 && base.watching(frame.host) {
                base.last_world = Some(base.world_transform(frame.host));
            }
            let visible = effect.update_visibility(dt, cam, frame);
            let note = recording
                .then(|| {
                    let p = effect.particle_fields()?;
                    let b = effect.base();
                    let t = b.local.translation;
                    Some(WalkNote {
                        bucket: type_id,
                        type_id: b.type_id,
                        vis: p.vis.to_vec(),
                        pos: [t.x, t.y, t.z],
                        instance: b.instance,
                        visible,
                        flags: b.flags,
                        radius: p.radius,
                        run_time: p.run_time,
                        pflags: p.flags,
                        lod: p.lod,
                    })
                })
                .flatten();
            let effect = self.live(id);
            let offscreen = frame.types[effect.base().type_id].visibility_offscreen;
            if !offscreen && !visible {
                // The link is a no-op: the effect is in the bucket.
                let base = effect.base_mut();
                base.freeze_to_world(frame.host);
                base.flags |= 2;
            } else if effect.tick_draw(dt, cam, frame, fx) && visible {
                effect.build_geometry(cam, frame, batch, fx);
            }
            let done = !effect.base().dead() && effect.is_alive();
            if let (Some(notes), Some(note)) = (self.notes.as_mut(), note) {
                notes.push(note);
            }
            if done {
                continue;
            }
            self.unlink_and_release(id, fx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::effects::beam::{BEAM_EFFECT_TYPE, BeamEffect, BeamShape};
    use crate::render::effects::host::NoParticles;
    use neuron_core::math::Matrix;

    struct Host {
        alive: bool,
    }

    impl EffectHost for Host {
        fn instance_transform(&self, _instance: i32) -> Transform {
            Transform::new(Matrix::IDENTITY, Vector::new(10.0, 0.0, 0.0))
        }
        fn instance_velocity(&self, _instance: i32) -> Option<Vector> {
            Some(Vector::new(0.0, 0.0, 5.0))
        }
        fn watched(&self, _watch: u32) -> bool {
            self.alive
        }
    }

    const TYPES: [EffectTypeParams; EFFECT_TYPE_BUCKETS] = [EffectTypeParams {
        priority: 1.0,
        generic_priority: 0.0,
        radius: 50.0,
        visibility_offscreen: false,
        update_offscreen: false,
        run_time: -1.0,
        pbubble_near: 1000.0,
        pbubble_far: 2000.0,
    }; EFFECT_TYPE_BUCKETS];

    fn frame(host: &Host) -> WalkFrame<'_> {
        WalkFrame {
            host,
            types: &TYPES,
            generic_effect_perf: 1.0,
            particles: true,
            first_person: false,
            server_paused: false,
            beam_texture: true,
            particle_lod: false,
        }
    }

    /// Looking down −z from the origin, 90° across.
    const CAM: EffectCamera = EffectCamera {
        view: Transform::IDENTITY,
        z_near: 1.0,
        plane_x: [0.70710677, 0.0, 0.70710677],
        plane_y: [0.0, 0.8, 0.6],
        position: Vector::ZERO,
        flight_view: true,
    };

    fn beam_at(z: f32) -> BeamEffect {
        let mut beam = BeamEffect::new(BEAM_EFFECT_TYPE);
        beam.shape = Some(BeamShape {
            segment_mode: 0,
            head_texture: 0,
            trail_texture: 0,
            tip_color: [1.0; 3],
            tail_color: [1.0; 3],
            core_color: [1.0; 3],
            sec_core_color: [1.0; 3],
            outer_color: [1.0; 3],
            sec_outer_color: [1.0; 3],
            head_brightness: 1.0,
            trail_brightness: 1.0,
            tip_length: 2.0,
            tail_length: 8.0,
            core_length: 1.0,
            core_width: 1.0,
            head_width: 1.0,
            flash_size: 2.0,
        });
        beam.base.local.translation = Vector::new(0.0, 0.0, z);
        beam
    }

    #[test]
    fn links_hold_a_reference_and_the_newest_comes_first() {
        let mut set = EffectSet::default();
        let a = set.insert(beam_at(-10.0));
        let b = set.insert(beam_at(-20.0));
        set.link(a);
        set.link(b);
        set.link(a);
        assert_eq!(
            set.bucket(BEAM_EFFECT_TYPE)
                .iter()
                .copied()
                .collect::<Vec<_>>(),
            [b, a]
        );
        assert_eq!(set.get(a).map(|e| e.base.ref_count), Some(2));
        // The caller lets go; the link keeps the effect until it is unlinked.
        assert_eq!(set.release(a, &mut NoParticles), 1);
        set.unlink_and_release(a, &mut NoParticles);
        assert!(set.get(a).is_none());
        assert_eq!(set.bucket(BEAM_EFFECT_TYPE).len(), 1);
    }

    #[test]
    fn the_walk_draws_the_visible_and_drops_the_hidden() {
        let host = Host { alive: false };
        let mut set = EffectSet::default();
        let near = set.insert(beam_at(-10.0));
        // Behind the camera: not visible, and the type does not run off
        // screen, so it is frozen, marked dead and unlinked.
        let behind = set.insert(beam_at(100.0));
        for id in [near, behind] {
            set.link(id);
            set.release(id, &mut NoParticles);
        }
        let mut batch = EffectVertexBatch::default();
        set.walk(
            BEAM_EFFECT_TYPE,
            0.05,
            &CAM,
            &frame(&host),
            &mut batch,
            &mut NoParticles,
        );
        assert!(set.get(behind).is_none());
        // Visible, so drawn; BuildGeometry clears the bit it was given.
        let beam = set.get(near).expect("the visible beam");
        assert_eq!((beam.state.flags, beam.state.progress), (0, 0.0));
        assert_eq!(batch.vertices.len(), 12);
        // The second frame grows it.
        batch.reset();
        set.walk(
            BEAM_EFFECT_TYPE,
            0.05,
            &CAM,
            &frame(&host),
            &mut batch,
            &mut NoParticles,
        );
        assert_eq!(set.get(near).map(|b| b.state.progress), Some(0.05));
    }

    /// An effect left where its instance was (`freeze_at`) stands there with
    /// the object's velocity, and stays when its instance moves on; one in
    /// the world already is left alone.
    #[test]
    fn an_effect_left_behind_keeps_the_pose_it_had() {
        let host = Host { alive: true };
        let mut base = EffectBase::new(1);
        let local = Transform::new(Matrix::IDENTITY, Vector::new(1.0, 0.0, 0.0));
        base.attach(Some(7), 3, local);
        assert_eq!(base.world_transform(&host).translation.x, 11.0);
        let was = Transform::new(Matrix::IDENTITY, Vector::new(-4.0, 2.0, 0.0));
        base.freeze_at(&was, Vector::new(0.0, 1.0, 0.0));
        assert_eq!(base.instance, -1);
        assert_eq!(
            base.world_transform(&host).translation,
            Vector::new(-3.0, 2.0, 0.0)
        );
        assert_eq!(base.velocity, Vector::new(0.0, 1.0, 0.0));
        base.freeze_at(&was, Vector::ZERO);
        assert_eq!(base.local.translation, Vector::new(-3.0, 2.0, 0.0));
        assert_eq!(base.velocity, Vector::new(0.0, 1.0, 0.0));
    }

    /// A walk keeps the world transform of an attached effect whose object
    /// lives; detached once the object is gone, the effect stands there,
    /// or at its local frame when no walk saw it (D1416).
    #[test]
    fn a_detached_effect_stands_where_the_last_walk_saw_it() {
        let host = Host { alive: true };
        let mut set = EffectSet::default();
        let mut beam = beam_at(-10.0);
        beam.base.attach(Some(7), 3, beam.base.local);
        let id = set.insert(beam);
        set.link(id);
        let mut batch = EffectVertexBatch::default();
        set.walk(
            BEAM_EFFECT_TYPE,
            0.05,
            &CAM,
            &frame(&host),
            &mut batch,
            &mut NoParticles,
        );
        let base = &mut set.get_mut(id).expect("the beam").base;
        assert_eq!(
            base.last_world.map(|t| t.translation),
            Some(Vector::new(10.0, 0.0, -10.0))
        );
        base.detach_at_last_world();
        assert_eq!((base.instance, base.watch), (-1, None));
        assert_eq!(base.local.translation, Vector::new(10.0, 0.0, -10.0));

        let mut unseen = beam_at(-4.0).base;
        unseen.attach(Some(7), 3, unseen.local);
        unseen.detach_at_last_world();
        assert_eq!(unseen.local.translation, Vector::new(0.0, 0.0, -4.0));
    }

    #[test]
    fn a_killed_beam_fades_then_dies() {
        let host = Host { alive: true };
        let mut set = EffectSet::default();
        let mut beam = beam_at(-10.0);
        beam.base.attach(Some(7), 3, beam.base.local);
        let id = set.insert(beam);
        set.kill(id, &frame(&host), &mut NoParticles);
        // Linked by the kill, frozen at the instance's pose with its
        // object's velocity, and fading.
        let beam = set.get(id).expect("the beam");
        assert!(beam.base.linked && !beam.base.dead());
        assert_eq!(beam.base.instance, -1);
        assert_eq!(beam.base.local.translation, Vector::new(10.0, 0.0, -10.0));
        assert_eq!(beam.state.lifetime, 0.3);
        set.release(id, &mut NoParticles);
        let mut batch = EffectVertexBatch::default();
        let mut frames = 0;
        while set.get(id).is_some() {
            set.walk(
                BEAM_EFFECT_TYPE,
                0.1,
                &CAM,
                &frame(&host),
                &mut batch,
                &mut NoParticles,
            );
            frames += 1;
        }
        // 0.3 - 0.1 is a tie in f32 that rounds up, so a residue is left
        // after three frames of 0.1 s.
        assert_eq!(frames, 4);
    }

    #[test]
    fn start_links_a_beam_and_a_missing_texture_kills_it() {
        use crate::render::effects::beam::{BeamStart, start_beam};
        let host = Host { alive: true };
        let mut set = EffectSet::default();
        let id = set.insert(BeamEffect::new(3));
        let shape = beam_at(0.0).shape;
        assert_eq!(
            start_beam(&mut set, id, None, &frame(&host), |b| b),
            BeamStart::NoBeam
        );
        assert!(set.bucket(BEAM_EFFECT_TYPE).is_empty());
        assert_eq!(
            start_beam(&mut set, id, shape, &frame(&host), |b| b),
            BeamStart::Started
        );
        assert_eq!(set.bucket(BEAM_EFFECT_TYPE).front(), Some(&id));
        assert_eq!(set.get(id).map(|b| b.base.ref_count), Some(2));
        let other = set.insert(BeamEffect::new(BEAM_EFFECT_TYPE));
        let no_texture = WalkFrame {
            beam_texture: false,
            ..frame(&host)
        };
        assert_eq!(
            start_beam(&mut set, other, shape, &no_texture, |b| b),
            BeamStart::NoTexture
        );
        assert!(
            set.get(other)
                .is_some_and(|b| b.base.dead() && b.base.linked)
        );
    }

    /// In a release game the effect stays where the last walk saw it, is
    /// counted and can still be killed (D1404).
    #[test]
    fn an_effect_that_loses_its_object_stays_and_is_counted() {
        let mut base = EffectBase::new(0);
        base.attach(Some(1), 3, Transform::IDENTITY);
        let seen = Transform::new(Matrix::IDENTITY, Vector::new(4.0, 5.0, 6.0));
        base.last_world = Some(seen);
        let before = lost_objects();
        base.lose_object();
        assert_eq!(lost_objects(), before + 1);
        assert_eq!((base.instance, base.watch), (-1, None));
        assert_eq!(base.local.translation, seen.translation);
        base.kill(&Host { alive: false });
        assert!(base.dead());
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "recurses without end")]
    fn freezing_an_orphaned_instance_is_the_reference_s_endless_recursion() {
        let host = Host { alive: false };
        let mut base = EffectBase::new(0);
        base.attach(Some(1), 3, Transform::IDENTITY);
        base.freeze_to_world(&host);
    }
}
