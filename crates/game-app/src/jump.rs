//! A ship's jump through a jump gate or hole on the client
//! (`jump_effect.cpp`'s `FJumpShipEffect` timings, `FClientShipGameobj`'s
//! jump states, `space_state.cpp`'s `ProcessPendingSystemSwitch`; work
//! package P5.6, D1425).
//!
//! - **The descriptors** (`JumpEffectIniLoad`): the `[JumpGateEffect]`
//!   sections of `[Data] jump_effect` by nickname, with their timings. As
//!   in the C++ one record lives for the whole file: a section that leaves
//!   a timing out keeps the previous section's.
//! - **The jump** (`BeginJumpOut`, `BeginJumpIn`, `SetJumpState`, the jump
//!   part of `FClientShipGameobj::update`): a clock that runs by the frame
//!   time capped at 0.1 s and restarts with each state. State 1 (jump out)
//!   lasts the gate's `jump_out_time` (0 for a jump hole), state 2 (the
//!   tunnel out) its `jump_out_tunnel_time`, state 3 (the switch; the gate's
//!   destination becomes the pending jump system) its
//!   `jump_in_tunnel_time` and the server's jump-in order, state 4 (the jump
//!   in: the player's ship jumps in at the exit pose, any other is beamed
//!   there) its `jump_in_time`, state 5 one second; then the jump ends.
//! - **The system switch** (`ProcessPendingSystemSwitch`): the player's
//!   ship leaves its system and enters the pending one with its body's
//!   parameters, the star system is entered, and the local server hears
//!   `SystemSwitchOutComplete`.
//!
//! The gate's glow rings start with its doors ([`crate::doors`]).
//!
//! - **The effects** ([`JumpFx`], made by [`crate::jump_effects`]): the
//!   steps say when each starts and stops, and
//!   [`Jumps::shake_amplitude`] how much the jump shakes the camera.
//!
//! Another ship's hand-over to this connection as its jump begins is not
//! here yet (D1425).

use std::collections::BTreeMap;

use game_sim::data::{DataSource, open_ini};
use game_sim::object::{ObjHandle, World};
use neuron_core::id::create_id;
use neuron_core::math::{Matrix, Vector};

/// The type bits of a jump gate or a jump hole (`0x40`, `0x800`).
pub const JUMP_TYPE_BITS: u32 = 0x40 | 0x800;
/// A jump hole's bit: no jump-out time.
pub const JUMP_HOLE: u32 = 0x800;
/// `SetJumpState`'s control exclusion for the jumping player.
pub const JUMP_EXCLUSION: u32 = 7;
/// The glow rings a `[JumpGateEffect]` has at most.
pub const GLOW_RINGS: usize = 5;
/// The frame time the jump clock takes at most.
pub const MAX_STEP: f32 = 0.1;
/// `G_JumpTunnelFadeOutTime`: the fade to white starts this long before
/// the tunnel-out time ends, and lasts as long.
pub const TUNNEL_FADE_OUT_TIME: f32 = 1.5;
/// `G_JumpTunnelFadeInTime`: the fade back in from white.
pub const TUNNEL_FADE_IN_TIME: f32 = 1.5;
/// The tunnel fades' colour, white.
pub const TUNNEL_FADE_COLOUR: [f32; 3] = [1.0, 1.0, 1.0];

/// `kJumpShakeAmplitude`: the camera's shake while a ship jumps, radians.
pub const SHAKE_AMPLITUDE: f32 = 0.015;

/// One glow ring of a [`JumpEffectDesc`]: the three keys' values of one
/// index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GlowRing {
    /// `glow_ring_effect`'s id, 0 for none.
    pub effect: u32,
    /// `glow_ring_hp`: the gate's hardpoint.
    pub hardpoint: Vec<u8>,
    /// `glow_create_time`: the seconds from the gate's opening.
    pub create_time: f32,
}

/// One `[JumpGateEffect]` (`FJumpEffectDesc`): its glow rings and timings.
#[derive(Clone, Debug, PartialEq)]
pub struct JumpEffectDesc {
    /// `nickname`'s id.
    pub nickname: u32,
    /// The rings, as many as each of their three keys has values.
    pub rings: Vec<GlowRing>,
    /// `jump_out_time`.
    pub jump_out_time: f32,
    /// `jump_out_tunnel_time`.
    pub jump_out_tunnel_time: f32,
    /// `jump_in_tunnel_time`.
    pub jump_in_tunnel_time: f32,
    /// `jump_in_time`.
    pub jump_in_time: f32,
    /// `kill_time_before_done`.
    pub kill_time_before_done: f32,
    /// `jump_tunnel_effect`'s id, 0 for none.
    pub jump_tunnel_effect: u32,
    /// `jump_tunnel`'s id (the gate tunnel), 0 for none.
    pub jump_tunnel: u32,
    /// `jump_ambient`: each value truncated, its low byte kept.
    pub jump_ambient: [u8; 3],
    /// `jump_background_color`: each value truncated, its low byte kept.
    pub jump_background_color: [u8; 3],
}

impl Default for JumpEffectDesc {
    fn default() -> Self {
        JumpEffectDesc {
            nickname: 0,
            rings: Vec::new(),
            jump_out_time: 0.0,
            jump_out_tunnel_time: 0.0,
            jump_in_tunnel_time: 0.0,
            jump_in_time: 0.0,
            kill_time_before_done: 0.0,
            jump_tunnel_effect: 0,
            jump_tunnel: 0,
            jump_ambient: [0; 3],
            jump_background_color: [0; 3],
        }
    }
}

/// `[JumpShipEffect]` (`JumpShipEffectDesc`): the effects every jumping
/// ship takes, by id, 0 for none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JumpShipDesc {
    /// `jump_out_effect`: as the ship enters the tunnel.
    pub jump_out: u32,
    /// `jump_in_effect`: as the player's ship jumps in.
    pub jump_in: u32,
    /// `jump_done_effect_player`: the player's jump is done.
    pub done_player: u32,
    /// `jump_done_effect_nonplayer`: another ship's is.
    pub done_nonplayer: u32,
}

/// `JumpEffectIniLoad`'s `[JumpShipEffect]`: the last section, which
/// starts empty; all empty without one (the reference's default).
#[must_use]
pub fn load_jump_ship_effect(source: &dyn DataSource, path: &[u8]) -> JumpShipDesc {
    let mut desc = JumpShipDesc::default();
    let Some(mut reader) = open_ini(source, path) else {
        return desc;
    };
    while reader.read_header() {
        if !reader.is_header(b"JumpShipEffect") {
            continue;
        }
        desc = JumpShipDesc::default();
        while reader.read_value() {
            let to = if reader.is_value(b"jump_out_effect") {
                &mut desc.jump_out
            } else if reader.is_value(b"jump_in_effect") {
                &mut desc.jump_in
            } else if reader.is_value(b"jump_done_effect_player") {
                &mut desc.done_player
            } else if reader.is_value(b"jump_done_effect_nonplayer") {
                &mut desc.done_nonplayer
            } else {
                continue;
            };
            *to = create_id(&reader.value_string());
        }
    }
    desc
}

/// `JumpEffectIniLoad`: the `[JumpGateEffect]` sections in order (none
/// when the file does not open). One record carries over from section to
/// section; only its ids (and the rings' hardpoints) are cleared at each
/// section. The rings' counts carry over as well: each key counts to its
/// last value that isn't empty.
#[must_use]
pub fn load_jump_effects(source: &dyn DataSource, path: &[u8]) -> Vec<JumpEffectDesc> {
    let Some(mut reader) = open_ini(source, path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut record = JumpEffectDesc::default();
    let mut rings: [GlowRing; GLOW_RINGS] = Default::default();
    let (mut effects, mut hardpoints, mut times) = (0, 0, 0);
    while reader.read_header() {
        if !reader.is_header(b"JumpGateEffect") {
            continue;
        }
        record.nickname = 0;
        record.jump_tunnel_effect = 0;
        record.jump_tunnel = 0;
        for ring in &mut rings {
            ring.effect = 0;
            ring.hardpoint.clear();
        }
        while reader.read_value() {
            let f = |reader: &mut neuron_core::ini::IniReader| reader.value_float(0) as f32;
            if reader.is_value(b"nickname") {
                record.nickname = create_id(&reader.value_string());
            } else if reader.is_value(b"glow_ring_effect") {
                for (i, ring) in (0..).zip(&mut rings) {
                    if !reader.is_value_empty(i) {
                        effects = i as usize + 1;
                        ring.effect = create_id(&reader.value_string_at(i));
                    }
                }
            } else if reader.is_value(b"glow_ring_hp") {
                for (i, ring) in (0..).zip(&mut rings) {
                    if !reader.is_value_empty(i) {
                        hardpoints = i as usize + 1;
                        ring.hardpoint = reader.value_string_at(i);
                    }
                }
            } else if reader.is_value(b"glow_create_time") {
                for (i, ring) in (0..).zip(&mut rings) {
                    if !reader.is_value_empty(i) {
                        times = i as usize + 1;
                        ring.create_time = reader.value_float(i) as f32;
                    }
                }
            } else if reader.is_value(b"jump_out_time") {
                record.jump_out_time = f(&mut reader);
            } else if reader.is_value(b"jump_out_tunnel_time") {
                record.jump_out_tunnel_time = f(&mut reader);
            } else if reader.is_value(b"jump_in_tunnel_time") {
                record.jump_in_tunnel_time = f(&mut reader);
            } else if reader.is_value(b"jump_in_time") {
                record.jump_in_time = f(&mut reader);
            } else if reader.is_value(b"kill_time_before_done") {
                record.kill_time_before_done = f(&mut reader);
            } else if reader.is_value(b"jump_tunnel_effect") {
                record.jump_tunnel_effect = create_id(&reader.value_string());
            } else if reader.is_value(b"jump_tunnel") {
                record.jump_tunnel = create_id(&reader.value_string());
            } else if reader.is_value(b"jump_ambient") || reader.is_value(b"jump_background_color")
            {
                let colour = if reader.is_value(b"jump_ambient") {
                    &mut record.jump_ambient
                } else {
                    &mut record.jump_background_color
                };
                for (i, c) in colour.iter_mut().enumerate() {
                    #[allow(clippy::cast_possible_truncation)]
                    let v = reader.value_float(i as u32) as f32;
                    let [low, ..] = neuron_core::num::trunc_to_i32(f64::from(v)).to_le_bytes();
                    *c = low;
                }
            }
        }
        record.rings = rings[..effects.min(hardpoints).min(times)].to_vec();
        out.push(record.clone());
    }
    out
}

/// One ship's jump (`FJumpShipEffect`'s timings and the ship's jump
/// state, `+0x158`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShipJump {
    /// The jump state, 1 to 5.
    pub state: u8,
    /// `Field_0x70`, the state's clock.
    pub clock: f32,
    /// `JumpOutTime`.
    pub jump_out_time: f32,
    /// `JumpOutTunnelTime`.
    pub jump_out_tunnel_time: f32,
    /// `JumpInTunnelTime`.
    pub jump_in_tunnel_time: f32,
    /// `JumpInTime`.
    pub jump_in_time: f32,
    /// `KillTimeBeforeDone`: the tunnel's effect stops this long before the
    /// jump in is over.
    pub kill_time_before_done: f32,
    /// `Field_0x6d`: the tunnel's effect was stopped.
    pub tunnel_effect_stopped: bool,
    /// `Field_0xa4`: the gate's destination system.
    pub dest_system: u32,
    /// The exit pose (`JumpInPosition`, `JumpInOrientation`).
    pub exit: Option<(Vector, Matrix)>,
    /// `Field_0x15c`: the server ordered the jump in.
    pub jump_in_ordered: bool,
    /// `Tunnel` (+0x24): the player's jump's gate tunnel, by its index in
    /// [`Jumps::tunnels`].
    pub tunnel: Option<usize>,
    /// `Color` (+0x20): the gate descriptor's `jump_background_color`,
    /// none without a descriptor.
    pub color: Option<[u8; 3]>,
    /// `Ambient` (+0x1c): the gate descriptor's `jump_ambient`, none
    /// without a descriptor.
    pub ambient: Option<[u8; 3]>,
}

impl ShipJump {
    /// `FJumpShipEffect(ship)`: an arriving ship's effect, with the
    /// constructor's defaults (no gate).
    #[must_use]
    pub fn arriving(exit: (Vector, Matrix)) -> ShipJump {
        ShipJump {
            state: 4,
            clock: 0.0,
            jump_out_time: 0.0,
            jump_out_tunnel_time: 5.0,
            jump_in_tunnel_time: 5.0,
            jump_in_time: 0.5,
            kill_time_before_done: 0.5,
            tunnel_effect_stopped: false,
            dest_system: 0,
            exit: Some(exit),
            jump_in_ordered: true,
            tunnel: None,
            color: None,
            ambient: None,
        }
    }

    /// `FJumpShipEffect(ship, gate)` and state 1: the gate's descriptor's
    /// timings (its `jump_effect`, else `jump_effect_default`; without one
    /// the constructor's), no jump-out time through a jump hole, and the
    /// gate's destination.
    #[must_use]
    pub fn departing(
        descs: &[JumpEffectDesc],
        jump_effect: u32,
        gate_type: u32,
        dest_system: u32,
    ) -> ShipJump {
        let wanted = if jump_effect == 0 {
            create_id(b"jump_effect_default")
        } else {
            jump_effect
        };
        let desc = descs.iter().find(|d| d.nickname == wanted);
        let mut jump = ShipJump {
            state: 1,
            clock: 0.0,
            jump_out_time: 0.0,
            jump_out_tunnel_time: 5.0,
            jump_in_tunnel_time: 5.0,
            jump_in_time: 0.0,
            kill_time_before_done: 0.5,
            tunnel_effect_stopped: false,
            dest_system,
            exit: None,
            jump_in_ordered: false,
            tunnel: None,
            color: None,
            ambient: None,
        };
        if let Some(d) = desc {
            jump.color = Some(d.jump_background_color);
            jump.ambient = Some(d.jump_ambient);
            jump.jump_out_time = if gate_type & JUMP_HOLE != 0 {
                0.0
            } else {
                d.jump_out_time
            };
            jump.jump_out_tunnel_time = d.jump_out_tunnel_time;
            jump.jump_in_tunnel_time = d.jump_in_tunnel_time;
            jump.jump_in_time = d.jump_in_time;
            jump.kill_time_before_done = d.kill_time_before_done;
        }
        jump
    }

    /// `FJumpShipEffect::ShakeAmplitude`: rising over the jump-out time
    /// (at once without one), steady in the tunnel, falling over the
    /// jump-in time, else 0.
    #[must_use]
    pub fn shake_amplitude(&self) -> f64 {
        let (full, clock) = (f64::from(SHAKE_AMPLITUDE), f64::from(self.clock));
        match self.state {
            1 if self.jump_out_time > 0.0 => full / f64::from(self.jump_out_time) * clock,
            1..=3 => full,
            4 if self.jump_in_time > 0.0 => (1.0 - clock / f64::from(self.jump_in_time)) * full,
            _ => 0.0,
        }
    }

    /// The end of `FJumpShipEffect::Update` in the jump in: whether the
    /// tunnel's effect stops now (once, when less than
    /// [`Self::kill_time_before_done`] remains).
    fn stops_tunnel_effect(&mut self) -> bool {
        if self.state != 4 || self.tunnel_effect_stopped {
            return false;
        }
        let left = f64::from(self.jump_in_time) - f64::from(self.kill_time_before_done);
        self.tunnel_effect_stopped = left < f64::from(self.clock);
        self.tunnel_effect_stopped
    }

    /// The jump part of the ship's update: the clock runs by `dt` (at most
    /// [`MAX_STEP`]) and the state moves on once its time is below the
    /// clock. The new state comes back when it changed; 0 is the end.
    pub fn advance(&mut self, dt: f32) -> Option<u8> {
        self.tick(dt);
        self.transition()
    }

    /// The clock's step: `dt`, at most [`MAX_STEP`].
    pub fn tick(&mut self, dt: f32) {
        let step = if dt > MAX_STEP { MAX_STEP } else { dt };
        self.clock = (f64::from(self.clock) + f64::from(step)) as f32;
    }

    /// The state's move once its time is below the clock; the new state
    /// comes back when it changed.
    pub fn transition(&mut self) -> Option<u8> {
        let next = match self.state {
            1 if self.jump_out_time < self.clock => 2,
            2 if self.jump_out_tunnel_time < self.clock => 3,
            3 if self.jump_in_tunnel_time < self.clock && self.jump_in_ordered => 4,
            4 if self.jump_in_time < self.clock => 5,
            5 if self.clock > 1.0 => 0,
            _ => return None,
        };
        self.state = next;
        self.clock = 0.0;
        Some(next)
    }
}

/// What a jump asks of its effects (`FJumpShipEffect`'s four companions),
/// each for the ship id `ship`; an effect id of 0 is an empty name.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JumpFx {
    /// `StartJumpOut`, the player's ship: the tunnel's effect in the gate's
    /// jump-out frame.
    Tunnel {
        ship: u32,
        effect: u32,
        position: Vector,
        orientation: Matrix,
    },
    /// `EnterTunnel`: the tunnel's effect goes onto the ship and
    /// `jump_out_effect` starts there.
    Enter { ship: u32, effect: u32 },
    /// `StartJumpIn`, the player's ship: `jump_in_effect` on the ship.
    JumpIn { ship: u32, effect: u32 },
    /// `Update`: the tunnel's effect stops.
    StopTunnel { ship: u32 },
    /// `FinishJump`: the done effect on the ship, in its effect list.
    Done { ship: u32, effect: u32 },
    /// `~FJumpShipEffect`: every effect of the jump stops.
    End { ship: u32 },
}

/// What a state change asks of the client.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JumpStep {
    /// An effect of the jump starts or stops.
    Effect(JumpFx),
    /// `BeginJumpIn` on the player's ship: the active camera's cut flag
    /// (`RaiseActiveSpaceCameraCut`).
    CameraCut,
    /// State 3: the gate's destination is the pending jump system.
    PendingSystem(u32),
    /// State 4 on the player's ship: `CShip::jump_in` at the exit pose for
    /// the jump-in time.
    JumpIn {
        ship: ObjHandle,
        position: Vector,
        orientation: Matrix,
        speed: f32,
    },
    /// State 4 on any other ship: beamed to the exit pose.
    Beam {
        ship: ObjHandle,
        position: Vector,
        orientation: Matrix,
    },
    /// Leaving state 5 on the player's ship: its control exclusion is
    /// cleared.
    Ended { ship: ObjHandle },
    /// States 1 and 4: the ship drops its target (`CShip::set_target` with
    /// none).
    DropTarget { ship: u32 },
    /// State 2: the ship's `Action_JumpOut` comes off its list
    /// ([`World::end_jump_out`]).
    EnterTunnel { ship: ObjHandle },
    /// Any other ship than the player's leaves the client there
    /// (`Slot15c(true)`; PT257): its id.
    Leave { ship: u32 },
    /// State 1 on the player's ship: the player camera
    /// (`RequestSpaceCameraMode("player")`).
    PlayerCamera,
    /// In the tunnel, [`TUNNEL_FADE_OUT_TIME`] before it ends: the screen
    /// fades out to white (`FadeOutColoured`).
    FadeOut,
    /// Out of the tunnel (state 3): the screen fades back in from white,
    /// starting opaque (`FadeInColoured`).
    FadeIn,
    /// State 5 on the player's ship: the arrival caption
    /// (`NnArrivalTextShow`).
    ArrivalCaption,
}

/// The jumps under way, by ship id, and the descriptors.
#[derive(Clone, Debug)]
pub struct Jumps {
    /// The `[JumpGateEffect]` descriptors.
    pub descs: Vec<JumpEffectDesc>,
    /// `G_JumpShipEffectDesc`: the ships' effects.
    pub ship_desc: JumpShipDesc,
    /// The jumps, by ship id.
    pub ships: BTreeMap<u32, ShipJump>,
    /// `G_bJumpTunnelFadeOutPending`: the tunnel's fade to white has not
    /// started (set again when the tunnel ends).
    pub fade_out_pending: bool,
    /// Steps a jump's start or its jump-in order asked for, taken after the
    /// delivery that brought it, at the latest by the next update.
    pub queued: Vec<JumpStep>,
    /// The gate tunnels (`G_GateTunnels`, loaded at the space entry).
    pub tunnels: Vec<crate::environment::gate_tunnel::GateTunnel>,
}

impl Default for Jumps {
    fn default() -> Self {
        Jumps {
            descs: Vec::new(),
            ship_desc: JumpShipDesc::default(),
            ships: BTreeMap::new(),
            fade_out_pending: true,
            queued: Vec::new(),
            tunnels: Vec::new(),
        }
    }
}

impl Jumps {
    /// `BeginJumpOut`: a new jump through the gate (any previous one
    /// dropped), in state 1.
    /// The player's ship (`player`) takes the player camera
    /// ([`JumpStep::PlayerCamera`], queued for the next update).
    ///
    /// The player's jump hangs the descriptor's `jump_tunnel` in the gate's
    /// jump-out frame (`frame`, `FJumpShipEffect`'s `+0xa8`) and starts it
    /// (`StartJumpOut`: the tunnel's state 1, which draws from `rand`, then
    /// its effect in that frame, [`JumpFx::Tunnel`]).
    #[track_caller]
    #[allow(clippy::too_many_arguments)]
    pub fn begin_out(
        &mut self,
        rand: &mut neuron_core::rng::CrtRand,
        ship: u32,
        player: bool,
        jump_effect: u32,
        gate_type: u32,
        dest_system: u32,
        frame: Option<(Vector, Matrix)>,
    ) {
        let mut jump = ShipJump::departing(&self.descs, jump_effect, gate_type, dest_system);
        if self.ships.contains_key(&ship) {
            self.queued.push(JumpStep::Effect(JumpFx::End { ship }));
        }
        if player {
            let wanted = if jump_effect == 0 {
                create_id(b"jump_effect_default")
            } else {
                jump_effect
            };
            let (tunnel_id, effect) = self
                .descs
                .iter()
                .find(|d| d.nickname == wanted)
                .map_or((0, 0), |d| (d.jump_tunnel, d.jump_tunnel_effect));
            jump.tunnel = self.tunnels.iter().position(|t| t.id == tunnel_id);
            if let Some(t) = jump.tunnel.and_then(|i| self.tunnels.get_mut(i)) {
                let (position, rotation) = frame.unwrap_or((Vector::ZERO, Matrix::IDENTITY));
                t.run.frame = neuron_core::math::Transform::new(rotation, position);
                t.set_state(rand, 1);
                self.queued.push(JumpStep::Effect(JumpFx::Tunnel {
                    ship,
                    effect,
                    position,
                    orientation: rotation,
                }));
            }
            self.queued.push(JumpStep::PlayerCamera);
        }
        self.queued.push(JumpStep::DropTarget { ship });
        self.ships.insert(ship, jump);
    }

    /// `BeginJumpIn`: the jump in is ordered. The player's ship's own jump
    /// takes the exit pose; any other ship gets a new arriving jump in
    /// state 4 (beamed at once, [`JumpStep::Beam`]). The player without a
    /// jump does nothing (the C++ writes through its null effect).
    pub fn begin_in(&mut self, ship: u32, player: bool, exit: (Vector, Matrix)) -> bool {
        if player {
            return match self.ships.get_mut(&ship) {
                Some(jump) => {
                    jump.exit = Some(exit);
                    jump.jump_in_ordered = true;
                    self.queued.push(JumpStep::CameraCut);
                    true
                }
                None => false,
            };
        }
        if self.ships.insert(ship, ShipJump::arriving(exit)).is_some() {
            self.queued.push(JumpStep::Effect(JumpFx::End { ship }));
        }
        self.queued.push(JumpStep::DropTarget { ship });
        true
    }

    /// `FJumpShipEffect::ShakeAmplitude` of `ship`'s jump, none without one
    /// (`HudCameraUpdateShake`).
    #[must_use]
    pub fn shake_amplitude(&self, ship: u32) -> Option<f64> {
        self.ships.get(&ship).map(ShipJump::shake_amplitude)
    }

    /// The tunnel of `player`'s jump while it is in the tunnel (jump states
    /// 2 and 3): what `SpaceObjDrawPass`'s jump arm draws
    /// (`JumpShipEffectDrawTunnel`).
    #[must_use]
    pub fn player_tunnel(
        &self,
        player: u32,
    ) -> Option<&crate::environment::gate_tunnel::GateTunnel> {
        let jump = self.ships.get(&player)?;
        if jump.state != 2 && jump.state != 3 {
            return None;
        }
        jump.tunnel.and_then(|i| self.tunnels.get(i))
    }

    /// Whether `ship`'s jump state (`+0x158`) is set: from the gate's
    /// jump-out to a second after the arrival.
    #[must_use]
    pub fn jumping(&self, ship: u32) -> bool {
        self.ships.get(&ship).is_some_and(|jump| jump.state != 0)
    }

    /// `SpaceObjDrawPass`'s jump arm: whether `player`'s jump is in the
    /// tunnel (states 2 and 3), and its `JumpShipEffectColor` (the clear
    /// colour) when it has one.
    #[must_use]
    pub fn player_in_tunnel(&self, player: u32) -> Option<Option<[u8; 3]>> {
        let jump = self.ships.get(&player)?;
        (jump.state == 2 || jump.state == 3).then_some(jump.color)
    }

    /// The `jump_ambient` of `player`'s jump effect while it is in the
    /// tunnel (`FJumpShipEffect::Ambient`); none without a descriptor.
    #[must_use]
    pub fn player_tunnel_ambient(&self, player: u32) -> Option<[u8; 3]> {
        self.ships
            .get(&player)
            .filter(|jump| jump.state == 2 || jump.state == 3)?
            .ambient
    }

    /// What `FClientShipGameobj::Slot184` lights `player`'s ship with in
    /// the tunnel: the jump effect's ambient and the tunnel's light.
    #[must_use]
    pub fn player_tunnel_lighting(&self, player: u32) -> crate::scene_lights::TunnelLighting {
        crate::scene_lights::TunnelLighting {
            ambient: self.player_tunnel_ambient(player),
            light: self
                .player_tunnel(player)
                .and_then(|t| t.run.light.as_ref())
                .map(|l| {
                    let [r, g, b, _] = l.colour;
                    (l.direction.to_words(), [r, g, b])
                }),
        }
    }

    /// Each jump's update, for the ships in `order`, the client's list of
    /// them; `handle` finds a ship's world object and `player` is the
    /// player's ship id. The steps the state changes ask for come back in
    /// that order; a finished jump is dropped.
    ///
    /// The player's tunnel follows the states (2 entering it, 3 at the jump
    /// in, 0 at the end) and, in states 2 and 3, updates with the clamped
    /// step from `rand` and carries the ship along its path
    /// ([`JumpStep::Beam`]); its draw's light switch follows the update.
    #[track_caller]
    pub fn update(
        &mut self,
        rand: &mut neuron_core::rng::CrtRand,
        dt: f32,
        player: u32,
        order: &[u32],
        handle: &dyn Fn(u32) -> Option<ObjHandle>,
    ) -> Vec<JumpStep> {
        let mut out = std::mem::take(&mut self.queued);
        let mut done = Vec::new();
        let tunnels = &mut self.tunnels;
        let effects = self.ship_desc;
        for &id in order {
            let Some(jump) = self.ships.get_mut(&id) else {
                continue;
            };
            jump.tick(dt);
            // In the tunnel, once, when no more than the fade time of the
            // tunnel-out time remains.
            if self.fade_out_pending
                && jump.state == 2
                && f64::from(jump.jump_out_tunnel_time) - f64::from(jump.clock)
                    <= f64::from(TUNNEL_FADE_OUT_TIME)
            {
                self.fade_out_pending = false;
                out.push(JumpStep::FadeOut);
            }
            let changed = jump.transition();
            let tunnel_state = match changed {
                Some(2) => Some(2),
                Some(4) if id == player => Some(3),
                Some(5) => Some(0),
                _ => None,
            };
            if let (Some(s), Some(t)) = (tunnel_state, jump.tunnel.and_then(|i| tunnels.get_mut(i)))
            {
                t.set_state(rand, s);
            }
            match changed {
                Some(2) => out.push(JumpStep::Effect(JumpFx::Enter {
                    ship: id,
                    effect: effects.jump_out,
                })),
                Some(5) => out.push(JumpStep::Effect(JumpFx::Done {
                    ship: id,
                    effect: if id == player {
                        effects.done_player
                    } else {
                        effects.done_nonplayer
                    },
                })),
                _ => {}
            }
            // `Update`'s stop; not in the update that starts the jump in
            // (`Field_0xd8`).
            if changed.is_none() && jump.stops_tunnel_effect() {
                out.push(JumpStep::Effect(JumpFx::StopTunnel { ship: id }));
            }
            // `FJumpShipEffect::Update` with the clamped step: the tunnel in
            // states 2 and 3.
            if (jump.state == 2 || jump.state == 3)
                && let Some(t) = jump.tunnel.and_then(|i| tunnels.get_mut(i))
            {
                let step = if dt > MAX_STEP { MAX_STEP } else { dt };
                t.update(rand, step);
                if let (Some((position, orientation)), Some(ship)) = (t.run.ship_pose, handle(id)) {
                    out.push(JumpStep::Beam {
                        ship,
                        position,
                        orientation,
                    });
                }
                t.draw_begin();
            }
            let Some(state) = changed else {
                continue;
            };
            match state {
                2 => {
                    if let Some(ship) = handle(id) {
                        out.push(JumpStep::EnterTunnel { ship });
                    }
                    // Any other ship leaves the client in the tunnel
                    // (`Slot15c(true)`); its jump goes with it.
                    if id != player {
                        done.push(id);
                        out.push(JumpStep::Leave { ship: id });
                        out.push(JumpStep::Effect(JumpFx::End { ship: id }));
                    }
                }
                3 => {
                    self.fade_out_pending = true;
                    out.push(JumpStep::PendingSystem(jump.dest_system));
                    out.push(JumpStep::FadeIn);
                }
                5 if id == player => out.push(JumpStep::ArrivalCaption),
                0 => {
                    done.push(id);
                    // The jump in's effects end before the exclusion.
                    out.push(JumpStep::Effect(JumpFx::End { ship: id }));
                    if id == player
                        && let Some(ship) = handle(id)
                    {
                        out.push(JumpStep::Ended { ship });
                    }
                }
                4 => {
                    if let (Some((position, orientation)), Some(ship)) = (jump.exit, handle(id)) {
                        out.push(if id == player {
                            JumpStep::JumpIn {
                                ship,
                                position,
                                orientation,
                                speed: jump.jump_in_time,
                            }
                        } else {
                            JumpStep::Beam {
                                ship,
                                position,
                                orientation,
                            }
                        });
                    }
                    jump.jump_in_ordered = false;
                    // `StartJumpIn`.
                    if id == player {
                        out.push(JumpStep::Effect(JumpFx::JumpIn {
                            ship: id,
                            effect: effects.jump_in,
                        }));
                    }
                    out.push(JumpStep::DropTarget { ship: id });
                }
                _ => {}
            }
        }
        for id in done {
            self.ships.remove(&id);
        }
        out
    }
}

/// `ProcessPendingSystemSwitch`'s move: the player's ship leaves its
/// system with its body's parameters (`unmake_physical`), `enter` enters
/// the new system (`StarSysEnter`, which loads its physics), and the ship
/// is made physical there at its pose (`remake_physical`). False when the
/// ship is gone or already in transit; `enter` runs either way.
pub fn switch_system(
    world: &mut World,
    ship: ObjHandle,
    system: u32,
    enter: impl FnOnce(&mut World),
) -> bool {
    let pose = world
        .get(ship)
        .map(|o| (o.engine.position, o.engine.orientation));
    let left = pose.is_some() && world.leave_system(ship).is_some();
    enter(world);
    match pose {
        Some((position, orientation)) if left => {
            world.enter_system(ship, system, position, orientation)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct One(&'static [u8]);
    impl DataSource for One {
        fn read(&self, _: &[u8]) -> Option<Vec<u8>> {
            Some(self.0.to_vec())
        }
    }

    #[test]
    fn a_section_keeps_the_timings_the_last_one_set() {
        let src = One(
            b"[JumpShipEffect]\njump_out_time = 9\n[JumpGateEffect]\nnickname = a\n\
            jump_out_time = 2\njump_in_time = 1\njump_tunnel = t\n\
            jump_background_color = 255, 300, 7.9\njump_ambient = 1, 2.9, 257\n[JumpGateEffect]\nnickname = b\n\
            jump_in_time = 3\n",
        );
        let d = load_jump_effects(&src, b"j.ini");
        assert_eq!(d.len(), 2);
        assert_eq!((d[0].jump_out_time, d[0].jump_in_time), (2.0, 1.0));
        assert_eq!(d[0].jump_tunnel, create_id(b"t"));
        assert_eq!(
            (d[1].jump_out_time, d[1].jump_in_time),
            (2.0, 3.0),
            "2 carried over"
        );
        assert_eq!(d[1].jump_tunnel, 0, "the ids are cleared");
        // Each value truncated, its low byte kept; carried over too.
        assert_eq!(d[0].jump_background_color, [255, 44, 7]);
        assert_eq!(d[1].jump_background_color, [255, 44, 7]);
        assert_eq!(d[0].jump_ambient, [1, 2, 1]);
        assert_eq!(d[1].jump_ambient, [1, 2, 1]);
    }

    #[test]
    fn a_jump_runs_its_states_and_waits_for_the_order() {
        let descs = [JumpEffectDesc {
            nickname: create_id(b"jump_effect_default"),
            rings: Vec::new(),
            jump_out_time: 0.2,
            jump_out_tunnel_time: 0.3,
            jump_in_tunnel_time: 0.1,
            jump_in_time: 0.1,
            kill_time_before_done: 0.0,
            jump_tunnel_effect: 0,
            jump_tunnel: 0,
            jump_ambient: [0; 3],
            jump_background_color: [255, 255, 255],
        }];
        let mut jumps = Jumps {
            descs: descs.to_vec(),
            ship_desc: JumpShipDesc {
                jump_out: 1,
                jump_in: 2,
                done_player: 3,
                done_nonplayer: 4,
            },
            ..Jumps::default()
        };
        let ship = ObjHandle::from_key(5);
        let mut rand = neuron_core::rng::CrtRand::default();
        assert!(!jumps.jumping(7));
        jumps.begin_out(&mut rand, 7, true, 0, 0x40, 99, None);
        assert!(jumps.jumping(7) && !jumps.jumping(8), "from its start");
        let handle = |id: u32| (id == 7).then_some(ship);
        let mut steps = Vec::new();
        for _ in 0..30 {
            steps.extend(jumps.update(&mut rand, 0.05, 7, &[7, 8], &handle));
        }
        assert_eq!(
            steps,
            [
                JumpStep::PlayerCamera,
                JumpStep::DropTarget { ship: 7 },
                JumpStep::Effect(JumpFx::Enter { ship: 7, effect: 1 }),
                JumpStep::EnterTunnel { ship },
                JumpStep::FadeOut,
                JumpStep::PendingSystem(99),
                JumpStep::FadeIn
            ]
        );
        assert!(jumps.fade_out_pending, "the latch is set again");
        assert_eq!(
            jumps.ships[&7].state, 3,
            "state 3 waits for the jump-in order"
        );
        assert!(jumps.jumping(7));
        let exit = (Vector::new(1.0, 2.0, 3.0), Matrix::IDENTITY);
        assert!(jumps.begin_in(7, true, exit));
        let mut steps = Vec::new();
        for _ in 0..60 {
            steps.extend(jumps.update(&mut rand, 0.05, 7, &[7, 8], &handle));
        }
        assert_eq!(
            steps,
            [
                JumpStep::CameraCut,
                JumpStep::JumpIn {
                    ship,
                    position: exit.0,
                    orientation: exit.1,
                    speed: 0.1
                },
                JumpStep::Effect(JumpFx::JumpIn { ship: 7, effect: 2 }),
                JumpStep::DropTarget { ship: 7 },
                JumpStep::Effect(JumpFx::Done { ship: 7, effect: 3 }),
                JumpStep::ArrivalCaption,
                JumpStep::Effect(JumpFx::End { ship: 7 }),
                JumpStep::Ended { ship }
            ]
        );
        assert!(jumps.ships.is_empty(), "the jump ended");
        assert!(!jumps.jumping(7));
    }

    #[test]
    fn a_jump_hole_has_no_jump_out_time() {
        let descs = [JumpEffectDesc {
            nickname: create_id(b"jump_effect_default"),
            rings: Vec::new(),
            jump_out_time: 2.0,
            ..JumpEffectDesc::default()
        }];
        let j = ShipJump::departing(&descs, 0, JUMP_HOLE, 1);
        assert_eq!(j.jump_out_time, 0.0);
        let g = ShipJump::departing(&descs, 0, 0x40, 1);
        assert_eq!(g.jump_out_time, 2.0);
        let none = ShipJump::departing(&[], 0, 0x40, 1);
        assert_eq!((none.jump_out_tunnel_time, none.jump_in_time), (5.0, 0.0));
    }

    #[test]
    fn the_clock_takes_at_most_a_tenth_of_a_second() {
        let mut j = ShipJump::departing(&[], 0, 0x40, 1);
        j.jump_out_time = 0.15;
        assert_eq!(j.advance(1.0), None);
        assert_eq!(j.clock, 0.1);
        assert_eq!(j.advance(1.0), Some(2));
    }

    #[test]
    fn the_player_rides_the_tunnel_of_its_jump_effect() {
        let mut rand = neuron_core::rng::CrtRand::default();
        let tunnel = crate::environment::gate_tunnel::tests::one_tunnel(&mut rand);
        let descs = [JumpEffectDesc {
            nickname: create_id(b"jump_effect_default"),
            rings: Vec::new(),
            jump_out_time: 0.1,
            jump_out_tunnel_time: 0.3,
            jump_in_tunnel_time: 0.1,
            jump_in_time: 0.1,
            kill_time_before_done: 0.06,
            jump_tunnel_effect: 0x77,
            jump_tunnel: create_id(b"jump"),
            jump_ambient: [10, 20, 30],
            jump_background_color: [0; 3],
        }];
        let mut jumps = Jumps {
            descs: descs.to_vec(),
            tunnels: vec![tunnel],
            ..Jumps::default()
        };
        let ship = ObjHandle::from_key(5);
        let gate = (Vector::new(10.0, 0.0, 0.0), Matrix::IDENTITY);
        jumps.begin_out(&mut rand, 7, true, 0, 0x40, 99, Some(gate));
        assert_eq!(jumps.ships[&7].tunnel, Some(0));
        assert_eq!(jumps.tunnels[0].run.state, 1);
        assert_eq!(jumps.tunnels[0].run.frame.translation, gate.0);
        // The tunnel's effect starts in the gate's frame, before the camera.
        assert_eq!(
            jumps.queued,
            [
                JumpStep::Effect(JumpFx::Tunnel {
                    ship: 7,
                    effect: 0x77,
                    position: gate.0,
                    orientation: gate.1,
                }),
                JumpStep::PlayerCamera,
                JumpStep::DropTarget { ship: 7 }
            ]
        );
        let handle = |id: u32| (id == 7).then_some(ship);
        let mut beams = 0;
        for _ in 0..12 {
            for step in jumps.update(&mut rand, 0.05, 7, &[7, 8], &handle) {
                if let JumpStep::Beam { ship: s, .. } = step {
                    assert_eq!(s, ship);
                    beams += 1;
                }
            }
        }
        assert_eq!(jumps.ships[&7].state, 3, "waiting for the order");
        assert_eq!(jumps.tunnels[0].run.state, 2);
        // In the tunnel: the jump arm, with the descriptor's colour.
        assert_eq!(jumps.player_in_tunnel(7), Some(Some([0, 0, 0])));
        assert_eq!(jumps.player_in_tunnel(8), None);
        assert_eq!(jumps.player_tunnel_ambient(7), Some([10, 20, 30]));
        assert_eq!(jumps.player_tunnel_ambient(8), None);
        // The ship's light there: the ambient and the tunnel's light, which
        // flickers from update to update.
        let lit = jumps.player_tunnel_lighting(7);
        assert_eq!(lit.ambient, Some([10, 20, 30]));
        let light = jumps.tunnels[0].run.light.expect("the light");
        assert!(light.enabled && light.colour != [0xff; 4]);
        let [r, g, b, _] = light.colour;
        assert_eq!(lit.light, Some((light.direction.to_words(), [r, g, b])));
        assert_eq!(
            jumps.player_tunnel_lighting(8),
            crate::scene_lights::TunnelLighting::default()
        );
        assert!(beams > 0, "the tunnel carries the ship");
        assert!(
            jumps.tunnels[0]
                .run
                .light
                .as_ref()
                .is_some_and(|l| l.enabled)
        );
        // Another ship's jump hangs no tunnel, and starts no effect of it;
        // it takes its effects along as it leaves the client in the tunnel.
        jumps.begin_out(&mut rand, 8, false, 0, 0x40, 99, Some(gate));
        assert_eq!(jumps.ships[&8].tunnel, None);
        assert_eq!(jumps.queued, [JumpStep::DropTarget { ship: 8 }]);
        let effects = |steps: Vec<JumpStep>| -> Vec<JumpFx> {
            let fx = |s| match s {
                JumpStep::Effect(fx) => Some(fx),
                _ => None,
            };
            steps.into_iter().filter_map(fx).collect()
        };
        let mut other = Vec::new();
        for _ in 0..3 {
            other.extend(effects(jumps.update(&mut rand, 0.05, 7, &[7, 8], &handle)));
        }
        assert_eq!(
            other,
            [
                JumpFx::Enter { ship: 8, effect: 0 },
                JumpFx::End { ship: 8 }
            ]
        );
        // The jump in stops the tunnel's effect once, `kill_time_before_done`
        // before it is over: past 0.04 s of its 0.1 s, not in the update that
        // starts it.
        assert!(jumps.begin_in(7, true, gate));
        assert_eq!(
            effects(jumps.update(&mut rand, 0.05, 7, &[7, 8], &handle)),
            [JumpFx::JumpIn { ship: 7, effect: 0 }]
        );
        assert_eq!(
            effects(jumps.update(&mut rand, 0.03, 7, &[7, 8], &handle)),
            []
        );
        assert_eq!(
            effects(jumps.update(&mut rand, 0.03, 7, &[7, 8], &handle)),
            [JumpFx::StopTunnel { ship: 7 }]
        );
        assert_eq!(
            effects(jumps.update(&mut rand, 0.03, 7, &[7, 8], &handle)),
            []
        );
        // A new jump over one under way ends its effects first.
        jumps.begin_out(&mut rand, 7, true, 0, 0x40, 99, Some(gate));
        assert_eq!(jumps.queued[0], JumpStep::Effect(JumpFx::End { ship: 7 }));
    }

    /// `ShakeAmplitude`: up over the jump-out time, full in the tunnel, down
    /// over the jump-in time, none after it.
    #[test]
    fn a_jump_shakes_the_camera() {
        let full = f64::from(SHAKE_AMPLITUDE);
        let mut j = ShipJump::departing(&[], 0, 0x40, 1);
        assert_eq!(j.shake_amplitude(), full, "at once without a time");
        (j.jump_out_time, j.jump_in_time) = (2.0, 1.0);
        assert_eq!(j.shake_amplitude(), 0.0);
        j.clock = 0.5;
        assert_eq!(j.shake_amplitude(), full / 4.0);
        j.state = 2;
        assert_eq!(j.shake_amplitude(), full);
        j.state = 3;
        assert_eq!(j.shake_amplitude(), full);
        j.state = 4;
        assert_eq!(j.shake_amplitude(), full / 2.0);
        j.state = 5;
        assert_eq!(j.shake_amplitude(), 0.0);
        let mut jumps = Jumps::default();
        assert_eq!(jumps.shake_amplitude(7), None);
        jumps.ships.insert(7, j);
        assert_eq!(jumps.shake_amplitude(7), Some(0.0));
    }

    /// The effects' names: the gate's tunnel effect, cleared at each
    /// section; the ships' from the last `[JumpShipEffect]`.
    #[test]
    fn the_effects_names_are_read() {
        let src = One(
            b"[JumpShipEffect]\njump_out_effect = x\njump_in_effect = y\n\
            [JumpGateEffect]\nnickname = a\njump_tunnel_effect = t\n\
            [JumpGateEffect]\nnickname = b\n\
            [JumpShipEffect]\njump_out_effect = o\njump_done_effect_player = p\n\
            jump_done_effect_nonplayer = n\n",
        );
        let d = load_jump_effects(&src, b"j.ini");
        assert_eq!(d[0].jump_tunnel_effect, create_id(b"t"));
        assert_eq!(d[1].jump_tunnel_effect, 0);
        assert_eq!(
            load_jump_ship_effect(&src, b"j.ini"),
            JumpShipDesc {
                jump_out: create_id(b"o"),
                jump_in: 0,
                done_player: create_id(b"p"),
                done_nonplayer: create_id(b"n"),
            }
        );
    }
}
