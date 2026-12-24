//! `RepairManager` and its two `PotionHelper`s (`SystemManager`+0x14A8,
//! `Common/common_repairmanager.cpp`): an AI ship uses the repair kits and
//! shield batteries of its hold when its hull or its shields are low.

use super::fp::{e, r};
use super::personality::Repair;
use super::world::{AiCommand, AiWorld, CargoItem};

/// `Archetype::AClassRepairKit`.
const CLASS_REPAIR_KIT: u32 = 0x1a;
/// `Archetype::AClassShieldBattery`.
const CLASS_SHIELD_BATTERY: u32 = 0x1b;
/// The hold is counted again once this time has passed.
const CHECK_PERIOD: f64 = 3.0;

/// `PotionHelper::State`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PotionState {
    /// 0: waits for the ratio to fall to the pilot's.
    #[default]
    Armed,
    /// 1: waits `pre_delay`, then uses one.
    Before,
    /// 2: waits `post_delay`, then is armed again.
    After,
}

/// `PotionHelper`: the use of one kind of item.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Potion {
    /// `State` (+0x04).
    pub state: PotionState,
    /// `EquipId` (+0x0C): the last stack of the kind the count saw.
    pub equipment: u16,
    /// `Count` (+0x10): the items at the last count.
    pub count: i32,
    /// `PreUseDelay` (+0x14).
    pub pre_delay: f32,
    /// `PostUseDelay` (+0x18).
    pub post_delay: f32,
    /// `UseAtRatio` (+0x1C).
    pub use_at: f32,
    /// `Timer` (+0x20).
    pub timer: f32,
}

impl Default for Potion {
    /// `PotionHelper::PotionHelper`, whose delays hold until the ship is
    /// first given a personality.
    fn default() -> Self {
        Self {
            state: PotionState::Armed,
            equipment: 0,
            count: 0,
            pre_delay: 2.0,
            post_delay: 5.0,
            use_at: 0.35,
            timer: 0.0,
        }
    }
}

impl Potion {
    /// `PotionHelper::Update(Dt, Object)` of an AI ship, whose ratio
    /// `ratio` answers: true when one item is to be used now. The delays
    /// are compared with the sum before its store to the timer.
    fn update(&mut self, dt: f32, ratio: impl FnOnce() -> f32) -> bool {
        let elapsed = e(dt) + e(self.timer);
        self.timer = r(elapsed);
        match self.state {
            PotionState::Armed => {
                if self.count > 0 && ratio() <= self.use_at {
                    self.timer = 0.0;
                    self.state = PotionState::Before;
                }
            }
            PotionState::Before => {
                if elapsed >= e(self.pre_delay) {
                    self.timer = 0.0;
                    self.state = PotionState::After;
                    return true;
                }
            }
            PotionState::After => {
                if elapsed >= e(self.post_delay) {
                    self.timer = 0.0;
                    self.state = PotionState::Armed;
                }
            }
        }
        false
    }
}

/// `RepairManager`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RepairManager {
    /// `Hull` (+0x08): the repair kits.
    pub hull: Potion,
    /// `Shield` (+0x2C): the shield batteries.
    pub shield: Potion,
    /// `CheckTimer` (+0x50).
    pub check_timer: f32,
}

impl RepairManager {
    /// The count of `InitSystemManager` and of every third second
    /// (`enumerate_cargo` with `RepairManager::enumerate`).
    pub fn count<W: AiWorld + ?Sized>(&mut self, world: &W, ship: W::Handle) {
        self.check_timer = 0.0;
        self.hull.count = 0;
        self.shield.count = 0;
        for CargoItem { id, class, count } in world.cargo_items(ship) {
            let potion = match class {
                CLASS_REPAIR_KIT => &mut self.hull,
                CLASS_SHIELD_BATTERY => &mut self.shield,
                _ => continue,
            };
            potion.equipment = id;
            potion.count = potion.count.wrapping_add(count.cast_signed());
        }
    }

    /// `RefreshRepairManagerFromPersonality`: the pilot's delays and
    /// ratios, or those of the leader who makes the ship tougher.
    pub fn refresh_from_personality(&mut self, p: &Repair) {
        self.hull.pre_delay = p.hull_pre_delay;
        self.hull.post_delay = p.hull_post_delay;
        self.hull.use_at = p.hull_at_damage_percent;
        self.shield.pre_delay = p.shield_pre_delay;
        self.shield.post_delay = p.shield_post_delay;
        self.shield.use_at = p.shield_at_damage_percent;
    }

    /// The repair part of `UpdateSystemManager`: the count, then the hull's
    /// and the shield's helper, each using one item at a time through
    /// `slot_58(EquipId, 1, -1)`. A player's ship uses none, and its timers
    /// stand.
    pub fn update<W: AiWorld + ?Sized>(
        &mut self,
        world: &mut W,
        ship: W::Handle,
        is_player: bool,
        dt: f32,
    ) {
        let check = e(dt) + e(self.check_timer);
        self.check_timer = r(check);
        if check > CHECK_PERIOD {
            self.count(&*world, ship);
        }
        if is_player {
            return;
        }
        if self.hull.update(dt, || hull_ratio(&*world, ship)) {
            use_one(world, ship, self.hull.equipment);
        }
        if self.shield.update(dt, || shield_ratio(&*world, ship)) {
            use_one(world, ship, self.shield.equipment);
        }
    }
}

fn use_one<W: AiWorld + ?Sized>(world: &mut W, ship: W::Handle, equipment: u16) {
    let count = 1;
    world.command(ship, AiCommand::UseItem { equipment, count });
}

/// `HullHelper::GetRatio`: `get_status(Health)`, which a negative ratio
/// leaves at 0; 1 when it fails.
fn hull_ratio<W: AiWorld + ?Sized>(world: &W, ship: W::Handle) -> f32 {
    world.inspect(ship).map_or(1.0, |v| {
        let ratio = r(e(v.hit_points.0) / e(v.hit_points.1));
        if ratio < 0.0 { 0.0 } else { ratio }
    })
}

/// `ShieldHelper::GetRatio`: `get_shield_status(Health, bActive)`. A ship
/// without a shield answers 0 in the reference, which then asks for a
/// battery in vain (`slot_58` is -5); here it doesn't ask.
fn shield_ratio<W: AiWorld + ?Sized>(world: &W, ship: W::Handle) -> f32 {
    match world.inspect(ship).and_then(|v| v.shield) {
        Some((now, max, _)) if max > 0.0 => r(e(now) / e(max)),
        Some(_) => 0.0,
        None => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hull's helper with the story pilots' values
    /// (`repair_fighter_both`): used 0.2 s after the ratio fell, armed
    /// again after 1.5 s, and never without an item.
    #[test]
    fn an_item_is_used_after_the_delay_and_the_next_after_the_pause() {
        let mut p = Potion {
            count: 2,
            pre_delay: 0.2,
            post_delay: 1.5,
            use_at: 0.2,
            ..Potion::default()
        };
        let dt = 0.125;
        assert!(!p.update(dt, || 0.21));
        assert_eq!(p.state, PotionState::Armed);
        // The ratio itself counts as fallen.
        assert!(!p.update(dt, || 0.2));
        assert_eq!((p.state, p.timer), (PotionState::Before, 0.0));
        assert!(!p.update(dt, || 1.0));
        assert!(p.update(dt, || 1.0), "0.25 s are over");
        assert_eq!((p.state, p.timer), (PotionState::After, 0.0));
        for _ in 0..11 {
            assert!(!p.update(dt, || 0.1));
            assert_eq!(p.state, PotionState::After);
        }
        assert!(!p.update(dt, || 0.1));
        assert_eq!(p.state, PotionState::Armed);
        p.count = 0;
        assert!(!p.update(dt, || 0.0));
        assert_eq!(p.state, PotionState::Armed);
    }
}
