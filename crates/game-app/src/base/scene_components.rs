//! The objects a Gf script spawns for its entities (`gf_script_spawn.cpp`,
//! `gf_scenescript_camera.cpp`, `gf_scenescript_marker.cpp`,
//! `gf_scenescript_scene.cpp` and `gf_script.cpp`'s camera pool; work
//! package P5.9).
//!
//! Each spawned object is attached to its entity in the script's engine,
//! which drives it through [`EntityControls`]. A camera holds a slot of
//! the Gf camera pool ([`CameraPool`]): the pool's active slot is the one
//! whose writes reach its room's camera, which the pool queues for the
//! host to apply ([`CameraPool::take_writes`]). A marker keeps its world
//! pose. A reference entity forwards to the created entity of that name in
//! a findable sequence's running script, or to the room's camera or
//! setpoint of that name.
//!
//! The scene object keeps its ambient colour and sets the room fog
//! (`GfFog`, kept with the pool); a light (`SceneScript_Light`) holds an
//! engine light in the script light registry, also kept with the pool,
//! which the room draw reads, and answers the reverb events through the
//! sound manager's reverb (`SetEaxPreview`, kept with the pool too).

use std::cell::RefCell;
use std::rc::Rc;

use std::sync::Arc;

use game_sim::object::bounds::HardpointSummary;
use neuron_client::engine::{AimDesc, DeformableId, SceneHandle};

use super::character_object::SharedCharacter;
use crate::gf_fog::GfFog;
use crate::gf_light::{D3dLight8, GfLightRegistry, GfLightWrapper, SharedLight};
use neuron_client::scene_script::playback::{EntityControls, EventRef, interface};
use neuron_core::anim::AnimScript;
use neuron_core::math::{Matrix, Vector, mul_matrix, transform_matrix, transpose_transform};
use neuron_core::scene::InstanceId;
use neuron_core::scene_script::entity::LightProps;
use neuron_core::scene_script::event::EventPayload;

pub use super::room_data::Frame;

impl Default for Frame {
    /// The identity frame.
    fn default() -> Self {
        Frame::IDENTITY
    }
}

impl Frame {
    fn matrix(&self) -> Matrix {
        mat(&self.orient)
    }

    /// `Csys::trans_from_frame(Vector)`: the rotated point, then the
    /// position added.
    #[must_use]
    pub fn pos_from_frame(&self, local: [f32; 3]) -> [f32; 3] {
        let r = transform_matrix(&self.matrix(), vec3(local));
        [r.x + self.pos[0], r.y + self.pos[1], r.z + self.pos[2]]
    }

    /// `Csys::trans_from_frame(Matrix)`: `Orient * local`.
    #[must_use]
    pub fn orient_from_frame(&self, local: &[f32; 9]) -> [f32; 9] {
        words(&mul_matrix(&self.matrix(), &mat(local)))
    }

    /// `Csys::trans_to_frame(Vector)`: the difference rotated back.
    #[must_use]
    pub fn pos_to_frame(&self, world: [f32; 3]) -> [f32; 3] {
        let d = Vector {
            x: world[0] - self.pos[0],
            y: world[1] - self.pos[1],
            z: world[2] - self.pos[2],
        };
        let r = transpose_transform(&self.matrix(), d);
        [r.x, r.y, r.z]
    }

    /// `Csys::trans_to_frame(Matrix)`: the transposed orientation times
    /// `world`.
    #[must_use]
    pub fn orient_to_frame(&self, world: &[f32; 9]) -> [f32; 9] {
        let o = &self.orient;
        let transposed = [o[0], o[3], o[6], o[1], o[4], o[7], o[2], o[5], o[8]];
        words(&mul_matrix(&mat(&transposed), &mat(world)))
    }

    /// `Csys::trans_from_frame(Csys)` (`operator*`).
    #[must_use]
    pub fn from_frame(&self, local: &Frame) -> Frame {
        Frame {
            pos: self.pos_from_frame(local.pos),
            orient: self.orient_from_frame(&local.orient),
        }
    }

    /// `Csys::get_inverse`: the position rotated back and negated, the
    /// orientation transposed.
    #[must_use]
    pub fn inverse(&self) -> Frame {
        let back = transpose_transform(&self.matrix(), vec3(self.pos));
        let o = &self.orient;
        Frame {
            pos: [-back.x, -back.y, -back.z],
            orient: [o[0], o[3], o[6], o[1], o[4], o[7], o[2], o[5], o[8]],
        }
    }

    /// `Csys::trans_to_frame(Csys)`.
    #[must_use]
    pub fn to_frame(&self, world: &Frame) -> Frame {
        Frame {
            pos: self.pos_to_frame(world.pos),
            orient: self.orient_to_frame(&world.orient),
        }
    }
}

/// `ShipInverseFrame`: the rigid inverse of `rotation` and `position`
/// (the transposed rotation, the position rotated by it and negated).
fn rigid_inverse(rotation: &Matrix, position: Vector) -> neuron_core::math::Transform {
    let r = transpose_transform(rotation, position);
    neuron_core::math::Transform::new(
        rotation.transpose(),
        Vector {
            x: -r.x,
            y: -r.y,
            z: -r.z,
        },
    )
}

/// `GfShipMountOffset(summary, "HpMount", ship)`: the compound offset of a
/// script's `PlayerShip` entity, the ship's frame seen from its `HpMount`
/// hardpoint (the hardpoint's local frame inverted, times its instance's
/// inverse transform, times the ship's); the identity without the
/// hardpoint. The summary is the ship's `Visuals.Summary`
/// (`GetHardpointSummary`), made before the loadout was attached, so the
/// last `HpMount` of its name is the ship's own and not an attached item's
/// (PT4); without one the ship's tree as it stands.
#[must_use]
pub fn ship_mount_offset(
    scene: &neuron_core::scene::Engine,
    summary: Option<&HardpointSummary>,
    ship: Option<InstanceId>,
) -> Frame {
    let analyzed;
    let summary = if let Some(s) = summary {
        s
    } else {
        let mut s = HardpointSummary::default();
        s.analyze_instance(scene, ship);
        analyzed = s;
        &analyzed
    };
    let Some(index) = summary.find_name(b"HpMount") else {
        return Frame::IDENTITY;
    };
    let entry = &summary.entries[index];
    let hp = scene.instance_transform(entry.instance);
    let root = scene.instance_transform(ship);
    let relative =
        neuron_core::math::mul_transform(&rigid_inverse(&hp.rotation, hp.translation), &root);
    let local = rigid_inverse(&entry.info.orientation(), entry.info.position());
    let result = neuron_core::math::mul_transform(&local, &relative);
    Frame {
        pos: [
            result.translation.x,
            result.translation.y,
            result.translation.z,
        ],
        orient: words(&result.rotation),
    }
}

fn mat(w: &[f32; 9]) -> Matrix {
    Matrix {
        m: [[w[0], w[1], w[2]], [w[3], w[4], w[5]], [w[6], w[7], w[8]]],
    }
}

fn words(m: &Matrix) -> [f32; 9] {
    let r = &m.m;
    [
        r[0][0], r[0][1], r[0][2], r[1][0], r[1][1], r[1][2], r[2][0], r[2][1], r[2][2],
    ]
}

fn vec3(v: [f32; 3]) -> Vector {
    Vector {
        x: v[0],
        y: v[1],
        z: v[2],
    }
}

/// The pool's size.
pub const CAMERA_SLOTS: usize = 0x100;

/// One pool slot (`FGfCameraSlot`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraSlot {
    /// The room whose camera the slot drives (`+0x00`).
    pub room: Option<u32>,
    pub pos: [f32; 3],
    pub orient: [f32; 9],
    pub half_fov_x: f32,
    pub z_near: f32,
    pub z_far: f32,
}

impl Default for CameraSlot {
    /// `ResetSlot`.
    fn default() -> Self {
        CameraSlot {
            room: None,
            pos: [0.0; 3],
            orient: Frame::IDENTITY.orient,
            half_fov_x: 35.0,
            z_near: 0.25,
            z_far: 1_000_000.0,
        }
    }
}

/// A write to a room's camera (`RoomCameraSet*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraWrite {
    Position([f32; 3]),
    Orientation([f32; 9]),
    HalfFovX(f32),
    ZNear(f32),
    ZFar(f32),
}

/// The Gf camera pool (`G_GfCameraPool`).
#[derive(Clone, Debug)]
pub struct CameraPool {
    pub slots: Vec<CameraSlot>,
    pub priority: Vec<i32>,
    pub can_be_active: Vec<bool>,
    pub occupied: Vec<bool>,
    /// -1 for none.
    pub active: i32,
    writes: Vec<(u32, CameraWrite)>,
    /// The room fog state (`G_GfFog`), which a SCENE's fog control sets;
    /// it is kept with the pool because both are the Gf scripts' globals
    /// that every spawned object's controls reach.
    pub fog: GfFog,
    /// The script light registry (`G_GfLightRegistry`), which the LIGHT
    /// entities' lights fill; kept with the pool as the fog is.
    pub lights: GfLightRegistry,
    /// The sound manager's reverb (`NeuronRuntime::Sound`'s
    /// `SetEaxPreview` and `GetEaxPreview`), which a SCENE's reverb
    /// control sets and reads; none without a sound manager.
    pub reverb: Option<Rc<neuron_client::engine::sound::SharedReverb>>,
}

impl Default for CameraPool {
    /// `Reset`.
    fn default() -> Self {
        CameraPool {
            slots: vec![CameraSlot::default(); CAMERA_SLOTS],
            priority: vec![-1; CAMERA_SLOTS],
            can_be_active: vec![false; CAMERA_SLOTS],
            occupied: vec![false; CAMERA_SLOTS],
            active: -1,
            writes: Vec::new(),
            fog: GfFog::default(),
            lights: GfLightRegistry::default(),
            reverb: None,
        }
    }
}

/// The pool, shared by the cameras that hold its slots.
pub type SharedPool = Rc<RefCell<CameraPool>>;

impl CameraPool {
    /// `Allocate(priority, camera, can_be_active)`: the first free slot,
    /// active when it may be and outranks the active one; -1 when all are
    /// taken.
    pub fn allocate(&mut self, priority: i32, room: Option<u32>, can_be_active: bool) -> i32 {
        let Some(slot) = self.occupied.iter().position(|o| !o) else {
            return -1;
        };
        self.slots[slot] = CameraSlot {
            room,
            ..CameraSlot::default()
        };
        self.priority[slot] = priority;
        self.can_be_active[slot] = can_be_active;
        self.occupied[slot] = true;
        let active = usize::try_from(self.active).map_or(-0x100, |a| self.priority[a]);
        if can_be_active && priority > active {
            self.active = slot as i32;
        }
        slot as i32
    }

    /// `Free(slot)`: the slot emptied; when it was the active one, the
    /// highest occupied slot that may be active takes over and its whole
    /// state goes to its camera. A slot out of range (-1) does nothing
    /// (the reference writes before the pool, D1707).
    pub fn free(&mut self, slot: i32) {
        let Ok(at) = usize::try_from(slot) else {
            return;
        };
        if at >= CAMERA_SLOTS {
            return;
        }
        let was_active = slot == self.active;
        self.slots[at] = CameraSlot::default();
        self.priority[at] = -1;
        self.can_be_active[at] = false;
        self.occupied[at] = false;
        if !was_active {
            return;
        }
        let mut best = -1;
        let mut best_priority = -0x100;
        for i in 0..CAMERA_SLOTS {
            if self.occupied[i] && self.can_be_active[i] && self.priority[i] > best_priority {
                best_priority = self.priority[i];
                best = i as i32;
            }
        }
        self.active = best;
        if let Ok(b) = usize::try_from(best) {
            let s = self.slots[b];
            self.push(b, CameraWrite::Position(s.pos));
            self.push(b, CameraWrite::Orientation(s.orient));
            self.push(b, CameraWrite::HalfFovX(s.half_fov_x));
            self.push(b, CameraWrite::ZNear(s.z_near));
            self.push(b, CameraWrite::ZFar(s.z_far));
        }
    }

    fn push(&mut self, slot: usize, write: CameraWrite) {
        if let Some(room) = self.slots[slot].room {
            self.writes.push((room, write));
        }
    }

    fn slot_mut(&mut self, slot: i32) -> Option<&mut CameraSlot> {
        usize::try_from(slot)
            .ok()
            .and_then(|s| self.slots.get_mut(s))
    }

    /// A slot's field set, and its camera's when the slot is active.
    fn set(&mut self, slot: i32, write: CameraWrite) {
        let Some(s) = self.slot_mut(slot) else {
            return;
        };
        match write {
            CameraWrite::Position(p) => s.pos = p,
            CameraWrite::Orientation(o) => s.orient = o,
            CameraWrite::HalfFovX(v) => s.half_fov_x = v,
            CameraWrite::ZNear(v) => s.z_near = v,
            CameraWrite::ZFar(v) => s.z_far = v,
        }
        if slot == self.active {
            self.push(slot as usize, write);
        }
    }

    /// A write to a room's camera made outside the pool (a sequence's
    /// camera restore), queued after the pool's own.
    pub fn queue(&mut self, room: u32, write: CameraWrite) {
        self.writes.push((room, write));
    }

    /// The writes to the rooms' cameras since the last take, in order.
    pub fn take_writes(&mut self) -> Vec<(u32, CameraWrite)> {
        std::mem::take(&mut self.writes)
    }
}

/// What a spawned object is.
#[derive(Clone, Debug, PartialEq)]
pub enum ComponentKind {
    /// `SceneScript_Camera`: its pool slot (`+0x6c`).
    Camera { slot: i32 },
    /// `SceneScript_Marker`: its world pose (`+0x6c`, `+0x78`).
    Marker { world: Frame },
    /// `SceneScript_Scene`: its ambient colour (`+0x6c`).
    Scene { ambient: [f32; 3] },
    /// A reference to another script's object, or to none.
    Reference { target: Option<SharedComponent> },
    /// `SceneScript_Compound`: a prop's engine instance driven through its
    /// offset.
    Compound(Box<Compound>),
    /// `SceneScript_Sound`.
    Sound(Box<ScriptSound>),
    /// `SceneScript_Deformable`: a character the script drives.
    Deformable(Box<Deformable>),
    /// `SceneScript_Light`: an engine light in the script light registry.
    Light(Box<ScriptLight>),
    /// `SceneScript_PlayerEngineSound`: the player ship's engine sounds
    /// (`GfObjectShip`'s `StartEngineSound`, `StopEngineSound`,
    /// `SetEngineSoundAttenuation`), queued for the host; its attenuation
    /// (`+0x6c`).
    PlayerEngineSound {
        attenuation: f32,
        sounds: SharedSounds,
    },
    /// `SceneScript_Psys`: a particle effect of a visual effect, queued
    /// for the client.
    Psys(Box<ScriptPsys>),
    /// `SceneScript_PlayerEnginePsys` (a "PlayerShipEngines" PSYS): the Gf
    /// ship's engine flames (`StartEngineEffects`, `StopEngineEffects`,
    /// `SetEngineSparam`), queued for the host; its `sparam` (`+0x6c`).
    PlayerEnginePsys { sparam: f32, queue: SharedPsys },
}

/// `SceneScript_Psys` (`gf_scenescript_psys.cpp`): the transform it hands
/// its effect at each tick, kept as given (`+0x78` position, `+0x84`
/// rotation: no script frame), and its `sparam` (`+0xa8`). Its visual
/// effect (`BindVisEffect`) and its particle effect (`Particles`) are the
/// client's, reached through its commands by its serial.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptPsys {
    pub serial: u32,
    /// Rotation (row-major), then position.
    pub local: [f32; 12],
    pub sparam: f32,
    pub queue: SharedPsys,
}

impl ScriptPsys {
    /// `BindVisEffect(template)`: a new particle system of the visual
    /// effect `nickname`.
    #[must_use]
    pub fn bind(nickname: &[u8], queue: SharedPsys) -> Self {
        let serial = next_psys_serial();
        queue.borrow_mut().push(PsysCommand::Bind {
            serial,
            nickname: nickname.to_vec(),
        });
        let mut local = [0.0; 12];
        local[0] = 1.0;
        local[4] = 1.0;
        local[8] = 1.0;
        ScriptPsys {
            serial,
            local,
            sparam: 0.0,
            queue,
        }
    }

    fn push(&self, command: PsysCommand) {
        self.queue.borrow_mut().push(command);
    }

    /// `Stop`: `StopEffect`, then the visual effect released.
    fn stop(&self) {
        self.push(PsysCommand::Stop {
            serial: self.serial,
        });
        self.push(PsysCommand::Release {
            serial: self.serial,
        });
    }
}

/// A new particle system's serial, unique in the process.
#[must_use]
pub fn next_psys_serial() -> u32 {
    static SERIAL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
    SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// What the scene scripts' particle systems ask of the client's particle
/// system, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum PsysCommand {
    /// `BindVisEffect`: the visual effect found and referenced
    /// (`VisEffectArchAddRef`), or the reference's error.
    Bind { serial: u32, nickname: Vec<u8> },
    /// `Start`: with a visual effect, its particle effect made.
    Start { serial: u32 },
    /// `Tick(ms)`: the effect placed at the kept transform
    /// (`IFxEffect::Slot3(1, xform)`), then composed and updated by `dt`,
    /// the tick's milliseconds over 1000 (`Slot7(dt)`, `Slot8(dt)`).
    Tick {
        serial: u32,
        xform: [f32; 12],
        dt: f32,
    },
    /// `SetSparam`'s outer time (`Slot6`).
    Sparam { serial: u32, value: f32 },
    /// `StopEffect`: the particle effect destroyed.
    Stop { serial: u32 },
    /// The visual effect released (`VisEffectArchRelease`).
    Release { serial: u32 },
    /// `FSceneScriptPlayerEnginePsys::Start`: the Gf ship's
    /// `StartEngineEffects`, which the host turns into its flames' commands.
    EngineStart,
    /// `StopEffect`: the Gf ship's `StopEngineEffects`.
    EngineStop,
    /// `SetSparam`: the Gf ship's `SetEngineSparam`.
    EngineSparam { value: f32 },
    /// `FObjectShipEngineFx::Start`'s `Particles.Create(Arch->VisEffect)`:
    /// the engine flame effect archetype's visual effect referenced and its
    /// particle effect made (an archetype it lacks is reported).
    Flame { serial: u32, effect_id: u32 },
    /// `FObjectShipEngineFx::Update`: the effect placed through slot 0
    /// (`Slot3(0, xform)`), then composed and updated by `dt`.
    FlameTick {
        serial: u32,
        xform: [f32; 12],
        dt: f32,
    },
    /// `IFxEffect::Slot13(flags)` (1: the emitters stopped).
    Dispatch { serial: u32, flags: u32 },
    /// `Slot11(flags)`, and a finished effect destroyed with its visual
    /// effect (`Particles.Destroy`).
    Poll { serial: u32, flags: u32 },
}

/// The particle systems' commands, shared by the scripts and drained by
/// the client after the location's step.
pub type SharedPsys = Rc<RefCell<Vec<PsysCommand>>>;

/// `SceneScript_Light` (`gf_scenescript_light.cpp`): its light wrapper
/// (`+0x6c`), shared with the script light registry slot it holds
/// (`+0x70`, -1 for none), the orientation the script last set (`+0x74`)
/// and the light's direction in it (`+0x98`).
#[derive(Clone, Debug)]
pub struct ScriptLight {
    pub light: SharedLight,
    pub registry_index: i32,
    pub orient: [f32; 9],
    pub direction: [f32; 3],
}

impl PartialEq for ScriptLight {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.light, &other.light) && self.registry_index == other.registry_index
    }
}

impl ScriptLight {
    /// `new SceneScript_Light(frame, owner, desc)`: a wrapper made at the
    /// entity's position and orientation (not the script's frame) with the
    /// props' `D3DLIGHT8`, looking along their direction, of the entity's
    /// light group; registered with the props' on word.
    pub fn new(
        pos: [f32; 3],
        orient: [f32; 9],
        props: &LightProps,
        group: u8,
        registry: &mut GfLightRegistry,
    ) -> ScriptLight {
        let mut frame = [0.0; 12];
        frame[..3].copy_from_slice(&pos);
        frame[3..].copy_from_slice(&orient);
        let light = Rc::new(RefCell::new(GfLightWrapper::create(
            &frame,
            &light_props_d3d(props),
            props.direction,
            group,
        )));
        let registry_index = registry.add(light.clone(), props.on != 0);
        ScriptLight {
            light,
            registry_index,
            orient,
            direction: props.direction,
        }
    }

    /// The direction carried into the orientation, looked along.
    fn push_orientation(&mut self) {
        let (orient, direction) = (self.orient, self.direction);
        self.light.borrow_mut().light.look_along(&orient, direction);
    }

    /// `Stop`: the registry slot cleared (no -1 test there: a -1 slot is
    /// none here), the index -1.
    pub fn stop(&mut self, registry: &mut GfLightRegistry) {
        if let Ok(index) = usize::try_from(self.registry_index) {
            registry.remove(index);
        }
        self.registry_index = -1;
    }
}

/// The props' `D3DLIGHT8` (`SceneScriptLightPropsD3d`: the 26 words from
/// the light type to the cutoff).
#[must_use]
pub fn light_props_d3d(props: &LightProps) -> D3dLight8 {
    let mut d = [0; 26];
    d[0] = props.light_type.cast_unsigned();
    for (i, v) in props.diffuse.iter().enumerate() {
        d[1 + i] = v.to_bits();
    }
    for (i, v) in props.specular.iter().enumerate() {
        d[5 + i] = v.to_bits();
    }
    for (i, v) in props.ambient.iter().enumerate() {
        d[9 + i] = v.to_bits();
    }
    for (i, v) in props.unused_17.iter().enumerate() {
        d[13 + i] = v.cast_unsigned();
    }
    d[19] = props.range.to_bits();
    d[20] = props.unused_1e;
    for (i, v) in props.atten.iter().enumerate() {
        d[21 + i] = v.to_bits();
    }
    d[24] = props.theta.to_bits();
    d[25] = props.cutoff.to_bits();
    d
}

/// `GetLight`: the light type to the cutoff from a `D3DLIGHT8`.
fn d3d_into_props(d: &D3dLight8, props: &mut LightProps) {
    let f = |i: usize| f32::from_bits(d[i]);
    props.light_type = d[0].cast_signed();
    props.diffuse = [f(1), f(2), f(3), f(4)];
    props.specular = [f(5), f(6), f(7), f(8)];
    props.ambient = [f(9), f(10), f(11), f(12)];
    for (i, v) in props.unused_17.iter_mut().enumerate() {
        *v = d[13 + i].cast_signed();
    }
    props.range = f(19);
    props.unused_1e = d[20];
    props.atten = [f(21), f(22), f(23)];
    props.theta = f(24);
    props.cutoff = f(25);
}

/// A pose write of a script's character to its body
/// (`IDeformable::SetPosePos`, `SetPoseOri`, `SetHeight`), or one of its
/// motions started or stopped, which the host makes after each step, in
/// order.
#[derive(Clone, Debug, PartialEq)]
pub struct DeformCommand {
    pub body: DeformableId,
    pub pos: Option<[f32; 3]>,
    pub orient: Option<[f32; 9]>,
    pub height: Option<f32>,
    /// A motion of the body's script (`StartMotion`, `StopMotion`).
    pub motion: Option<MotionCommand>,
    /// What the oracle's `playerpose` record of it names; none for the
    /// writes the reference does not record.
    pub source: Option<Rc<PoseSource>>,
}

/// What an oracle `playerpose` record of a pose write or motion start
/// names: a DEFORMABLE's (the owning script's room, `Owner->Room`, and
/// file, the entity's name, and its character, which the record needs to
/// be its room's player character, `RoomControlPlayerCharacter`), or a
/// sequence's restore of the player (`StopPlayback`, the saved position),
/// recorded after its last write.
#[derive(Clone, Debug, PartialEq)]
pub enum PoseSource {
    Deformable {
        room: Option<u32>,
        script: Vec<u8>,
        actor: Vec<u8>,
        character: SharedCharacter,
    },
    Restore {
        pos: [f32; 3],
    },
}

/// A script's character motion (`FSceneScriptDeformable::StartMotion`,
/// `StopMotion`) for the host, which keeps each slot's playback.
#[derive(Clone, Debug, PartialEq)]
pub enum MotionCommand {
    /// `CharacterInfoDb::AcquireScript` of the animation, then
    /// `IDeformable::Play` with the event's times, weight, flags and
    /// heading into the slot (the DEFORMABLE's serial and the slot).
    Start {
        slot: (u32, usize),
        script: u32,
        animation: Vec<u8>,
        play: neuron_client::engine::DeformablePlay,
        /// The event's locked bone, blocked once the animation plays
        /// (`IAnimation2::RegisterHandle`).
        locked: Option<InstanceId>,
    },
    /// `IDeformable::DestroyHandle` of the slot's playback, then
    /// `CharacterInfoDb::ReleaseScript`.
    Stop { slot: (u32, usize), script: u32 },
    /// The event's locked bone released (`HasAnyHandle`), before its
    /// playback stops.
    Unlock { part: InstanceId },
    /// `IDeformable::StartAim` into the aim slot (the DEFORMABLE's serial
    /// and the slot), its channels blending in over `transition` seconds.
    StartAim {
        slot: (u32, usize),
        desc: Box<AimDesc>,
        transition: f32,
    },
    /// `UpdateIk`: the aim's target moved.
    AimTargets {
        slot: (u32, usize),
        pos: [f32; 3],
        orient: [f32; 9],
    },
    /// `IDeformable::StopAim` of the slot's aim.
    StopAim { slot: (u32, usize) },
    /// `AdvanceTime(delta)`: the character's `Update` by the script time
    /// since the last one, which walks its body (with the OBJECTS and
    /// CHARACTERS options on).
    Advance { seconds: f32 },
}

/// `kMotionSlots` of `FSceneScriptDeformable`.
const DEFORMABLE_MOTION_SLOTS: usize = 32;

/// One of a DEFORMABLE's motions (`FMotionSlot`): the event and the
/// animation's id while active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct MotionSlot {
    active: bool,
    event: i32,
    script: u32,
}

/// `kAimSlots` of `FSceneScriptDeformable`.
const DEFORMABLE_AIM_SLOTS: usize = 32;

/// One of a DEFORMABLE's aims (`FAimSlot`): the event that keys it,
/// whether it started, and the chain's joints it blocks.
#[derive(Clone, Debug, Default, PartialEq)]
struct AimSlot {
    active: bool,
    started: bool,
    event: i32,
    joints: Vec<InstanceId>,
}

/// Who blocks a part ([`SharedBlocks`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocker {
    /// A motion's locked bone.
    Motion,
    /// An aim of the DEFORMABLE of that serial, on that body.
    Aim { serial: u32, body: DeformableId },
}

/// The parts blocked against aims, as the animation system holds them once
/// the scripts' commands queued so far are made (`IAnimation2`'s
/// `RegisterHandle`, `HasHandle` and `HasAnyHandle`): `StartIk` must answer
/// inside the script's step whether its aim starts, and the aim itself is
/// started after it.
pub type SharedBlocks = Rc<RefCell<std::collections::BTreeMap<InstanceId, Blocker>>>;

/// A take-over stops the character's own script, whose aims let their
/// joints go; its locked bones stay blocked, as in the reference.
pub fn release_aim_blocks(blocks: &SharedBlocks, of: DeformableId) {
    blocks
        .borrow_mut()
        .retain(|_, b| !matches!(b, Blocker::Aim { body, .. } if *body == of));
}

/// The DEFORMABLEs made, for their motion slots' keys.
static NEXT_DEFORMABLE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);

/// The scripts' deformable commands, for the host.
pub type SharedDeforms = Rc<RefCell<Vec<DeformCommand>>>;

/// `SceneScript_Deformable` (`gf_scenescript_deformable.cpp`): the
/// character a DEFORMABLE entity is bound to.
#[derive(Clone, Debug, PartialEq)]
pub struct Deformable {
    /// `+0x6c`.
    pub character: SharedCharacter,
    /// `+0x70`: the entity's name.
    pub actor_name: Option<Vec<u8>>,
    /// `+0x74`.
    pub floor_height: f32,
    /// The owning script's `+0x55`, which `Stop` hands the character.
    pub release: bool,
    scene: Option<SceneHandle>,
    deforms: SharedDeforms,
    /// The serial that keys its motion slots in the host.
    serial: u32,
    /// `Motions`.
    motions: [MotionSlot; DEFORMABLE_MOTION_SLOTS],
    /// `Aims`.
    aims: [AimSlot; DEFORMABLE_AIM_SLOTS],
    blocks: SharedBlocks,
    /// Its commands' oracle source.
    source: Rc<PoseSource>,
}

impl Deformable {
    /// The constructor: the character, the entity's name, the script's
    /// release flag; the owning script's room and file name its commands.
    #[must_use]
    pub fn new(
        character: SharedCharacter,
        actor_name: Option<Vec<u8>>,
        release: bool,
        scene: Option<SceneHandle>,
        deforms: SharedDeforms,
        blocks: SharedBlocks,
        owner: (Option<u32>, &[u8]),
    ) -> Deformable {
        let source = Rc::new(PoseSource::Deformable {
            room: owner.0,
            script: owner.1.to_vec(),
            actor: actor_name.clone().unwrap_or_default(),
            character: character.clone(),
        });
        Deformable {
            character,
            actor_name,
            floor_height: 0.0,
            release,
            scene,
            deforms,
            serial: NEXT_DEFORMABLE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            motions: [MotionSlot::default(); DEFORMABLE_MOTION_SLOTS],
            aims: Default::default(),
            blocks,
            source,
        }
    }

    /// `StartMotion`: the first idle slot takes the event and the
    /// animation's id (`CreateID`), and the host plays the animation on
    /// the body with the event's start time, transition, time scale,
    /// weight, flags and heading. With all 32 slots busy the reference
    /// plays into slot -1 (`Motions[-1]`); the port plays nothing (D1713).
    /// A locked bone the body has is blocked against aims.
    pub fn start_motion(
        &mut self,
        event: i32,
        flags: i32,
        motion: &MotionArgs<'_>,
        locked_bone: Option<&[u8]>,
    ) {
        let script = neuron_core::id::create_id(motion.animation);
        let Some(slot) = self.motions.iter().position(|m| !m.active) else {
            return;
        };
        self.motions[slot] = MotionSlot {
            active: true,
            event,
            script,
        };
        let Some(body) = self.character.borrow().lod.body else {
            return;
        };
        let locked = locked_bone.and_then(|bone| self.find_part(bone));
        if let Some(part) = locked {
            self.blocks
                .borrow_mut()
                .entry(part)
                .or_insert(Blocker::Motion);
        }
        self.deforms.borrow_mut().push(DeformCommand {
            body,
            pos: None,
            orient: None,
            height: None,
            motion: Some(MotionCommand::Start {
                slot: (self.serial, slot),
                script,
                animation: motion.animation.to_vec(),
                play: neuron_client::engine::DeformablePlay {
                    time: motion.start_time,
                    blend: motion.trans_time,
                    speed: motion.time_scale,
                    scale: motion.weight,
                    flags: flags.cast_unsigned(),
                    twist: motion.heading,
                },
                locked,
            }),
            source: Some(self.source.clone()),
        });
    }

    /// `AdvanceTime(delta)` (`gf_scenescript_deformable.cpp:251`): the
    /// character's `Update` with `delta * 0.001` seconds, a double the
    /// update stores to a `float` for the walk. The scripts call it at each
    /// event's start time and at the end of each update
    /// (`FrameUpdateEntities`), so a window that starts several motions
    /// walks the body between them. A character the script let go
    /// (`ScriptState` 2) is no longer the script's: the room's update
    /// restarts its own script.
    pub fn advance_time(&mut self, delta_ms: i32) {
        let Some(body) = self.character.borrow().lod.body else {
            return;
        };
        let seconds = (f64::from(delta_ms) * 0.001) as f32;
        self.deforms.borrow_mut().push(DeformCommand {
            body,
            pos: None,
            orient: None,
            height: None,
            motion: Some(MotionCommand::Advance { seconds }),
            source: Some(self.source.clone()),
        });
    }

    /// `Character->FindPart(name)`.
    fn find_part(&self, name: &[u8]) -> Option<InstanceId> {
        self.scene
            .as_ref()?
            .with_scene(|e| self.character.borrow_mut().find_part(e, name))
    }

    /// A command for the character's body, made after the step.
    fn command(&self, motion: MotionCommand) {
        if let Some(body) = self.character.borrow().lod.body {
            self.deforms.borrow_mut().push(DeformCommand {
                body,
                pos: None,
                orient: None,
                height: None,
                motion: Some(motion),
                source: Some(self.source.clone()),
            });
        }
    }

    /// `StartIk`: the chain from the named end effector up to its
    /// `count_to_root`-th ancestor aimed at the target (out of the script
    /// frame) in the first idle slot. True when the aim starts: the
    /// effector and the ancestor are there, a slot is idle, and
    /// `StartAim`'s own tests, a chain of at most four joints of which
    /// none is blocked. A slot whose aim does not start stays taken.
    pub fn start_ik(
        &mut self,
        frame: &Frame,
        event: i32,
        flags: i32,
        ik: &IkArgs<'_>,
        target: ([f32; 3], [f32; 9]),
    ) -> bool {
        let Some(body) = self.character.borrow().lod.body else {
            return false;
        };
        let Some(end) = self.find_part(ik.end_effector) else {
            return false;
        };
        // `GfEngineInstanceAncestor`; the joints are the chain's, the root
        // excluded.
        let mut joints = Vec::new();
        let mut root = Some(end);
        if let Some(scene) = self.scene.as_ref() {
            scene.with_scene(|e| {
                for _ in 0..ik.count_to_root {
                    joints.extend(root);
                    root = root.and_then(|i| e.instance_parent(Some(i)));
                }
            });
        }
        let Some(root) = root else {
            return false;
        };
        let Some(slot) = self.aims.iter().position(|a| !a.active) else {
            return false;
        };
        let aim_flags = {
            let event_flags = flags.cast_unsigned();
            let mut out = event_flags;
            if ik.point_at {
                out |= 0x40;
                if ik.count_to_root == 1 {
                    out |= 0x80;
                }
            }
            if ik.move_to {
                out |= 0x20;
            }
            if event_flags & 0x80 != 0 {
                out |= 0x100;
            }
            out
        };
        // `IkEvent::start` walks the joints from the effector up, blocking
        // each: a blocked one lets the ones before it go again, and so
        // does a chain too long.
        let started = {
            let mut blocks = self.blocks.borrow_mut();
            let blocked = joints.iter().any(|j| blocks.contains_key(j));
            let started = !blocked && joints.len() <= neuron_client::engine::AIM_MAX_JOINTS;
            if started {
                let by = Blocker::Aim {
                    serial: self.serial,
                    body,
                };
                blocks.extend(joints.iter().map(|&j| (j, by)));
            }
            started
        };
        self.aims[slot] = AimSlot {
            active: true,
            started,
            event,
            joints,
        };
        let (pos, orient) = (
            frame.pos_from_frame(target.0),
            frame.orient_from_frame(&target.1),
        );
        self.command(MotionCommand::StartAim {
            slot: (self.serial, slot),
            desc: Box::new(AimDesc {
                root: root.index().cast_signed(),
                end: end.index().cast_signed(),
                flags: aim_flags,
                target_pos: pos,
                target_orient: orient,
                damping: ik.damping,
                locks: Vec::new(),
            }),
            transition: ik.transition_duration,
        });
        if !started {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::TRACE_1,
                &format!(
                    "{SCRIPT_DEFORMABLE}(531) : TRACE_1:General:Invalid Deform::start_aim() command"
                ),
            );
        }
        started
    }

    /// `UpdateIk`: a started aim's target moved.
    pub fn update_ik(&mut self, frame: &Frame, event: i32, target: ([f32; 3], [f32; 9])) {
        let Some(slot) = self
            .aims
            .iter()
            .position(|a| a.active && a.event == event)
            .filter(|&slot| self.aims[slot].started)
        else {
            return;
        };
        self.command(MotionCommand::AimTargets {
            slot: (self.serial, slot),
            pos: frame.pos_from_frame(target.0),
            orient: frame.orient_from_frame(&target.1),
        });
    }

    /// `StopIk`: the event's aim stopped, when it started, and its slot
    /// free again.
    pub fn stop_ik(&mut self, event: i32) {
        if let Some(slot) = self.aims.iter().position(|a| a.active && a.event == event) {
            self.stop_aim(slot);
        }
    }

    fn stop_aim(&mut self, slot: usize) {
        let aim = std::mem::take(&mut self.aims[slot]);
        if aim.started {
            // Only what is still this DEFORMABLE's: an own script a
            // take-over destroyed is stopped after the step, when its
            // joints may be the taking script's ([`release_aim_blocks`]).
            let mut blocks = self.blocks.borrow_mut();
            for joint in &aim.joints {
                if matches!(blocks.get(joint), Some(Blocker::Aim { serial, .. }) if *serial == self.serial)
                {
                    blocks.remove(joint);
                }
            }
            drop(blocks);
            self.command(MotionCommand::StopAim {
                slot: (self.serial, slot),
            });
        }
    }

    /// `StopMotion`: the event's locked bone released, then the active slot
    /// of the event has its playback destroyed, its animation released and
    /// is reset; none, nothing (the reference reads `Motions[-1]`).
    pub fn stop_motion(&mut self, event: i32, locked_bone: Option<&[u8]>) {
        if let Some(part) = locked_bone.and_then(|bone| self.find_part(bone)) {
            self.blocks.borrow_mut().remove(&part);
            self.command(MotionCommand::Unlock { part });
        }
        let Some(slot) = self
            .motions
            .iter()
            .position(|m| m.active && m.event == event)
        else {
            return;
        };
        self.stop_slot(slot);
    }

    fn stop_slot(&mut self, slot: usize) {
        let m = std::mem::take(&mut self.motions[slot]);
        if let Some(body) = self.character.borrow().lod.body {
            self.deforms.borrow_mut().push(DeformCommand {
                body,
                pos: None,
                orient: None,
                height: None,
                motion: Some(MotionCommand::Stop {
                    slot: (self.serial, slot),
                    script: m.script,
                }),
                source: Some(self.source.clone()),
            });
        }
    }

    /// The character's root bone's world pose (`GetCharacterCsys`).
    #[must_use]
    pub fn character_pose(&self) -> Option<([f32; 3], [f32; 9])> {
        let root = self.character.borrow().root?;
        let scene = self.scene.as_ref()?;
        let p = scene.instance_position(Some(root));
        Some((
            [p.x, p.y, p.z],
            words(&scene.instance_orientation(Some(root))),
        ))
    }

    fn pose(&self, pos: Option<[f32; 3]>, orient: Option<[f32; 9]>, height: Option<f32>) {
        if let Some(body) = self.character.borrow().lod.body {
            self.deforms.borrow_mut().push(DeformCommand {
                body,
                pos,
                orient,
                height,
                motion: None,
                source: Some(self.source.clone()),
            });
        }
    }

    /// `SetFloorHeight(height)`: kept, and the character given the world
    /// y of the script-frame point (0, height, 0).
    fn set_floor_height(&mut self, frame: &Frame, height: f32) {
        self.floor_height = height;
        let y = frame.pos_from_frame([0.0, height, 0.0])[1];
        self.character.borrow_mut().height = y;
        self.pose(None, None, Some(y));
    }

    /// `GetHardpointXform(type, name)`: the world pose of the root (0), of
    /// the named hardpoint of the body (1) or of the named part (2,
    /// `FindPart`), into the script frame; any other type is the identity.
    fn hardpoint_xform(&self, frame: &Frame, target_type: i32, name: &[u8], xform: &mut [f32; 12]) {
        let Some(scene) = self.scene.as_ref() else {
            return;
        };
        let mut c = self.character.borrow_mut();
        let (pos, orient) = match target_type {
            0 => {
                let Some(root) = c.root else {
                    return;
                };
                let p = scene.instance_position(Some(root));
                (
                    [p.x, p.y, p.z],
                    words(&scene.instance_orientation(Some(root))),
                )
            }
            1 => {
                let Some(i) = c.hardpoints.find_name(name) else {
                    neuron_core::diag::dump(
                        neuron_core::diag::DumpFlags::ERROR,
                        &format!(
                            "{SCRIPT_DEFORMABLE}(613) : *** ERROR: Invalid hardpoint name {} in get_sub_part_transform()",
                            String::from_utf8_lossy(name)
                        ),
                    );
                    return;
                };
                let entry = &c.hardpoints.entries[i];
                let p = scene.instance_position(entry.instance);
                let instance = Frame {
                    pos: [p.x, p.y, p.z],
                    orient: words(&scene.instance_orientation(entry.instance)),
                };
                let hp = entry.info.position();
                (
                    instance.pos_from_frame([hp.x, hp.y, hp.z]),
                    instance.orient_from_frame(&words(&entry.info.orientation())),
                )
            }
            2 => {
                let Some(part) = scene.with_scene(|e| c.find_part(e, name)) else {
                    neuron_core::diag::dump(
                        neuron_core::diag::DumpFlags::WARNING,
                        &format!(
                            "{SCRIPT_DEFORMABLE}(597) : *** WARNING: Invalid part name {} in get_sub_part_transform()",
                            String::from_utf8_lossy(name)
                        ),
                    );
                    return;
                };
                let p = scene.instance_position(Some(part));
                (
                    [p.x, p.y, p.z],
                    words(&scene.instance_orientation(Some(part))),
                )
            }
            _ => ([0.0; 3], Frame::IDENTITY.orient),
        };
        xform[..9].copy_from_slice(&frame.orient_to_frame(&orient));
        xform[9..].copy_from_slice(&frame.pos_to_frame(pos));
    }

    /// `Stop` (slot 14): the actor name freed, every active motion's
    /// playback destroyed and its animation released (its locked bone stays
    /// blocked), every started aim stopped, the character's
    /// light group, layer and render mode cleared, and its script state
    /// reset with the owning script's flag.
    pub fn stop(&mut self) {
        self.actor_name = None;
        for slot in 0..DEFORMABLE_MOTION_SLOTS {
            if self.motions[slot].active {
                self.stop_slot(slot);
            }
        }
        for slot in 0..DEFORMABLE_AIM_SLOTS {
            self.stop_aim(slot);
        }
        let mut c = self.character.borrow_mut();
        c.light_group = 0;
        c.layer = 0;
        c.render_mode = 0;
        c.reset_script_state(self.release);
    }
}

/// A command of a script's sounds to the client's sounds, which the host
/// applies after each step, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum SoundCommand {
    /// `StartSound`'s play: the sound's token, archetype, flags (bit 0
    /// looping, bit 1 positioned) and start offset.
    Play {
        token: u32,
        sound_id: u32,
        flags: u8,
        offset: u32,
    },
    /// `StartSound`'s play of a voice line: the token, the voice
    /// profile, the message (its id and name), the flags and the offset.
    PlayVoice {
        token: u32,
        profile: u32,
        msg: u32,
        name: Vec<u8>,
        flags: u8,
        offset: u32,
    },
    /// `StartScriptSounds`' start of a streamed sound
    /// (`PlayClientSoundArch(…, 1)`, `AltStart`): its stream opened, not
    /// played; the token's source.
    Prestart {
        token: u32,
        sound_id: u32,
        flags: u8,
    },
    /// `PlayStreamedSoundEvent`'s `RestartClientStreamedSound` on a
    /// prestarted source, from the offset.
    RestartStreamed {
        token: u32,
        sound_id: u32,
        offset: u32,
    },
    /// `StartScriptSounds`' preload of a sound that is not streamed
    /// (`Acquire`).
    Acquire(ScriptArch),
    /// `StopScriptSounds`' release of it.
    ReleaseArch(ScriptArch),
    /// `StopSound`: the token's source stopped and released.
    Stop { token: u32 },
    /// `RefreshSound`: the attenuation (the script fade added when
    /// `use_fade`), the pan (already times 100) and the position.
    Refresh {
        token: u32,
        attenuation: f32,
        use_fade: bool,
        pan: f32,
        position: [f32; 3],
    },
    /// `SnapClientAudioFade`: the background ambience's attenuation.
    SnapFade(f32),
    /// `FObjectShip::StartEngineSound`: each engine's loop and rumble
    /// sounds on the ship's nozzle hardpoints.
    EngineStart,
    /// `FObjectShip::StopEngineSound`: their looping off.
    EngineStop,
    /// `FObjectShip::SetEngineSoundAttenuation`.
    EngineAttenuation(f32),
    /// `BindTemplate` of a background sound: the room's background music
    /// or ambience source as it is at the spawn
    /// (`BindClientBackgroundMusic`, `BindClientBackgroundAmbient`), held
    /// for the token with a reference.
    BindBackground { token: u32, music: bool },
    /// `~FSceneScriptSound` of a background sound: the borrowed source
    /// released, not stopped.
    ReleaseBackground { token: u32 },
    /// `RefreshSound` of a background sound: the source it bound takes the
    /// attenuation (no script fade), the pan (already times 100) and the
    /// position.
    RefreshBackground {
        token: u32,
        attenuation: f32,
        pan: f32,
        position: [f32; 3],
    },
}

/// The script sounds' queue, shared by their controls and the host.
#[derive(Debug, Default, PartialEq)]
pub struct SoundQueue {
    pub commands: Vec<SoundCommand>,
    next_token: u32,
}

impl SoundQueue {
    /// A new sound's token.
    pub fn token(&mut self) -> u32 {
        self.next_token = self.next_token.wrapping_add(1);
        self.next_token
    }
}

/// The queue, shared.
pub type SharedSounds = Rc<RefCell<SoundQueue>>;

/// The archetype a script sound plays: a `[Sound]` archetype or a voice
/// line (a profile and a message).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptArch {
    Sound(u32),
    Voice(u32, u32),
}

/// One START_SOUND event of a script (`FGfScriptSoundEvent`).
#[derive(Clone, Debug, PartialEq)]
pub struct SoundEventNode {
    /// The event.
    pub event_id: i32,
    /// `+0x00`: the sound's archetype, none when it has none.
    pub arch: Option<ScriptArch>,
    /// The archetype is streamed.
    pub streamer: bool,
    /// `+0x04`: the sound.
    pub sound: SharedComponent,
    /// `+0x08`, `+0x0c`.
    pub start_ms: i32,
    pub end_ms: i32,
    /// `+0x10`, `+0x11`.
    pub looping: bool,
    pub spatial: bool,
    /// The prestarted source's token (`Handle`).
    pub token: Option<u32>,
    pub started: bool,
}

/// A script's sound events, which its sounds' starts and stops reach.
pub type SharedSoundEvents = Rc<RefCell<Vec<SoundEventNode>>>;

/// `MakeKeyFlags(streamer, spatial, loop)`.
#[must_use]
pub fn key_flags(streamer: bool, spatial: bool, looping: bool) -> u8 {
    (u8::from(streamer) << 2) | (u8::from(spatial) << 1) | u8::from(looping)
}

/// `SceneScript_Sound`: its template and kind, the archetype it plays,
/// its audio words and its pose.
#[derive(Clone, Debug, PartialEq)]
pub struct ScriptSound {
    /// The source's token in the queue (the handle, `+0x80`).
    pub token: u32,
    /// `+0x6c`.
    pub template: Vec<u8>,
    /// `+0x74`: a voice line.
    pub voice: bool,
    /// `+0x75`.
    pub spatial: bool,
    /// `+0x76`, `+0x77`: the room's background ambience or music.
    pub ambient: bool,
    pub music: bool,
    /// `+0x7c`: the `[Sound]` archetype's id, none for a voice line or a
    /// background sound.
    pub sound_id: Option<u32>,
    /// A source plays for the token.
    pub playing: bool,
    /// `+0x84`: the script's fade applies.
    pub use_script_fade: bool,
    /// `+0x88`..`+0xa4`: attenuation, pan and the six words after them,
    /// as raw words.
    pub props: [u32; 8],
    /// `+0xa8`, `+0xb4`.
    pub local: Frame,
    pub sounds: SharedSounds,
    /// `+0x70`: a voice line's speaker.
    pub speaker: Option<Vec<u8>>,
    /// `+0x7c` of a voice line (`ResolveVoice`): the speaker's voice
    /// profile, the message id and its name.
    pub voice_line: Option<(u32, u32, Vec<u8>)>,
    /// `+0x78`: the line holds the script while it plays (the voice tail,
    /// D1711).
    pub holds: bool,
    /// The `[Sound]` archetype is streamed (`IsStreamer`).
    pub streamer: bool,
    /// The owning script's sound events.
    pub events: Option<SharedSoundEvents>,
}

impl ScriptSound {
    /// The constructor's state, then `BindTemplate`: the background
    /// ambience or music, or (not a voice line) the archetype of that
    /// name.
    #[must_use]
    pub fn new(template: &[u8], voice: bool, sounds: SharedSounds) -> ScriptSound {
        let token = sounds.borrow_mut().token();
        let ambient = neuron_core::hash::eq_ignore_case(template, b"BackgroundAmbient");
        let music = !ambient && neuron_core::hash::eq_ignore_case(template, b"BackgroundMusic");
        let sound_id = (!ambient && !music && !voice && !template.is_empty())
            .then(|| neuron_core::id::create_id(template));
        if ambient || music {
            sounds
                .borrow_mut()
                .commands
                .push(SoundCommand::BindBackground { token, music });
        }
        ScriptSound {
            token,
            template: template.to_vec(),
            voice,
            spatial: false,
            ambient,
            music,
            sound_id,
            playing: false,
            use_script_fade: false,
            props: [0, 0, 0x4e6e_6b28, 0x4e6e_6b28, 0x168, 0x168, 0, 0],
            local: Frame::IDENTITY,
            sounds,
            speaker: None,
            voice_line: None,
            holds: false,
            streamer: false,
            events: None,
        }
    }

    fn background(&self) -> bool {
        self.ambient || self.music
    }

    /// `RefreshSound`: with a source, its attenuation (plus the script's
    /// fade unless background or without `+0x84`), pan times 100 and
    /// position.
    pub fn refresh(&self) {
        let pan = f32::from_bits(self.props[1]);
        if self.background() {
            self.sounds
                .borrow_mut()
                .commands
                .push(SoundCommand::RefreshBackground {
                    token: self.token,
                    attenuation: f32::from_bits(self.props[0]),
                    pan: (f64::from(pan) * 100.0) as f32,
                    position: self.local.pos,
                });
            return;
        }
        if !self.playing {
            return;
        }
        self.sounds
            .borrow_mut()
            .commands
            .push(SoundCommand::Refresh {
                token: self.token,
                attenuation: f32::from_bits(self.props[0]),
                use_fade: !self.background() && self.use_script_fade,
                pan: (f64::from(pan) * 100.0) as f32,
                position: self.local.pos,
            });
    }

    /// `~FSceneScriptSound`'s part for a background sound: the source it
    /// bound at the spawn released.
    pub fn release_background(&mut self) {
        if self.background() {
            self.sounds
                .borrow_mut()
                .commands
                .push(SoundCommand::ReleaseBackground { token: self.token });
        }
    }

    /// `StopSound`: a foreground sound's source stopped and released.
    pub fn stop_sound(&mut self) {
        // `RemoveSoundEvent(Handle)`: the node holding this source leaves
        // the script's list.
        if !self.background()
            && self.playing
            && let Some(events) = &self.events
        {
            let mut list = events.borrow_mut();
            if let Some(at) = list.iter().position(|n| n.token == Some(self.token)) {
                list.remove(at);
            }
        }
        if !self.background() && self.playing {
            self.playing = false;
            self.sounds
                .borrow_mut()
                .commands
                .push(SoundCommand::Stop { token: self.token });
        }
    }

    /// `StartSound(desc, time)`: the sound stopped, then (unless the script
    /// is paused) its archetype played from the event's offset, looping by
    /// the event's flag bit 3; then refreshed.
    pub fn start_sound(&mut self, paused: bool, offset: i32, looping: bool, event_id: i32) {
        self.stop_sound();
        if paused {
            return;
        }
        if self.voice_line.is_none()
            && self.streamer
            && let Some(sound_id) = self.sound_id
        {
            // `PlayStreamedSoundEvent(event, offset)`: the event's
            // prestarted source restarted from the offset (and this sound's
            // handle), else a new streamed play the list does not keep.
            let held = self.events.as_ref().and_then(|events| {
                let mut list = events.borrow_mut();
                let node = list.iter_mut().find(|n| n.event_id == event_id)?;
                let token = node.token?;
                node.started = false;
                Some(token)
            });
            let mut queue = self.sounds.borrow_mut();
            match held {
                Some(token) => {
                    self.token = token;
                    queue.commands.push(SoundCommand::RestartStreamed {
                        token,
                        sound_id,
                        offset: offset.cast_unsigned(),
                    });
                }
                None => {
                    self.token = queue.token();
                    queue.commands.push(SoundCommand::Play {
                        token: self.token,
                        sound_id,
                        flags: key_flags(true, self.spatial, looping),
                        offset: offset.cast_unsigned(),
                    });
                }
            }
            drop(queue);
            self.playing = true;
            self.refresh();
            return;
        }
        if let Some((profile, msg, name)) = self.voice_line.clone() {
            let flags = u8::from(looping) | (u8::from(self.spatial) << 1);
            self.sounds
                .borrow_mut()
                .commands
                .push(SoundCommand::PlayVoice {
                    token: self.token,
                    profile,
                    msg,
                    name,
                    flags,
                    offset: offset.cast_unsigned(),
                });
            self.playing = true;
        } else if let Some(sound_id) = self.sound_id {
            let flags = u8::from(looping) | (u8::from(self.spatial) << 1);
            self.sounds.borrow_mut().commands.push(SoundCommand::Play {
                token: self.token,
                sound_id,
                flags,
                offset: offset.cast_unsigned(),
            });
            self.playing = true;
        }
        self.refresh();
    }

    /// `ResolveVoice(voice, actor)`: a voice line's message, the template,
    /// with the six `$BGCS_*` context tokens resolved through the speaking
    /// character (the faction rebuffs hold the script) and a
    /// `$BGCS_Rellan_<name>_<n>` template given a random index (`rand() *
    /// n >> 15`) over its last underscore, losing its leading `$B`; in the
    /// speaker's voice profile. Without a speaker the tokens stay (the
    /// reference reads through null there, D1711).
    pub fn resolve_voice(
        &mut self,
        voice: u32,
        talker: Option<&super::character_object::CharacterObject>,
        bgcs: &mut dyn FnMut(&super::character_object::CharacterObject, &[u8]) -> Vec<u8>,
        rand: &mut dyn FnMut() -> i32,
    ) {
        if !self.voice || self.template.is_empty() {
            return;
        }
        let t = self.template.clone();
        let is = |name: &[u8]| neuron_core::hash::eq_ignore_case(&t, name);
        let mut name = t.clone();
        if is(b"$BGCS_Base_Name")
            || is(b"$BGCS_Base_Run_By")
            || is(b"$BGCS_My_Faction_ML")
            || is(b"$BGCS_My_Faction_FM")
        {
            if let Some(c) = talker {
                name = bgcs(c, &t);
            }
            self.holds = false;
        }
        if is(b"$BGCS_Faction_Rebuff_ML") || is(b"$BGCS_Faction_Rebuff_FM") {
            if let Some(c) = talker {
                name = bgcs(c, &t);
            }
            self.holds = true;
        }
        let prefix = b"$BGCS_Rellan_";
        if t.len() >= prefix.len() && neuron_core::hash::eq_ignore_case(&t[..prefix.len()], prefix)
        {
            let at = t.iter().rposition(|&b| b == b'_').unwrap_or(0);
            let count = neuron_core::msvcrt::atoi(&t[at + 1..]);
            let product = rand().wrapping_mul(count);
            let pick = (product.wrapping_add((product >> 31) & 0x7fff)) >> 15;
            let mut scratch = t[..at].to_vec();
            scratch.extend_from_slice(pick.to_string().as_bytes());
            name = scratch[2..].to_vec();
            self.holds = false;
        }
        let msg = neuron_core::id::create_id(&name);
        self.voice_line = Some((voice, msg, name));
    }

    /// `SetAudioProps(props, mask)`: each masked word set; the
    /// attenuation also snaps the fade for the ambience; refreshed.
    pub fn set_audio_props(&mut self, words: &[u32; 8], mask: i32) {
        for (i, w) in words.iter().enumerate() {
            if mask & (1 << i) != 0 {
                self.props[i] = *w;
            }
        }
        if mask & 1 != 0 && self.ambient {
            self.sounds
                .borrow_mut()
                .commands
                .push(SoundCommand::SnapFade(f32::from_bits(words[0])));
        }
        self.refresh();
    }
}

/// The eight audio words of `props` as the C++ copies them (raw dwords).
#[must_use]
pub fn audio_words(props: &neuron_core::scene_script::entity::AudioProps) -> [u32; 8] {
    [
        props.attenuation.to_bits(),
        props.pan.to_bits(),
        props.dmin.to_bits(),
        props.dmax.to_bits(),
        props.ain.cast_unsigned(),
        props.aout.cast_unsigned(),
        props.atout.to_bits(),
        props.rmix.to_bits(),
    ]
}

/// `SceneScript_Compound`'s motion slots (`kMotionSlots`).
pub const MOTION_SLOTS: usize = 16;

/// `SceneScript_Compound`: the room object's instance it drives, its
/// animation script, the offset of the instance from the entity, the
/// entity's local pose, the sixteen motion slots and the instance's
/// hardpoints.
#[derive(Clone)]
pub struct Compound {
    /// `+0x70`: -1 (`None`) for none.
    pub instance: Option<InstanceId>,
    /// `+0x74`: the main script, -1 (`None`) for none.
    pub script: Option<Arc<AnimScript>>,
    /// `+0x78`.
    pub category: i32,
    /// `+0x7c`: the object takes the scene's ambient (`SetScene`).
    pub use_scene: bool,
    /// The instance's offset from the entity.
    pub offset: Frame,
    /// The entity's last pose, in the script's frame.
    pub local: Frame,
    /// Each slot's playback (-1 `None`), event id and playing byte.
    pub playback: [Option<u32>; MOTION_SLOTS],
    pub event: [i32; MOTION_SLOTS],
    pub playing: [bool; MOTION_SLOTS],
    /// The instance's hardpoints (`SetInstance`'s `analyze_instance`).
    pub hardpoints: HardpointSummary,
    /// The engine the instance lives in.
    pub scene: Option<SceneHandle>,
    /// `FObjectProp::bDetached` of the prop the spawn made for it: joined
    /// to another entity's hardpoint (`SetEntityPropDetached`), so the
    /// prop's own draw and its teardown leave the instance alone.
    pub detached: bool,
    /// Its room object (`+0x6c`: a referenced room prop, the Gf ship or a
    /// prop given to the room), by room and instance, and the queue its
    /// writes go to.
    pub room_object: Option<(u32, InstanceId, super::script_sequence::SharedRoomProps)>,
}

/// The flags a compound sets on its room object: `SpawnCompound`'s light
/// group, layer and render type, then `SetFlags`' visibility, light, fog
/// and running lights (`+0x14`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomObjectFlags {
    pub light_group: u8,
    pub layer: u8,
    pub render: i32,
    pub visible: bool,
    pub lit: bool,
    pub fog: bool,
    pub running_lights: bool,
}

/// A write to a room's object (a room prop or the Gf ship) found by its
/// engine instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomObjectWrite {
    pub room: u32,
    pub instance: InstanceId,
    pub change: RoomObjectChange,
}

/// What a [`RoomObjectWrite`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomObjectChange {
    /// The spawn's flags.
    Flags(RoomObjectFlags),
    /// The teardown's `SetScene(0)`: no ambient source.
    NoScene,
    /// `Stop`'s reset: light group 3, layer 0, render 0, running lights
    /// off.
    Reset,
}

impl std::fmt::Debug for Compound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Compound")
            .field("instance", &self.instance)
            .field("script", &self.script.is_some())
            .field("category", &self.category)
            .field("use_scene", &self.use_scene)
            .field("offset", &self.offset)
            .field("local", &self.local)
            .field("playback", &self.playback)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Compound {
    fn eq(&self, other: &Self) -> bool {
        self.instance == other.instance
            && self.category == other.category
            && self.use_scene == other.use_scene
            && self.offset == other.offset
            && self.local == other.local
            && self.playback == other.playback
            && self.event == other.event
            && self.playing == other.playing
    }
}

impl Compound {
    /// The constructor's state over `instance` (`SetInstance`: its
    /// hardpoints analysed).
    #[must_use]
    pub fn new(
        instance: Option<InstanceId>,
        script: Option<Arc<AnimScript>>,
        category: i32,
        use_scene: bool,
        offset: Frame,
        scene: Option<SceneHandle>,
    ) -> Compound {
        let mut hardpoints = HardpointSummary::default();
        if let Some(handle) = scene.as_ref() {
            handle.with_scene(|s| hardpoints.analyze_instance(s, instance));
        }
        Compound {
            instance,
            script,
            category,
            use_scene,
            offset,
            local: Frame::IDENTITY,
            playback: [None; MOTION_SLOTS],
            event: [-1; MOTION_SLOTS],
            playing: [false; MOTION_SLOTS],
            hardpoints,
            scene,
            detached: false,
            room_object: None,
        }
    }

    /// The compound's room object, when it has a room and an instance:
    /// the spawn's flags written to it now (`SpawnCompound`, `SetFlags`).
    pub fn bind_room_object(
        &mut self,
        room: Option<u32>,
        changes: &super::script_sequence::SharedRoomProps,
        flags: Option<RoomObjectFlags>,
    ) {
        let (Some(room), Some(instance)) = (room, self.instance) else {
            return;
        };
        self.room_object = Some((room, instance, changes.clone()));
        if let Some(flags) = flags {
            self.write_room_object(RoomObjectChange::Flags(flags));
        }
    }

    fn write_room_object(&self, change: RoomObjectChange) {
        if let Some((room, instance, changes)) = &self.room_object {
            changes.borrow_mut().writes.push(RoomObjectWrite {
                room: *room,
                instance: *instance,
                change,
            });
        }
    }

    /// `SetScene(0)`, at its script's teardown: only the prop the compound
    /// made (`bUseScene`) loses its ambient source.
    pub fn clear_scene(&self) {
        if self.use_scene {
            self.write_room_object(RoomObjectChange::NoScene);
        }
    }

    /// The instance's world pose (`GetInstancePosition`,
    /// `GetInstanceOrientation`).
    pub(crate) fn instance_pose(&self) -> Option<([f32; 3], [f32; 9])> {
        let scene = self.scene.as_ref()?;
        let p = scene.instance_position(self.instance);
        let o = scene.instance_orientation(self.instance);
        Some(([p.x, p.y, p.z], words(&o)))
    }

    /// `LocalFromInstance`'s orientation: the instance's orientation in
    /// the frame times the transposed offset.
    fn local_orient(&self, frame: &Frame, world: &[f32; 9]) -> [f32; 9] {
        let local = frame.orient_to_frame(world);
        let o = &self.offset.orient;
        let transposed = [o[0], o[3], o[6], o[1], o[4], o[7], o[2], o[5], o[8]];
        words(&mul_matrix(&mat(&local), &mat(&transposed)))
    }

    /// `StartMotion`: with a script, the first idle slot takes the event
    /// and plays its animation on the instance, evaluated from the
    /// event's times. With all sixteen slots busy the reference stores
    /// through slot -1; the port plays nothing (D1707).
    pub fn start_motion(&mut self, id: i32, flags: i32, motion: &MotionArgs<'_>) {
        let Some(script) = self.script.clone() else {
            return;
        };
        let Some(slot) = self.playing.iter().position(|p| !p) else {
            return;
        };
        self.event[slot] = id;
        self.playing[slot] = true;
        let Some(scene) = self.scene.as_ref() else {
            self.playback[slot] = None;
            return;
        };
        let playback = scene.play_script(&script, self.instance, motion.animation);
        self.playback[slot] = playback;
        if let Some(p) = playback {
            scene.eval_playback(
                p,
                flags.cast_unsigned(),
                motion.start_time,
                motion.time_scale,
                motion.trans_time,
                motion.weight,
                motion.trans_scale,
            );
        }
    }

    /// `StopMotion`: the playing slot of the event stopped, its playback
    /// destroyed and the slot reset.
    pub fn stop_motion(&mut self, id: i32) {
        if self.script.is_none() {
            return;
        }
        let Some(slot) = (0..MOTION_SLOTS).find(|&i| self.playing[i] && self.event[i] == id) else {
            return;
        };
        self.stop_slot(slot);
    }

    fn stop_slot(&mut self, slot: usize) {
        if let (Some(scene), Some(p)) = (self.scene.as_ref(), self.playback[slot]) {
            scene.stop_playback(p);
            scene.destroy_playback(p);
        }
        self.playback[slot] = None;
        self.event[slot] = -1;
        self.playing[slot] = false;
    }

    /// `Stop`: the hardpoints dropped, every playing slot stopped, and the
    /// room object back to light group 3, layer 0, render 0 and no
    /// running lights.
    pub fn stop(&mut self) {
        self.hardpoints.entries.clear();
        for slot in 0..MOTION_SLOTS {
            if self.playing[slot] {
                self.stop_slot(slot);
            }
        }
        self.playback = [None; MOTION_SLOTS];
        self.event = [-1; MOTION_SLOTS];
        self.playing = [false; MOTION_SLOTS];
        self.write_room_object(RoomObjectChange::Reset);
    }
}

/// A START_IK event's arguments (`FSceneScriptStartIkDesc`).
pub struct IkArgs<'a> {
    pub end_effector: &'a [u8],
    pub count_to_root: i32,
    pub point_at: bool,
    pub move_to: bool,
    pub damping: f32,
    pub transition_duration: f32,
}

/// A START_MOTION event's arguments.
pub struct MotionArgs<'a> {
    pub animation: &'a [u8],
    pub start_time: f32,
    pub time_scale: f32,
    pub trans_time: f32,
    pub weight: f32,
    pub trans_scale: f32,
    /// The heading about y; below 0 the root bone's own.
    pub heading: f32,
}

/// A spawned object (`FSceneScriptComponent`): the script's frame, the
/// entity's name and type, and what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    pub frame: Frame,
    pub name: Option<Vec<u8>>,
    /// The entity's type (`kSceneScriptEntity*`).
    pub entity_type: i32,
    /// The entity is a reference (flag bit 0).
    pub reference: bool,
    pub kind: ComponentKind,
}

/// The state of a SCENE, MARKER, CAMERA, MONITOR or COMPOUND entity at
/// the end of its script's spawn, before the script starts (the oracle's
/// `gfspawn` record).
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnRecord {
    pub index: i32,
    pub entity_type: i32,
    pub name: Vec<u8>,
    pub reference: bool,
    pub made: bool,
    pub detail: SpawnDetail,
}

/// What a [`SpawnRecord`] holds of its object.
#[derive(Clone, Debug, PartialEq)]
pub enum SpawnDetail {
    None,
    /// A compound: its instance, script, category, scene use, local pose
    /// and the instance's world pose.
    Compound {
        instance: bool,
        script: bool,
        category: i32,
        use_scene: bool,
        local: Frame,
        instance_pose: Option<([f32; 3], [f32; 9])>,
    },
    /// A created camera: its slot and the slot's state.
    Camera {
        slot: i32,
        state: Option<CameraSlot>,
    },
    /// A created marker's world pose.
    Marker(Frame),
    /// A created scene's ambient colour.
    Scene([f32; 3]),
    /// A DEFORMABLE's character: its record key and placement (-1 for
    /// none).
    Deformable {
        key: u32,
        placement: i32,
    },
}

impl SpawnRecord {
    /// The record of `object` for an entity of `entity_type`.
    #[must_use]
    pub fn of(
        index: i32,
        entity_type: i32,
        name: &[u8],
        reference: bool,
        object: Option<&SharedComponent>,
        pool: &CameraPool,
    ) -> SpawnRecord {
        let detail = match object.map(|o| o.borrow()) {
            Some(c) => match &c.kind {
                ComponentKind::Compound(k) => SpawnDetail::Compound {
                    instance: k.instance.is_some(),
                    script: k.script.is_some(),
                    category: k.category,
                    use_scene: k.use_scene,
                    local: k.local,
                    instance_pose: k.instance.and(k.instance_pose()),
                },
                _ if reference => SpawnDetail::None,
                ComponentKind::Camera { slot } => SpawnDetail::Camera {
                    slot: *slot,
                    state: usize::try_from(*slot)
                        .ok()
                        .and_then(|s| pool.slots.get(s))
                        .copied(),
                },
                ComponentKind::Marker { world } => SpawnDetail::Marker(*world),
                ComponentKind::Scene { ambient } => SpawnDetail::Scene(*ambient),
                ComponentKind::Deformable(d) => {
                    let c = d.character.borrow();
                    SpawnDetail::Deformable {
                        key: c.props.key,
                        placement: c.placement.map_or(-1, |p| i32::try_from(p).unwrap_or(-1)),
                    }
                }
                ComponentKind::Reference { .. }
                | ComponentKind::Sound(_)
                | ComponentKind::PlayerEngineSound { .. }
                | ComponentKind::PlayerEnginePsys { .. }
                | ComponentKind::Psys(_)
                | ComponentKind::Light(_) => SpawnDetail::None,
            },
            None => SpawnDetail::None,
        };
        SpawnRecord {
            index,
            entity_type,
            name: name.to_vec(),
            reference,
            made: object.is_some(),
            detail,
        }
    }
}

/// A spawned object, shared by the script that spawned it and the engine
/// it is attached to.
pub type SharedComponent = Rc<RefCell<Component>>;

/// `kSceneScriptEntity*` for the kinds this module spawns.
pub mod entity {
    pub const COMPOUND: i32 = 1;
    pub const DEFORMABLE: i32 = 2;
    pub const CAMERA: i32 = 3;
    pub const MONITOR: i32 = 4;
    pub const SOUND: i32 = 6;
    pub const MARKER: i32 = 7;
    pub const SCENE: i32 = 9;
    pub const LIGHT: i32 = 5;
    pub const PSYS: i32 = 13;
}

impl Component {
    /// `MatchesEntity(type, name)`: a created (not reference) object of
    /// the type and name.
    #[must_use]
    pub fn matches(&self, entity_type: i32, name: &[u8]) -> bool {
        !self.reference
            && self.entity_type == entity_type
            && self
                .name
                .as_deref()
                .is_some_and(|n| neuron_core::hash::eq_ignore_case(n, name))
    }

    /// `Stop`: a camera gives its slot back, a compound stops its
    /// motions.
    pub fn stop(&mut self, pool: &mut CameraPool) {
        match &mut self.kind {
            ComponentKind::Camera { slot } => pool.free(*slot),
            ComponentKind::Compound(c) => c.stop(),
            ComponentKind::Sound(s) => s.stop_sound(),
            ComponentKind::PlayerEngineSound { sounds, .. } => {
                sounds.borrow_mut().commands.push(SoundCommand::EngineStop);
            }
            ComponentKind::Deformable(d) => d.stop(),
            ComponentKind::Light(l) => l.stop(&mut pool.lights),
            ComponentKind::Psys(p) => p.stop(),
            // `FSceneScriptPlayerEnginePsys::Stop`: `StopEffect`.
            ComponentKind::PlayerEnginePsys { queue, .. } => {
                queue.borrow_mut().push(PsysCommand::EngineStop);
            }
            _ => {}
        }
    }
}

/// The objects one script spawned, by entity index (`FGfScript::Spawned`),
/// which a hardpoint connection reaches.
pub type SpawnTable = Rc<Vec<Option<SharedComponent>>>;

/// The controls the engine drives a spawned object through.
pub struct Controls {
    pub component: SharedComponent,
    pub pool: SharedPool,
    /// The script's spawned objects (`Owner->Spawned`), once its spawn
    /// has made them all; `None` for the spawn's own initial writes.
    pub spawned: Option<SpawnTable>,
}

/// `ScriptBase.cpp`, the hardpoint connections' reports.
const SCRIPT_BASE_FILE: &str = "Client\\Gf\\ScriptBase.cpp";

/// What a spawned object offers a hardpoint connection: its engine, the
/// instance under its own that holds the hardpoint `name`
/// (`HardpointSummary::find_name_instance` of `GetEngineInstance`), -1
/// (`None`) without one, and its name. A reference answers for its target;
/// an object without an instance has no engine.
fn hardpoint_holder(
    c: &SharedComponent,
    name: &[u8],
) -> (Option<SceneHandle>, Option<InstanceId>, Vec<u8>) {
    let c = c.borrow();
    let own = c.name.clone().unwrap_or_default();
    match &c.kind {
        ComponentKind::Compound(k) => (k.scene.clone(), k.hardpoints.find_name_instance(name), own),
        ComponentKind::Deformable(d) => (
            d.scene.clone(),
            d.character.borrow().hardpoints.find_name_instance(name),
            own,
        ),
        ComponentKind::Reference {
            target: Some(target),
        } => {
            let target = target.clone();
            drop(c);
            let (scene, instance, _) = hardpoint_holder(&target, name);
            (scene, instance, own)
        }
        _ => (None, None, own),
    }
}

impl Controls {
    /// The object a call reaches: a reference's target (none for a
    /// reference without one, which the reference reports), else itself.
    fn target(&self) -> Option<SharedComponent> {
        let c = self.component.borrow();
        match &c.kind {
            ComponentKind::Reference { target } => target.clone(),
            _ => Some(self.component.clone()),
        }
    }

    /// The object is a reference (`SceneScript_*Reference`).
    fn is_reference(&self) -> bool {
        matches!(
            self.component.borrow().kind,
            ComponentKind::Reference { .. }
        )
    }

    fn with<R>(&self, f: impl FnOnce(&mut Component, &mut CameraPool) -> R) -> Option<R> {
        let target = self.target()?;
        let mut c = target.borrow_mut();
        let mut pool = self.pool.borrow_mut();
        Some(f(&mut c, &mut pool))
    }

    /// The script's spawned object `index`, when there is one.
    fn spawned(&self, index: i32) -> Option<SharedComponent> {
        let table = self.spawned.as_ref()?;
        table.get(usize::try_from(index).ok()?).cloned().flatten()
    }

    /// `FSceneScriptComponent::ConnectEntityHardpoints(a, hp_a, b, hp_b)`:
    /// with both objects spawned, the instance holding `hp_a` joined to the
    /// one holding `hp_b` (`IHardpoint::ConnectHardpoints(B, hp_b, A,
    /// hp_a)`); a failed join is reported.
    fn connect_entities(&self, a: i32, hp_a: &[u8], b: i32, hp_b: &[u8]) {
        let (Some(ea), Some(eb)) = (self.spawned(a), self.spawned(b)) else {
            return;
        };
        let (scene, instance_a, name_a) = hardpoint_holder(&ea, hp_a);
        let (_, instance_b, name_b) = hardpoint_holder(&eb, hp_b);
        let joined = scene.is_some_and(|s| {
            s.connect_hardpoints(
                instance_b,
                neuron_core::hash::name_crc32(hp_b),
                instance_a,
                neuron_core::hash::name_crc32(hp_a),
            ) == 0
        });
        if !joined {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::ERROR,
                &format!(
                    "{SCRIPT_BASE_FILE}(94) : *** ERROR: Cannot connect hardpoint {} on entity {} to hardpoint {} on entity {}",
                    String::from_utf8_lossy(hp_b),
                    String::from_utf8_lossy(&name_b),
                    String::from_utf8_lossy(hp_a),
                    String::from_utf8_lossy(&name_a),
                ),
            );
        }
    }

    /// `DisconnectEntityHardpoints(a, hp_a, b, hp_b)`: the joint of the
    /// instance holding `hp_a` under the one holding `hp_b` destroyed
    /// (`DestroyJoint(B, A)`); one that was not there is reported.
    fn disconnect_entities(&self, a: i32, hp_a: &[u8], b: i32, hp_b: &[u8]) {
        let (Some(ea), Some(eb)) = (self.spawned(a), self.spawned(b)) else {
            return;
        };
        let (scene, instance_a, name_a) = hardpoint_holder(&ea, hp_a);
        let (_, _, name_b) = hardpoint_holder(&eb, hp_b);
        if !scene.is_some_and(|s| s.destroy_joint(instance_a)) {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::ERROR,
                &format!(
                    "{SCRIPT_BASE_FILE}(129) : *** ERROR: Cannot disconnect hardpoint {} on entity {} from hardpoint {} on entity {}",
                    String::from_utf8_lossy(hp_b),
                    String::from_utf8_lossy(&name_b),
                    String::from_utf8_lossy(hp_a),
                    String::from_utf8_lossy(&name_a),
                ),
            );
        }
    }

    /// `FGfScript::SetEntityPropDetached(index, detached)`: the sequence's
    /// prop of that object's instance marked (a COMPOUND's prop; nothing
    /// for another object).
    fn set_detached(&self, index: i32, detached: bool) {
        let Some(object) = self.spawned(index) else {
            return;
        };
        if let ComponentKind::Compound(k) = &mut object.borrow_mut().kind {
            k.detached = detached;
        }
    }

    /// The connect event's two hardpoint names.
    fn connect_names(event: &EventRef<'_>) -> (Vec<u8>, Vec<u8>) {
        match &event.desc.payload {
            EventPayload::Connect {
                hardpoint,
                parent_hardpoint,
            } => (
                hardpoint.clone().unwrap_or_default(),
                parent_hardpoint.clone().unwrap_or_default(),
            ),
            _ => (Vec::new(), Vec::new()),
        }
    }
}

impl EntityControls for Controls {
    fn interfaces(&self) -> u32 {
        let c = self.component.borrow();
        match c.entity_type {
            entity::CAMERA | entity::MONITOR => interface::GEO | interface::CAMERA,
            entity::MARKER => interface::GEO,
            entity::COMPOUND => interface::GEO | interface::COMPOUND,
            entity::SOUND => interface::GEO | interface::SOUND,
            entity::DEFORMABLE => interface::GEO | interface::COMPOUND | interface::IK,
            entity::SCENE => interface::FOG | interface::REVERB,
            entity::LIGHT => interface::GEO | interface::D3D_LIGHT,
            entity::PSYS => interface::GEO | interface::PSYS,
            _ => 0,
        }
    }

    // `SceneScript_Light`'s `ID3DLightControl` (a reference forwards to
    // its target).
    fn d3d_set_on(&mut self, on: i32) {
        self.with(|c, pool| {
            if let ComponentKind::Light(l) = &c.kind
                && let Ok(index) = usize::try_from(l.registry_index)
            {
                pool.lights.set_enabled(index, on != 0);
            }
        });
    }
    fn d3d_set_light(&mut self, light: &LightProps) {
        self.with(|c, _| {
            if let ComponentKind::Light(l) = &c.kind {
                l.light
                    .borrow_mut()
                    .light
                    .set_light(&light_props_d3d(light));
            }
        });
    }
    fn d3d_set_direction(&mut self, direction: [f32; 3]) {
        self.with(|c, _| {
            if let ComponentKind::Light(l) = &mut c.kind {
                l.direction = direction;
                l.push_orientation();
            }
        });
    }
    fn d3d_get_on(&mut self, out: &mut i32) {
        self.with(|c, pool| {
            if let ComponentKind::Light(l) = &c.kind {
                *out = 0;
                if let Ok(index) = usize::try_from(l.registry_index) {
                    *out = i32::from(pool.lights.is_enabled(index));
                }
            }
        });
    }
    fn d3d_get_light(&mut self, light: &mut LightProps) {
        self.with(|c, _| {
            if let ComponentKind::Light(l) = &c.kind {
                d3d_into_props(&l.light.borrow().light.d3d, light);
            }
        });
    }
    fn d3d_get_direction(&mut self, out: &mut [f32; 3]) {
        self.with(|c, _| {
            if let ComponentKind::Light(l) = &c.kind {
                *out = l.direction;
            }
        });
    }

    // `SceneScript_Scene`'s `IFogControl`: the room fog state
    // (`gf_scenescript_scene.cpp`). A reference forwards to its target.
    fn fog_set_on(&mut self, on: u8) {
        self.with(|_, pool| pool.fog.set_on(on));
    }
    fn fog_set_table_mode(&mut self, table: u8, mode: u32) {
        self.with(|_, pool| pool.fog.set_mode(table, mode));
    }
    fn fog_set_range(&mut self, start: f32, end: f32, density: f32) {
        self.with(|_, pool| pool.fog.set_range(start, end, density));
    }
    fn fog_set_color(&mut self, rgb: [i32; 3]) {
        self.with(|_, pool| pool.fog.set_color(rgb));
    }
    fn fog_get_packed(&mut self, out: &mut [u32; 8]) {
        self.with(|_, pool| pool.fog.get_packed(out));
    }

    // `SceneScript_Scene`'s `IReverbControl`: with the sound manager, its
    // `SetEaxPreview` and `GetEaxPreview`; without it nothing is set and
    // the outputs are left as they are.
    fn set_reverb(&mut self, environment: u32, volume: f32, decay: f32, damping: f32) {
        self.with(|_, pool| {
            if let Some(reverb) = &pool.reverb {
                neuron_client::engine::sound::SceneReverb(Rc::clone(reverb)).set_reverb(
                    environment,
                    volume,
                    decay,
                    damping,
                );
            }
        });
    }
    fn get_reverb(&mut self, out: &mut [u32; 4]) {
        self.with(|_, pool| {
            if let Some(reverb) = &pool.reverb {
                neuron_client::engine::sound::SceneReverb(Rc::clone(reverb)).get_reverb(out);
            }
        });
    }

    // `SceneScript_Psys`'s `IPSysControl` (`gf_scenescript_psys.cpp`): the
    // particle effect through the client.
    fn psys_start(&mut self) -> i32 {
        self.with(|c, _| match &c.kind {
            ComponentKind::Psys(p) => p.push(PsysCommand::Start { serial: p.serial }),
            ComponentKind::PlayerEnginePsys { queue, .. } => {
                queue.borrow_mut().push(PsysCommand::EngineStart);
            }
            _ => {}
        });
        0
    }
    fn psys_stop(&mut self) {
        self.with(|c, _| match &c.kind {
            ComponentKind::Psys(p) => p.push(PsysCommand::Stop { serial: p.serial }),
            ComponentKind::PlayerEnginePsys { queue, .. } => {
                queue.borrow_mut().push(PsysCommand::EngineStop);
            }
            _ => {}
        });
    }
    /// `Tick(ms)`: the effect placed through slot 1 at the kept transform,
    /// then composed and updated with the tick's time
    /// (`FSceneScriptPsys::Tick`: `Dt = DeltaMs * 0.001`). The scene ticks
    /// its entities before its events move and attach them, so an effect
    /// emits from the transform its last attach left.
    fn psys_tick(&mut self, delta_ms: i32) {
        let dt = (f64::from(delta_ms) * 0.001) as f32;
        self.with(|c, _| {
            if let ComponentKind::Psys(p) = &c.kind {
                p.push(PsysCommand::Tick {
                    serial: p.serial,
                    xform: p.local,
                    dt,
                });
            }
        });
    }
    fn psys_set_sparam(&mut self, value: f32) {
        self.with(|c, _| match &mut c.kind {
            ComponentKind::Psys(p) => {
                p.sparam = value;
                p.push(PsysCommand::Sparam {
                    serial: p.serial,
                    value,
                });
            }
            ComponentKind::PlayerEnginePsys { sparam, queue } => {
                *sparam = value;
                queue.borrow_mut().push(PsysCommand::EngineSparam { value });
            }
            _ => {}
        });
    }
    fn psys_get_sparam(&mut self, out: &mut f32) {
        self.with(|c, _| match &c.kind {
            ComponentKind::Psys(p) => *out = p.sparam,
            ComponentKind::PlayerEnginePsys { sparam, .. } => *out = *sparam,
            _ => {}
        });
    }

    fn set_position(&mut self, position: [f32; 3]) {
        self.with(|c, pool| {
            let world = c.frame.pos_from_frame(position);
            match &mut c.kind {
                // `SceneScript_Light::SetPosition`: the position as given.
                ComponentKind::Light(l) => l.light.borrow_mut().light.set_position(position),
                ComponentKind::Camera { slot } => pool.set(*slot, CameraWrite::Position(world)),
                ComponentKind::Marker { world: w } => w.pos = world,
                ComponentKind::Sound(s) => {
                    // `SetPosition`: the local position as given, refreshed.
                    s.local.pos = position;
                    s.refresh();
                }
                ComponentKind::Deformable(d) => d.pose(Some(world), None, None),
                // `SceneScript_Psys::SetPosition`: as given.
                ComponentKind::Psys(p) => p.local[9..].copy_from_slice(&position),
                ComponentKind::Compound(k) => {
                    // `Local.Pos`, then the instance at
                    // from_frame(Local.Orient * Offset.Pos + Local.Pos).
                    k.local.pos = position;
                    let r = transform_matrix(&mat(&k.local.orient), vec3(k.offset.pos));
                    let inst = [
                        r.x + k.local.pos[0],
                        r.y + k.local.pos[1],
                        r.z + k.local.pos[2],
                    ];
                    let engine = c.frame.pos_from_frame(inst);
                    if let Some(scene) = k.scene.as_ref() {
                        scene.set_instance_position(k.instance, vec3(engine));
                        scene.update_instance(k.instance, 0);
                    }
                }
                _ => {}
            }
        });
    }

    fn set_orientation(&mut self, orientation: [f32; 9]) {
        self.with(|c, pool| {
            let world = c.frame.orient_from_frame(&orientation);
            match &mut c.kind {
                // `SceneScript_Light::SetOrientation`: the orientation as
                // given, then the direction push.
                ComponentKind::Light(l) => {
                    l.orient = orientation;
                    l.push_orientation();
                }
                ComponentKind::Camera { slot } => {
                    pool.set(*slot, CameraWrite::Orientation(world));
                }
                ComponentKind::Marker { world: w } => w.orient = world,
                ComponentKind::Sound(s) => s.local.orient = orientation,
                ComponentKind::Deformable(d) => d.pose(None, Some(world), None),
                ComponentKind::Psys(p) => p.local[..9].copy_from_slice(&orientation),
                ComponentKind::Compound(k) => {
                    k.local.orient = orientation;
                    let inst = words(&mul_matrix(&mat(&k.local.orient), &mat(&k.offset.orient)));
                    let engine = c.frame.orient_from_frame(&inst);
                    if let Some(scene) = k.scene.as_ref() {
                        scene.set_instance_orientation(k.instance, &mat(&engine));
                        scene.update_instance(k.instance, 0);
                    }
                }
                _ => {}
            }
        });
    }

    fn get_position(&mut self, out: &mut [f32; 3]) {
        self.with(|c, pool| {
            if let ComponentKind::Light(l) = &c.kind {
                *out = l.light.borrow().light.position;
                return;
            }
            if let ComponentKind::Compound(k) = &c.kind {
                // `LocalFromInstance`: to_frame(position) - R * Offset.Pos.
                if let Some((pos, orient)) = k.instance_pose() {
                    let local = c.frame.pos_to_frame(pos);
                    let r = k.local_orient(&c.frame, &orient);
                    let rotated = transform_matrix(&mat(&r), vec3(k.offset.pos));
                    *out = [
                        local[0] - rotated.x,
                        local[1] - rotated.y,
                        local[2] - rotated.z,
                    ];
                }
                return;
            }
            if let ComponentKind::Sound(snd) = &c.kind {
                *out = snd.local.pos;
                return;
            }
            if let ComponentKind::Psys(p) = &c.kind {
                out.copy_from_slice(&p.local[9..]);
                return;
            }
            if let ComponentKind::Deformable(d) = &c.kind {
                if let Some((pos, _)) = d.character_pose() {
                    *out = c.frame.pos_to_frame(pos);
                }
                return;
            }
            let world = match &c.kind {
                ComponentKind::Camera { slot } => pool.slot_mut(*slot).map(|s| s.pos),
                ComponentKind::Marker { world } => Some(world.pos),
                _ => None,
            };
            if let Some(w) = world {
                *out = c.frame.pos_to_frame(w);
            }
        });
    }

    fn get_orientation(&mut self, out: &mut [f32; 9]) {
        self.with(|c, pool| {
            if let ComponentKind::Light(l) = &c.kind {
                *out = l.orient;
                return;
            }
            if let ComponentKind::Compound(k) = &c.kind {
                if let Some((_, orient)) = k.instance_pose() {
                    *out = k.local_orient(&c.frame, &orient);
                }
                return;
            }
            if let ComponentKind::Sound(snd) = &c.kind {
                *out = snd.local.orient;
                return;
            }
            if let ComponentKind::Psys(p) = &c.kind {
                out.copy_from_slice(&p.local[..9]);
                return;
            }
            if let ComponentKind::Deformable(d) = &c.kind {
                if let Some((_, orient)) = d.character_pose() {
                    *out = c.frame.orient_to_frame(&orient);
                }
                return;
            }
            let world = match &c.kind {
                ComponentKind::Camera { slot } => pool.slot_mut(*slot).map(|s| s.orient),
                ComponentKind::Marker { world } => Some(world.orient),
                _ => None,
            };
            if let Some(w) = world {
                *out = c.frame.orient_to_frame(&w);
            }
        });
    }

    fn set_fov(&mut self, value: f32) {
        self.camera_set(CameraWrite::HalfFovX(value));
    }

    fn set_near(&mut self, value: f32) {
        self.camera_set(CameraWrite::ZNear(value));
    }

    fn set_far(&mut self, value: f32) {
        self.camera_set(CameraWrite::ZFar(value));
    }

    fn get_fov(&mut self, out: &mut f32) {
        if let Some(Some(s)) = self.camera_slot() {
            *out = s.half_fov_x;
        }
    }

    fn get_near(&mut self, out: &mut f32) {
        if let Some(Some(s)) = self.camera_slot() {
            *out = s.z_near;
        }
    }

    fn get_far(&mut self, out: &mut f32) {
        if let Some(Some(s)) = self.camera_slot() {
            *out = s.z_far;
        }
    }

    /// `StartSound(desc, time)`: from the event's sound start, looping by
    /// its flag bit 3, unless the script is paused (the port's scripts
    /// are not paused while their engine ticks).
    fn start_sound(&mut self, event: EventRef<'_>, time_ms: i32) -> i32 {
        let start = match &event.desc.payload {
            EventPayload::StartSound { start_time } => *start_time,
            _ => 0,
        };
        let offset = start
            .wrapping_sub(event.desc.common.start_ms)
            .wrapping_add(time_ms);
        let looping = event.desc.common.flags & 8 != 0;
        // A sound reference never starts or stops its target
        // (`FSceneScriptSoundReference::StartSound`, `StopSound`).
        if self.is_reference() {
            return 0;
        }
        self.with(|c, _| match &mut c.kind {
            ComponentKind::Sound(s) => s.start_sound(false, offset, looping, event.id),
            ComponentKind::PlayerEngineSound { sounds, .. } => {
                sounds.borrow_mut().commands.push(SoundCommand::EngineStart);
            }
            _ => {}
        });
        0
    }

    fn stop_sound(&mut self, _event: EventRef<'_>) {
        if self.is_reference() {
            return;
        }
        self.with(|c, _| match &mut c.kind {
            ComponentKind::Sound(s) => s.stop_sound(),
            ComponentKind::PlayerEngineSound { sounds, .. } => {
                sounds.borrow_mut().commands.push(SoundCommand::EngineStop);
            }
            _ => {}
        });
    }

    fn set_audio_props(
        &mut self,
        props: &neuron_core::scene_script::entity::AudioProps,
        mask: i32,
    ) {
        let words = audio_words(props);
        self.with(|c, _| match &mut c.kind {
            ComponentKind::Sound(s) => s.set_audio_props(&words, mask),
            // Mask bit 0 only: the attenuation, then the ship's.
            ComponentKind::PlayerEngineSound {
                attenuation,
                sounds,
            } if mask & 1 != 0 => {
                *attenuation = props.attenuation;
                sounds
                    .borrow_mut()
                    .commands
                    .push(SoundCommand::EngineAttenuation(*attenuation));
            }
            _ => {}
        });
    }

    fn get_audio_props(
        &mut self,
        props: &mut neuron_core::scene_script::entity::AudioProps,
        mask: i32,
    ) {
        if let Some(a) = self
            .with(|c, _| match &c.kind {
                ComponentKind::PlayerEngineSound { attenuation, .. } => Some(*attenuation),
                _ => None,
            })
            .flatten()
        {
            if mask & 1 != 0 {
                props.attenuation = a;
            }
            return;
        }
        self.with(|c, _| {
            if let ComponentKind::Sound(s) = &c.kind {
                let w = &s.props;
                if mask & 0x1 != 0 {
                    props.attenuation = f32::from_bits(w[0]);
                }
                if mask & 0x2 != 0 {
                    props.pan = f32::from_bits(w[1]);
                }
                if mask & 0x4 != 0 {
                    props.dmin = f32::from_bits(w[2]);
                }
                if mask & 0x8 != 0 {
                    props.dmax = f32::from_bits(w[3]);
                }
                if mask & 0x10 != 0 {
                    props.ain = w[4].cast_signed();
                }
                if mask & 0x20 != 0 {
                    props.aout = w[5].cast_signed();
                }
                if mask & 0x40 != 0 {
                    props.atout = f32::from_bits(w[6]);
                }
                if mask & 0x80 != 0 {
                    props.rmix = f32::from_bits(w[7]);
                }
            }
        });
    }

    /// `ConnectHardpoints(desc)`: a COMPOUND joins its own hardpoint to
    /// the secondary's parent hardpoint, a DEFORMABLE the secondary's
    /// parent hardpoint to its own (the Compound's order swapped); either
    /// way the primary's prop is marked detached. Always 0.
    fn connect_hardpoints(&mut self, event: EventRef<'_>) -> i32 {
        let (hp, parent_hp) = Self::connect_names(&event);
        let (primary, secondary) = (event.desc.common.primary, event.desc.common.secondary);
        if self.component.borrow().entity_type == entity::DEFORMABLE {
            self.connect_entities(secondary, &parent_hp, primary, &hp);
        } else {
            self.connect_entities(primary, &hp, secondary, &parent_hp);
        }
        self.set_detached(primary, true);
        0
    }
    /// `DisconnectHardpoints(desc)`: the connect's twin; the primary's
    /// prop no longer detached.
    fn disconnect_hardpoints(&mut self, event: EventRef<'_>) {
        let (hp, parent_hp) = Self::connect_names(&event);
        let (primary, secondary) = (event.desc.common.primary, event.desc.common.secondary);
        if self.component.borrow().entity_type == entity::DEFORMABLE {
            self.disconnect_entities(secondary, &parent_hp, primary, &hp);
        } else {
            self.disconnect_entities(primary, &hp, secondary, &parent_hp);
        }
        self.set_detached(primary, false);
    }
    /// `AdvanceTime(delta)`: a DEFORMABLE's character updated by the
    /// script time; the other components' do nothing.
    fn advance_time(&mut self, delta_ms: i32) {
        self.with(|c, _| {
            if let ComponentKind::Deformable(d) = &mut c.kind {
                d.advance_time(delta_ms);
            }
        });
    }
    fn start_motion(&mut self, event: EventRef<'_>) -> i32 {
        if let EventPayload::Motion {
            start_time,
            trans_time,
            time_scale,
            weight,
            animation,
            trans_scale,
            heading,
            locked_bone,
            ..
        } = &event.desc.payload
        {
            let args = MotionArgs {
                animation: animation.as_deref().unwrap_or_default(),
                start_time: *start_time,
                time_scale: *time_scale,
                trans_time: *trans_time,
                weight: *weight,
                trans_scale: *trans_scale,
                heading: *heading,
            };
            let flags = event.desc.common.event_flags;
            self.with(|c, _| match &mut c.kind {
                ComponentKind::Compound(k) => k.start_motion(event.id, flags, &args),
                ComponentKind::Deformable(d) => {
                    d.start_motion(event.id, flags, &args, locked_bone.as_deref());
                }
                _ => {}
            });
        }
        0
    }

    fn stop_motion(&mut self, event: EventRef<'_>) {
        let locked_bone = match &event.desc.payload {
            EventPayload::Motion { locked_bone, .. } => locked_bone.as_deref(),
            _ => None,
        };
        self.with(|c, _| match &mut c.kind {
            ComponentKind::Compound(k) => k.stop_motion(event.id),
            ComponentKind::Deformable(d) => d.stop_motion(event.id, locked_bone),
            _ => {}
        });
    }

    fn start_ik(&mut self, event: EventRef<'_>, position: [f32; 3], orientation: [f32; 9]) -> i32 {
        let EventPayload::Ik {
            count_to_root,
            damping,
            point_at,
            move_to,
            transition_duration,
            end_effector,
            ..
        } = &event.desc.payload
        else {
            return -1;
        };
        let ik = IkArgs {
            end_effector: end_effector.as_deref().unwrap_or_default(),
            count_to_root: *count_to_root,
            point_at: *point_at != 0,
            move_to: *move_to != 0,
            damping: *damping,
            transition_duration: *transition_duration,
        };
        let flags = event.desc.common.event_flags;
        let started = self.with(|c, _| {
            let frame = c.frame;
            match &mut c.kind {
                ComponentKind::Deformable(d) => {
                    d.start_ik(&frame, event.id, flags, &ik, (position, orientation))
                }
                _ => false,
            }
        });
        if started == Some(true) { 0 } else { -1 }
    }

    fn stop_ik(&mut self, event: EventRef<'_>) {
        self.with(|c, _| {
            if let ComponentKind::Deformable(d) = &mut c.kind {
                d.stop_ik(event.id);
            }
        });
    }

    fn update_ik(&mut self, event: EventRef<'_>, position: [f32; 3], orientation: [f32; 9]) {
        self.with(|c, _| {
            let frame = c.frame;
            if let ComponentKind::Deformable(d) = &mut c.kind {
                d.update_ik(&frame, event.id, (position, orientation));
            }
        });
    }

    /// `GetHardpointXform`: world space. ROOT, or PART `root` / empty: the
    /// instance's transform (unchanged for -1); HARDPOINT: the named
    /// hardpoint's frame on its instance (unchanged when unknown); any
    /// other part or type: reported, unchanged.
    fn set_floor_height(&mut self, height: f32) {
        self.with(|c, _| {
            let frame = c.frame;
            if let ComponentKind::Deformable(d) = &mut c.kind {
                d.set_floor_height(&frame, height);
            }
        });
    }

    fn get_floor_height(&mut self, out: &mut f32) {
        self.with(|c, _| {
            if let ComponentKind::Deformable(d) = &c.kind {
                *out = d.floor_height;
            }
        });
    }

    fn get_hardpoint_xform(
        &mut self,
        target_type: i32,
        name: Option<&[u8]>,
        xform: &mut [f32; 12],
    ) {
        self.with(|c, _| {
            if let ComponentKind::Deformable(d) = &c.kind {
                d.hardpoint_xform(&c.frame, target_type, name.unwrap_or_default(), xform);
                return;
            }
            let ComponentKind::Compound(k) = &c.kind else {
                return;
            };
            let Some(scene) = k.scene.as_ref() else {
                return;
            };
            let name = name.unwrap_or_default();
            let root = match target_type {
                0 => true,
                2 => {
                    let is_root = neuron_core::hash::eq_ignore_case(name, b"root") || name.is_empty();
                    if !is_root {
                        neuron_core::diag::dump(
                            neuron_core::diag::DumpFlags::ERROR,
                            &format!("{SCRIPT_COMPOUND}(381) : *** ERROR: SceneScript requested a sub_part for which the implementation is not written"),
                        );
                        return;
                    }
                    true
                }
                1 => {
                    let Some(i) = k.hardpoints.find_name(name) else {
                        return;
                    };
                    let entry = &k.hardpoints.entries[i];
                    let p = scene.instance_position(entry.instance);
                    let o = scene.instance_orientation(entry.instance);
                    let r = transform_matrix(&o, entry.info.position());
                    let rot = words(&mul_matrix(&o, &entry.info.orientation()));
                    xform[..9].copy_from_slice(&rot);
                    xform[9..].copy_from_slice(&[r.x + p.x, r.y + p.y, r.z + p.z]);
                    return;
                }
                _ => {
                    neuron_core::diag::dump(
                        neuron_core::diag::DumpFlags::ERROR,
                        &format!("{SCRIPT_COMPOUND}(381) : *** ERROR: SceneScript requested a sub_part for which the implementation is not written"),
                    );
                    return;
                }
            };
            if root && k.instance.is_some() {
                let p = scene.instance_position(k.instance);
                let o = scene.instance_orientation(k.instance);
                xform[..9].copy_from_slice(&words(&o));
                xform[9..].copy_from_slice(&[p.x, p.y, p.z]);
            }
        });
    }
}

/// `GScriptCompoundFile`.
const SCRIPT_COMPOUND: &str = "Client\\Gf\\ScriptCompound.cpp";

/// `GScriptDeformableFile`.
pub(crate) const SCRIPT_DEFORMABLE: &str = "Client\\Gf\\ScriptDeformable.cpp";

impl Controls {
    fn camera_set(&self, write: CameraWrite) {
        self.with(|c, pool| {
            if let ComponentKind::Camera { slot } = c.kind {
                pool.set(slot, write);
            }
        });
    }

    fn camera_slot(&self) -> Option<Option<CameraSlot>> {
        self.with(|c, pool| match c.kind {
            ComponentKind::Camera { slot } => pool.slot_mut(slot).copied(),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A SCENE answers the reverb control through the sound manager's
    /// reverb (`FSceneScript_Scene::SetReverb`, `GetReverb`): the set
    /// values clamped and stored and marked for the device, the four words
    /// read back; without a sound manager nothing is set and the outputs
    /// are left alone.
    #[test]
    fn a_scene_sets_and_reads_the_sound_manager_s_reverb() {
        use neuron_client::audio::reverb::{EaxPreview, EaxState};
        use neuron_client::engine::sound::SharedReverb;
        let scene = Rc::new(RefCell::new(Component {
            frame: Frame::IDENTITY,
            name: Some(b"Scene".to_vec()),
            entity_type: entity::SCENE,
            reference: false,
            kind: ComponentKind::Scene { ambient: [0.0; 3] },
        }));
        let pool: SharedPool = Rc::default();
        let mut controls = Controls {
            component: scene,
            pool: pool.clone(),
            spawned: None,
        };
        assert_ne!(controls.interfaces() & interface::REVERB, 0);
        let mut out = [7; 4];
        controls.set_reverb(3, 0.5, 2.0, 1.0);
        controls.get_reverb(&mut out);
        assert_eq!(out, [7; 4], "no sound manager: nothing set or read");
        let reverb = Rc::new(SharedReverb {
            state: RefCell::new(EaxState {
                preview: EaxPreview {
                    environment: 0,
                    volume: 0.0,
                    decay_time: 1.0,
                    damping: 1.0,
                },
                device: true,
            }),
            dirty: std::cell::Cell::new(false),
        });
        pool.borrow_mut().reverb = Some(reverb.clone());
        controls.set_reverb(3, 1.5, 2.0, 0.25);
        assert!(reverb.dirty.get(), "the device takes the new reverb");
        controls.get_reverb(&mut out);
        assert_eq!(
            out,
            [3, 1.0f32.to_bits(), 2.0f32.to_bits(), 0.25f32.to_bits()],
            "the volume clamped to 1"
        );
    }

    #[test]
    fn the_pool_activates_by_priority_and_hands_over_on_free() {
        let mut pool = CameraPool::default();
        let low = pool.allocate(0, Some(7), true);
        let passive = pool.allocate(5, Some(7), false);
        assert_eq!((low, passive, pool.active), (0, 1, 0));
        let high = pool.allocate(1, Some(7), true);
        assert_eq!(pool.active, high);
        pool.set(low, CameraWrite::ZNear(2.0));
        assert!(
            pool.take_writes().is_empty(),
            "an inactive slot writes no camera"
        );
        pool.set(high, CameraWrite::ZFar(9.0));
        assert_eq!(pool.take_writes(), [(7, CameraWrite::ZFar(9.0))]);
        pool.free(high);
        assert_eq!(pool.active, low);
        let w = pool.take_writes();
        assert_eq!(w.len(), 5);
        assert_eq!(w[3], (7, CameraWrite::ZNear(2.0)));
    }

    #[test]
    fn a_frame_round_trips_a_pose() {
        let frame = Frame {
            pos: [1.0, 2.0, 3.0],
            orient: [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        };
        let world = frame.pos_from_frame([1.0, 0.0, 0.0]);
        assert_eq!(world, [1.0, 3.0, 3.0]);
        assert_eq!(frame.pos_to_frame(world), [1.0, 0.0, 0.0]);
        let o = frame.orient_from_frame(&Frame::IDENTITY.orient);
        assert_eq!(o, frame.orient);
        assert_eq!(frame.orient_to_frame(&o), Frame::IDENTITY.orient);
    }

    /// `GfShipMountOffset`: the identity without an `HpMount` hardpoint;
    /// `ShipInverseFrame` undoes its frame.
    #[test]
    fn the_ship_mount_offset_and_its_inverse_frame() {
        let mut scene = neuron_core::scene::Engine::new();
        scene.add_component(Box::new(neuron_core::scene::Hardpoints::new()));
        assert_eq!(ship_mount_offset(&scene, None, None), Frame::IDENTITY);
        let rotation = Matrix {
            m: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        };
        let position = Vector {
            x: 3.0,
            y: -2.0,
            z: 5.0,
        };
        let frame = neuron_core::math::Transform::new(rotation, position);
        let undone = neuron_core::math::mul_transform(&rigid_inverse(&rotation, position), &frame);
        assert_eq!(undone.rotation, Matrix::IDENTITY);
        assert_eq!(
            undone.translation,
            Vector {
                x: 0.0,
                y: 0.0,
                z: 0.0
            }
        );
    }

    /// `SceneScript_PlayerEngineSound`: its attenuation (mask bit 0 only)
    /// goes to the ship's sounds, and its `Stop` stops them.
    #[test]
    fn the_player_engine_sound_drives_the_ships_sounds() {
        let sounds = SharedSounds::default();
        let engine = Rc::new(RefCell::new(Component {
            frame: Frame::IDENTITY,
            name: Some(b"Engine".to_vec()),
            entity_type: entity::SOUND,
            reference: false,
            kind: ComponentKind::PlayerEngineSound {
                attenuation: 0.0,
                sounds: sounds.clone(),
            },
        }));
        let mut controls = Controls {
            component: engine.clone(),
            pool: Rc::default(),
            spawned: None,
        };
        let props = neuron_core::scene_script::entity::AudioProps {
            attenuation: -12.0,
            ..Default::default()
        };
        controls.set_audio_props(&props, 2);
        controls.set_audio_props(&props, 1);
        let mut out = neuron_core::scene_script::entity::AudioProps::default();
        controls.get_audio_props(&mut out, 1);
        assert_eq!(out.attenuation, -12.0);
        engine.borrow_mut().stop(&mut CameraPool::default());
        assert_eq!(
            sounds.borrow().commands,
            [
                SoundCommand::EngineAttenuation(-12.0),
                SoundCommand::EngineStop
            ]
        );
    }

    /// A compound bound to its room object writes the spawn's flags at
    /// once and `Stop`'s reset when it stops; one without an instance or a
    /// room writes nothing.
    #[test]
    fn a_compound_writes_its_room_objects_flags_and_resets_them_at_stop() {
        let changes = super::super::script_sequence::SharedRoomProps::default();
        let instance = InstanceId::from_index(5);
        let flags = RoomObjectFlags {
            light_group: 2,
            layer: 4,
            render: 1,
            visible: true,
            lit: false,
            fog: true,
            running_lights: true,
        };
        let mut c = Compound::new(Some(instance), None, 6, false, Frame::IDENTITY, None);
        c.bind_room_object(Some(9), &changes, Some(flags));
        c.stop();
        let mut none = Compound::new(None, None, 6, false, Frame::IDENTITY, None);
        none.bind_room_object(Some(9), &changes, Some(flags));
        none.stop();
        assert_eq!(
            changes.borrow().writes,
            [
                RoomObjectWrite {
                    room: 9,
                    instance,
                    change: RoomObjectChange::Flags(flags)
                },
                RoomObjectWrite {
                    room: 9,
                    instance,
                    change: RoomObjectChange::Reset
                }
            ]
        );
    }

    /// The teardown's `SetScene(0)` reaches the prop a compound made, not
    /// a referenced one.
    #[test]
    fn only_a_compounds_own_prop_loses_its_scene() {
        let instance = InstanceId::from_index(5);
        for own in [true, false] {
            let changes = super::super::script_sequence::SharedRoomProps::default();
            let mut c = Compound::new(Some(instance), None, 6, own, Frame::IDENTITY, None);
            c.bind_room_object(Some(9), &changes, None);
            c.clear_scene();
            let cleared = RoomObjectWrite {
                room: 9,
                instance,
                change: RoomObjectChange::NoScene,
            };
            let want: &[_] = if own { &[cleared] } else { &[] };
            assert_eq!(changes.borrow().writes, want);
        }
    }

    #[test]
    fn a_camera_writes_through_the_frame_and_a_reference_forwards() {
        let pool: SharedPool = Rc::default();
        let slot = pool.borrow_mut().allocate(1, Some(3), true);
        let camera = Rc::new(RefCell::new(Component {
            frame: Frame {
                pos: [0.0, 10.0, 0.0],
                orient: Frame::IDENTITY.orient,
            },
            name: Some(b"Camera_1".to_vec()),
            entity_type: entity::CAMERA,
            reference: false,
            kind: ComponentKind::Camera { slot },
        }));
        let reference = Rc::new(RefCell::new(Component {
            frame: Frame::IDENTITY,
            name: Some(b"Camera_1".to_vec()),
            entity_type: entity::CAMERA,
            reference: true,
            kind: ComponentKind::Reference {
                target: Some(camera.clone()),
            },
        }));
        let mut controls = Controls {
            component: reference,
            pool: pool.clone(),
            spawned: None,
        };
        controls.set_position([1.0, 0.0, 0.0]);
        controls.set_fov(20.0);
        assert_eq!(
            pool.borrow_mut().take_writes(),
            [
                (3, CameraWrite::Position([1.0, 10.0, 0.0])),
                (3, CameraWrite::HalfFovX(20.0))
            ]
        );
        let mut out = [0.0; 3];
        controls.get_position(&mut out);
        assert_eq!(out, [1.0, 0.0, 0.0], "the camera's own frame");
        assert!(camera.borrow().matches(entity::CAMERA, b"camera_1"));
        camera.borrow_mut().stop(&mut pool.borrow_mut());
        assert_eq!(pool.borrow().active, -1);
    }

    #[test]
    fn a_compound_without_a_script_starts_no_motion_and_stop_clears_its_slots() {
        let args = MotionArgs {
            animation: b"Sc_open",
            start_time: 0.0,
            time_scale: 1.0,
            trans_time: 0.0,
            weight: 1.0,
            trans_scale: 1.0,
            heading: -1.0,
        };
        let mut k = Compound::new(None, None, 6, true, Frame::IDENTITY, None);
        k.start_motion(7, 0, &args);
        assert!(!k.playing[0], "no script: nothing plays");
        k.playing[3] = true;
        k.event[3] = 9;
        k.stop_motion(9);
        assert!(k.playing[3], "no script: StopMotion does nothing either");
        k.stop();
        assert_eq!(k.playing, [false; MOTION_SLOTS]);
        assert_eq!(k.event, [-1; MOTION_SLOTS]);
    }

    /// A DEFORMABLE whose character's body is a chain of instances `J0`
    /// (the root) to `J5`, each the next one's parent and all but the root
    /// found by name, with the blocks and the queue it writes.
    fn chain_deformable() -> (Deformable, Vec<InstanceId>, SharedDeforms, SharedBlocks) {
        use super::super::character_object::{PartCacheEntry, test_character};
        use neuron_core::scene::{Engine, JointPayload};
        use neuron_core::vfs::UtfFileSystem;
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../neuron-core/tests/fixtures/oracle/scene/plain.3db"
        );
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let mut fs =
            UtfFileSystem::from_bytes(bytes, b"plain.3db").unwrap_or_else(|e| panic!("{e:?}"));
        let mut scene = Engine::new();
        let part = scene
            .create_archetype_handle(b"plain.3db", Some(&mut fs))
            .unwrap_or_else(|e| panic!("{e}"))
            .unwrap_or_else(|| panic!("no archetype"));
        let chain: Vec<InstanceId> = (0..6)
            .map(|_| {
                scene
                    .create_instance(part)
                    .unwrap_or_else(|| panic!("no instance"))
            })
            .collect();
        for pair in chain.windows(2) {
            assert!(scene.create_joint(Some(pair[0]), Some(pair[1]), &JointPayload::zeroed(1)));
        }
        let character = test_character(1, 77, 0, 0, u32::MAX);
        {
            let mut c = character.borrow_mut();
            c.root = Some(chain[0]);
            c.lod.body = Some(DeformableId::from_index(4));
            for (entry, index) in c.part_cache.iter_mut().zip(1..) {
                let Some(&part) = chain.get(index) else {
                    break;
                };
                *entry = PartCacheEntry {
                    name: Some(format!("J{index}").into_bytes()),
                    part: Some(part),
                    used: true,
                };
            }
        }
        let deforms = SharedDeforms::default();
        let blocks = SharedBlocks::default();
        let deformable = Deformable::new(
            character,
            None,
            false,
            Some(SceneHandle::of_scene(scene)),
            deforms.clone(),
            blocks.clone(),
            (Some(1), b"chain.thn"),
        );
        (deformable, chain, deforms, blocks)
    }

    fn ik(end_effector: &[u8], count_to_root: i32) -> IkArgs<'_> {
        IkArgs {
            end_effector,
            count_to_root,
            point_at: true,
            move_to: false,
            damping: 0.25,
            transition_duration: 0.5,
        }
    }

    const UNIT: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

    fn take_commands(deforms: &SharedDeforms) -> Vec<MotionCommand> {
        std::mem::take(&mut *deforms.borrow_mut())
            .into_iter()
            .filter_map(|c| c.motion)
            .collect()
    }

    /// `StartIk`, `UpdateIk`, `StopIk`: the chain from the effector up to
    /// its `count_to_root`-th ancestor starts with its target out of the
    /// script frame, holds its joints against a second aim, follows its
    /// target and lets the joints go.
    #[test]
    fn an_ik_chain_starts_moves_its_target_and_stops() {
        let (mut d, chain, deforms, blocks) = chain_deformable();
        let frame = Frame {
            pos: [10.0, 0.0, 0.0],
            ..Frame::IDENTITY
        };
        let target = ([1.0, 2.0, 3.0], UNIT);
        assert!(d.start_ik(&frame, 7, 0x80, &ik(b"j5", 2), target));
        let commands = take_commands(&deforms);
        let [
            MotionCommand::StartAim {
                slot,
                desc,
                transition,
            },
        ] = commands.as_slice()
        else {
            panic!("{commands:?}");
        };
        let slot = *slot;
        assert_eq!(slot.1, 0);
        assert_eq!(desc.root, chain[3].index().cast_signed());
        assert_eq!(desc.end, chain[5].index().cast_signed());
        // The event's own flag, POINT_AT over more than one joint, and the
        // event flag 0x80 as 0x100.
        assert_eq!(desc.flags, 0x80 | 0x40 | 0x100);
        assert_eq!(desc.target_pos, [11.0, 2.0, 3.0]);
        assert_eq!((desc.damping, *transition), (0.25, 0.5));
        assert!(
            blocks.borrow().keys().eq([chain[4], chain[5]].iter()),
            "the joints, the root not among them"
        );

        // J4 is taken: an aim through it does not start and its slot stays
        // taken, so it neither moves nor stops anything.
        assert!(!d.start_ik(&frame, 8, 0, &ik(b"J4", 1), target));
        assert_eq!(take_commands(&deforms).len(), 1, "StartAim is still called");
        d.update_ik(&frame, 8, target);
        d.stop_ik(8);
        assert!(take_commands(&deforms).is_empty());
        assert_eq!(blocks.borrow().len(), 2);

        d.update_ik(&frame, 7, ([0.0; 3], UNIT));
        assert_eq!(
            take_commands(&deforms),
            [MotionCommand::AimTargets {
                slot,
                pos: [10.0, 0.0, 0.0],
                orient: UNIT,
            }]
        );
        d.stop_ik(7);
        assert_eq!(take_commands(&deforms), [MotionCommand::StopAim { slot }]);
        assert!(blocks.borrow().is_empty());
        d.stop_ik(7);
        assert!(take_commands(&deforms).is_empty(), "stopped once");
        assert!(d.start_ik(&frame, 8, 0, &ik(b"J4", 1), target));
    }

    /// A chain with no such effector or ancestor, or of more joints than an
    /// aim holds, does not start and blocks nothing.
    #[test]
    fn an_ik_chain_the_body_does_not_have_fails() {
        let (mut d, _, deforms, blocks) = chain_deformable();
        let target = ([0.0; 3], UNIT);
        let mut start = |ik: &IkArgs<'_>| d.start_ik(&Frame::IDENTITY, 1, 0, ik, target);
        assert!(!start(&ik(b"LHand", 1)), "no such part");
        assert!(!start(&ik(b"J2", 3)), "past the root");
        assert!(take_commands(&deforms).is_empty());
        assert!(!start(&ik(b"J5", 5)), "five joints");
        assert!(blocks.borrow().is_empty());
        assert!(start(&ik(b"J5", 4)), "four joints");
        assert_eq!(blocks.borrow().len(), 4);
    }

    /// A motion's locked bone keeps aims off until the motion's event
    /// stops, and stays blocked when the DEFORMABLE stops (`Stop` destroys
    /// the playbacks alone); a take-over lets the body's aims go, not its
    /// locked bones.
    #[test]
    fn a_locked_bone_blocks_aims_until_its_motion_stops() {
        let (mut d, chain, deforms, blocks) = chain_deformable();
        let motion = MotionArgs {
            animation: b"Sc_wave",
            start_time: 0.0,
            time_scale: 1.0,
            trans_time: 0.0,
            weight: 1.0,
            trans_scale: 1.0,
            heading: -1.0,
        };
        let target = ([0.0; 3], UNIT);
        let start = |d: &mut Deformable, event| {
            d.start_ik(&Frame::IDENTITY, event, 0, &ik(b"J5", 2), target)
        };
        d.start_motion(3, 0, &motion, Some(b"J5"));
        let commands = take_commands(&deforms);
        assert!(
            matches!(
                commands.as_slice(),
                [MotionCommand::Start { locked, .. }] if *locked == Some(chain[5])
            ),
            "{commands:?}"
        );
        assert!(!start(&mut d, 4));
        d.stop_motion(3, Some(b"J5"));
        assert_eq!(
            take_commands(&deforms)[1],
            MotionCommand::Unlock { part: chain[5] },
            "released before the playback stops"
        );
        assert!(start(&mut d, 5));

        d.start_motion(6, 0, &motion, Some(b"J1"));
        release_aim_blocks(&blocks, DeformableId::from_index(9));
        assert_eq!(blocks.borrow().len(), 3, "another body's");
        release_aim_blocks(&blocks, DeformableId::from_index(4));
        assert!(blocks.borrow().keys().eq([chain[1]].iter()));
        // The taking script aims the same joints; the taken one's late stop
        // leaves them to it.
        let mut taker = Deformable::new(
            d.character.clone(),
            None,
            false,
            d.scene.clone(),
            deforms.clone(),
            blocks.clone(),
            (Some(1), b"taker.thn"),
        );
        assert!(start(&mut taker, 1));
        d.stop();
        assert_eq!(blocks.borrow().len(), 3);
        taker.stop();
        assert!(blocks.borrow().keys().eq([chain[1]].iter()));
    }

    /// `SceneScript_SoundReference`: its audio props reach the target sound
    /// (`SetAudioProps` forwarded), as do its own controls.
    #[test]
    fn a_sound_reference_forwards_its_audio_to_the_target() {
        let sounds = SharedSounds::default();
        let sound = Rc::new(RefCell::new(Component {
            frame: Frame::IDENTITY,
            name: Some(b"Bark".to_vec()),
            entity_type: entity::SOUND,
            reference: false,
            kind: ComponentKind::Sound(Box::new(ScriptSound::new(b"dog_bark", false, sounds))),
        }));
        let reference = Rc::new(RefCell::new(Component {
            frame: Frame::IDENTITY,
            name: Some(b"Bark".to_vec()),
            entity_type: entity::SOUND,
            reference: true,
            kind: ComponentKind::Reference {
                target: Some(sound.clone()),
            },
        }));
        let mut controls = Controls {
            component: reference.clone(),
            pool: Rc::default(),
            spawned: None,
        };
        assert!(controls.is_reference());
        let props = neuron_core::scene_script::entity::AudioProps {
            attenuation: -6.0,
            ..Default::default()
        };
        controls.set_audio_props(&props, 1);
        let ComponentKind::Sound(s) = &sound.borrow().kind else {
            unreachable!()
        };
        assert_eq!(f32::from_bits(s.props[0]), -6.0);
        assert!(!reference.borrow().matches(entity::SOUND, b"bark"));
        assert!(sound.borrow().matches(entity::SOUND, b"bark"));
    }

    #[test]
    fn a_streamed_sound_restarts_its_prestarted_source_and_leaves_the_list() {
        let sounds = SharedSounds::default();
        let events = SharedSoundEvents::default();
        let mut s = ScriptSound::new(b"music_sting", false, sounds.clone());
        s.streamer = true;
        s.events = Some(events.clone());
        let component = Rc::new(RefCell::new(Component {
            frame: Frame::IDENTITY,
            name: None,
            entity_type: entity::SOUND,
            reference: false,
            kind: ComponentKind::Scene { ambient: [0.0; 3] },
        }));
        events.borrow_mut().push(SoundEventNode {
            event_id: 4,
            arch: s.sound_id.map(ScriptArch::Sound),
            streamer: true,
            sound: component,
            start_ms: 0,
            end_ms: 1000,
            looping: false,
            spatial: false,
            token: Some(77),
            started: true,
        });
        // The event's prestarted source is restarted and becomes the
        // sound's.
        s.start_sound(false, 30, false, 4);
        assert_eq!(s.token, 77);
        let commands = std::mem::take(&mut sounds.borrow_mut().commands);
        assert!(matches!(
            commands[0],
            SoundCommand::RestartStreamed {
                token: 77,
                offset: 30,
                ..
            }
        ));
        assert!(!events.borrow()[0].started);
        // Stopped, its node leaves the script's list.
        s.stop_sound();
        assert!(events.borrow().is_empty());
        // Another event without a prestarted source plays a new stream.
        s.start_sound(false, 0, true, 9);
        let commands = std::mem::take(&mut sounds.borrow_mut().commands);
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, SoundCommand::Play { flags: 5, .. }))
        );
    }

    #[test]
    fn a_voice_line_resolves_its_message_and_plays_it() {
        let sounds = SharedSounds::default();
        let mut bgcs = |_: &crate::base::character_object::CharacterObject, t: &[u8]| t.to_vec();
        // A Rellan line: rand() * n >> 15 over its last underscore, the `$B`
        // dropped.
        let mut rellan = ScriptSound::new(b"$BGCS_Rellan_greet_4", true, sounds.clone());
        let mut draw = || 0x6000;
        rellan.resolve_voice(7, None, &mut bgcs, &mut draw);
        let name = b"GCS_Rellan_greet3".to_vec();
        assert_eq!(
            rellan.voice_line,
            Some((7, neuron_core::id::create_id(&name), name))
        );
        assert!(!rellan.holds);
        // A plain line keeps its template; it plays as a voice line.
        let mut line = ScriptSound::new(b"DX_M01_0100_KING", true, sounds.clone());
        line.resolve_voice(9, None, &mut bgcs, &mut || 0);
        line.start_sound(false, 25, false, 1);
        let commands = std::mem::take(&mut sounds.borrow_mut().commands);
        assert!(matches!(
            &commands[0],
            SoundCommand::Play { .. }
                | SoundCommand::PlayVoice {
                    profile: 9,
                    offset: 25,
                    ..
                }
        ));
        assert!(matches!(&commands[0], SoundCommand::PlayVoice { .. }));
        // Not a voice line: nothing to resolve.
        let mut plain = ScriptSound::new(b"amb_bar", false, sounds);
        plain.resolve_voice(9, None, &mut bgcs, &mut || 0);
        assert_eq!(plain.voice_line, None);
    }

    /// `FSceneScriptPsys::Tick`: each entity update places the effect at
    /// the transform kept when it ran and steps it by that update's time,
    /// so a tick before the events moves it emits from where the last
    /// attach left it, and the closing zero step only places it at the new
    /// one. The commands keep that order.
    #[test]
    fn a_script_particle_system_ticks_at_its_kept_transform_in_order() {
        let queue: SharedPsys = Rc::default();
        let psys = Rc::new(RefCell::new(Component {
            frame: Frame::IDENTITY,
            name: Some(b"FX_engine_fire_1".to_vec()),
            entity_type: entity::PSYS,
            reference: false,
            kind: ComponentKind::Psys(Box::new(ScriptPsys::bind(
                b"gf_li_smallengine02_fire",
                queue.clone(),
            ))),
        }));
        let serial = match &psys.borrow().kind {
            ComponentKind::Psys(p) => p.serial,
            _ => unreachable!(),
        };
        let mut controls = Controls {
            component: psys,
            pool: Rc::default(),
            spawned: None,
        };
        queue.borrow_mut().clear();
        // The entity update with the frame's 33 ms, then the attach event
        // moving it, then the closing update with no time.
        controls.psys_tick(33);
        controls.set_position([4.0, 5.0, 6.0]);
        controls.psys_tick(0);
        let mut before = [0.0; 12];
        before[0] = 1.0;
        before[4] = 1.0;
        before[8] = 1.0;
        let mut after = before;
        after[9..].copy_from_slice(&[4.0, 5.0, 6.0]);
        assert_eq!(
            *queue.borrow(),
            [
                PsysCommand::Tick {
                    serial,
                    xform: before,
                    dt: (33.0f64 * 0.001) as f32,
                },
                PsysCommand::Tick {
                    serial,
                    xform: after,
                    dt: 0.0,
                },
            ]
        );
    }

    #[test]
    fn a_script_sound_queues_its_play_refresh_and_stop() {
        let sounds = SharedSounds::default();
        let mut s = ScriptSound::new(b"ambience_bar", false, sounds.clone());
        s.spatial = true;
        s.use_script_fade = true;
        let mut words = s.props;
        words[0] = (-6.0f32).to_bits();
        words[1] = 0.25f32.to_bits();
        s.set_audio_props(&words, 0x3);
        assert!(
            sounds.borrow().commands.is_empty(),
            "no source yet: no refresh"
        );
        s.start_sound(false, 120, true, 1);
        s.stop_sound();
        let token = s.token;
        assert_eq!(
            sounds.borrow().commands,
            [
                SoundCommand::Play {
                    token,
                    sound_id: neuron_core::id::create_id(b"ambience_bar"),
                    flags: 0b11,
                    offset: 120,
                },
                SoundCommand::Refresh {
                    token,
                    attenuation: -6.0,
                    use_fade: true,
                    pan: 25.0,
                    position: [0.0; 3],
                },
                SoundCommand::Stop { token },
            ]
        );
        sounds.borrow_mut().commands.clear();
        let mut ambient = ScriptSound::new(b"BackgroundAmbient", false, sounds.clone());
        assert!(ambient.ambient && ambient.sound_id.is_none());
        // `BindTemplate` binds the room's background ambience at the spawn.
        assert_eq!(
            sounds.borrow().commands,
            [SoundCommand::BindBackground {
                token: ambient.token,
                music: false
            }]
        );
        sounds.borrow_mut().commands.clear();
        ambient.set_audio_props(&words, 0x1);
        // The fade snapped, then `RefreshSound` on the bound background
        // source: no script fade, the pan times 100.
        assert_eq!(
            sounds.borrow().commands,
            [
                SoundCommand::SnapFade(-6.0),
                SoundCommand::RefreshBackground {
                    token: ambient.token,
                    attenuation: -6.0,
                    pan: 0.0,
                    position: [0.0; 3],
                }
            ]
        );
        // `~FSceneScriptSound`: the bound source released, not stopped.
        sounds.borrow_mut().commands.clear();
        ambient.stop_sound();
        ambient.release_background();
        assert_eq!(
            sounds.borrow().commands,
            [SoundCommand::ReleaseBackground {
                token: ambient.token
            }]
        );
    }
}
