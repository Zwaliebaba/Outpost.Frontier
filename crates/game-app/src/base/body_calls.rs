//! The calls the base's scripts make on their characters' bodies
//! (`NeuronRuntime::Deform`, `NeuronRuntime::Anim` and the character info
//! database as `gf_scenescript_deformable.cpp` uses them): the pose writes,
//! the motions with the animations they hold, the aims and the walk of
//! `AdvanceTime`. They are made at once, inside the script's step, so what
//! a later event of the same step reads of the body is where the write put
//! it. Without an engine nothing is made.
//!
//! The oracle's `playerpose` records of them are kept ([`PoseNote`]) for
//! the host, which knows each room's player character.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use neuron_client::engine::bodies::CharacterBodies;
use neuron_client::engine::{AimDesc, DeformableId, DeformablePlay, SceneHandle};
use neuron_core::scene::InstanceId;

use super::character_info::CharacterInfoDb;
use super::character_object::SharedCharacter;
use super::script_sequence::SequenceId;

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
    Restore,
}

/// One call as the oracle records it: its name, the animation, its values
/// and the root bone's pose after it.
#[derive(Clone, Debug, PartialEq)]
pub struct PoseNote {
    pub source: Rc<PoseSource>,
    pub call: &'static str,
    pub anim: Option<Vec<u8>>,
    pub value: Vec<f32>,
    pub root: Option<([f32; 3], [f32; 9])>,
}

/// A DEFORMABLE's motion or aim slot: its serial and the slot.
pub type Slot = (u32, usize);

/// A motion playing (`FMotionSlot`): the body, its playback (none when it
/// did not start) and the animation it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Playing {
    body: DeformableId,
    handle: Option<u32>,
    script: u32,
}

#[derive(Debug, Default, PartialEq)]
struct State {
    scene: Option<SceneHandle>,
    /// The OBJECTS and CHARACTERS options, without which
    /// `FCharacterObject::Update` walks nothing.
    walks: bool,
    record: bool,
    /// The costumes' animation files (`[Animations] anim`).
    files: Vec<Vec<u8>>,
    info: CharacterInfoDb,
    motions: BTreeMap<Slot, Playing>,
    aims: BTreeMap<Slot, (DeformableId, u32)>,
    /// The sequence of each DEFORMABLE's script.
    owners: BTreeMap<u32, SequenceId>,
    notes: Vec<PoseNote>,
    /// Walk mode, whose player a script may take over.
    walk: Option<super::walk_mode::SharedWalk>,
}

impl State {
    fn bodies(&self) -> Option<Rc<dyn CharacterBodies>> {
        self.scene.as_ref()?.bodies().cloned()
    }

    fn note(
        &mut self,
        body: DeformableId,
        source: Option<&Rc<PoseSource>>,
        call: &'static str,
        anim: Option<&[u8]>,
        value: &[f32],
    ) {
        let Some(source) = source.filter(|_| self.record) else {
            return;
        };
        let root = self.scene.as_ref().and_then(|s| {
            let root = s.bodies()?.root(body)?;
            let p = s.instance_position(Some(root));
            Some((
                [p.x, p.y, p.z],
                super::scene_components::words(&s.instance_orientation(Some(root))),
            ))
        });
        self.notes.push(PoseNote {
            source: source.clone(),
            call,
            anim: anim.map(<[u8]>::to_vec),
            value: value.to_vec(),
            root,
        });
    }

    /// The slot's playback destroyed (`IDeformable::DestroyHandle`) and its
    /// animation released.
    fn stop_motion(&mut self, slot: Slot) {
        if let Some(m) = self.motions.remove(&slot) {
            if let (Some(bodies), Some(handle)) = (self.bodies(), m.handle) {
                bodies.stop(m.body, handle);
            }
            self.info.release(m.script);
        }
    }

    fn stop_aim(&mut self, slot: Slot) {
        if let Some((body, node)) = self.aims.remove(&slot)
            && let Some(bodies) = self.bodies()
        {
            bodies.stop_aim(body, node);
        }
    }
}

/// The calls, shared by the scripts and their host.
#[derive(Debug, Default, PartialEq)]
pub struct BodyCalls(RefCell<State>);

/// [`BodyCalls`], shared.
pub type SharedBodies = Rc<BodyCalls>;

impl BodyCalls {
    /// The engine the calls go to (`None` for none), whether bodies walk,
    /// whether the calls are noted for the oracle, and the animation files
    /// the first motion opens.
    pub fn begin(
        &self,
        scene: Option<SceneHandle>,
        walks: bool,
        record: bool,
        files: Option<&[Vec<u8>]>,
    ) {
        let mut s = self.0.borrow_mut();
        s.scene = scene;
        s.walks = walks;
        s.record = record;
        if !s.info.is_loaded()
            && let Some(files) = files
            && s.files != files
        {
            s.files = files.to_vec();
        }
    }

    /// Walk mode's controller, for the scripts' take-overs.
    pub fn set_walk(&self, walk: Option<super::walk_mode::SharedWalk>) {
        self.0.borrow_mut().walk = walk;
    }

    /// The controller given last.
    #[must_use]
    pub fn walk(&self) -> Option<super::walk_mode::SharedWalk> {
        self.0.borrow().walk.clone()
    }

    /// `IEngine::SetInstancePosition` of a body's root bone, and with
    /// `update` the bones under it with what the body is drawn from
    /// (`UpdateInstance`, which hands every bone's `FBoneRuntime` its
    /// matrix).
    pub fn place_root(&self, body: DeformableId, root: InstanceId, pos: [f32; 3], update: bool) {
        let s = self.0.borrow();
        if let Some(scene) = s.scene.as_ref() {
            scene.set_instance_position(
                Some(root),
                neuron_core::math::Vector::new(pos[0], pos[1], pos[2]),
            );
            if update && let Some(bodies) = s.bodies() {
                bodies.update(body);
            }
        }
    }

    /// The DEFORMABLE of that serial belongs to `sequence`'s script.
    pub fn own(&self, serial: u32, sequence: SequenceId) {
        self.0.borrow_mut().owners.insert(serial, sequence);
    }

    /// The DEFORMABLE of that serial has stopped.
    pub fn disown(&self, serial: u32) {
        self.0.borrow_mut().owners.remove(&serial);
    }

    /// A take-over destroys the character's own `sequence`
    /// (`DestroySequence`) before the taking script writes: what its
    /// DEFORMABLEs play and aim stops now, though the sequence itself is
    /// deleted after the step. Its locked bones stay blocked, as `Stop`
    /// leaves them.
    pub fn retire(&self, sequence: SequenceId) {
        let mut s = self.0.borrow_mut();
        let serials: Vec<u32> = s
            .owners
            .iter()
            .filter(|(_, id)| **id == sequence)
            .map(|(&serial, _)| serial)
            .collect();
        for serial in serials {
            s.owners.remove(&serial);
            let of = (serial, 0)..=(serial, usize::MAX);
            let motions: Vec<Slot> = s.motions.range(of.clone()).map(|(&k, _)| k).collect();
            for slot in motions {
                s.stop_motion(slot);
            }
            let aims: Vec<Slot> = s.aims.range(of).map(|(&k, _)| k).collect();
            for slot in aims {
                s.stop_aim(slot);
            }
        }
    }

    /// `IDeformable::SetPosePos`, `SetPoseOri` and `SetHeight`, those
    /// given.
    pub fn set_pose(
        &self,
        body: DeformableId,
        pos: Option<[f32; 3]>,
        orient: Option<[f32; 9]>,
        height: Option<f32>,
        source: Option<&Rc<PoseSource>>,
    ) {
        let mut s = self.0.borrow_mut();
        let Some(bodies) = s.bodies() else {
            return;
        };
        bodies.set_pose(body, pos.as_ref(), orient.as_ref(), height);
        match (pos, orient, height) {
            (Some(p), Some(_), _) => s.note(body, source, "transform", None, &p),
            (Some(p), None, _) => s.note(body, source, "pos", None, &p),
            (None, Some(o), _) => s.note(body, source, "orient", None, &o),
            (None, None, Some(h)) => s.note(body, source, "floor", None, &[h]),
            (None, None, None) => {}
        }
    }

    /// `FCharacterObject::SetFloat1C(height)`: the height kept by the
    /// character and given to its body, whose y it alone decides
    /// (`SetPosePos` reads none of the y it is handed).
    pub fn set_height(&self, character: &SharedCharacter, height: f32) {
        let body = {
            let mut c = character.borrow_mut();
            c.height = height;
            c.lod.body
        };
        if let Some(body) = body {
            self.set_pose(body, None, None, Some(height), None);
        }
    }

    /// `PlacePlayerAtSetpoint`'s writes: the body at the setpoint's place
    /// and orientation, then its height.
    pub fn place_at(&self, character: &SharedCharacter, frame: &super::room_data::Frame) {
        let body = character.borrow().lod.body;
        if let Some(body) = body {
            self.set_pose(body, Some(frame.pos), Some(frame.orient), None, None);
        }
        self.set_height(character, frame.pos[1]);
    }

    /// A sequence's restore of the player's saved pose (`StopPlayback`),
    /// recorded after its last write.
    pub fn restore(&self, body: DeformableId, pos: [f32; 3], orient: [f32; 9], height: f32) {
        self.set_pose(body, Some(pos), Some(orient), Some(height), None);
        let source = Rc::new(PoseSource::Restore);
        self.0
            .borrow_mut()
            .note(body, Some(&source), "restore", None, &pos);
    }

    /// `StartMotion` into the slot: the animation acquired from the
    /// character info database, whose files the first motion opens
    /// (`CharacterInfoDb::AcquireScript`; an unknown one is reported and
    /// nothing plays), played on the body, then the locked bone blocked.
    pub fn start_motion(
        &self,
        slot: Slot,
        body: DeformableId,
        animation: &[u8],
        play: &DeformablePlay,
        locked: Option<InstanceId>,
        source: Option<&Rc<PoseSource>>,
    ) {
        let mut s = self.0.borrow_mut();
        let Some(bodies) = s.bodies() else {
            return;
        };
        if !s.info.is_loaded() {
            let files = std::mem::take(&mut s.files);
            s.info
                .load(&files, &mut |file| bodies.load_animations(file));
        }
        let script = neuron_core::id::create_id(animation);
        let Some((animations, name)) = s.info.acquire(script) else {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                &format!(
                    "{}(331) : *** WARNING: Animation ({}) does not exist, skipping\n",
                    super::scene_components::SCRIPT_DEFORMABLE,
                    String::from_utf8_lossy(animation)
                ),
            );
            return;
        };
        let handle = bodies.play(body, animations, &name, play);
        s.motions.insert(
            slot,
            Playing {
                body,
                handle,
                script,
            },
        );
        s.note(
            body,
            source,
            "motion",
            Some(animation),
            &[play.time, play.twist],
        );
        if let Some(part) = locked {
            bodies.block_part(part, true);
        }
    }

    /// The slot's motion stopped; nothing for one that does not play.
    pub fn stop_motion(&self, slot: Slot) {
        self.0.borrow_mut().stop_motion(slot);
    }

    /// A motion's locked bone released (`HasAnyHandle`).
    pub fn unlock(&self, part: InstanceId) {
        if let Some(bodies) = self.0.borrow().bodies() {
            bodies.block_part(part, false);
        }
    }

    /// `IDeformable::StartAim` into the slot, its channels blending in over
    /// `transition` seconds; whether the aim started.
    pub fn start_aim(
        &self,
        slot: Slot,
        body: DeformableId,
        desc: &AimDesc,
        transition: f32,
    ) -> bool {
        let mut s = self.0.borrow_mut();
        let Some(node) = s.bodies().and_then(|b| b.start_aim(body, desc, transition)) else {
            return false;
        };
        s.aims.insert(slot, (body, node));
        true
    }

    /// The slot's aim's target moved (`UpdateIk`).
    pub fn aim_targets(&self, slot: Slot, pos: [f32; 3], orient: [f32; 9]) {
        let s = self.0.borrow();
        if let (Some(bodies), Some(&(body, node))) = (s.bodies(), s.aims.get(&slot)) {
            bodies.set_aim_targets(body, node, pos, orient);
        }
    }

    /// The slot's aim stopped (`IDeformable::StopAim`).
    pub fn stop_aim(&self, slot: Slot) {
        self.0.borrow_mut().stop_aim(slot);
    }

    /// `FCharacterObject::Update`'s walk of the body by `seconds`, with the
    /// OBJECTS and CHARACTERS options on.
    pub fn advance(&self, body: DeformableId, seconds: f32, source: Option<&Rc<PoseSource>>) {
        let mut s = self.0.borrow_mut();
        let Some(bodies) = s.bodies() else {
            return;
        };
        if s.walks {
            bodies.walk(body, seconds);
        }
        s.note(body, source, "advance", None, &[seconds]);
    }

    /// The notes since the last take, in order.
    pub fn take_notes(&self) -> Vec<PoseNote> {
        std::mem::take(&mut self.0.borrow_mut().notes)
    }
}
