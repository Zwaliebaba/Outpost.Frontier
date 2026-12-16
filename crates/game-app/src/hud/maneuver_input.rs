//! The maneuver bar's commands to the player's ship (`HUD_Maneuvers::OnEvent`,
//! `RequestManeuver`, `ActivateManeuver` and the throttle ramp of `Update`,
//! `hud_maneuvers.cpp`). The bar takes a command in the dispatch
//! ([`super::maneuvers::HudManeuvers::on_event`]) and queues it; the client
//! applies the queue to single player's shared world right after
//! ([`apply`], from [`super::apply_commands`]), with the packets for the
//! server.
//!
//! The voices (`QueueManeuverVoice`, `NnVoiceEnqueueByName`) go to the
//! client's NeuroNet voice queue through [`apply`]'s `voices`.
//!
//! The formation (0xa) asks the server for the player's ship to join the
//! formation of its target or the target's leader (`IObjAffect` slot 23,
//! `FClientShipGameobj::slot_5c`: `IServer::RequestEvent`) with the bar as
//! the ship's request callback ([`HudRequestSlot`]); the receiver hands
//! the answer back and [`apply`] runs the bar's `OnResult` with it first.
//!
//! Not yet: a strafe key's release finding another strafe key still held
//! (`KeyMapIsCommandHeld`), D2005.

use game_sim::ai::behavior::{DirectiveOp, DockOp, EvaluateResult, FaceOp, GotoOp, TrailOp};
use game_sim::ai::world::StrafeDir;
use game_sim::object::{ObjHandle, World};
use game_sim::protocol::ClientMessage;
use game_sim::protocol::to_server::{RequestEvent, SetManeuver};
use neuron_core::math::Vector;

use crate::player_behavior::{FlightFrame, PlayerFlight, PlayerShip};

/// A command the bar took, for the client to apply.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ManeuverCommand {
    /// `SetPlayerBrakeReverse`.
    BrakeReverse(bool),
    /// `SetPlayerStrafeBurst(dir)`, 0 to 4.
    StrafeBurst(i32),
    /// `SetPlayerCruise(!GetPlayerEngineCruiseActive())`.
    ToggleCruise,
    /// `SetPlayerEngageEngine(!GetPlayerEngineIsActive())`.
    ToggleEngine,
    /// 0x44's cruise drop (`SetPlayerCruise(false)` while cruising).
    StopCruise,
    /// The mouse wheel's throttle step (`GetClientMouseWheel`'s sign).
    ThrottleStep(i32),
    /// The trail distance closer (true) or farther, while trailing.
    Trail(bool),
    /// `RequestManeuver(id, false)`.
    Request(i32),
    /// `ActivateManeuver(&Maneuvers[index])`.
    Activate(usize),
    /// `USER_CANCEL` with a maneuver or cruise to cancel.
    Cancel,
}

/// The bar's state the commands read and write.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BarState {
    /// The `maneuver` lines' behaviour ids, in order.
    pub behavior_ids: Vec<i32>,
    /// The `maneuver` lines' names, in the same order (the accepted
    /// maneuver's voice, `NnVoiceEnqueueByName`).
    pub names: Vec<Vec<u8>>,
    pub trail_distance: f32,
    pub trail_field14: f32,
    pub field3a4: i32,
    pub field3a8: i32,
    /// +0x38c `FormationState`: 0; 1 with the request sent; 2 or 3 after
    /// `OnResult`.
    pub formation_state: i32,
    /// +0x390 `FormationTarget`: the id of the ship whose formation the
    /// request asks to join.
    pub formation_target: Option<u32>,
    /// The bar became the ship's request callback (`slot_5c`'s callback).
    pub request_sent: bool,
}

/// The player's ship's request callback (`FClientShipGameobj` +0xec) while
/// it is the bar's (`HUD_Maneuvers`'s `IObjAffect::RequestCB` face), and the
/// answers the receiver handed it (`SendServerRequestReturned`'s
/// `RequestReturned(Result, Code, Extra)`), for [`apply`] to run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HudRequestSlot {
    /// The bar holds the ship's callback.
    pub pending: bool,
    /// The answers it heard, in order: (type, response, extra).
    pub answers: Vec<[i32; 3]>,
}

impl HudRequestSlot {
    /// `FClientShipGameobj::RequestReturned`'s callback step with the bar
    /// as the callback: the answer is kept for its `OnResult`, which always
    /// answers false, so the callback is dropped. False when the bar does
    /// not hold the callback.
    pub fn hear(&mut self, kind: i32, response: i32, extra: i32) -> bool {
        if !self.pending {
            return false;
        }
        self.pending = false;
        self.answers.push([kind, response, extra]);
        true
    }
}

/// The point `distance` along the ship's z axis (`PointAlongShipZ`).
fn point_along_z(world: &World, ship: ObjHandle, distance: f32) -> Vector {
    let Some(o) = world.get(ship) else {
        return Vector::ZERO;
    };
    let p = o.engine.position;
    let m = o.engine.orientation.m;
    let d = f64::from(distance);
    #[allow(clippy::cast_possible_truncation)]
    let at = |i: usize, base: f32| (f64::from(m[i][2]) * d + f64::from(base)) as f32;
    Vector::new(at(0, p.x), at(1, p.y), at(2, p.z))
}

/// `RequestManeuver(id, bFlag)`: the directive for the behaviour on the
/// player's behaviour manager, then, with a target, `IServer::SetManeuver`.
/// The formation (0xa) without `flag` asks the server for the formation
/// and returns at once; with `flag` (the accepted request) it sets the
/// formation directive.
pub fn request(
    world: &mut World,
    ship: ObjHandle,
    bar: &mut BarState,
    id: i32,
    flag: bool,
    packets: &mut Vec<ClientMessage>,
) -> bool {
    let target = world
        .inspect(ship)
        .and_then(|i| i.ship)
        .and_then(|s| s.target);
    let target_id = target.and_then(|t| world.get(t)).map(|o| o.simple.id);
    let info = [1, 0, id];
    let set = |world: &mut World, dir: [i32; 3], op: Option<&DirectiveOp>| {
        world
            .with_behavior_manager(ship, |m, w| m.set_current_directive(w, ship, dir, op))
            .unwrap_or(false)
    };
    let result = match id {
        -1 | 0x13 => {
            let r = set(world, [1, 0, 0x13], None);
            PlayerShip {
                world: &mut *world,
                ship: Some(ship),
            }
            .reset_direction();
            r
        }
        3 => {
            let Some(target) = target_id else {
                return false;
            };
            let op = DirectiveOp::Trail(TrailOp {
                target,
                distance: bar.trail_distance,
                field_14: bar.trail_field14,
                ..TrailOp::default()
            });
            set(world, info, Some(&op))
        }
        0xd => {
            // `DirectiveStrafeOp` (op type 6): its target is not carried
            // by the port's op (D2005).
            if target_id.is_none() {
                return false;
            }
            set(world, info, Some(&DirectiveOp::Other(6)))
        }
        0xf => {
            let op = match target_id {
                Some(t) => FaceOp {
                    mode: 1,
                    target: t,
                    field_44: 1,
                    ..FaceOp::default()
                },
                None => FaceOp {
                    mode: 2,
                    target: 0,
                    point: point_along_z(world, ship, -10000.0),
                    field_44: 1,
                    ..FaceOp::default()
                },
            };
            set(world, info, Some(&DirectiveOp::Face(op)))
        }
        2 => {
            let mut op = GotoOp {
                field_58: 0,
                ..GotoOp::default()
            };
            match target.zip(target_id) {
                Some((t, tid)) => {
                    op.kind = 0;
                    op.field_1c = tid.cast_signed();
                    let (radius, type_bits) = world.get(t).map_or((0.0, 0), |o| {
                        (world.physical_radius_r(t).0, o.simple.type_bits)
                    });
                    let factor: f32 = if type_bits & 0x3_0000 != 0 {
                        5.0
                    } else if type_bits & 0x14_0000 != 0 {
                        2.0
                    } else if type_bits & 0x68_0000 != 0 {
                        1.0
                    } else if type_bits & 0xf != 0 {
                        0.5
                    } else {
                        1.0
                    };
                    let range = f64::from(factor) * f64::from(radius);
                    #[allow(clippy::cast_possible_truncation)]
                    let mut r = range as f32;
                    if range < 100.0 {
                        r = 100.0;
                    }
                    if type_bits == 0x200 {
                        r = 100.0;
                    } else if type_bits == 0x80 {
                        r = 750.0;
                    }
                    op.range = r;
                }
                None => {
                    op.kind = 1;
                    op.range = 500.0;
                    op.destination = point_along_z(world, ship, -100_000.0);
                }
            }
            let r = set(world, info, Some(&DirectiveOp::Goto(op)));
            if target.is_none() {
                PlayerShip {
                    world: &mut *world,
                    ship: Some(ship),
                }
                .reset_direction();
            }
            r
        }
        0xa => {
            if flag {
                // The accepted request: the op is set, the result is not
                // kept (`DirectiveFormationOp`, op type 16).
                let _ = set(world, info, Some(&DirectiveOp::Other(16)));
                false
            } else if bar.formation_state == 1 {
                false
            } else {
                // Watch the target, or its formation leader, then ask the
                // server (`slot_5c(1, &TargetId, &0, 0, this)`).
                let Some(watched) = target_id else {
                    return true;
                };
                let watched = target
                    .and_then(|t| world.ai_view(t))
                    .and_then(|v| v.formation_leader)
                    .filter(|&l| world.find(l).is_some())
                    .unwrap_or(watched);
                bar.formation_target = Some(watched);
                bar.formation_state = 1;
                let current = world
                    .behavior_manager(ship)
                    .map_or(-1, |m| m.state.behavior);
                if current == 7 {
                    let _ = set(world, [0, 0, id], None);
                }
                packets.push(ClientMessage::RequestEvent(RequestEvent {
                    event_type: 1,
                    arg1: world.get(ship).map_or(0, |o| o.simple.id),
                    arg2: watched,
                    arg3: 0,
                    field_10: 0,
                }));
                bar.request_sent = true;
                return true;
            }
        }
        7 => {
            let Some(t) = target_id else {
                return false;
            };
            let op = DirectiveOp::Dock(DockOp {
                dock_object: t,
                ..DockOp::default()
            });
            set(world, info, Some(&op))
        }
        0xc | 0x10 => set(world, info, None),
        _ => false,
    };
    if let Some(t) = target_id {
        packets.push(ClientMessage::SetManeuver(SetManeuver {
            field_00: world.get(ship).map_or(0, |o| o.simple.id),
            object_id: t,
            field_08: id.cast_unsigned(),
        }));
    }
    result
}

/// `HUD_Maneuvers::OnResult(Type, Response, Extra)`: a formation answer
/// (type 1) sets the formation state; joined (0) sets the formation
/// directive, refused for being together already (-1) only the state, any
/// other refusal returns to free flight.
fn on_result(
    world: &mut World,
    ship: Option<ObjHandle>,
    bar: &mut BarState,
    answer: [i32; 3],
    packets: &mut Vec<ClientMessage>,
) {
    let [kind, response, _] = answer;
    if kind != 1 {
        return;
    }
    match response {
        0 => {
            bar.formation_state = 2;
            if let Some(h) = ship {
                request(world, h, bar, 0xa, true, packets);
            }
        }
        -1 => bar.formation_state = 2,
        _ => {
            bar.formation_state = 3;
            if let Some(h) = ship {
                request(world, h, bar, -1, false, packets);
            }
        }
    }
}

/// `QueueManeuverVoice(id)`: `NnVoiceEnqueue(id, 0)`.
fn queue_voice(voices: &mut Vec<(u32, bool)>, name: &[u8]) {
    voices.push((neuron_core::id::create_id(name), false));
}

/// `ActivateManeuver`: none (-1) cancels, with the "cancelled" voice; the
/// running maneuver is sent again (unless free flight); another the
/// manager does not refuse is voiced by its name and requested (a trail
/// starts at 100); a refused dock at a disrupted trade lane says so.
fn activate(
    world: &mut World,
    ship: ObjHandle,
    bar: &mut BarState,
    index: usize,
    packets: &mut Vec<ClientMessage>,
    voices: &mut Vec<(u32, bool)>,
) {
    let Some(&id) = bar.behavior_ids.get(index) else {
        return;
    };
    bar.field3a4 = -1;
    bar.field3a8 = -1;
    if id == -1 {
        request(world, ship, bar, -1, false, packets);
        queue_voice(voices, b"cancelled");
        return;
    }
    let current = world
        .behavior_manager(ship)
        .map_or(-1, |m| m.state.behavior);
    if current == id {
        if current == -1 || current == 0x13 {
            return;
        }
        request(world, ship, bar, id, false, packets);
        return;
    }
    let answer = world.with_behavior_manager(ship, |m, w| m.external_player_evaluate(w, ship, id));
    if answer != Some(EvaluateResult::Skip) {
        let name = bar.names.get(index).cloned().unwrap_or_default();
        queue_voice(voices, &name);
        request(world, ship, bar, id, false, packets);
        if id == 3 {
            bar.trail_distance = 100.0;
            bar.trail_field14 = 0.0;
        }
        return;
    }
    if id == 7 && super::maneuvers::target_lane_disrupted(world, ship) {
        queue_voice(voices, b"nnvoice_trade_lane_disrupted");
    }
}

/// The bar's `OnResult` (`HUD_Maneuvers::OnResult`, the player's ship's
/// request callback) with the answers its request heard (`hud_request`),
/// as the reference runs it inside the delivery of `RequestReturned`
/// (the RPC pump of the frame's `TickLocalServer`): the `SetManeuver` it
/// sends reaches the server in the same tick (PT63). Nothing without
/// answers.
pub fn apply_answers(
    world: &mut World,
    ship: Option<ObjHandle>,
    bar: &mut BarState,
    hud_request: &mut HudRequestSlot,
) -> Vec<ClientMessage> {
    let mut packets = Vec::new();
    if hud_request.answers.is_empty() {
        return packets;
    }
    let ship = ship.filter(|&h| world.ensure_behavior_manager(h));
    for answer in std::mem::take(&mut hud_request.answers) {
        on_result(world, ship, bar, answer, &mut packets);
    }
    packets
}

/// The bar's `OnResult` with any answers still held (none once the
/// delivery ran them, [`apply_answers`]), then its commands applied in order, and its throttle
/// ramp (`rate`, `Update`'s first step); the `SetManeuver` and
/// `RequestEvent` packets for the server. The voices they ask for are
/// added to `voices` (`NnVoiceEnqueue`). A formation request sent makes
/// the bar the ship's request callback.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    world: &mut World,
    ship: Option<ObjHandle>,
    bar: &mut BarState,
    commands: &[ManeuverCommand],
    rate: f32,
    frame_time: f64,
    voices: &mut Vec<(u32, bool)>,
    hud_request: &mut HudRequestSlot,
) -> Vec<ClientMessage> {
    let mut packets = Vec::new();
    let ship = ship.filter(|&h| world.ensure_behavior_manager(h));
    for answer in std::mem::take(&mut hud_request.answers) {
        on_result(world, ship, bar, answer, &mut packets);
    }
    bar.request_sent = false;
    let packets = apply_commands(
        world, ship, bar, commands, rate, frame_time, voices, packets,
    );
    if bar.request_sent {
        hud_request.pending = true;
    }
    packets
}

#[allow(clippy::too_many_arguments)]
fn apply_commands(
    world: &mut World,
    ship: Option<ObjHandle>,
    bar: &mut BarState,
    commands: &[ManeuverCommand],
    rate: f32,
    frame_time: f64,
    voices: &mut Vec<(u32, bool)>,
    mut packets: Vec<ClientMessage>,
) -> Vec<ClientMessage> {
    let Some(h) = ship else {
        return packets;
    };
    // `SetPlayerThrottle` and `GetLastPlayerThrottle` read and write the
    // ship's throttle; the module's copy only answers without a ship.
    let mut flight = PlayerFlight::default();
    let frame = FlightFrame::default();
    for &command in commands {
        let mut player = PlayerShip {
            world: &mut *world,
            ship: Some(h),
        };
        match command {
            ManeuverCommand::BrakeReverse(on) => player.brake_reverse(on),
            ManeuverCommand::StrafeBurst(dir) => player.strafe_burst(match dir {
                1 => StrafeDir::Left,
                2 => StrafeDir::Right,
                3 => StrafeDir::Up,
                4 => StrafeDir::Down,
                _ => StrafeDir::None,
            }),
            ManeuverCommand::ToggleCruise => {
                let on = !player.engine_cruise_active();
                player.cruise(on);
            }
            ManeuverCommand::StopCruise => {
                if player.engine_cruise_active() {
                    player.cruise(false);
                }
            }
            ManeuverCommand::ToggleEngine => {
                let on = !player.engine_is_active();
                player.engage_engine(on);
            }
            ManeuverCommand::ThrottleStep(wheel) => {
                let last = f64::from(flight.last_throttle(&player));
                let step = f64::from(0.2_f32);
                #[allow(clippy::cast_possible_truncation)]
                let throttle = if wheel < 0 {
                    let lower = last - step;
                    if lower < 0.0 { 0.0 } else { lower as f32 }
                } else {
                    let higher = last + step;
                    if higher > 1.0 { 1.0 } else { higher as f32 }
                };
                if wheel != 0 {
                    flight.set_throttle(&mut player, throttle);
                }
            }
            ManeuverCommand::Trail(closer) => {
                let current = world.behavior_manager(h).map_or(-1, |m| m.state.behavior);
                if current == 3 {
                    let d = f64::from(bar.trail_distance);
                    #[allow(clippy::cast_possible_truncation)]
                    if closer {
                        let c = d - 20.0;
                        bar.trail_distance = if c < 20.0 { 20.0 } else { c as f32 };
                    } else {
                        let f = 20.0 + d;
                        bar.trail_distance = if f > 2000.0 { 2000.0 } else { f as f32 };
                    }
                    let mut player = PlayerShip {
                        world: &mut *world,
                        ship: Some(h),
                    };
                    PlayerFlight::direction_gated(
                        &mut player,
                        &frame,
                        Vector::new(0.0, 0.0, bar.trail_distance),
                    );
                }
            }
            ManeuverCommand::Request(id) => {
                request(world, h, bar, id, false, &mut packets);
            }
            ManeuverCommand::Activate(index) => {
                activate(world, h, bar, index, &mut packets, voices);
            }
            ManeuverCommand::Cancel => {
                let launching = world.is_launching(h);
                if launching {
                    continue;
                }
                // A refused free flight ends the command there (`OnEvent`
                // returns false); a cancelled maneuver or cruise is voiced.
                let now = world.behavior_manager(h).map_or(-1, |m| m.state.behavior);
                let mut cancelled = false;
                if now != -1 && now != 0x13 {
                    if !request(world, h, bar, 0x13, false, &mut packets) {
                        continue;
                    }
                    cancelled = true;
                }
                let mut player = PlayerShip {
                    world: &mut *world,
                    ship: Some(h),
                };
                if player.engine_cruise_active() {
                    player.cruise(false);
                    cancelled = true;
                }
                if cancelled {
                    queue_voice(voices, b"cancelled");
                }
            }
        }
    }
    // `Update`'s throttle ramp: skipped only when the rate is 0.
    if rate != 0.0 {
        let player = PlayerShip {
            world: &mut *world,
            ship: Some(h),
        };
        let last = flight.last_throttle(&player);
        let sum = frame_time * f64::from(rate) + f64::from(last);
        #[allow(clippy::cast_possible_truncation)]
        let mut throttle = sum as f32;
        if sum > 1.0 {
            throttle = 1.0;
        }
        if f64::from(throttle) < 0.0 {
            throttle = 0.0;
        }
        let mut player = PlayerShip {
            world: &mut *world,
            ship: Some(h),
        };
        flight.set_throttle(&mut player, throttle);
    }
    packets
}
