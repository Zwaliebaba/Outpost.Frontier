//! `HudSampleShieldHitPoints` (`hud_status_core.cpp`): an equipped
//! object's shields summed above their offline floors, for the HUD's
//! gauges and the maneuver bar's trade-lane test.

use game_sim::equip::shield::ShieldStatus;
use game_sim::equip::{EquipKind, types};
use game_sim::object::Equipped;
use neuron_core::id::create_id;

/// `HudSampleShieldHitPoints(object)`: `(max, current)`. Each shield adds
/// its capacity above its offline floor (`trunc(threshold × cap)`, stored
/// back as a float), at least 0, to the maximum, and when it functions
/// its hit points above the floor, at least 0, to the current; each sum is
/// stored as a float. The object `Or07_02` has none (`G_ShieldlessShipId`).
#[must_use]
pub fn sample(id: u32, e: &Equipped) -> (f32, f32) {
    let (mut max, mut cur) = (0.0_f32, 0.0_f32);
    if id == create_id(b"Or07_02") {
        return (max, cur);
    }
    for slot in e.equipment.traverse(types::SHIELD, false) {
        let Some(item) = e.equipment.get(slot) else {
            continue;
        };
        let EquipKind::Shield(shield) = &item.kind else {
            continue;
        };
        let cap = item.max_hit_points();
        let floor = f64::from(neuron_core::num::trunc_to_i32(
            f64::from(shield.offline_threshold) * f64::from(cap),
        )) as f32;
        let spare = (f64::from(cap) - f64::from(floor)).max(0.0);
        max = (spare + f64::from(max)) as f32;
        let status = ShieldStatus {
            active: item.is_active(),
            disabled: false,
            destroyed: item.is_destroyed(),
            attached: false,
        };
        if shield.is_functioning(status) {
            let left = (f64::from(item.hit_points()) - f64::from(floor)).max(0.0);
            cur = (left + f64::from(cur)) as f32;
        }
    }
    (max, cur)
}
