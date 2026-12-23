//! The sound of a ship's thrusters, the afterburner (`CliThrusterSound`,
//! `menu_sound_arch.cpp`; `FClientShipGameobj` +0xf0): one looping sound
//! for all of a ship's thrusters, at the mean of their mounts and as loud
//! as they push.
//!
//! Seen from outside it is a positioned source with the ship's velocity;
//! the player's own ship in the cockpit camera has an interior sound
//! without a place. The reference has one source whose `Is3d` changes; the
//! port has two, of which only one plays: a change of the camera stops the
//! sound, and the next update starts the other.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use game_sim::equip::{EquipKind, types};
use game_sim::object::{ObjHandle, World};
use neuron_client::audio::client::SourceKey;
use neuron_core::math::{Vector, transform_xform};
use neuron_core::num::trunc_to_i32_via_i64;

use crate::fx_host::FxHost;
use crate::objects::{ClientObjectKind, ClientObjects, GameobjKey, ObjectView};

/// A ship's sound (`FThrusterSoundSource`).
#[derive(Debug, Default)]
struct ShipSound {
    /// The ship's handle at its last update.
    handle: Option<ObjHandle>,
    /// The positioned source, and the flat one of the cockpit.
    outside: Option<SourceKey>,
    inside: Option<SourceKey>,
    /// +0x44 turned round: the interior sound's turn.
    interior: bool,
    /// The archetypes acquired (+0x4c, +0x48).
    exterior_arch: Option<u32>,
    interior_arch: Option<u32>,
}

/// The ships' thruster sounds.
#[derive(Debug, Default)]
pub struct ThrusterSounds {
    ships: BTreeMap<GameobjKey, ShipSound>,
}

/// What the sounds work on.
pub struct ThrusterCx<'a> {
    /// The session's world.
    pub world: &'a World,
    /// The client's objects.
    pub objects: &'a ClientObjects,
    /// The client's sounds.
    pub fx: &'a mut dyn FxHost,
    /// `GetPlayerCharacterId`.
    pub player_id: u32,
    /// `GetPlayerConnectionId`.
    pub connection: u32,
    /// `IsFirstPersonCameraCurrent`.
    pub first_person: bool,
}

/// What a ship's thrusters do together.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Push {
    /// The mean of their connection positions.
    at: [f32; 3],
    /// The sum of their forces.
    force: f32,
}

/// The functioning thrusters that pushed in the last physics step; `None`
/// when none did or their forces' sum isn't above 0.
fn push(world: &World, h: ObjHandle) -> Option<Push> {
    let equipped = world.get(h)?.equipped.as_deref()?;
    let mut sum = [0.0_f32; 3];
    let mut force = 0.0_f32;
    let mut count = 0_u32;
    for e in equipped.equipment.iter() {
        let EquipKind::Thruster(t) = &e.kind else {
            continue;
        };
        if !e.is_functioning(false) || !t.could_thrust {
            continue;
        }
        // `GetConnectionPosition`.
        let at = e
            .mount
            .as_ref()
            .and_then(|m| Some((m.position, world.instance_transform(m.instance?)?)))
            .map_or(Vector::ZERO, |(p, frame)| transform_xform(&frame, p));
        count += 1;
        for (s, c) in sum.iter_mut().zip(at.to_words()) {
            *s += c;
        }
        force += t.max_force;
    }
    // The reference's test stops the sound for a NaN sum too.
    if count == 0 || force <= 0.0 || force.is_nan() {
        return None;
    }
    let inv = 1.0 / f64::from(count);
    #[allow(clippy::cast_possible_truncation)]
    let at = sum.map(|c| (f64::from(c) * inv) as f32);
    Some(Push { at, force })
}

/// The sound's attenuation in decibels: 20 % of the volume at
/// `MIN_VOLUME_FORCE` and below, all of it at `MAX_VOLUME_FORCE` and above.
fn attenuation(force: f32, min: f32, max: f32) -> f32 {
    let level = if force < min {
        0.0
    } else if force > max {
        1.0
    } else {
        (f64::from(force) - f64::from(min)) / (f64::from(max) - f64::from(min))
    };
    #[allow(clippy::cast_possible_truncation)]
    let db = ((level * 0.8 + 0.2).log10() * 10.0) as f32;
    db
}

impl ShipSound {
    /// `CreateClientThrusterSound`: the exterior archetype acquired, and
    /// the interior one of a ship of this client's.
    fn new(cx: &mut ThrusterCx<'_>, h: ObjHandle) -> Self {
        let k = &cx.world.data().constants.thruster;
        let (interior, exterior) = (k.interior_sound_name.0, k.exterior_sound_name.0);
        let own = cx
            .world
            .get(h)
            .is_some_and(|o| o.simple.owner_player == cx.connection);
        let mut sound = Self {
            exterior_arch: cx.fx.preload(exterior).then_some(exterior),
            interior_arch: (own && cx.fx.preload(interior)).then_some(interior),
            outside: cx.fx.create_source_3d(),
            inside: None,
            ..Self::default()
        };
        if own {
            sound.inside = cx.fx.create_source_2d();
        }
        #[allow(clippy::cast_precision_loss)]
        let angle = |a: f32| trunc_to_i32_via_i64(f64::from(a)) as f32;
        if let Some(s) = sound.outside {
            cx.fx.set_cone(
                s,
                angle(k.inside_cone_angle),
                angle(k.outside_cone_angle),
                k.outside_cone_attenuation,
            );
        }
        for s in [sound.outside, sound.inside].into_iter().flatten() {
            cx.fx.set_looping(s, true);
        }
        sound
    }

    /// The archetype to start: the other one where the wanted one is not
    /// known.
    fn arch(&self) -> Option<u32> {
        if self.interior {
            self.interior_arch.or(self.exterior_arch)
        } else {
            self.exterior_arch.or(self.interior_arch)
        }
    }

    /// The source whose turn it is.
    fn source(&self) -> Option<SourceKey> {
        if self.interior {
            self.inside
        } else {
            self.outside
        }
    }

    /// `Stop`.
    fn stop(&self, fx: &mut dyn FxHost) {
        if let Some(s) = self.source()
            && fx.is_active(s)
        {
            fx.stop(s);
        }
    }

    /// The gameobj's end: `Stop`, `Release`.
    fn end(self, fx: &mut dyn FxHost) {
        self.stop(fx);
        for s in [self.outside, self.inside].into_iter().flatten() {
            fx.release(s);
        }
        for arch in [self.exterior_arch, self.interior_arch]
            .into_iter()
            .flatten()
        {
            fx.release_arch(arch);
        }
    }

    /// `TickClientThrusterSound`.
    fn tick(&mut self, cx: &mut ThrusterCx<'_>, h: ObjHandle) {
        let (Some(arch), Some(source)) = (self.arch(), self.source()) else {
            return;
        };
        let Some(push) = push(cx.world, h) else {
            self.stop(cx.fx);
            return;
        };
        if let Some(s) = self.outside {
            cx.fx.set_world_position(s, push.at);
        }
        if !cx.fx.is_active(source) {
            cx.fx.start(source, arch, 0);
        }
        let k = &cx.world.data().constants.thruster;
        let db = attenuation(push.force, k.min_volume_force, k.max_volume_force);
        // The reference's one source keeps its attenuation over a change of
        // the camera; the next update writes it again before a mix.
        cx.fx.set_attenuation(source, db);
        let player = cx.world.get(h).is_some_and(|o| o.simple.id == cx.player_id);
        let interior = player && cx.first_person && self.inside.is_some();
        if interior != self.interior {
            self.stop(cx.fx);
            self.interior = interior;
        }
    }
}

impl ThrusterSounds {
    /// Each ship's part of the frame (`FClientShipGameobj::update`): the
    /// sound is made the first time the ship has a thruster, and goes with
    /// the ship. A ship marked done keeps it as it is.
    pub fn update(&mut self, cx: &mut ThrusterCx<'_>) {
        let ships: Vec<_> = cx
            .objects
            .update_order()
            .into_iter()
            .filter_map(|key| Some((key, cx.objects.get(key)?)))
            .filter(|(_, o)| o.kind == ClientObjectKind::Ship)
            .map(|(key, o)| (key, o.handle))
            .collect();
        let gone: Vec<_> = self
            .ships
            .keys()
            .filter(|&key| !ships.iter().any(|s| s.0 == *key))
            .copied()
            .collect();
        for key in gone {
            if let Some(sound) = self.ships.remove(&key) {
                sound.end(cx.fx);
            }
        }
        for (key, handle) in ships {
            let Some(h) = handle.filter(|_| !cx.objects.is_done(key)) else {
                continue;
            };
            let sound = match self.ships.entry(key) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => {
                    // `FindFirst`.
                    let equipped = cx.world.get(h).and_then(|o| o.equipped.as_deref());
                    if equipped.is_none_or(|eq| eq.equipment.first(types::THRUSTER).is_none()) {
                        continue;
                    }
                    e.insert(ShipSound::new(cx, h))
                }
            };
            sound.handle = Some(h);
            sound.tick(cx, h);
        }
    }

    /// The ships' velocities and the direction of the sound's cone, straight
    /// behind the ship (the third column of its orientation), which the
    /// mixer asks the source for in its own tick (`GetVelocity`,
    /// `GetConeOrientation`), after the frame's physics.
    pub fn follow(&self, world: &World, fx: &mut dyn FxHost) {
        for sound in self.ships.values() {
            if let (Some(s), Some(h)) = (sound.outside, sound.handle)
                && fx.is_active(s)
                && let Some(o) = world.get(h)
            {
                fx.set_velocity(s, world.velocity(h).to_words());
                fx.set_cone_direction(s, o.engine.orientation.m.map(|row| row[2]));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference's ramp with its constants, 5000 to 20000.
    #[test]
    fn the_sound_is_as_loud_as_the_thrusters_push() {
        let db = |force| attenuation(force, 5000.0, 20000.0);
        let floor = (0.2_f64.log10() * 10.0) as f32;
        assert_eq!(db(100.0), floor);
        assert_eq!(db(5000.0), floor);
        assert_eq!(db(12500.0), (0.6_f64.log10() * 10.0) as f32);
        assert_eq!(db(20000.0), 0.0);
        assert_eq!(db(72000.0), 0.0);
    }
}
