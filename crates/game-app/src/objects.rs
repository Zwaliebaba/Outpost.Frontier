//! The client's object database (`ClientObjDb_*`, `client_objdb.cpp`; work
//! package P5.4a, record 0009 point 4): the game objects the client knows,
//! in the ten buckets the C++ keeps by `ManagerKind`, each in link order.
//!
//! The interface the other streams read:
//!
//! - [`ClientObjects`]: registration ([`ClientObjects::register`],
//!   [`ClientObjects::unregister`]), the finders with the C++ search
//!   orders ([`ClientObjects::find`], [`ClientObjects::find_by_handle`],
//!   [`ClientObjects::find_eq_obj_by_vibe`]), the walks
//!   ([`ClientObjects::bucket`], [`ClientObjects::iter`],
//!   [`ClientObjects::large_solars`]), the counts and position queries, and
//!   the system's spatial set ([`ClientObjects::free_spatial`],
//!   [`ClientObjects::rebuild_spatial`], [`ClientObjects::spatial`]).
//! - [`ObjectView`]: where an object's pose, radius, type and vibe are
//!   read. In single player the shared [`World`] is the view (record 0002:
//!   the client adds its own state beside the server's object rather than a
//!   second object), through the handle the create message found. On a
//!   remote server it is the client's own world (P6.1).
//!
//! The game objects' own state (engine instances, effects, the remote
//! physics simulation) is P5.4b's; [`ClientObject::remote_physics`] only
//! records that `ClientObjDb_RegisterGameobj` was asked for the block.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::environment::fields::{FieldOptions, SpaceNebula, find_nebula};
use crate::equip_light::LightSeed;
use game_sim::data::spatial::{self, BspPartition};
use game_sim::data::zone::query::Sphere;
use game_sim::object::{ObjHandle, ObjectKind, World};
use neuron_core::math::{Matrix, Transform, Vector};
use neuron_core::scene::InstanceId;

/// `kLargeSolarRadiusThreshold`: a solar above this radius is drawn and
/// updated as a large solar.
pub const LARGE_SOLAR_RADIUS: f32 = 200.0;

/// `kSpatialUpdateRadius`: the sphere around the listener camera within
/// which `ClientObjDb_UpdateAll` updates the partition's solars.
pub const SPATIAL_UPDATE_RADIUS: f32 = 10000.0;

/// The id bits an object id must have one of (`FindObject`'s gate).
const ID_MASK: u32 = 0x3fff_ffff;

/// The type bit that keeps a big solar out of the large-solar list.
const TYPE_NOT_LARGE: u32 = 0x80;

/// The type bits that put a solar in the spatial partition.
const TYPE_SPATIAL: u32 = 0xfdff;

/// `FClientGameobj::ManagerKind`: the object's bucket, 1 to 10.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ClientObjectKind {
    /// 1, `CShip`.
    Ship = 1,
    /// 2, `CSolar`.
    Solar = 2,
    /// 3, `CBeam`.
    Beam = 3,
    /// 4, `CGuided`.
    Guided = 4,
    /// 5, `CMine`.
    Mine = 5,
    /// 6, `CCounterMeasure`.
    CounterMeasure = 6,
    /// 7, `CLoot`.
    Loot = 7,
    /// 8, `CAsteroid`.
    Asteroid = 8,
    /// 9, `CDynamicAsteroid`.
    DynamicAsteroid = 9,
    /// 10, a plain `CObject`.
    Object = 10,
}

impl ClientObjectKind {
    /// The kinds in bucket order.
    pub const ALL: [Self; 10] = [
        Self::Ship,
        Self::Solar,
        Self::Beam,
        Self::Guided,
        Self::Mine,
        Self::CounterMeasure,
        Self::Loot,
        Self::Asteroid,
        Self::DynamicAsteroid,
        Self::Object,
    ];

    /// The bucket number.
    #[must_use]
    pub fn bucket(self) -> u32 {
        self as u32
    }

    /// The kind of bucket `bucket`; `None` outside 1 to 10.
    #[must_use]
    pub fn from_bucket(bucket: u32) -> Option<Self> {
        Self::ALL
            .get(usize::try_from(bucket.checked_sub(1)?).ok()?)
            .copied()
    }

    /// `ClientObjDb_FindByCObject`'s class table; `None` for the classes
    /// no game object wraps (the equipment object).
    #[must_use]
    pub fn of(kind: ObjectKind) -> Option<Self> {
        Some(match kind {
            ObjectKind::Ship => Self::Ship,
            ObjectKind::Solar => Self::Solar,
            ObjectKind::Beam => Self::Beam,
            ObjectKind::Guided => Self::Guided,
            ObjectKind::Mine => Self::Mine,
            ObjectKind::CounterMeasure => Self::CounterMeasure,
            ObjectKind::Loot => Self::Loot,
            ObjectKind::Asteroid => Self::Asteroid,
            ObjectKind::DynamicAsteroid => Self::DynamicAsteroid,
            ObjectKind::Object => Self::Object,
            ObjectKind::EquipmentObject => return None,
        })
    }

    fn index(self) -> usize {
        self as usize - 1
    }
}

/// A registered game object's key: the registration it came from. Two
/// registrations of one id are two keys, as the C++ links two game
/// objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GameobjKey(u64);

impl GameobjKey {
    /// The effects' watch of the object (P5.6): the reference watches the
    /// game object itself, so the watch names the registration, not the
    /// object's id (every bolt's is 0). Keys count up from 0, so the low 32
    /// bits stay distinct while fewer than 2^32 objects were registered.
    #[must_use]
    pub const fn watch(self) -> u32 {
        self.0 as u32
    }
}

/// One registered game object.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientObject {
    /// The object's id (`get_id`).
    pub id: u32,
    /// Its bucket.
    pub kind: ClientObjectKind,
    /// The archetype's id (the nickname hash).
    pub archetype: u32,
    /// Single player: the shared world's object (`Gameobj::find`).
    pub handle: Option<ObjHandle>,
    /// Registered with a remote-physics block (multiplayer ships).
    pub remote_physics: bool,
}

/// What [`ObjectView`] reads of an object (`IObjInspect`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ObjectPose {
    /// `get_position` (`CObject` +0x2c).
    pub position: Vector,
    /// `get_orientation`.
    pub orientation: Matrix,
    /// The radius (`CObject` +0x38).
    pub radius: f32,
    /// `get_type`: the archetype's type bits; `None` where the C++ call
    /// fails (an object without a `CSimple`).
    pub type_bits: Option<u32>,
    /// `CEqObj` +0x104, the reputation group; `None` for an object that is
    /// no `CEqObj`.
    pub vibe: Option<i32>,
}

/// Where the client reads its objects' state.
pub trait ObjectView {
    /// The object's pose; `None` when it has no `CObject` (the C++ skips
    /// those in its position queries).
    fn pose(&self, object: &ClientObject) -> Option<ObjectPose>;

    /// `GetInstanceTransform(instance)` in the scene the objects' engine
    /// instances live in: `None` for an instance that is not there (the
    /// engine then answers the identity, which the effects use).
    fn instance_transform(&self, _instance: InstanceId) -> Option<Transform> {
        None
    }

    /// `GetInstanceUserData(instance)` then the object's `get_velocity`:
    /// `None` when no object owns the instance (the reference's null user
    /// data, which the effects test before the velocity).
    fn instance_object_velocity(&self, _instance: InstanceId) -> Option<Vector> {
        None
    }

    /// The object's model: its archetype's `DA_archetype` file; `None`
    /// for an object without one.
    fn model_file(&self, _object: &ClientObject) -> Option<Vec<u8>> {
        None
    }

    /// The parts of the object's model that went in place
    /// (`DetachInstanceInPlace`, which destroys their instances): the name
    /// CRC of each collision group destroyed with the health proxy's or a
    /// loot fate, a fuse's `fate = disappear` among them, and of each lost
    /// before the object was made (PT149). A group that came off as debris
    /// is not one of them: its piece takes the part along.
    fn vanished_parts(&self, _object: &ClientObject) -> Vec<u32> {
        Vec::new()
    }

    /// `Slot178` (`CObject::get_physical_radius_r`): the physical sphere's
    /// radius and world centre, which `GameobjPickLod` classifies against
    /// the view and the draw lights the object with; `None` where the view
    /// does not know it.
    fn physical_sphere(&self, _object: &ClientObject) -> Option<(f32, Vector)> {
        None
    }

    /// The archetype companion's `distance_render` (+0x08), which
    /// `GameobjPickLod` reads: past it the LOD's high word is 1. 0 (none)
    /// for an object without an archetype.
    fn distance_render(&self, _object: &ClientObject) -> f32 {
        0.0
    }

    /// The extra material files its model loads with (the archetype
    /// companion's `material_library` lines, in order); none by default.
    fn material_files(&self, _object: &ClientObject) -> Vec<Vec<u8>> {
        Vec::new()
    }

    /// `FindHardpoint_PS(get_index(), name)`: the hardpoint of the object's
    /// root instance (or the first descendant that has it) in the root's
    /// space; `None` without it.
    fn hardpoint_ps(&self, _object: &ClientObject, _name: &[u8]) -> Option<Transform> {
        None
    }

    /// A `[Simple]` archetype's `DA_archetype` file and material files
    /// (`Archetype::GetSimple`), `None` for one that does not exist.
    fn simple_model(&self, _simple: u32) -> Option<(Vec<u8>, Vec<Vec<u8>>)> {
        None
    }

    /// `CEqObj` +0x140, the cloak percentage; `None` for an object that is
    /// no `CEqObj` (class `& 0x103` is not 0x103).
    fn cloak_percent(&self, _object: &ClientObject) -> Option<f32> {
        None
    }

    /// The archetype companion's `envmap_material` (`CliObjEnvmapMaterial`)
    /// with its `distance_render`; `None` for an object without an
    /// archetype or with an empty name.
    fn envmap(&self, _object: &ClientObject) -> Option<(Vec<u8>, f32)> {
        None
    }

    /// The models of the object's mounted items (D1418, PT5): each
    /// attached item that has a root instance in the shared world's scene,
    /// with its archetype's `DA_archetype` file and material files. The
    /// reference's items are child instances of the owner's tree
    /// (`CAttachedEquip::Connect`), drawn with it. None by default.
    fn equipment_models(&self, _object: &ClientObject) -> Vec<EquipmentModel> {
        Vec::new()
    }

    /// The moving parts of the object's own model: each part of its compound
    /// whose joint has parameters, by the part's name CRC, with them as the
    /// world's animations left them (`GetJointParams(i, 0)`): the doors of a
    /// dock or a cargo bay, a station's turning section, the lifeboat's pod
    /// (PT150). The mounted items on the tree have their own
    /// ([`Self::instance_joint_params`]).
    fn moving_parts(&self, _object: &ClientObject) -> Vec<(u32, Vec<f32>)> {
        Vec::new()
    }

    /// The joint parameters of the instances below `instance` in the
    /// tree's depth-first order (`GetJointParams(i, 0)`, empty for a fixed
    /// joint): a turret's aim as the world's animation update left it.
    /// None by default.
    fn instance_joint_params(&self, _instance: InstanceId) -> Vec<Vec<f32>> {
        Vec::new()
    }

    /// The equipped object's archetype is `veilborn` (`Archetype::EqObj`
    /// +0x80): its skin fades by itself, without the cloak material.
    fn veilborn(&self, _object: &ClientObject) -> bool {
        false
    }

    /// `PhySys::FindRayCollisions(system, from, to, hits, 6)` as the suns'
    /// corona reads the hits (`SunRayIsOccluded`): each object's id, the
    /// hit part a shield part, its position and radius. None by default.
    fn sun_ray_hits(
        &self,
        _system: u32,
        _from: Vector,
        _to: Vector,
    ) -> Vec<crate::sun_effect::SunRayHit> {
        Vec::new()
    }
}

/// One mounted item's model ([`ObjectView::equipment_models`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EquipmentModel {
    /// The item's sub-object id.
    pub id: u16,
    /// Its equipment archetype.
    pub archetype: u32,
    /// Its root instance in the shared world's scene (`GetRootIndex`).
    pub instance: InstanceId,
    /// The archetype's `DA_archetype` file.
    pub file: Vec<u8>,
    /// The archetype's material files.
    pub materials: Vec<Vec<u8>>,
}

impl ObjectView for World {
    fn sun_ray_hits(
        &self,
        system: u32,
        from: Vector,
        to: Vector,
    ) -> Vec<crate::sun_effect::SunRayHit> {
        let Some(physics) = self.physics(system) else {
            return Vec::new();
        };
        physics
            .find_ray_collisions(from, to, 6)
            .into_iter()
            .filter_map(|hit| {
                // A station's moving part is an object of its own there, with
                // its instance's place and sphere.
                if self.free_part(hit.user_key).is_some() {
                    let instance = self.instance_of_key(hit.user_key, hit.part_id)?;
                    let (radius, _) = self.scene().instance_own_extent(Some(instance))?;
                    let place = self.scene().instance_transform(Some(instance));
                    return Some(crate::sun_effect::SunRayHit {
                        object: 0,
                        shield: false,
                        position: place.translation,
                        radius,
                    });
                }
                let h = ObjHandle::from_key(hit.user_key);
                let o = self.get(h)?;
                let (radius, _) = self.centered_radius(h)?;
                Some(crate::sun_effect::SunRayHit {
                    object: o.simple.id,
                    shield: o.is_shield_part(hit.part_id),
                    position: o.engine.position,
                    radius,
                })
            })
            .collect()
    }

    fn vanished_parts(&self, object: &ClientObject) -> Vec<u32> {
        use game_sim::equip::Fate;
        use game_sim::object::damage::GroupState;
        let Some(eq) = object
            .handle
            .and_then(|h| self.get(h))
            .and_then(|o| o.equipped.as_deref())
        else {
            return Vec::new();
        };
        eq.arch_groups
            .iter()
            .filter(|g| g.separable && g.state == GroupState::Destroyed)
            .filter(|g| matches!(g.fate, Fate::HealthProxy | Fate::Loot | Fate::LootSilent))
            .map(|g| neuron_core::hash::name_crc32(&g.name))
            .collect()
    }

    fn physical_sphere(&self, object: &ClientObject) -> Option<(f32, Vector)> {
        let h = object.handle?;
        self.get(h)?;
        Some(self.physical_radius_r(h))
    }

    fn pose(&self, object: &ClientObject) -> Option<ObjectPose> {
        let o = self.get(object.handle?)?;
        let simple = !matches!(
            o.kind,
            ObjectKind::EquipmentObject | ObjectKind::DynamicAsteroid | ObjectKind::Object
        );
        Some(ObjectPose {
            position: o.engine.position,
            orientation: o.engine.orientation,
            radius: self.centered_radius(object.handle?)?.0,
            type_bits: simple.then_some(o.simple.type_bits),
            vibe: o.equipped.as_ref().map(|e| e.vibe),
        })
    }

    /// In single player the shared world's scene holds the objects' engine
    /// instances, and an effect attached to an object's instance is
    /// attached to this scene's instance; the client's own models of the
    /// objects ([`crate::space_scene`], D1418) are posed from it.
    fn instance_transform(&self, instance: InstanceId) -> Option<Transform> {
        self.scene()
            .instance(instance)
            .map(|_| self.scene().instance_transform(Some(instance)))
    }

    fn instance_object_velocity(&self, instance: InstanceId) -> Option<Vector> {
        // Each part of an object carries it as its user data, attached
        // equipment's included (`CAttachment`, `common_cattachment.cpp:293`);
        // the world keeps the objects by their root instances.
        let mut at = Some(instance);
        while let Some(i) = at {
            if let Some(h) = self.object_of_instance(i) {
                return Some(self.velocity(h));
            }
            at = self.scene().instance_parent(Some(i));
        }
        None
    }

    fn equipment_models(&self, object: &ClientObject) -> Vec<EquipmentModel> {
        let Some(equipped) = object
            .handle
            .and_then(|h| self.get(h))
            .and_then(|o| o.equipped.as_deref())
        else {
            return Vec::new();
        };
        equipped
            .equipment
            .external
            .iter()
            .filter(|e| !e.destroyed)
            .filter_map(|e| {
                let instance = e.attached.as_ref()?.attachment.as_ref()?.root_instance()?;
                let file = self.strings().get(e.arch.da_archetype);
                if file.is_empty() {
                    return None;
                }
                Some(EquipmentModel {
                    id: e.id,
                    archetype: e.arch_id,
                    instance,
                    file: file.to_vec(),
                    materials: e
                        .arch
                        .material_paths
                        .iter()
                        .map(|(path, _)| self.strings().get(*path).to_vec())
                        .filter(|p| !p.is_empty())
                        .collect(),
                })
            })
            .collect()
    }

    fn moving_parts(&self, object: &ClientObject) -> Vec<(u32, Vec<f32>)> {
        let Some(root) = object
            .handle
            .and_then(|h| self.get(h))
            .and_then(|o| o.engine.instance)
        else {
            return Vec::new();
        };
        let scene = self.scene();
        let Some(compound) = scene.instance_compound(root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(parent) = stack.pop() {
            let mut cursor = None;
            while let Some(child) = scene.related_instance(Some(parent), 1, cursor) {
                cursor = Some(child);
                // A mounted item's instance is no part or its own compound's.
                if scene.instance_compound(child) != Some(compound) {
                    continue;
                }
                let (_, part) = scene.instance_name(Some(child));
                let params = scene.joint_params(Some(child), 0).unwrap_or_default();
                if !params.is_empty() {
                    out.push((part, params));
                }
                stack.push(child);
            }
        }
        out
    }

    fn instance_joint_params(&self, instance: InstanceId) -> Vec<Vec<f32>> {
        let scene = self.scene();
        let root = Some(instance);
        let mut out = Vec::new();
        let mut cursor = scene.related_instance(root, 0, None);
        while let Some(node) = cursor {
            out.push(scene.joint_params(Some(node), 0).unwrap_or_default());
            cursor = scene.related_instance(root, 0, Some(node));
        }
        out
    }

    fn model_file(&self, object: &ClientObject) -> Option<Vec<u8>> {
        let root = archetype_root(self, object)?;
        Some(self.strings().get(root.da_archetype).to_vec())
    }

    fn material_files(&self, object: &ClientObject) -> Vec<Vec<u8>> {
        archetype_root(self, object)
            .map(|r| {
                r.material_paths
                    .iter()
                    .map(|(path, _)| self.strings().get(*path).to_vec())
                    .filter(|p| !p.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn hardpoint_ps(&self, object: &ClientObject, name: &[u8]) -> Option<Transform> {
        let root = self.get(object.handle?)?.engine.instance;
        self.find_hardpoint_ps(root, name).map(|(_, frame)| frame)
    }

    fn simple_model(&self, simple: u32) -> Option<(Vec<u8>, Vec<Vec<u8>>)> {
        let root = self.data().archetypes.simples.get(&simple)?;
        let materials = root
            .material_paths
            .iter()
            .map(|(path, _)| self.strings().get(*path).to_vec())
            .filter(|p| !p.is_empty())
            .collect();
        Some((self.strings().get(root.da_archetype).to_vec(), materials))
    }

    fn distance_render(&self, object: &ClientObject) -> f32 {
        archetype_root(self, object).map_or(0.0, |root| root.distance_render)
    }

    fn envmap(&self, object: &ClientObject) -> Option<(Vec<u8>, f32)> {
        let root = archetype_root(self, object)?;
        let name = self.strings().get(root.envmap_material);
        (!name.is_empty()).then(|| (name.to_vec(), root.distance_render))
    }

    fn cloak_percent(&self, object: &ClientObject) -> Option<f32> {
        self.get(object.handle?)?
            .equipped
            .as_ref()
            .map(|e| e.cloak_percent)
    }

    fn veilborn(&self, object: &ClientObject) -> bool {
        let Some(o) = object.handle.and_then(|h| self.get(h)) else {
            return false;
        };
        let a = &self.data().archetypes;
        match o.kind {
            ObjectKind::Ship => a.ships.get(&o.archetype).is_some_and(|s| s.eq_obj.veilborn),
            ObjectKind::Solar => a
                .solars
                .get(&o.archetype)
                .is_some_and(|s| s.eq_obj.veilborn),
            _ => false,
        }
    }
}

/// The archetype record an object's model and companion come from: a
/// ship's, a solar's, an asteroid's, a dynamic asteroid's, a `[Simple]`
/// object's (the innards' debris, `CreateDebrisGameobjFromArch`, D1438;
/// else equipment), or an equipment's.
fn archetype_root<'a>(
    world: &'a World,
    object: &ClientObject,
) -> Option<&'a game_sim::data::archetype::root::Root> {
    let o = world.get(object.handle?)?;
    let a = &world.data().archetypes;
    match o.kind {
        ObjectKind::Ship => a.ships.get(&o.archetype).map(|s| &s.eq_obj.root),
        ObjectKind::Solar => a.solars.get(&o.archetype).map(|s| &s.eq_obj.root),
        ObjectKind::Asteroid => a.asteroids.get(&o.archetype).map(|s| &s.root),
        ObjectKind::DynamicAsteroid => a.dynamic_asteroids.get(&o.archetype),
        ObjectKind::Object => a
            .simples
            .get(&o.archetype)
            .or_else(|| a.equipment.get(&o.archetype).map(|e| &e.root)),
        _ => a.equipment.get(&o.archetype).map(|e| &e.root),
    }
}

/// A view with no objects: every query answers as for an object without a
/// `CObject`.
impl ObjectView for () {
    fn pose(&self, _: &ClientObject) -> Option<ObjectPose> {
        None
    }
}

/// An entry of the spatial partition (`FSpatialEntry`): the object, and
/// its position and radius when the partition was built.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpatialEntry {
    /// The game object.
    pub key: GameobjKey,
    /// `CSimple` +0x2c.
    pub position: Vector,
    /// `CSimple` +0x38.
    pub radius: f32,
}

/// The solars' spatial partition (`NewSpatial("BSP")`): its entries in
/// the order they were added, and the tree, whose handles are the keys
/// plus one and whose fill answers in the reference's order.
#[derive(Clone, Debug, Default)]
struct ClientPartition {
    entries: Vec<SpatialEntry>,
    tree: BspPartition,
}

impl ClientPartition {
    fn handle(key: GameobjKey) -> u32 {
        u32::try_from(key.0 + 1).unwrap_or(0)
    }

    fn tree_entry(entry: &SpatialEntry) -> spatial::SpatialEntry {
        spatial::SpatialEntry {
            object: Self::handle(entry.key),
            position: entry.position,
            radius: entry.radius,
        }
    }

    /// `AddObject` (+0x10).
    fn add(&mut self, entry: SpatialEntry) {
        self.tree.add(Self::tree_entry(&entry));
        self.entries.push(entry);
    }

    /// `AddArray` (+0x14).
    fn add_array(&mut self, entries: Vec<SpatialEntry>) {
        let tree: Vec<_> = entries.iter().map(Self::tree_entry).collect();
        self.tree.add_array(&tree);
        self.entries.extend(entries);
    }

    /// `RemoveObject` (+0x0c); nothing for an object it does not hold.
    fn remove(&mut self, key: GameobjKey) {
        if let Some(at) = self.entries.iter().position(|e| e.key == key) {
            self.entries.remove(at);
            self.tree.remove(Self::handle(key));
        }
    }

    /// `SpatialFill` with a sphere: the objects whose spheres it overlaps,
    /// in the tree's order.
    fn fill(&self, center: Vector, radius: f32) -> impl Iterator<Item = GameobjKey> + use<> {
        let mut found = spatial::QueryResult::default();
        self.tree
            .query_sphere(&Sphere { center, radius }, &mut found);
        found
            .items
            .into_iter()
            .filter_map(|item| item.checked_sub(1).map(|k| GameobjKey(u64::from(k))))
    }
}

/// A ship's clock after a look (`Slot1b8`'s end): the period taken off on
/// the x87 while it is still above it, then stored.
#[allow(clippy::cast_possible_truncation)]
fn clock_after(clock: f32, period: f32) -> f32 {
    let (mut left, period) = (f64::from(clock), f64::from(period));
    while left > period {
        left -= period;
    }
    left as f32
}

/// The buckets `ClientObjDb_UpdateAll` walks before the solars.
const UPDATED_FIRST: [ClientObjectKind; 5] = [
    ClientObjectKind::Ship,
    ClientObjectKind::Beam,
    ClientObjectKind::Guided,
    ClientObjectKind::Mine,
    ClientObjectKind::CounterMeasure,
];

/// The buckets it walks after them (10, then 7, 8, 9).
const UPDATED_LAST: [ClientObjectKind; 4] = [
    ClientObjectKind::Object,
    ClientObjectKind::Loot,
    ClientObjectKind::Asteroid,
    ClientObjectKind::DynamicAsteroid,
];

/// `ClientObjDb` (`FIObjDB` and the large-solar vector).
#[derive(Clone, Debug, Default)]
pub struct ClientObjects {
    buckets: [Vec<(GameobjKey, ClientObject)>; 10],
    next_key: u64,
    large_solars: Vec<GameobjKey>,
    spatial: Option<ClientPartition>,
    /// The position of `GetClientSoundListenerObject()`, the camera the
    /// frame's updates fill the partition around ([`ClientObjects::
    /// update_order`]); none before a camera is installed.
    pub listener: Option<Vector>,
    /// `PhySys::AnyActive()`: a system is entered, so creates are taken
    /// (`StarSysEnter` makes it true, leaving the system false).
    pub physics_active: bool,
    /// `G_GameobjWatchList`: the watched objects' ids, in the order they
    /// were added.
    pub watch_list: Vec<u32>,
    /// The objects whose `CSimple` watch-list byte (`bWatchListed`) is set.
    pub watch_listed: std::collections::BTreeSet<u32>,
    /// The client's `rand` for its game objects (in single player linked to
    /// the shared state, D1421).
    pub rand: neuron_core::rng::CrtRand,
    /// Each registered object's `GetCachedAttitude` state.
    pub attitude_cache: AttitudeCache,
    /// The running lights each object's light wrappers made
    /// ([`ClientObjects::activate_lights`]).
    pub light_seeds: BTreeMap<GameobjKey, Vec<LightSeed>>,
    /// The objects `Slot15c(true)` marked ([`ClientObjects::mark_done`]).
    done: std::collections::BTreeSet<GameobjKey>,
    /// The objects registered, and those gone, since the space state last
    /// took them ([`crate::effect_refs`]).
    made: Vec<Made>,
    gone: Vec<GameobjKey>,
    /// The nebula each object that can have one keeps
    /// ([`ClientObjects::own_nebula`]).
    own_nebulae: BTreeMap<GameobjKey, OwnNebula>,
    /// The last [`ClientObjects::construct_ship`]'s draw, the clock the next
    /// ship registered starts at.
    ship_clock: f32,
}

/// `FClientGameobj`'s `DrawStateA`, `DrawStateB` and `Field_0x34`: the
/// nebula the object was last found in, its depth in it, and the clock of
/// the next look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct OwnNebula {
    /// Its place in the system's list.
    nebula: Option<usize>,
    /// `StarSysFindNebula`'s factor.
    depth: f32,
    /// `Field_0x34`.
    clock: f32,
    /// Where an object that looks once stood as it was made, until the
    /// next [`ClientObjects::update_nebulae`] keeps the answer: the port
    /// makes a system's solars before its nebulae.
    made_at: Option<Vector>,
}

/// What an object's making has [`crate::effect_refs`] reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Made {
    /// A registered object.
    Object(GameobjKey),
    /// A debris piece's own explosion.
    DebrisExplosion(GameobjKey, u32),
}

impl Made {
    /// The object made.
    pub(crate) fn key(self) -> GameobjKey {
        match self {
            Made::Object(key) | Made::DebrisExplosion(key, _) => key,
        }
    }
}

/// `FClientGameobj`'s `AttitudeCountdown` and `CachedAttitude` for each
/// registered object (`client_gameobj.cpp:884`), shared with the contact
/// list's source for one rebuild ([`AttitudeCache::share`]). A clone of
/// the cache copies the state.
#[derive(Debug, Default)]
pub struct AttitudeCache(Rc<RefCell<BTreeMap<GameobjKey, (i32, i32)>>>);

impl Clone for AttitudeCache {
    fn clone(&self) -> Self {
        Self(Rc::new(RefCell::new(self.0.borrow().clone())))
    }
}

impl AttitudeCache {
    /// The cache itself, not a copy.
    #[must_use]
    pub fn share(&self) -> Self {
        Self(Rc::clone(&self.0))
    }

    /// `GetCachedAttitude` of the object `key`, `fresh` being
    /// `GetAttitudeClass(player, object)` now (0 without a player): while
    /// the countdown is above 0 it counts down and the cached class is
    /// kept; otherwise the class is refreshed and the countdown restarts at
    /// 8, or at 1 from the constructor's -1.
    pub fn get(&self, key: GameobjKey, fresh: i32) -> i32 {
        let mut map = self.0.borrow_mut();
        let (countdown, cached) = map.entry(key).or_insert((-1, 0));
        if *countdown > 0 {
            *countdown -= 1;
            return *cached;
        }
        *countdown = if *countdown >= 0 { 8 } else { 1 };
        *cached = fresh;
        fresh
    }

    /// The object's countdown and cached class as they stand, without the
    /// call (oracle instrumentation, PT82); none before the first call.
    #[must_use]
    pub fn peek(&self, key: GameobjKey) -> Option<(i32, i32)> {
        self.0.borrow().get(&key).copied()
    }

    fn forget(&self, key: GameobjKey) {
        self.0.borrow_mut().remove(&key);
    }

    fn retain(&self, keep: &[GameobjKey]) {
        self.0.borrow_mut().retain(|k, _| keep.contains(k));
    }
}

impl ClientObjects {
    /// `FClientShipGameobj::FClientShipGameobj`'s draw: its `+0x34` is
    /// `rand() / 32768` (`client_gameobj.cpp`), drawn as each client ship is
    /// constructed: the clock its first look for a nebula starts at
    /// ([`ClientObjects::update_nebulae`]), which the next ship registered
    /// takes. The draw is in the shared sequence (D1421).
    #[track_caller]
    pub fn construct_ship(&mut self) {
        #[allow(clippy::cast_possible_truncation)]
        let field = (f64::from(self.rand.rand()) * 3.051_757_812_5e-5) as f32;
        self.ship_clock = field;
    }

    /// `Slot18c`: the nebula the object keeps, as its place in `nebulae`,
    /// and the object's depth in it; none and 0 for an object that never
    /// looks (an asteroid, a bullet) or has not looked yet.
    #[must_use]
    pub fn own_nebula(
        &self,
        key: GameobjKey,
        nebulae: &[SpaceNebula],
        options: FieldOptions,
    ) -> (Option<usize>, f32) {
        match self.own_nebulae.get(&key) {
            Some(own) => match own.made_at {
                Some(at) => find_nebula(nebulae, options, at.to_words(), None),
                None => (own.nebula, own.depth),
            },
            None => (None, 0.0),
        }
    }

    /// The objects' slot 110 (`Slot1b8`) in `ClientObjDb_UpdateAll`. A ship
    /// looks for its nebula each time its clock passes 1 s, the player's
    /// ship 0.5 s, or 0.1 s while it is partly in one, the nebula it kept
    /// asked first; `in_tunnel` (jump states 2 and 3) leaves it none. A
    /// missile, a mine or a counter-measure looks once, in its first
    /// update. A solar, loot or debris looked where it was made. An object
    /// marked done is not updated (`Slot158`).
    pub fn update_nebulae(
        &mut self,
        view: &dyn ObjectView,
        nebulae: &[SpaceNebula],
        options: FieldOptions,
        player: Option<GameobjKey>,
        in_tunnel: &dyn Fn(u32) -> bool,
        dt: f32,
    ) {
        let mut own_nebulae = std::mem::take(&mut self.own_nebulae);
        for (&key, own) in &mut own_nebulae {
            if let Some(at) = own.made_at.take() {
                (own.nebula, own.depth) = find_nebula(nebulae, options, at.to_words(), None);
                continue;
            }
            let Some(object) = self.get(key).filter(|_| !self.is_done(key)) else {
                continue;
            };
            let position = || view.pose(object).map(|p| p.position.to_words());
            match object.kind {
                ClientObjectKind::Ship => {
                    own.clock += dt;
                    if in_tunnel(object.id) {
                        (own.nebula, own.depth) = (None, 0.0);
                        continue;
                    }
                    let period: f32 = if player != Some(key) {
                        1.0
                    } else if own.depth > 0.0 && own.depth < 1.0 {
                        0.1
                    } else {
                        0.5
                    };
                    if own.clock > period
                        && let Some(at) = position()
                    {
                        (own.nebula, own.depth) = find_nebula(nebulae, options, at, own.nebula);
                        own.clock = clock_after(own.clock, period);
                    }
                }
                ClientObjectKind::Guided
                | ClientObjectKind::Mine
                | ClientObjectKind::CounterMeasure
                    if own.clock == 0.0 =>
                {
                    if let Some(at) = position() {
                        (own.nebula, own.depth) = find_nebula(nebulae, options, at, None);
                        own.clock = 1.0;
                    }
                }
                _ => {}
            }
        }
        self.own_nebulae = own_nebulae;
    }

    /// `Slot190`, which `StarSysLeave` calls on the player's ship: the
    /// nebula it kept is forgotten and its clock set to 10 s, so it looks
    /// again in its first update in the next system.
    pub fn forget_nebula(&mut self, key: GameobjKey) {
        if let Some(own) = self.own_nebulae.get_mut(&key) {
            *own = OwnNebula {
                clock: 10.0,
                ..OwnNebula::default()
            };
        }
    }

    /// `EquippedObjCreateEquipFx`'s light wrappers for a newly created ship
    /// or solar, registered as `key`: each active light, in the equipment's
    /// traverse order, activates (`FCliLightEquipFx::Activate`). One whose
    /// hardpoint was found (`GetHardPointInfo`) is attached at the
    /// hardpoint's frame on the instance it was found on, and
    /// `CliEquipLightInit` draws the blink period's jitter, then its phase
    /// (`client_equip_fx.cpp`); its seed is kept for the space effects
    /// ([`crate::equip_light`]). From then on the wrappers hear their items
    /// ([`ClientObjects::follow_lights`]). The number of lights is returned.
    #[track_caller]
    pub fn activate_lights(
        &mut self,
        world: &mut game_sim::object::World,
        object: ObjHandle,
        key: GameobjKey,
    ) -> usize {
        world.connect_client_lights(object);
        let lights: Vec<LightSeed> = world
            .get(object)
            .and_then(|o| o.equipped.as_deref())
            .map(|eq| {
                eq.equipment
                    .traverse(game_sim::equip::types::LIGHT, false)
                    .into_iter()
                    .filter_map(|slot| eq.equipment.get(slot))
                    .filter(|e| e.is_active())
                    .filter_map(LightSeed::at_mount)
                    .collect()
            })
            .unwrap_or_default();
        let count = lights.len();
        for mut seed in lights {
            seed.period_rand = self.rand.rand();
            seed.phase_rand = self.rand.rand();
            self.light_seeds.entry(key).or_default().push(seed);
        }
        count
    }

    /// `FCliLightEquipFx::notify` for the lights switched since the last
    /// call ([`game_sim::object::World::take_light_switches`]): one that
    /// goes off leaves the object's effects, one that goes on joins them at
    /// the end. An object, or an item's part, that went since then takes
    /// its lights along.
    pub fn follow_lights(&mut self, world: &mut game_sim::object::World) {
        for switch in world.take_light_switches() {
            let key = world.get(switch.object).and_then(|o| {
                let (key, object) = self.find(o.simple.id, 0)?;
                (object.handle == Some(switch.object)).then_some(key)
            });
            let Some(key) = key else { continue };
            let seeds = self.light_seeds.entry(key).or_default();
            seeds.retain(|s| s.equip != switch.equip);
            seeds.extend(switch.lit);
            self.sweep_lights(world, key);
        }
    }

    /// `FCliLightEquipFx::notify(EquipDestroying)`: the lights of `key`
    /// whose item is no longer connected end (its hardpoint's part came
    /// off).
    pub fn sweep_lights(&mut self, world: &game_sim::object::World, key: GameobjKey) {
        let Some(h) = self.get(key).and_then(|o| o.handle) else {
            return;
        };
        let Some(eq) = world.get(h).and_then(|o| o.equipped.as_deref()) else {
            return;
        };
        if let Some(seeds) = self.light_seeds.get_mut(&key) {
            seeds.retain(|seed| {
                eq.equipment
                    .by_id(seed.equip)
                    .is_none_or(|e| e.mount.as_ref().is_some_and(|m| m.connected))
            });
        }
    }

    /// `ClientObjDb_RegisterGameobj`: the object linked at the end of its
    /// bucket. A solar above [`LARGE_SOLAR_RADIUS`] whose type has bit 7
    /// clear also goes into the large-solar list; with the partition up, a
    /// solar whose type has a bit of 0xfdff goes into it.
    pub fn register(&mut self, object: ClientObject, view: &dyn ObjectView) -> GameobjKey {
        let key = GameobjKey(self.next_key);
        self.next_key += 1;
        if object.kind == ClientObjectKind::Solar {
            let pose = view.pose(&object);
            if let Some(p) = pose {
                // The out value is written on every path: a failed get_type
                // reads as 0.
                if p.radius > LARGE_SOLAR_RADIUS && p.type_bits.unwrap_or(0) & TYPE_NOT_LARGE == 0 {
                    self.large_solars.push(key);
                }
                if let Some(spatial) = self.spatial.as_mut()
                    && p.type_bits.unwrap_or(0) & TYPE_SPATIAL != 0
                {
                    spatial.add(SpatialEntry {
                        key,
                        position: p.position,
                        radius: p.radius,
                    });
                }
            }
        }
        // The nebula the object keeps: a ship's clock starts at its
        // constructor's draw, a solar (`Slot170`, its section's load), loot
        // and debris (their set-up) look here and now.
        match object.kind {
            ClientObjectKind::Ship => {
                let clock = std::mem::take(&mut self.ship_clock);
                self.own_nebulae.insert(
                    key,
                    OwnNebula {
                        clock,
                        ..OwnNebula::default()
                    },
                );
            }
            ClientObjectKind::Solar | ClientObjectKind::Loot | ClientObjectKind::Object => {
                let made_at = view.pose(&object).map(|p| p.position);
                self.own_nebulae.insert(
                    key,
                    OwnNebula {
                        made_at,
                        ..OwnNebula::default()
                    },
                );
            }
            ClientObjectKind::Guided
            | ClientObjectKind::Mine
            | ClientObjectKind::CounterMeasure => {
                self.own_nebulae.insert(key, OwnNebula::default());
            }
            ClientObjectKind::Beam
            | ClientObjectKind::Asteroid
            | ClientObjectKind::DynamicAsteroid => {}
        }
        self.buckets[object.kind.index()].push((key, object));
        self.made.push(Made::Object(key));
        key
    }

    /// A debris piece's own explosion (`FClientDebrisGameobj::Init`), which
    /// it references.
    pub(crate) fn note_debris_explosion(&mut self, key: GameobjKey, explosion: u32) {
        self.made.push(Made::DebrisExplosion(key, explosion));
    }

    /// The objects registered since the last call, in order.
    pub(crate) fn take_made(&mut self) -> Vec<Made> {
        std::mem::take(&mut self.made)
    }

    /// The objects gone since the last call.
    pub(crate) fn take_gone(&mut self) -> Vec<GameobjKey> {
        std::mem::take(&mut self.gone)
    }

    /// `ClientObjDb_Unregister`: the object unlinked from its bucket, and a
    /// solar from the large-solar list and the partition. The object is
    /// returned (the C++ callers delete it).
    pub fn unregister(&mut self, key: GameobjKey) -> Option<ClientObject> {
        let (bucket, at) = self.locate(key)?;
        let (_, object) = self.buckets[bucket].remove(at);
        self.gone.push(key);
        self.attitude_cache.forget(key);
        self.light_seeds.remove(&key);
        self.own_nebulae.remove(&key);
        self.done.remove(&key);
        if object.kind == ClientObjectKind::Solar {
            if let Some(at) = self.large_solars.iter().position(|&k| k == key) {
                self.large_solars.remove(at);
            }
            if let Some(spatial) = self.spatial.as_mut() {
                spatial.remove(key);
            }
        }
        // The watch list's watcher lets go of the object; its entry leaves
        // the list with it (D2003).
        self.watch_listed.remove(&object.id);
        if let Some(at) = self.watch_list.iter().position(|&w| w == object.id) {
            self.watch_list.remove(at);
        }
        Some(object)
    }

    /// `Slot15c(true)`'s mark: the object is done. It stays registered, is
    /// found and is drawn until the frame's reap, after the draw
    /// ([`crate::destruction::Destruction::reap`]), as `ClientObjDb_Reap`
    /// alone unregisters it. False for an object not registered or marked
    /// before.
    pub fn mark_done(&mut self, key: GameobjKey) -> bool {
        self.locate(key).is_some() && self.done.insert(key)
    }

    /// `Slot158()`: the object is marked done.
    #[must_use]
    pub fn is_done(&self, key: GameobjKey) -> bool {
        self.done.contains(&key)
    }

    /// Whether the object is registered and not marked done.
    #[must_use]
    pub fn is_live(&self, key: GameobjKey) -> bool {
        !self.is_done(key) && self.locate(key).is_some()
    }

    /// `FClientSimpleGameobj::SetWatchListed(_, watch)`: the byte set for
    /// a watch of 1, and the object added to the watch list
    /// (`GameobjWatchListAdd`, once) or removed from it
    /// (`GameobjWatchListRemove`).
    pub fn set_watch_listed(&mut self, id: u32, watch: i32) {
        if watch == 1 {
            self.watch_listed.insert(id);
            if !self.watch_list.contains(&id) {
                self.watch_list.push(id);
            }
        } else {
            self.watch_listed.remove(&id);
            if let Some(at) = self.watch_list.iter().position(|&w| w == id) {
                self.watch_list.remove(at);
            }
        }
    }

    /// The object registered under `key`.
    #[must_use]
    pub fn get(&self, key: GameobjKey) -> Option<&ClientObject> {
        let (bucket, at) = self.locate(key)?;
        Some(&self.buckets[bucket][at].1)
    }

    /// The object registered under `key`, mutably.
    pub fn get_mut(&mut self, key: GameobjKey) -> Option<&mut ClientObject> {
        let (bucket, at) = self.locate(key)?;
        Some(&mut self.buckets[bucket][at].1)
    }

    fn locate(&self, key: GameobjKey) -> Option<(usize, usize)> {
        self.buckets
            .iter()
            .enumerate()
            .find_map(|(b, list)| list.iter().position(|(k, _)| *k == key).map(|at| (b, at)))
    }

    /// `ClientObjDb_FindObject(id, bucket)`: none for an id without a bit
    /// under 0x3fffffff; bucket 0 searches buckets 1, 4, 5, 6, 7 and 2 in
    /// that order, any other bucket only itself. The first in link order
    /// wins.
    #[must_use]
    pub fn find(&self, id: u32, bucket: u32) -> Option<(GameobjKey, &ClientObject)> {
        if id & ID_MASK == 0 {
            return None;
        }
        if bucket != 0 {
            return self.find_in(ClientObjectKind::from_bucket(bucket)?, |o| o.id == id);
        }
        [
            ClientObjectKind::Ship,
            ClientObjectKind::Guided,
            ClientObjectKind::Mine,
            ClientObjectKind::CounterMeasure,
            ClientObjectKind::Loot,
            ClientObjectKind::Solar,
        ]
        .into_iter()
        .find_map(|kind| self.find_in(kind, |o| o.id == id))
    }

    /// `ClientObjDb_FindEqObjByVibeId(vibe, bucket)`: the same id gate;
    /// bucket 0 the ship, else the solar, whose `CEqObj` vibe is `vibe`;
    /// any other bucket that bucket's object whose id is `vibe`.
    #[must_use]
    pub fn find_eq_obj_by_vibe(
        &self,
        view: &dyn ObjectView,
        vibe: u32,
        bucket: u32,
    ) -> Option<(GameobjKey, &ClientObject)> {
        if vibe & ID_MASK == 0 {
            return None;
        }
        if bucket != 0 {
            return self.find_in(ClientObjectKind::from_bucket(bucket)?, |o| o.id == vibe);
        }
        let matches = |o: &ClientObject| {
            view.pose(o)
                .and_then(|p| p.vibe)
                .is_some_and(|v| u32::from_ne_bytes(v.to_ne_bytes()) == vibe)
        };
        self.find_in(ClientObjectKind::Ship, matches)
            .or_else(|| self.find_in(ClientObjectKind::Solar, matches))
    }

    /// `ClientObjDb_FindByCObject`: the game object wrapping the world's
    /// object, in the bucket its class selects.
    #[must_use]
    pub fn find_by_handle(
        &self,
        kind: ObjectKind,
        handle: ObjHandle,
    ) -> Option<(GameobjKey, &ClientObject)> {
        self.find_in(ClientObjectKind::of(kind)?, |o| o.handle == Some(handle))
    }

    fn find_in(
        &self,
        kind: ClientObjectKind,
        mut pred: impl FnMut(&ClientObject) -> bool,
    ) -> Option<(GameobjKey, &ClientObject)> {
        self.buckets[kind.index()]
            .iter()
            .find(|(_, o)| pred(o))
            .map(|(k, o)| (*k, o))
    }

    /// `ClientObjDb_GetKindHead` and the `ListNext` chain: one bucket in
    /// link order.
    pub fn bucket(
        &self,
        kind: ClientObjectKind,
    ) -> impl Iterator<Item = (GameobjKey, &ClientObject)> {
        self.buckets[kind.index()].iter().map(|(k, o)| (*k, o))
    }

    /// Every object, bucket 1 to 10, each in link order (the walk of the
    /// position queries).
    pub fn iter(&self) -> impl Iterator<Item = (GameobjKey, &ClientObject)> {
        self.buckets.iter().flatten().map(|(k, o)| (*k, o))
    }

    /// `ClientObjDb_GetRegisteredCount`.
    #[must_use]
    pub fn len(&self) -> usize {
        self.buckets.iter().map(Vec::len).sum()
    }

    /// True when none is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `ClientObjDb_GetSolarCount`.
    #[must_use]
    pub fn solar_count(&self) -> usize {
        self.buckets[ClientObjectKind::Solar.index()].len()
    }

    /// `ClientObjDb_TryGetWorldPosById`: the first object, bucket order,
    /// with a `CObject` and the id; none for id 0.
    #[must_use]
    pub fn world_pos_by_id(&self, view: &dyn ObjectView, id: u32) -> Option<Vector> {
        if id == 0 {
            return None;
        }
        self.iter()
            .filter(|(_, o)| o.id == id)
            .find_map(|(_, o)| view.pose(o))
            .map(|p| p.position)
    }

    /// `ClientObjDb_TryGetWorldPosByArchetypeId`: the same by archetype.
    #[must_use]
    pub fn world_pos_by_archetype(&self, view: &dyn ObjectView, archetype: u32) -> Option<Vector> {
        if archetype == 0 {
            return None;
        }
        self.iter()
            .filter(|(_, o)| o.archetype == archetype)
            .find_map(|(_, o)| view.pose(o))
            .map(|p| p.position)
    }

    /// `ClientObjDb_TryGetSolarWorldPosByIndex`: the `index`th solar with a
    /// `CObject`, in link order.
    #[must_use]
    pub fn solar_world_pos_by_index(&self, view: &dyn ObjectView, index: usize) -> Option<Vector> {
        self.bucket(ClientObjectKind::Solar)
            .filter_map(|(_, o)| view.pose(o))
            .nth(index)
            .map(|p| p.position)
    }

    /// The large-solar list (`ClientObjDb_LargeSolarFirst`/`Next`), in
    /// registration order.
    #[must_use]
    pub fn large_solars(&self) -> &[GameobjKey] {
        &self.large_solars
    }

    /// `ClientObjDb_IsLargeSolar`.
    #[must_use]
    pub fn is_large_solar(&self, key: GameobjKey) -> bool {
        self.large_solars.contains(&key)
    }

    /// The spatial partition's entries; `None` while there is none.
    #[must_use]
    pub fn spatial(&self) -> Option<&[SpatialEntry]> {
        self.spatial.as_ref().map(|p| p.entries.as_slice())
    }

    /// `ClientObjDb_FreeSpatial` (`StarSysLoadIni`'s entry).
    pub fn free_spatial(&mut self) {
        self.spatial = None;
    }

    /// `ClientObjDb_RebuildSpatial` (`StarSysLoadIni`'s exit): with no
    /// solar the partition is only emptied; otherwise it is made and holds
    /// every solar whose `get_type` succeeds with a bit of 0xfdff, in link
    /// order.
    pub fn rebuild_spatial(&mut self, view: &dyn ObjectView) {
        if let Some(spatial) = self.spatial.as_mut() {
            *spatial = ClientPartition::default();
        }
        if self.solar_count() == 0 {
            return;
        }
        let entries = self
            .bucket(ClientObjectKind::Solar)
            .filter_map(|(key, o)| {
                let p = view.pose(o)?;
                (p.type_bits? & TYPE_SPATIAL != 0).then_some(SpatialEntry {
                    key,
                    position: p.position,
                    radius: p.radius,
                })
            })
            .collect::<Vec<_>>();
        self.spatial
            .get_or_insert_with(ClientPartition::default)
            .add_array(entries);
    }

    /// The order `ClientObjDb_UpdateAll` (`client_objdb.cpp:489`) updates
    /// the objects in: buckets 1, 3, 4, 5 and 6 in link order, the solars,
    /// then buckets 10, 7, 8 and 9. The solars are updated only while the
    /// partition is up: those it finds within [`SPATIAL_UPDATE_RADIUS`] of
    /// the listener's camera in its own order, the large ones left out,
    /// then every large solar. Without a camera, which the reference does
    /// not test, all the partition's solars go in the order they were
    /// added.
    #[must_use]
    pub fn update_order(&self) -> Vec<GameobjKey> {
        let link = |kind: ClientObjectKind| self.bucket(kind).map(|(k, _)| k);
        let mut order: Vec<GameobjKey> = UPDATED_FIRST.into_iter().flat_map(link).collect();
        if let Some(spatial) = &self.spatial {
            let near: Vec<GameobjKey> = match self.listener {
                Some(at) => spatial.fill(at, SPATIAL_UPDATE_RADIUS).collect(),
                None => spatial.entries.iter().map(|e| e.key).collect(),
            };
            order.extend(near.into_iter().filter(|&k| !self.is_large_solar(k)));
            order.extend(&self.large_solars);
        }
        order.extend(UPDATED_LAST.into_iter().flat_map(link));
        order
    }

    /// `ClientObjDb_ClearExcept(keep)`: every object not in `keep` removed,
    /// the large-solar list emptied and the partition freed.
    pub fn clear_except(&mut self, keep: &[GameobjKey]) {
        for list in &mut self.buckets {
            let gone = list.iter().map(|(k, _)| *k).filter(|k| !keep.contains(k));
            self.gone.extend(gone);
            list.retain(|(k, _)| keep.contains(k));
        }
        self.attitude_cache.retain(keep);
        self.light_seeds.retain(|k, _| keep.contains(k));
        self.own_nebulae.retain(|k, _| keep.contains(k));
        self.done.retain(|k| keep.contains(k));
        self.large_solars.clear();
        self.free_spatial();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_attitude_cache_refreshes_soon_after_construction_then_every_ninth_call() {
        let cache = AttitudeCache::default();
        let key = GameobjKey(7);
        // The constructor's -1: refreshed, then kept for one call.
        assert_eq!(cache.get(key, -1), -1);
        assert_eq!(cache.get(key, 0), -1);
        // Refreshed, then kept for eight calls.
        assert_eq!(cache.get(key, 0), 0);
        for _ in 0..8 {
            assert_eq!(cache.get(key, 1), 0);
        }
        assert_eq!(cache.get(key, 1), 1);
        // A copy keeps its own state; a share is the cache.
        let copy = cache.clone();
        let shared = cache.share();
        assert_eq!(shared.get(key, -1), 1);
        assert_eq!(copy.0.borrow().get(&key), Some(&(8, 1)));
        assert_eq!(cache.0.borrow().get(&key), Some(&(7, 1)));
        cache.forget(key);
        assert_eq!(shared.get(key, -1), -1);
    }

    /// A view of fixed poses by id.
    struct Poses(Vec<(u32, ObjectPose)>);

    impl ObjectView for Poses {
        fn pose(&self, o: &ClientObject) -> Option<ObjectPose> {
            self.0.iter().find(|(id, _)| *id == o.id).map(|(_, p)| *p)
        }
    }

    fn pose(x: f32, radius: f32, type_bits: u32, vibe: i32) -> ObjectPose {
        ObjectPose {
            position: Vector { x, y: 0.0, z: 0.0 },
            orientation: Matrix::default(),
            radius,
            type_bits: Some(type_bits),
            vibe: Some(vibe),
        }
    }

    fn object(id: u32, kind: ClientObjectKind) -> ClientObject {
        ClientObject {
            id,
            kind,
            archetype: id + 1000,
            handle: None,
            remote_physics: false,
        }
    }

    /// Two spherical nebulae of radius 1000 that overlap between 0 and
    /// 1000, each 100 deep at its edge.
    fn overlapping() -> Vec<SpaceNebula> {
        [0.0, 1000.0]
            .map(|x| {
                let mut zone = game_sim::data::zone::Zone::new(0);
                zone.shape = game_sim::data::zone::ZoneShape::Sphere;
                zone.size = Vector::new(1000.0, 1000.0, 1000.0);
                zone.pos = Vector::new(x, 0.0, 0.0);
                SpaceNebula::new(zone, 100.0, 0.0)
            })
            .into()
    }

    const ON: FieldOptions = FieldOptions {
        effects: true,
        nebula: true,
    };

    /// PT292: `FClientShipGameobj::Slot1b8`. A ship looks once its clock,
    /// begun at its constructor's draw, passes 1 s, and keeps the nebula it
    /// was in where two overlap; none in the jump tunnel.
    #[test]
    fn a_ship_looks_for_its_nebula_once_a_second() {
        let list = overlapping();
        let at = |x| Poses(vec![(1, pose(x, 5.0, 1, 0))]);
        let mut db = ClientObjects {
            ship_clock: 0.25,
            ..ClientObjects::default()
        };
        let ship = db.register(object(1, ClientObjectKind::Ship), &at(1500.0));
        assert_eq!(db.ship_clock, 0.0, "taken by the ship");
        let mut step = |x: f32, dt: f32, tunnel: bool| {
            db.update_nebulae(&at(x), &list, ON, None, &|_| tunnel, dt);
            db.own_nebula(ship, &list, ON)
        };
        assert_eq!(step(1500.0, 0.75, false), (None, 0.0), "at 1 s, not past");
        assert_eq!(step(1500.0, 0.25, false), (Some(1), 1.0));
        // Kept between the looks, whatever the ship does.
        assert_eq!(step(5000.0, 0.5, false), (Some(1), 1.0));
        // Then the kept nebula goes first: the list's order alone answers
        // the other.
        assert_eq!(step(500.0, 0.5, false), (Some(1), 1.0));
        assert_eq!(find_nebula(&list, ON, [500.0, 0.0, 0.0], None).0, Some(0));
        assert_eq!(step(500.0, 0.0, true), (None, 0.0), "in the tunnel");
        assert_eq!(step(500.0, 1.0, false), (Some(0), 1.0));
    }

    /// The player's ship looks each half second, each tenth while partly in
    /// a nebula, and at once after a system's change (`Slot190`).
    #[test]
    fn the_players_ship_looks_more_often() {
        let list = overlapping();
        let at = |x| Poses(vec![(1, pose(x, 5.0, 1, 0))]);
        let mut db = ClientObjects::default();
        let ship = db.register(object(1, ClientObjectKind::Ship), &at(0.0));
        let step = |db: &mut ClientObjects, x: f32, dt: f32| {
            db.update_nebulae(&at(x), &list, ON, Some(ship), &|_| false, dt);
            db.own_nebula(ship, &list, ON)
        };
        assert_eq!(step(&mut db, -950.0, 0.5), (None, 0.0));
        assert_eq!(step(&mut db, -950.0, 0.0625), (Some(0), 0.5));
        assert_eq!(step(&mut db, -925.0, 0.0625), (Some(0), 0.75), "past 0.1 s");
        assert_eq!(step(&mut db, -500.0, 0.0625), (Some(0), 0.75));
        assert_eq!(step(&mut db, -500.0, 0.0625), (Some(0), 1.0));
        assert_eq!(step(&mut db, 5000.0, 0.25), (Some(0), 1.0), "half a second");
        db.forget_nebula(ship);
        assert_eq!(db.own_nebula(ship, &list, ON), (None, 0.0));
        assert_eq!(step(&mut db, 1500.0, 0.0), (Some(1), 1.0));
    }

    /// `ProjectileLazyNebula`: a missile looks in its first update only; a
    /// solar keeps what it found where it was made, before the list of
    /// nebulae is there too; an asteroid has none.
    #[test]
    fn the_other_objects_look_once() {
        let list = overlapping();
        let at = |x| Poses((1..=3).map(|id| (id, pose(x, 5.0, 1, 0))).collect());
        let mut db = ClientObjects::default();
        let [missile, solar, rock] = [
            (1, ClientObjectKind::Guided),
            (2, ClientObjectKind::Solar),
            (3, ClientObjectKind::Asteroid),
        ]
        .map(|(id, kind)| db.register(object(id, kind), &at(-500.0)));
        let own =
            |db: &ClientObjects| [missile, solar, rock].map(|key| db.own_nebula(key, &list, ON).0);
        assert_eq!(own(&db), [None, Some(0), None]);
        db.update_nebulae(&at(1500.0), &list, ON, None, &|_| false, 0.0);
        assert_eq!(own(&db), [Some(1), Some(0), None]);
        db.update_nebulae(&at(-500.0), &list, ON, None, &|_| false, 5.0);
        assert_eq!(own(&db), [Some(1), Some(0), None]);
        db.unregister(missile);
        assert_eq!(own(&db), [None, Some(0), None]);
    }

    #[test]
    fn the_finders_search_the_cpp_buckets_in_order() {
        let view = Poses(vec![
            (40, pose(4.0, 300.0, 1, 7)),
            (11, pose(1.0, 5.0, 1, 7)),
        ]);
        let mut db = ClientObjects::default();
        let solar = db.register(object(40, ClientObjectKind::Solar), &view);
        let loot = db.register(object(40, ClientObjectKind::Loot), &view);
        let ship = db.register(object(11, ClientObjectKind::Ship), &view);
        // Bucket 0: loot (7) is searched before solars (2).
        assert_eq!(db.find(40, 0).map(|(k, _)| k), Some(loot));
        assert_eq!(db.find(40, 2).map(|(k, _)| k), Some(solar));
        assert!(db.find(11, 2).is_none() && db.find(11, 11).is_none());
        assert!(db.find(0x4000_0000, 0).is_none());
        // The vibe: the ship before the solar; a bucket compares the id.
        assert_eq!(
            db.find_eq_obj_by_vibe(&view, 7, 0).map(|(k, _)| k),
            Some(ship)
        );
        assert_eq!(
            db.find_eq_obj_by_vibe(&view, 40, 2).map(|(k, _)| k),
            Some(solar)
        );
        assert_eq!(db.world_pos_by_id(&view, 40).map(|p| p.x), Some(4.0));
        assert_eq!(
            db.world_pos_by_archetype(&view, 1011).map(|p| p.x),
            Some(1.0)
        );
        assert_eq!(db.len(), 3);
        assert_eq!(db.iter().next().map(|(k, _)| k), Some(ship));
    }

    #[test]
    fn large_solars_and_the_partition_follow_the_load() {
        let view = Poses(vec![
            (1, pose(0.0, 300.0, 1, -1)),
            (2, pose(0.0, 300.0, 0x80, -1)),
            (3, pose(0.0, 100.0, 0x200, -1)),
        ]);
        let mut db = ClientObjects::default();
        // StarSysLoadIni: freed at the start, solars registered, rebuilt.
        db.free_spatial();
        let keys: Vec<_> = (1..=3)
            .map(|id| db.register(object(id, ClientObjectKind::Solar), &view))
            .collect();
        assert!(db.spatial().is_none());
        assert_eq!(db.large_solars(), &keys[..1]);
        db.rebuild_spatial(&view);
        // 0x200 alone is outside 0xfdff.
        let spatial: Vec<_> = db.spatial().unwrap().iter().map(|e| e.key).collect();
        assert_eq!(spatial, keys[..2]);
        assert_eq!(db.unregister(keys[0]).map(|o| o.id), Some(1));
        assert!(db.large_solars().is_empty());
        assert_eq!(db.spatial().unwrap().len(), 1);
        db.clear_except(&[keys[2]]);
        assert_eq!(db.len(), 1);
        assert!(db.spatial().is_none());
        assert_eq!(
            db.solar_world_pos_by_index(&view, 0).map(|p| p.x),
            Some(0.0)
        );
    }

    /// `ClientObjDb_UpdateAll`: the solars after the ships and before the
    /// loot, only while there is a partition, near the camera only, in the
    /// partition's order, the large ones last.
    #[test]
    fn the_solars_are_updated_in_the_partitions_order_near_the_camera() {
        let view = Poses(vec![
            (1, pose(0.0, 300.0, 1, -1)),
            (2, pose(100.0, 50.0, 0x80, -1)),
            (3, pose(200.0, 50.0, 0x80, -1)),
            (4, pose(300.0, 50.0, 0x80, -1)),
            (5, pose(10_060.0, 50.0, 0x80, -1)),
            (6, pose(10_040.0, 50.0, 0x80, -1)),
            (7, pose(90_000.0, 300.0, 1, -1)),
        ]);
        let mut db = ClientObjects::default();
        let loot = db.register(object(20, ClientObjectKind::Loot), &view);
        let ship = db.register(object(21, ClientObjectKind::Ship), &view);
        let s: Vec<_> = (1..=7)
            .map(|id| db.register(object(id, ClientObjectKind::Solar), &view))
            .collect();
        assert_eq!(db.update_order(), [ship, loot], "no partition");
        db.rebuild_spatial(&view);
        let all = [ship, s[1], s[2], s[3], s[4], s[5], s[0], s[6], loot];
        assert_eq!(db.update_order(), all, "no camera");
        db.listener = Some(Vector::ZERO);
        let near = [ship, s[1], s[2], s[3], s[5], s[0], s[6], loot];
        assert_eq!(db.update_order(), near, "the fifth is out of reach");
        // A removed solar's place goes to the partition's last.
        db.unregister(s[6]);
        db.unregister(s[1]);
        let after = [ship, s[5], s[2], s[3], s[0], loot];
        assert_eq!(db.update_order(), after);
    }

    #[test]
    fn the_watch_list_adds_once_removes_on_unwatch_and_on_unregister() {
        let mut db = ClientObjects::default();
        let key = db.register(
            ClientObject {
                id: 7,
                kind: ClientObjectKind::Ship,
                archetype: 0,
                handle: None,
                remote_physics: false,
            },
            &(),
        );
        db.set_watch_listed(7, 1);
        db.set_watch_listed(7, 1);
        db.set_watch_listed(9, 1);
        assert_eq!(db.watch_list, [7, 9]);
        db.set_watch_listed(9, 0);
        assert_eq!(db.watch_list, [7]);
        assert!(db.watch_listed.contains(&7) && !db.watch_listed.contains(&9));
        db.unregister(key);
        assert!(db.watch_list.is_empty() && db.watch_listed.is_empty());
    }
}
