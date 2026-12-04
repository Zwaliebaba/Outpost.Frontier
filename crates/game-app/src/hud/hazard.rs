//! The HUD's hazard warning (`FHudHazardWarning`, `UpdateHudHazardWarning`,
//! `G_bHudRadiationZoneWarning`; `hud_targetable_objects.cpp`), which the
//! HUD camera's update runs each frame after the visit scan: a mine the
//! ship's scanner sees within 2000 m is announced once, and every two
//! seconds the zones about the ship are sampled, each newly entered hazard
//! announced and the radiation alert's flag set.

use game_sim::data::zone::query::Sphere;
use game_sim::equip::types;
use game_sim::object::{ObjHandle, World};

/// `QueueHazardVoiceLine(CreateID(name))`: `NnVoiceEnqueue(id, 0)`.
fn queue(voices: &mut Vec<(u32, bool)>, name: &[u8]) {
    voices.push((neuron_core::id::create_id(name), false));
}

/// The zone flags the sample announces, in the reference's order (the
/// first newly entered one wins), with their two lines. Radiation's is
/// said only with the ship outside an atmosphere.
const ANNOUNCED: [(u32, &[u8], &[u8]); 5] = [
    (0x4_0000, b"danger", b"radiation_damage_detected"),
    (0x1000, b"danger", b"mines_detected"),
    (0x4000, b"danger", b"volatile_gases_detected"),
    (0x10_0000, b"warning", b"sensor_efficiency_reduced"),
    (0x8_0000, b"warning", b"increased_drag_detected"),
];

/// `FHudHazardWarning` (`{0, 0, 2.0f}`) and `G_bHudRadiationZoneWarning`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HazardWarning {
    /// `MineId`: the mine last announced, 0 for none in range.
    pub mine_id: u32,
    /// `ZoneFlags`: the last sample's zone mask.
    pub zone_flags: u32,
    /// `Timer`: seconds since the last sample.
    pub timer: f32,
    /// `G_bHudRadiationZoneWarning` (`IsHudRadiationZoneWarningOn`).
    pub radiation: bool,
}

impl Default for HazardWarning {
    fn default() -> Self {
        Self {
            mine_id: 0,
            zone_flags: 0,
            timer: 2.0,
            radiation: false,
        }
    }
}

impl HazardWarning {
    /// `FHudHazardWarning::Update(dt)` for the player's ship (`None` when
    /// the client has none, or the object is done: `Slot158`); the voice
    /// lines go to `voices`.
    pub fn update(
        &mut self,
        dt: f32,
        world: &World,
        ship: Option<ObjHandle>,
        voices: &mut Vec<(u32, bool)>,
    ) {
        // No player, or one at zero relative health: reset.
        let Some((h, o)) = ship.and_then(|h| Some((h, world.get(h)?))) else {
            *self = Self::default();
            return;
        };
        #[allow(clippy::float_cmp)]
        if o.simple.relative_health() == 0.0 {
            *self = Self::default();
            return;
        }
        let me = o.engine.position;
        // The scanner's mines (type 0x800) within 2000 m; the first new one
        // is announced.
        let mut mine_in_range = false;
        let has_scanner = o
            .as_equipped()
            .is_some_and(|e| e.equipment.first(types::SCANNER).is_some());
        if has_scanner {
            for c in world.scan_list(h) {
                let Some(m) = world.get(c) else {
                    continue;
                };
                if m.simple.type_bits != 0x800 {
                    continue;
                }
                let p = m.engine.position;
                let dx = f64::from(p.x - me.x);
                let dy = f64::from(p.y - me.y);
                let dz = f64::from(p.z - me.z);
                if dz * dz + dy * dy + dx * dx >= 4_000_000.0 {
                    continue;
                }
                mine_in_range = true;
                if self.mine_id != m.simple.id {
                    self.mine_id = m.simple.id;
                    queue(voices, b"anomaly_detected");
                }
            }
        }
        if !mine_in_range {
            self.mine_id = 0;
        }
        // Nothing more on a trade lane (no reset either).
        if world.is_using_tradelane(h) {
            return;
        }
        // The zones every two seconds: the timer keeps the rounded sum, the
        // test reads the unrounded one.
        let elapsed = f64::from(dt) + f64::from(self.timer);
        #[allow(clippy::cast_possible_truncation)]
        {
            self.timer = elapsed as f32;
        }
        if elapsed.is_nan() || elapsed < 2.0 {
            return;
        }
        let flags = world.data().universe.sphere_properties(
            o.physical.system,
            &Sphere {
                center: me,
                radius: 25.0,
            },
        );
        if flags != self.zone_flags {
            // `CShip::AtmosphereSolar`: none for a ship outside one.
            let hull_ok = o.as_ship().is_some_and(|s| s.atmosphere_solar.is_none());
            let radiation = flags & 0x4_0000 != 0;
            if radiation {
                if hull_ok {
                    self.radiation = true;
                }
            } else {
                self.radiation = false;
            }
            if let Some(&(flag, first, second)) = ANNOUNCED
                .iter()
                .find(|(flag, ..)| flags & flag != 0 && self.zone_flags & flag == 0)
                && (flag != 0x4_0000 || hull_ok)
            {
                queue(voices, first);
                queue(voices, second);
            }
        }
        self.zone_flags = flags;
        self.timer = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_warning_samples_at_once() {
        let w = HazardWarning::default();
        assert_eq!((w.mine_id, w.zone_flags, w.timer), (0, 0, 2.0));
        assert!(!w.radiation);
    }

    /// The first newly entered hazard wins, in the reference's order.
    #[test]
    fn the_announcements_are_in_order() {
        let flags: Vec<u32> = ANNOUNCED.iter().map(|a| a.0).collect();
        assert_eq!(flags, [0x4_0000, 0x1000, 0x4000, 0x10_0000, 0x8_0000]);
    }
}
