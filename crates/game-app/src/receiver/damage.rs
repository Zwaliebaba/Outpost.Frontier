//! `FClientEquippedObj`'s damage slot (`Slot198`) as the receiver sees it:
//! in single player a damage list for a client object is queued for the
//! space frame, which runs the groups' part of the client's
//! `destroy_sub_objs(Damage, true)` and the separations' debris
//! ([`crate::destruction::Destruction::receive_damage`]). The rest of the
//! slot is not ported (D1429).

use game_sim::protocol::records::DamageList;

use super::ClientReceiver;

impl ClientReceiver {
    /// `Slot198` of the object `object_id` names: in single player its list
    /// is queued (`damage_messages`); nothing without the object or
    /// outside single player.
    pub(super) fn queue_damage(&mut self, object_id: u32, damage: &DamageList) {
        if !self.single_player {
            return;
        }
        if let Some((key, _)) = self.objects.find(object_id, 0) {
            self.damage_messages.push((key, damage.clone()));
        }
    }
}
