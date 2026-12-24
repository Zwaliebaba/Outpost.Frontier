//! The client's fuses (`client_fuse.cpp`, `FClientEquippedObj::Slot1c0`
//! and `Slot1c4`; work package P5.6): the fuse database the space state
//! loads (`ClientFuseDB`), the fuses an object lights when the server's
//! `SendServerBurnFuse` arrives, and their burn in the object's update,
//! where the actions start their effects.
//!
//! - **The database** ([`ClientFuseDb`], `ClientFuseDB::LoadAll`): every
//!   `[fuse]` of the `[Data] fuses` files, its client actions by time.
//!   The client reads `start_explosion`, `start_cam_particles`,
//!   `start_effect`, `impulse` and `ignite_fuse`; the server's own kinds
//!   are skipped.
//! - **Lighting** ([`ClientFuses::receive`], `HostIgniteFuse`): a fuse the
//!   object already holds is lit again at the new time; otherwise the
//!   prototype is copied onto the object's list (its actions by their own
//!   copies), its ranged actions draw their times
//!   (`Fuse::RandomizeActions`, the CRT `rand`), the server's lifetime is
//!   applied, and it is lit. An unlit message puts the burn out
//!   (`Fuse::UnBurn`).
//! - **The burn** ([`ClientFuses::burn`], `FClientEquippedObj::update`'s
//!   last pass): every object's fuses in order, `Fuse::Burn(dt)`, each
//!   action a burn reaches running its `Trigger` once. A `start_effect`
//!   with hardpoints draws one `rand()` for the one to start from
//!   (`rand() * count / 32768`) and starts its effect on the first one the
//!   model has (attached to the part, into the object's effect list and
//!   the action's companion), or in the world at that frame moving with
//!   the object.
//!
//! A `start_cam_particles` starts the camera-particles flash
//! ([`crate::camera_particles`]) at the object.
//!
//! Not here: `start_explosion`'s `Action_Explode` is marked triggered
//! without its effect, and the actions' archetype references (`Load`,
//! `UnLoad`) are not kept (D2031).
//! A ship's lit `DEATH_COMM_FUSE` tells a following player's behaviour
//! manager (`FClientShipGameobj::Slot1c0`).

use std::collections::BTreeMap;

use game_sim::data::fuse::{BurnWalk, Fuse, FuseAction, FuseActionBase, FuseFiles};
use game_sim::data::{DataSource, open_ini};
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::to_client::BurnFuse;
use neuron_core::hash::{c_str, eq_ignore_case};
use neuron_core::id::create_id;
use neuron_core::ini::IniReader;
use neuron_core::math::{
    Matrix, Transform, Vector, mul_matrix, mul_transform, transform_matrix, transpose_transform,
};
use neuron_core::rng::CrtRand;
use neuron_core::scene::InstanceId;

use crate::effect_arch::EffectArchDb;
use crate::effect_spawn::{Companion, Placement, SpawnOptions, create_one_shot};
use crate::objects::{ClientObjectKind, ClientObjects, GameobjKey, ObjectView};
use crate::space_effects::{ObjectEffects, SpaceEffects};

/// `pi / 180` as a float (0x3c8efa35).
const DEG_TO_RAD: f32 = 0.017_453_292;

/// `ClientImpulseAction`'s minimum radius, force and distance (double
/// 0.0001).
const IMPULSE_MINIMUM: f64 = 0.0001;

/// One `start_effect` hardpoint (`FStartEffectHardpoint`).
#[derive(Clone, Debug, PartialEq)]
pub struct StartEffectHardpoint {
    /// The hardpoint's name (`ROOT` is the object's root).
    pub hardpoint: Vec<u8>,
    /// `ori_offset`'s rotation, the identity without one.
    pub orientation: Matrix,
    /// `pos_offset`.
    pub pos_offset: Vector,
}

/// What a client action does when a burn reaches it.
#[derive(Clone, Debug, PartialEq)]
pub enum ClientActionKind {
    /// `StartExplosionAction`.
    StartExplosion {
        /// `explosion`'s id.
        explosion: u32,
        /// `hardpoint`.
        hardpoint: Vec<u8>,
        /// `pos_offset`.
        pos_offset: Vector,
    },
    /// `StartCameraParticlesAction`.
    StartCameraParticles {
        /// `effect`'s id.
        effect: u32,
    },
    /// `StartEffectAction`.
    StartEffect {
        /// `effect`'s id.
        effect: u32,
        /// `attached`.
        attached: bool,
        /// The `hardpoint` entries in order.
        hardpoints: Vec<StartEffectHardpoint>,
        /// +0x44 the attached effect's companion.
        companion: Companion,
    },
    /// `ClientImpulseAction`.
    Impulse {
        /// `hardpoint`; a copy's is empty (`Slot30` does not copy it).
        hardpoint: Vec<u8>,
        /// `force`.
        force: f32,
        /// `radius`.
        radius: f32,
        /// `pos_offset`.
        pos_offset: Vector,
    },
    /// `ClientIgniteFuseAction`: nothing of its own when triggered.
    IgniteFuse {
        /// `fuse`'s id.
        fuse: u32,
    },
}

/// A client fuse action: the `FuseAction` base and its kind.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientFuseAction {
    /// The base.
    pub base: FuseAction,
    /// The kind.
    pub kind: ClientActionKind,
}

impl FuseActionBase for ClientFuseAction {
    fn base(&self) -> &FuseAction {
        &self.base
    }

    fn base_mut(&mut self) -> &mut FuseAction {
        &mut self.base
    }
}

fn value_f32(reader: &mut IniReader, index: u32) -> f32 {
    reader.value_float(index) as f32
}

fn value_vector(reader: &mut IniReader) -> Vector {
    Vector::new(
        value_f32(reader, 0),
        value_f32(reader, 1),
        value_f32(reader, 2),
    )
}

/// One pass of `ori_offset`'s row rotation: the angle in double precision,
/// its cosine stored as a float, its sine kept; each column's pair turned
/// from the old values.
fn rotate_row_pair(m: &mut Matrix, row_a: usize, row_b: usize, degrees: f32) {
    let angle = f64::from(degrees) * f64::from(DEG_TO_RAD);
    let cos = f64::from(angle.cos() as f32);
    let sin = angle.sin();
    for column in 0..3 {
        let a = f64::from(m.m[row_a][column]);
        let b = f64::from(m.m[row_b][column]);
        m.m[row_a][column] = (cos * a - sin * b) as f32;
        m.m[row_b][column] = (sin * a + cos * b) as f32;
    }
}

/// `StartEffectAction::Read`'s `ori_offset`: a turn about Y by the third
/// value, then rows 1 and 2 turned by the first, rows 0 and 1 by the
/// second. The Y cosine is of the unrounded angle, its sine of the angle
/// stored as a float.
fn ori_offset(m: &mut Matrix, rows_12: f32, rows_01: f32, y: f32) {
    let angle = f64::from(y) * f64::from(DEG_TO_RAD);
    let stored = f64::from(angle as f32);
    let cos = angle.cos();
    m.m[0][1] = 0.0;
    m.m[1][1] = 1.0;
    m.m[1][2] = 0.0;
    m.m[2][1] = 0.0;
    m.m[1][0] = 0.0;
    let sin = stored.sin();
    m.m[0][0] = cos as f32;
    m.m[0][2] = sin as f32;
    m.m[2][0] = (-sin) as f32;
    m.m[2][2] = cos as f32;
    rotate_row_pair(m, 1, 2, rows_12);
    rotate_row_pair(m, 0, 1, rows_01);
}

impl ClientFuseAction {
    /// The action of a section header the client reads, fresh.
    #[must_use]
    pub fn for_header(reader: &IniReader) -> Option<Self> {
        let kind = if reader.is_header(b"start_explosion") {
            ClientActionKind::StartExplosion {
                explosion: 0,
                hardpoint: Vec::new(),
                pos_offset: Vector::ZERO,
            }
        } else if reader.is_header(b"start_cam_particles") {
            ClientActionKind::StartCameraParticles { effect: 0 }
        } else if reader.is_header(b"start_effect") {
            ClientActionKind::StartEffect {
                effect: 0,
                attached: false,
                hardpoints: Vec::new(),
                companion: Companion::default(),
            }
        } else if reader.is_header(b"impulse") {
            ClientActionKind::Impulse {
                hardpoint: Vec::new(),
                force: 0.0,
                radius: 0.0,
                pos_offset: Vector::ZERO,
            }
        } else if reader.is_header(b"ignite_fuse") {
            ClientActionKind::IgniteFuse { fuse: 0 }
        } else {
            return None;
        };
        Some(Self {
            base: FuseAction::default(),
            kind,
        })
    }

    /// The action's `Slot08`: its section's values (`at_t` first, then its
    /// own keys); always true.
    pub fn read(&mut self, reader: &mut IniReader) -> bool {
        while reader.read_value() {
            if self.base.read_value(reader) {
                continue;
            }
            match &mut self.kind {
                ClientActionKind::StartExplosion {
                    explosion,
                    hardpoint,
                    pos_offset,
                } => {
                    if reader.is_value(b"explosion") {
                        *explosion = create_id(&reader.value_string());
                    } else if reader.is_value(b"hardpoint") {
                        *hardpoint = c_str(&reader.value_string()).to_vec();
                    } else if reader.is_value(b"pos_offset") {
                        *pos_offset = value_vector(reader);
                    }
                }
                ClientActionKind::StartCameraParticles { effect } => {
                    if reader.is_value(b"effect") {
                        *effect = create_id(&reader.value_string());
                    }
                }
                ClientActionKind::StartEffect {
                    effect,
                    attached,
                    hardpoints,
                    ..
                } => read_start_effect(reader, effect, attached, hardpoints),
                ClientActionKind::Impulse {
                    hardpoint,
                    force,
                    radius,
                    pos_offset,
                } => {
                    if reader.is_value(b"hardpoint") {
                        *hardpoint = c_str(&reader.value_string()).to_vec();
                    } else if reader.is_value(b"force") {
                        *force = value_f32(reader, 0);
                    } else if reader.is_value(b"radius") {
                        *radius = value_f32(reader, 0);
                    } else if reader.is_value(b"pos_offset") {
                        let z = value_f32(reader, 2);
                        let y = value_f32(reader, 1);
                        let x = value_f32(reader, 0);
                        *pos_offset = Vector::new(x, y, z);
                    }
                }
                ClientActionKind::IgniteFuse { fuse } => {
                    if reader.is_value(b"fuse") {
                        *fuse = create_id(&reader.value_string());
                    }
                }
            }
        }
        true
    }

    /// The action's copy (`Slot04`, `Slot30`): the times and its own
    /// values, untriggered. A `start_effect`'s companion starts empty, and
    /// an impulse's hardpoint is not copied.
    #[must_use]
    pub fn copy(&self) -> Self {
        let kind = match &self.kind {
            ClientActionKind::StartEffect {
                effect,
                attached,
                hardpoints,
                ..
            } => ClientActionKind::StartEffect {
                effect: *effect,
                attached: *attached,
                hardpoints: hardpoints.clone(),
                companion: Companion::default(),
            },
            ClientActionKind::Impulse {
                force,
                radius,
                pos_offset,
                ..
            } => ClientActionKind::Impulse {
                hardpoint: Vec::new(),
                force: *force,
                radius: *radius,
                pos_offset: *pos_offset,
            },
            other => other.clone(),
        };
        Self {
            base: self.base.arch_copy(),
            kind,
        }
    }
}

fn read_start_effect(
    reader: &mut IniReader,
    effect: &mut u32,
    attached: &mut bool,
    hardpoints: &mut Vec<StartEffectHardpoint>,
) {
    if reader.is_value(b"effect") {
        *effect = create_id(&reader.value_string());
    } else if reader.is_value(b"attached") {
        *attached = reader.value_bool(0);
    } else if reader.is_value(b"hardpoint") {
        hardpoints.push(StartEffectHardpoint {
            hardpoint: c_str(&reader.value_string()).to_vec(),
            orientation: Matrix::IDENTITY,
            pos_offset: Vector::ZERO,
        });
    } else if reader.is_value(b"pos_offset") {
        match hardpoints.last_mut() {
            Some(last) => last.pos_offset = value_vector(reader),
            None => neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                "StartEffectAction::Read() pos_offset precedes any hardpoint.  Ignored.\n",
            ),
        }
    } else if reader.is_value(b"ori_offset") {
        match hardpoints.last_mut() {
            Some(last) => {
                let rows_12 = value_f32(reader, 0);
                let rows_01 = value_f32(reader, 1);
                let y = value_f32(reader, 2);
                ori_offset(&mut last.orientation, rows_12, rows_01, y);
            }
            None => neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                "StartEffectAction::Read() ori_offset precedes any hardpoint.  Ignored.\n",
            ),
        }
    }
}

/// `ClientFuse`.
pub type ClientFuse = Fuse<ClientFuseAction>;

/// `ClientFuse::Read`: the `[fuse]` values, then each section up to the
/// next `[fuse]` or the end; a section the client does not read is
/// skipped.
pub fn read_fuse(fuse: &mut ClientFuse, reader: &mut IniReader) -> bool {
    if !fuse.read_values(reader) {
        return false;
    }
    if !reader.read_header() {
        return true;
    }
    loop {
        if reader.is_header(b"fuse") {
            return true;
        }
        if let Some(mut action) = ClientFuseAction::for_header(reader)
            && action.read(reader)
        {
            let randomize = action.base.should_randomize();
            fuse.add_action(action);
            if randomize {
                fuse.needs_randomize = true;
            }
        }
        if !reader.read_header() {
            return true;
        }
    }
}

/// `ClientFuseDB`: the prototypes by fuse id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientFuseDb {
    /// `ClientFuseDB::Fuses`.
    pub fuses: BTreeMap<u32, ClientFuse>,
}

impl ClientFuseDb {
    /// `ClientFuseDB::LoadAll`: every file of the `[Data] fuses` list.
    #[must_use]
    pub fn load_all(source: &dyn DataSource, files: &FuseFiles) -> Self {
        let mut db = Self::default();
        for path in &files.0 {
            db.load_file(source, path);
        }
        db
    }

    /// `ClientFuseDB::LoadFile`: each `[fuse]`; a file that does not open
    /// is skipped, and a fuse whose name is already known is dropped.
    pub fn load_file(&mut self, source: &dyn DataSource, path: &[u8]) {
        let Some(mut reader) = open_ini(source, path) else {
            return;
        };
        let _ = reader.read_header();
        while !reader.is_end() {
            if reader.is_header(b"fuse") {
                let mut fuse = ClientFuse::new(create_id(b""), -1.0);
                let at = reader.tell();
                if read_fuse(&mut fuse, &mut reader) {
                    self.fuses.entry(fuse.nickname).or_insert(fuse);
                }
                if reader.tell() == at && !reader.read_header() {
                    break;
                }
            } else if !reader.read_header() {
                break;
            }
        }
    }

    /// `ClientFuseDB::Find`.
    #[must_use]
    pub fn find(&self, id: u32) -> Option<&ClientFuse> {
        self.fuses.get(&id)
    }
}

/// What lighting and burning read and change.
pub struct FuseCx<'a> {
    /// The session's world.
    pub world: &'a mut World,
    /// The client's objects.
    pub objects: &'a ClientObjects,
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a EffectArchDb,
    /// The engine's particle system.
    pub fx: &'a mut dyn crate::fx_host::FxHost,
    /// The `[EFFECTS]` and `PARTICLES` options.
    pub options: SpawnOptions,
    /// The client's `rand()`.
    pub rng: &'a mut CrtRand,
    /// The camera-particles flashes (`start_cam_particles`).
    pub flashes: &'a mut crate::camera_particles::CameraFlashes,
    /// The listener camera (`GetClientSoundListenerObject`): its key and
    /// position.
    pub camera: Option<(u32, Vector)>,
}

/// `FClientShipGameobj::Slot1c0`'s tail: a ship whose `DEATH_COMM_FUSE`
/// was lit tells each formation follower, then each follow follower, that
/// is the player's ship and has a behaviour manager (`IBehaviorManager`
/// slot 0 with 7 and the ship's id, [`World::fuse_event`]). The server's
/// `Ship::light_fuse` tells the others.
fn death_comm_to_player(key: GameobjKey, cx: &mut FuseCx<'_>) {
    let Some(h) = cx.objects.get(key).and_then(|o| o.handle) else {
        return;
    };
    let Some(o) = cx.world.get(h) else {
        return;
    };
    let id = o.simple.id;
    let Some(ship) = o.as_ship() else {
        return;
    };
    let followers: Vec<ObjHandle> = ship
        .formation_followers
        .iter()
        .chain(&ship.follow_followers)
        .flatten()
        .copied()
        .collect();
    for follower in followers {
        let player = cx
            .world
            .get(follower)
            .and_then(|f| f.as_ship())
            .is_some_and(|s| s.is_player);
        if player {
            cx.world.fuse_event(follower, id);
        }
    }
}

/// The end of `FClientShipGameobj::Slot1c0`: the player's ship lets go of
/// its target when that is a ship that speaks its last line (`dying`); the
/// packet for the server (PT183).
#[must_use]
pub fn let_go_of_the_dying(
    world: &mut World,
    player: ObjHandle,
    dying: &[ObjHandle],
) -> Option<game_sim::protocol::common::SetTarget> {
    let target = world.get(player)?.as_ship()?.target?;
    if !dying.contains(&target) {
        return None;
    }
    crate::player_target::set_target(world, player, None, game_sim::equip::SUBOBJ_ID_NONE)
}

/// A `SendServerBurnFuse` the receiver queued for the space frame.
#[derive(Clone, Debug, PartialEq)]
pub struct FuseMessage {
    /// The object's client record.
    pub key: GameobjKey,
    /// The message.
    pub info: BurnFuse,
}

/// The objects' fuse lists (`FClientEquippedObj` +0xc0).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClientFuses {
    /// Each object's fuses, in lighting order.
    pub lists: BTreeMap<GameobjKey, Vec<ClientFuse>>,
    /// The ships whose `death_comm` was lit since the space frame last
    /// looked: the player lets go of such a target
    /// ([`let_go_of_the_dying`]).
    pub dying: Vec<ObjHandle>,
}

impl ClientFuses {
    /// `IClientImpl::SendServerBurnFuse` on a found object: `Slot1c0` for a
    /// lit message, `Slot1c4` otherwise.
    pub fn receive(&mut self, db: &ClientFuseDb, message: &FuseMessage, cx: &mut FuseCx<'_>) {
        let info = &message.info;
        if info.lit != 0 {
            if self.ignite(db, message.key, info, cx) && info.fuse_id == create_id(b"death_comm") {
                death_comm_to_player(message.key, cx);
                let ship = cx.objects.get(message.key).and_then(|o| o.handle);
                self.dying.extend(ship);
            }
        } else {
            self.unburn(message.key, info, cx);
        }
        let handle = cx.objects.get(message.key).and_then(|o| o.handle);
        self.note_death_fuse(message.key, handle, cx.world);
    }

    /// `FClientEquippedObj::is_dying`, left on the object of a remote
    /// server's client; in single player the server's fuses say it.
    fn note_death_fuse(&self, key: GameobjKey, handle: Option<ObjHandle>, world: &mut World) {
        if world.config().single_player {
            return;
        }
        let list = self.lists.get(&key).map_or(&[][..], Vec::as_slice);
        let burning = list.iter().any(|f| f.death_fuse && !f.is_spent());
        if let Some(h) = handle {
            world.set_death_fuse_burning(h, burning);
        }
    }

    /// `HostIgniteFuse` (`FClientEquippedObj::Slot1c0`): false when the
    /// database has no such fuse.
    fn ignite(
        &mut self,
        db: &ClientFuseDb,
        key: GameobjKey,
        info: &BurnFuse,
        cx: &mut FuseCx<'_>,
    ) -> bool {
        let list = self.lists.entry(key).or_default();
        if let Some(fuse) = list.iter_mut().find(|f| f.nickname == info.fuse_id) {
            fuse.ignite_at(info.source_id, info.sub_obj_id, info.at_t);
            return true;
        }
        let Some(proto) = db.find(info.fuse_id) else {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                &format!(
                    "Client\\Space\\EquippedObj.cpp(696) : *** WARNING: Fuse({}) not found in FuseDB. Aborting.\n",
                    info.fuse_id
                ),
            );
            if list.is_empty() {
                self.lists.remove(&key);
            }
            return false;
        };
        let mut live = proto.copy_with(ClientFuseAction::copy);
        live.randomize_actions(cx.rng);
        if info.lifetime != -1.0 {
            live.override_lifetime(info.lifetime);
        }
        live.ignite_at(info.source_id, info.sub_obj_id, info.at_t);
        list.push(live);
        true
    }

    /// `FClientEquippedObj::Slot1c4`: the first fuse of that name has the
    /// burn lit at that time put out, its actions untriggered.
    fn unburn(&mut self, key: GameobjKey, info: &BurnFuse, cx: &mut FuseCx<'_>) {
        let Some(fuse) = self
            .lists
            .get_mut(&key)
            .and_then(|l| l.iter_mut().find(|f| f.nickname == info.fuse_id))
        else {
            return;
        };
        let Some(mut walk) = fuse.begin_unburn(info.sub_obj_id, info.at_t) else {
            return;
        };
        while let Some(index) = fuse.next_untrigger(&mut walk) {
            if let Some((_, action)) = fuse.actions.get_mut(index) {
                untrigger(action, walk.sub_obj, key, cx);
            }
        }
        fuse.finish_unburn(&walk);
    }

    /// The fuse pass of every object's update: `Fuse::Burn(dt)` on each of
    /// its fuses in order. The objects go in the order the client updates
    /// them ([`ClientObjects::update_order`]), so that two effects started
    /// in one frame stand in the reference's order in their bucket; a
    /// solar out of the update's reach does not burn. A
    /// list whose object is gone is dropped, its effects' companions
    /// released.
    pub fn burn(&mut self, dt: f32, cx: &mut FuseCx<'_>) {
        let gone: Vec<GameobjKey> = self
            .lists
            .keys()
            .copied()
            .filter(|k| cx.objects.get(*k).is_none())
            .collect();
        for key in gone {
            for fuse in self.lists.remove(&key).unwrap_or_default() {
                release(fuse, cx);
            }
        }
        let keys: Vec<(GameobjKey, Option<ObjHandle>)> = cx
            .objects
            .update_order()
            .into_iter()
            .filter(|k| self.lists.contains_key(k))
            .map(|k| (k, cx.objects.get(k).and_then(|o| o.handle)))
            .collect();
        for (key, handle) in keys {
            let Some(list) = self.lists.get_mut(&key) else {
                continue;
            };
            for fuse in list.iter_mut() {
                burn_fuse(fuse, key, handle, dt, cx);
            }
            self.note_death_fuse(key, handle, cx.world);
        }
    }

    /// Every list cleared (`ClientFuseDB::Clear`'s space exit; the
    /// objects' destructors).
    pub fn clear(&mut self, cx: &mut FuseCx<'_>) {
        for (_, list) in std::mem::take(&mut self.lists) {
            for fuse in list {
                release(fuse, cx);
            }
        }
    }
}

/// `~StartEffectAction`: the companion released.
fn release(fuse: ClientFuse, cx: &mut FuseCx<'_>) {
    for (_, mut action) in fuse.actions {
        if let ClientActionKind::StartEffect { companion, .. } = &mut action.kind {
            companion.clear(cx.effects, cx.fx);
        }
    }
}

/// `Fuse::Burn` on one fuse: the windows widen, then each action a burn
/// reaches that is not triggered for its sub-object runs its `Trigger`
/// (the action's work only while it is not triggered at all) and is
/// marked.
fn burn_fuse(
    fuse: &mut ClientFuse,
    key: GameobjKey,
    handle: Option<ObjHandle>,
    dt: f32,
    cx: &mut FuseCx<'_>,
) {
    if !fuse.widen(dt) {
        return;
    }
    let mut walk = BurnWalk::default();
    while let Some(t) = fuse.next_trigger(&mut walk) {
        let Some((_, action)) = fuse.actions.get_mut(t.action) else {
            continue;
        };
        if !action.base.triggered {
            trigger(&mut action.kind, key, handle, cx);
        }
        action.base.trigger(t.sub_obj);
    }
}

/// The work of an action's `Trigger` before the base marks it.
fn trigger(
    kind: &mut ClientActionKind,
    key: GameobjKey,
    handle: Option<ObjHandle>,
    cx: &mut FuseCx<'_>,
) {
    match kind {
        ClientActionKind::StartEffect {
            effect,
            attached,
            hardpoints,
            companion,
        } => start_effect(*effect, *attached, hardpoints, companion, key, handle, cx),
        ClientActionKind::Impulse {
            hardpoint,
            force,
            radius,
            pos_offset,
        } => {
            if let Some(h) = handle {
                impulse(cx, h, hardpoint, *force, *radius, *pos_offset);
            }
        }
        ClientActionKind::StartCameraParticles { effect } => {
            if let Some(h) = handle {
                start_camera_particles(*effect, h, cx);
            }
        }
        // D2031: the explosion is not started.
        ClientActionKind::StartExplosion { .. } | ClientActionKind::IgniteFuse { .. } => {}
    }
}

/// `StartCameraParticlesAction::Trigger`'s work:
/// `CliCreateEffectWorldOneShotOn` with the camera-particles factory at the
/// object's frame, no sound or companion. With the `[EFFECTS]` and
/// `PARTICLES` options and a named visual effect, the flash starts
/// ([`crate::camera_particles`]).
fn start_camera_particles(effect: u32, h: ObjHandle, cx: &mut FuseCx<'_>) {
    if effect == 0 || !cx.options.effects || !cx.options.particles {
        return;
    }
    let Some(arch) = cx.db.find(effect) else {
        return;
    };
    let visual = arch
        .vis_effect
        .as_deref()
        .and_then(|n| cx.db.vis_effect(n))
        .is_some_and(|v| !v.nickname.is_empty());
    if !visual {
        return;
    }
    let at = cx.world.get(h).map_or(Vector::ZERO, |o| o.engine.position);
    cx.flashes.start(at, cx.camera);
}

/// An action's `UnTrigger` for one sub-object. The `start_*` actions
/// clear their flag once no sub-object is left, a `start_effect` first
/// taking its companion off the object's list (or releasing it when it is
/// not there); the others keep the flag (the base's).
fn untrigger(action: &mut ClientFuseAction, sub_obj: u16, key: GameobjKey, cx: &mut FuseCx<'_>) {
    action.base.untrigger(sub_obj);
    if !action.base.triggered_sub_objs.is_empty() {
        return;
    }
    match &mut action.kind {
        ClientActionKind::StartEffect { companion, .. } => {
            let host = ObjectEffects {
                objects: cx.objects,
                view: &*cx.world,
                lod: None,
                fields: None,
            };
            let fx = &mut *cx.fx;
            let removed = cx.effects.with_object_list(key.watch(), |effects, list| {
                list.remove(companion, effects, &host, fx)
            });
            if !removed {
                companion.clear(cx.effects, cx.fx);
            }
            action.base.triggered = false;
        }
        ClientActionKind::StartExplosion { .. } | ClientActionKind::StartCameraParticles { .. } => {
            action.base.triggered = false;
        }
        ClientActionKind::Impulse { .. } | ClientActionKind::IgniteFuse { .. } => {}
    }
}

/// The object's root instance (`get_index`).
fn root_instance(world: &World, handle: Option<ObjHandle>) -> Option<InstanceId> {
    world.get(handle?)?.engine.instance
}

/// `StartEffectAction::Trigger`'s work: the part and frame to start on,
/// then the effect, attached or in the world.
#[allow(clippy::too_many_arguments)]
fn start_effect(
    effect: u32,
    attached: bool,
    hardpoints: &[StartEffectHardpoint],
    companion: &mut Companion,
    key: GameobjKey,
    handle: Option<ObjHandle>,
    cx: &mut FuseCx<'_>,
) {
    let root = root_instance(cx.world, handle);
    let mut engine: Option<InstanceId> = None;
    let mut local = Transform::IDENTITY;
    let found;
    if hardpoints.is_empty() {
        engine = root;
        found = true;
    } else {
        let count = i32::try_from(hardpoints.len()).unwrap_or(i32::MAX);
        // `rand() * count / 32768`, a signed division toward zero.
        let start = cx.rng.rand().wrapping_mul(count) / 32768;
        let mut index = start;
        let mut any = false;
        loop {
            let entry = &hardpoints[usize::try_from(index).unwrap_or(0)];
            if eq_ignore_case(&entry.hardpoint, b"ROOT") {
                engine = root;
                local = Transform::new(entry.orientation, entry.pos_offset);
                any = true;
            } else if let Some((part, info)) = cx.world.find_hardpoint(root, &entry.hardpoint) {
                engine = Some(part);
                let orientation = info.orientation();
                let position = info.position();
                let turned = transform_matrix(&orientation, entry.pos_offset);
                local.translation = Vector::new(
                    turned.x + position.x,
                    turned.y + position.y,
                    turned.z + position.z,
                );
                local.rotation = mul_matrix(&orientation, &entry.orientation);
                any = true;
            }
            index += 1;
            if index == count {
                index = 0;
            }
            if index == start {
                if !any {
                    return;
                }
                break;
            }
            if any {
                break;
            }
        }
        found = any;
    }
    let Some(arch) = (effect != 0).then(|| cx.db.find(effect)).flatten() else {
        return;
    };
    let host = ObjectEffects {
        objects: cx.objects,
        view: &*cx.world,
        lod: None,
        fields: None,
    };
    let (db, options, fx) = (cx.db, cx.options, &mut *cx.fx);
    if attached && let Some(part) = engine {
        let engine_index = i32::try_from(part.index()).unwrap_or(-1);
        let watch = key.watch();
        let made = cx.effects.with_object_list(watch, |effects, list| {
            create_one_shot(
                effects,
                db,
                arch,
                Placement::Attached {
                    owner: Some(watch),
                    engine_index,
                    local,
                },
                Some(list),
                options,
                true,
                &host,
                fx,
            )
        });
        if let Some(Some(made)) = made {
            *companion = made;
        }
    } else if found {
        let frame = engine
            .and_then(|i| host.view.instance_transform(i))
            .unwrap_or(Transform::IDENTITY);
        let world = mul_transform(&frame, &local);
        let velocity = handle.map_or(Vector::ZERO, |h| cx.world.velocity(h));
        let _ = create_one_shot(
            cx.effects,
            db,
            arch,
            Placement::World {
                local: world,
                velocity,
            },
            None,
            options,
            false,
            &host,
            fx,
        );
    }
}

/// `ClientImpulseAction::Trigger`'s work: from the hardpoint (in the
/// object's space, then the world's) every plain object with a body
/// within the radius is pushed away, harder the nearer it is.
fn impulse(
    cx: &mut FuseCx<'_>,
    h: ObjHandle,
    hardpoint: &[u8],
    force: f32,
    radius: f32,
    pos_offset: Vector,
) {
    let root = root_instance(cx.world, Some(h));
    let Some((_, info)) = cx.world.find_hardpoint_ps(root, hardpoint) else {
        return;
    };
    let frame = root
        .and_then(|i| ObjectView::instance_transform(&*cx.world, i))
        .unwrap_or(Transform::IDENTITY);
    let world_frame = mul_transform(&frame, &info);
    let turned = transpose_transform(&world_frame.rotation, pos_offset);
    let at = Vector::new(
        turned.x + world_frame.translation.x,
        turned.y + world_frame.translation.y,
        turned.z + world_frame.translation.z,
    );
    if f64::from(radius) <= IMPULSE_MINIMUM || f64::from(force) <= IMPULSE_MINIMUM {
        return;
    }
    let targets: Vec<ObjHandle> = cx
        .objects
        .bucket(ClientObjectKind::Object)
        .filter_map(|(_, o)| o.handle)
        .collect();
    for target in targets {
        let Some(position) = cx.world.get(target).map(|o| o.engine.position) else {
            continue;
        };
        let dz = position.z - at.z;
        let dy = position.y - at.y;
        let dx = position.x - at.x;
        let distance = (f64::from(dx) * f64::from(dx)
            + f64::from(dy) * f64::from(dy)
            + f64::from(dz) * f64::from(dz))
        .sqrt() as f32;
        if !(force > 0.0 && distance < radius) {
            continue;
        }
        let push = if f64::from(distance) < IMPULSE_MINIMUM {
            Vector::new(0.0, force, 0.0)
        } else {
            let scale = (1.0 - f64::from(distance) / f64::from(radius)) * f64::from(force)
                / f64::from(distance);
            Vector::new(
                (f64::from(dx) * scale) as f32,
                (f64::from(dy) * scale) as f32,
                (f64::from(dz) * scale) as f32,
            )
        };
        cx.world.linear_impulse(target, push, 1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader(text: &[u8]) -> IniReader {
        let mut reader = IniReader::new();
        assert!(reader.open_memory(text));
        reader
    }

    #[test]
    fn the_reader_keeps_the_client_actions_by_time() {
        let text = b"[fuse]\nname = f\nlifetime = 2\n\
            [start_effect]\neffect = e\nhardpoint = HpA\nat_t = 0.5\npos_offset = 1, 2, 3\n\
            [destroy_group]\ngroup_name = g\nat_t = 0\n\
            [impulse]\nat_t = 0.25\nhardpoint = HpB\nradius = 2\nforce = 3\n\
            [ignite_fuse]\nfuse = g\nat_t = 0.75\n\
            [fuse]\nname = g\nlifetime = 1\n";
        let mut r = reader(text);
        let _ = r.read_header();
        let mut fuse = ClientFuse::new(0, -1.0);
        assert!(read_fuse(&mut fuse, &mut r));
        assert!(r.is_header(b"fuse"), "the next fuse's header is left");
        assert_eq!(fuse.nickname, create_id(b"f"));
        let keys: Vec<f32> = fuse.actions.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, [0.25, 0.5, 0.75], "the server's kinds are skipped");
        let ClientActionKind::StartEffect { hardpoints, .. } = &fuse.actions[1].1.kind else {
            panic!("start_effect");
        };
        assert_eq!(hardpoints[0].pos_offset, Vector::new(1.0, 2.0, 3.0));
        // A copy's impulse has no hardpoint (`Slot30` skips it).
        let copy = fuse.copy_with(ClientFuseAction::copy);
        let ClientActionKind::Impulse { hardpoint, .. } = &copy.actions[0].1.kind else {
            panic!("impulse");
        };
        assert!(hardpoint.is_empty());
    }

    #[test]
    fn ori_offset_turns_about_y_then_the_rows() {
        let mut m = Matrix::IDENTITY;
        ori_offset(&mut m, 0.0, 0.0, 90.0);
        assert!(m.m[0][0].abs() < 1e-6 && (m.m[0][2] - 1.0).abs() < 1e-6);
        assert!((m.m[2][0] + 1.0).abs() < 1e-6);
        let mut n = Matrix::IDENTITY;
        ori_offset(&mut n, 0.0, 0.0, 0.0);
        assert_eq!(n, Matrix::IDENTITY);
    }
}
