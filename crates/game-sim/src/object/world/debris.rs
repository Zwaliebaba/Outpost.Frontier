//! The world's part of the client's debris (decision O63; work package
//! P5.6): the objects an explosion breaks off or spawns live in the
//! session's world as plain `CObject`s ([`ObjectKind::Object`]), so the
//! world's physics steps them and its collisions see them, as `PhySys`
//! does in the reference. The client makes them a debris game object
//! (`client_debris.cpp`) and drives their lifetime.
//!
//! - [`World::create_simple_object`], `CreateDebrisGameobjFromArch`'s
//!   object, a `[Simple]` archetype's model at a point with its body
//!   (`BuildIVP_Real`, mass 1, the default damping, collisions on).
//! - [`World::collect_shatter_pieces`], `Action_Explode::CollectChildPieces`
//!   over an object's instance tree. Each leaf below the root is detached
//!   from its parent: one of the object's own parts becomes a new object
//!   on the part's instance while there is room (else the instance is
//!   destroyed); a part another object owns (an attached equipment object,
//!   or a free part, which the reference's own `CObject` is) has its body
//!   split from the core it was merged into and its collisions turned on,
//!   and is collected while there is room (else released).
//! - [`World::build_piece_sphere`], `Shatter`'s sphere body for a piece
//!   without one (mass 200 per unit of radius, radius times 0.65, the
//!   default damping, collisions on).
//! - The body calls the debris makes: `AddToVelocity`, `LinearImpulse`,
//!   `AddToAngularVelocityOS`, `SetDamping`, `GetMomentOfInertia` and the
//!   collision group's get and set.

use neuron_core::math::{Transform, Vector};
use neuron_core::physics::{CreateParms, DetachParms};
use neuron_core::scene::InstanceId;

use crate::object::{
    EngineObject, KindData, ObjHandle, Object, ObjectKind, PartMapEntry, Physical, Simple,
};

use super::World;
use super::spawn::SpawnError;

fn e(v: f32) -> f64 {
    f64::from(v)
}

fn r(v: f64) -> f32 {
    v as f32
}

/// `kPieceMassPerRadius`: a piece's mass per unit of radius.
const PIECE_MASS_PER_RADIUS: f64 = 200.0;

/// `kPieceSphereScale`: the share of the radius a piece's sphere gets.
const PIECE_SPHERE_SCALE: f64 = 0.65;

/// Who owns an instance: an object, and within it a free part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InstanceOwner {
    object: ObjHandle,
    free_part: Option<usize>,
}

impl World {
    /// `CreateDebrisGameobjFromArch(arch, debris, pos)`'s object: the
    /// `[Simple]` archetype's model as a plain object at `position`
    /// (orientation identity) with its body from the model's surfaces.
    ///
    /// # Errors
    ///
    /// An unknown `[Simple]` archetype or system.
    pub fn create_simple_object(
        &mut self,
        system: u32,
        archetype: u32,
        position: Vector,
    ) -> Result<ObjHandle, SpawnError> {
        self.require_system(system)?;
        let root = self
            .data
            .archetypes
            .simples
            .get(&archetype)
            .cloned()
            .ok_or(SpawnError::UnknownArchetype(archetype))?;
        let path = self.strings.get(root.da_archetype).to_vec();
        let instance = self.create_scene_instance(&path);
        let mut physical = Physical {
            system,
            ..Physical::default()
        };
        for i in self.instance_tree(instance) {
            let (_, crc) = self.scene.instance_name(Some(i));
            physical.part_map.push(PartMapEntry {
                part_id: crc,
                instance: Some(i),
                shield_part: false,
            });
        }
        let obj = Object {
            kind: ObjectKind::Object,
            archetype,
            arch_mass: root.mass,
            engine: EngineObject {
                instance,
                position,
                ..EngineObject::default()
            },
            physical,
            simple: Simple::default(),
            equipped: None,
            data: KindData::Object,
            dead: false,
            transit: None,
        };
        let h = self.insert(system, obj);
        self.sync_instance(h);
        let constants = self.physics.constants().clone();
        let parms = CreateParms {
            mass: 1.0,
            linear_damping: constants.default_linear_damping,
            angular_damping: constants.default_angular_damping,
            name: Vec::new(),
            enable_collisions: true,
            inertia: None,
        };
        self.build_body(h, parms, None, false);
        Ok(h)
    }

    /// The object (and free part) an instance belongs to: the nearest
    /// instance up its tree that is an object's root.
    fn owner_of_instance(&self, instance: InstanceId) -> Option<InstanceOwner> {
        let mut at = Some(instance);
        while let Some(i) = at {
            if let Some(&h) = self.instances.get(&i) {
                let free_part = self.objects.get(h).and_then(|o| {
                    o.physical
                        .free_parts
                        .iter()
                        .position(|p| p.part_map.iter().any(|e| e.instance == Some(instance)))
                });
                return Some(InstanceOwner {
                    object: h,
                    free_part,
                });
            }
            at = self.scene.instance_parent(Some(i));
        }
        None
    }

    /// `Action_Explode::CollectChildPieces(root, max, pieces)` over `h`'s
    /// instance tree: the pieces, in the order they were collected.
    pub fn collect_shatter_pieces(&mut self, h: ObjHandle, max_pieces: i32) -> Vec<ObjHandle> {
        let mut pieces = Vec::new();
        let Some(root) = self.objects.get(h).and_then(|o| o.engine.instance) else {
            return pieces;
        };
        let max = u32::try_from(max_pieces).unwrap_or(0) as usize;
        self.collect_pieces(root, max, &mut pieces);
        pieces
    }

    fn collect_pieces(&mut self, instance: InstanceId, max: usize, pieces: &mut Vec<ObjHandle>) {
        // An instance with children: each child (detached as it is
        // collected) until there is none.
        if self
            .scene
            .related_instance(Some(instance), 1, None)
            .is_some()
        {
            while let Some(child) = self.scene.related_instance(Some(instance), 1, None) {
                // A child with children of its own stays linked once they
                // are collected, and is asked for again: then it is a leaf.
                let leaf = self.scene.related_instance(Some(child), 1, None).is_none();
                let before = self.scene.instance_parent(Some(child));
                self.collect_pieces(child, max, pieces);
                // A leaf that stayed linked would loop for ever; the
                // reference's every leaf is detached, so this only guards.
                if leaf
                    && self.scene.instance_parent(Some(child)) == before
                    && self.scene.related_instance(Some(instance), 1, None) == Some(child)
                {
                    break;
                }
            }
            return;
        }
        // A leaf: the root stays.
        let Some(parent) = self.scene.instance_parent(Some(instance)) else {
            return;
        };
        let owner = self.owner_of_instance(instance);
        let parent_owner = self.owner_of_instance(parent);
        let frame = self.instance_frame(Some(instance));
        self.scene.destroy_joint(Some(instance));
        let (Some(owner), Some(parent_owner)) = (owner, parent_owner) else {
            return;
        };
        if owner == parent_owner {
            if pieces.len() < max {
                if let Some(piece) = self.part_object(instance, parent_owner.object, frame) {
                    pieces.push(piece);
                }
            } else {
                self.scene.destroy_instance(instance);
            }
            return;
        }
        if pieces.len() >= max {
            self.release_piece(owner);
            return;
        }
        if let Some(piece) = self.split_piece(owner) {
            pieces.push(piece);
        }
    }

    /// One of an object's own parts as a new plain object on the part's
    /// instance (`CObject::Alloc(1)` bound to it and opened on the owner's
    /// archetype), placed where the part was.
    fn part_object(
        &mut self,
        instance: InstanceId,
        owner: ObjHandle,
        (orientation, position): (neuron_core::math::Matrix, Vector),
    ) -> Option<ObjHandle> {
        let o = self.objects.get(owner)?;
        let (system, archetype) = (o.physical.system, o.archetype);
        let (_, crc) = self.scene.instance_name(Some(instance));
        let kind = o.kind;
        if let Some(o) = self.objects.get_mut(owner) {
            o.physical.part_map.retain(|p| p.instance != Some(instance));
        }
        // The part's own extent: the reference's render component gave it
        // the mesh's bounding sphere when it was made, which a single-player
        // world's mesh spheres set too (`MeshSpheres::client`). Only an
        // instance without one (a world without the client's plugins) takes
        // the sphere around the part's `.sur` extents instead (D1411).
        let has_extent = self
            .scene
            .instance_own_extent(Some(instance))
            .is_some_and(|(radius, _)| radius > 0.0);
        let path = self.archetype_path(kind, archetype);
        if !has_extent
            && let Some(x) = self
                .surface_parts(archetype, &path)
                .and_then(|parts| parts.get(&crc).and_then(|p| p.extents))
        {
            let center = Vector::new(
                r((e(x.min.x) + e(x.max.x)) * 0.5),
                r((e(x.min.y) + e(x.max.y)) * 0.5),
                r((e(x.min.z) + e(x.max.z)) * 0.5),
            );
            let (dx, dy, dz) = (
                e(x.max.x) - e(center.x),
                e(x.max.y) - e(center.y),
                e(x.max.z) - e(center.z),
            );
            let radius = r((dx * dx + dy * dy + dz * dz).sqrt());
            self.scene
                .set_instance_extent(Some(instance), 1, radius, center);
        }
        self.scene
            .set_instance_matrix(Some(instance), &Transform::new(orientation, position));
        self.scene.update_instance(Some(instance), 0);
        let obj = Object {
            kind: ObjectKind::Object,
            archetype,
            arch_mass: 0.0,
            engine: EngineObject {
                instance: Some(instance),
                orientation,
                position,
                ..EngineObject::default()
            },
            physical: Physical {
                system,
                part_map: vec![PartMapEntry {
                    part_id: crc,
                    instance: Some(instance),
                    shield_part: false,
                }],
                ..Physical::default()
            },
            simple: Simple::default(),
            equipped: None,
            data: KindData::Object,
            dead: false,
            transit: None,
        };
        Some(self.insert(system, obj))
    }

    /// A piece another object owns, split from the core its body was merged
    /// into (`PhySys::Detach`: the default damping, mass 200 per unit of
    /// radius, no inertia) with its collisions on. A free part becomes a
    /// plain object of its own that takes the part's body over.
    fn split_piece(&mut self, owner: InstanceOwner) -> Option<ObjHandle> {
        let piece = match owner.free_part {
            None => owner.object,
            Some(k) => self.promote_free_part(owner.object, k)?,
        };
        let (radius, _) = self.object_radius_r(piece);
        let constants = self.physics.constants().clone();
        let parms = DetachParms {
            linear_damping: constants.default_linear_damping,
            angular_damping: constants.default_angular_damping,
            name: Vec::new(),
            mass: r(e(radius) * PIECE_MASS_PER_RADIUS),
            inertia: None,
        };
        if let Some((system, body)) = self.body(piece)
            && let Some(world) = self.physics.world_mut(system)
        {
            let split = world.detach(body, &parms).unwrap_or(body);
            crate::pt10_window(&format!(
                "split_piece {piece:?} detached={} mass_parm={:.3}",
                split != body,
                parms.mass
            ));
            world.set_collision_state(split, true);
            if let Some(o) = self.objects.get_mut(piece) {
                o.physical.body = Some(split);
                // `PhySys::Detach` of a welded body ends at mode 0.
                if o.physical.control_mode == 2 {
                    o.physical.control_mode = 0;
                }
            }
        }
        Some(piece)
    }

    /// A free part of `owner` as a plain object: its part map, its body
    /// (now reporting the new object) and its instance.
    fn promote_free_part(&mut self, owner: ObjHandle, k: usize) -> Option<ObjHandle> {
        let o = self.objects.get_mut(owner)?;
        if k >= o.physical.free_parts.len() {
            return None;
        }
        let part = o.physical.free_parts.remove(k);
        let (system, archetype) = (o.physical.system, o.archetype);
        let instance = part.part_map.first().and_then(|e| e.instance);
        let (orientation, position) = self.instance_frame(instance);
        let obj = Object {
            kind: ObjectKind::Object,
            archetype,
            arch_mass: 0.0,
            engine: EngineObject {
                instance,
                orientation,
                position,
                ..EngineObject::default()
            },
            physical: Physical {
                system,
                body: Some(part.body),
                part_map: part.part_map,
                ..Physical::default()
            },
            simple: Simple::default(),
            equipped: None,
            data: KindData::Object,
            dead: false,
            transit: None,
        };
        let h = self.insert(system, obj);
        if let Some(world) = self.physics.world_mut(system) {
            world.set_user_key(part.body, h.to_key());
        }
        Some(h)
    }

    /// A piece without room (`Release`): an object is destroyed; a free
    /// part's body goes.
    fn release_piece(&mut self, owner: InstanceOwner) {
        match owner.free_part {
            None => self.destroy(owner.object, 0),
            Some(k) => {
                let Some(o) = self.objects.get_mut(owner.object) else {
                    return;
                };
                if k >= o.physical.free_parts.len() {
                    return;
                }
                let part = o.physical.free_parts.remove(k);
                let system = o.physical.system;
                if let Some(world) = self.physics.world_mut(system) {
                    world.destroy_body(part.body);
                }
            }
        }
    }

    /// `Shatter`'s body for a piece without one: a sphere of 0.65 times
    /// its radius, mass 200 per unit of radius, the default damping,
    /// collisions on, in the collision group `name` (the exploding
    /// object's). Nothing for a piece with a body or without a radius.
    pub fn build_piece_sphere(&mut self, piece: ObjHandle, name: &[u8]) {
        if self.body(piece).is_some() {
            return;
        }
        let (radius, _) = self.object_radius_r(piece);
        if radius <= 0.0 {
            return;
        }
        let constants = self.physics.constants().clone();
        let parms = CreateParms {
            mass: r(e(radius) * PIECE_MASS_PER_RADIUS),
            linear_damping: constants.default_linear_damping,
            angular_damping: constants.default_angular_damping,
            name: name.to_vec(),
            enable_collisions: true,
            inertia: None,
        };
        let sphere = r(e(radius) * PIECE_SPHERE_SCALE);
        self.build_body(piece, parms, Some(sphere), false);
    }

    /// `CObject::get_physical_radius_r(center)`: with a body its core's
    /// radius and mass centre (`PhySys::GetRadiusR`); without one the
    /// sphere around its instance tree in world space (`GetInstanceExtent`),
    /// 0 without an instance.
    pub fn object_radius_r(&mut self, h: ObjHandle) -> (f32, Vector) {
        if self.body(h).is_some() {
            return self.physical_radius_r(h);
        }
        let instance = self.objects.get(h).and_then(|o| o.engine.instance);
        self.instance_sphere(instance)
            .unwrap_or((0.0, Vector::ZERO))
    }

    /// `PhySys::GetCollisionGroup`: the body's group name (empty without a
    /// body).
    #[must_use]
    pub fn collision_group(&self, h: ObjHandle) -> Vec<u8> {
        self.body(h)
            .and_then(|(s, b)| self.physics.world(s).map(|w| w.collision_group(b)))
            .unwrap_or_default()
    }

    /// `PhySys::SetCollisionGroup`.
    pub fn set_collision_group(&mut self, h: ObjHandle, group: &[u8]) {
        if let Some((s, b)) = self.body(h)
            && let Some(w) = self.physics.world_mut(s)
        {
            w.set_collision_group(b, group);
        }
    }

    /// `PhySys::AddToVelocity`.
    pub fn add_to_velocity(&mut self, h: ObjHandle, delta: Vector) {
        if let Some((s, b)) = self.body(h)
            && let Some(w) = self.physics.world_mut(s)
        {
            w.add_to_velocity(b, delta);
        }
    }

    /// `PhySys::LinearImpulse`.
    pub fn linear_impulse(&mut self, h: ObjHandle, direction: Vector, magnitude: f32) {
        if let Some((s, b)) = self.body(h)
            && let Some(w) = self.physics.world_mut(s)
        {
            w.linear_impulse(b, direction, magnitude);
        }
    }

    /// `PhySys::AddToAngularVelocityOS`.
    pub fn add_to_angular_velocity_os(&mut self, h: ObjHandle, delta: Vector) {
        if let Some((s, b)) = self.body(h)
            && let Some(w) = self.physics.world_mut(s)
        {
            w.add_to_angular_velocity_os(b, delta);
        }
    }

    /// `PhySys::SetDamping`.
    pub fn set_damping(&mut self, h: ObjHandle, linear: f32, angular: Vector) {
        if let Some((s, b)) = self.body(h)
            && let Some(w) = self.physics.world_mut(s)
        {
            w.set_damping(b, linear, angular);
        }
    }

    /// `PhySys::GetMomentOfInertia`; `None` without a body.
    #[must_use]
    pub fn moment_of_inertia(&self, h: ObjHandle) -> Option<Vector> {
        let (s, b) = self.body(h)?;
        self.physics.world(s)?.moment_of_inertia(b)
    }
}
