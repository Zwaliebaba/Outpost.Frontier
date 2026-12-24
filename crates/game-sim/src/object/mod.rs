//! The space object model (work package P2.4): `CObject` to `CShip`,
//! `CSolar`, the projectiles, loot and asteroids of
//! `CppSource/Common/common_c*.cpp`, as decision record 0001 lays it out.
//!
//! * [`arena`]: the arena with generational handles; a handle to a reaped
//!   object resolves to `None` (points 1 and 4).
//! * [`Object`]: one world object: its [`ObjectKind`] (the C++ class), the
//!   shared components ([`EngineObject`], [`Physical`], [`Simple`],
//!   [`Equipped`]) and the per-kind data ([`KindData`]). The class masks
//!   stay as constants ([`class`]) for the data and the wire.
//! * [`world`]: the [`World`]: every loaded system's objects, the id map,
//!   deferred destruction, the update loop in the server's list order, the
//!   physics controller hook, the headless scene, and the typed inspection
//!   and command APIs ([`inspect`]) that replace `IObjInspect` and
//!   `IObjAffect`.
//! * [`ship`], [`solar`], [`projectile`], [`loot`], [`asteroid`]: the
//!   per-kind state and updates.
//! * [`damage`]: hit points, `DamageList`, collision groups (`CArchGroup`)
//!   and the damage application of munition hits and collisions.
//! * [`csys`]: frame helpers (`LookMatrix`, `RandomVector`).
//!
//! The behaviour manager (AI, P2.5) plugs in through
//! [`world::BehaviorHook`], called where `CEqObj::update` calls
//! `UpdateBehaviorTick`.

// The reference's x87 comparisons send unordered operands (NaN) to one
// side; the port spells each outcome as the comparison that is true exactly
// when the reference takes that side, which needs negated comparisons
// (as `neuron-core::physics` does).
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod anim;
pub mod arena;
pub mod asteroid;
pub mod bounds;
pub mod csys;
pub mod damage;
pub mod field;
pub mod inspect;
pub mod loot;
pub mod projectile;
pub mod ship;
pub mod solar;
pub mod world;

use std::collections::BTreeSet;

use neuron_core::math::{Matrix, Vector};
use neuron_core::physics::{BodyHandle, ControllerHandle};
use neuron_core::scene::InstanceId;

use crate::equip::EquipManager;

pub use arena::{Arena, ObjHandle};
pub use damage::{ArchGroup, DamageCause, DamageEntry, DamageList};
pub use inspect::{Command, CommandResult, Inspect};
pub use world::{DoorNotice, World, WorldEvent};

/// The class masks (`CObject::Class`, `include/common_cobject.h:165`). An
/// "is-a" test is `(class & mask) == mask`.
pub mod class {
    /// `ClassObject`.
    pub const OBJECT: u32 = 1;
    /// `ClassSimple`.
    pub const SIMPLE: u32 = 0x03;
    /// `ClassEqObj`.
    pub const EQ_OBJ: u32 = 0x103;
    /// `ClassMine`.
    pub const MINE: u32 = 0x0f;
    /// `ClassCounterMeasure`.
    pub const COUNTER_MEASURE: u32 = 0x17;
    /// `ClassBeam`.
    pub const BEAM: u32 = 0x67;
    /// `ClassGuided`.
    pub const GUIDED: u32 = 0xa7;
    /// `ClassSolar`.
    pub const SOLAR: u32 = 0x303;
    /// `ClassShip`.
    pub const SHIP: u32 = 0x503;
    /// `ClassLoot`.
    pub const LOOT: u32 = 0x803;
    /// `ClassAsteroid`.
    pub const ASTEROID: u32 = 0x1003;
    /// `ClassEquipmentObj`.
    pub const EQUIPMENT_OBJ: u32 = 0x2001;
    /// `ClassDynamicAsteroid`.
    pub const DYNAMIC_ASTEROID: u32 = 0x4001;
    /// The projectiles (`CProjectile`): the three low bits, which make the
    /// physics leave a body after its first contact.
    pub const PROJECTILE: u32 = 0x07;
}

/// The `update` flags (`CObject::UPDATE_DEFAULT` and friends).
pub mod update_flags {
    /// `NO_DYNAMICS`.
    pub const NO_DYNAMICS: u32 = 0x01;
    /// `NO_SCANNER`.
    pub const NO_SCANNER: u32 = 0x04;
    /// `NO_BEHAVIOR`.
    pub const NO_BEHAVIOR: u32 = 0x08;
    /// `NO_ACTIONS`.
    pub const NO_ACTIONS: u32 = 0x10;
    /// `NO_COUNTERMEASURE_AI`.
    pub const NO_COUNTERMEASURE_AI: u32 = 0x20;
    /// `UPDATE_DUMB`.
    pub const UPDATE_DUMB: u32 = 0x3d;
    /// The port's own: the update is the client's (`GameobjOwnerUpdate`),
    /// which for a missile, a mine and a counter-measure is
    /// `CProjectile::update` alone. Their end, their fuse and their steering
    /// are the server's wrappers' (`Guided::update` and the others').
    pub const CLIENT: u32 = 0x8000_0000;
}

/// The concrete classes `CObject::Alloc` builds. `CMunition` and
/// `CProjectile` are abstract in the reference (no class value creates
/// them), so their shared state is [`projectile::Projectile`] inside the
/// kinds that derive from them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    /// `CShip` (0x503).
    Ship,
    /// `CSolar` (0x303).
    Solar,
    /// `CLoot` (0x803).
    Loot,
    /// `CBeam` (0x67): unguided munitions, moved as rays.
    Beam,
    /// `CGuided` (0xa7): missiles.
    Guided,
    /// `CMine` (0x0f).
    Mine,
    /// `CCounterMeasure` (0x17).
    CounterMeasure,
    /// `CAsteroid` (0x1003).
    Asteroid,
    /// `CDynamicAsteroid` (0x4001).
    DynamicAsteroid,
    /// `CEquipmentObj` (0x2001): the body of physically attached equipment.
    EquipmentObject,
    /// A plain `CObject` (1): a piece of debris (decision O63).
    Object,
}

impl ObjectKind {
    /// The class mask.
    #[must_use]
    pub fn class(self) -> u32 {
        match self {
            Self::Ship => class::SHIP,
            Self::Solar => class::SOLAR,
            Self::Loot => class::LOOT,
            Self::Beam => class::BEAM,
            Self::Guided => class::GUIDED,
            Self::Mine => class::MINE,
            Self::CounterMeasure => class::COUNTER_MEASURE,
            Self::Asteroid => class::ASTEROID,
            Self::DynamicAsteroid => class::DYNAMIC_ASTEROID,
            Self::EquipmentObject => class::EQUIPMENT_OBJ,
            Self::Object => class::OBJECT,
        }
    }

    /// `(class & mask) == mask`.
    #[must_use]
    pub fn is(self, mask: u32) -> bool {
        self.class() & mask == mask
    }
}

/// `EngineObject` (0x4c bytes): the object's place on the engine instance
/// tree and its frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EngineObject {
    /// +0x04 the root instance (-1 is `None`).
    pub instance: Option<InstanceId>,
    /// +0x08 the orientation.
    pub orientation: Matrix,
    /// +0x2c the world position.
    pub position: Vector,
    /// +0x38 the centred radius of an object without an instance; one with
    /// an instance has its root's ([`World::centered_radius`]), so read
    /// that.
    pub radius: f32,
    /// +0x3c its centre.
    pub radius_center: Vector,
    /// +0x48 the instance flags.
    pub instance_flags: u32,
}

impl Default for EngineObject {
    fn default() -> Self {
        Self {
            instance: None,
            orientation: Matrix::IDENTITY,
            position: Vector::ZERO,
            radius: 0.0,
            radius_center: Vector::ZERO,
            instance_flags: 0,
        }
    }
}

/// A `CObject::PartMap` entry: a part and its instance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartMapEntry {
    /// The part id (the instance name's CRC).
    pub part_id: u32,
    /// The instance.
    pub instance: Option<InstanceId>,
    /// The part is a shield's.
    pub shield_part: bool,
}

/// The physical part of `CObject` (+0x50..+0x84).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Physical {
    /// +0x50 the physics system id.
    pub system: u32,
    /// +0x54 the body, `None` when not physical.
    pub body: Option<BodyHandle>,
    /// +0x64 the part map.
    pub part_map: Vec<PartMapEntry>,
    /// +0x74 the control mode.
    pub control_mode: i32,
    /// The part ids the body's ledges carry (the surface manager's filter
    /// hides those the part map lacks).
    pub ledge_parts: Vec<u32>,
    /// The registered force controllers of the object and its equipment.
    pub controllers: Vec<(world::ControllerRef, ControllerHandle, u64)>,
    /// The body's surface mass centre in object space (the surface
    /// manager's `get_mass_center`, which `PhySys::GetCenterOfMass`
    /// reads whether or not the core is pinned to the origin).
    pub mass_center: [f32; 3],
    /// The free (`!fxd`) parts `BuildIVP_Real` made objects of their own
    /// (a solar's, held by golems; D122).
    pub free_parts: Vec<FreePart>,
    /// How far the objects on a solar reach from its mass centre, for its
    /// physical radius (`CSolar::cache_physical_props`); 0 for any other
    /// object.
    pub reach: f32,
}

/// A free part of a compound (`PhySys_BuildInstanceIVP_Real`): in the
/// reference a `CObject` of class 1 with its own body and a golem holding
/// it at the instance's frame; here the body and the part map entries the
/// part took from its owner, kept on the owner (D122).
#[derive(Clone, Debug, PartialEq)]
pub struct FreePart {
    /// The part's body.
    pub body: BodyHandle,
    /// Its key ([`free_part_key`]).
    pub key: u64,
    /// The part map of the part's object: its own part first, then the
    /// fixed parts below it.
    pub part_map: Vec<PartMapEntry>,
    /// Its surface's mass centre in the part's space.
    pub mass_center: [f32; 3],
}

/// The generation the body keys of free parts carry: no object handle has
/// it, so a free part's key is no object's; [`world::World::free_part`]
/// finds the part.
pub const FREE_PART_GENERATION: u32 = u32::MAX;

/// The body key of the `serial`-th free part.
#[must_use]
pub const fn free_part_key(serial: u32) -> u64 {
    ((FREE_PART_GENERATION as u64) << 32) | serial as u64
}

/// `CObject::ClassObject`, the class of a free part's object.
pub const FREE_PART_CLASS: u32 = 1;

/// `CSimple` (0x9c..0xe4).
#[derive(Clone, Debug, PartialEq)]
pub struct Simple {
    /// +0xa0 bit 0: targetable.
    pub targetable: bool,
    /// +0xa4 the smallest physical zone the object is in (its nickname).
    pub zone: Option<u32>,
    /// That zone's drag modifier (`IZone::GetDragModifier`).
    pub zone_drag: Option<f32>,
    /// That zone's interference (`IZone::GetInterference`), 0 without one.
    pub zone_interference: f32,
    /// +0xa8 (`ScannerInterference`) the immersion in that zone. What a
    /// scanner loses is [`Simple::scanner_interference`].
    pub zone_immersion: f32,
    /// +0xac the system whose object database holds it.
    pub system: Option<u32>,
    /// +0xb0 the object id.
    pub id: u32,
    /// +0xb4 the owning player.
    pub owner_player: u32,
    /// +0xb8 the hit points.
    pub hit_pts: f32,
    /// The archetype's hit points (`get_max_hit_pts`).
    pub max_hit_pts: f32,
    /// +0xbc the attached damage objects by name (`AttachedDamageObjs`).
    pub attached_damage_objs: BTreeSet<Vec<u8>>,
    /// +0xd0 the cached centre of mass.
    pub cached_center: Vector,
    /// +0xdc the cached radius, -1 until cached.
    pub cached_radius: f32,
    /// +0xe0 the type bits (the archetype's `OBJECT_TYPE`).
    pub type_bits: u32,
}

impl Default for Simple {
    fn default() -> Self {
        Self {
            targetable: true,
            zone: None,
            zone_drag: None,
            zone_interference: 0.0,
            zone_immersion: 0.0,
            system: None,
            id: 0,
            owner_player: 0,
            hit_pts: 0.0,
            max_hit_pts: 0.0,
            attached_damage_objs: BTreeSet::new(),
            cached_center: Vector::ZERO,
            cached_radius: -1.0,
            type_bits: 0,
        }
    }
}

impl Simple {
    /// `get_relative_health`, unrounded.
    #[must_use]
    pub fn relative_health(&self) -> f64 {
        f64::from(self.hit_pts) / f64::from(self.max_hit_pts)
    }

    /// `CSimple::get_scanner_interference`: the zone's interference, where
    /// it has any, times the immersion; 1 from there on up and for a NaN.
    #[must_use]
    pub fn scanner_interference(&self) -> f32 {
        let mut result = 0.0f32;
        if self.zone_interference > 0.0 {
            result = (f64::from(self.zone_interference) * f64::from(self.zone_immersion)) as f32;
        }
        if result < 1.0 { result } else { 1.0 }
    }
}

/// A docking point (`CEqObj::DockAnimInfo` with its archetype sphere).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DockingPoint {
    /// The sphere's hardpoint.
    pub hardpoint: Vec<u8>,
    /// Its radius.
    pub radius: f32,
    /// Its dock type.
    pub dock_type: u32,
    /// The animation's name.
    pub anim: Vec<u8>,
    /// +0x00 the point is active (`CEqObj::activate`): its animation opens.
    pub active: bool,
    /// +0x04 the animation's playback (`PlayScript` of the name at spawn,
    /// `init_docking_points`); `None` for no name or one the archetype's
    /// script does not have (channel -1).
    pub playback: Option<anim::Playback>,
    /// +0x08 the playback's time at the last update
    /// (`update_docking_animations`).
    pub last_duration: f32,
    /// The same `PlayScript` in the world's animation mixer, whose joint
    /// channels move the parts (a station's bay door); the evaluations of
    /// `update_docking_animations` go to both, and `AnimDB::Add` puts it
    /// with the ambient playbacks, whose Phases D and E move the free
    /// parts' golems. `None` without a script or an instance.
    pub mixer: Option<u32>,
}

/// `CEqObj` (0xe4..0x1a4).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Equipped {
    /// +0xe4 the equipment.
    pub equipment: EquipManager,
    /// +0x104 the reputation group (-1 none).
    pub vibe: i32,
    /// +0x13c the voice.
    pub voice: u32,
    /// +0x110 the space costume (`SpaceCostume`).
    pub space_costume: crate::data::costume::Costume,
    /// +0x144 the collision groups.
    pub arch_groups: Vec<ArchGroup>,
    /// +0x15c the weapons are offline (`CELauncher::IsDisabled`).
    pub weapons_offline: bool,
    /// +0x160 the base the object docks in.
    pub docking_base: u32,
    /// +0x164 the base of its docking point.
    pub docking_point_base: u32,
    /// +0x180 the docking points.
    pub docking_points: Vec<DockingPoint>,
    /// +0x190 the control exclusion flags.
    pub control_exclusion: u32,
    /// +0x194 a behaviour manager is attached (P2.5 runs it through the
    /// world's hook).
    pub has_behavior: bool,
    /// A death fuse of the object is lit and not spent
    /// (`is_death_fuse_burning`, from the wrapper's fuse list:
    /// [`World::set_death_fuse_burning`]).
    pub death_fuse_burning: bool,
    /// +0x198 the power.
    pub power: f32,
    /// The explosion damage sphere in the object's space, once computed
    /// (`bExplosionDmgCached`, `ExplosionDmgRadius`, `ExplosionDmgCenter`).
    pub explosion_dmg_sphere: Option<(f32, Vector)>,
    /// +0x19c the maximum power (the power plants' capacity).
    pub max_power: f32,
    /// +0x1a0 the behaviour index without a manager (-1).
    pub behavior_index: i32,
    /// +0x140 the cloak percentage.
    pub cloak_percent: f32,
    /// The explosion bounding sphere cache.
    pub explosion_sphere: Option<(f32, Vector)>,
    /// +0xbc the hardpoints a damage object has been attached to
    /// (`is_damaged_obj_attached`, `attaching_damaged_obj`).
    pub attached_damage_objs: std::collections::BTreeSet<crate::data::string_cache::CacheString>,
}

/// The per-kind data.
#[derive(Clone, Debug, PartialEq)]
pub enum KindData {
    /// `CShip`.
    Ship(Box<ship::ShipData>),
    /// `CSolar`.
    Solar(Box<solar::SolarData>),
    /// `CLoot`.
    Loot(loot::LootData),
    /// `CBeam`.
    Beam(projectile::BeamData),
    /// `CGuided`.
    Guided(projectile::GuidedData),
    /// `CMine`.
    Mine(projectile::MineData),
    /// `CCounterMeasure`.
    CounterMeasure(projectile::CounterMeasureData),
    /// `CAsteroid`.
    Asteroid(asteroid::AsteroidData),
    /// `CDynamicAsteroid`.
    DynamicAsteroid(asteroid::DynamicAsteroidData),
    /// A plain `CObject`: nothing of its own.
    Object,
    /// `CEquipmentObj`: the owner and the item.
    EquipmentObject {
        /// The equipped object the item hangs on.
        owner: Option<ObjHandle>,
        /// The item's id.
        equip: crate::equip::SubObjId,
    },
}

/// One world object.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    /// The class.
    pub kind: ObjectKind,
    /// The archetype's nickname id (+0x88).
    pub archetype: u32,
    /// The archetype's mass (`get_mass` without a body).
    pub arch_mass: f32,
    /// `EngineObject`.
    pub engine: EngineObject,
    /// The physical part of `CObject`.
    pub physical: Physical,
    /// `CSimple`; every kind but the equipment object and the dynamic
    /// asteroid has one (theirs is unused).
    pub simple: Simple,
    /// `CEqObj` of ships and solars.
    pub equipped: Option<Box<Equipped>>,
    /// The kind's own data.
    pub data: KindData,
    /// Marked for the end-of-tick reap (decision record 0001, point 5).
    pub dead: bool,
    /// In transit between systems: the physics parameters
    /// `GameObject::leave_system` saved (decision record 0007, point 5).
    pub transit: Option<neuron_core::physics::CreateParms>,
}

impl Object {
    /// `set_hit_pts` (the virtual `CSimple::set_hit_pts`): the hull's hit
    /// points; a container that is its own contents, as a gun or a shield
    /// adrift is, gives them to the contents too (`CLoot::set_hit_pts`,
    /// `common_cloot.cpp:129`; PT260).
    pub fn set_hit_pts(&mut self, hit_pts: f32) {
        if let KindData::Loot(l) = &mut self.data
            && l.contents_arch == self.archetype
        {
            l.contents_hit_pts = hit_pts;
        }
        self.simple.hit_pts = hit_pts;
    }

    /// `is_targetable` (the virtual `CSimple::is_targetable`,
    /// `common_csimple.cpp:250`): bit 0 of +0xa0; an equipped object
    /// (`CEqObj::is_targetable`, `common_ceqobj.cpp:540`) also answers false
    /// once fully cloaked (`!(CloakPercent >= 1.0)`, true for a NaN).
    #[must_use]
    pub fn is_targetable(&self) -> bool {
        self.simple.targetable
            && self
                .equipped
                .as_deref()
                .is_none_or(|e| !(e.cloak_percent >= 1.0))
    }

    /// `(class & mask) == mask`.
    #[must_use]
    pub fn is(&self, mask: u32) -> bool {
        self.kind.is(mask)
    }

    /// The ship data, for a ship.
    #[must_use]
    pub fn as_ship(&self) -> Option<&ship::ShipData> {
        match &self.data {
            KindData::Ship(s) => Some(s),
            _ => None,
        }
    }

    /// The ship data, mutably.
    pub fn as_ship_mut(&mut self) -> Option<&mut ship::ShipData> {
        match &mut self.data {
            KindData::Ship(s) => Some(s),
            _ => None,
        }
    }

    /// The equipped part (`(class & 0x103) == 0x103`).
    #[must_use]
    pub fn as_equipped(&self) -> Option<&Equipped> {
        self.equipped.as_deref()
    }

    /// The equipped part, mutably.
    pub fn as_equipped_mut(&mut self) -> Option<&mut Equipped> {
        self.equipped.as_deref_mut()
    }

    /// `CEqObj::get_total_max_hit_pts`: the maximum hit points of the
    /// hull, of every item of the mask `0x1ee0` (cloak, cargo pods,
    /// thrusters, shield generators and the launchers) that is not
    /// destroyed, and of every collision group that is neither killed nor
    /// destroyed, each sum stored to a float. The hull's alone without
    /// equipment.
    #[must_use]
    pub fn total_max_hit_pts(&self) -> f32 {
        let mut total = self.simple.max_hit_pts;
        let Some(eq) = self.equipped.as_deref() else {
            return total;
        };
        for slot in eq.equipment.traverse(0x1ee0, false) {
            if let Some(e) = eq.equipment.get(slot) {
                total = (f64::from(total) + f64::from(e.max_hit_points())) as f32;
            }
        }
        let mut groups: Vec<&damage::ArchGroup> = eq.arch_groups.iter().collect();
        groups.sort_by_key(|g| g.id);
        for g in groups {
            if g.state == damage::GroupState::Alive {
                total = (f64::from(total) + g.max_hit_points()) as f32;
            }
        }
        total
    }

    /// The projectile part of the projectile kinds.
    #[must_use]
    pub fn as_projectile(&self) -> Option<&projectile::Projectile> {
        match &self.data {
            KindData::Beam(b) => Some(&b.projectile),
            KindData::Guided(g) => Some(&g.projectile),
            KindData::Mine(m) => Some(&m.projectile),
            KindData::CounterMeasure(c) => Some(&c.projectile),
            _ => None,
        }
    }

    /// The projectile part, mutably.
    pub fn as_projectile_mut(&mut self) -> Option<&mut projectile::Projectile> {
        match &mut self.data {
            KindData::Beam(b) => Some(&mut b.projectile),
            KindData::Guided(g) => Some(&mut g.projectile),
            KindData::Mine(m) => Some(&mut m.projectile),
            KindData::CounterMeasure(c) => Some(&mut c.projectile),
            _ => None,
        }
    }

    /// `inst_to_part`: the part of an instance, 0 when it has none.
    #[must_use]
    pub fn inst_to_part(&self, instance: Option<InstanceId>) -> u32 {
        self.physical
            .part_map
            .iter()
            .find(|p| p.instance == instance)
            .map_or(0, |p| p.part_id)
    }

    /// `part_to_inst`.
    #[must_use]
    pub fn part_to_inst(&self, part_id: u32) -> Option<InstanceId> {
        self.physical
            .part_map
            .iter()
            .find(|p| p.part_id == part_id)
            .and_then(|p| p.instance)
    }

    /// `is_shield_part`.
    #[must_use]
    pub fn is_shield_part(&self, part_id: u32) -> bool {
        self.physical
            .part_map
            .iter()
            .any(|p| p.part_id == part_id && p.shield_part)
    }

    /// `flag_part_as_shield`.
    pub fn flag_part_as_shield(&mut self, part_id: u32) -> bool {
        match self
            .physical
            .part_map
            .iter_mut()
            .find(|p| p.part_id == part_id)
        {
            Some(p) => {
                p.shield_part = true;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_masks_nest() {
        assert!(ObjectKind::Ship.is(class::EQ_OBJ));
        assert!(ObjectKind::Solar.is(class::EQ_OBJ));
        assert!(!ObjectKind::Loot.is(class::EQ_OBJ));
        assert!(ObjectKind::Beam.is(class::SIMPLE));
        assert!(ObjectKind::Guided.is(class::PROJECTILE));
        assert!(ObjectKind::Mine.is(class::PROJECTILE));
        assert!(!ObjectKind::EquipmentObject.is(class::SIMPLE));
        assert!(ObjectKind::Asteroid.is(class::SIMPLE));
    }

    #[test]
    fn a_scanner_loses_the_zones_interference_not_the_immersion() {
        let at = |zone_interference, zone_immersion| {
            Simple {
                zone_interference,
                zone_immersion,
                ..Simple::default()
            }
            .scanner_interference()
        };
        // Deep in a zone that only does damage, nothing is lost (PT117).
        assert_eq!(at(0.0, 1.0), 0.0);
        assert_eq!(at(-1.0, 1.0), 0.0);
        assert_eq!(at(0.5, 0.0), 0.0);
        assert_eq!(at(0.7, 1.0), 0.7);
        assert_eq!(at(0.5, 0.5), 0.25);
        // 1 at most, and for a NaN.
        assert_eq!(at(2.0, 0.75), 1.0);
        assert_eq!(at(0.5, f32::NAN), 1.0);
    }
}
