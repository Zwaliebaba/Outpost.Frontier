//! The [`World`] (decision records 0001 and 0002): every loaded system's
//! objects in one arena, the id → handle map, deferred destruction, the
//! update loop, the physics controller hook and the headless instance
//! tree.
//!
//! # The tick
//!
//! [`World::step`] runs `StarSystem_Update`'s sub-step loop
//! (`Server/IServerImpl.cpp:3812`): the step is cut into pieces of at most
//! 0.2 s outside single player, and each piece updates the object lists
//! in the server's order (ships, guided missiles, the solars near
//! players, loot, bullets, mines, counter-measures, asteroids), reaps the
//! objects marked dead, then, when the world steps physics on the server
//! side, moves the bullets, steps the physics system and processes its
//! collisions. Lists iterate in insertion order, as the C++ lists do.
//!
//! # References and lifetime
//!
//! Watchers and raw pointers of the C++ are [`ObjHandle`]s; a destroyed
//! object stays readable until the reap at the end of the tick, then its
//! handle reads as gone (decision record 0001, points 4 and 5).
//!
//! # Engine coupling
//!
//! The world owns a [`neuron_core::scene::Engine`] with the hardpoint
//! component. With assets ([`World::with_assets`]), objects get the
//! instance trees of their archetype files, so hardpoints (exhaust
//! nozzles, gun mounts, barrels) and part ids come from the data, and
//! bodies are built from the archetypes' `.sur` surfaces; without assets
//! every body is the default part and no hardpoint is found.

mod ai;
mod ambient;
mod animate;
mod cargo;
mod client_lights;
mod combat;
mod debris;
mod descs;
mod dynamic_asteroid;
mod fields;
mod guided;
mod jump;
mod land_action;
mod lane_action;
mod launch;
mod launch_action;
mod loot_drop;
mod mine;
mod phantom;
pub use ai::MotionState;
pub use guided::GuidedTrace;
mod sensors;
mod solar_partition;
mod solar_read;
mod spawn;
mod step;
mod transfer;
mod turret;

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use neuron_core::hash::name_crc32;
use neuron_core::id::ObjectIdAllocator;
use neuron_core::math::{Matrix, Transform, Vector};
use neuron_core::physics::{
    BodyHandle, Geometry, PhySysConstants, PhysicsSystems, PhysicsWorld, StepMode,
};
use neuron_core::rng::CrtRand;
use neuron_core::scene::{Engine, HardpointData, Hardpoints, InstanceId};
use neuron_core::sur::SurPart;
use neuron_core::vfs::{FsDesc, Host, UtfFileSystem, create_file_system};

use crate::data::archetype::root::Root;
use crate::data::config::GameData;
use crate::equip::{EquipEvent, SubObjId};

use super::{Arena, DamageList, ObjHandle, Object};

pub use ai::ManagerHook;
pub use animate::ActivateResult;
pub use cargo::{ScanResult, ScannedEquip};
pub use client_lights::{LightSeed, LightSwitch};
pub use combat::{Contact, EquipSeparation, GroupSeparation, InPlaceDetach, damage_sub_obj};
pub use land_action::LAND_SECONDS;
pub use launch_action::{LAUNCH_ACTION_CALLBACK, LAUNCH_COAST_TIME, LAUNCH_DECEL_TIME};
pub use sensors::{EquipStatus, EquipmentVal, equipment_val};
pub use solar_partition::SolarPartition;
pub(crate) use spawn::shield_status;
pub use spawn::{LootSpawn, ProjectileSpawn, ShipSpawn, SolarSpawn, SpawnError};
pub use step::{
    AiChange, ClientLaneSlot, DamageState, Hit, HitRule, NoServerHooks, ServerHooks, ServerRequest,
    TickServer,
};
pub use turret::TurretGeometry;

/// A force controller the world registered with the physics
/// (`PhySys::Controller::Register`): which object and which of its
/// controllers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ControllerRef {
    /// `CShip` itself (its `do_simulation_controller` does nothing).
    Ship,
    /// `CSteering`.
    Steering,
    /// `CNudgeEngine`.
    Nudge,
    /// `CStrafeEngine`.
    Strafe,
    /// An equipment item's controller (`CEEngine`, `CEThruster`).
    Equip(SubObjId),
    /// The server's `Guided` wrapper (a missile's motor, `arm`).
    Guided,
    /// The server's `Mine` wrapper (a seeking mine's push, `arm`).
    Mine,
    /// A ship's `JumpInAction` (the eased approach to its arrival point).
    JumpIn,
    /// A ship's `LaunchAction` (the path out of a docking ring).
    Launch,
    /// A ship's `LaneAction` (the transit of a trade lane).
    Lane,
    /// The client's `Action_JumpOut` (the move into the gate).
    JumpOut,
    /// The client's `Action_Land` (the run into a dock).
    Land,
}

/// The behaviour manager's tick (`IBehaviorManager::UpdateBehaviorTick`),
/// which P2.5 implements. The world calls it for each equipped object with
/// a behaviour from inside that object's update, where `CEqObj::update`
/// calls it; the hook issues commands through [`World::command`].
pub trait BehaviorHook {
    /// One behaviour tick of `object`.
    fn update_behavior_tick(&mut self, world: &mut World, object: ObjHandle, dt: f32);
}

/// What a door says to its object's wrapper (`INotify::notify`) as it
/// moves, for the client's (PT108).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorNotice {
    /// `CSolar::update_system_gate`: 0 the gate starts to open, 1 it is
    /// open, 2 it starts to close, 3 it is closed.
    Gate {
        /// The code.
        code: i32,
    },
    /// `DockAnimEnded`: a docking point starts to open or to close.
    Dock {
        /// Opening.
        open: bool,
    },
    /// `BayStateChanged`: the ship's bay doors start to open or to close.
    Bay {
        /// Opening.
        open: bool,
    },
}

/// Something that happened during a step, for the server and client sides
/// (and the scenario test) to read.
#[derive(Clone, Debug, PartialEq)]
pub enum WorldEvent {
    /// `GameObject::on_collision` of `a` against `b` and the collision
    /// damage it computed (`Collision::CalcCollisionDamage`).
    Collision {
        /// The reporting object's id.
        a: u32,
        /// The other object's id.
        b: u32,
        /// The relative speed.
        speed: f32,
        /// The damage applied to `b`.
        damage: f32,
    },
    /// `StarSystem::munition_collision`: a munition hit `target`.
    MunitionHit {
        /// The target's id.
        target: u32,
        /// The shooter's id.
        shooter: u32,
        /// The munition archetype.
        munition: u32,
        /// The sub-object hit.
        sub: SubObjId,
        /// The damage list before it was applied.
        damage: DamageList,
        /// The target's hull before the hit.
        hull_before: f32,
        /// The target's first shield before the hit: its id and hit points.
        shield_before: Option<(SubObjId, f32)>,
    },
    /// An object was destroyed.
    Destroyed {
        /// Its id.
        id: u32,
        /// The killer's id.
        killer: u32,
    },
    /// An equipment item notified its listeners.
    Equip {
        /// The owner's id.
        owner: u32,
        /// The item.
        equip: SubObjId,
        /// The event.
        event: EquipEvent,
    },
    /// `CShip::open_bay` or `close_bay` moved the doors
    /// (`notify(BayStateChanged, open)`).
    BayDoor {
        /// The ship's id.
        ship: u32,
        /// Opening.
        open: bool,
    },
    /// `CSolar::update_system_gate` notified (`notify(1, &code)`): 0 the
    /// gate starts to open, 1 it is open, 2 it starts to close, 3 closed.
    Gate {
        /// The gate's id.
        solar: u32,
        /// The code.
        code: i32,
    },
    /// `StarSystem::send_mine_explosion`: a field mine blew
    /// (`MedMine::update`).
    MineExplosion {
        /// The mine's id.
        mine: u32,
        /// The explosion's offset from the mine (its `explosion_offset`
        /// along the direction to the last ship that entered).
        offset: Vector,
    },
    /// `CEqObj::update_docking_animations` notified `DockAnimEnded`: a
    /// docking point's animation starts to open (`open`) or to close.
    DockAnim {
        /// The object's id.
        obj: u32,
        /// The docking point's index.
        index: usize,
        /// The flag: 1 when the point opens, 0 when it closes.
        open: bool,
    },
    /// A gun fired a bullet.
    Fired {
        /// The shooter's id.
        shooter: u32,
        /// The gun.
        equip: SubObjId,
        /// The projectile's id: 0 for a bullet, which has none.
        bullet: u32,
    },
    /// A ship's `JumpInAction` arrived (`IObjAffect::slot_74` with the
    /// system the ship is in).
    JumpInComplete {
        /// The ship's id.
        ship: u32,
        /// The system's id.
        system: u32,
    },
    /// A ship's `LaunchAction` completed (`IObjAffect::slot_70` with the
    /// object launched from).
    LaunchComplete {
        /// The ship's id.
        ship: u32,
        /// The id of the object it launched from.
        base: u32,
    },
}

/// `StarSystem_MpCollisionFilter` (`Server/server_classes.cpp:11409`): on
/// the multiplayer server a pair collides only when one side is a bullet or
/// a missile (`(ObjectClass & 0x27) == 0x27`); ships, solars, loot and the
/// rest pass through each other (the clients report those collisions).
fn mp_server_collision_filter(class_a: u32, class_b: u32) -> bool {
    class_a & 0x27 == 0x27 || class_b & 0x27 == 0x27
}

/// Marks the class of a body of this connection's for
/// [`client_collision_filter`]; no class has the bit.
const CLIENT_OWN: u32 = 1 << 31;

/// `StarSysCollisionFilter` (`Client/star_sys.cpp:532-566`): on a client of
/// a remote server a pair collides only when one side is a bullet or this
/// connection's object; the other clients and the server look after the
/// rest.
fn client_collision_filter(class_a: u32, class_b: u32) -> bool {
    client_paused_filter(class_a, class_b) || (class_a | class_b) & CLIENT_OWN != 0
}

/// [`client_collision_filter`] while the player's collisions are
/// suppressed: only a bullet's pairs.
fn client_paused_filter(class_a: u32, class_b: u32) -> bool {
    class_a & 0x67 == 0x67 || class_b & 0x67 == 0x67
}

/// How the world steps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldConfig {
    /// Single player (`SinglePlayer()`): the mass centre is not pinned,
    /// the server's sub-step is the whole frame, and the launcher fate
    /// exception does not apply.
    pub single_player: bool,
    /// The physics stepping (`PhysicalSystem::Update`'s mode).
    pub step_mode: StepMode,
    /// [`World::step`] steps the physics inside the server's sub-step loop
    /// (the multiplayer server, and the scenario harness). A single-player
    /// client steps it in its own frame ([`World::step_physics`]).
    pub server_physics: bool,
    /// The seed of the CRT random generator (`srand`).
    pub seed: u32,
    /// Single player's hand-over of destroyed objects to the client
    /// (decision O64): an object the server announces as destroyed
    /// ([`World::hold_for_client`]) is not freed by the reap but held for
    /// the client under a new handle until it releases it. Off by default;
    /// the single-player client turns it on.
    pub client_hand_over: bool,
}

impl WorldConfig {
    /// Whether the world is in a client's process, whose engine has the
    /// client's plugins and materials: single player's, or a multiplayer
    /// client's own (which steps its physics itself).
    #[must_use]
    pub fn in_client(&self) -> bool {
        self.single_player || !self.server_physics
    }

    /// Whether the world is a multiplayer client's own.
    #[must_use]
    pub fn remote_client(&self) -> bool {
        !self.single_player && !self.server_physics
    }
}

impl Default for WorldConfig {
    fn default() -> Self {
        Self {
            single_player: false,
            step_mode: StepMode::Multiplayer,
            server_physics: true,
            seed: 1,
            client_hand_over: false,
        }
    }
}

/// The order the server's sub-step updates the object lists in
/// (`StarSystem_Update`): ships, guided missiles, loot, bullets, mines,
/// counter-measures, asteroids. Solars are updated only when near a
/// player's ship (`StarSystem_UpdateNearShips`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TickList {
    /// `Ships` (+0x34).
    Ships,
    /// `List70`: guided missiles.
    Guided,
    /// `Solars` (+0x5c).
    Solars,
    /// `Loot` (+0x48).
    Loot,
    /// `Beams` (+0x84): bullets.
    Beams,
    /// `List98`: mines.
    Mines,
    /// `ListAC`: counter-measures.
    CounterMeasures,
    /// `ListC0`: asteroids.
    Asteroids,
    /// Objects no list updates (equipment objects, dynamic asteroids).
    Other,
}

impl TickList {
    /// The list an object kind is filed in.
    #[must_use]
    pub fn of(kind: super::ObjectKind) -> Self {
        use super::ObjectKind as K;
        match kind {
            K::Ship => Self::Ships,
            K::Guided => Self::Guided,
            K::Solar => Self::Solars,
            K::Loot => Self::Loot,
            K::Beam => Self::Beams,
            K::Mine => Self::Mines,
            K::CounterMeasure => Self::CounterMeasures,
            K::Asteroid => Self::Asteroids,
            K::DynamicAsteroid | K::EquipmentObject | K::Object => Self::Other,
        }
    }
}

/// One loaded system: its object lists in insertion order.
#[derive(Clone, Debug, Default)]
pub struct SystemObjects {
    /// The lists.
    pub lists: BTreeMap<TickList, Vec<ObjHandle>>,
}

/// The data files objects read beyond the databases: archetype models and
/// collision surfaces, under the data root.
#[derive(Clone, Debug)]
pub struct Assets {
    host: Host,
}

impl Assets {
    /// The data root (the `DATA` folder).
    #[must_use]
    pub fn new(root: impl Into<std::path::PathBuf>) -> Self {
        Self {
            host: Host::new(root.into()),
        }
    }
}

/// A `.sur` file's parts, by part id, shared by the objects of its
/// archetype.
pub type SurParts = Arc<Surfaces>;

/// The parts of a `.sur` file with the collision shapes made of them. A
/// part's shape depends on the file alone, so the first object that needs it
/// makes it for all.
#[derive(Debug, Default)]
pub struct Surfaces {
    parts: BTreeMap<u32, SurPart>,
    /// By part id; `None` for a part without a usable surface.
    shapes: BTreeMap<u32, OnceLock<Option<Geometry>>>,
}

impl std::ops::Deref for Surfaces {
    type Target = BTreeMap<u32, SurPart>;
    fn deref(&self) -> &Self::Target {
        &self.parts
    }
}

impl Surfaces {
    fn new(parts: BTreeMap<u32, SurPart>) -> Self {
        let shapes = parts.keys().map(|&id| (id, OnceLock::new())).collect();
        Self { parts, shapes }
    }

    /// The shape and the hardpoint ids of a part, when its surface is
    /// usable.
    fn shape(&self, part_id: u32) -> Option<(&Geometry, &[u32])> {
        let id = if self.parts.contains_key(&part_id) {
            part_id
        } else if part_id == 0 && self.parts.len() == 1 {
            // A simple (non-compound) model's instance has no part name;
            // its file holds one part.
            *self.parts.keys().next()?
        } else {
            return None;
        };
        let part = self.parts.get(&id)?;
        let shape = self.shapes.get(&id)?.get_or_init(|| {
            let surface = part.compact_surface()?.ok()?;
            Some(Geometry::from_surface(&surface))
        });
        shape.as_ref().map(|g| (g, part.hardpoint_ids.as_slice()))
    }
}

/// One fire call's shooter id and each gun's result ([`World::set_fire_log`]).
pub type FireCall = (
    u32,
    Vec<(crate::equip::SubObjId, crate::equip::launcher::FireResult)>,
);

/// The simulation world of one process side.
pub struct World {
    pub(crate) data: Arc<GameData>,
    pub(crate) config: WorldConfig,
    assets: Option<Assets>,
    pub(crate) objects: Arena<Object>,
    ids: BTreeMap<u32, ObjHandle>,
    systems: BTreeMap<u32, SystemObjects>,
    pub(crate) physics: PhysicsSystems,
    /// The attack runs' ticks since [`World::take_buzz_notes`] last asked,
    /// while it has them on.
    buzz_notes: Option<Vec<crate::ai::buzz::BuzzNote>>,
    /// The ships whose lane ended in the physics step and whose
    /// `LaneAction::stop` has its `set_throttle(1)` left
    /// ([`World::throttle_after_lanes`]).
    lanes_stopped: Vec<ObjHandle>,
    /// While the client destroys groups ([`World::client_destroy_groups`]):
    /// the groups whose parts go in place, as `notify(8)` reports them.
    pub(crate) in_place_sink: Option<Vec<combat::InPlaceDetach>>,
    pub(crate) scene: Engine,
    /// `Archetype::Munition::BEAM_ARCH_INDEX`: the empty compound a
    /// munition without a model takes its instance from, made at load
    /// (`LoadEquipment`'s tail, `Munition::LoadBeamArchIdx`).
    pub(crate) beam_arch: neuron_core::scene::ArchetypeId,
    instances: BTreeMap<InstanceId, ObjHandle>,
    surfaces: BTreeMap<u32, Option<SurParts>>,
    pub(crate) controllers: BTreeMap<u64, (ObjHandle, ControllerRef)>,
    next_controller: u64,
    /// The serial of the next free part's body key.
    pub(crate) next_free_part: u32,
    id_alloc: ObjectIdAllocator,
    pub(crate) rng: CrtRand,
    pub(crate) time: f64,
    pub(crate) events: Vec<WorldEvent>,
    behavior: Option<Box<dyn BehaviorHook>>,
    /// The server at hand while a ship's behaviour ticks
    /// ([`World::set_tick_server`]).
    tick_server: Option<Box<dyn TickServer>>,
    /// The ship whose behaviour ticks with the server at hand: its manager
    /// is out of [`Self::behavior_managers`] until the tick has ended.
    pub(crate) ticking: Option<ObjHandle>,
    /// The request the ticking ship's behaviour is making
    /// (`Ship::slot_5c`), while the server at hand works on it: the answers
    /// it got so far, for the behaviour's `OnResult` when the call returns.
    tick_request: Option<TickRequest>,
    /// What the behaviour ticks with the server at hand have done
    /// ([`World::tick_counts`]).
    tick_counts: TickCounts,
    /// The content callback's flee answer for the ship whose behaviour
    /// tick runs (`ServerHooks::content_answer`, asked before it), for a
    /// tick without the server at hand.
    pub(crate) content_answer: Option<(ObjHandle, Option<crate::ai::content::FleeAnswer>)>,
    pub(crate) behavior_managers: BTreeMap<ObjHandle, crate::ai::manager::BehaviorManager<World>>,
    /// `TargetManager::set_player_enemy_clamp`'s bounds, the fewest and the
    /// most ships that go for a player at once, which every ship's target
    /// choice reads; 2 and 2 until a mission sets them (D172).
    pub player_enemy_clamp: (i32, i32),
    /// `GAvoidIndexTableShuffled`: the first obstacle probe of the process
    /// has drawn its 50 `rand()` values.
    pub(crate) avoid_table_shuffled: bool,
    /// While an object's behaviour tick runs from its update
    /// ([`World::update_object_hooked`]): the notifications its manager
    /// queued for other ships, delivered after the tick's server requests
    /// (PT53, D730).
    pub(crate) deferred_outbox: Option<Vec<crate::ai::manager::NotificationOut>>,
    /// Each loaded system's solar partition (`StarSystem::Spatial`), by
    /// system.
    solar_partitions: BTreeMap<u32, SolarPartition>,
    /// The vibe store (`Reputation::Vibe`, P3.2): the static records of
    /// the universe load and the run-time ones. Single player shares it
    /// between the server and the client side, as Common's globals are.
    vibes: crate::data::vibe::Vibes,
    /// The string cache at run time (`StringAlloc`, P3.2): the load's cache,
    /// which later allocations (a save's hardpoints, a client's) extend.
    /// The handles of the load's strings stay as they were.
    pub(crate) strings: crate::data::string_cache::StringCache,
    /// The run-time reputation registry, cloned from the load's: a save's
    /// feelings replace its faction feelings (`Reputation::LoadFeelings`).
    reputation: crate::data::reputation::Reputation,
    always_update: Vec<ObjHandle>,
    /// The destroyed objects the server announced to the single-player
    /// client this tick, which the reap hands over (O64).
    hand_over: std::collections::BTreeSet<ObjHandle>,
    /// The reaps' hand-overs not yet taken ([`World::take_handed_over`]).
    handed_over: Vec<(ObjHandle, ObjHandle)>,
    /// The handle each object held for the client is under, by the one the
    /// server knew it by ([`World::client_handle`]).
    held_from: BTreeMap<ObjHandle, ObjHandle>,
    /// The objects held for the client, by id, under their new handles.
    held: BTreeMap<u32, ObjHandle>,
    /// The destroyed objects whose death the client has begun
    /// ([`World::client_takes`]).
    client_taken: std::collections::BTreeSet<ObjHandle>,
    /// The ships whose landing the server announced this tick, and those the
    /// reap handed over since, until the client lets go of them
    /// ([`World::hold_landing_for_client`]).
    landing: Vec<ObjHandle>,
    /// The systems the server unloaded while it handed objects of theirs
    /// over ([`World::unload_system`]): their physics world stays until
    /// the client lets go of the last one ([`World::release_held`]).
    held_physics: std::collections::BTreeSet<u32>,
    /// The requests the AI made of the server since they were last handed
    /// to it ([`ServerHooks::server_requests`]), oldest first.
    server_requests: Vec<ServerRequest>,
    client_lane_slots: Vec<ClientLaneSlot>,
    /// The objects whose light wrappers a client made
    /// ([`World::connect_client_lights`]).
    client_lights: std::collections::BTreeSet<ObjHandle>,
    /// The lights switched on or off under them
    /// ([`World::take_light_switches`]).
    light_switches: Vec<LightSwitch>,
    anim_channels: Vec<turret::AnimChannel>,
    anim_playbacks: Vec<(ObjHandle, animate::AnimKind)>,
    /// The scene's animation component (`NeuronRuntime::Anim`), which
    /// plays the ambient animations.
    pub(crate) animation: neuron_core::scene::animation::Animation,
    /// The animation scripts of archetype files, by path.
    pub(crate) anim_scripts: BTreeMap<Vec<u8>, Option<Arc<neuron_core::anim::AnimScript>>>,
    /// `AnimDB`'s playback map for the ambient animations
    /// (`CEInternalFX`'s `use_animation`), by playback id.
    pub(crate) ambient: BTreeMap<i32, ambient::AmbientSub>,
    /// The server's asteroid fields of each system that loaded them
    /// ([`World::load_asteroid_fields`]), in load order.
    pub(crate) asteroid_fields: BTreeMap<u32, Vec<super::field::FieldRuntime>>,
    /// The zones' loot the field loads set (`SetLootableInfo` on the
    /// universe's zones, which the world shares read-only): by zone, the
    /// loot that replaces the data's ([`World::zone_lootable`]).
    pub(crate) zone_loot: BTreeMap<u32, Option<crate::data::asteroid_field::LootableZoneEntry>>,
    /// The results of every fire call, when kept ([`World::set_fire_log`]).
    pub(crate) fire_log: Option<Vec<FireCall>>,
    /// Every guided munition's seeker step, when kept
    /// ([`World::set_guided_trace`]).
    pub(crate) guided_trace: Option<Vec<guided::GuidedTrace>>,
    /// What the equipment of the objects a single-player client updates told
    /// its listeners, for the server's ([`World::leave_equip_event`]).
    client_equip_events: Vec<(ObjHandle, crate::equip::SubObjId, crate::equip::EquipEvent)>,
    /// How many cloaks were switched so far
    /// ([`crate::equip::misc::Cloak::switched`]).
    pub(crate) cloak_switches: u64,
    /// The reports of the players' ships (`IObjAffect::slot_6c`), for their
    /// client ([`World::take_ship_reports`]).
    ship_reports: Vec<(ObjHandle, i64)>,
    /// What the doors told their objects' wrappers, for a client
    /// ([`World::take_door_notices`]).
    pub(crate) door_notices: Vec<(ObjHandle, DoorNotice)>,
    /// The events of the server's phantoms that a single-player client's
    /// physics steps found, with their system
    /// ([`World::take_left_phantom_events`]).
    pub(crate) left_phantom_events: Vec<(u32, neuron_core::physics::PhantomEvent)>,
}

impl core::fmt::Debug for World {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("World")
            .field("objects", &self.objects.len())
            .field("systems", &self.systems.len())
            .field("time", &self.time)
            .finish_non_exhaustive()
    }
}

/// `[PhySys]` constants from the game data's `[PhySys]` section.
#[must_use]
pub fn phy_sys_constants(data: &GameData) -> PhySysConstants {
    let p = &data.constants.phy_sys;
    PhySysConstants {
        physical_sim_rate: p.physical_sim_rate,
        max_spawned_mindist_count: p.max_spawned_mindist_count,
        anom_limits_max_velocity: p.anom_limits_max_velocity,
        anom_limits_max_angular_velocity_per_psi: p.anom_limits_max_angular_velocity_per_psi,
        material_friction: p.material_friction,
        material_elasticity: p.material_elasticity,
        min_time_between_collisions: p.min_time_between_collisions,
        rmgr_look_ahead_time_world: p.rmgr_look_ahead_time_world,
        rmgr_look_ahead_max_radius_world: p.rmgr_look_ahead_max_radius_world,
        rmgr_look_ahead_min_distance_world: p.rmgr_look_ahead_min_distance_world,
        rmgr_look_ahead_max_distance_world: p.rmgr_look_ahead_max_distance_world,
        rmgr_look_ahead_min_seconds_world: p.rmgr_look_ahead_min_seconds_world,
        rmgr_look_ahead_time_intra: p.rmgr_look_ahead_time_intra,
        rmgr_look_ahead_max_radius_intra: p.rmgr_look_ahead_max_radius_intra,
        rmgr_look_ahead_min_distance_intra: p.rmgr_look_ahead_min_distance_intra,
        rmgr_look_ahead_max_distance_intra: p.rmgr_look_ahead_max_distance_intra,
        rmgr_look_ahead_min_seconds_intra: p.rmgr_look_ahead_min_seconds_intra,
        default_linear_damping: p.default_linear_damping,
        default_angular_damping: p.default_angular_damping,
        golem_child_mass: p.golem_child_mass,
        golem_child_linear_damp: p.golem_child_linear_damp,
        golem_child_angular_damp: p.golem_child_angular_damp,
        golem_max_delta_position: p.golem_max_delta_position,
        golem_delta_orientation: p.golem_delta_orientation,
        golem_max_torque: p.golem_max_torque,
        golem_force_factor: p.golem_force_factor,
        golem_damp_factor: p.golem_damp_factor,
        golem_torque_factor: p.golem_torque_factor,
        golem_angular_damp_factor: p.golem_angular_damp_factor,
        rc_max_delta_position: p.rc_max_delta_position,
        rc_max_delta_orientation: p.rc_max_delta_orientation,
        golem_max_translation_force: p.golem_max_translation_force,
        ..PhySysConstants::default()
    }
}

impl World {
    /// A world over loaded game data, without assets.
    #[must_use]
    pub fn new(data: Arc<GameData>, config: WorldConfig) -> Self {
        let constants = phy_sys_constants(&data);
        let vibe_mode = if config.single_player {
            crate::data::vibe::VibeMode::SinglePlayer
        } else if config.server_physics {
            crate::data::vibe::VibeMode::MultiplayerServer
        } else {
            crate::data::vibe::VibeMode::MultiplayerClient
        };
        let vibes = crate::data::vibe::Vibes::new(data.vibes.clone(), vibe_mode);
        let strings = data.strings.clone();
        let reputation = data.reputation.clone();
        let mut scene = Engine::new();
        scene.add_component(Box::new(Hardpoints::new()));
        // A client's world, and the single-player server that shares its
        // process, have the client's render manager (`NeuronComponents.ini`,
        // with `VMesh`); a server on its own has the server's
        // (`NeuronComponentssrv.ini`, D1420).
        scene.add_component(Box::new(if config.in_client() {
            neuron_core::scene::mesh_sphere::MeshSpheres::client()
        } else {
            neuron_core::scene::mesh_sphere::MeshSpheres::server()
        }));
        let beam_arch = scene
            .create_compound_archetype(b"BEAM_ARCH", neuron_core::hash::name_crc32(b"BEAM_ARCH"));
        Self {
            data,
            config,
            assets: None,
            objects: Arena::default(),
            ids: BTreeMap::new(),
            systems: BTreeMap::new(),
            physics: PhysicsSystems::new(constants),
            buzz_notes: None,
            lanes_stopped: Vec::new(),
            in_place_sink: None,
            scene,
            beam_arch,
            instances: BTreeMap::new(),
            surfaces: BTreeMap::new(),
            controllers: BTreeMap::new(),
            next_controller: 1,
            next_free_part: 0,
            id_alloc: ObjectIdAllocator::default(),
            rng: CrtRand::with_seed(config.seed),
            time: 0.0,
            events: Vec::new(),
            behavior: None,
            tick_server: None,
            ticking: None,
            tick_request: None,
            tick_counts: TickCounts::default(),
            content_answer: None,
            behavior_managers: BTreeMap::new(),
            player_enemy_clamp: (2, 2),
            avoid_table_shuffled: false,
            deferred_outbox: None,
            solar_partitions: BTreeMap::new(),
            vibes,
            strings,
            reputation,
            always_update: Vec::new(),
            hand_over: std::collections::BTreeSet::new(),
            handed_over: Vec::new(),
            held_from: BTreeMap::new(),
            held: BTreeMap::new(),
            client_taken: std::collections::BTreeSet::new(),
            landing: Vec::new(),
            held_physics: std::collections::BTreeSet::new(),
            server_requests: Vec::new(),
            client_lane_slots: Vec::new(),
            client_lights: std::collections::BTreeSet::new(),
            light_switches: Vec::new(),
            anim_channels: Vec::new(),
            anim_playbacks: Vec::new(),
            animation: neuron_core::scene::animation::Animation::new(),
            anim_scripts: BTreeMap::new(),
            ambient: BTreeMap::new(),
            asteroid_fields: BTreeMap::new(),
            zone_loot: BTreeMap::new(),
            fire_log: None,
            guided_trace: None,
            client_equip_events: Vec::new(),
            cloak_switches: 0,
            ship_reports: Vec::new(),
            door_notices: Vec::new(),
            left_phantom_events: Vec::new(),
        }
    }

    /// The world with the data root for archetype models and surfaces.
    #[must_use]
    pub fn with_assets(mut self, assets: Assets) -> Self {
        let host = assets.host.clone();
        self.scene
            .set_search_path(Some(Box::new(move |desc: &FsDesc<'_>| {
                create_file_system(&host, desc)
            })));
        self.assets = Some(assets);
        self
    }

    /// The data root's files (`GetFileSysPath`), for the server's own
    /// loaders (the fuse database); `None` without assets.
    #[must_use]
    pub fn data_source(&self) -> Option<&dyn crate::data::DataSource> {
        self.assets
            .as_ref()
            .map(|a| &a.host as &dyn crate::data::DataSource)
    }

    /// The data root's host, cloned: for a loader that reads files while it
    /// changes the world (Content's system records); `None` without assets.
    #[must_use]
    pub fn data_host(&self) -> Option<Host> {
        self.assets.as_ref().map(|a| a.host.clone())
    }

    /// The game data.
    #[must_use]
    pub fn data(&self) -> &GameData {
        &self.data
    }

    /// The loaded data, shared: a caller can read it while it changes the
    /// world's run-time copies.
    #[must_use]
    pub fn data_arc(&self) -> Arc<GameData> {
        Arc::clone(&self.data)
    }

    /// The run-time string cache.
    #[must_use]
    pub fn strings(&self) -> &crate::data::string_cache::StringCache {
        &self.strings
    }

    /// The run-time string cache, to allocate into.
    pub fn strings_mut(&mut self) -> &mut crate::data::string_cache::StringCache {
        &mut self.strings
    }

    /// The vibe store with the reputation registry its accessors read.
    pub fn vibes(
        &mut self,
    ) -> (
        &mut crate::data::vibe::Vibes,
        &crate::data::reputation::Reputation,
    ) {
        (&mut self.vibes, &self.reputation)
    }

    /// The vibe store and the reputation registry, to read (the single
    /// player client's reads of Common's shared store).
    #[must_use]
    pub fn vibe_store(
        &self,
    ) -> (
        &crate::data::vibe::Vibes,
        &crate::data::reputation::Reputation,
    ) {
        (&self.vibes, &self.reputation)
    }

    /// The run-time reputation registry.
    #[must_use]
    pub fn reputation(&self) -> &crate::data::reputation::Reputation {
        &self.reputation
    }

    /// The run-time reputation registry, to change.
    pub fn reputation_mut(&mut self) -> &mut crate::data::reputation::Reputation {
        &mut self.reputation
    }

    /// `SetMultiPlayer`: the game runs as multiplayer (or single player)
    /// from now on.
    pub fn set_multiplayer(&mut self, multiplayer: bool) {
        self.config.single_player = !multiplayer;
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> &WorldConfig {
        &self.config
    }

    /// Installs the behaviour manager's tick (P2.5).
    pub fn set_behavior_hook(&mut self, hook: Option<Box<dyn BehaviorHook>>) {
        self.behavior = hook;
    }

    /// The global time (`Timing::GetGlobalTime`), advanced by each step.
    #[must_use]
    pub fn time(&self) -> f64 {
        self.time
    }

    /// The CRT random generator (`rand()`, decision T11).
    pub fn rng(&mut self) -> &mut CrtRand {
        &mut self.rng
    }

    /// Takes what the doors said since the last call, in order.
    pub fn take_door_notices(&mut self) -> Vec<(ObjHandle, DoorNotice)> {
        std::mem::take(&mut self.door_notices)
    }

    /// Takes the events since the last call.
    pub fn take_events(&mut self) -> Vec<WorldEvent> {
        std::mem::take(&mut self.events)
    }

    /// `IObjAffect::slot_6c(code, _)` of the ship `h`, which only a client's
    /// player's ship answers (`FClientShipGameobj::slot_6c`): 0 a dock out
    /// of reach, 1 a trade lane cut, 5 the formation lost.
    pub(crate) fn report_ship(&mut self, h: ObjHandle, code: i64) {
        if self.ship_data(h).is_some_and(|s| s.is_player) {
            self.ship_reports.push((h, code));
        }
    }

    /// The wrapper's word on `is_death_fuse_burning` for the object `h`,
    /// whose fuses it keeps: the server's, or the client's in its own world.
    pub fn set_death_fuse_burning(&mut self, h: ObjHandle, burning: bool) {
        if let Some(eq) = self.get_mut(h).and_then(|o| o.equipped.as_deref_mut()) {
            eq.death_fuse_burning = burning;
        }
    }

    /// Drops the players' ships' reports: a multiplayer server's, whose
    /// clients hear their own ships' in their own worlds.
    pub fn drop_ship_reports(&mut self) {
        self.ship_reports.clear();
    }

    /// Takes the reports of the ship `h` since the last call, its lane
    /// action's last.
    pub fn take_ship_reports(&mut self, h: ObjHandle) -> Vec<i64> {
        let lane = self
            .ship_data_mut(h)
            .and_then(|s| s.lane.as_deref_mut())
            .is_some_and(|l| std::mem::take(&mut l.cut));
        if lane {
            self.ship_reports.push((h, 1));
        }
        let (own, others) = std::mem::take(&mut self.ship_reports)
            .into_iter()
            .partition(|r| r.0 == h);
        self.ship_reports = others;
        let own: Vec<(ObjHandle, i64)> = own;
        own.into_iter().map(|r| r.1).collect()
    }

    /// The event `equip` of the shared object `h` raised in the client's
    /// update of it, left for the server, whose wrappers listen to the same
    /// item (record 0002).
    pub fn leave_equip_event(
        &mut self,
        h: ObjHandle,
        equip: crate::equip::SubObjId,
        event: crate::equip::EquipEvent,
    ) {
        self.client_equip_events.push((h, equip, event));
    }

    /// Takes the events the client left ([`World::leave_equip_event`]).
    pub fn take_left_equip_events(
        &mut self,
    ) -> Vec<(ObjHandle, crate::equip::SubObjId, crate::equip::EquipEvent)> {
        std::mem::take(&mut self.client_equip_events)
    }

    /// `StarSystem::load`'s physics part: the system's physics world
    /// (`PhySys::Startup`) and its object lists.
    pub fn load_system(&mut self, system: u32) {
        if self.systems.contains_key(&system) {
            return;
        }
        self.physics.startup(system);
        // `StarSystem::init`: outside single player the server installs its
        // collision filter (`Server/server_classes.cpp:11438-11445`).
        if !self.config.single_player
            && self.config.server_physics
            && let Some(world) = self.physics.world_mut(system)
        {
            world.set_collision_filter(Some(mp_server_collision_filter));
        }
        self.systems.insert(system, SystemObjects::default());
    }

    /// Whether a loaded system's physics world keeps the multiplayer server's
    /// collision filter that [`World::load_system`] installs. Off is the
    /// filter's single-player branch (every pair collides), which the
    /// scenario oracle's `collisions sp` selects on its multiplayer server
    /// (`StarSystem_MpCollisionFilter`, `Server/server_classes.cpp:11409`).
    pub fn set_server_collision_filter(&mut self, system: u32, on: bool) {
        let install = on && !self.config.single_player && self.config.server_physics;
        if let Some(world) = self.physics.world_mut(system) {
            world.set_collision_filter(
                install.then_some(mp_server_collision_filter as fn(u32, u32) -> bool),
            );
        }
    }

    /// A remote client's collision filter for the next step
    /// (`StarSysCollisionFilter`, which asks each pair's owners as it
    /// goes): the objects of player `connection` collide, not while
    /// `suppressed` (`StarSysSuppressPlayerCollisions`), and no other pair
    /// does but a bullet's.
    pub fn set_client_collisions(&mut self, system: u32, connection: u32, suppressed: bool) {
        let Some(world) = self.physics.world_mut(system) else {
            return;
        };
        for (_, o) in self.objects.iter() {
            let Some(body) = o.physical.body.filter(|_| o.physical.system == system) else {
                continue;
            };
            let class = o.kind.class();
            let own = class & 3 == 3 && o.simple.owner_player == connection;
            world.set_client_class(body, if own { class | CLIENT_OWN } else { class });
        }
        world.set_collision_filter(Some(if suppressed {
            client_paused_filter
        } else {
            client_collision_filter
        }));
    }

    /// The physics steps the world ran so far
    /// ([`PhysicsSystems::steps`]).
    #[must_use]
    pub fn physics_steps(&self) -> u64 {
        self.physics.steps()
    }

    /// The ships in the world, and all its objects.
    #[must_use]
    pub fn census(&self) -> (usize, usize) {
        let ships = self.objects.iter().filter(|(_, o)| o.as_ship().is_some());
        (ships.count(), self.objects.iter().count())
    }

    /// The physics world of a system.
    #[must_use]
    pub fn physics(&self, system: u32) -> Option<&PhysicsWorld> {
        self.physics.world(system)
    }

    /// The scene (the headless instance tree).
    #[must_use]
    pub fn scene(&self) -> &Engine {
        &self.scene
    }

    /// `GetInstanceExtent(instance, flags)` on the scene: with flag 1 the
    /// instance's own sphere, else the sphere around its subtree (cached);
    /// the centre in the instance's space, -1 for a missing instance.
    pub fn instance_extent(
        &mut self,
        instance: Option<neuron_core::scene::InstanceId>,
        flags: u32,
    ) -> (f32, Vector) {
        self.scene.instance_extent(instance, flags)
    }

    /// `EngineObject::get_centered_radius`: the object's radius and its
    /// centre (+0x38, +0x3c). The reference's object is its root instance's
    /// transform, so the engine's `SetInstanceExtent(root, 1, ..)` (a mesh
    /// part's sphere when the instance is set up, the physics' write-back,
    /// a shield's sphere) lands in it through `set_centered_radius`; here
    /// the root instance keeps that extent and the object reads it. An
    /// object without an instance keeps its own fields.
    #[must_use]
    pub fn centered_radius(&self, h: ObjHandle) -> Option<(f32, Vector)> {
        let o = self.get(h)?;
        Some(
            o.engine
                .instance
                .and_then(|root| self.scene.instance_own_extent(Some(root)))
                .unwrap_or((o.engine.radius, o.engine.radius_center)),
        )
    }

    /// An object.
    #[must_use]
    pub fn get(&self, h: ObjHandle) -> Option<&Object> {
        self.objects.get(h)
    }

    /// An object, mutably.
    pub fn get_mut(&mut self, h: ObjHandle) -> Option<&mut Object> {
        self.objects.get_mut(h)
    }

    /// The object with an id (`CObject::Find`, `IObjDB::FindById`).
    #[must_use]
    pub fn find(&self, id: u32) -> Option<ObjHandle> {
        self.ids
            .get(&id)
            .copied()
            .filter(|h| self.objects.contains(*h))
    }

    /// The object an engine instance belongs to (`GetInstanceUserData`).
    #[must_use]
    pub fn object_of_instance(&self, instance: InstanceId) -> Option<ObjHandle> {
        self.instances.get(&instance).copied()
    }

    /// `AllocateObjectID`: the next dynamic id.
    pub fn allocate_id(&mut self) -> u32 {
        self.id_alloc.allocate()
    }

    /// Every live object of a system, list by list in update order.
    #[must_use]
    pub fn objects_in(&self, system: u32) -> Vec<ObjHandle> {
        self.systems
            .get(&system)
            .map(|s| {
                s.lists
                    .values()
                    .flatten()
                    .copied()
                    .filter(|h| self.objects.contains(*h))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Keeps a solar updated every step (the server's `ListD4`), whether or
    /// not a player is near: once (`on`), or not at all.
    pub fn set_always_update(&mut self, h: ObjHandle, on: bool) {
        self.always_update.retain(|x| *x != h);
        if on {
            self.always_update.push(h);
        }
    }

    /// `StarSystem::add_to_list_d4`'s append: one more entry for the object
    /// in the always-updated list (a queued dock request adds one each).
    pub fn add_always_update(&mut self, h: ObjHandle) {
        self.always_update.push(h);
    }

    /// `StarSystem::remove_from_list_d4`: the object's first entry leaves
    /// the always-updated list; none, nothing.
    pub fn remove_always_update(&mut self, h: ObjHandle) {
        if let Some(at) = self.always_update.iter().position(|x| *x == h) {
            self.always_update.remove(at);
        }
    }

    /// The always-updated list (`ListD4`), in order, with its repeats.
    #[must_use]
    pub fn always_updated(&self) -> &[ObjHandle] {
        &self.always_update
    }

    /// The requests the AI made of the server (`Ship::slot_5c`,
    /// `slot_60`) and that were not handed to it yet, oldest first; the
    /// world forgets them.
    pub fn take_server_requests(&mut self) -> Vec<ServerRequest> {
        std::mem::take(&mut self.server_requests)
    }

    /// The requests `call` made of the server, oldest first, which its
    /// caller answers for itself; those that waited before it stay.
    pub fn requests_of(&mut self, call: impl FnOnce(&mut Self)) -> Vec<ServerRequest> {
        let waiting = self.take_server_requests();
        call(self);
        std::mem::replace(&mut self.server_requests, waiting)
    }

    /// The requests that the server serves as soon as a call of its own on
    /// a behaviour manager ends, outside a behaviour tick, as the C++
    /// wrappers run inside the call: the players' notices of the changes
    /// (`ServerRequest::Changed`) and the request cancels (`slot_60`) of
    /// ships no player owns. Oldest first; the world forgets them and keeps
    /// every other request in its order. A player's ship cancels through
    /// its client, so its cancel keeps the server's next tick.
    pub fn take_call_requests(&mut self) -> Vec<ServerRequest> {
        let objects = &self.objects;
        let (now, kept) = std::mem::take(&mut self.server_requests)
            .into_iter()
            .partition(|r| match r {
                ServerRequest::Changed { .. } => true,
                ServerRequest::Cancel { ship, .. } => objects
                    .get(*ship)
                    .is_some_and(|o| o.simple.owner_player == 0),
                _ => false,
            });
        self.server_requests = kept;
        now
    }

    /// The lane stops of ships no player owns (a `LaneAction`'s end on an
    /// AI traveller, [`ServerRequest::StopTradeLane`]) not handed to the
    /// server yet, oldest first; the world forgets them and keeps every
    /// other request in its order. In single player the client's frame
    /// runs the lanes' controllers, and the reference's traveller is then
    /// the server's own wrapper (`Ship::stop_tradelane`), which notifies
    /// inside the call (PT64); a player's ship is the client's and keeps
    /// the server's next tick.
    pub fn take_ai_lane_stops(&mut self) -> Vec<ServerRequest> {
        let mut stops = Vec::new();
        let owners: Vec<bool> = self
            .server_requests
            .iter()
            .map(|r| match r {
                ServerRequest::StopTradeLane { ship, .. } => self
                    .objects
                    .get(*ship)
                    .is_some_and(|o| o.simple.owner_player == 0),
                _ => false,
            })
            .collect();
        let mut i = 0;
        self.server_requests.retain(|r| {
            let ai = owners[i];
            i += 1;
            if ai {
                stops.push(r.clone());
            }
            !ai
        });
        stops
    }

    pub(crate) fn push_server_request(&mut self, request: ServerRequest) {
        self.server_requests.push(request);
    }

    /// The server for the requests and reports of the behaviour tick about
    /// to run, or `None` after it ([`ServerHooks::behavior_tick`]).
    pub fn set_tick_server(&mut self, server: Option<Box<dyn TickServer>>) {
        self.tick_server = server;
    }

    /// The ship whose behaviour ticks with the server at hand: a call on
    /// its behaviour manager has to wait for the tick's end.
    #[must_use]
    pub fn ticking(&self) -> Option<ObjHandle> {
        self.ticking
    }

    /// Whether the ticking ship's behaviour is inside its request
    /// (`Ship::slot_5c`) and takes the answer when the call returns
    /// ([`World::request_returned`]). Any other answer for the ticking ship
    /// has to wait for the tick's end.
    #[must_use]
    pub fn tick_request_open(&self, h: ObjHandle) -> bool {
        self.ticking == Some(h) && self.tick_request.is_some()
    }

    /// What the behaviour ticks with the server at hand have done since
    /// the world was made.
    #[must_use]
    pub fn tick_counts(&self) -> TickCounts {
        self.tick_counts
    }

    /// How many calls on a ship's behaviour manager did nothing because
    /// the manager was in its tick ([`TickCounts::misses`]).
    #[must_use]
    pub fn tick_misses(&self) -> u32 {
        self.tick_counts.misses
    }

    /// Whether `h`'s behaviour manager is in its tick; counts the call as
    /// one that did nothing ([`TickCounts::misses`]).
    pub(crate) fn misses_ticking(&mut self, h: ObjHandle) -> bool {
        if self.ticking != Some(h) {
            return false;
        }
        self.tick_counts.misses = self.tick_counts.misses.saturating_add(1);
        true
    }

    /// Whether the server is at hand for the tick's requests up to now: a
    /// trade lane's start or end among them is told to the ship's own
    /// behaviour, which is in its tick, so from there on the requests wait
    /// for the tick's end, in order (D730).
    fn tick_server_serves(&self) -> bool {
        self.tick_server.is_some()
            && !self.server_requests.iter().any(|r| {
                matches!(
                    r,
                    ServerRequest::GoTradeLane { .. } | ServerRequest::StopTradeLane { .. }
                )
            })
    }

    /// Hands the tick's requests up to now to the server at hand, as the
    /// reference makes each inside the tick; `false` when they wait for the
    /// tick's end ([`Self::tick_server_serves`]). A request made while the
    /// server works is served after it.
    pub(crate) fn serve_tick_requests(&mut self) -> bool {
        if !self.tick_server_serves() {
            if self.tick_server.is_some() {
                self.tick_counts.held = self.tick_counts.held.saturating_add(1);
            }
            return false;
        }
        let Some(mut server) = self.tick_server.take() else {
            return false;
        };
        let requests = self.take_server_requests();
        let count = u32::try_from(requests.len()).unwrap_or(u32::MAX);
        self.tick_counts.served = self.tick_counts.served.saturating_add(count);
        server.server_requests(self, requests);
        self.tick_server = Some(server);
        true
    }

    /// `request_flee_destination` of the ticking ship's content callback,
    /// asked of the server at hand where the flee asks it, with the
    /// callback's effects; `None` when the server is not at hand (the outer
    /// `Some`: it was asked).
    pub(crate) fn tick_flee_destination(
        &mut self,
        h: ObjHandle,
        handle: u32,
        own: u32,
        reason: i32,
    ) -> Option<Option<crate::ai::content::FleeAnswer>> {
        if self.ticking != Some(h) || !self.serve_tick_requests() {
            return None;
        }
        let mut server = self.tick_server.take()?;
        let answer = server.flee_destination(self, h, handle, own, reason);
        self.tick_server = Some(server);
        Some(answer)
    }

    /// The ticking ship's behaviour begins a request (`Ship::slot_5c`) that
    /// the server at hand answers inside the call
    /// ([`crate::ai::world::AiWorld::begin_request`]).
    pub(crate) fn begin_tick_request(&mut self, h: ObjHandle, keeps: fn(i32, i32, i32) -> bool) {
        if self.ticking == Some(h) && self.tick_server.is_some() {
            self.tick_request = Some(TickRequest {
                keeps,
                answers: Vec::new(),
            });
        }
    }

    /// An answer for the request the ticking ship's behaviour is making:
    /// whether its `OnResult` keeps the request. `None` when no such
    /// request is open.
    pub(crate) fn tick_request_answer(
        &mut self,
        h: ObjHandle,
        answer: crate::ai::world::RequestAnswer,
    ) -> Option<bool> {
        if self.ticking != Some(h) {
            return None;
        }
        let request = self.tick_request.as_mut()?;
        request.answers.push(answer);
        Some((request.keeps)(answer.kind, answer.response, answer.arg))
    }

    /// The answers the ticking ship's request got inside the call; the
    /// request is closed.
    pub(crate) fn end_tick_request(
        &mut self,
        h: ObjHandle,
    ) -> Vec<crate::ai::world::RequestAnswer> {
        if self.ticking != Some(h) {
            return Vec::new();
        }
        self.tick_request
            .take()
            .map_or_else(Vec::new, |r| r.answers)
    }

    /// The lane slots of players' ships not handed to the client yet,
    /// oldest first ([`ClientLaneSlot`]); the world forgets them.
    pub fn take_client_lane_slots(&mut self) -> Vec<ClientLaneSlot> {
        std::mem::take(&mut self.client_lane_slots)
    }

    /// `slot` for the single-player client when its ship is a player's
    /// (its behaviour interface is the client's game object in the
    /// reference); a server's own world keeps none.
    pub(crate) fn push_client_lane_slot(&mut self, slot: ClientLaneSlot) {
        let ship = match slot {
            ClientLaneSlot::Go { ship, .. } | ClientLaneSlot::Stop { ship } => ship,
        };
        if self.config.single_player && self.get(ship).is_some_and(|o| o.simple.owner_player != 0) {
            self.client_lane_slots.push(slot);
        }
    }

    // ---- objects ------------------------------------------------------------------------

    pub(crate) fn insert(&mut self, system: u32, object: Object) -> ObjHandle {
        let kind = object.kind;
        let id = object.simple.id;
        let instance = object.engine.instance;
        let h = self.objects.insert(object);
        if id != 0 {
            self.ids.insert(id, h);
        }
        if let Some(i) = instance {
            self.instances.insert(i, h);
        }
        // After the unload only the client makes objects there, pieces of the
        // ships it still holds, and frees them itself. The system stays
        // unloaded: its next load starts the physics world (PT324).
        if let Some(sys) = self.systems.get_mut(&system) {
            sys.lists.entry(TickList::of(kind)).or_default().push(h);
        }
        h
    }

    /// The free part whose body has `key`, and the solar it belongs to
    /// (D122); `None` for any other body.
    #[must_use]
    pub fn free_part(&self, key: u64) -> Option<(ObjHandle, &super::FreePart)> {
        if key >> 32 != u64::from(super::FREE_PART_GENERATION) {
            return None;
        }
        self.objects.iter().find_map(|(h, o)| {
            let part = o.physical.free_parts.iter().find(|p| p.key == key)?;
            Some((h, part))
        })
    }

    /// `GetRoot(Object)` of a body's object: the solar of a free part, else
    /// [`World::root_object`]. A key of no object answers a handle of none.
    #[must_use]
    pub fn root_of_key(&self, key: u64) -> ObjHandle {
        self.free_part(key).map_or_else(
            || self.root_object(ObjHandle::from_key(key)),
            |(owner, _)| owner,
        )
    }

    /// `CObject::part_to_inst` of a body's object, its own instance for a
    /// part it does not map; `None` for a key of no object.
    #[must_use]
    pub fn instance_of_key(&self, key: u64, part_id: u32) -> Option<InstanceId> {
        if let Some((_, part)) = self.free_part(key) {
            let mapped = part.part_map.iter().find(|p| p.part_id == part_id);
            return mapped.or(part.part_map.first()).and_then(|p| p.instance);
        }
        let o = self.objects.get(ObjHandle::from_key(key))?;
        o.part_to_inst(part_id).or(o.engine.instance)
    }

    /// `GetRoot(Object)`: the object at the top of the instance tree `h`
    /// hangs in. An item with a body of its own stands for the ship that
    /// carries it, and so does a damage cap, the model that covers the place
    /// a part came off (`CArchGroup::AttachDamageObjs`); any other object is
    /// its own root.
    #[must_use]
    pub fn root_object(&self, h: ObjHandle) -> ObjHandle {
        let Some(o) = self.objects.get(h) else {
            return h;
        };
        if let super::KindData::EquipmentObject {
            owner: Some(owner), ..
        } = o.data
        {
            return owner;
        }
        let mut top = o.engine.instance;
        while let Some(parent) = self.scene.instance_parent(top) {
            top = Some(parent);
        }
        top.and_then(|i| self.instances.get(&i).copied())
            .unwrap_or(h)
    }

    /// Marks an object dead; it stays readable until the end of the tick
    /// (decision record 0001, point 5). The physics body gives no contacts
    /// from then on; the ray and sphere queries find it until it is freed,
    /// as in the reference.
    pub fn destroy(&mut self, h: ObjHandle, killer: u32) {
        self.destroy_hooked(h, 0, killer, &mut NoServerHooks);
    }

    /// `destroy(kind, killer)` with the server's hooks: the server's
    /// `destroy` runs first ([`ServerHooks::destroy`]) and may keep the
    /// object (a death fuse lit instead); otherwise it is marked dead as
    /// [`World::destroy`] does. `kind` is the C++'s first argument (0 an
    /// expiry or removal, 1 destroyed by damage or a hit, 2 a tractored
    /// loot).
    pub fn destroy_hooked(
        &mut self,
        h: ObjHandle,
        kind: i32,
        killer: u32,
        hooks: &mut dyn ServerHooks,
    ) {
        if self.objects.get(h).is_none_or(|o| o.dead) {
            return;
        }
        if !hooks.destroy(self, h, kind, killer) {
            return;
        }
        let Some(obj) = self.objects.get_mut(h) else {
            return;
        };
        if obj.dead {
            return;
        }
        obj.dead = true;
        let id = obj.simple.id;
        let body = obj.physical.body;
        let system = obj.physical.system;
        if let (Some(body), Some(world)) = (body, self.physics.world_mut(system)) {
            world.stop_contacts(body);
        }
        self.events.push(WorldEvent::Destroyed { id, killer });
    }

    /// Marks an object dead without a destruction event (an asteroid
    /// culled with its cube); the reap removes it.
    pub(crate) fn retire(&mut self, h: ObjHandle) {
        let Some(obj) = self.objects.get_mut(h) else {
            return;
        };
        if obj.dead {
            return;
        }
        obj.dead = true;
        let (body, system) = (obj.physical.body, obj.physical.system);
        if let (Some(body), Some(world)) = (body, self.physics.world_mut(system)) {
            world.stop_contacts(body);
        }
    }

    /// A client-owned object let go (decision O66: the HUD waypoint's
    /// solar, `Slot15c(true)`): its collisions off and the object marked
    /// dead without a destruction event, so no server hook or packet sees
    /// it; the reap removes it.
    pub fn retire_client_object(&mut self, h: ObjHandle) {
        self.retire(h);
    }

    /// The end-of-tick reap: dead objects leave the lists, the id map, the
    /// physics and the instance tree; their handles read as gone.
    pub fn reap(&mut self) {
        let held: std::collections::BTreeSet<ObjHandle> = self.held.values().copied().collect();
        let dead: Vec<ObjHandle> = self
            .objects
            .iter()
            .filter(|(h, o)| o.dead && !held.contains(h))
            .map(|(h, _)| h)
            .collect();
        for h in dead {
            if self.hand_over.remove(&h) {
                self.hand_over_now(h);
            } else {
                self.remove_now(h);
            }
        }
        self.hand_over.clear();
    }

    /// The server announced `h`'s destruction to the single-player client
    /// (`SendServerDestroyObject`, whose `connect(GetClientObjDb())` keeps
    /// the object for the client): with [`WorldConfig::client_hand_over`]
    /// in single player, the reap hands it over instead of freeing it
    /// (decision O64).
    pub fn hold_for_client(&mut self, h: ObjHandle) {
        if self.config.single_player
            && self.config.client_hand_over
            && self.objects.get(h).is_some()
        {
            self.hand_over.insert(h);
        }
    }

    /// [`World::hold_for_client`] of a ship whose landing the server
    /// announced (`SendServerLand`). The server's destroy without a packet
    /// takes only its own game object; the client's stays in the client's
    /// object list for the 3 s of `Action_Land`, and that list is the one a
    /// single-player player's ship scans (`connect(GetClientObjDb())`,
    /// `star_sys.cpp:884`). So the ship stays a contact of the player's ship,
    /// and its target if it was that; to the server and its NPCs it is gone.
    pub fn hold_landing_for_client(&mut self, h: ObjHandle) {
        self.hold_for_client(h);
        let ship = self
            .objects
            .get(h)
            .is_some_and(|o| o.kind == super::ObjectKind::Ship);
        if ship && self.hand_over.contains(&h) && !self.landing.contains(&h) {
            self.landing.push(h);
        }
    }

    /// Whether `h` is a ship that lands for the client
    /// ([`World::hold_landing_for_client`]).
    #[must_use]
    pub fn is_landing_for_client(&self, h: ObjHandle) -> bool {
        self.landing.contains(&h)
    }

    /// `ClientObjDb_FindObject(id, 0)` where it differs from the server's
    /// [`World::find`]: a ship that lands for the client is there too.
    #[must_use]
    pub fn find_for_client(&self, id: u32) -> Option<ObjHandle> {
        self.find(id).or_else(|| {
            self.held_handle(id)
                .filter(|&h| self.is_landing_for_client(h))
        })
    }

    /// The object with id `id` was announced to the single-player client
    /// and is to be handed over at the next reap ([`World::hold_for_client`],
    /// O64): until then [`World::held_handle`] has none.
    #[must_use]
    pub fn handing_over(&self, id: u32) -> bool {
        self.find(id).is_some_and(|h| self.hand_over.contains(&h))
    }

    /// The client let go of `h` before the reap that was to hand it over
    /// (O64): it is no longer marked, so the reap frees it as any other.
    pub fn cancel_hand_over(&mut self, h: ObjHandle) {
        self.hand_over.remove(&h);
        self.landing.retain(|&x| x != h);
    }

    /// The hand-overs the reaps made since the last call, each object's
    /// old handle and the new one it is held under (O64), in order: a
    /// client that began an object's death on the server's handle (its
    /// destroy reached the client's pump before the reap) points what it
    /// keeps at the new one.
    pub fn take_handed_over(&mut self) -> Vec<(ObjHandle, ObjHandle)> {
        std::mem::take(&mut self.handed_over)
    }

    /// The handle the client's own pointer to an object leads to: `h`, or
    /// the one the object is held under for the client once the server's
    /// reap handed it over (O64). The reference's client points at the
    /// `CObject` itself, which that destroy leaves where it is.
    #[must_use]
    pub fn client_handle(&self, h: ObjHandle) -> ObjHandle {
        self.held_from.get(&h).copied().unwrap_or(h)
    }

    /// The new handle of the object held for the client with id `id`
    /// (O64); none for an object not held.
    #[must_use]
    pub fn held_handle(&self, id: u32) -> Option<ObjHandle> {
        self.held.get(&id).copied()
    }

    /// The client begins the death of an object the server destroyed:
    /// `SendServerDestroyObject` gives it to the local player
    /// (`SetOwnerPlayer`), so the client's frame updates a dying ship as
    /// one of the player's own (`FClientShipGameobj::update`) until the
    /// client lets go of it.
    pub fn client_takes(&mut self, h: ObjHandle) {
        if self.objects.get(h).is_some_and(|o| o.dead) {
            self.client_taken.insert(h);
        }
    }

    /// Whether the client has begun the death of the held object `h`
    /// ([`World::client_takes`]).
    #[must_use]
    pub fn client_took(&self, h: ObjHandle) -> bool {
        self.client_taken.contains(&h) && self.held.values().any(|&held| held == h)
    }

    /// Whether the client's frame updates the held object `h`
    /// (`FClientShipGameobj::update`: the local player owns it): one whose
    /// death the client has begun ([`World::client_takes`]), and the
    /// player's own from the server's destroy on, whose word reaches the
    /// client a frame later. In that frame the reference's ship still
    /// turns its guns, which its death then breaks off (PT307).
    ///
    /// No held object is another player's: only a single-player world holds
    /// any ([`World::hold_for_client`]), and its one player is the local
    /// one. A hosted game's server and a remote client's world hold none.
    #[must_use]
    pub fn client_updates(&self, h: ObjHandle) -> bool {
        self.held.values().any(|&held| held == h)
            && (self.client_taken.contains(&h)
                || self
                    .objects
                    .get(h)
                    .is_some_and(|o| o.simple.owner_player != 0))
    }

    /// The client lets go of a held object: it is freed as the reap frees
    /// any other (its body, its instance tree). False for a handle not
    /// held.
    pub fn release_held(&mut self, h: ObjHandle) -> bool {
        let Some(id) = self
            .held
            .iter()
            .find_map(|(id, held)| (*held == h).then_some(*id))
        else {
            return false;
        };
        self.held.remove(&id);
        self.landing.retain(|&x| x != h);
        self.held_from.retain(|_, new| *new != h);
        let system = self.objects.get(h).map(|o| o.physical.system);
        self.remove_now(h);
        if let Some(system) = system {
            self.end_held_physics(system);
        }
        true
    }

    /// The client lets go of every object held for it, as its space
    /// state's `ClientObjDb_ClearExcept` deletes every game object and with
    /// them the last references on their `CObject`s (O64): each is freed,
    /// and an unloaded system's physics world goes with the last.
    pub fn release_all_held(&mut self) {
        let held: Vec<ObjHandle> = self.held.values().copied().collect();
        for &h in &held {
            self.release_held(h);
        }
    }

    /// `PhySys::Shutdown` of a system the server unloaded while objects of
    /// it were held, once none of them is left.
    fn end_held_physics(&mut self, system: u32) {
        if !self.held_physics.contains(&system) {
            return;
        }
        let any = self.held.values().any(|&h| {
            self.objects
                .get(h)
                .is_some_and(|o| o.physical.system == system)
        });
        if !any {
            self.held_physics.remove(&system);
            self.physics.shutdown(system);
        }
    }

    /// The reap's hand-over (O64): the object leaves the server as
    /// [`World::remove_now`] takes it out (its id, phantom, ambient, lists
    /// and behaviour manager, the player's ship's excepted, and its
    /// controllers unless it is a destroyed ship), but its body and instance tree stay, and it
    /// goes back into the arena under a new handle, so every handle the
    /// server kept reads as gone. Its instances, bodies and controllers are
    /// pointed at the new handle.
    fn hand_over_now(&mut self, h: ObjHandle) {
        let Some(mut obj) = self.objects.remove(h) else {
            return;
        };
        self.client_lights.remove(&h);
        let id = obj.simple.id;
        if self.ids.get(&id) == Some(&h) {
            self.ids.remove(&id);
        }
        let system = obj.physical.system;
        // A destroyed ship's controllers stay: nothing in the reference's
        // destroy disables them before `~CEqObj`, so its engine pushes on
        // until the client's death destroys the equipment.
        if !(obj.dead && obj.kind == super::ObjectKind::Ship) {
            for (_, handle, key) in std::mem::take(&mut obj.physical.controllers) {
                if let Some(world) = self.physics.world_mut(system) {
                    world.unregister_controller(handle);
                }
                self.controllers.remove(&key);
            }
        }
        let phantom = match &mut obj.data {
            super::KindData::Guided(g) => g.phantom.take(),
            super::KindData::Mine(m) => m.phantom.take(),
            _ => None,
        };
        if let (Some(phantom), Some(world)) = (phantom, self.physics.world_mut(system)) {
            world.destroy_phantom(phantom);
        }
        self.end_ambient(h);
        self.end_playbacks(&mut obj);
        for sys in self.systems.values_mut() {
            for list in sys.lists.values_mut() {
                list.retain(|x| *x != h);
            }
        }
        self.always_update.retain(|x| *x != h);
        // `EqObj::destroy_notify` disconnects the manager unless the object
        // is a player's in single player: the player's dying ship keeps
        // its own until the client lets go of it (PT85).
        let manager = self
            .behavior_managers
            .remove(&h)
            .filter(|_| self.config.single_player && obj.simple.owner_player != 0);
        let body = obj.physical.body;
        let parts: Vec<_> = obj.physical.free_parts.iter().map(|p| p.body).collect();
        let new = self.objects.insert(obj);
        if let Some(manager) = manager {
            self.behavior_managers.insert(new, manager);
        }
        for (owner, _) in self.controllers.values_mut() {
            if *owner == h {
                *owner = new;
            }
        }
        if self.client_taken.remove(&h) {
            self.client_taken.insert(new);
        }
        if let Some(at) = self.landing.iter().position(|&x| x == h) {
            self.landing[at] = new;
            // The player's ship keeps it as target and in its scan.
            let players: Vec<ObjHandle> = self
                .objects
                .iter()
                .filter(|(_, o)| o.simple.owner_player != 0)
                .map(|(p, _)| p)
                .collect();
            for p in players {
                let ship = self.objects.get_mut(p).and_then(|o| o.as_ship_mut());
                if let Some(s) = ship.filter(|s| s.target == Some(h)) {
                    s.target = Some(new);
                }
                self.scan_as(p, h, new);
            }
        }
        for owner in self.instances.values_mut() {
            if *owner == h {
                *owner = new;
            }
        }
        if let Some(world) = self.physics.world_mut(system) {
            for b in body.into_iter().chain(parts) {
                world.set_user_key(b, new.to_key());
            }
        }
        self.held.insert(id, new);
        self.handed_over.push((h, new));
        self.held_from.insert(h, new);
    }

    /// Removes an object at once, as the reap does.
    pub(crate) fn remove_object(&mut self, h: ObjHandle) {
        self.remove_now(h);
    }

    fn remove_now(&mut self, h: ObjHandle) {
        // `~CObject`'s `DestroyInstance` comes before its own body goes
        // (`DeactivatePhysics`): the objects hanging off its instance tree
        // (the damage objects `AttachDamageObjs` joined to it, its physical
        // attachments) go with the tree, their bodies first (o1 f11989: the
        // C++ frees 0x12's four damage caps, then its hull, in one
        // `ClientObjDb_Reap`).
        let attached: Vec<ObjHandle> = match self.objects.get(h).and_then(|o| o.engine.instance) {
            Some(root) => {
                let mut owners = Vec::new();
                for i in self.instance_tree(Some(root)) {
                    if let Some(&owner) = self.instances.get(&i)
                        && owner != h
                        && !owners.contains(&owner)
                    {
                        owners.push(owner);
                    }
                }
                owners
            }
            None => Vec::new(),
        };
        for owner in attached {
            self.remove_now(owner);
        }
        // `ClientObjDb_Unregister` takes a solar out of the client's set; on
        // a server the solar's own destroy has done it.
        if self.config.remote_client()
            && let Some(o) = self.objects.get(h)
            && o.kind == super::ObjectKind::Solar
        {
            self.remove_from_solar_partition(o.physical.system, h);
        }
        let Some(mut obj) = self.objects.remove(h) else {
            return;
        };
        self.client_lights.remove(&h);
        self.client_taken.remove(&h);
        if self.ids.get(&obj.simple.id) == Some(&h) {
            self.ids.remove(&obj.simple.id);
        }
        let system = obj.physical.system;
        for (_, handle, key) in &obj.physical.controllers {
            if let Some(world) = self.physics.world_mut(system) {
                world.unregister_controller(*handle);
            }
            self.controllers.remove(key);
        }
        // `~Guided` and `~Mine`: `PhySys::DestroyPhantom`.
        let phantom = match &obj.data {
            super::KindData::Guided(g) => g.phantom,
            super::KindData::Mine(m) => m.phantom,
            _ => None,
        };
        if let (Some(phantom), Some(world)) = (phantom, self.physics.world_mut(system)) {
            world.destroy_phantom(phantom);
        }
        if let (Some(body), Some(world)) = (obj.physical.body, self.physics.world_mut(system)) {
            world.destroy_body(body);
        }
        if let Some(world) = self.physics.world_mut(system) {
            for part in &obj.physical.free_parts {
                world.destroy_body(part.body);
            }
        }
        self.end_ambient(h);
        self.end_playbacks(&mut obj);
        if let Some(instance) = obj.engine.instance {
            self.instances.retain(|_, v| *v != h);
            self.scene.destroy_instance(instance);
        }
        for sys in self.systems.values_mut() {
            for list in sys.lists.values_mut() {
                list.retain(|x| *x != h);
            }
        }
        self.always_update.retain(|x| *x != h);
        self.behavior_managers.remove(&h);
        // `~CArchGroup`: the pieces a server's separations split off, which
        // nobody took over (D1083).
        let pieces: Vec<ObjHandle> = obj
            .equipped
            .iter()
            .flat_map(|eq| &eq.arch_groups)
            .filter_map(|g| g.destroyed_obj)
            .collect();
        for piece in pieces {
            self.remove_now(piece);
        }
    }

    // ---- assets -----------------------------------------------------------------------------

    /// Loads an archetype file into the scene and makes an instance of it
    /// (`Root::load` and `create_instance`); `None` without assets or when
    /// the file does not load.
    pub(crate) fn create_scene_instance(&mut self, path: &[u8]) -> Option<InstanceId> {
        let archetype = self.scene_archetype(path)?;
        let instance = self.scene.create_instance(archetype);
        neuron_core::scene::mesh_sphere::apply_pending(&mut self.scene);
        instance
    }

    /// `Root::load`: the archetype of a file, from the scene when it holds
    /// it already. The scene keeps it.
    fn scene_archetype(&mut self, path: &[u8]) -> Option<neuron_core::scene::ArchetypeId> {
        let assets = self.assets.as_ref()?;
        if path.is_empty() {
            return None;
        }
        // An archetype the scene already holds needs no file
        // (`CreateArchetypeHandle` finds it by name first).
        if let Ok(Some(archetype)) = self.scene.create_archetype_handle(path, None) {
            return Some(archetype);
        }
        let mut fs = UtfFileSystem::open(
            &assets.host,
            &FsDesc::read(path).with_implementation(b"UTF"),
        )
        .ok()?;
        self.scene
            .create_archetype_handle(path, Some(&mut fs))
            .ok()
            .flatten()
    }

    /// Reads the models and collision shapes of every solar archetype, which
    /// the first system that holds one reads otherwise (port only, P6.2): a
    /// dedicated server does it as it starts, so that the first player in a
    /// system does not hold the others up. No object is made and no random
    /// number drawn. Returns how many archetypes have a model.
    pub fn read_solar_models(&mut self) -> usize {
        let solars: Vec<u32> = self.data.archetypes.solars.keys().copied().collect();
        let mut read = 0;
        for archetype in solars {
            let path = self.archetype_path(super::ObjectKind::Solar, archetype);
            if self.scene_archetype(&path).is_some() {
                read += 1;
                if let Some(parts) = self.surface_parts(archetype, &path) {
                    for &part_id in parts.keys() {
                        parts.shape(part_id);
                    }
                }
            }
        }
        read
    }

    /// The materials of a planet's archetype loaded before its mesh
    /// (`PreloadSystemObjectArchetypes`: `CliObjPreloadMaterials`, then the
    /// archetype), for the scale its atmosphere gives its sphere. Only a
    /// world in a client's process has them, and only a planet's file
    /// (`.sph`) needs them.
    pub(crate) fn load_atmosphere(&mut self, path: &[u8], root: &Root) {
        if !self.config.in_client()
            || !path.to_ascii_lowercase().ends_with(b".sph")
            || matches!(self.scene.create_archetype_handle(path, None), Ok(Some(_)))
        {
            return;
        }
        let Some(assets) = self.assets.as_ref() else {
            return;
        };
        for (file, _) in &root.material_paths {
            let file = self.strings.get(*file);
            let Ok(mut fs) = UtfFileSystem::open(
                &assets.host,
                &FsDesc::read(file).with_implementation(b"UTF"),
            ) else {
                continue;
            };
            if let Some(spheres) = self
                .scene
                .component_mut::<neuron_core::scene::mesh_sphere::MeshSpheres>()
            {
                spheres.add_materials(&mut fs);
            }
        }
    }

    /// The `.sur` parts of an archetype file (`PhyArch::LoadSurfaces` of the
    /// file with the extension `sur`), cached by archetype id.
    pub(crate) fn surface_parts(&mut self, archetype: u32, path: &[u8]) -> Option<SurParts> {
        if let Some(cached) = self.surfaces.get(&archetype) {
            return cached.clone();
        }
        let parts = self.assets.as_ref().and_then(|assets| {
            let lower = path.to_ascii_lowercase();
            if lower.ends_with(b".sph") {
                return None;
            }
            let dot = path.iter().rposition(|&c| c == b'.')?;
            let mut sur = path[..dot].to_vec();
            sur.extend_from_slice(b".sur");
            let bytes = assets.host.read_file(&sur).ok()?.data;
            let load = neuron_core::sur::load(&bytes);
            Some(Arc::new(Surfaces::new(load.parts)))
        });
        self.surfaces.insert(archetype, parts.clone());
        parts
    }

    /// The geometry of a part (`get_phy_part`), or the default part
    /// (`PhyArch::GetDefaultPart`) when the archetype has none for it.
    pub(crate) fn part_geometry(parts: Option<&SurParts>, part_id: u32) -> (Geometry, Vec<u32>) {
        if let Some((shape, hardpoints)) = parts.and_then(|p| p.shape(part_id)) {
            return (shape.clone(), hardpoints.to_vec());
        }
        (Geometry::default_part(), Vec::new())
    }

    /// The hardpoint ids of a part, as [`World::part_geometry`] gives them.
    pub(crate) fn part_hardpoint_list(parts: Option<&SurParts>, part_id: u32) -> Vec<u32> {
        parts
            .and_then(|p| p.shape(part_id))
            .map_or(Vec::new(), |(_, hardpoints)| hardpoints.to_vec())
    }

    /// `FindHardpoint_OS(instance, name)`: the hardpoint on the instance or
    /// the first of its descendants (depth first) that has it.
    #[must_use]
    pub fn find_hardpoint(
        &self,
        instance: Option<InstanceId>,
        name: &[u8],
    ) -> Option<(InstanceId, HardpointData)> {
        let id = instance?;
        let crc = name_crc32(name);
        let hardpoints = self.scene.component::<Hardpoints>()?;
        let mut stack = vec![id];
        while let Some(i) = stack.pop() {
            if let Some(arch) = self.scene.instance_archetype(i)
                && let Some(data) = hardpoints.get(arch, crc)
            {
                return Some((i, data));
            }
            let mut children = Vec::new();
            let mut cursor = None;
            while let Some(c) = self.scene.related_instance(Some(i), 1, cursor) {
                children.push(c);
                cursor = Some(c);
            }
            for c in children.into_iter().rev() {
                stack.push(c);
            }
        }
        None
    }

    /// Every instance of a tree, root first, depth first.
    pub(crate) fn instance_tree(&self, root: Option<InstanceId>) -> Vec<InstanceId> {
        let mut out = Vec::new();
        let Some(root) = root else {
            return out;
        };
        let mut stack = vec![root];
        while let Some(i) = stack.pop() {
            out.push(i);
            let mut children = Vec::new();
            let mut cursor = None;
            while let Some(c) = self.scene.related_instance(Some(i), 1, cursor) {
                children.push(c);
                cursor = Some(c);
            }
            for c in children.into_iter().rev() {
                stack.push(c);
            }
        }
        out
    }

    /// Puts an object's instance tree at its frame (the engine sync of
    /// `PhySys_SyncObjectFromBody` and `CSimple::init`'s `UpdateInstance`).
    pub(crate) fn sync_instance(&mut self, h: ObjHandle) {
        let Some(obj) = self.objects.get(h) else {
            return;
        };
        let Some(instance) = obj.engine.instance else {
            return;
        };
        let t = Transform::new(obj.engine.orientation, obj.engine.position);
        self.scene.set_instance_matrix(Some(instance), &t);
        self.scene.update_instance(Some(instance), 0);
    }

    /// Starts (or stops) recording a system's simulation units per PSI.
    pub fn set_unit_trace(&mut self, system: u32, on: bool) {
        if let Some(world) = self.physics.world_mut(system) {
            world.set_unit_trace(on);
        }
    }

    /// A system's recorded simulation units: per PSI, in the order they
    /// ran, each unit's object as `units.jsonl` names it (`CSimple::Id`,
    /// 0 for a free part, and the `ObjectClass`) and whether the movement
    /// check came to it.
    #[must_use]
    pub fn unit_trace(&self, system: u32) -> Vec<Vec<(u32, u32, bool)>> {
        let Some(world) = self.physics.world(system) else {
            return Vec::new();
        };
        world
            .unit_trace()
            .iter()
            .map(|psi| {
                psi.iter()
                    .map(|&(key, check)| {
                        let h = ObjHandle::from_key(key);
                        let (id, class) = if h.generation() == crate::object::FREE_PART_GENERATION {
                            (0, crate::object::FREE_PART_CLASS)
                        } else {
                            self.objects
                                .get(h)
                                .map_or((0, 0), |o| (o.simple.id, o.kind.class()))
                        };
                        (id, class, check)
                    })
                    .collect()
            })
            .collect()
    }

    /// A system's recorded unit cores of the first PSIs
    /// ([`PhysicsWorld::unit_core_trace`]).
    #[must_use]
    pub fn unit_core_trace(&self, system: u32) -> Vec<Vec<neuron_core::physics::world::UnitCore>> {
        self.physics
            .world(system)
            .map(|w| w.unit_core_trace().to_vec())
            .unwrap_or_default()
    }

    /// IVP's process-wide random seed (`IVP_FastRandomFloat`).
    #[must_use]
    pub fn ivp_seed(&self) -> u32 {
        self.physics.ivp_seed()
    }

    /// The oracle's `psiunit` notes (PT10): with `on`, every system's
    /// physics records its units' PSIs, and the notes since the last call
    /// come back with their bodies' object ids (0 for a key with no
    /// object), system by system; off, none.
    pub fn take_psi_notes(
        &mut self,
        on: bool,
    ) -> Vec<(u32, Vec<u32>, neuron_core::physics::PsiUnitNote)> {
        let mut out = Vec::new();
        let mut notes = Vec::new();
        for (system, w) in self.physics.worlds_mut() {
            w.set_psi_notes(on);
            for n in w.take_psi_notes() {
                notes.push((system, n));
            }
        }
        for (system, n) in notes {
            let ids = n
                .keys
                .iter()
                .map(|&k| self.get(ObjHandle::from_key(k)).map_or(0, |o| o.simple.id))
                .collect();
            out.push((system, ids, n));
        }
        out
    }

    /// The oracle's `solid` and `contact` notes (D87): with `on`, every
    /// system's physics records them, and those since the last call come
    /// back system by system; off, none. [`World::noted_object`] tells what
    /// a key stands for.
    pub fn take_body_notes(&mut self, on: bool) -> Vec<(u32, neuron_core::physics::BodyNote)> {
        let mut out = Vec::new();
        for (system, w) in self.physics.worlds_mut() {
            w.set_body_notes(on);
            out.extend(w.take_body_notes().into_iter().map(|n| (system, n)));
        }
        out
    }

    /// The oracle's `buzz` notes: with `on`, every attack run's tick is
    /// noted, and those since the last call come back in order; off, none.
    pub fn take_buzz_notes(&mut self, on: bool) -> Vec<crate::ai::buzz::BuzzNote> {
        std::mem::replace(&mut self.buzz_notes, on.then(Vec::new)).unwrap_or_default()
    }

    /// The class, the id and the archetype of a body key's object: a plain
    /// object without an id for a part that hangs free of its solar, with
    /// the solar's archetype; `None` for an object that is gone.
    #[must_use]
    pub fn noted_object(&self, key: u64) -> Option<(u32, u32, u32)> {
        if let Some((owner, _)) = self.free_part(key) {
            return Some((super::class::OBJECT, 0, self.get(owner)?.archetype));
        }
        let o = self.get(ObjHandle::from_key(key))?;
        Some((o.kind.class(), o.simple.id, o.archetype))
    }

    /// The physics body of an object.
    #[must_use]
    pub fn body(&self, h: ObjHandle) -> Option<(u32, BodyHandle)> {
        let o = self.objects.get(h)?;
        Some((o.physical.system, o.physical.body?))
    }

    pub(crate) fn next_controller_key(&mut self) -> u64 {
        let k = self.next_controller;
        self.next_controller += 1;
        k
    }

    /// The world transform of an instance.
    #[must_use]
    pub fn instance_frame(&self, instance: Option<InstanceId>) -> (Matrix, Vector) {
        let t = self.scene.instance_transform(instance);
        (t.rotation, t.translation)
    }

    pub(crate) fn take_behavior(&mut self) -> Option<Box<dyn BehaviorHook>> {
        self.behavior.take()
    }

    pub(crate) fn put_behavior(&mut self, hook: Option<Box<dyn BehaviorHook>>) {
        if self.behavior.is_none() {
            self.behavior = hook;
        }
    }

    pub(crate) fn list(&self, system: u32, list: TickList) -> Vec<ObjHandle> {
        self.systems
            .get(&system)
            .and_then(|s| s.lists.get(&list))
            .cloned()
            .unwrap_or_default()
    }

    pub(crate) fn always_update(&self) -> &[ObjHandle] {
        &self.always_update
    }
}

/// The request of the ticking ship's behaviour that the server at hand
/// works on ([`World::tick_request_open`]).
#[derive(Clone, Debug)]
struct TickRequest {
    /// Whether the behaviour's `OnResult` keeps the request on an answer
    /// (type, response, `Arg3`).
    keeps: fn(i32, i32, i32) -> bool,
    /// The answers so far, oldest first.
    answers: Vec<crate::ai::world::RequestAnswer>,
}

/// What the behaviour ticks with the server at hand have done
/// ([`World::tick_counts`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TickCounts {
    /// The requests and reports handed to the server inside a tick, where
    /// the behaviour made them.
    pub served: u32,
    /// The times a report or request had to wait for its tick's end behind
    /// a trade lane's start or end of the same tick (D730).
    pub held: u32,
    /// The calls on a ship's behaviour manager that did nothing because the
    /// manager was in its tick: the server keeps what it knows how to keep
    /// for the tick's end (an order, an answer, a notification); these are
    /// the rest, which the reference would have run inside the tick.
    pub misses: u32,
}
