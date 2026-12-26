//! The in-space frame's simulation half (`UpdateSpaceState`,
//! `space_state.cpp:1017-1100`; work package P5.4b) in single player: the
//! client's object updates (`ClientObjDb_UpdateAll` and the game objects'
//! `update` slots), the joint animations (`AnimDB::Update`), the physics
//! step (`PhySys::Update`) and the beams (`ClientObjDb_MoveBeams`), over
//! the shared world (record 0002: in single player only the client steps
//! physics; game-logic's `steps_physics` answers false).
//!
//! In single player a game object's `update` runs its object's
//! `CObject::update(dt, UPDATE_DEFAULT)` only for the local player's own
//! objects (ships, guided missiles, mines, countermeasures, loot:
//! `FClientShipGameobj::update`, `GameobjOwnerUpdate`), every beam's always
//! (`FClientBeamGameobj::update`), and nothing for solars and asteroids
//! (theirs runs in multiplayer only). The game objects' own parts (actions,
//! effects, the jump, the bay countdown) are [`crate::space_state`]'s.
//!
//! After the beams the collision pass (`ClientObjDb_ProcessCollisions`,
//! [`process_collisions`]): every live bullet's ray, then each collision
//! event to both sides' `Slot194`. What the sides report to the local
//! server (`SPMunitionCollision`, `SPObjCollision`) is returned for the
//! frame to send; the munitions' hits and the collisions come back in
//! [`FrameHits`] for the hit effects and the HUD's damage arrows (D1117).
//!
//! The render half (`UpdateMouseFlightDirection` after the scene begins,
//! [`crate::player_behavior::PlayerFlight::update_mouse_flight`], the
//! camera's update and draw) is the frame's caller's.

use game_sim::equip::{EquipEvent, SubObjId};
use game_sim::object::world::{AiChange, Contact, ServerHooks, ServerRequest};
use game_sim::object::{KindData, update_flags};
use game_sim::object::{ObjHandle, ObjectKind, World};
use game_sim::protocol::common::{
    ActivateCruise, ActivateEquip, ActivateThrusters, CommonMessage, GoTradeLane, SetTarget,
    StopTradeLane, TractorObjects,
};
use game_sim::protocol::to_server::{
    BadlandsObjCollision, JumpInComplete, LaunchComplete, MunCollision, ObjCollision,
    RequestCancel, RequestEvent,
};
use game_sim::protocol::{ClientMessage, ToServer};
use neuron_core::diag::tick_profile::{self, ClientTickSection};
use neuron_core::math::Vector;

use crate::hit_effects::{CollisionHit, MunitionHit};
use crate::objects::{ClientObjectKind, ClientObjects};

/// `CObject::UPDATE_DEFAULT`.
pub const UPDATE_DEFAULT: u32 = 0;

/// The `CObject::update` flags a game object's `update` runs its object
/// with; `None` for no update. Another player's or the server's object is
/// the server's in single player, and gets the dumb update on a remote
/// server, a solar with them.
fn update_flags_of(
    kind: ClientObjectKind,
    owner: Option<u32>,
    player: u32,
    single_player: bool,
) -> Option<u32> {
    let dumb = (!single_player).then_some(update_flags::UPDATE_DUMB);
    // An object without a CSimple reads as the player's (`NarrowObject(.., 3)`
    // null gives `GetPlayerConnectionId()`).
    let own = owner.is_none_or(|o| o == player);
    let flags = if own { Some(UPDATE_DEFAULT) } else { dumb };
    match kind {
        ClientObjectKind::Beam => Some(UPDATE_DEFAULT),
        ClientObjectKind::Ship | ClientObjectKind::Loot => flags,
        // Their clocks alone (`GameobjOwnerUpdate`): their end, fuse and
        // steering are the server's.
        ClientObjectKind::Guided | ClientObjectKind::Mine | ClientObjectKind::CounterMeasure => {
            flags.map(|f| f | update_flags::CLIENT)
        }
        ClientObjectKind::Solar => dumb,
        ClientObjectKind::Asteroid
        | ClientObjectKind::DynamicAsteroid
        | ClientObjectKind::Object => None,
    }
}

/// What the local player's own objects' updates send the server: the
/// behaviour ticks' requests ([`server_messages`], PT39) and the end of a
/// launch or a jump-in. In single player the server skips
/// the player's ship's update (game-logic's `ship::object_update`), so
/// the client's update is the only one that runs its behaviour.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerRequests {
    /// The messages, in order.
    pub messages: Vec<ToServer>,
    /// The voice lines the player's tractor asked for (`NnVoiceEnqueue(id,
    /// 0)`), in order.
    pub voices: Vec<(u32, bool)>,
    /// The counter-measure droppers that saw a missile come at their ship
    /// (`FCliCmDropperFx::notify`, `Event_0x19`), in order, each with its
    /// ship: it is fired along its barrel (PT181). The ship is one of this
    /// connection's: the player's, or another the server handed over as its
    /// jump began (`SendServerSystemSwitchOut`).
    pub droppers: Vec<(ObjHandle, SubObjId)>,
    /// The player's ship, whose tractor alone speaks
    /// (`FCliTractorEquipFx::notify`'s `GetPlayerObjRW` test); `None`
    /// leaves every updated ship's lines in.
    pub player_ship: Option<ObjHandle>,
}

/// `FCliTractorEquipFx::notify`'s lines of the player's tractor: loot
/// refused while no arm is out (`Event_0x14`), or lost by the only arm that
/// is (`Event_0x15`). Without contents there is no line.
fn tractor_line(event: EquipEvent) -> Option<&'static [u8]> {
    use game_sim::equip::misc::TractorFailure as F;
    let code = match event {
        EquipEvent::TractorRefused { code, arms: 0 }
        | EquipEvent::TractorArmLost { code, arms: 1 } => code,
        _ => return None,
    };
    match code {
        F::OutOfRange => Some(b"target_out_of_range"),
        F::CargoFull | F::ShieldBattFull | F::RepairKitFull | F::AmmoFull => {
            Some(b"nnv_tractor_failure")
        }
        F::Ok | F::NoContents => None,
    }
}

impl ServerHooks for PlayerRequests {
    fn server_requests(&mut self, world: &mut World, requests: Vec<ServerRequest>) {
        self.messages.extend(server_messages(world, &requests));
    }

    /// The server's equipment wrappers listen to the shared ship's items
    /// (`SrvTractor::notify` takes the arm's loot into the hold), and the
    /// client's own to the ships this connection updates.
    fn equip_event(&mut self, world: &mut World, h: ObjHandle, equip: SubObjId, event: EquipEvent) {
        if let Some(line) = tractor_line(event)
            && self.player_ship.is_none_or(|p| p == h)
            && world.get(h).is_some_and(|o| o.as_ship().is_some())
        {
            self.voices.push((neuron_core::id::create_id(line), false));
        }
        // Only an object of this connection is updated with its scanner
        // on, so the dropper's host is its own (the notify's owner test).
        // The server fires the others'.
        if event == EquipEvent::IncomingMissile {
            self.droppers.push((h, equip));
        }
        if world.config().single_player {
            world.leave_equip_event(h, equip, event);
        }
    }

    /// `slot_70` (`client_gameobj.cpp:4064-4070`): the launch is over, with
    /// the base's id.
    fn launch_complete(&mut self, world: &mut World, object: ObjHandle, base: u32) {
        let ship = world.get(object).map_or(0, |o| o.simple.id);
        let complete = LaunchComplete {
            field_00: base,
            field_04: ship,
        };
        self.messages
            .push(ToServer::Client(ClientMessage::LaunchComplete(complete)));
    }

    /// `slot_74` (`:4072-4078`): the ship arrived in `system`.
    fn jump_in_complete(&mut self, world: &mut World, object: ObjHandle, system: u32) {
        let ship = world.get(object).map_or(0, |o| o.simple.id);
        let complete = JumpInComplete {
            field_00: system,
            field_04: ship,
        };
        self.messages
            .push(ToServer::Client(ClientMessage::JumpInComplete(complete)));
    }
}

/// What `FClientShipGameobj`'s `IObjAffect` slots send the local server
/// for the requests the player's ship's behaviour made, in order
/// (`client_gameobj.cpp:3865-3958`): `slot_5c`'s `IServer::RequestEvent`
/// (the type, the ship, the target, the second id, the flag), `slot_60`'s
/// `RequestCancel` (the type, the ship, the target, the argument),
/// `go_tradelane`'s `GoTradelane` (the ship, both rings, the fast exit) and
/// `stop_tradelane`'s `StopTradelane` (the ship, the entrance ring, the
/// exit ring). The world already made the ship's part (the callback kept,
/// the lane action, the behaviour's own lane event). The changes the
/// behaviour made to the ship ([`change_message`]) go to a remote server
/// only: the shared world of single player already holds them (D1728). The
/// shots and the content reports are not sent.
pub fn server_messages(world: &World, requests: &[ServerRequest]) -> Vec<ToServer> {
    let id = |h: ObjHandle| world.get(h).map_or(0, |o| o.simple.id);
    let mut out = Vec::new();
    for r in requests {
        match *r {
            ServerRequest::Request {
                ship,
                kind,
                target,
                second,
                flag,
            } => out.push(ToServer::Client(ClientMessage::RequestEvent(
                RequestEvent {
                    event_type: kind as u8,
                    arg1: id(ship),
                    arg2: target,
                    arg3: second,
                    field_10: flag as u8,
                },
            ))),
            ServerRequest::Cancel {
                ship,
                kind,
                target,
                arg,
            } => out.push(ToServer::Client(ClientMessage::RequestCancel(
                RequestCancel {
                    event_type: kind as u8,
                    arg1: id(ship),
                    arg2: target,
                    field_0c: arg as u8,
                },
            ))),
            ServerRequest::GoTradeLane {
                ship,
                entrance,
                exit,
                fast_exit,
                ..
            } => out.push(ToServer::Common(CommonMessage::GoTradeLane(GoTradeLane {
                object_id: id(ship),
                tradelane_ring1: entrance,
                tradelane_ring2: exit,
                field_0c: u8::from(fast_exit),
            }))),
            ServerRequest::StopTradeLane {
                ship,
                entrance,
                exit,
                ..
            } => out.push(ToServer::Common(CommonMessage::StopTradeLane(
                StopTradeLane {
                    ship_id: id(ship),
                    tradelane_ring1: entrance,
                    tradelane_ring2: exit,
                },
            ))),
            ServerRequest::Changed { ship, change } if !world.config().single_player => {
                out.push(ToServer::Common(change_message(world, id(ship), change)));
            }
            _ => {}
        }
    }
    out
}

/// A change of the ship `object_id` by its behaviour as its slots send it:
/// `set_target` and `slot_44` (`SetTarget`), `slot_50` (`ActivateCruise`),
/// `slot_54` (`ActivateThrusters`), `slot_4c` (`ActivateEquip`), `slot_40`
/// (`TractorObjects`).
fn change_message(world: &World, object_id: u32, change: AiChange) -> CommonMessage {
    match change {
        AiChange::Target {
            equip,
            target,
            sub_target,
        } => CommonMessage::SetTarget(SetTarget {
            object_id,
            target_id: target.and_then(|t| world.get(t)).map_or(0, |o| o.simple.id),
            sub_obj_id: equip,
            target_sub_obj_id: sub_target,
        }),
        AiChange::Cruise { engage, instant } => CommonMessage::ActivateCruise(ActivateCruise {
            object_id,
            active: u8::from(engage),
            field_05: u8::from(instant),
        }),
        AiChange::Thrusters(on) => CommonMessage::ActivateThrusters(ActivateThrusters {
            object_id,
            active: u8::from(on),
        }),
        AiChange::Equip { equip, on } => CommonMessage::ActivateEquip(ActivateEquip {
            object_id,
            equip_id: equip,
            active: u8::from(on),
        }),
        AiChange::Tractor { equip, target } => CommonMessage::TractorObjects(TractorObjects {
            object_id,
            tractor_equip_id: equip,
            target_ids: vec![target],
        }),
    }
}

/// `ClientObjDb_UpdateAll(dt)`: every object in the reference's order
/// ([`ClientObjects::update_order`]). `player` is the connection id
/// (`GetPlayerConnectionId`). The requests the updates' behaviour ticks
/// made of the server come back, in order, as the messages
/// [`server_messages`] makes of them, with the lines its tractor asked for.
pub fn update_all(
    world: &mut World,
    objects: &ClientObjects,
    player: u32,
    dt: f32,
) -> PlayerRequests {
    update_all_of(world, objects, player, None, dt)
}

/// [`update_all`] with the player's ship named
/// ([`PlayerRequests::player_ship`]).
fn update_all_of(
    world: &mut World,
    objects: &ClientObjects,
    player: u32,
    player_ship: Option<ObjHandle>,
    dt: f32,
) -> PlayerRequests {
    let mut hooks = PlayerRequests {
        player_ship,
        ..PlayerRequests::default()
    };
    let single_player = world.config().single_player;
    for key in objects.update_order() {
        let Some(object) = objects.get(key) else {
            continue;
        };
        let kind = object.kind;
        // `FClientShipGameobj::update` and `FClientProjectileGameobj::update`
        // return for an object marked done (`Slot158`).
        let skips_done = matches!(
            kind,
            ClientObjectKind::Ship
                | ClientObjectKind::Guided
                | ClientObjectKind::Mine
                | ClientObjectKind::CounterMeasure
        );
        if skips_done && objects.is_done(key) {
            continue;
        }
        let Some(h) = object.handle else {
            continue;
        };
        let owner = world
            .get(h)
            .filter(|o| o.kind != game_sim::object::ObjectKind::DynamicAsteroid)
            .map(|o| o.simple.owner_player);
        // `SendServerDestroyObject`'s `SetOwnerPlayer`: a destroyed
        // object is the player's from its death on.
        let owner = if world.client_took(h) {
            Some(player)
        } else {
            owner
        };
        if let Some(flags) = update_flags_of(kind, owner, player, single_player) {
            world.update_object_hooked(h, dt, flags, &mut hooks);
        }
    }
    hooks
}

/// Who the local player is, as the client's objects read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalPlayer {
    /// The connection's id (`GetPlayerConnectionId`).
    pub connection: u32,
    /// The player's ship's id (`GetPlayerCharacterId`).
    pub ship: u32,
    /// The player's collisions are suppressed
    /// (`StarSysSuppressPlayerCollisions`; read on a remote server only).
    pub collisions_suppressed: bool,
}

/// The simulation half of `UpdateSpaceState`: the object
/// updates, `AnimDB::Update`, `PhySys::Update` of the active system (whose
/// phantoms' listeners hear inside it what enters and leaves them,
/// [`World::client_phantom_events`]), `ClientObjDb_MoveBeams` and `ClientObjDb_ProcessCollisions`, in that
/// order. What the player's objects send the local server is returned:
/// the behaviour ticks' requests ([`update_all`]), then the collision
/// reports.
pub fn simulate(
    world: &mut World,
    objects: &ClientObjects,
    system: u32,
    player: LocalPlayer,
    dt: f32,
    hits: &mut FrameHits,
) -> Vec<ToServer> {
    let mut out = update_objects(world, objects, player, dt);
    let mut paused = begin_step(world, system, player, dt);
    while paused {
        paused = world.resume_physics(system);
    }
    end_simulation(world, objects, system, player, dt, hits, &mut out.messages);
    out.messages
}

/// The first part of [`simulate`], `ClientObjDb_UpdateAll`'s object
/// updates ([`update_all`]): what the player's objects ask of the server and
/// the client. What else the game objects' updates do (a landing's clock,
/// the bays, the jumps) follows before [`begin_step`].
pub fn update_objects(
    world: &mut World,
    objects: &ClientObjects,
    player: LocalPlayer,
    dt: f32,
) -> PlayerRequests {
    let _profile = tick_profile::scope(ClientTickSection::Objects);
    let ship = objects.find(player.ship, 1).and_then(|(_, o)| o.handle);
    update_all_of(world, objects, player.connection, ship, dt)
}

/// [`simulate`] from the animations up to the first lane that ends in the
/// physics step ([`World::begin_physics`]): whether it paused there for the
/// server to serve the stop before [`World::resume_physics`].
pub fn begin_step(world: &mut World, system: u32, player: LocalPlayer, dt: f32) -> bool {
    {
        let _profile = tick_profile::scope(ClientTickSection::WorldFx);
        world.update_anim(dt);
    }
    let _step = step_profile();
    if !world.config().single_player {
        world.set_client_collisions(system, player.connection, player.collisions_suppressed);
    }
    world.begin_physics(system, dt)
}

/// The tick profile's scopes over a part of the physics step, which may
/// pause: the client's physics block and its step.
pub(crate) fn step_profile() -> impl Sized {
    (
        tick_profile::physics_block(),
        tick_profile::scope(ClientTickSection::Physics),
        tick_profile::scope(ClientTickSection::PhysicsStep),
    )
}

/// The rest of [`simulate`] once the physics step has ended.
pub fn end_simulation(
    world: &mut World,
    objects: &ClientObjects,
    system: u32,
    player: LocalPlayer,
    dt: f32,
    hits: &mut FrameHits,
    out: &mut Vec<ToServer>,
) {
    {
        let _step = step_profile();
        stop_starved_thrusters(world, player.ship);
        world.client_phantom_events(system);
    }
    let _physics = tick_profile::scope(ClientTickSection::Physics);
    {
        let _profile = tick_profile::scope(ClientTickSection::MoveBeams);
        world.move_beams(system, dt);
    }
    out.extend(
        process_collisions(world, objects, system, player, hits)
            .into_iter()
            .map(ToServer::Client),
    );
}

/// `FCliThrusterEquipFx::notify(Event_0xF)`: a thruster of the local
/// player's ship that the physics step could not feed switches all of the
/// ship's thrusters off (`FClientShipGameobj::slot_54(false,
/// GetPlayerConnectionId())`), until the player asks for them again. The
/// reference does it inside the step. The event stays with its item for the
/// server's wrapper, which leaves a player's ship alone; the shared world
/// already holds what `slot_54` tells the local server (D1728).
fn stop_starved_thrusters(world: &mut World, ship: u32) {
    let Some(h) = world.find(ship) else {
        return;
    };
    let starved = world
        .get(h)
        .and_then(|o| o.equipped.as_deref())
        .is_some_and(|eq| {
            eq.equipment
                .iter()
                .any(|e| e.events.contains(&EquipEvent::ThrusterStarved))
        });
    if starved {
        crate::receiver::activate_thrusters(world, h, false);
    }
}

/// `ClientObjDb_ProcessCollisions`: the system's contacts
/// ([`World::client_contacts`]), each to side `a`'s `Slot194` with `b`, then
/// to side `b`'s with `a`. A contact with a field's rock that has no client
/// record is dropped for both sides (`ResolveCollisionSide`;
/// [`crate::environment::field_rocks`]); every other object of the shared
/// world counts as a client object (the server's bullets too, D651). The
/// reports for the
/// local server come back in order, the munitions' hits for their
/// effects ([`crate::hit_effects`]) in `hits`. Side `a`'s record carries
/// the contact's normal negated, side `b`'s as it is.
///
/// On a remote server each client reports only what is its own: its ship's
/// shots, and what hits an object of its own ([`reports`]).
pub fn process_collisions(
    world: &mut World,
    objects: &ClientObjects,
    system: u32,
    player: LocalPlayer,
    hits: &mut FrameHits,
) -> Vec<ClientMessage> {
    let mut out = Vec::new();
    let contacts = {
        let _profile = tick_profile::scope(ClientTickSection::BeamHits);
        world.client_contacts(system)
    };
    let _profile = tick_profile::scope(ClientTickSection::HitDispatch);
    for c in contacts {
        let unknown_rock = |h: ObjHandle| {
            world.get(h).is_some_and(|o| o.kind == ObjectKind::Asteroid)
                && objects.find_by_handle(ObjectKind::Asteroid, h).is_none()
        };
        if unknown_rock(c.a) || unknown_rock(c.b) {
            continue;
        }
        let n = c.normal;
        let negated = Vector::new(-n.x, -n.y, -n.z);
        let sides = [
            ((c.a, c.sub_a), (c.b, c.sub_b), negated),
            ((c.b, c.sub_b), (c.a, c.sub_a), n),
        ];
        for (own, other, normal) in sides {
            slot_194(world, player, own, other, &c, normal, &mut out, hits);
        }
    }
    out
}

/// One side's `Slot194(record, own sub-object, other, other's
/// sub-object)` by its kind:
/// - a bullet (`FClientBeamGameobj`): the other's munition hit
///   (`Slot1a4`, effects only), its own report (`Slot1ac`:
///   `SPMunitionCollision` with its munition, its owner, the other's id and
///   sub-object and the point), then it stops and ends (`Slot1b0`);
/// - a missile (`FClientMunitionGameobj` with `FClientGuidedGameobj::
///   Slot1ac`): the other's munition hit, then the same report;
/// - a mine or a counter-measure: the other's munition hit, then the
///   collision report of any object (`FClientGameobj::Slot1ac`);
/// - a dynamic asteroid: the other's collision (`Slot1a0`, effects only),
///   then, when the other is a projectile, the rock's end and its loot
///   ([`RockHit`], [`crate::space_state`]);
/// - anything else (`FClientGameobj::Slot194`): the other's collision
///   (`Slot1a0`), then the collision report.
#[allow(clippy::too_many_arguments)]
fn slot_194(
    world: &mut World,
    player: LocalPlayer,
    (own, own_sub): (ObjHandle, SubObjId),
    (other, other_sub): (ObjHandle, SubObjId),
    contact: &Contact,
    normal: Vector,
    out: &mut Vec<ClientMessage>,
    hits: &mut FrameHits,
) {
    let Some(kind) = world.get(own).map(|o| o.kind) else {
        return;
    };
    match kind {
        ObjectKind::Beam => {
            munition_hit(world, own, (other, other_sub), contact.point, normal, hits);
            if reports(world, player, own, other) {
                munition_report(world, own, other, other_sub, contact.point, out);
            }
            let _ = world.end_bullet(own);
        }
        ObjectKind::Guided => {
            munition_hit(world, own, (other, other_sub), contact.point, normal, hits);
            if reports(world, player, own, other) {
                munition_report(world, own, other, other_sub, contact.point, out);
            }
        }
        ObjectKind::DynamicAsteroid => {
            hits.collision(CollisionHit {
                target: other,
                target_sub: other_sub,
                other: own,
                point: contact.point,
                normal,
            });
            if let Some(shot) = world.get(other).and_then(|o| o.as_projectile()) {
                hits.rock(RockHit {
                    rock: own,
                    point: contact.point,
                    shooter: shot.owner_id,
                    reported: out.len(),
                });
            }
        }
        _ => {
            hits.collision(CollisionHit {
                target: other,
                target_sub: other_sub,
                other: own,
                point: contact.point,
                normal,
            });
            if reports(world, player, own, other) {
                collision_report(world, (own, own_sub), (other, other_sub), out);
            }
        }
    }
}

/// Whether this client reports the hit of `own` on `other` (`Slot1ac`):
/// always in single player; on a remote server a shot of the player's ship
/// (`FClientBeamGameobj`), and any other object's hit on an object of this
/// connection's (its `OwnerPlayer`; one without counts as the player's).
fn reports(world: &World, player: LocalPlayer, own: ObjHandle, other: ObjHandle) -> bool {
    if world.config().single_player {
        return true;
    }
    if let Some(KindData::Beam(b)) = world.get(own).map(|o| &o.data) {
        return b.projectile.owner_id == player.ship;
    }
    world
        .get(other)
        .filter(|o| o.kind != ObjectKind::DynamicAsteroid)
        .is_none_or(|o| o.simple.owner_player == player.connection)
}

/// What the collision pass hands the client's objects' effects: the
/// munitions' hits (`Slot1a4`) and the collisions' (`Slot1a0`)
/// ([`crate::hit_effects`]), each in the pass's order, and both in their
/// calls' order (`order`), which their `rand()` draws follow.
#[derive(Clone, Debug, Default)]
pub struct FrameHits {
    /// The munitions' hits (`Slot1a4`).
    pub munitions: Vec<MunitionHit>,
    /// The collisions (`Slot1a0`).
    pub collisions: Vec<CollisionHit>,
    /// The dynamic asteroids shot.
    pub rocks: Vec<RockHit>,
    /// The calls in the pass's order.
    pub order: Vec<FrameHit>,
}

/// A dynamic asteroid hit by a projectile (the end of
/// `FCliDynamicAsteroidGameobj::Slot194`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RockHit {
    /// The rock.
    pub rock: ObjHandle,
    /// The contact's point.
    pub point: Vector,
    /// The projectile's owner (`CProjectile::OwnerId`).
    pub shooter: u32,
    /// How many of the pass's reports the local server got before it: the
    /// rock's own request (`IServer::MineAsteroid`) follows them.
    pub reported: usize,
}

/// One of [`FrameHits`]' calls: an index into its list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameHit {
    /// `munitions[i]`.
    Munition(usize),
    /// `collisions[i]`.
    Collision(usize),
    /// `rocks[i]`.
    Rock(usize),
}

impl FrameHits {
    /// A munition's hit, in order.
    pub fn munition(&mut self, hit: MunitionHit) {
        self.order.push(FrameHit::Munition(self.munitions.len()));
        self.munitions.push(hit);
    }

    /// A dynamic asteroid shot, in order.
    pub fn rock(&mut self, hit: RockHit) {
        self.order.push(FrameHit::Rock(self.rocks.len()));
        self.rocks.push(hit);
    }

    /// A collision, in order.
    pub fn collision(&mut self, hit: CollisionHit) {
        self.order.push(FrameHit::Collision(self.collisions.len()));
        self.collisions.push(hit);
    }
}

/// The other's `Slot1a4(record, its sub-object, munition)`: the hit
/// recorded for its effects, which the space frame shows after the pass.
fn munition_hit(
    world: &World,
    munition: ObjHandle,
    (target, target_sub): (ObjHandle, SubObjId),
    point: Vector,
    normal: Vector,
    hits: &mut FrameHits,
) {
    let Some(o) = world.get(munition) else {
        return;
    };
    let (arch, owner) = match &o.data {
        KindData::Beam(b) => (b.munition, b.projectile.owner_id),
        KindData::Guided(g) => (g.munition, g.projectile.owner_id),
        _ => return,
    };
    hits.munition(MunitionHit {
        shot: munition,
        target,
        target_sub,
        munition: arch,
        owner,
        beam: o.kind == ObjectKind::Beam,
        point,
        normal,
        velocity: world.velocity(munition),
    });
}

/// `SSPMunitionCollisionInfo` of a munition's hit (`FClientBeamGameobj::
/// Slot1ac`, `FClientGuidedGameobj::Slot1ac`; single player reports every
/// shot): the munition's archetype, its owner, the object hit, its
/// sub-object and the point.
fn munition_report(
    world: &World,
    munition: ObjHandle,
    other: ObjHandle,
    other_sub: SubObjId,
    point: Vector,
    out: &mut Vec<ClientMessage>,
) {
    let Some(o) = world.get(munition) else {
        return;
    };
    let (arch, owner) = match &o.data {
        KindData::Beam(b) => (b.munition, b.projectile.owner_id),
        KindData::Guided(g) => (g.munition, g.projectile.owner_id),
        _ => return,
    };
    let object_id = world.get(other).map_or(0, |o| o.simple.id);
    out.push(ClientMessage::MunCollision(MunCollision {
        field_00: arch,
        field_04: owner,
        object_id,
        field_0c: other_sub,
        hit_position: [point.x, point.y, point.z],
    }));
}

/// `FClientGameobj::Slot1ac`: nothing when the other has no id (a
/// bullet); otherwise `SSPObjCollisionInfo` with this object and its
/// sub-object as the source, the other and its sub-object as the target,
/// and the collision damage of their relative speed
/// ([`World::contact_damage`]); a field's rock that kills on contact
/// reports `SSPBadLandsObjCollisionInfo` instead.
fn collision_report(
    world: &World,
    (own, own_sub): (ObjHandle, SubObjId),
    (other, other_sub): (ObjHandle, SubObjId),
    out: &mut Vec<ClientMessage>,
) {
    let other_id = world.get(other).map_or(0, |o| o.simple.id);
    if other_id == 0 {
        return;
    }
    let own_id = world.get(own).map_or(0, |o| o.simple.id);
    // `FCliMedAsteroidGameobj::Slot1ac` of a rock that kills on contact.
    if world
        .get(own)
        .is_some_and(crate::hit_effects::kills_on_contact)
    {
        out.push(ClientMessage::BadlandsObjCollision(BadlandsObjCollision {
            object_id: other_id,
            field_08: other_sub,
            field_00: own_id,
        }));
        return;
    }
    out.push(ClientMessage::ObjCollision(ObjCollision {
        object_id: other_id,
        sub_obj_id: other_sub,
        target_object_id: own_id,
        target_sub_obj_id: own_sub,
        field_10: world.contact_damage(own, other),
    }));
}

/// [`update_flags::UPDATE_DUMB`], the multiplayer update of foreign
/// objects.
pub const UPDATE_DUMB: u32 = update_flags::UPDATE_DUMB;

#[cfg(test)]
mod tests {
    use super::*;

    /// PT39: the requests the player's ship's behaviour makes of the server
    /// reach it as the C++ client's `IServer` calls, in order, with the
    /// ship's id; the requests whose work the shared world already holds
    /// are not sent.
    #[test]
    fn the_players_ship_requests_go_to_the_server_as_its_client_sends_them() {
        use crate::tradelane::tests as lanes;
        let mut objects = ClientObjects::default();
        let mut world = lanes::world();
        let [r1, r2, _] = lanes::RINGS;
        let (_, h) = lanes::ship(&mut world, &mut objects, 11, 100.0);
        let mut hooks = PlayerRequests::default();
        let requests = vec![
            ServerRequest::Request {
                ship: h,
                kind: 2,
                target: r1,
                second: r2,
                flag: 1,
            },
            ServerRequest::GoTradeLane {
                ship: h,
                entrance: r1,
                exit: r2,
                fast_exit: true,
                speed: 2.5,
            },
            ServerRequest::Fired {
                ship: h,
                aim: None,
                results: Vec::new(),
                guided: Vec::new(),
            },
            ServerRequest::StopTradeLane {
                ship: h,
                entrance: r1,
                exit: r2,
                restore_throttle: true,
            },
            ServerRequest::Cancel {
                ship: h,
                kind: 0,
                target: r1,
                arg: -1,
            },
        ];
        hooks.server_requests(&mut world, requests);
        let out = hooks.messages;
        assert_eq!(
            out,
            vec![
                ToServer::Client(ClientMessage::RequestEvent(RequestEvent {
                    event_type: 2,
                    arg1: 11,
                    arg2: r1,
                    arg3: r2,
                    field_10: 1,
                })),
                ToServer::Common(CommonMessage::GoTradeLane(GoTradeLane {
                    object_id: 11,
                    tradelane_ring1: r1,
                    tradelane_ring2: r2,
                    field_0c: 1,
                })),
                ToServer::Common(CommonMessage::StopTradeLane(StopTradeLane {
                    ship_id: 11,
                    tradelane_ring1: r1,
                    tradelane_ring2: r2,
                })),
                ToServer::Client(ClientMessage::RequestCancel(RequestCancel {
                    event_type: 0,
                    arg1: 11,
                    arg2: r1,
                    field_0c: 0xff,
                })),
            ]
        );
    }

    #[test]
    fn single_player_updates_only_the_players_own_and_beams() {
        let k = ClientObjectKind::Ship;
        assert_eq!(update_flags_of(k, Some(1), 1, true), Some(0));
        assert_eq!(update_flags_of(k, Some(0), 1, true), None);
        assert_eq!(update_flags_of(k, None, 1, true), Some(0));
        assert_eq!(
            update_flags_of(ClientObjectKind::Beam, Some(0), 1, true),
            Some(0)
        );
        assert_eq!(
            update_flags_of(ClientObjectKind::Solar, Some(1), 1, true),
            None
        );
        assert_eq!(
            update_flags_of(ClientObjectKind::Loot, Some(1), 1, true),
            Some(0)
        );
        // A munition's clocks only, on a remote server a foreign one's too.
        for k in [
            ClientObjectKind::Guided,
            ClientObjectKind::Mine,
            ClientObjectKind::CounterMeasure,
        ] {
            let clocks = update_flags::CLIENT;
            assert_eq!(update_flags_of(k, Some(1), 1, true), Some(clocks));
            assert_eq!(update_flags_of(k, Some(0), 1, true), None);
            let dumb = Some(update_flags::UPDATE_DUMB | clocks);
            assert_eq!(update_flags_of(k, Some(0), 1, false), dumb);
        }
    }
}
