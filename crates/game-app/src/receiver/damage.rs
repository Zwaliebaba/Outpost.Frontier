//! The client objects' damage slot (`Slot198`) as the receiver sees it: on
//! a remote server the list's entries are written to the client's own
//! object at once ([`write_entries`]; in single player the server wrote the
//! shared one). Then a damage list for a client object is queued for the
//! space frame, which runs the groups' part of the client's
//! `destroy_sub_objs(Damage, true)` and the separations' debris
//! ([`crate::destruction::Destruction::receive_damage`]). The rest of the
//! slot is not ported (D1429). The player's ship's own part
//! (`FClientShipGameobj::Slot198`): a cruise disruptor ends its cruise, and
//! a hull below a fifth is warned of. A ship's slot ends in the note the
//! battle music starts on ([`ClientReceiver::note_damage`]).

use game_sim::equip::{EquipKind, Fate, types};
use game_sim::object::damage::DamageEntry;
use game_sim::object::{Command, ObjHandle, ObjectKind, World};
use game_sim::protocol::records::{DamageEntry as PacketEntry, DamageList};
use neuron_core::id::create_id;
use neuron_core::id::sub_object::{is_arch_group_id, is_equip_id};

use super::ClientReceiver;
use crate::hud::contact_list::source::attitude_class;

/// The cause of a shield battery's list (`Damage.Cause == 0x13`).
const CAUSE_SHIELD_BATTERY: u32 = 0x13;

/// The entries of a remote server's list
/// ([`World::client_apply_damage_entries`]).
pub(super) fn write_entries(world: &mut World, h: ObjHandle, damage: &DamageList) {
    world.client_apply_damage_entries(h, &entries(damage), damage.cause == CAUSE_SHIELD_BATTERY);
}

/// The packet's entries as the simulation reads them.
pub(crate) fn entries(damage: &DamageList) -> Vec<DamageEntry> {
    damage
        .entries
        .iter()
        .map(|e| DamageEntry {
            sub_obj_id: e.sub_obj_id,
            hit_pts: e.hit_points,
            fate: Fate::from_value(i32::from(e.fate)),
        })
        .collect()
}

/// The cause of a cruise disruptor's list.
pub(super) const CAUSE_CRUISE_DISRUPTOR: u32 = 6;

/// `G_ShipVoiceHullBreachId`'s line.
const HULL_BREACH_LINE: &[u8] = b"hull_breach_imminent";

/// The relative health under which the hull is warned of.
const HULL_WARNING_HEALTH: f32 = 0.2;

/// The cause of the list that ends an item at the end of its time (a
/// decayed cargo).
const CAUSE_EXPIRED: u32 = 0x14;

/// The collision groups an engine hangs on (bits of their type).
const ENGINE_GROUPS: u32 = 0x3f00;

/// The relative health under which such a group is warned of.
const ENGINE_CRITICAL_HEALTH: f64 = 0.05;

/// The lines `FClientShipGameobj::notify` (`client_gameobj.cpp:2645-2685`)
/// speaks for the list's entries on the player's ship: an item that
/// expired (`CEqObj::destroy_sub_objs`'s events 3 and 4) and an engine's
/// group nearly gone (`CArchGroup::SetHitPoints`' event 9).
pub(super) fn notices(world: &World, ship: ObjHandle, damage: &DamageList) -> Vec<&'static [u8]> {
    let Some(eq) = world.get(ship).and_then(|o| o.as_equipped()) else {
        return Vec::new();
    };
    let line = |entry: &PacketEntry| -> Option<&'static [u8]> {
        let id = entry.sub_obj_id;
        if is_equip_id(id) && entry.fate != 0 && damage.cause == CAUSE_EXPIRED {
            return Some(match eq.equipment.by_id(id)?.kind {
                EquipKind::Cargo(_) => b"cargo_expired",
                _ => b"weapon_expired",
            });
        }
        let group = eq.arch_groups.iter().find(|g| g.id == id)?;
        let critical = is_arch_group_id(id)
            && group.group_type & ENGINE_GROUPS != 0
            && group.hit_pts > 0.0
            && group.relative_health() < ENGINE_CRITICAL_HEALTH;
        critical.then_some(b"engine_critical")
    };
    damage.entries.iter().filter_map(line).collect()
}

/// `slot_50(false, true, own connection)` and the behaviour's
/// `update_current_behavior_cruise(false)`: the player's ship's cruise ends
/// at once and its behaviour does not take it up again. Whether it was
/// cruising, which a remote server is told of.
pub(super) fn stop_player_cruise(world: &mut World, ship: ObjHandle) -> bool {
    let engine = world
        .get(ship)
        .and_then(|o| o.as_equipped())
        .and_then(|e| e.equipment.first(types::ENGINE));
    let cruising =
        engine.is_some_and(|e| matches!(&e.kind, EquipKind::Engine(e) if e.cruise_active));
    if cruising {
        let stop = Command::EngageCruise {
            engage: false,
            instant: true,
        };
        let _ = world.command(ship, stop);
    }
    let _ = world.with_behavior_manager(ship, |m, w| {
        m.update_current_behavior_cruise(w, ship, false);
    });
    cruising
}

impl ClientReceiver {
    /// The hull's warning: spoken once while the ship is below
    /// [`HULL_WARNING_HEALTH`], not by the list that destroys it.
    pub(super) fn hull_warning(&mut self, world: &World, ship: ObjHandle, destroyed: bool) {
        let Some(health) = world.get(ship).map(|o| o.simple.relative_health()) else {
            return;
        };
        let low = health < f64::from(HULL_WARNING_HEALTH);
        let player = &mut self.player;
        if !low {
            player.hull_warned = None;
        } else if player.hull_warned != Some(ship) && !destroyed {
            player.hull_warned = Some(ship);
            let line = create_id(HULL_BREACH_LINE);
            player.nn_voice_requests.push((line, false));
        }
    }

    /// `StarSysNoteDamage(victim, damage)` (`star_sys.cpp:1197`), the end of
    /// a ship's damage slot: the battle music is called for when the
    /// player's ship is hit by an object hostile to it, or hits a ship
    /// hostile to it (`GetAttitudeClass` -1).
    pub(super) fn note_damage(&mut self, world: &World, victim: ObjHandle, inflictor: u32) {
        let id = self.player.character_id;
        let handle = |id| self.objects.find(id, 0).and_then(|(_, o)| o.handle);
        let Some(player) = handle(id) else {
            return;
        };
        let Some(o) = world.get(victim).filter(|o| o.kind == ObjectKind::Ship) else {
            return;
        };
        let hostile = |h| attitude_class(world, h, Some(player)) == -1;
        if (o.simple.id == id && handle(inflictor).is_some_and(hostile))
            || (inflictor == id && hostile(victim))
        {
            self.player.battle_noted = true;
        }
    }

    /// `Slot198` of the object `object_id` names: its list is queued
    /// (`damage_messages`); nothing without the object.
    pub(super) fn queue_damage(&mut self, object_id: u32, damage: &DamageList) {
        if let Some((key, _)) = self.objects.find(object_id, 0) {
            self.damage_messages.push((key, damage.clone()));
        }
    }
}
