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
//! The scene object keeps its ambient colour; its fog and reverb are not
//! the port's yet, nor are the props, characters, sounds, lights and
//! particle effects (divergence D1705).

use std::cell::RefCell;
use std::rc::Rc;

use neuron_client::scene_script::playback::{EntityControls, interface};
use neuron_core::math::{Matrix, Vector, mul_matrix, transform_matrix, transpose_transform};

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

    /// `Csys::trans_to_frame(Csys)`.
    #[must_use]
    pub fn to_frame(&self, world: &Frame) -> Frame {
        Frame {
            pos: self.pos_to_frame(world.pos),
            orient: self.orient_to_frame(&world.orient),
        }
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

/// A spawned object, shared by the script that spawned it and the engine
/// it is attached to.
pub type SharedComponent = Rc<RefCell<Component>>;

/// `kSceneScriptEntity*` for the kinds this module spawns.
pub mod entity {
    pub const CAMERA: i32 = 3;
    pub const MONITOR: i32 = 4;
    pub const SOUND: i32 = 6;
    pub const MARKER: i32 = 7;
    pub const SCENE: i32 = 9;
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

    /// `Stop`: a camera gives its slot back.
    pub fn stop(&mut self, pool: &mut CameraPool) {
        if let ComponentKind::Camera { slot } = self.kind {
            pool.free(slot);
        }
    }
}

/// The controls the engine drives a spawned object through.
pub struct Controls {
    pub component: SharedComponent,
    pub pool: SharedPool,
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

    fn with<R>(&self, f: impl FnOnce(&mut Component, &mut CameraPool) -> R) -> Option<R> {
        let target = self.target()?;
        let mut c = target.borrow_mut();
        let mut pool = self.pool.borrow_mut();
        Some(f(&mut c, &mut pool))
    }
}

impl EntityControls for Controls {
    fn interfaces(&self) -> u32 {
        let c = self.component.borrow();
        match c.entity_type {
            entity::CAMERA | entity::MONITOR => interface::GEO | interface::CAMERA,
            entity::MARKER => interface::GEO,
            _ => 0,
        }
    }

    fn set_position(&mut self, position: [f32; 3]) {
        self.with(|c, pool| {
            let world = c.frame.pos_from_frame(position);
            match &mut c.kind {
                ComponentKind::Camera { slot } => pool.set(*slot, CameraWrite::Position(world)),
                ComponentKind::Marker { world: w } => w.pos = world,
                _ => {}
            }
        });
    }

    fn set_orientation(&mut self, orientation: [f32; 9]) {
        self.with(|c, pool| {
            let world = c.frame.orient_from_frame(&orientation);
            match &mut c.kind {
                ComponentKind::Camera { slot } => {
                    pool.set(*slot, CameraWrite::Orientation(world));
                }
                ComponentKind::Marker { world: w } => w.orient = world,
                _ => {}
            }
        });
    }

    fn get_position(&mut self, out: &mut [f32; 3]) {
        self.with(|c, pool| {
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
}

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
}
