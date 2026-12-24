//! A ship inside a planet's or a sun's atmosphere
//! (`FClientShipGameobj::update`, `client_gameobj.cpp:3135-3188`): the
//! `atmosphere_burn` effect on its root while it is there and collides, and
//! for the player's ship the voice lines as it enters.
//!
//! The reference also ends the effect for a ship that lands (+0x18c bit 3);
//! a landing switches the ship's collisions off, which ends it here.

use std::collections::BTreeMap;

use game_sim::object::{ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::Transform;

use crate::effect_arch::EffectArchDb;
use crate::effect_spawn::{Companion, Placement, SpawnOptions, create_one_shot};
use crate::fx_host::FxHost;
use crate::objects::{ClientObjectKind, ClientObjects, GameobjKey};
use crate::space_effects::{ObjectEffects, SpaceEffects};

const BURN: &[u8] = b"atmosphere_burn";

/// The lines of the player's ship in a sun (type bit 2) and in a planet
/// (type bit 1).
const IN_SUN: [&[u8]; 2] = [b"danger", b"entering_sun_corona"];
const IN_PLANET: [&[u8]; 2] = [b"danger", b"entering_atmosphere"];

/// The ships' burns (`FClientShipGameobj` +0xf4).
#[derive(Debug, Default)]
pub struct AtmosphereBurns {
    burns: BTreeMap<GameobjKey, Companion>,
}

/// What the burns work on.
pub struct BurnCx<'a> {
    /// The session's world.
    pub world: &'a mut World,
    /// The client's objects.
    pub objects: &'a ClientObjects,
    /// The space state's effects.
    pub effects: &'a mut SpaceEffects,
    /// The effect archetypes.
    pub db: &'a EffectArchDb,
    /// The engine's particle system and sounds.
    pub fx: &'a mut dyn FxHost,
    /// The `[EFFECTS]` and `PARTICLES` options.
    pub options: SpawnOptions,
}

/// The lines for a ship that entered the solar with `type_bits`.
fn lines(type_bits: u32) -> &'static [&'static [u8]] {
    if type_bits & 4 != 0 {
        &IN_SUN
    } else if type_bits & 2 != 0 {
        &IN_PLANET
    } else {
        &[]
    }
}

impl AtmosphereBurns {
    /// How many ships burn.
    #[must_use]
    pub fn burning(&self) -> usize {
        self.burns.len()
    }

    /// Each ship's part of the frame; the lines the player's ship `player`
    /// asks for go to `voices`.
    pub fn update(
        &mut self,
        player: Option<ObjHandle>,
        voices: &mut Vec<(u32, bool)>,
        cx: &mut BurnCx<'_>,
    ) {
        let ships: Vec<_> = cx
            .objects
            .bucket(ClientObjectKind::Ship)
            .filter_map(|(key, o)| Some((key, o.handle?)))
            .collect();
        self.burns.retain(|key, burn| {
            let there = ships.iter().any(|s| s.0 == *key);
            if !there {
                burn.clear(cx.effects, cx.fx);
            }
            there
        });
        for (key, h) in ships {
            let inside = cx.world.refresh_atmosphere(h);
            let mut burn = self.burns.remove(&key).unwrap_or_default();
            if burn.alive(cx.effects, &*cx.fx) {
                if inside.is_none() {
                    let host = ObjectEffects {
                        objects: cx.objects,
                        view: &*cx.world,
                        lod: None,
                        fields: None,
                    };
                    let fx = &mut *cx.fx;
                    cx.effects.with_object_list(key.watch(), |effects, list| {
                        list.remove(&mut burn, effects, &host, fx)
                    });
                }
            } else if let Some(solar) = inside {
                burn.clear(cx.effects, cx.fx);
                if let Some(made) = ignite(key, h, cx) {
                    burn = made;
                }
                if player == Some(h) {
                    let bits = cx.world.get(solar).map_or(0, |o| o.simple.type_bits);
                    voices.extend(lines(bits).iter().map(|l| (create_id(l), false)));
                }
            }
            if burn != Companion::default() {
                self.burns.insert(key, burn);
            }
        }
    }
}

/// The burn started on the ship's own instance, in its effect list.
fn ignite(key: GameobjKey, h: ObjHandle, cx: &mut BurnCx<'_>) -> Option<Companion> {
    let arch = cx.db.find(create_id(BURN))?;
    let instance = cx.world.get(h)?.engine.instance;
    let engine_index = instance.map_or(-1, |i| i32::try_from(i.index()).unwrap_or(-1));
    let host = ObjectEffects {
        objects: cx.objects,
        view: &*cx.world,
        lod: None,
        fields: None,
    };
    let (db, options, fx) = (cx.db, cx.options, &mut *cx.fx);
    let watch = key.watch();
    cx.effects
        .with_object_list(watch, |effects, list| {
            create_one_shot(
                effects,
                db,
                arch,
                Placement::Attached {
                    owner: Some(watch),
                    engine_index,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A sun's bit wins over a planet's; a solar with neither has no line.
    #[test]
    fn a_sun_and_a_planet_have_their_lines() {
        assert_eq!(lines(4 | 2), IN_SUN);
        assert_eq!(lines(2), IN_PLANET);
        assert!(lines(1).is_empty());
    }
}
