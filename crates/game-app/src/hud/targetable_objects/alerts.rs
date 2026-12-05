//! `HudTargetableObjects`' alerts (`hud_targetable_objects.cpp`):
//! `UpdateMissileAlert`, `UpdateTrailAlert`, the radiation alert's blink
//! in `Render` and `UpdateLagAlert`, each a blink timer over the capped
//! frame time that shows or hides its icon.
//!
//! What the port does not feed yet (D2007): the behaviour manager's
//! closest trailing ship (the trail alert
//! never shows), the hazard warning's radiation zone (the radiation alert
//! never shows) and the multiplayer ping (single player updates no lag
//! alert).

#![allow(clippy::neg_cmp_op_on_partial_ord)]

use super::draw::{e, r};

/// The missile alert's first and shortest period.
const MISSILE_PERIOD: f32 = 0.1;
/// The trail alert's period and range.
const TRAIL_PERIOD: f32 = 0.5;
const TRAIL_RANGE: f32 = 500.0;
/// The radiation alert's period.
const RADIATION_PERIOD: f32 = 0.7;
/// The lag alert's period.
const LAG_PERIOD: f32 = 1.0;
/// `ui_incoming_missile`, rung on a flip with a missile there.
pub const MISSILE_SOUND: u32 = 0x19;
/// The nearest missile's start (`1e12`).
const MISSILE_FAR: f32 = 1.0e12;

/// `NotBelow`: only an ordered "below" stops.
fn not_below(value: f64, limit: f32) -> bool {
    !(value < e(limit))
}

/// The alerts' timers and phases.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Alerts {
    pub missile_blink_timer: f32,
    pub missile_blink_period: f32,
    pub missile_blink_on: bool,
    /// `bMissileWarned`: a missile was there at the last update.
    pub missile_warned: bool,
    pub trail_blink_timer: f32,
    pub trail_blink_period: f32,
    pub trail_blink_on: bool,
    pub radiation_blink_timer: f32,
    pub radiation_blink_on: bool,
    pub lag_timer: f32,
    pub lag_blink_on: bool,
}

impl Default for Alerts {
    /// The constructor's.
    fn default() -> Self {
        Self {
            missile_blink_timer: 0.1,
            missile_blink_period: 0.1,
            missile_blink_on: true,
            missile_warned: false,
            trail_blink_timer: 0.5,
            trail_blink_period: 0.5,
            trail_blink_on: true,
            radiation_blink_timer: 0.7,
            radiation_blink_on: true,
            lag_timer: 1.0,
            lag_blink_on: false,
        }
    }
}

/// What a missile alert update did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MissileUpdate {
    /// The icon's hidden flag, when the timer reached its period.
    pub hidden: Option<bool>,
    /// UI sound 0x19 rang.
    pub sound: bool,
    /// The first missile since the alert went dark: its voice line,
    /// "incoming_torpedo" for a torpedo (`Some(true)`), else
    /// "incoming_missile".
    pub warned: Option<bool>,
}

impl Alerts {
    /// `UpdateMissileAlert` over the squared distances of the scanned
    /// missiles targeting the player, in scan order: below its period's
    /// first 0.1 nothing; at or past the period the phase flips and the
    /// timer restarts. The nearest missile (ordered <, from 1e12) shows the
    /// icon while the phase is off; the first one since the alert went
    /// dark warns. Without one the period drops to 0.1; with one a flip
    /// rings the sound and the period becomes `sqrt(nearest) / 1000`, at
    /// least 0.1.
    pub fn update_missile(&mut self, frame_time: f64, missiles: &[(f64, bool)]) -> MissileUpdate {
        let mut out = MissileUpdate::default();
        let timer = frame_time + e(self.missile_blink_timer);
        self.missile_blink_timer = r(timer);
        if !not_below(timer, MISSILE_PERIOD) {
            return out;
        }
        let mut toggled = false;
        if !(timer < e(self.missile_blink_period)) {
            self.missile_blink_on = !self.missile_blink_on;
            self.missile_blink_timer = 0.0;
            toggled = true;
        }
        let mut nearest = MISSILE_FAR;
        let mut any = false;
        for &(distance_sq, torpedo) in missiles {
            if !(distance_sq < e(nearest)) {
                continue;
            }
            nearest = r(distance_sq);
            any = true;
            if self.missile_warned {
                continue;
            }
            self.missile_warned = true;
            out.warned = Some(torpedo);
        }
        out.hidden = Some(!(any && !self.missile_blink_on));
        self.missile_warned = any;
        if !any {
            self.missile_blink_period = MISSILE_PERIOD;
            return out;
        }
        out.sound = toggled;
        let period = e(nearest).sqrt() * 0.001;
        self.missile_blink_period = r(period);
        if period < e(MISSILE_PERIOD) {
            self.missile_blink_period = MISSILE_PERIOD;
        }
        out
    }

    /// `UpdateTrailAlert` with the player's ship's closest trailing ship
    /// (`None` without a ship or a behaviour manager), asked only once the
    /// timer is due: below 0.5 nothing; at or past the period the timer
    /// restarts, the period is 0.5 and the phase flips. The icon shows
    /// while a ship trails nearer than 500 and the phase is off.
    pub fn update_trail(
        &mut self,
        frame_time: f64,
        closest_trailing: impl FnOnce() -> Option<f32>,
    ) -> Option<bool> {
        let timer = frame_time + e(self.trail_blink_timer);
        self.trail_blink_timer = r(timer);
        if !not_below(timer, TRAIL_PERIOD) {
            return None;
        }
        if !(timer < e(self.trail_blink_period)) {
            self.trail_blink_timer = 0.0;
            self.trail_blink_period = TRAIL_PERIOD;
            self.trail_blink_on = !self.trail_blink_on;
        }
        let shown = closest_trailing().is_some_and(|d| d < TRAIL_RANGE) && !self.trail_blink_on;
        Some(!shown)
    }

    /// `Render`'s radiation alert: every 0.7 s the phase flips, the icon
    /// shown while the zone warning is on and the phase is off.
    pub fn update_radiation(&mut self, frame_time: f64, warning: bool) -> Option<bool> {
        let timer = frame_time + e(self.radiation_blink_timer);
        self.radiation_blink_timer = r(timer);
        if !not_below(timer, RADIATION_PERIOD) {
            return None;
        }
        self.radiation_blink_timer = r(timer - e(RADIATION_PERIOD));
        self.radiation_blink_on = !self.radiation_blink_on;
        Some(!(warning && !self.radiation_blink_on))
    }

    /// `UpdateLagAlert` with the ping in milliseconds (`None` in single
    /// player, which updates nothing): once a second, lit above 600 ms,
    /// above 1200 ms red and blinking, otherwise amber and steady. The
    /// icon's colour (true for red) and hidden flag.
    pub fn update_lag(&mut self, frame_time: f64, ping: Option<u32>) -> Option<(bool, bool)> {
        let ping = ping?;
        let timer = frame_time + e(self.lag_timer);
        self.lag_timer = r(timer);
        if !not_below(timer, LAG_PERIOD) {
            return None;
        }
        self.lag_timer = r(timer - 1.0);
        let slow = ping > 0x258;
        let red = ping > 0x4b0;
        if red {
            self.lag_blink_on = !self.lag_blink_on;
        } else {
            self.lag_blink_on = false;
        }
        Some((red, !(slow && !self.lag_blink_on)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_missile_alert_blinks_faster_as_the_missile_closes() {
        let mut a = Alerts::default();
        // Below its period nothing happens.
        let mut a2 = a;
        a2.missile_blink_timer = 0.0;
        assert_eq!(
            a2.update_missile(0.05, &[(1.0e6, false)]),
            MissileUpdate::default()
        );
        // At the period the phase flips (on -> off): a missile 2000 away
        // shows, warns, rings and sets the period to 2 s.
        let u = a.update_missile(0.05, &[(4.0e6, false)]);
        assert_eq!(
            u,
            MissileUpdate {
                hidden: Some(false),
                sound: true,
                warned: Some(false)
            }
        );
        assert!(!a.missile_blink_on);
        assert_eq!(a.missile_blink_timer, 0.0);
        assert_eq!(a.missile_blink_period, 2.0);
        // Before the period: the icon keeps its state, no new warning.
        let u = a.update_missile(0.5, &[(4.0e6, false)]);
        assert_eq!(u.hidden, Some(false));
        assert!(!u.sound && u.warned.is_none());
        // Past it the phase flips back on: hidden.
        let u = a.update_missile(1.6, &[(4.0e6, false)]);
        assert_eq!(u.hidden, Some(true));
        assert!(u.sound);
        // Close in: the period floors at 0.1.
        a.update_missile(2.5, &[(25.0, false)]);
        assert_eq!(a.missile_blink_period, 0.1);
        // Gone: hidden, the period back to 0.1, the latch dropped.
        let u = a.update_missile(0.2, &[]);
        assert_eq!(u.hidden, Some(true));
        assert!(!a.missile_warned);
        assert_eq!(a.missile_blink_period, 0.1);
        // The next missile warns again; a torpedo by its own line, the
        // nearer of two deciding nothing (the first found warns).
        let u = a.update_missile(0.2, &[(9.0e6, true), (1.0e6, false)]);
        assert_eq!(u.warned, Some(true));
    }

    #[test]
    fn the_trail_alert_shows_on_the_off_phase_of_a_near_trailer() {
        let mut a = Alerts::default();
        assert_eq!(a.update_trail(0.1, || Some(100.0)), Some(false));
        assert!(!a.trail_blink_on);
        assert_eq!(a.trail_blink_timer, 0.0);
        // Not yet due: the trailing ship is not asked.
        assert_eq!(a.update_trail(0.1, || unreachable!("asked early")), None);
        assert_eq!(a.update_trail(0.5, || Some(100.0)), Some(true));
        assert_eq!(a.update_trail(0.5, || Some(600.0)), Some(true));
        assert_eq!(a.update_trail(0.5, || None), Some(true));
    }

    #[test]
    fn the_radiation_alert_keeps_its_remainder() {
        let mut a = Alerts::default();
        assert_eq!(a.update_radiation(0.1, true), Some(false));
        assert!((a.radiation_blink_timer - 0.1).abs() < 1e-6);
        assert_eq!(a.update_radiation(0.1, true), None);
        assert_eq!(a.update_radiation(0.6, true), Some(true));
        assert_eq!(a.update_radiation(0.7, false), Some(true));
    }

    #[test]
    fn single_player_updates_no_lag_alert() {
        let mut a = Alerts::default();
        assert_eq!(a.update_lag(5.0, None), None);
        assert_eq!(a.lag_timer, 1.0);
        assert_eq!(a.update_lag(0.0, Some(700)), Some((false, false)));
        assert_eq!(a.update_lag(1.0, Some(1300)), Some((true, true)));
        assert_eq!(a.update_lag(1.0, Some(1300)), Some((true, false)));
        assert_eq!(a.update_lag(1.0, Some(100)), Some((false, true)));
    }
}
