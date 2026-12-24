//! The client's trade-lane ring runtime (`Client/Space/tradelane.cpp`,
//! `tradelane_fx.cpp`; work packages P5.4 and P5.6): for each lane ring and
//! side a ship travels through, the client keeps a node with the ids of the
//! ships on it, a watch of the ring's game object, a glow fade and the
//! ring's `tl_ring_active` effect. A ship in a lane keeps its node, its two
//! effect companions and two flag bytes (`+0x160` to `+0x185` of the C++
//! game object), here a [`ShipLane`] by its game object.
//!
//! - [`TradeLanes::start_command`] (`TradeLaneStartCommand`) puts a ship
//!   on the node of the entrance ring (or the exit ring for a fast exit) on
//!   the side the rings are linked, riding the lane;
//!   [`TradeLanes::ship_stop`] (`TradeLaneShipStop`) takes it off.
//! - [`TradeLanes::detach_tick`] (`TradeLaneDetachTick`), once per frame
//!   after the collision pass: a player's ship that stopped using its lane
//!   leaves its node; then each live node passes over its ships (the enter,
//!   splash and exit points by their time to the ring, and a ship that
//!   passed the ring moves on to the next ring's node, or off the lane at
//!   the last), updates its glow, and goes to the free list when it has no
//!   ship and no glow left.
//! - [`TradeLanes::ring_side_command`] (`TradeLaneRingSideCommand`), from
//!   the server's activation of a lane ring: a ship joins the node of the
//!   ring's side it comes from, or leaves its node.
//! - [`TradeLanes::shutdown`] (`TradeLaneShutdown`) when the system is
//!   left.
//!
//! The ship's motion is not here: the client's lane run of the player's own
//! ship is `CShip::go_tradelane` ([`game_sim::object::World::go_tradelane`]),
//! and another ship moves as its server moves it. The nodes only follow the
//! ships past the rings for the effects and the lane's name.
//!
//! The effects (`CliCreateEffectOneShotOn` and its world, camera and
//! tunnel forms, the companions' stops, the glow's intensity) are counted
//! in [`TradeLanes::effects`] by name and kept in order in
//! [`TradeLanes::requests`], which the space frame makes
//! ([`crate::lane_effects`]); the companions' liveness comes back through
//! [`TradeLanes::note_alive`]. The exit's lane name for the NeuroNet
//! arrival text is kept in [`TradeLanes::arrival_text`], which the client
//! shows after the space frame (D1726).

use std::collections::{BTreeMap, BTreeSet};

use game_sim::object::{ObjHandle, World};
use neuron_core::diag::{self, DumpFlags};
use neuron_core::math::{Transform, Vector, transform_xform};

use crate::cli_arch::{CliArchDb, EqCompanion, TradeLaneCompanion};
use crate::objects::{ClientObjectKind, ClientObjects, GameobjKey};

/// The source path the `FDUMP` lines carry (`.rdata 005db798`).
const TRADELANE_CPP: &str = "Client\\Space\\tradelane.cpp";

/// The id bits an object id must have one of (`traverse_rings`' -2).
const ID_MASK: u32 = 0x3fff_ffff;

/// Ship `+0x184` bit 0: the node's side key.
const F184_SIDE_KEY: u8 = 0x01;
/// Ship `+0x184` bit 1: the ring side the ship was on (`get_ring_side`).
const F184_RING_SIDE: u8 = 0x02;
/// Ship `+0x184` 0x20: the travel effect started.
const F184_TRAVEL: u8 = 0x20;
/// Ship `+0x184` 0x40: the player's tunnel effect carried to the next ring.
const F184_TUNNEL_CARRIED: u8 = 0x40;
/// Ship `+0x184` 0x80: riding the lane.
const F184_RIDING: u8 = 0x80;
/// Ship `+0x185` bit 0: the splash ran.
const F185_SPLASH: u8 = 0x01;
/// Ship `+0x185` bit 1: the enter effect ran.
const F185_ENTER: u8 = 0x02;
/// Ship `+0x185` bit 2: the exit or disrupt ran.
const F185_EXIT: u8 = 0x04;

/// A node's index in the runtime's store.
type RingIndex = usize;

/// The glow fade block of a node (`+0x20`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Glow {
    /// +0x20 the larger of the activation distances.
    max: f32,
    /// +0x24 the smaller.
    min: f32,
    /// +0x28 the current value.
    scale: f32,
    /// +0x2c the rate per second.
    param: f32,
}

impl Glow {
    /// `TlGlowSetRange(Param, A, B)`: the max and min of `a` and `b` (`a`
    /// above `b` keeps `a` as the max; anything else, NaN included, `b`),
    /// the rate when above 0, else 0.
    fn set_range(&mut self, param: f32, a: f32, b: f32) {
        self.max = b;
        self.min = a;
        if a > b {
            self.min = b;
            self.max = a;
        }
        self.param = if param > 0.0 { param } else { 0.0 };
    }

    /// The value moved towards `target` (0 or 1) at the rate.
    fn toward_bound(&mut self, dt: f32, target: f32) {
        if self.scale >= target {
            if self.scale > target {
                let next = (f64::from(self.scale) - f64::from(dt) * f64::from(self.param)) as f32;
                self.scale = next;
                if next < target {
                    self.scale = target;
                }
            }
        } else {
            let next = (f64::from(dt) * f64::from(self.param) + f64::from(self.scale)) as f32;
            self.scale = next;
            if next > target {
                self.scale = target;
            }
        }
    }

    /// `TlGlowUpdate(Dt, ProbeA, ProbeB)`: towards 0 with no ship probe or
    /// the probe outside the max, 1 inside the min, a linear ramp between;
    /// the squared radii and the ramp target are wide (the FPU stack).
    fn update(&mut self, dt: f32, a: Vector, b: Option<Vector>) -> f32 {
        let Some(b) = b else {
            self.toward_bound(dt, 0.0);
            return self.scale;
        };
        let dx = (f64::from(a.x) - f64::from(b.x)) as f32;
        let dy = (f64::from(a.y) - f64::from(b.y)) as f32;
        let dz = (f64::from(a.z) - f64::from(b.z)) as f32;
        let dist_sqr = (f64::from(dx) * f64::from(dx)
            + f64::from(dy) * f64::from(dy)
            + f64::from(dz) * f64::from(dz)) as f32;
        let max_r = f64::from(self.max);
        if f64::from(dist_sqr) < max_r * max_r {
            let min_r = f64::from(self.min);
            if f64::from(dist_sqr) > min_r * min_r {
                let dist = f64::from(dist_sqr).sqrt();
                let target = 1.0 - (dist - min_r) / (max_r - min_r);
                if target <= f64::from(self.scale) {
                    if target < f64::from(self.scale) {
                        let next =
                            (f64::from(self.scale) - f64::from(dt) * f64::from(self.param)) as f32;
                        self.scale = next;
                        if f64::from(next) < target {
                            self.scale = target as f32;
                        }
                    }
                } else {
                    let next =
                        (f64::from(dt) * f64::from(self.param) + f64::from(self.scale)) as f32;
                    self.scale = next;
                    if target < f64::from(next) {
                        self.scale = target as f32;
                    }
                }
            } else {
                self.toward_bound(dt, 1.0);
            }
        } else {
            self.toward_bound(dt, 0.0);
        }
        self.scale
    }
}

/// One node (`FTradeLaneRingRuntime`, 0x40 bytes).
#[derive(Clone, Debug, Default, PartialEq)]
struct RingRuntime {
    /// +0x00 the live or free list's next node.
    next: Option<RingIndex>,
    /// +0x04 its previous node.
    prev: Option<RingIndex>,
    /// +0x0c the ids of the ships on the node, in list order.
    ships: Vec<u32>,
    /// +0x14 the watched ring game object; `None` once unwatched. A watch
    /// whose game object left the database reads as none.
    ring: Option<GameobjKey>,
    /// +0x1c the lane side.
    side_key: u8,
    /// +0x1d the ring's effect may (re)start.
    active: bool,
    /// +0x20 the glow.
    glow: Glow,
    /// +0x30 the `tl_ring_active` companion is alive.
    ring_effect: bool,
}

/// A `{head, tail, count}` list of nodes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct RingList {
    head: Option<RingIndex>,
    tail: Option<RingIndex>,
    count: i32,
}

/// A ship's lane state (`+0x160` to `+0x185` of its game object).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShipLane {
    /// +0x160 the node the ship is on.
    ring: Option<RingIndex>,
    /// +0x184 the side and progress flags.
    pub flags_184: u8,
    /// +0x185 the one-shot flags.
    pub flags_185: u8,
    /// +0x164 the ship's lane effect is alive.
    pub lane_effect: bool,
    /// +0x174 the player's tunnel effect is alive.
    pub tunnel_effect: bool,
}

impl ShipLane {
    /// Riding a lane (`+0x184` bit 0x80).
    #[must_use]
    pub fn riding(&self) -> bool {
        self.flags_184 & F184_RIDING != 0
    }

    /// On a node (`+0x160` set).
    #[must_use]
    pub fn on_ring(&self) -> bool {
        self.ring.is_some()
    }
}

/// What the runtime reads of the client: the shared world (single player),
/// the object database and the player's ship (`GetPlayerObjRW`).
#[derive(Clone, Copy)]
pub struct LaneView<'a> {
    /// The world the objects' handles name.
    pub world: &'a World,
    /// The client's objects.
    pub objects: &'a ClientObjects,
    /// The player's ship's game object.
    pub player: Option<GameobjKey>,
}

impl LaneView<'_> {
    fn handle(&self, key: GameobjKey) -> Option<ObjHandle> {
        self.objects.get(key).and_then(|o| o.handle)
    }

    fn alive(&self, key: GameobjKey) -> bool {
        self.objects.get(key).is_some()
    }

    fn id(&self, key: GameobjKey) -> u32 {
        self.objects.get(key).map_or(0, |o| o.id)
    }

    /// `get_position`; the origin for an object without a `CObject`.
    fn position(&self, key: GameobjKey) -> Vector {
        self.handle(key)
            .and_then(|h| self.world.get(h))
            .map_or(Vector::ZERO, |o| o.engine.position)
    }

    /// `get_transform`.
    fn transform(&self, key: GameobjKey) -> Transform {
        self.handle(key)
            .and_then(|h| self.world.get(h))
            .map_or(Transform::IDENTITY, |o| Transform {
                rotation: o.engine.orientation,
                translation: o.engine.position,
            })
    }

    /// `ClientObjDb_FindObject(id, bucket)`'s key.
    fn find(&self, id: u32, kind: ClientObjectKind) -> Option<GameobjKey> {
        self.objects.find(id, kind.bucket()).map(|(k, _)| k)
    }

    /// `CSolar::is_lane_ring` of the narrowed solar.
    fn is_lane_ring(&self, key: GameobjKey) -> bool {
        self.handle(key).is_some_and(|h| self.world.is_lane_ring(h))
    }
}

/// `TlVecLength`: |V| through the `0x5f3759df` inverse square root, the
/// square kept wide and only its float copy feeding the bit guess.
fn vec_length(v: Vector) -> f64 {
    let sqr = f64::from(v.x) * f64::from(v.x)
        + f64::from(v.y) * f64::from(v.y)
        + f64::from(v.z) * f64::from(v.z);
    let bits = (sqr as f32).to_bits().cast_signed();
    let y = f64::from(f32::from_bits(
        0x5f37_59df_i32.wrapping_sub(bits >> 1).cast_unsigned(),
    ));
    (1.5 - y * y * sqr * 0.5) * y * sqr
}

/// The difference of two positions, each component stored as a float.
fn delta(a: Vector, b: Vector) -> Vector {
    Vector::new(
        (f64::from(a.x) - f64::from(b.x)) as f32,
        (f64::from(a.y) - f64::from(b.y)) as f32,
        (f64::from(a.z) - f64::from(b.z)) as f32,
    )
}

/// The client's trade-lane runtime: the live and free nodes, the ships'
/// lane states and the lane effects' companions by archetype.
#[derive(Clone, Debug, Default)]
pub struct TradeLanes {
    rings: Vec<RingRuntime>,
    vacant: Vec<RingIndex>,
    live: RingList,
    free: RingList,
    ships: BTreeMap<GameobjKey, ShipLane>,
    /// `HpRightLane` and `HpLeftLane` of the first ring asked, for the
    /// process (`G_TlHpCached`).
    hardpoints: Option<(Vector, Vector)>,
    companions: BTreeMap<u32, TradeLaneCompanion>,
    /// The effect calls made, by name, with their count.
    pub effects: BTreeMap<&'static str, u32>,
    /// The effect calls made since the space frame last took them, in
    /// order ([`TradeLanes::take_effects`]).
    pub requests: Vec<LaneEffect>,
    /// The lane's space name the last exit announced
    /// (`NnArrivalTextShowNamed`), which the client takes after the space
    /// frame (D1726).
    pub arrival_text: Option<u32>,
}

/// The player's tunnel at its start (`TlOneshot14750`): turned as the
/// ring, its third column negated on side 0, at the ship.
fn tunnel_pose(ring: Transform, side: bool, ship: Vector) -> Transform {
    let mut rotation = ring.rotation;
    if !side {
        for row in &mut rotation.m {
            row[2] = -row[2];
        }
    }
    Transform::new(rotation, ship)
}

/// An effect call of the lanes, which the space frame makes with its
/// effects ([`crate::lane_effects`]; the lane code runs where the effects
/// are not at hand, in the server's deliveries and the detach tick).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LaneEffect {
    /// `CliCreateEffectOneShotOn` with the standard factory at the ship's
    /// engine index, identity, no companion: the enter, ship exit and
    /// ship disrupt effects.
    OnShip { ship: GameobjKey, effect: u32 },
    /// `tl_ship_travel` likewise, into the ship's lane companion (`+0x164`).
    ShipTravel { ship: GameobjKey, effect: u32 },
    /// `tl_player_travel` on the tunnel factory into the player's tunnel
    /// companion (`+0x174`), without an engine index at `local`: turned as
    /// the ring, its third column negated against the lane's direction, at
    /// the ship.
    PlayerTravel {
        ship: GameobjKey,
        effect: u32,
        local: Transform,
    },
    /// `CliCreateEffectWorldOneShotOn` with the standard factory at a
    /// world point, zero velocity: the ship splash.
    World { effect: u32, at: Vector },
    /// `TlPlayerCameraOneShot`: the camera-particles factory at
    /// `(0, 0, -radius)` of the ship's physical radius.
    Camera { ship: GameobjKey, effect: u32 },
    /// The ship's effects off it: the player's tunnel companion stopped and
    /// cleared (`tunnel`), a live lane companion taken off the ship's
    /// effect list.
    ShipOff { ship: GameobjKey, tunnel: bool },
    /// The node's `tl_ring_active` on the ring's engine index at its lane
    /// hardpoint, into the node's companion (`+0x30`).
    RingActive {
        node: usize,
        ring: GameobjKey,
        effect: u32,
        local: Vector,
    },
    /// `TlNotifyGlowScale`: the node's effect's intensity.
    RingGlow { node: usize, glow: f32 },
    /// The node's companion stopped and cleared.
    RingOff { node: usize },
}

impl TradeLanes {
    /// The effect calls made since the last take, in order.
    pub fn take_effects(&mut self) -> Vec<LaneEffect> {
        std::mem::take(&mut self.requests)
    }

    /// `CreateEffectCompanionAlive` of the nodes' ring effects and the
    /// ships' lane effects as the space frame's companions answer it: an
    /// effect that ended is no longer alive, so the node's may start again.
    pub fn note_alive(&mut self, ring: impl Fn(usize) -> bool, lane: impl Fn(GameobjKey) -> bool) {
        for (r, node) in self.rings.iter_mut().enumerate() {
            if node.ring_effect && !ring(r) {
                node.ring_effect = false;
            }
        }
        for (&ship, state) in &mut self.ships {
            if state.lane_effect && !lane(ship) {
                state.lane_effect = false;
            }
        }
    }

    /// Drops the lane state of the ships that are gone: the reference's is a
    /// part of the ship's game object (PT311).
    pub fn forget_gone(&mut self, objects: &ClientObjects) {
        if !self.ships.is_empty() {
            let there: BTreeSet<GameobjKey> = objects
                .bucket(ClientObjectKind::Ship)
                .map(|(key, _)| key)
                .collect();
            self.ships.retain(|key, _| there.contains(key));
        }
    }

    /// Takes the trade-lane companions of the client archetypes.
    pub fn set_companions(&mut self, cli: &CliArchDb) {
        self.companions = cli
            .equipment
            .iter()
            .filter_map(|(&k, c)| match c {
                EqCompanion::TradeLane(t) => Some((k, *t)),
                _ => None,
            })
            .collect();
    }

    /// A ship's lane state; the constructor's zeros for one never in a
    /// lane.
    #[must_use]
    pub fn ship(&self, ship: GameobjKey) -> ShipLane {
        self.ships.get(&ship).copied().unwrap_or_default()
    }

    /// The live nodes' count (`TradeLaneRingLiveCount`).
    #[must_use]
    pub fn live_count(&self) -> i32 {
        self.live.count
    }

    /// The ship ids of the live node of `ring` on `side`, in list order;
    /// `None` without one.
    #[must_use]
    pub fn ring_ships(&self, ring: GameobjKey, side: u8) -> Option<&[u32]> {
        self.live_nodes()
            .find(|&i| self.rings[i].ring == Some(ring) && self.rings[i].side_key == side)
            .map(|i| self.rings[i].ships.as_slice())
    }

    /// The glow of the live node of `ring` on `side`.
    #[must_use]
    pub fn ring_glow(&self, ring: GameobjKey, side: u8) -> Option<f32> {
        self.live_nodes()
            .find(|&i| self.rings[i].ring == Some(ring) && self.rings[i].side_key == side)
            .map(|i| self.rings[i].glow.scale)
    }

    fn live_nodes(&self) -> impl Iterator<Item = RingIndex> + '_ {
        std::iter::successors(self.live.head, |&i| self.rings[i].next)
    }

    fn lane(&mut self, ship: GameobjKey) -> &mut ShipLane {
        self.ships.entry(ship).or_default()
    }

    fn flags_184(&self, ship: GameobjKey) -> u8 {
        self.ship(ship).flags_184
    }

    fn flags_185(&self, ship: GameobjKey) -> u8 {
        self.ship(ship).flags_185
    }

    fn ship_ring(&self, ship: GameobjKey) -> Option<RingIndex> {
        self.ship(ship).ring
    }

    /// An effect call: none for an empty id (`ID_String::IsEmpty`),
    /// otherwise counted; true when made.
    fn effect(&mut self, name: &'static str, id: u32, request: LaneEffect) -> bool {
        if id == 0 {
            return false;
        }
        *self.effects.entry(name).or_default() += 1;
        self.requests.push(request);
        true
    }

    /// `TlTradeLaneCompanion`: the ring solar's first trade-lane item's
    /// companion; the constructor's values where the reference reads
    /// through null (D1726).
    fn companion(&self, view: &LaneView<'_>, ring: Option<GameobjKey>) -> TradeLaneCompanion {
        ring.and_then(|k| view.handle(k))
            .and_then(|h| view.world.get(h))
            .and_then(|o| o.equipped.as_deref())
            .and_then(|eq| eq.equipment.first(game_sim::equip::types::TRADE_LANE))
            .and_then(|e| self.companions.get(&e.arch_id))
            .copied()
            .unwrap_or_default()
    }

    /// The watched ring game object of a node, while it is registered.
    fn watched(&self, view: &LaneView<'_>, r: RingIndex) -> Option<GameobjKey> {
        self.rings[r].ring.filter(|&k| view.alive(k))
    }

    // ---- The lists.

    fn list(&mut self, live: bool) -> &mut RingList {
        if live { &mut self.live } else { &mut self.free }
    }

    /// `TlRingListInsert`: `node` before `before` (none: at the tail).
    fn list_insert(&mut self, live: bool, node: RingIndex, before: Option<RingIndex>) {
        let prev = match before {
            None => {
                let list = self.list(live);
                let prev = list.tail;
                list.tail = Some(node);
                prev
            }
            Some(b) => {
                let prev = self.rings[b].prev;
                self.rings[b].prev = Some(node);
                prev
            }
        };
        match prev {
            None => self.list(live).head = Some(node),
            Some(p) => self.rings[p].next = Some(node),
        }
        self.rings[node].next = before;
        self.rings[node].prev = prev;
        self.list(live).count += 1;
    }

    /// `TlRingListRemove`: `node` unlinked; its own links stay.
    fn list_remove(&mut self, live: bool, node: RingIndex) {
        let (prev, next) = (self.rings[node].prev, self.rings[node].next);
        match prev {
            None => self.list(live).head = next,
            Some(p) => self.rings[p].next = next,
        }
        match next {
            None => self.list(live).tail = prev,
            Some(n) => self.rings[n].prev = prev,
        }
        self.list(live).count -= 1;
    }

    /// `TlShipListFind`: the position of the ship's id on the node.
    fn ship_list_find(&self, r: RingIndex, id: u32) -> Option<usize> {
        self.rings[r].ships.iter().position(|&s| s == id)
    }

    fn bad_things() {
        diag::dump(
            DumpFlags::ERROR,
            &format!("{TRADELANE_CPP}(871) : ERROR:General:bad things (tm)"),
        );
    }

    // ---- The hardpoints.

    /// `TradeLaneRingLaneHardpoint(Ring, Side)`: `HpRightLane` (a side
    /// other than 0) or `HpLeftLane` in the ring's part space, looked up
    /// once for the process on the first ring asked; a hardpoint not found
    /// reads as the origin (the zeroed `HardpointInfo`).
    fn lane_hardpoint(
        &mut self,
        view: &LaneView<'_>,
        ring: Option<GameobjKey>,
        side: u8,
    ) -> Vector {
        let (right, left) = *self.hardpoints.get_or_insert_with(|| {
            let instance = ring
                .and_then(|k| view.handle(k))
                .and_then(|h| view.world.get(h))
                .and_then(|o| o.engine.instance);
            let local = |name: &[u8]| {
                view.world
                    .find_hardpoint_ps(instance, name)
                    .map_or(Vector::ZERO, |(_, t)| t.translation)
            };
            (local(b"HpRightLane"), local(b"HpLeftLane"))
        });
        if side != 0 { right } else { left }
    }

    // ---- The nodes.

    /// `TradeLaneRingFindOrCreate(Ring, Side, bCreate)`
    /// (`tradelane_fx.cpp:1057-1122`): the live node of the ring and side,
    /// or with `create` a new one (the free list's head first) pushed in
    /// front of the live list, its glow at 0 between the companion's
    /// activation distances. None for an object that is not a lane ring
    /// (the reference reads its narrowing through null).
    fn find_or_create(
        &mut self,
        view: &LaneView<'_>,
        ring: GameobjKey,
        side: u8,
        create: bool,
    ) -> Option<RingIndex> {
        if !view.is_lane_ring(ring) {
            return None;
        }
        if let Some(found) = self
            .live_nodes()
            .find(|&i| self.watched(view, i) == Some(ring) && self.rings[i].side_key == side)
        {
            return Some(found);
        }
        if !create {
            return None;
        }
        let node = if self.free.count == 0 {
            let fresh = RingRuntime {
                active: true,
                glow: Glow {
                    scale: 1.0,
                    ..Glow::default()
                },
                ..RingRuntime::default()
            };
            if let Some(i) = self.vacant.pop() {
                self.rings[i] = fresh;
                i
            } else {
                self.rings.push(fresh);
                self.rings.len() - 1
            }
        } else {
            let head = self.free.head?;
            self.list_remove(false, head);
            head
        };
        self.rings[node].active = true;
        self.rings[node].ring = Some(ring);
        self.rings[node].side_key = side;
        let companion = self.companion(view, Some(ring));
        // The lane hardpoint in world space, made into a transform nothing
        // reads (the lookup fills the cache).
        let _ = self.lane_hardpoint(view, Some(ring), side);
        self.rings[node].glow.scale = 0.0;
        self.rings[node]
            .glow
            .set_range(0.0, companion.activation_end, companion.activation_start);
        let head = self.live.head;
        self.list_insert(true, node, head);
        Some(node)
    }

    /// `TlNextRingGameobj`: the lane's next ring in the node's direction,
    /// while the current ring's health is not 0.
    fn next_ring(&self, view: &LaneView<'_>, r: RingIndex) -> Option<GameobjKey> {
        let h = self.watched(view, r).and_then(|k| view.handle(k))?;
        let next = view
            .world
            .traverse_rings(h, self.rings[r].side_key != 0)
            .filter(|id| id & ID_MASK != 0)?;
        if view.world.ring_health(h) == 0.0 {
            return None;
        }
        view.find(next, ClientObjectKind::Solar)
    }

    // ---- The ships' one-shots.

    fn is_player(view: &LaneView<'_>, ship: GameobjKey) -> bool {
        view.player == Some(ship)
    }

    /// `TlShipLeaveRingEffects`: the player's tunnel stopped (0x40
    /// dropped), a live lane effect off the ship, the flags and the node
    /// cleared.
    fn leave_ring_effects(&mut self, view: &LaneView<'_>, ship: GameobjKey) {
        let player = Self::is_player(view, ship);
        self.requests.push(LaneEffect::ShipOff {
            ship,
            tunnel: player,
        });
        let lane = self.lane(ship);
        if player {
            lane.tunnel_effect = false;
            lane.flags_184 &= !F184_TUNNEL_CARRIED;
        }
        lane.lane_effect = false;
        lane.flags_184 = 0;
        lane.flags_185 = 0;
        lane.ring = None;
    }

    /// `TlOneshot145a0`: the enter effect once (`+0x185` bits 0 and 1).
    fn oneshot_enter(&mut self, view: &LaneView<'_>, r: RingIndex, ship: GameobjKey) {
        let player = Self::is_player(view, ship);
        let c = self.companion(view, self.watched(view, r));
        if self.flags_185(ship) & F185_ENTER != 0 {
            return;
        }
        self.lane(ship).flags_185 |= F185_SPLASH | F185_ENTER;
        if player && c.player_enter != 0 {
            let effect = c.player_enter;
            self.effect(
                "tl_player_enter",
                effect,
                LaneEffect::OnShip { ship, effect },
            );
        } else {
            let effect = c.ship_enter;
            self.effect("tl_ship_enter", effect, LaneEffect::OnShip { ship, effect });
        }
    }

    /// `TlOneshot14750`: the travel effect once (`+0x184` 0x20): the
    /// player's tunnel, any other ship's lane effect.
    fn oneshot_travel(&mut self, view: &LaneView<'_>, r: RingIndex, ship: GameobjKey) {
        let player = Self::is_player(view, ship);
        let c = self.companion(view, self.watched(view, r));
        if self.flags_184(ship) & F184_TRAVEL != 0 {
            return;
        }
        self.lane(ship).flags_184 |= F184_TRAVEL;
        if player {
            let effect = c.player_travel;
            let ring = self
                .watched(view, r)
                .map_or(Transform::IDENTITY, |ring| view.transform(ring));
            let side = self.flags_184(ship) & F184_SIDE_KEY != 0;
            let local = tunnel_pose(ring, side, view.position(ship));
            let made = self.effect(
                "tl_player_travel",
                effect,
                LaneEffect::PlayerTravel {
                    ship,
                    effect,
                    local,
                },
            );
            self.lane(ship).tunnel_effect = made;
        } else {
            let effect = c.ship_travel;
            let made = self.effect(
                "tl_ship_travel",
                effect,
                LaneEffect::ShipTravel { ship, effect },
            );
            self.lane(ship).lane_effect = made;
        }
    }

    /// `TlOneshot14960`: the splash ahead of the next ring once (`+0x185`
    /// bit 0): the player's in camera space when the companion names one,
    /// else the ship splash at the ring's lane hardpoint.
    fn oneshot_splash(&mut self, view: &LaneView<'_>, r: RingIndex, ship: GameobjKey) {
        if self.flags_185(ship) & F185_SPLASH != 0 {
            return;
        }
        self.lane(ship).flags_185 |= F185_SPLASH;
        let player = Self::is_player(view, ship);
        let ring = self.watched(view, r);
        let c = self.companion(view, ring);
        if player && c.player_splash != 0 {
            let effect = c.player_splash;
            self.effect(
                "tl_player_splash",
                effect,
                LaneEffect::Camera { ship, effect },
            );
            return;
        }
        let side = self.flags_184(ship) & F184_SIDE_KEY;
        let local = self.lane_hardpoint(view, ring, side);
        let at = transform_xform(
            &ring.map_or(Transform::IDENTITY, |k| view.transform(k)),
            local,
        );
        let effect = c.ship_splash;
        self.effect("tl_ship_splash", effect, LaneEffect::World { effect, at });
    }

    /// `TlOneshot14bf0(Ring, Ship, bAnnounce)`: the exit once (`+0x185`
    /// bits 0 and 2). The player's: with `announce` the lane's space name
    /// for the arrival text, the tunnel stopped (0x40 dropped). A live lane
    /// effect off the ship; then the player's exit in camera space when the
    /// companion names one, else the ship exit.
    fn oneshot_exit(
        &mut self,
        view: &LaneView<'_>,
        r: RingIndex,
        ship: GameobjKey,
        announce: bool,
    ) {
        if self.flags_185(ship) & F185_EXIT != 0 {
            return;
        }
        self.lane(ship).flags_185 |= F185_SPLASH | F185_EXIT;
        let player = Self::is_player(view, ship);
        let ring = self.watched(view, r);
        let c = self.companion(view, ring);
        if player {
            if announce {
                let name = ring
                    .and_then(|k| view.handle(k))
                    .and_then(|h| view.world.get(h))
                    .and_then(|o| match &o.data {
                        game_sim::object::KindData::Solar(s) => Some(s.tradelane_space_name),
                        _ => None,
                    })
                    .unwrap_or(0);
                if name != 0 {
                    self.arrival_text = Some(name);
                }
            }
            let lane = self.lane(ship);
            lane.tunnel_effect = false;
            lane.flags_184 &= !F184_TUNNEL_CARRIED;
        }
        self.lane(ship).lane_effect = false;
        self.requests.push(LaneEffect::ShipOff {
            ship,
            tunnel: player,
        });
        if player && c.player_exit != 0 {
            let effect = c.player_exit;
            self.effect(
                "tl_player_exit",
                effect,
                LaneEffect::Camera { ship, effect },
            );
            return;
        }
        let effect = c.ship_exit;
        self.effect("tl_ship_exit", effect, LaneEffect::OnShip { ship, effect });
    }

    /// `TlLeaveOneshot14f20`: leaving a lane early unless the exit ran:
    /// the player's tunnel stopped, a live lane effect off the ship; a ring
    /// with no ship using the lane (`FClientSolarGameobj` +0x1f0, the
    /// constructor's 1, which `TradeLaneSolarLaneSwitch` would change but
    /// nothing in the reference runs, D1726) makes it a normal exit without
    /// the name, else the disrupt effect. `+0x185` bits 0 and 2 set.
    fn leave_oneshot(&mut self, view: &LaneView<'_>, r: RingIndex, ship: GameobjKey) {
        if self.flags_185(ship) & F185_EXIT != 0 {
            return;
        }
        let player = Self::is_player(view, ship);
        let c = self.companion(view, self.watched(view, r));
        if player {
            let lane = self.lane(ship);
            lane.flags_184 &= !F184_TUNNEL_CARRIED;
            lane.tunnel_effect = false;
        }
        self.lane(ship).lane_effect = false;
        self.requests.push(LaneEffect::ShipOff {
            ship,
            tunnel: player,
        });
        let lane_idle = true;
        if lane_idle {
            self.oneshot_exit(view, r, ship, false);
        } else if player && c.player_disrupt != 0 {
            let effect = c.player_disrupt;
            self.effect(
                "tl_player_disrupt",
                effect,
                LaneEffect::Camera { ship, effect },
            );
        } else {
            let effect = c.ship_disrupt;
            self.effect(
                "tl_ship_disrupt",
                effect,
                LaneEffect::OnShip { ship, effect },
            );
        }
        self.lane(ship).flags_185 |= F185_SPLASH | F185_EXIT;
    }

    /// The leave path every caller inlines: when riding the leave one-shot,
    /// then the effects off and the id erased from the node.
    fn leave_node(&mut self, view: &LaneView<'_>, r: RingIndex, ship: GameobjKey, at: usize) {
        if self.flags_184(ship) & F184_RIDING != 0 {
            self.leave_oneshot(view, r, ship);
        }
        self.leave_ring_effects(view, ship);
        self.rings[r].ships.remove(at);
    }

    /// `TlAssignShipToRing`: the ship onto the node. Already on it: only
    /// the travel effect when riding. On another: off that one first. Then
    /// the node, `+0x185` bits 0 and 2 cleared, the travel effect when
    /// riding, and the id appended.
    fn assign_ship(&mut self, view: &LaneView<'_>, r: RingIndex, ship: GameobjKey) {
        if let Some(old) = self.ship_ring(ship) {
            if old == r {
                if self.flags_184(ship) & F184_RIDING != 0 {
                    self.oneshot_travel(view, r, ship);
                }
                return;
            }
            match self.ship_list_find(old, view.id(ship)) {
                None => Self::bad_things(),
                Some(at) => self.leave_node(view, old, ship, at),
            }
        }
        let lane = self.lane(ship);
        lane.ring = Some(r);
        lane.flags_185 &= 0xfa;
        if self.flags_184(ship) & F184_RIDING != 0 {
            self.oneshot_travel(view, r, ship);
        }
        let id = view.id(ship);
        self.rings[r].ships.push(id);
    }

    /// `TlShipLeaveCurrentRing`: the ship off its node (not listed there:
    /// "bad things"); the leave one-shot only when riding and the exit has
    /// not run.
    fn leave_current_ring(&mut self, view: &LaneView<'_>, ship: GameobjKey) {
        let Some(r) = self.ship_ring(ship) else {
            return;
        };
        let Some(at) = self.ship_list_find(r, view.id(ship)) else {
            Self::bad_things();
            return;
        };
        if self.flags_184(ship) & F184_RIDING != 0 && self.flags_185(ship) & F185_EXIT == 0 {
            self.leave_oneshot(view, r, ship);
        }
        self.leave_ring_effects(view, ship);
        self.rings[r].ships.remove(at);
    }

    /// `TlRingUpdateShips`: one pass over the node's ships; the nearest one
    /// not riding (within 1e7) comes back. Gone ships and ships on another
    /// node are erased. The time to the ring (distance over speed; 2500
    /// while riding, 100 at a speed not above 1) runs the enter effect
    /// below `secs_before_enter`; while riding, the splash (a next ring) or
    /// the exit (the last ring) below their times, and a ship that passed
    /// the ring (`get_ring_side` changed) moves to the next ring's node or,
    /// at the last, has its flags cleared.
    fn update_ships(&mut self, view: &LaneView<'_>, r: RingIndex) -> Option<GameobjKey> {
        let mut nearest = None;
        let mut nearest_dist = 1.0e7_f32;
        let mut at = 0;
        while at < self.rings[r].ships.len() {
            let id = self.rings[r].ships[at];
            let Some(ship) = view.find(id, ClientObjectKind::Ship) else {
                self.rings[r].ships.remove(at);
                continue;
            };
            let c = self.companion(view, self.watched(view, r));
            if self.ship_ring(ship) != Some(r) {
                self.rings[r].ships.remove(at);
                continue;
            }
            let ring_pos = self
                .watched(view, r)
                .map_or(Vector::ZERO, |k| view.position(k));
            let dist = vec_length(delta(view.position(ship), ring_pos)) as f32;
            let mut speed = 2500.0;
            if self.flags_184(ship) & F184_RIDING == 0 {
                let v = view
                    .handle(ship)
                    .map_or(Vector::ZERO, |h| view.world.velocity(h));
                speed = vec_length(v);
            }
            let mut ratio = 100.0_f32;
            if speed > 1.0 {
                ratio = (f64::from(dist) / speed) as f32;
            }
            if ratio < c.secs_before_enter {
                self.oneshot_enter(view, r, ship);
                // `G_TlStartTravelOnEnter` is never set: no travel here.
            }
            if self.flags_184(ship) & F184_RIDING == 0 {
                if dist < nearest_dist {
                    nearest_dist = dist;
                    nearest = Some(ship);
                }
                at += 1;
                continue;
            }
            let next = self.next_ring(view, r);
            if next.is_some() {
                if ratio < c.secs_before_splash {
                    self.oneshot_splash(view, r, ship);
                }
            } else if ratio < c.secs_before_exit {
                self.oneshot_exit(view, r, ship, true);
            }
            let side = self
                .watched(view, r)
                .and_then(|k| view.handle(k))
                .and_then(|h| view.world.ring_side(h, view.position(ship)))
                .unwrap_or(true);
            let was = (self.flags_184(ship) >> 1) & 1;
            if was == u8::from(side) {
                at += 1;
                continue;
            }
            self.rings[r].ships.remove(at);
            self.lane(ship).ring = None;
            match next {
                Some(next) => {
                    let side_key = self.rings[r].side_key;
                    let new = self.find_or_create(view, next, side_key, true);
                    if self.flags_184(ship) & F184_TRAVEL != 0 && Self::is_player(view, ship) {
                        self.lane(ship).flags_184 |= F184_TUNNEL_CARRIED;
                    }
                    if let Some(new) = new {
                        self.assign_ship(view, new, ship);
                    }
                }
                None => {
                    let lane = self.lane(ship);
                    lane.flags_184 = 0;
                    lane.flags_185 = 0;
                }
            }
        }
        nearest
    }

    /// The glow tail (`tradelane_fx.cpp` `TlRingGlowTail`): the probe at
    /// the ring's lane hardpoint in world space; with a nearest ship the
    /// ring's effect restarted when it is no longer alive and the node is
    /// active, and the glow against that ship; false when the node has no
    /// ship and the glow is at or below 0.001.
    fn glow_tail(
        &mut self,
        view: &LaneView<'_>,
        r: RingIndex,
        nearest: Option<GameobjKey>,
        dt: f32,
    ) -> bool {
        let ring = self.watched(view, r);
        let side = self.rings[r].side_key;
        let local = self.lane_hardpoint(view, ring, side);
        let probe = transform_xform(
            &ring.map_or(Transform::IDENTITY, |k| view.transform(k)),
            local,
        );
        let mut probe_ship = None;
        if let Some(ship) = nearest {
            probe_ship = Some(view.position(ship));
            if !self.rings[r].ring_effect && self.rings[r].active {
                let c = self.companion(view, ring);
                let local = self.lane_hardpoint(view, ring, side);
                let effect = c.ring_active;
                let made = match ring {
                    Some(owner) => self.effect(
                        "tl_ring_active",
                        effect,
                        LaneEffect::RingActive {
                            node: r,
                            ring: owner,
                            effect,
                            local,
                        },
                    ),
                    None => false,
                };
                self.rings[r].ring_effect = made;
            }
        }
        let glow = self.rings[r].glow.update(dt, probe, probe_ship);
        // Only a greater glow keeps the node (NaN does not).
        let lit = f64::from(glow) > 0.001;
        if self.rings[r].ships.is_empty() && !lit {
            return false;
        }
        // `TlNotifyGlowScale`: the ring effect's intensity.
        if self.rings[r].ring_effect {
            *self.effects.entry("tl_ring_active_intensity").or_default() += 1;
            self.requests.push(LaneEffect::RingGlow { node: r, glow });
        }
        true
    }

    /// `TlRingKeepAlive`: false once the ring game object is gone; else
    /// the ship pass and the glow tail.
    fn keep_alive(&mut self, view: &LaneView<'_>, r: RingIndex, dt: f32) -> bool {
        if self.watched(view, r).is_none() {
            return false;
        }
        let nearest = self.update_ships(view, r);
        self.glow_tail(view, r, nearest, dt)
    }

    /// `TlDestroyRingRuntime`: every listed ship still registered leaves
    /// its effects, every entry goes, and the ring's effect stops.
    fn destroy_runtime(&mut self, view: &LaneView<'_>, r: RingIndex) {
        let ids = std::mem::take(&mut self.rings[r].ships);
        for id in ids {
            if let Some(ship) = view.find(id, ClientObjectKind::Ship) {
                self.leave_ring_effects(view, ship);
            }
        }
        self.rings[r].ring_effect = false;
        self.requests.push(LaneEffect::RingOff { node: r });
    }

    // ---- The entry points.

    /// `TradeLaneStartCommand(Entrance, Exit, Ship, SideByte)`
    /// (`tradelane_fx.cpp:1124-1197`): the lane runs forward when the ring
    /// after the entrance ring is the exit ring, backward when the one
    /// before is; any other pair is reported and ignored (false). The ship
    /// goes onto the node of the exit ring (with `side_byte`, a fast exit)
    /// or the entrance ring on that side, off any other node, riding, with
    /// the exit ring's side it is on; with `side_byte` the enter effect
    /// counts as done.
    pub fn start_command(
        &mut self,
        view: &LaneView<'_>,
        entrance: GameobjKey,
        exit: GameobjKey,
        ship: GameobjKey,
        side_byte: bool,
    ) -> bool {
        let exit_id = view.id(exit);
        let next = |forward| {
            view.handle(entrance)
                .and_then(|h| view.world.traverse_rings(h, forward))
                .filter(|id| id & ID_MASK != 0)
        };
        let lane_side = if next(true) == Some(exit_id) {
            1
        } else if next(false) == Some(exit_id) {
            0
        } else {
            diag::dump(
                DumpFlags::ERROR,
                &format!(
                    "{TRADELANE_CPP}(956) : ERROR:General:server passed non-contigious ring \
                     information.... start tradlane command ignored"
                ),
            );
            return false;
        };
        let anchor = if side_byte { exit } else { entrance };
        let Some(new) = self.find_or_create(view, anchor, lane_side, true) else {
            return false;
        };
        if let Some(old) = self.ship_ring(ship)
            && old != new
        {
            let _ = self.find_or_create(view, anchor, lane_side, true);
            if let Some(old) = self.ship_ring(ship) {
                match self.ship_list_find(old, view.id(ship)) {
                    None => Self::bad_things(),
                    Some(at) => self.leave_node(view, old, ship, at),
                }
            }
        }
        let ring_side = view
            .handle(exit)
            .and_then(|h| view.world.ring_side(h, view.position(ship)))
            .unwrap_or(false);
        let side_key = self.rings[new].side_key;
        let lane = self.lane(ship);
        let mut flags = lane.flags_184;
        let side_bit = u8::from(ring_side) << 1;
        flags = (((side_bit ^ flags) & F184_RING_SIDE) ^ flags) | F184_RIDING;
        flags = ((side_key ^ flags) & F184_SIDE_KEY) ^ flags;
        lane.flags_184 = flags;
        if side_byte {
            lane.flags_185 |= F185_ENTER;
        }
        if let Some(current) = self.ship_ring(ship) {
            if current == new {
                if self.flags_184(ship) & F184_RIDING != 0 {
                    self.oneshot_travel(view, new, ship);
                }
                return true;
            }
            self.leave_current_ring(view, ship);
        }
        let lane = self.lane(ship);
        lane.ring = Some(new);
        lane.flags_185 &= 0xfa;
        if self.flags_184(ship) & F184_RIDING != 0 {
            self.oneshot_travel(view, new, ship);
        }
        let id = view.id(ship);
        self.rings[new].ships.push(id);
        true
    }

    /// `TradeLaneShipStop` (`tradelane_fx.cpp:1199-1205`): the ship off its
    /// node, with the exit or disrupt when it was riding.
    pub fn ship_stop(&mut self, view: &LaneView<'_>, ship: GameobjKey) {
        self.leave_current_ring(view, ship);
    }

    /// `TradeLaneShipGoHandler` (`tradelane_fx.cpp:1207-1212`): after the
    /// ship's own `go_tradelane`, the start command without a fast exit.
    pub fn ship_go(
        &mut self,
        view: &LaneView<'_>,
        ship: GameobjKey,
        entrance: GameobjKey,
        exit: GameobjKey,
    ) -> bool {
        self.start_command(view, entrance, exit, ship, false)
    }

    /// `TradeLaneDetachTick(Dt)` (`tradelane_fx.cpp:1214-1265`): a player's
    /// ship riding a lane it no longer uses leaves its node and both its
    /// effects stop; then each live node runs its ship pass and glow, and
    /// one they reject goes to the tail of the free list, emptied. The walk
    /// keeps the reference's cursor: after a rejected node it goes on from
    /// the node after the rejected one's successor, and from the head again
    /// when the rejected node was the last.
    pub fn detach_tick(&mut self, view: &LaneView<'_>, dt: f32) {
        if let Some(player) = view.player {
            let ship = view
                .handle(player)
                .filter(|&h| view.world.get(h).and_then(|o| o.as_ship()).is_some());
            if let Some(h) = ship
                && !view.world.is_using_tradelane(h)
                && self.flags_184(player) & F184_RIDING != 0
            {
                if let Some(r) = self.ship_ring(player) {
                    match self.ship_list_find(r, view.id(player)) {
                        None => Self::bad_things(),
                        Some(at) => self.leave_node(view, r, player, at),
                    }
                }
                let lane = self.lane(player);
                lane.lane_effect = false;
                lane.tunnel_effect = false;
                self.requests.push(LaneEffect::ShipOff {
                    ship: player,
                    tunnel: true,
                });
            }
        }
        let mut cursor: Option<RingIndex> = None;
        loop {
            let node = match cursor {
                None => self.live.head,
                Some(c) => self.rings[c].next,
            };
            let Some(node) = node else {
                break;
            };
            if self.keep_alive(view, node, dt) {
                cursor = Some(node);
                continue;
            }
            cursor = self.rings[node].next;
            self.list_remove(true, node);
            self.list_insert(false, node, None);
            self.destroy_runtime(view, node);
        }
    }

    /// `TradeLaneShutdown` (`tradelane_fx.cpp:1267-1309`), when the system
    /// is left: live nodes to the free list with their ships' effects off,
    /// then the free nodes destroyed. Both walks keep the reference's
    /// cursor, which looks next at the successor of the handled node's
    /// successor and stops as soon as that lookup is none, so a node can
    /// stay behind on either list.
    pub fn shutdown(&mut self, view: &LaneView<'_>) {
        let mut after: Option<RingIndex> = None;
        loop {
            let node = match after {
                None => self.live.head,
                Some(a) => self.rings[a].next,
            };
            let Some(node) = node else {
                break;
            };
            after = self.rings[node].next;
            self.list_remove(true, node);
            self.list_insert(false, node, None);
            self.destroy_runtime(view, node);
        }
        let mut after: Option<RingIndex> = None;
        loop {
            let node = match after {
                None => self.free.head,
                Some(a) => self.rings[a].next,
            };
            let Some(node) = node else {
                break;
            };
            after = self.rings[node].next;
            self.list_remove(false, node);
            // `TlRingRuntimeDestruct` and `delete`.
            self.destroy_runtime(view, node);
            self.rings[node] = RingRuntime::default();
            self.vacant.push(node);
        }
    }

    /// `TradeLaneRingSideCommand(Ring, ShipId, bActivate)`
    /// (`tradelane_fx.cpp:1311-1375`): nothing without the ship.
    /// Deactivated, the ship leaves its node and the node's ship pass and
    /// glow run at once. Activated, a ship already on a node is reported
    /// and taken off it first; then it joins the ring's node of the side
    /// it comes from (`get_lane_direction`, reported and ignored when the
    /// ring answers none).
    pub fn ring_side_command(
        &mut self,
        view: &LaneView<'_>,
        ring: GameobjKey,
        ship_id: u32,
        activate: bool,
    ) {
        let Some(ship) = view.find(ship_id, ClientObjectKind::Ship) else {
            return;
        };
        if !activate {
            let Some(r) = self.ship_ring(ship) else {
                return;
            };
            let Some(at) = self.ship_list_find(r, view.id(ship)) else {
                Self::bad_things();
                return;
            };
            self.leave_node(view, r, ship, at);
            if self.watched(view, r).is_none() {
                return;
            }
            let nearest = self.update_ships(view, r);
            let _ = self.glow_tail(view, r, nearest, 0.0);
            return;
        }
        if let Some(old) = self.ship_ring(ship) {
            diag::dump(
                DumpFlags::WARNING,
                &format!(
                    "{TRADELANE_CPP}(1060) : *** WARNING: tradelane activate: server activating \
                     a tradelane twice for the same ship. ignoring. "
                ),
            );
            match self.ship_list_find(old, view.id(ship)) {
                None => Self::bad_things(),
                Some(at) => {
                    self.leave_node(view, old, ship, at);
                    let _ = self.keep_alive(view, old, 0.0);
                }
            }
        }
        let direction = view
            .handle(ring)
            .and_then(|h| view.world.lane_direction(h, view.position(ship)));
        let Some(direction) = direction else {
            diag::dump(
                DumpFlags::WARNING,
                &format!(
                    "{TRADELANE_CPP}(1069) : *** WARNING:  couldnt find lane direction for \
                     activation effect. ignoring. "
                ),
            );
            return;
        };
        if let Some(new) = self.find_or_create(view, ring, u8::from(direction), true) {
            self.assign_ship(view, new, ship);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
