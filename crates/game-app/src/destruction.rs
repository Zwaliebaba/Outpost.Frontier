//! The client's deaths of destroyed objects (work package P5.6):
//! `SendServerDestroyObject`'s `Slot19c` and the explosions and debris it
//! leads to, run in the space frame.
//!
//! - **The death** ([`Destruction::die`], `FClientGameobj::Slot19c` with
//!   type 1, then `Slot1b0`): the object's archetype's `explosion_arch`
//!   starts an `Action_Explode` at its position
//!   ([`crate::explosion::ExplodeAction::create`]); an object without one
//!   is done at once (`Slot15c(true)`). The receiver queues the deaths
//!   ([`crate::receiver::Receiver::deaths`]), since it has neither the
//!   effects nor the particle system.
//! - **Each frame** ([`Destruction::update`]): every running explosion
//!   updates (the client's `ActionDB`), the debris it makes joins the
//!   debris, and an object its explosion finished is done; each piece of
//!   debris updates (`FClientDebrisGameobj::update`) and, at its end,
//!   explodes or is done.
//!
//! An object that is done (`Slot15c(true)`) leaves the client's records;
//! the world's object goes with it (a held one is let go, a piece of
//! debris destroyed). The debris lives in the session's world (decision
//! O63), so the client's collision pass reports its contacts
//! ([`crate::space_frame::process_collisions`]).

use std::rc::Rc;

use game_sim::object::{ObjHandle, ObjectKind, World};
use neuron_core::math::Vector;

use crate::debris::DebrisObject;
use crate::debris_arch::DebrisArchDb;
use crate::effect_arch::EffectArchDb;
use crate::effect_spawn::SpawnOptions;
use crate::explosion::{ExplodeAction, ExplodeCx, ExplodeOutcome};
use crate::objects::{ClientObjects, GameobjKey};
use crate::space_effects::SpaceEffects;

/// A death the receiver queued (`SendServerDestroyObject` with type 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Death {
    /// The object's id.
    pub id: u32,
    /// Its client record.
    pub key: GameobjKey,
    /// The world's object (in single player the world's hold).
    pub handle: ObjHandle,
}

/// One running `Action_Explode` and the object it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct Running {
    /// The action.
    pub action: ExplodeAction,
    /// The exploding object's client record, `None` once it is done.
    pub key: Option<GameobjKey>,
}

/// What a death and a frame read and change.
pub struct DestructionCx<'a> {
    /// The session's world.
    pub world: &'a mut World,
    /// The client's objects.
    pub objects: &'a mut ClientObjects,
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a EffectArchDb,
    /// The engine's particle system.
    pub fx: &'a mut dyn crate::fx_host::FxHost,
    /// The `[EFFECTS]` and `PARTICLES` options.
    pub options: SpawnOptions,
    /// The player's ship.
    pub player: Option<ObjHandle>,
    /// The client's `rand()`.
    pub rng: &'a mut neuron_core::rng::CrtRand,
}

/// The space state's explosions and debris.
#[derive(Clone, Debug, Default)]
pub struct Destruction {
    /// The running explosions, in the order they started.
    pub explosions: Vec<Running>,
    /// The live debris, in the order it was made.
    pub debris: Vec<DebrisObject>,
    /// The debris archetypes (`[Data] debris`); `None` makes no debris.
    pub debris_db: Option<Rc<DebrisArchDb>>,
}

impl Destruction {
    /// `Slot19c(1)` and `Slot1b0(nullptr)` of a queued death: the
    /// explosion of the object's archetype at its position; without one
    /// the object is done.
    pub fn die(&mut self, death: Death, cx: &mut DestructionCx<'_>) {
        let arch = explosion_arch(cx.world, death.handle);
        let Some(explosion) = cx.world.data().archetypes.explosions.get(&arch).cloned() else {
            done(cx.world, cx.objects, Some(death.key), death.handle);
            return;
        };
        let position = cx
            .world
            .get(death.handle)
            .map_or(Vector::ZERO, |o| o.engine.position);
        let db = self.debris_db.clone();
        let (action, _flash, outcome) = {
            let mut ecx = explode_cx(cx, db.as_deref());
            ExplodeAction::create(&explosion, death.handle, position, &mut ecx, false)
        };
        let mut running = Running {
            action,
            key: Some(death.key),
        };
        self.settle(&mut running, outcome, cx);
        self.explosions.push(running);
    }

    /// The frame's update: the explosions, then the debris; a finished
    /// explosion leaves the list.
    pub fn update(&mut self, dt: f32, cx: &mut DestructionCx<'_>) {
        let db = self.debris_db.clone();
        let mut explosions = std::mem::take(&mut self.explosions);
        for running in &mut explosions {
            let owner_done = running.key.is_none();
            let outcome = {
                let mut ecx = explode_cx(cx, db.as_deref());
                running.action.update(dt, &mut ecx, owner_done)
            };
            self.settle(running, outcome, cx);
        }
        explosions.retain(|r| r.key.is_some() && r.action.lifetime > 0.0);
        // Explosions the debris starts below join after this frame's.
        self.explosions = explosions;
        let mut debris = std::mem::take(&mut self.debris);
        let mut kept = Vec::with_capacity(debris.len());
        for mut piece in debris.drain(..) {
            let outcome = piece.update(dt, cx.world);
            if let Some((arch, at)) = outcome.explode {
                piece.remaining = 0.0;
                self.explode_piece(&piece, arch, at, cx);
                kept.push(piece);
            } else if outcome.finished {
                done(cx.world, cx.objects, Some(piece.key), piece.handle);
            } else {
                kept.push(piece);
            }
        }
        kept.retain(|p| cx.objects.get(p.key).is_some());
        self.debris.extend(kept);
    }

    /// A piece's explosion at its end (`Action_Explode` on the piece).
    fn explode_piece(
        &mut self,
        piece: &DebrisObject,
        arch: u32,
        at: Vector,
        cx: &mut DestructionCx<'_>,
    ) {
        let Some(explosion) = cx.world.data().archetypes.explosions.get(&arch).cloned() else {
            done(cx.world, cx.objects, Some(piece.key), piece.handle);
            return;
        };
        let db = self.debris_db.clone();
        let (action, _flash, outcome) = {
            let mut ecx = explode_cx(cx, db.as_deref());
            ExplodeAction::create(&explosion, piece.handle, at, &mut ecx, false)
        };
        let mut running = Running {
            action,
            key: Some(piece.key),
        };
        self.settle(&mut running, outcome, cx);
        self.explosions.push(running);
    }

    /// An update's outcome: the debris it made joins the debris; an owner
    /// it finished is done.
    fn settle(
        &mut self,
        running: &mut Running,
        outcome: ExplodeOutcome,
        cx: &mut DestructionCx<'_>,
    ) {
        self.debris.extend(outcome.debris);
        if outcome.finish_owner {
            let key = running.key.take();
            self.debris.retain(|p| Some(p.key) != key);
            done(cx.world, cx.objects, key, running.action.owner);
        }
    }
}

/// The context of an explosion's call.
fn explode_cx<'b>(
    cx: &'b mut DestructionCx<'_>,
    debris: Option<&'b DebrisArchDb>,
) -> ExplodeCx<'b> {
    ExplodeCx {
        world: cx.world,
        objects: cx.objects,
        effects: cx.effects,
        db: cx.db,
        fx: cx.fx,
        options: cx.options,
        player: cx.player,
        rng: cx.rng,
        debris,
    }
}

/// The `explosion_arch` of a ship's or a solar's archetype; 0 for any
/// other object.
#[must_use]
pub fn explosion_arch(world: &World, h: ObjHandle) -> u32 {
    let Some(o) = world.get(h) else {
        return 0;
    };
    let a = &world.data().archetypes;
    match o.kind {
        ObjectKind::Ship => a
            .ships
            .get(&o.archetype)
            .map(|s| s.eq_obj.root.explosion_arch),
        ObjectKind::Solar => a
            .solars
            .get(&o.archetype)
            .map(|s| s.eq_obj.root.explosion_arch),
        _ => None,
    }
    .unwrap_or(0)
}

/// `Slot15c(true)`: the object leaves the client's records and the world
/// lets go of it (a held object is released, any other destroyed).
fn done(world: &mut World, objects: &mut ClientObjects, key: Option<GameobjKey>, h: ObjHandle) {
    if let Some(k) = key {
        let _ = objects.unregister(k);
    }
    if !world.release_held(h) && world.get(h).is_some() {
        world.destroy(h, 0);
    }
}
