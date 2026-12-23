//! A jump's effects made (`FJumpShipEffect`'s four companions,
//! `jump_effect.cpp:679-880`; D1425, PT123). [`crate::jump`] says when each
//! starts and stops ([`JumpFx`]); the space frame makes them here, where the
//! effects are at hand.
//!
//! - **The tunnel's effect** (`FxB`, the gate's `jump_tunnel_effect`): the
//!   player's, from the jump's start in the gate's jump-out frame, on the
//!   ship from the tunnel's entry, stopped shortly before the jump in is
//!   over.
//! - **The jump out's and the jump in's** (`FxA`, `FxC`): at the ship as it
//!   enters the tunnel and as the player's jumps in, then on it.
//! - **The done effect** (`FxD`): on the ship, in its effect list; the
//!   original data names none.
//!
//! The first three come from the jump's own factory: their particles are of
//! the type the tunnel's draw asks for, and always shown.

use std::collections::BTreeMap;

use game_sim::object::World;
use neuron_core::math::{Matrix, Transform, Vector};

use crate::effect_arch::EffectArchDb;
use crate::effect_spawn::{
    Companion, EffectFactory, Placement, SpawnOptions, create_one_shot, create_one_shot_with,
};
use crate::fx_host::FxHost;
use crate::jump::JumpFx;
use crate::objects::{ClientObjects, GameobjKey};
use crate::space_effects::{ObjectEffects, SpaceEffects};

/// What making a jump's effects reads and writes.
pub struct JumpFxCx<'a> {
    /// The shared world.
    pub world: &'a World,
    /// The client's objects.
    pub objects: &'a ClientObjects,
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a EffectArchDb,
    /// The engine's particle system and the client's sounds.
    pub fx: &'a mut dyn FxHost,
    /// The `[EFFECTS]` and `PARTICLES` options.
    pub options: SpawnOptions,
}

/// A jump's companions.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Companions {
    /// `FxA`: `jump_out_effect`.
    jump_out: Companion,
    /// `FxB`: the gate's `jump_tunnel_effect`.
    tunnel: Companion,
    /// `FxC`: `jump_in_effect`.
    jump_in: Companion,
    /// `FxD`: the done effect, and the ship whose list holds it.
    done: Option<(GameobjKey, Companion)>,
}

/// The jumps' companions, by ship id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JumpEffects {
    ships: BTreeMap<u32, Companions>,
}

/// The ship of a jump: its key, its engine index and where it is.
struct Ship {
    key: GameobjKey,
    engine_index: i32,
    position: Vector,
}

impl JumpFxCx<'_> {
    fn ship(&self, id: u32) -> Option<Ship> {
        let (key, object) = self.objects.find(id, 1)?;
        let engine = &self.world.get(object.handle?)?.engine;
        Some(Ship {
            key,
            engine_index: engine
                .instance
                .map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1)),
            position: engine.position,
        })
    }

    /// What the effects ask of the world, beside the effects themselves.
    fn parts(&mut self) -> (ObjectEffects<'_>, &mut SpaceEffects, &mut dyn FxHost) {
        (
            ObjectEffects {
                objects: self.objects,
                view: self.world,
                lod: None,
                fields: None,
            },
            &mut *self.effects,
            &mut *self.fx,
        )
    }

    /// `CliCreateEffectWorldOneShotOn` with the jump's factory, at rest;
    /// reported when nothing starts (`line`, `what`).
    fn start(&mut self, effect: u32, at: Transform, line: u32, what: &str) -> Option<Companion> {
        let (db, options) = (self.db, self.options);
        let made = db.find(effect).filter(|_| effect != 0).and_then(|arch| {
            let (host, effects, fx) = self.parts();
            create_one_shot_with(
                EffectFactory::Jump,
                effects,
                db,
                arch,
                Placement::World {
                    local: at,
                    velocity: Vector::ZERO,
                },
                None,
                options,
                true,
                &host,
                fx,
            )
            .flatten()
        });
        if made.is_none() {
            warn(line, what, effect);
        }
        made
    }

    fn attach(&mut self, companion: &Companion, ship: &Ship) {
        let (host, effects, fx) = self.parts();
        companion.attach(
            ship.key.watch(),
            ship.engine_index,
            Transform::IDENTITY,
            effects,
            &host,
            fx,
        );
    }

    /// `CliEffectCompanionArmStop`, then `CliEffectCompanionClear`.
    fn stop(&mut self, companion: &mut Companion) {
        let (host, effects, fx) = self.parts();
        companion.arm_stop(effects, &host, fx);
        companion.clear(effects, fx);
    }
}

fn warn(line: u32, what: &str, effect: u32) {
    neuron_core::diag::dump(
        neuron_core::diag::DumpFlags::WARNING,
        &format!(
            "Client\\Space\\JumpEffect.cpp({line}) : *** WARNING: {what} effect ({effect:#x}) did not create."
        ),
    );
}

impl JumpEffects {
    /// One of the jumps' steps.
    pub fn play(&mut self, step: JumpFx, cx: &mut JumpFxCx<'_>) {
        match step {
            JumpFx::Tunnel {
                ship,
                effect,
                position,
                orientation,
            } => {
                let at = Transform::new(orientation, position);
                if let Some(made) = cx.start(effect, at, 0x246, "jump out") {
                    self.ships.entry(ship).or_default().tunnel = made;
                }
            }
            JumpFx::Enter { ship: id, effect } => {
                let Some(ship) = cx.ship(id) else { return };
                let fx = self.ships.entry(id).or_default();
                cx.attach(&fx.tunnel, &ship);
                let at = Transform::new(Matrix::IDENTITY, ship.position);
                if let Some(made) = cx.start(effect, at, 0x25e, "jump out") {
                    cx.attach(&made, &ship);
                    fx.jump_out = made;
                }
            }
            JumpFx::JumpIn { ship: id, effect } => {
                let Some(ship) = cx.ship(id) else { return };
                let at = Transform::new(Matrix::IDENTITY, ship.position);
                if let Some(made) = cx.start(effect, at, 0x277, "jump in") {
                    cx.attach(&made, &ship);
                    self.ships.entry(id).or_default().jump_in = made;
                }
            }
            JumpFx::StopTunnel { ship } => {
                if let Some(fx) = self.ships.get_mut(&ship) {
                    cx.stop(&mut fx.tunnel);
                }
            }
            JumpFx::Done { ship: id, effect } => {
                // An empty name returns quietly.
                if effect == 0 {
                    return;
                }
                let Some(ship) = cx.ship(id) else { return };
                match done(&ship, effect, cx) {
                    Some(made) => {
                        self.ships.entry(id).or_default().done = Some((ship.key, made));
                    }
                    None => warn(0x293, "jump done", effect),
                }
            }
            JumpFx::End { ship } => {
                if let Some(fx) = self.ships.remove(&ship) {
                    end(fx, cx);
                }
            }
        }
    }

    /// Ends the effects of every jump `under_way` does not have: a ship that
    /// left the client mid-jump takes its jump along
    /// (`~FClientShipGameobj`).
    pub fn keep(&mut self, under_way: impl Fn(u32) -> bool, cx: &mut JumpFxCx<'_>) {
        let gone: Vec<u32> = self
            .ships
            .keys()
            .copied()
            .filter(|&id| !under_way(id))
            .collect();
        for id in gone {
            self.play(JumpFx::End { ship: id }, cx);
        }
    }
}

/// `CliCreateEffectOneShot` on the ship, into its effect list.
fn done(ship: &Ship, effect: u32, cx: &mut JumpFxCx<'_>) -> Option<Companion> {
    let (db, options) = (cx.db, cx.options);
    let arch = db.find(effect)?;
    let (host, effects, fx) = cx.parts();
    let watch = ship.key.watch();
    effects
        .with_object_list(watch, |effects, list| {
            create_one_shot(
                effects,
                db,
                arch,
                Placement::Attached {
                    owner: Some(watch),
                    engine_index: ship.engine_index,
                    local: Transform::IDENTITY,
                },
                Some(list),
                options,
                true,
                &host,
                fx,
            )
        })
        .flatten()
}

/// `~FJumpShipEffect`: the jump out's effect, the jump in's, the done
/// effect off the ship's list, then the tunnel's.
fn end(mut jump: Companions, cx: &mut JumpFxCx<'_>) {
    cx.stop(&mut jump.jump_out);
    cx.stop(&mut jump.jump_in);
    if let Some((key, mut done)) = jump.done {
        let (host, effects, fx) = cx.parts();
        let removed = effects.with_object_list(key.watch(), |effects, list| {
            list.remove(&mut done, effects, &host, fx)
        });
        if !removed {
            done.clear(effects, fx);
        }
    }
    cx.stop(&mut jump.tunnel);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx_host::no_fx;
    use crate::tradelane::tests::{ship, world};
    use neuron_client::render::effects::particle::JUMP_TYPE;

    /// An effect archetype of another type with a particle, `fx`.
    fn db() -> (EffectArchDb, u32) {
        let text = b"[VisEffect]\nnickname = ale\neffect_crc = 1234\nparticlefx = fx\\a.ale\n\
                     [Effect]\nnickname = fx\neffect_type = EFT_LANE_SHIP\nvis_effect = ale\n";
        let mut reader = neuron_core::ini::IniReader::new();
        assert!(reader.open_memory(text));
        let mut db = EffectArchDb::default();
        db.read(
            &mut reader,
            &|_| false,
            &mut game_sim::data::string_cache::StringCache::new(),
        );
        let id = db.effects.values().next().expect("the effect").nickname_id;
        (db, id)
    }

    /// The tunnel's effect starts free in the gate's frame, goes onto the
    /// ship at the tunnel's entry beside the jump out's, and stops before
    /// the jump's end; the jump in's starts on the ship; the end stops the
    /// rest. Every particle is of the type the tunnel draws.
    #[test]
    fn a_jumps_effects_follow_its_states() {
        let (db, effect) = db();
        let mut world = world();
        let mut objects = ClientObjects::default();
        let (key, handle) = ship(&mut world, &mut objects, 11, 100.0);
        let instance = world.get(handle).and_then(|o| o.engine.instance);
        let index = instance.map_or(-1, |i| i32::try_from(i.index()).unwrap());
        let mut effects = SpaceEffects::default();
        let mut fx = no_fx();
        let mut jumps = JumpEffects::default();
        let mut cx = JumpFxCx {
            world: &world,
            objects: &objects,
            effects: &mut effects,
            db: &db,
            fx: &mut fx,
            options: SpawnOptions {
                effects: true,
                particles: true,
            },
        };
        let gate = Vector::new(1.0, 2.0, 3.0);
        jumps.play(
            JumpFx::Tunnel {
                ship: 11,
                effect,
                position: gate,
                orientation: Matrix::IDENTITY,
            },
            &mut cx,
        );
        let tunnel = jumps.ships[&11].tunnel.particle.expect("the tunnel's");
        let p = cx.effects.particles.get(tunnel).expect("in the set");
        assert_eq!((p.base.type_id, p.jump), (JUMP_TYPE, true));
        assert_eq!((p.base.watch, p.base.instance), (None, -1));
        assert_eq!(p.base.local.translation, gate);

        jumps.play(JumpFx::Enter { ship: 11, effect }, &mut cx);
        let out = jumps.ships[&11].jump_out.particle.expect("the jump out's");
        for id in [tunnel, out] {
            let p = cx.effects.particles.get(id).expect("in the set");
            assert_eq!(p.base.type_id, JUMP_TYPE);
            assert_eq!((p.base.watch, p.base.instance), (Some(key.watch()), index));
            assert_eq!(p.base.local, Transform::IDENTITY);
        }

        let dead = |cx: &JumpFxCx<'_>, id| {
            let p = cx.effects.particles.get(id);
            p.is_none_or(|p| p.base.flags & 2 != 0)
        };
        jumps.play(JumpFx::JumpIn { ship: 11, effect }, &mut cx);
        let jump_in = jumps.ships[&11].jump_in.particle.expect("the jump in's");
        jumps.play(JumpFx::StopTunnel { ship: 11 }, &mut cx);
        assert!(dead(&cx, tunnel) && !dead(&cx, out) && !dead(&cx, jump_in));
        // An empty done effect is none.
        jumps.play(
            JumpFx::Done {
                ship: 11,
                effect: 0,
            },
            &mut cx,
        );
        assert_eq!(jumps.ships[&11].done, None);
        jumps.play(JumpFx::Done { ship: 11, effect }, &mut cx);
        let done = jumps.ships[&11].done.and_then(|d| d.1.particle);
        let done = done.expect("the done effect's");
        let p = cx.effects.particles.get(done).expect("in the set");
        assert_ne!(p.base.type_id, JUMP_TYPE, "of the standard factory");

        // A jump under way is kept, one that is gone ends.
        jumps.keep(|id| id == 11, &mut cx);
        assert_eq!(jumps.ships.len(), 1);
        jumps.keep(|_| false, &mut cx);
        assert!(jumps.ships.is_empty());
        assert!([out, jump_in, done].iter().all(|&id| dead(&cx, id)));
    }
}
