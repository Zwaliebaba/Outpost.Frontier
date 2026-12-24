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
//! An object that is done (`Slot15c(true)`) is only marked
//! ([`crate::objects::ClientObjects::mark_done`]): it is found and drawn
//! once more, and its effects emit once more. After the frame's draw
//! ([`Destruction::reap`], `ClientObjDb_Reap`) it leaves the client's
//! records, and the world's object goes with it (a held one is let go, a
//! piece of debris destroyed). The debris lives in the session's world (decision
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

/// A death the receiver queued (`SendServerDestroyObject` with type 0
/// or 1, or a container's type 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Death {
    /// The object's id.
    pub id: u32,
    /// The destroy type: 0 vanishes, 1 explodes, 2 (a container) is
    /// tractored in.
    pub destroy_type: u8,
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

/// An object marked done, for the frame's reap.
#[derive(Clone, Copy, Debug)]
pub struct Reap {
    /// The client's object; `None` for one without a record.
    pub key: Option<GameobjKey>,
    /// The world's object, which goes with it; `None` for one the server
    /// kept.
    pub handle: Option<ObjHandle>,
    /// The world's object is destroyed when it is not one held for the
    /// client.
    pub destroys: bool,
}

/// The space state's explosions and debris.
#[derive(Clone, Debug, Default)]
pub struct Destruction {
    /// The running explosions, in the order they started.
    pub explosions: Vec<Running>,
    /// The live debris, in the order it was made.
    pub debris: Vec<DebrisObject>,
    /// The objects marked done since the last reap, in the order they were
    /// marked ([`Destruction::reap`]).
    pub reaps: Vec<Reap>,
    /// The debris archetypes (`[Data] debris`); `None` makes no debris.
    pub debris_db: Option<Rc<DebrisArchDb>>,
    /// The blasts that reached the player's ship since the space frame
    /// last took them (`FlashTowardsPoint`'s points).
    pub damage_flashes: Vec<Vector>,
    /// The shatters since the oracle last took them (port-only `shatter`
    /// records).
    pub shatter_notes: Vec<crate::explosion::ShatterNote>,
    /// The debris' lives since the oracle last took them (`debrislife`,
    /// PT48 remainder (1)).
    pub life_notes: Vec<DebrisLifeNote>,
    /// Each live piece's make order, as the `debrislife` record keys it.
    pub serials: std::collections::BTreeMap<crate::objects::GameobjKey, u32>,
    /// The next piece's make order.
    pub next_serial: u32,
}

/// The `debrislife` record (PT48 remainder (1)) of a piece's make
/// (`FClientDebrisGameobj::Init`), the end of its countdown (`update`) or
/// its free (the destructor): its make order, `Slot178`'s sphere (not at
/// the free), its death method (0 exploding, 1 vanishing), lifetimes,
/// countdown left and +0xbc flag.
#[derive(Clone, Debug, PartialEq)]
pub struct DebrisLifeNote {
    pub event: &'static str,
    pub serial: u32,
    pub sphere: Option<(f32, Vector)>,
    pub method: i32,
    pub min: f32,
    pub max: f32,
    pub remaining: f32,
    pub near: bool,
}

impl Destruction {
    /// A `debrislife` note of `piece` (the oracle writes it).
    fn note_life(
        &mut self,
        event: &'static str,
        piece: &DebrisObject,
        world: &World,
        sphere: bool,
    ) {
        let serial = match self.serials.get(&piece.key) {
            Some(&s) => s,
            None => {
                let s = self.next_serial;
                self.next_serial += 1;
                self.serials.insert(piece.key, s);
                s
            }
        };
        self.life_notes.push(DebrisLifeNote {
            event,
            serial,
            sphere: (sphere && world.get(piece.handle).is_some())
                .then(|| world.physical_radius_r(piece.handle)),
            method: match piece.death_method {
                crate::debris_arch::DeathMethod::Exploding => 0,
                crate::debris_arch::DeathMethod::Vanishing => 1,
            },
            min: piece.lifetime_min,
            max: piece.lifetime_max,
            remaining: piece.remaining,
            near: piece.lod_near,
        });
        if event == "free" {
            self.serials.remove(&piece.key);
        }
    }

    /// The space state's teardown: every live piece goes (its
    /// destructor's `debrislife` free, in make order), with the debris
    /// list.
    pub fn free_all(&mut self, world: &World) {
        let debris = std::mem::take(&mut self.debris);
        for piece in &debris {
            self.note_life("free", piece, world, false);
        }
    }

    /// `Slot19c` of a queued death. Type 0 (`Slot15c(true)`): the object
    /// is done. Type 1, with `Slot1b0(nullptr)`: the explosion of the
    /// object's archetype at its position; without one the object is done.
    /// Type 2 (`FClientLootGameobj::Slot19c`, a container tractored in):
    /// its archetype's `tractored_explosion` at its position, without the
    /// hit points' reset or the effects' clear; without one it is done.
    pub fn die(&mut self, death: Death, cx: &mut DestructionCx<'_>) {
        cx.world.client_takes(death.handle);
        if death.destroy_type == 2 {
            let arch = tractored_explosion_arch(cx.world, death.handle);
            match cx.world.data().archetypes.explosions.get(&arch).cloned() {
                Some(explosion) => self.explode(death, &explosion, cx),
                None => self.done(cx.world, cx.objects, Some(death.key), death.handle),
            }
            return;
        }
        // `FClientSimpleGameobj::Slot19c`: `set_hit_pts(0)` first.
        if let Some(o) = cx.world.get_mut(death.handle) {
            o.simple.hit_pts = 0.0;
        }
        if death.destroy_type == 0 {
            // `Slot15c(true)` in the delivery: the record and the world's
            // object go at the frame's end (`ClientObjDb_Reap`), after its
            // draw.
            self.done(cx.world, cx.objects, Some(death.key), death.handle);
            return;
        }
        // `FClientEquippedObj::Slot1b0`: the attached equipment comes off and
        // the collision groups die before the explosion. Each piece is the
        // owner's `notify(5)`, without its separation explosion while the
        // owner is being destroyed (`Slot154`, set by the type 1 death).
        for separation in cx.world.client_explode_equipped(death.handle) {
            self.spawn_part_debris(
                separation.piece,
                None,
                separation.debris_type,
                0,
                separation.owner,
                cx,
            );
        }
        let arch = explosion_arch(cx.world, death.handle);
        let Some(explosion) = cx.world.data().archetypes.explosions.get(&arch).cloned() else {
            self.done(cx.world, cx.objects, Some(death.key), death.handle);
            return;
        };
        // `CliEffectListClear(list, none)`: every effect on the object is
        // stopped and released.
        {
            let host = crate::space_effects::ObjectEffects {
                objects: &*cx.objects,
                view: &*cx.world,
                lod: None,
                fields: None,
            };
            let fx = &mut *cx.fx;
            cx.effects
                .with_object_list(death.key.watch(), |effects, list| {
                    list.clear(None, effects, &host, fx);
                });
        }
        self.explode(death, &explosion, cx);
    }

    /// `Action_Explode::Create(arch, this, &get_position())` into the
    /// object's `ActionDB`.
    fn explode(
        &mut self,
        death: Death,
        explosion: &game_sim::data::archetype::misc::Explosion,
        cx: &mut DestructionCx<'_>,
    ) {
        let position = cx
            .world
            .get(death.handle)
            .map_or(Vector::ZERO, |o| o.engine.position);
        self.explode_at(death.key, death.handle, explosion, position, cx);
    }

    /// `IClientImpl::SendServerExplodeAsteroidMine` on the record `key`:
    /// the mine goes off at its position plus the offset
    /// ([`Self::explode_field_rock`]).
    pub fn explode_mine(&mut self, key: GameobjKey, offset: Vector, cx: &mut DestructionCx<'_>) {
        let Some(p) = cx
            .objects
            .get(key)
            .and_then(|o| cx.world.get(o.handle?))
            .map(|o| o.engine.position)
        else {
            return;
        };
        let at = Vector::new(offset.x + p.x, p.y + offset.y, p.z + offset.z);
        self.explode_field_rock(key, at, cx);
    }

    /// `FCliMedAsteroidGameobj::Slot1b0(&at)`: nothing while the rock has
    /// an explosion running; a warning for a rock without an explosion or
    /// one whose explosion ends its object; otherwise the explosion of its
    /// archetype at `at`. The rock stays.
    pub fn explode_field_rock(&mut self, key: GameobjKey, at: Vector, cx: &mut DestructionCx<'_>) {
        if self.explosions.iter().any(|r| r.key == Some(key)) {
            return;
        }
        let Some(handle) = cx.objects.get(key).and_then(|o| o.handle) else {
            return;
        };
        let arch = explosion_arch(cx.world, handle);
        let Some(explosion) = cx.world.data().archetypes.explosions.get(&arch).cloned() else {
            crate::environment::field_rocks::warn(
                0x7a5,
                "asteroid_mine told to explode but has no explosion archetype",
            );
            return;
        };
        if explosion.process != 2 {
            crate::environment::field_rocks::warn(
                0x79c,
                "Explosion process for asteroid should be set to none",
            );
            return;
        }
        self.explode_at(key, handle, &explosion, at, cx);
    }

    /// `Action_Explode::Create(arch, object, &position)` into the object's
    /// `ActionDB`.
    fn explode_at(
        &mut self,
        key: GameobjKey,
        handle: ObjHandle,
        explosion: &game_sim::data::archetype::misc::Explosion,
        position: Vector,
        cx: &mut DestructionCx<'_>,
    ) {
        let db = self.debris_db.clone();
        let (action, flash, outcome) = {
            let mut ecx = explode_cx(cx, db.as_deref());
            ExplodeAction::create(explosion, handle, position, &mut ecx, false)
        };
        self.damage_flashes.extend(flash);
        let mut running = Running {
            action,
            key: Some(key),
        };
        self.settle(&mut running, outcome, cx);
        self.explosions.push(running);
    }

    /// `FCliDynamicAsteroidGameobj::Slot1b0`'s
    /// `Action_Explode::Create(ExplosionArch, this, &Copy)` at `at`. The
    /// explosion must have the process `none` (2), else it is reported and
    /// not made; so the rock stays. In the data these explosions have no
    /// lifetime: the action ends in its first update and is not kept.
    pub fn explode_rock(
        &mut self,
        rock: ObjHandle,
        arch: u32,
        at: Vector,
        cx: &mut DestructionCx<'_>,
    ) {
        let Some(explosion) = cx.world.data().archetypes.explosions.get(&arch).cloned() else {
            return;
        };
        if explosion.process != 2 {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                "Client\\Space\\CliAsteroid.cpp(2124) : *** WARNING: Explosion process for \
                 dynamic asteroid should be set to NONE",
            );
            return;
        }
        let db = self.debris_db.clone();
        let (_, flash, outcome) = {
            let mut ecx = explode_cx(cx, db.as_deref());
            ExplodeAction::create(&explosion, rock, at, &mut ecx, false)
        };
        self.damage_flashes.extend(flash);
        for piece in &outcome.debris {
            self.note_life("make", piece, cx.world, true);
        }
        self.debris.extend(outcome.debris);
    }

    /// `Slot15c(true)` of an object the server kept (a ship that left its
    /// system, a field's rock whose cube went far): it is marked done; the
    /// frame's reap takes the client's record, and the world's object stays
    /// the server's.
    pub fn vanish(&mut self, key: GameobjKey, objects: &mut ClientObjects) {
        if objects.mark_done(key) {
            self.reaps.push(Reap {
                key: Some(key),
                handle: None,
                destroys: false,
            });
        }
    }

    /// `Slot15c(true)`: the object is marked done and its collisions go
    /// off; the frame's reap frees it.
    fn done(
        &mut self,
        world: &mut World,
        objects: &mut ClientObjects,
        key: Option<GameobjKey>,
        h: ObjHandle,
    ) {
        world.set_collisions(h, false);
        if key.is_none_or(|k| objects.mark_done(k)) {
            self.reaps.push(Reap {
                key,
                handle: Some(h),
                destroys: true,
            });
        }
    }

    /// `Slot15c(true)` of a ship that landed (`Action_Land::update`) or
    /// jumped (`SetJumpState(2)`): it is
    /// marked done; the frame's reap takes the client's record and the
    /// client's hold of the world's object, whose own end is the server's.
    pub fn landed(&mut self, key: GameobjKey, h: ObjHandle, objects: &mut ClientObjects) {
        if objects.mark_done(key) {
            self.reaps.push(Reap {
                key: Some(key),
                handle: Some(h),
                destroys: false,
            });
        }
    }

    /// `ClientObjDb_Reap`, after the frame's draw: every object marked
    /// done goes. `~FClientGameobj` clears its effect list while its
    /// instances still stand (each effect killed, frozen to the world at
    /// its pose, and released; one the world has removed since is
    /// detached first, D1416), the client's record goes, and the world
    /// lets go of its object: a held one is freed (O64), any other
    /// destroyed; one the server kept stays, in single player.
    ///
    /// The reference walks the kinds' lists; here the objects go in the
    /// order they were marked. Nothing in it draws from the shared `rand`.
    pub fn reap(&mut self, cx: &mut DestructionCx<'_>) {
        for reap in std::mem::take(&mut self.reaps) {
            if let Some(key) = reap.key {
                {
                    let host = crate::space_effects::ObjectEffects {
                        objects: &*cx.objects,
                        view: &*cx.world,
                        lod: None,
                        fields: None,
                    };
                    cx.effects.clear_object_list(key.watch(), &host, cx.fx);
                }
                let gone = cx.objects.unregister(key).and_then(|o| o.handle);
                if let Some(h) = gone {
                    cx.world.disconnect_client_lights(h);
                }
                // Its actions go with it (`~FClientGameobj`): a kept
                // rock's explosion may still run.
                if reap.handle.is_none() {
                    self.explosions.retain(|r| r.key != Some(key));
                }
            }
            let Some(h) = reap.handle else { continue };
            if !cx.world.release_held(h) {
                // A death begun before the server's reap that was to hand
                // the object over (O64): let go of it there, so that reap
                // frees it.
                cx.world.cancel_hand_over(h);
                // A remote client's world is its own: nobody else ends one.
                let own = !cx.world.config().single_player;
                if (reap.destroys || own) && cx.world.get(h).is_some() {
                    cx.world.destroy(h, 0);
                }
            }
        }
    }

    /// Whether an object waits for the frame's reap.
    #[must_use]
    pub fn reap_pending(&self) -> bool {
        !self.reaps.is_empty()
    }

    /// `FClientEquippedObj`'s damage slot (`Slot198`), its last part:
    /// `destroy_sub_objs(Damage, true)` disconnects the attached items the
    /// list gives a fate, each one that comes off answered as `notify(5)`
    /// does, then destroys the groups the list gives a fate, each one that
    /// separates answered as `notify(7)` does ([`Destruction::separate`]),
    /// and each one whose parts go in place as `notify(8)` does: the
    /// owner's effects on those parts are stopped where they stand
    /// ([`crate::effect_spawn::EffectList::stop_on_parts`]). Before its
    /// group goes, a light, an attached effect or a nozzle's flame on it
    /// ends (PT133), so that no piece takes it along.
    ///
    /// `heard` runs between an item's destruction and its debris: in the
    /// reference the items' wrappers hear at once what it does to the
    /// other items (a shield that loses its last generator goes offline),
    /// and their draws from the shared `rand` come before the debris's.
    pub fn receive_damage(
        &mut self,
        key: GameobjKey,
        list: &game_sim::protocol::records::DamageList,
        cx: &mut DestructionCx<'_>,
        heard: &mut dyn FnMut(ObjHandle, &mut DestructionCx<'_>),
    ) {
        let Some(handle) = cx.objects.get(key).and_then(|o| o.handle) else {
            return;
        };
        let list = game_sim::object::damage::DamageList {
            entries: crate::receiver::damage::entries(list),
            destroyed: list.destroyed != 0,
            inflictor_id: list.inflictor_id,
            ..Default::default()
        };
        // `destroy_equipment` first, item by item: each attached item that
        // comes off is the owner's `notify(5)`, with its separation
        // explosion (the owner lives).
        for entry in &list.entries {
            let one = game_sim::object::damage::DamageList {
                entries: vec![*entry],
                ..list.clone()
            };
            let (separations, in_place) = cx.world.client_destroy_equipment(handle, &one);
            // The lights of a group that goes, before it does.
            cx.objects.sweep_lights(cx.world, key);
            // `notify(6)`: an item that goes without coming off.
            stop_effects_on(key, in_place, cx);
            heard(handle, cx);
            for separation in separations {
                self.spawn_part_debris(
                    separation.piece,
                    None,
                    separation.debris_type,
                    separation.separation_explosion,
                    separation.owner,
                    cx,
                );
            }
        }
        let (separations, in_place) = cx.world.client_destroy_groups(handle, &list);
        for separation in separations {
            self.separate(separation, cx);
        }
        // `notify(8)`: a group whose parts go in place.
        stop_effects_on(key, in_place, cx);
        if !cx.world.config().single_player {
            cx.world.client_clean_up(handle);
        }
    }

    /// `FClientEquippedObj::notify(7)` and `SpawnPartDebris`: the group's
    /// piece becomes debris of the group's `debris_type` (the default
    /// record for an unknown one), and unless the owner is being destroyed
    /// (`Slot154`, never for a live owner here) the group's
    /// `separation_explosion` starts on it at the owner's position. The
    /// owner's effects on the piece's instance move to it
    /// (`CliEffectListDetachPart`). Without debris archetypes
    /// nothing is made.
    pub fn separate(
        &mut self,
        separation: game_sim::object::world::GroupSeparation,
        cx: &mut DestructionCx<'_>,
    ) {
        self.spawn_part_debris(
            separation.piece,
            Some(separation.owner),
            separation.debris_type,
            separation.separation_explosion,
            separation.owner,
            cx,
        );
    }

    /// `FClientEquippedObj::SpawnPartDebris(piece, debris_type, explosion)`:
    /// the piece becomes debris of the `debris_type` record (the default
    /// one for an unknown type) and a nonzero `explosion` starts on it at
    /// the owner's position. A piece of the owner's own model (`split_of`,
    /// a separated group) draws that part; an item's piece its own model.
    /// Without debris archetypes nothing is made.
    fn spawn_part_debris(
        &mut self,
        piece: game_sim::object::ObjHandle,
        split_of: Option<game_sim::object::ObjHandle>,
        debris_type: u32,
        explosion: u32,
        owner: game_sim::object::ObjHandle,
        cx: &mut DestructionCx<'_>,
    ) {
        let Some(db) = self.debris_db.clone() else {
            return;
        };
        let arch = db.find(debris_type).copied().unwrap_or(db.default);
        let debris = {
            let mut dcx = crate::debris::DebrisCx {
                world: &mut *cx.world,
                objects: &mut *cx.objects,
                effects: &mut *cx.effects,
                db: cx.db,
                fx: &mut *cx.fx,
                options: cx.options,
                rng: &mut *cx.rng,
            };
            let mut debris = DebrisObject::for_object(piece, &arch, &mut dcx);
            if let Some(from) = split_of {
                debris.split_from(from, dcx.world);
            }
            debris
        };
        let key = debris.key;
        self.note_life("make", &debris, cx.world, true);
        self.debris.push(debris);
        move_part_effects(owner, piece, key, cx);
        if explosion == 0 {
            return;
        }
        let Some(explosion) = cx
            .world
            .data()
            .archetypes
            .explosions
            .get(&explosion)
            .cloned()
        else {
            return;
        };
        let at = cx
            .world
            .get(owner)
            .map_or(Vector::ZERO, |o| o.engine.position);
        let (action, flash, outcome) = {
            let mut ecx = explode_cx(cx, Some(&db));
            ExplodeAction::create(&explosion, piece, at, &mut ecx, false)
        };
        self.damage_flashes.extend(flash);
        let mut running = Running {
            action,
            key: Some(key),
        };
        self.settle(&mut running, outcome, cx);
        self.explosions.push(running);
    }

    /// An object the server's reap handed over (O64) is held under `new`
    /// now: the explosions on it and the debris split from it, begun on
    /// the server's handle `old`, follow it.
    pub fn follow_hand_over(
        &mut self,
        old: game_sim::object::ObjHandle,
        new: game_sim::object::ObjHandle,
    ) {
        for running in &mut self.explosions {
            if running.action.owner == old {
                running.action.owner = new;
            }
        }
        for piece in &mut self.debris {
            if piece.handle == old {
                piece.handle = new;
            }
            if let Some((owner, _)) = piece.split.as_mut()
                && *owner == old
            {
                *owner = new;
            }
        }
        for reap in &mut self.reaps {
            if reap.handle == Some(old) {
                reap.handle = Some(new);
            }
        }
    }

    /// The frame's update: the explosions, then the debris; a finished
    /// explosion leaves the list.
    pub fn update(&mut self, dt: f32, cx: &mut DestructionCx<'_>) {
        let db = self.debris_db.clone();
        let mut explosions = std::mem::take(&mut self.explosions);
        for running in &mut explosions {
            let owner_done = running.key.is_none_or(|k| cx.objects.is_done(k));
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
            if outcome.explode.is_some() || outcome.finished {
                self.note_life("end", &piece, cx.world, true);
            }
            if let Some((arch, at)) = outcome.explode {
                piece.remaining = 0.0;
                self.explode_piece(&piece, arch, at, cx);
                kept.push(piece);
            } else if outcome.finished {
                self.note_life("free", &piece, cx.world, false);
                self.done(cx.world, cx.objects, Some(piece.key), piece.handle);
            } else {
                kept.push(piece);
            }
        }
        let (live, gone): (Vec<_>, Vec<_>) =
            kept.into_iter().partition(|p| cx.objects.is_live(p.key));
        for piece in &gone {
            self.note_life("free", piece, cx.world, false);
        }
        let kept = live;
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
            self.done(cx.world, cx.objects, Some(piece.key), piece.handle);
            return;
        };
        let db = self.debris_db.clone();
        let (action, flash, outcome) = {
            let mut ecx = explode_cx(cx, db.as_deref());
            ExplodeAction::create(&explosion, piece.handle, at, &mut ecx, false)
        };
        self.damage_flashes.extend(flash);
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
        for piece in &outcome.debris {
            self.note_life("make", piece, cx.world, true);
        }
        self.debris.extend(outcome.debris);
        self.shatter_notes.extend(outcome.shatter_note);
        if outcome.finish_owner {
            let key = running.key.take();
            let finished: Vec<_> = self
                .debris
                .iter()
                .filter(|p| Some(p.key) == key)
                .cloned()
                .collect();
            for piece in &finished {
                self.note_life("free", piece, cx.world, false);
            }
            self.debris.retain(|p| Some(p.key) != key);
            self.done(cx.world, cx.objects, key, running.action.owner);
        }
    }
}

/// `FClientEquippedObj::notify` 6 and 8: the owner's effects on the parts
/// that go in place are stopped (`CliEffectListDetachPart(list, root,
/// none)`).
fn stop_effects_on(
    key: GameobjKey,
    in_place: Vec<game_sim::object::world::InPlaceDetach>,
    cx: &mut DestructionCx<'_>,
) {
    for detach in in_place {
        let parts: Vec<(i32, neuron_core::math::Transform)> = detach
            .instances
            .iter()
            .filter_map(|(i, frame)| Some((i32::try_from(i.index()).ok()?, *frame)))
            .collect();
        let host = crate::space_effects::ObjectEffects {
            objects: &*cx.objects,
            view: &*cx.world,
            lod: None,
            fields: None,
        };
        let fx = &mut *cx.fx;
        cx.effects.with_object_list(key.watch(), |effects, list| {
            list.stop_on_parts(&parts, effects, &host, fx);
        });
    }
}

/// `CliEffectListDetachPart(owner's list, piece's instance, debris)`: the
/// owner's effects on the piece's instance tree leave its list, the live
/// ones for the debris' list (following the debris), the rest stopped.
fn move_part_effects(
    owner: game_sim::object::ObjHandle,
    piece: game_sim::object::ObjHandle,
    debris: GameobjKey,
    cx: &mut DestructionCx<'_>,
) {
    let Some(owner_watch) = cx
        .objects
        .iter()
        .find(|(_, o)| o.handle == Some(owner))
        .map(|(k, _)| k.watch())
    else {
        return;
    };
    let Some(part) = cx
        .world
        .get(piece)
        .and_then(|o| o.engine.instance)
        .and_then(|i| i32::try_from(i.index()).ok())
    else {
        return;
    };
    let host = crate::space_effects::ObjectEffects {
        objects: &*cx.objects,
        view: &*cx.world,
        lod: None,
        fields: None,
    };
    let scene = cx.world.scene();
    // `IsDescendant(parent, child)`: the child's parent chain reaches the
    // parent (the parent itself counts).
    let is_descendant = |parent: i32, child: i32| {
        let mut at = u32::try_from(child)
            .ok()
            .map(neuron_core::scene::InstanceId::from_index);
        while let Some(i) = at {
            if i32::try_from(i.index()).ok() == Some(parent) {
                return true;
            }
            at = scene.instance_parent(Some(i));
        }
        false
    };
    let watch = debris.watch();
    let fx = &mut *cx.fx;
    cx.effects.with_object_list(owner_watch, |effects, list| {
        effects.with_object_list(watch, |effects, new_list| {
            list.detach_part(
                part,
                Some(crate::effect_spawn::NewOwner {
                    list: new_list,
                    watch,
                }),
                &is_descendant,
                effects,
                &host,
                fx,
            );
        });
    });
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

/// The `explosion_arch` of the object's archetype
/// (`FClientGameobj::Slot170`, which reads any archetype's): a ship's, a
/// solar's, a field rock's, or an equipment record's (a container's, a missile's, a
/// mine's or a countermeasure's munition); 0 for any other object.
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
        ObjectKind::Asteroid => a.asteroids.get(&o.archetype).map(|s| s.root.explosion_arch),
        _ => a.equipment.get(&o.archetype).map(|e| e.root.explosion_arch),
    }
    .unwrap_or(0)
}

/// The `tractored_explosion` of a container's archetype
/// (`FClientLootGameobj::Slot170`); 0 for any other object.
#[must_use]
pub fn tractored_explosion_arch(world: &World, h: ObjHandle) -> u32 {
    world
        .get(h)
        .filter(|o| o.kind == ObjectKind::Loot)
        .and_then(|o| world.data().archetypes.equipment.get(&o.archetype))
        .map_or(0, |e| e.tractored_explosion)
}
