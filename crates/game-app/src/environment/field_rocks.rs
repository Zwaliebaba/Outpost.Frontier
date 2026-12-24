//! The client's records of the asteroid fields' rocks
//! (`FCliMedAsteroidGameobj`, `cli_asteroid_med.cpp`; work package P5.8,
//! PT97): the common field's cube events, which `CliAsteroidUpdate` applies
//! each frame before the field's dynamic asteroids.
//!
//! - A rock of a cube that filled ([`Marker::cube_active`]) becomes a
//!   client object of bucket 8 on the world's rock, so that the frame's
//!   collision pass finds it ([`crate::space_frame::process_collisions`])
//!   and it shows what hits it ([`crate::hit_effects`]).
//! - A rock of a cube that went far is done (`Slot15c(true)`): its record
//!   goes, with its effects and its explosion
//!   ([`crate::destruction::Destruction::vanish`]).
//!
//! A mine's explosion (`Slot1b0`) is
//! [`crate::destruction::Destruction::explode_field_rock`].

use std::collections::BTreeMap;

use game_sim::object::field::Marker;
use game_sim::object::{ObjHandle, World};
use neuron_core::diag::{self, DumpFlags};

use super::billboards::ClientAsteroidField;
use super::dynamic_asteroids::AsteroidOptions;
use crate::objects::{ClientObject, ClientObjectKind, ClientObjects, GameobjKey};

/// `CliAsteroid.cpp`, the warnings' file name.
pub(crate) const CLI_ASTEROID_CPP: &str = "Client\\Space\\CliAsteroid.cpp";

/// A field's cubes (`FCliAsteroid` +0x08, `FCliAsteroidCube`): the records
/// of each cube's rocks and the rocks themselves, by the cube's id and the
/// rock's id in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldRocks {
    cubes: BTreeMap<u32, BTreeMap<u32, (GameobjKey, ObjHandle)>>,
}

impl FieldRocks {
    /// The records, in the cubes' and the rocks' order.
    pub fn keys(&self) -> impl Iterator<Item = GameobjKey> + '_ {
        self.cubes.values().flat_map(|c| c.values().map(|r| r.0))
    }

    /// `CliAsteroidUpdate`'s events in list order, each to its cube
    /// (`FCliAsteroidCube::ApplyEvent`), then every cube without a rock
    /// left dropped. The records of the rocks that are done join `gone`,
    /// for the caller to end. So do those whose rock went while nobody read
    /// the events (`[OBJECTS]` off), which the reference, ending a record by
    /// its event alone, keeps (D994).
    pub fn apply(
        &mut self,
        events: &[Marker],
        world: &World,
        objects: &mut ClientObjects,
        gone: &mut Vec<GameobjKey>,
    ) {
        for rocks in self.cubes.values_mut() {
            rocks.retain(|_, (key, rock)| {
                let there = world.get(*rock).is_some();
                if !there {
                    gone.push(*key);
                }
                there
            });
        }
        for event in events {
            let rocks = self.cubes.entry(event.cube).or_default();
            if !event.cube_active {
                match rocks.remove(&event.asteroid_id) {
                    Some((key, _)) => gone.push(key),
                    None => warn(
                        0x739,
                        "asteroid cube told to delete asteroid that does not exist",
                    ),
                }
                continue;
            }
            if rocks.contains_key(&event.asteroid_id) {
                warn(
                    0x72d,
                    "asteroid cube told to create asteroid that already exists",
                );
                continue;
            }
            // `find(ObjId)`: the reference reads the object without a null
            // test; a rock the world did not make takes no record.
            let Some((handle, archetype)) = world
                .find_field_rock(event.object_id)
                .and_then(|h| Some((h, world.get(h)?.archetype)))
            else {
                continue;
            };
            let key = objects.register(
                ClientObject {
                    id: event.object_id,
                    kind: ClientObjectKind::Asteroid,
                    archetype,
                    handle: Some(handle),
                    remote_physics: false,
                },
                world,
            );
            rocks.insert(event.asteroid_id, (key, handle));
        }
        self.cubes.retain(|_, rocks| !rocks.is_empty());
    }
}

/// `CmnAsteroid::Update(GetClientObjDb(), dt)` before the fields' updates
/// (`StarSysUpdate`): outside single player, with `ASTEROIDS` on, the client
/// fills its common fields itself, about every ship it knows (PT242). With
/// the option off the rocks stay as they are.
pub fn fill(world: &mut World, system: u32, options: AsteroidOptions, dt: f32) {
    if world.config().remote_client() && options.asteroids {
        world.update_client_asteroid_fields(system, dt);
    }
}

/// The cube events of every client field, in the fields' order, with
/// `ASTEROIDS` and `[OBJECTS]` on. In single player a client field's
/// common field is the one the server's walk fills, on a remote server the
/// one [`fill`] does. The records to end
/// come back.
#[must_use]
pub fn update(
    fields: &mut [ClientAsteroidField],
    options: AsteroidOptions,
    system: u32,
    world: &World,
    objects: &mut ClientObjects,
) -> Vec<GameobjKey> {
    let mut gone = Vec::new();
    if !options.asteroids || !options.objects {
        return gone;
    }
    for field in fields {
        let events = world.asteroid_field_changes(system, field.zone);
        field.rocks.apply(&events, world, objects, &mut gone);
    }
    gone
}

/// `FDUMP`'s warning of `CliAsteroid.cpp`.
pub(crate) fn warn(line: u32, text: &str) {
    diag::dump(
        DumpFlags::WARNING,
        &format!("{CLI_ASTEROID_CPP}({line}) : *** WARNING: {text}\n"),
    );
}
