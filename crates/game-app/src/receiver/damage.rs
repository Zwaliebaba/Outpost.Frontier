//! The client objects' damage slot (`Slot198`) as the receiver sees it: on
//! a remote server the list's entries are written to the client's own
//! object at once ([`write_entries`]; in single player the server wrote the
//! shared one). Then a damage list for a client object is queued for the
//! space frame, which runs the groups' part of the client's
//! `destroy_sub_objs(Damage, true)` and the separations' debris
//! ([`crate::destruction::Destruction::receive_damage`]). The rest of the
//! slot is not ported (D1429).

use game_sim::equip::Fate;
use game_sim::object::damage::DamageEntry;
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::records::DamageList;

use super::ClientReceiver;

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

impl ClientReceiver {
    /// `Slot198` of the object `object_id` names: its list is queued
    /// (`damage_messages`); nothing without the object.
    pub(super) fn queue_damage(&mut self, object_id: u32, damage: &DamageList) {
        if let Some((key, _)) = self.objects.find(object_id, 0) {
            self.damage_messages.push((key, damage.clone()));
        }
    }
}
