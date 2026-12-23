//! The engine's sounds (`FCliEngineEquipFx`'s emitters, `client_equip_fx.cpp`;
//! work package P5.6, D1433): the companion's nine cues on 3D sources posed
//! at the nozzles' average point on the host, the activation and cruise
//! state switches between them, and the per-frame rumble, character-loop
//! and cruise-loop pitch and attenuation.
//!
//! The reference's wrapper hears its engine's `EquipActivating`,
//! `EquipDeactivating` and `EngineCruiseStateChanged` events at once; here
//! the frame compares the engine's state with what it last saw (D1417):
//! the active flag's edges, and the cruise state read from the engine's
//! cruise flag and charge clock ([`cruise_state`]).

use game_sim::equip::flight::EngineState;
use neuron_client::audio::client::SourceKey;
use neuron_core::math::Transform;

use crate::cli_arch::EngineCompanion;
use crate::fx_host::FxHost;

/// The cues' slots, in the wrapper's order (`+0x38` to `+0x58`).
pub const RUMBLE: usize = 0;
pub const CHARACTER_START: usize = 1;
pub const CHARACTER_LOOP: usize = 2;
pub const ENGINE_KILL: usize = 3;
pub const CRUISE_START: usize = 4;
pub const CRUISE_LOOP: usize = 5;
pub const CRUISE_STOP: usize = 6;
pub const CRUISE_DISRUPT: usize = 7;
pub const CRUISE_BACKFIRE: usize = 8;

/// Which cues loop (`SetLooping`).
const LOOPING: [bool; 9] = [true, false, true, false, false, true, false, false, false];
/// Which cues take the companion's cone (all but the kill, disrupt and
/// backfire sounds).
const CONED: [bool; 9] = [true, true, true, false, true, true, true, false, false];

/// The rumble plays above this speed (`0.001`, a double).
const RUMBLE_MIN_SPEED: f64 = 0.001;

/// The `[AUDIO]` game option (`kGameOptAudioGroup`).
pub const OPT_AUDIO: u32 = 0x2d;

/// The wrapper's sound state (`+0x24` to `+0x58`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineSounds {
    /// The emitters and their cues' sound ids, by slot.
    pub emitters: [Option<(SourceKey, u32)>; 9],
    /// `+0x24`: seconds the exhaust's throttle has not moved.
    pub throttle_steady: f32,
    /// `+0x28`: seconds the cruise loop has played.
    pub cruise_time: f32,
    /// `+0x2c`: the character loop's attenuation offset.
    pub atten_mod: f32,
    /// `+0x30`: the ship's speed at full engine throttle.
    pub cruise_speed: f32,
    /// `+0x34`: the cruise state, 0 to 3.
    pub cruise_state: i32,
    /// The engine's active flag as last seen (D1417).
    pub active: bool,
    /// The cruise state the engine's state last read as
    /// ([`cruise_state`]), whose changes stand for the reference's events.
    pub seen_cruise: i32,
}

/// The frame's values the engine's sounds read.
pub struct SoundFrame<'a> {
    /// The engine's state.
    pub engine: &'a EngineState,
    /// The engine is active (`IsActive`).
    pub active: bool,
    /// The engine's companion.
    pub companion: &'a EngineCompanion,
    /// The host's speed (`get_velocity`'s length, unrounded).
    pub speed: f64,
    /// The host is in a trade lane (`is_using_tradelane`).
    pub in_lane: bool,
    /// The `[AUDIO]` option.
    pub audio: i32,
    /// The engine constants.
    pub consts: &'a game_sim::data::constants::EngineEquipConsts,
}

/// `CliEngineStartEmitter`: `Start` on the emitter's own cue.
fn start(fx: &mut dyn FxHost, slot: Option<(SourceKey, u32)>) {
    if let Some((s, id)) = slot {
        fx.start(s, id, 0);
    }
}

/// `Stop`.
fn stop(fx: &mut dyn FxHost, slot: Option<(SourceKey, u32)>) {
    if let Some((s, _)) = slot {
        fx.stop(s);
    }
}

/// `CliEngineRestartEmitter`: a playing emitter rewound to its start, an
/// idle one started.
fn restart(fx: &mut dyn FxHost, slot: Option<(SourceKey, u32)>) {
    if let Some((s, id)) = slot {
        if fx.is_active(s) {
            fx.set_start_offset(s, 0);
        } else {
            fx.start(s, id, 0);
        }
    }
}

/// Started when idle.
fn start_idle(fx: &mut dyn FxHost, slot: Option<(SourceKey, u32)>) {
    if let Some((s, id)) = slot
        && !fx.is_active(s)
    {
        fx.start(s, id, 0);
    }
}

/// The cue ids in slot order.
fn cues(c: &EngineCompanion) -> [u32; 9] {
    [
        c.rumble_sound,
        c.character_start_sound,
        c.character_loop_sound,
        c.engine_kill_sound,
        c.cruise_start_sound,
        c.cruise_loop_sound,
        c.cruise_stop_sound,
        c.cruise_disrupt_sound,
        c.cruise_backfire_sound,
    ]
}

/// The emitters' pose: an identity frame at the nozzles' average point.
fn pose(at: [f32; 3]) -> [f32; 12] {
    [
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, at[0], at[1], at[2],
    ]
}

/// `CliEngineAvgNozzleLocalPos`: the average of the nozzles' points in the
/// host's frame from their sums and count; `1 / count` without a test, so
/// no nozzle gives NaN.
#[must_use]
pub fn average(sum: [f32; 3], count: usize) -> [f32; 3] {
    #[allow(clippy::cast_precision_loss)]
    let inv = 1.0 / count as f64;
    sum.map(|c| narrow(inv * f64::from(c)))
}

impl EngineSounds {
    /// `CliEngineSoundInit`: with nozzles (`nozzles`, their average; `None`
    /// when none resolved and the engine is not indestructible),
    /// one emitter per known cue, coned but for the kill, disrupt and
    /// backfire sounds, posed on the host's instance at the nozzles'
    /// average and set looping as its cue does; then, in cruise, the
    /// cruise loop started, otherwise the rumble and the character's start
    /// and loop.
    pub fn init(
        &mut self,
        fx: &mut dyn FxHost,
        companion: &EngineCompanion,
        engine: &EngineState,
        nozzles: Option<[f32; 3]>,
        host_instance: Option<neuron_core::scene::InstanceId>,
    ) {
        let Some(at) = nozzles else {
            return;
        };
        #[allow(clippy::cast_precision_loss)]
        let inner = f64::from(companion.inside_sound_cone.cast_unsigned()) as f32;
        #[allow(clippy::cast_precision_loss)]
        let outer = f64::from(companion.outside_sound_cone.cast_unsigned()) as f32;
        let outside = companion.outside_cone_attenuation;
        let pose = pose(at);
        for (slot, id) in cues(companion).into_iter().enumerate() {
            self.emitters[slot] = None;
            if id == 0 || !fx.is_known(id) {
                continue;
            }
            let Some(s) = fx.create_source_3d() else {
                continue;
            };
            self.emitters[slot] = Some((s, id));
            if CONED[slot] {
                fx.set_cone(s, inner, outer, outside);
            }
            fx.set_pose(s, host_instance, &pose);
            fx.set_looping(s, LOOPING[slot]);
        }
        if engine.cruise_active {
            start(fx, self.emitters[CRUISE_LOOP]);
            return;
        }
        for slot in [RUMBLE, CHARACTER_START, CHARACTER_LOOP] {
            start(fx, self.emitters[slot]);
        }
    }

    /// `CliEngineReleaseSoundEmitters`: each emitter stopped and released.
    pub fn release(&mut self, fx: &mut dyn FxHost) {
        for slot in &mut self.emitters {
            if let Some((s, _)) = slot.take() {
                fx.stop(s);
                fx.release(s);
            }
        }
    }

    /// `CliEngineRepositionSounds` (after a nozzle went): every emitter
    /// re-posed at the remaining nozzles' average; with none left and the
    /// engine not indestructible they are released first.
    pub fn reposition(
        &mut self,
        fx: &mut dyn FxHost,
        at: [f32; 3],
        none_left: bool,
        indestructible: bool,
        host_instance: Option<neuron_core::scene::InstanceId>,
    ) {
        if none_left && !indestructible {
            self.release(fx);
        }
        let pose = pose(at);
        for (s, _) in self.emitters.iter().flatten() {
            fx.set_pose(*s, host_instance, &pose);
        }
    }

    /// `CliEngineSetActiveSounds`: on a deactivation the rumble and the
    /// character's loop and start stop and, unless the cruise stop still
    /// plays, the kill sound restarts; on an activation the kill sound
    /// stops, the rumble and the character loop start and the character
    /// start restarts.
    pub fn set_active(&mut self, fx: &mut dyn FxHost, deactivating: bool) {
        let e = self.emitters;
        if deactivating {
            stop(fx, e[RUMBLE]);
            stop(fx, e[CHARACTER_LOOP]);
            stop(fx, e[CHARACTER_START]);
            if e[CRUISE_STOP].is_some_and(|(s, _)| fx.is_active(s)) {
                return;
            }
            restart(fx, e[ENGINE_KILL]);
            return;
        }
        stop(fx, e[ENGINE_KILL]);
        start(fx, e[RUMBLE]);
        start(fx, e[CHARACTER_LOOP]);
        restart(fx, e[CHARACTER_START]);
    }

    /// `CliEngineSetCruiseState(state)` (the disruption's effects are
    /// [`crate::equip_fx`]'s): 0 from charging or cruising stops the cruise's start or
    /// loop (the latter with the stop sound), 1 the same with the disrupt
    /// or backfire sound, each then starting the idle rumble and character
    /// loop; 2 and 3 stop the rumble, the character's sounds and the kill
    /// sound and start the cruise's start or loop. The cruise time resets
    /// but for state 3.
    pub fn set_cruise_state(&mut self, fx: &mut dyn FxHost, state: i32) {
        let e = self.emitters;
        match state {
            0 if matches!(self.cruise_state, 2 | 3) => {
                if self.cruise_state == 3 {
                    restart(fx, e[CRUISE_STOP]);
                    stop(fx, e[CRUISE_LOOP]);
                } else {
                    stop(fx, e[CRUISE_START]);
                }
                start_idle(fx, e[RUMBLE]);
                start_idle(fx, e[CHARACTER_LOOP]);
            }
            1 => {
                if self.cruise_state == 3 {
                    stop(fx, e[CRUISE_LOOP]);
                    restart(fx, e[CRUISE_DISRUPT]);
                } else {
                    stop(fx, e[CRUISE_START]);
                    restart(fx, e[CRUISE_BACKFIRE]);
                }
                start_idle(fx, e[RUMBLE]);
                start_idle(fx, e[CHARACTER_LOOP]);
            }
            2 | 3 => {
                for slot in [RUMBLE, CHARACTER_START, CHARACTER_LOOP, ENGINE_KILL] {
                    stop(fx, e[slot]);
                }
                if state == 3 {
                    start(fx, e[CRUISE_LOOP]);
                    self.cruise_state = state;
                    return;
                }
                restart(fx, e[CRUISE_START]);
            }
            _ => {}
        }
        self.cruise_time = 0.0;
        self.cruise_state = state;
    }

    /// `FCliEngineEquipFx::UpdateSound(throttle, dt)` with the engine on:
    /// outside cruise the rumble (above the minimum speed and off a trade
    /// lane, pitched and attenuated across the companion's ranges by the
    /// speed over the cruise speed) and the character loop (pitched by the
    /// throttle, its attenuation offset climbing while the throttle moves
    /// and sinking once it is steady); in cruise the cruise loop's
    /// attenuation sinking once it has played its steady time.
    pub fn update(&mut self, fx: &mut dyn FxHost, f: &SoundFrame<'_>, throttle: f32, dt: f32) {
        if !f.active {
            return;
        }
        let c = f.companion;
        let k = f.consts;
        if !f.engine.cruise_active {
            if let Some((rumble, id)) = self.emitters[RUMBLE] {
                if f.speed > RUMBLE_MIN_SPEED && !f.in_lane {
                    if !fx.is_active(rumble) {
                        fx.start(rumble, id, 0);
                    }
                    let mut ratio =
                        narrow(f64::from(narrow(f.speed)) / f64::from(self.cruise_speed));
                    if f.audio == 2 && (ratio >= 1.0 || ratio.is_nan()) {
                        ratio = 1.0;
                    }
                    let span = c.rumble_pitch_range[1] - c.rumble_pitch_range[0];
                    fx.set_pitch(
                        rumble,
                        narrow(
                            f64::from(span) * f64::from(ratio) + f64::from(c.rumble_pitch_range[0]),
                        ),
                    );
                    let span = c.rumble_atten_range[1] - c.rumble_atten_range[0];
                    fx.set_attenuation(
                        rumble,
                        narrow(
                            f64::from(span) * f64::from(ratio) + f64::from(c.rumble_atten_range[0]),
                        ),
                    );
                } else if fx.is_active(rumble) {
                    fx.stop(rumble);
                }
            }
            let Some((lp, id)) = self.emitters[CHARACTER_LOOP] else {
                return;
            };
            if !fx.is_active(lp) {
                fx.start(lp, id, 0);
            }
            if fx.is_active(lp) {
                let span = c.character_pitch_range[1] - c.character_pitch_range[0];
                fx.set_pitch(
                    lp,
                    narrow(
                        f64::from(span) * f64::from(throttle)
                            + f64::from(c.character_pitch_range[0]),
                    ),
                );
            }
            let mut m;
            if self.throttle_steady < k.throttle_steady_time {
                m = f64::from(dt) * f64::from(k.delta_throttle_atten_mod_changing)
                    + f64::from(self.atten_mod);
                self.atten_mod = narrow(m);
                if 0.0 < m {
                    m = 0.0;
                }
            } else {
                m = f64::from(dt) * f64::from(k.delta_throttle_atten_mod_steady)
                    + f64::from(self.atten_mod);
                self.atten_mod = narrow(m);
                let floor = -f64::from(k.throttle_atten_mod_range);
                if floor > m {
                    m = floor;
                }
            }
            self.atten_mod = narrow(m);
            fx.set_attenuation(lp, self.atten_mod);
            return;
        }
        if let Some((lp, _)) = self.emitters[CRUISE_LOOP]
            && fx.is_active(lp)
        {
            let time = f64::from(dt) + f64::from(self.cruise_time);
            self.cruise_time = narrow(time);
            let mut atten = 0.0;
            if time > f64::from(k.cruise_steady_time) {
                atten = narrow(
                    (time - f64::from(k.cruise_steady_time))
                        * f64::from(k.delta_cruise_atten_mod_steady),
                );
                let floor = -f64::from(k.cruise_atten_mod_range);
                if floor > f64::from(atten) {
                    atten = narrow(floor);
                }
            }
            fx.set_attenuation(lp, atten);
            return;
        }
        self.cruise_time = 0.0;
    }
}

/// The cruise state the reference's `EngineCruiseStateChanged` events
/// leave, read from the engine's state (D1417): charging (2) while
/// cruising with the charge clock at or above 0 and below a positive
/// charge time, cruising (3) at or past it, disrupted (1) while not
/// cruising with the clock below 0 (the disruption's countdown), and off
/// (0) otherwise. A disruption's countdown ending raises no event, so a
/// state of 1 stays until the next engagement (`None`: no change).
#[must_use]
pub fn cruise_state(engine: &EngineState, last: i32) -> Option<i32> {
    let elapsed = engine.cruise_charge_elapsed;
    let charge = engine.arch.cruise_charge_time;
    let now = if engine.cruise_active {
        if elapsed < 0.0 {
            return None;
        }
        if charge > 0.0 && elapsed < charge {
            2
        } else {
            3
        }
    } else if elapsed < 0.0 {
        1
    } else if last == 1 {
        return None;
    } else {
        0
    };
    (now != last).then_some(now)
}

/// The nozzles' points in the host's frame: each nozzle's hardpoint frame
/// on its part's instance (`GetHardpointOffset_NS`, the instance's
/// transform times it), brought into the host's frame (its inverse
/// times it), summed; and their count.
#[must_use]
pub fn nozzle_sum(
    host: &Transform,
    nozzles: impl IntoIterator<Item = (Transform, Transform)>,
) -> ([f32; 3], usize) {
    let mut sum = [0.0f32; 3];
    let mut count = 0;
    for (instance, hardpoint) in nozzles {
        let world = neuron_core::math::mul_transform(&instance, &hardpoint);
        let local = neuron_core::math::inverse_transform(host, world.translation);
        sum = [
            narrow(f64::from(local.x) + f64::from(sum[0])),
            narrow(f64::from(local.y) + f64::from(sum[1])),
            narrow(f64::from(local.z) + f64::from(sum[2])),
        ];
        count += 1;
    }
    (sum, count)
}

/// A store to a `float`.
#[allow(clippy::cast_possible_truncation)]
fn narrow(value: f64) -> f32 {
    value as f32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx_host::RecordingSounds;
    use neuron_client::render::effects::host::NoParticles;

    fn companion() -> EngineCompanion {
        EngineCompanion {
            inside_sound_cone: 30,
            outside_sound_cone: 360,
            outside_cone_attenuation: -6.0,
            rumble_sound: 1,
            rumble_pitch_range: [0, 200],
            rumble_atten_range: [-10, 0],
            character_start_sound: 2,
            character_loop_sound: 3,
            character_pitch_range: [-100, 100],
            engine_kill_sound: 4,
            cruise_start_sound: 5,
            cruise_loop_sound: 6,
            cruise_stop_sound: 7,
            cruise_disrupt_sound: 8,
            cruise_backfire_sound: 9,
            ..EngineCompanion::default()
        }
    }

    fn hosts() -> crate::fx_host::Hosts<NoParticles, RecordingSounds> {
        crate::fx_host::Hosts {
            particles: NoParticles,
            sounds: RecordingSounds {
                known: (1..=9).collect(),
                ..RecordingSounds::default()
            },
        }
    }

    #[test]
    fn the_cues_are_made_coned_posed_and_the_idle_ones_started() {
        let mut fx = hosts();
        let engine = EngineState::new(game_sim::equip::flight::EngineArch::default());
        let mut s = EngineSounds::default();
        s.init(&mut fx, &companion(), &engine, Some([1.0, 2.0, 3.0]), None);
        assert!(s.emitters.iter().all(Option::is_some));
        let cones = fx
            .sounds
            .calls
            .iter()
            .filter(|c| c.starts_with("cone"))
            .count();
        assert_eq!(cones, 6);
        assert!(fx.sounds.calls.contains(&"cone 0 30 360 -6".to_string()));
        // The rumble, the character's start and loop play; loops loop.
        let playing: Vec<bool> = fx.sounds.sources.iter().map(|s| s.2).collect();
        assert_eq!(
            playing,
            [true, true, true, false, false, false, false, false, false]
        );
        let looping: Vec<bool> = fx.sounds.sources.iter().map(|s| s.3).collect();
        assert_eq!(looping, LOOPING);
        // No nozzle and a destructible engine: no emitter.
        let mut none = EngineSounds::default();
        none.init(&mut fx, &companion(), &engine, None, None);
        assert!(none.emitters.iter().all(Option::is_none));
    }

    #[test]
    fn cruise_switches_the_loops_and_a_stop_brings_the_rumble_back() {
        let mut fx = hosts();
        let engine = EngineState::new(game_sim::equip::flight::EngineArch::default());
        let mut s = EngineSounds::default();
        s.init(&mut fx, &companion(), &engine, Some([0.0; 3]), None);
        s.set_cruise_state(&mut fx, 2);
        let playing = |fx: &crate::fx_host::Hosts<_, RecordingSounds>| -> Vec<bool> {
            fx.sounds.sources.iter().map(|s| s.2).collect()
        };
        assert_eq!(playing(&fx)[..6], [false, false, false, false, true, false]);
        s.set_cruise_state(&mut fx, 3);
        assert!(playing(&fx)[5], "the cruise loop");
        assert_eq!(s.cruise_state, 3);
        s.set_cruise_state(&mut fx, 0);
        let p = playing(&fx);
        assert!(p[RUMBLE] && p[CHARACTER_LOOP] && p[CRUISE_STOP] && !p[CRUISE_LOOP]);
        s.set_active(&mut fx, true);
        let p = playing(&fx);
        assert!(!p[RUMBLE] && !p[CHARACTER_LOOP], "{p:?}");
        assert!(!p[ENGINE_KILL], "the cruise stop still plays");
        s.release(&mut fx);
        assert!(s.emitters.iter().all(Option::is_none));
    }

    #[test]
    fn the_cruise_state_follows_the_engine() {
        let mut e = EngineState::new(game_sim::equip::flight::EngineArch::default());
        e.arch.cruise_charge_time = 5.0;
        assert_eq!(cruise_state(&e, 0), None);
        e.cruise_active = true;
        assert_eq!(cruise_state(&e, 0), Some(2));
        e.cruise_charge_elapsed = 5.0;
        assert_eq!(cruise_state(&e, 2), Some(3));
        e.cruise_active = false;
        e.cruise_charge_elapsed = -2.0;
        assert_eq!(cruise_state(&e, 3), Some(1));
        e.cruise_charge_elapsed = 0.0;
        assert_eq!(cruise_state(&e, 1), None, "the countdown's end is silent");
        e.cruise_active = true;
        assert_eq!(cruise_state(&e, 1), Some(2));
    }

    #[test]
    fn the_rumble_follows_the_speed_and_the_loop_the_throttle() {
        let mut fx = hosts();
        let engine = EngineState::new(game_sim::equip::flight::EngineArch::default());
        let c = companion();
        let mut s = EngineSounds {
            cruise_speed: 100.0,
            ..EngineSounds::default()
        };
        s.init(&mut fx, &c, &engine, Some([0.0; 3]), None);
        let consts = game_sim::data::constants::EngineEquipConsts::default();
        let frame = SoundFrame {
            engine: &engine,
            active: true,
            companion: &c,
            speed: 50.0,
            in_lane: false,
            audio: 0,
            consts: &consts,
        };
        fx.sounds.calls.clear();
        s.update(&mut fx, &frame, 0.5, 0.1);
        assert!(
            fx.sounds.calls.contains(&"pitch 0 100".to_string()),
            "{:?}",
            fx.sounds.calls
        );
        assert!(fx.sounds.calls.contains(&"attenuation 0 -5".to_string()));
        assert!(fx.sounds.calls.contains(&"pitch 2 0".to_string()));
        // Stopped, the rumble goes quiet.
        let still = SoundFrame {
            speed: 0.0,
            ..frame
        };
        s.update(&mut fx, &still, 0.5, 0.1);
        assert!(!fx.sounds.sources[RUMBLE].2);
    }

    #[test]
    fn no_nozzle_averages_to_nan() {
        assert!(average([0.0; 3], 0).iter().all(|c| c.is_nan()));
        assert_eq!(average([2.0, 4.0, 6.0], 2), [1.0, 2.0, 3.0]);
    }
}
