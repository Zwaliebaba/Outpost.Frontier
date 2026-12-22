//! `FClientEquippedObj`'s damage slot (`Slot198`) as the receiver sees it:
//! in single player a damage list for a client object is queued for the
//! space frame, which runs the groups' part of the client's
//! `destroy_sub_objs(Damage, true)` and the separations' debris
//! ([`crate::destruction::Destruction::receive_damage`]). The rest of the
//! slot is not ported (D1429). The player's ship's own part
//! (`FClientShipGameobj::Slot198`): a cruise disruptor ends its cruise, and
//! a hull below a fifth is warned of.

use game_sim::equip::{EquipKind, types};
use game_sim::object::{Command, ObjHandle, World};
use game_sim::protocol::records::DamageList;
use neuron_core::id::create_id;

use super::ClientReceiver;

/// The cause of a cruise disruptor's list.
pub(super) const CAUSE_CRUISE_DISRUPTOR: u32 = 6;

/// `G_ShipVoiceHullBreachId`'s line.
const HULL_BREACH_LINE: &[u8] = b"hull_breach_imminent";

/// The relative health under which the hull is warned of.
const HULL_WARNING_HEALTH: f32 = 0.2;

/// `slot_50(false, true, own connection)` and the behaviour's
/// `update_current_behavior_cruise(false)`: the player's ship's cruise ends
/// at once and its behaviour does not take it up again.
pub(super) fn stop_player_cruise(world: &mut World, ship: ObjHandle) {
    let engine = world
        .get(ship)
        .and_then(|o| o.as_equipped())
        .and_then(|e| e.equipment.first(types::ENGINE));
    if engine.is_some_and(|e| matches!(&e.kind, EquipKind::Engine(e) if e.cruise_active)) {
        let stop = Command::EngageCruise {
            engage: false,
            instant: true,
        };
        let _ = world.command(ship, stop);
    }
    let _ = world.with_behavior_manager(ship, |m, w| {
        m.update_current_behavior_cruise(w, ship, false);
    });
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
