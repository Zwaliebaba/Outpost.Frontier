//! The oracle mode's script and `session.jsonl` (`oracle_mode.cpp`:
//! `Start`, `RunScript`, `Execute`, `Dump`, `Quit`, `OracleFrameTick`,
//! `OracleNoteScreen`; decision O53 (2)).
//!
//! The script runs at the start of each frame, line after line, until a line
//! makes it wait. Every executed line is logged after it ran; every screen
//! change is logged and dumped by itself 30 frames later. What needs the
//! interface (the tree, the screenshot, the key-map command, the key, the
//! click) goes through [`OracleHost`].

use game_sim::ai::buzz::BuzzNote;
use neuron_client::window::WindowEvent;
use neuron_core::math::Vector;
use neuron_core::physics::CollisionChange;

use super::json::OracleJson;
use super::tree::{ButtonState, TreeDump};

/// The fixed frame (`kOracleFrameSeconds`).
pub const FRAME_SECONDS: f64 = 1.0 / 30.0;

/// The seed (`kOracleRandSeed`, "ORAC").
pub const RAND_SEED: u32 = 0x4f52_4143;

/// Frames between a screen change and its automatic dump
/// (`kOracleSettleFrames`).
pub const SETTLE_FRAMES: u32 = 30;

/// The thirtieths of a second [`OracleScript::shot_within`] reckons with a
/// frame after `realtime`, more than a drawn one takes on a software
/// renderer.
const SLOW_FRAME: u32 = 15;

/// How many clients a `meet` line waits for.
const MEET_CLIENTS: usize = 2;

/// `kOracleFlashByte`: the least brightest byte `waitflash` takes.
const FLASH_BYTE: u8 = 64;

/// `RunRelativePath(path)`: `path` without the working directory `cwd`
/// (`GetCurrentDirectoryA`, `None` when it failed or did not fit in
/// `MAX_PATH`) when it starts with it, compared without regard to ASCII
/// case, and then with the directory's own trailing separator (a drive
/// root) or the path's next one; any other path as it is.
#[must_use]
pub fn run_relative_path<'a>(path: &'a [u8], cwd: Option<&[u8]>) -> &'a [u8] {
    let Some(folder) = cwd.filter(|f| !f.is_empty() && f.len() < 0x104) else {
        return path;
    };
    let Some(head) = path.get(..folder.len()) else {
        return path;
    };
    if !head.eq_ignore_ascii_case(folder) {
        return path;
    }
    let rest = &path[folder.len()..];
    let is_sep = |b: u8| b == b'\\' || b == b'/';
    if folder.last().copied().is_some_and(is_sep) {
        return rest;
    }
    match rest.first() {
        Some(&b) if is_sep(b) => &rest[1..],
        _ => path,
    }
}

/// The `roomview` record's state (oracle instrumentation, PT4): the Gf
/// camera pool's active slot with its camera's position, orientation and
/// half field of view, and the player ship's instance pose while a script's
/// `PlayerShip` compound drives it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RoomView {
    /// `G_GfCameraPool.ActiveIndex`, -1 for none.
    pub slot: i32,
    /// The active slot's position, orientation (row-major) and half field
    /// of view.
    pub camera: Option<([f32; 3], [f32; 9], f32)>,
    /// The player ship's instance position and orientation.
    pub ship: Option<([f32; 3], [f32; 9])>,
    /// Each Gf script sequence's current script clock (`Slot19GetClock`),
    /// in the script manager's order; -1 for a sequence with no current
    /// script or engine (PT4's one-frame lead).
    pub clocks: Vec<i32>,
}

/// One object of the `objview` record (oracle instrumentation, PT5): its
/// client bucket, id, archetype id and world position and orientation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ObjView {
    /// The `ManagerKind` bucket (7 loot, 9 dynamic asteroids, 10 objects).
    pub bucket: u32,
    pub id: u32,
    pub arch: u32,
    pub pos: [f32; 3],
    pub orient: [f32; 9],
}

/// One ship of the `contactview` record (oracle instrumentation, PT82):
/// its id, the client object's cached attitude class towards the player
/// and the cache's countdown (`GetCachedAttitude`'s +0x9c and +0xa0, read
/// without a call), and its attitude towards the player now
/// (`get_attitude_towards`; none when it fails).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContactView {
    pub id: u32,
    pub cached: i32,
    pub countdown: i32,
    pub attitude: Option<f32>,
}

/// One entry of the contact list as the `contactview` command writes it
/// (oracle instrumentation, PT82): its place in the list, its row kind, its
/// id and its distance (`FHudContactEntry`'s `Kind`, `Id` and `Distance`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ContactEntryView {
    pub row: i32,
    pub kind: i32,
    pub id: u32,
    pub distance: f32,
}

/// What the script's commands need from the client.
pub trait OracleHost {
    /// The `roomview` command's state; none outside a base (the default).
    fn room_view(&mut self) -> Option<RoomView> {
        None
    }
    /// The `objview` command's objects, buckets 7, 9 and 10 in bucket and
    /// link order; none without a space scene (the default).
    fn obj_views(&mut self) -> Vec<ObjView> {
        Vec::new()
    }
    /// The `contactview` command's ships, the client's ship bucket in its
    /// order; none without a space scene (the default).
    fn contact_views(&mut self) -> Vec<ContactView> {
        Vec::new()
    }
    /// The `contactview` command's list entries, the HUD contact list's in
    /// its order; none without a list (the default).
    fn contact_entries(&mut self) -> Vec<ContactEntryView> {
        Vec::new()
    }
    /// `TakeShot(label)`: the screenshot `name` (`shot_NNNN_<label>.bmp`);
    /// false when it failed.
    fn take_shot(&mut self, name: &str) -> bool;
    /// `WriteTree`'s nodes: the interface tree flattened, one line per
    /// node after `"dump":<dump>` (the script writes the head).
    fn tree(&mut self, dump: u32) -> TreeDump;
    /// `GetClientSoftwareCursor`'s x and y at a tree dump; none without a
    /// window (the default).
    fn cursor(&mut self) -> Option<(i32, i32)> {
        None
    }
    /// `SetClientSoftwareCursor(x, y)` (PT81, the `cursor` command): the
    /// software cursor at a surface pixel, where it stays while the mouse
    /// does not move.
    ///
    /// # Errors
    ///
    /// The note when the line did not run.
    fn set_cursor(&mut self, x: i32, y: i32) -> Result<String, String> {
        let _ = (x, y);
        Err("not ported yet".into())
    }
    /// `GetPlayerShipId()` (PT81, `shipview player`); none without a
    /// player's ship (the default).
    fn player_ship_id(&mut self) -> Option<u32> {
        None
    }
    /// `DoCommand(nickname)`: the key-map command as a matching key press.
    /// The note either way (empty for none).
    ///
    /// # Errors
    ///
    /// The note when the line did not run.
    fn command(&mut self, nickname: &str) -> Result<String, String>;
    /// `DoKey(arg)`: a key press posted to the window.
    ///
    /// # Errors
    ///
    /// The note when the line did not run.
    fn key(&mut self, arg: &str) -> Result<String, String>;
    /// `DoClick(spec)`: a click on the named target.
    ///
    /// # Errors
    ///
    /// The note when the line did not run.
    fn click(&mut self, spec: &str) -> Result<String, String>;
    /// A NeuroNet prompt's modal loop runs (`PumpWhilePromptUp`), which a
    /// line that raises it does not return from until it ends. False by
    /// default.
    fn prompt_modal(&mut self) -> bool {
        false
    }
    /// After each line: what the line answered closes as the reference's
    /// call closed it (a prompt's `Close`). Nothing by default.
    fn after_line(&mut self) {}
    /// `DoClickAt(spec)`: the cursor put over the target, then a click.
    ///
    /// # Errors
    ///
    /// The note when the line did not run.
    fn click_at(&mut self, spec: &str) -> Result<String, String> {
        let _ = spec;
        Err("not ported yet".into())
    }
    /// `DoClickChar(key)`: the current room's character with the record
    /// key clicked at its hotspot's centre through the gameflow's hotspot
    /// handler (oracle instrumentation, P5.9).
    ///
    /// # Errors
    ///
    /// The note when the line did not run.
    fn click_char(&mut self, rest: &str) -> Result<String, String> {
        let _ = rest;
        Err("not ported yet".into())
    }
    /// `DoCharPos`: each character of the current room's `charpos` layout
    /// record (its key, script, name, engine pose, hotspot and costume;
    /// oracle instrumentation, P5.9, PT6, PT7), and the count as the note.
    ///
    /// # Errors
    ///
    /// The note when the line did not run.
    fn char_pos(&mut self) -> Result<String, String> {
        Err("not ported yet".into())
    }
    /// `DoRow(rest)`: a list's row pressed.
    ///
    /// # Errors
    ///
    /// The note when the line did not run.
    fn row(&mut self, rest: &str) -> Result<String, String> {
        let _ = rest;
        Err("not ported yet".into())
    }
    /// `G_PendingClientStateId = id`.
    fn set_pending_state(&mut self, id: u32);
    /// `DoFire(arg)`: the player's ship fires (P5.6). The note either way.
    ///
    /// # Errors
    ///
    /// The note when the line did not run.
    fn fire(&mut self, arg: &str) -> Result<String, String> {
        let _ = arg;
        Err("not ported yet".into())
    }
    /// `DoRock(arg)` (PT94): the first active drifting asteroid put at
    /// rest ahead of the player's ship. The note either way.
    ///
    /// # Errors
    ///
    /// The note when the line did not run.
    fn rock(&mut self, arg: &str) -> Result<String, String> {
        let _ = arg;
        Err("not ported yet".into())
    }
    /// `DoSelect(nickname)` (PT10, o1d): the select-target command 0x1c
    /// for the object with the nickname's id, as the contact list's
    /// `SelectEntry` sends a row's; the note gives the id.
    ///
    /// # Errors
    ///
    /// The note when the line did not run.
    fn select(&mut self, nickname: &str) -> Result<String, String> {
        let _ = nickname;
        Err("not ported yet".into())
    }
    /// `realtime`: from the next frame on the client's frames take the time
    /// they took, not 1/30 s.
    fn realtime(&mut self) {}
    /// The seconds of the frame that begins, as the client's clock measured
    /// it; asked for after `realtime` only.
    fn frame_seconds(&mut self) -> f64 {
        FRAME_SECONDS
    }
    /// `waitfor <target> <frames>`: whether the control is there and shown.
    fn shown(&mut self, _target: &str) -> bool {
        false
    }
    /// `waitnear <nickname> <metres> <frames>`: how far the player's ship is
    /// from the object, in metres, as the frame begins ([`OracleScript::
    /// near_wanted`] names it before); none without either.
    fn distance(&mut self) -> Option<f64> {
        None
    }
    /// `meet <label> <frames>`: this client has come to `label`; how many
    /// have, itself among them. `None` when it has nowhere to meet (the
    /// default).
    fn meet(&mut self, _label: &str) -> Option<usize> {
        None
    }
    /// The gates the last successful `command` left (`DoCommand`'s
    /// `cmdgates` record, written after its dispatches), taken once.
    fn take_cmd_gates(&mut self) -> Option<CmdGates> {
        None
    }
}

/// `DoCommand`'s `cmdgates` record: the command's id and, after its
/// dispatches, the gates `NN_MainButton::OnEvent` and the HUD's handlers
/// test.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CmdGates {
    pub id: u32,
    /// `G_bNnScreenUp`.
    pub nn_screen: bool,
    /// `GetClientMouseCursorDrawFlag()`.
    pub cursor: i32,
    /// `IsClientServerTickPaused()`.
    pub paused: bool,
    /// `IsClientLocationInTransition()`.
    pub transition: bool,
    /// `HudIsMousePickBlocked()`.
    pub pick_blocked: bool,
    /// `HudGetInputFocus() != nullptr`.
    pub focus: bool,
    /// `G_NavMapRequestedSystem != 0`: the navigation map has a pending
    /// focus, which the bar's draw opens the map for.
    pub navmap_requested: bool,
}

/// `isspace` in the "C" locale.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')
}

/// `Trim`.
fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `FirstWord`: the first blank-separated word and the trimmed rest.
pub(crate) fn first_word(text: &str) -> (&str, &str) {
    let end = text.find(is_space).unwrap_or(text.len());
    (&text[..end], trim(&text[end..]))
}

/// `ParseUnsigned`: decimal, or hexadecimal after `0x`, through `strtoul`
/// (a sign is taken and a negative value wraps, an overflow saturates); the
/// whole text must be read.
pub(crate) fn parse_unsigned(text: &str) -> Option<u32> {
    if text.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    let hex = bytes.len() > 2 && bytes[0] == b'0' && (bytes[1] == b'x' || bytes[1] == b'X');
    let (negative, digits) = match bytes {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        _ => (false, bytes),
    };
    let (radix, digits) = if hex {
        (16, &digits[2..])
    } else {
        (10, digits)
    };
    if digits.is_empty() {
        return None;
    }
    let mut value: u64 = 0;
    for &b in digits {
        let d = char::from(b).to_digit(radix)?;
        value = (value * u64::from(radix) + u64::from(d)).min(u64::from(u32::MAX) + 1);
    }
    let value = u32::try_from(value).unwrap_or(u32::MAX);
    Some(if negative {
        value.wrapping_neg()
    } else {
        value
    })
}

/// `SanitizeLabel`: letters, digits, `-`, `_` and `.` kept, anything else
/// `_`, at most 48 bytes; `dump` for an empty label.
fn sanitize_label(label: &str) -> String {
    let out: String = label
        .bytes()
        .take(48)
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
                char::from(b)
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        "dump".to_string()
    } else {
        out
    }
}

/// The oracle mode's state (`G`) and its `session.jsonl` lines.
#[derive(Clone, Debug)]
pub struct OracleScript {
    /// A line whose call raised a prompt's modal loop: its row waits for the
    /// call's return ([`OracleScript::resume_after_modal`]), as the
    /// reference writes it after the line returns.
    deferred: Option<(usize, String, Result<String, String>)>,
    script: Vec<String>,
    next_line: usize,
    frame: u32,
    /// The thirtieths of a second the waits and watches count: the frame's
    /// number, until a `realtime` line lets them follow the frames' time.
    time: u32,
    /// After `realtime`: the part of a thirtieth `time` has not counted.
    realtime: Option<f64>,
    /// The name of the last dump, shot or `log` line, until it is taken
    /// ([`Self::take_label`]).
    label: Option<String>,
    wait_until: u32,
    /// Until when `fire target` holds the fire.
    fire_until: u32,
    wait_screen: Option<(String, u32, u32, usize)>,
    /// `waitflash`'s last frame and its line.
    wait_flash: Option<(u32, usize)>,
    /// `waitfor`'s target, last frame and line.
    wait_for: Option<(String, u32, usize)>,
    /// `waitnear`'s object, distance, last frame and line.
    wait_near: Option<(u32, f64, u32, usize)>,
    /// The frame its line ran in: the distance handed for that frame is
    /// still the object's of the line before.
    near_since: u32,
    /// `meet`'s label, last frame and line.
    wait_meet: Option<(String, u32, usize)>,
    /// The last frame a nebula's lightning light was lit in, with its
    /// colour's brightest byte.
    flash: (u32, u8),
    done: bool,
    auto_dump: Option<(u32, String)>,
    last_client: u32,
    last_menu: u32,
    last_room: u32,
    dump_count: u32,
    shot_count: u32,
    session: Vec<String>,
    tree: Vec<String>,
    /// The last space scene's records and its frame ([`Self::scene_begin`]).
    scene: Vec<String>,
    scene_frame: u32,
    /// The last room pass's records and its frame ([`Self::room_begin`],
    /// PT49).
    room: Vec<String>,
    room_frame: u32,
    /// The `scenedump` heads and their records the dumps wrote, for
    /// `layout.jsonl`.
    scene_dumps: Vec<String>,
    /// The fade as the client left it before the frame
    /// ([`Self::set_fade`]): level, target and colour.
    fade: Option<[f32; 5]>,
    /// The fade's last `fade` record (`OracleFade`'s statics).
    last_fade: Option<[u32; 5]>,
    /// The HUD's draw gate as the client left it before the frame
    /// ([`Self::set_hud_gate`]).
    hud_gate: Option<HudGate>,
    /// The last `hudgate` record's values (`OracleHudGate`'s statics), the
    /// letterbox by its bits.
    last_hud_gate: Option<(&'static str, u32, bool, bool, i32)>,
    /// The `destroy` lines' labels, in order, for the server after the
    /// frame's lines (PT10, [`Self::take_destroys`]).
    destroys: Vec<String>,
    /// The seed of this frame's last `srand` line (D1425,
    /// [`Self::take_seed`]).
    seed: Option<u32>,
    /// The ships' behaviour managers as the client left them before the
    /// coming frame ([`Self::set_ai`]).
    ai_rows: Vec<AiRow>,
    /// Each ship's last `ai` record's key.
    last_ai: std::collections::BTreeMap<u32, AiKey>,
    /// `ai.jsonl`.
    ai: Vec<String>,
    /// The `shipview` lines' ships: each id and the last frame whose
    /// start records it (PT10).
    ship_watch: std::collections::BTreeMap<u32, u32>,
    /// The watched ships as the client left them before the coming frame
    /// ([`Self::set_ship_views`]).
    ship_views: Vec<ShipView>,
    /// The last frame whose start records the kind-10 objects (PT48), 0
    /// for none.
    debris_until: u32,
    /// The kind-10 objects as the client left them before the coming frame
    /// ([`Self::set_debris_views`]).
    debris_views: Vec<DebrisView>,
    /// The `players` line's label and last frame, and the client's objects
    /// for the coming frame ([`Self::set_players_view`]).
    players_watch: Option<(String, u32)>,
    players_view: Option<PlayersView>,
    /// The first and last frame whose physics the `psiunit` records cover
    /// (PT10), `(0, 0)` for none.
    psi_frames: (u32, u32),
    /// The simulation units' PSIs the previous frame's physics ran
    /// ([`Self::set_psi_units`]).
    psi_units: Vec<PsiUnit>,
    /// The first and last frame whose physics the `solid` and `contact`
    /// records cover (D87), `(0, 0)` for none.
    body_frames: (u32, u32),
    /// What the previous frame's physics noted ([`Self::set_body_rows`]).
    body_rows: Vec<BodyRow>,
    /// The first and last frame whose attack runs the `buzz` records cover,
    /// `(0, 0)` for none.
    buzz_frames: (u32, u32),
    /// The previous frame's ticks of them ([`Self::set_buzz_notes`]).
    buzz_notes: Vec<BuzzNote>,
}

/// One object of a [`BodyRow`]: its class, id and archetype; -1, 0 and 0
/// for one that is gone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyObject {
    pub class: i32,
    pub id: u32,
    pub arch: u32,
}

/// A `solid` or a `contact` record (D87).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyRow {
    pub system: u32,
    pub kind: BodyRowKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BodyRowKind {
    /// The object's collision state changed, and where it was.
    Solid {
        object: BodyObject,
        what: CollisionChange,
        pos: [f32; 3],
    },
    /// Two objects met: with which part each, where, the normal and A's
    /// velocity relative to B's.
    Contact {
        a: BodyObject,
        a_part: u32,
        b: BodyObject,
        b_part: u32,
        point: [f32; 3],
        normal: [f32; 3],
        vel: [f32; 3],
    },
}

/// One simulation unit's PSI as a `psiunit` record reads it (PT10): its
/// system, its bodies' object ids, whether the movement check came to it,
/// its core's movement byte after the PSI and whether it went to sleep,
/// then the environment's countdown and IVP's seed after it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PsiUnit {
    pub system: u32,
    pub ids: Vec<u32>,
    pub check: bool,
    pub movement: i8,
    pub slept: bool,
    pub counter: i16,
    pub seed: u32,
    /// The core's times of last motion and last long motion, the PSI's
    /// time (base, offset each) and the core's position.
    pub last_motion: [f32; 2],
    pub last_long_motion: [f32; 2],
    pub now: [f32; 2],
    pub pos: [f32; 3],
}

/// A kind-10 object (debris, a plain object) as a `debrisview` record reads
/// it (PT48): where its instance is drawn, where its object is, how it
/// moves, and its body's damping.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DebrisView {
    /// Its engine instance (`get_index`), -1 for none.
    pub inst: i32,
    /// That instance's world position, none without an instance.
    pub ipos: Option<[f32; 3]>,
    /// `get_position`.
    pub pos: [f32; 3],
    /// `get_orientation`, in row order.
    pub orient: [f32; 9],
    /// `get_velocity`.
    pub vel: [f32; 3],
    /// The core's `SpeedDamp` and `RotSpeedDamp`, all -1 without a body.
    pub damp: [f32; 4],
}

/// A watched ship's flight as a `shipview` record reads it (PT10): where it
/// is, how it moves, and what it was last told.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShipView {
    /// The ship's id.
    pub id: u32,
    /// `get_position`.
    pub pos: [f32; 3],
    /// `get_orientation`, in row order.
    pub orient: [f32; 9],
    /// `get_velocity`.
    pub vel: [f32; 3],
    /// `PhySys::GetAngularVelocityOS`, zero without a body.
    pub angvel_os: [f32; 3],
    /// `get_throttle`.
    pub throttle: f32,
    /// `get_axis_throttle`.
    pub axis_throttle: [f32; 3],
    /// `get_nudge_vec`.
    pub nudge: [f32; 3],
    /// `get_strafe_dir`.
    pub strafe: i32,
    /// `get_thrust_power`.
    pub thrust_power: f32,
    /// The body's core's movement byte, -1 without a core.
    pub movement: i32,
    /// Its environment's movement-check countdown, -1 without a core.
    pub movement_check: i32,
    /// `IVP_FastRandomFloat`'s seed, 0 without a core.
    pub ivp_seed: u32,
}

/// A player's ship as a `players` record shows it (the port's, Gate G6.2).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerShipView {
    pub id: u32,
    /// The player's connection number on the server.
    pub player: u32,
    /// The name the contact list shows for the ship; none before the list
    /// has shown it, and for the own ship.
    pub name: Option<String>,
    /// The archetype's id.
    pub arch: u32,
    pub pos: [f32; 3],
    /// In row order.
    pub orient: [f32; 9],
    pub vel: [f32; 3],
    /// `get_relative_health` and the shields' ratio, 0 to 1.
    pub hull: f32,
    pub shield: f32,
    /// The ship is on a dock's launch path (`CShip::is_launching`).
    pub launching: bool,
    /// The samples another player's ship has had since it was made, the
    /// newest one's place, its time on its owner's clock (`PhySys::RCSet`)
    /// and the seconds the ship has moved on since; none for a ship that
    /// takes none, as the own one.
    pub sample: Option<(u32, [f32; 3], f64, f64)>,
}

/// What a `players` record shows of the client's objects (the port's, Gate
/// G6.2).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayersView {
    /// The machine's clock in milliseconds since 1970, which two clients on
    /// one machine share.
    pub wall_ms: f64,
    /// Per bucket with objects its number, the objects, and the ids among
    /// them: fewer ids than objects is an object the client has twice.
    pub counts: Vec<[u32; 3]>,
    pub ships: Vec<PlayerShipView>,
}

/// A ship's behaviour manager as an `ai` record reads it (`OracleAi`,
/// PT31).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AiRow {
    /// The ship's id.
    pub id: u32,
    /// What a change is judged on.
    pub key: AiKey,
    /// `BehaviorTimerA`, `BehaviorTimerB`, `BehaviorTimerC`.
    pub timers: [f32; 3],
    /// The ship's throttle.
    pub throttle: f32,
    /// `get_position`.
    pub position: Vector,
    /// `get_velocity`.
    pub velocity: Vector,
    /// `get_target`'s id, 0 for none.
    pub target: u32,
}

/// The fields of an `ai` record whose change writes one between the
/// periodic records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AiKey {
    /// `CurrentBehaviorIndex`, -1 for none.
    pub behavior: i32,
    /// The state graph's id, -1 for none.
    pub state_graph: i32,
    /// `DirectiveStorage`'s three words.
    pub directive: [u32; 3],
    /// `InSightsTargetId`.
    pub in_sights: u32,
    /// The thrust manager's flags (`ai_in`'s `thrust`).
    pub thrust: u32,
    /// Whether any thruster is active.
    pub thrusters: bool,
}

/// The HUD's draw gate as the earlier frames left it (P5.7, PT17): what
/// `OracleHudGate`'s `hudgate` record holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HudGate {
    /// The active space camera's mode name (`SpaceCameraMode::name`), ""
    /// outside space.
    pub camera: &'static str,
    /// The letterbox amount (`GetLetterboxAmount`).
    pub letterbox: f32,
    /// The cursor draw flag (`GetClientMouseCursorDrawFlag`).
    pub cursor: bool,
    /// Whether the HUD's elements were rendered (`HudElementListRender`)
    /// since the last record.
    pub hud: bool,
    /// The target panel's mode (`GetMode(false)`), -1 without the panel.
    pub target: i32,
}

impl OracleScript {
    /// `OracleSceneBegin`: a new space scene's records, drawn in this
    /// frame (the escorts' draw, D1435).
    pub fn scene_begin(&mut self) {
        self.scene.clear();
        self.scene_frame = self.frame;
    }

    /// `OracleSceneRecord`: a record of the current scene.
    pub fn scene_record(&mut self, line: String) {
        self.scene.push(line);
    }

    /// `OracleRoomBegin` (`RoomControlDraw`, PT49): a new set of the room
    /// pass's records, which the next dump writes under a `roomdump` head.
    pub fn room_begin(&mut self) {
        self.room.clear();
        self.room_frame = self.frame;
    }

    /// Whether the room pass was drawn in this frame and no space scene:
    /// the particle draws of the frame are its records then
    /// (`OracleParticleDraw`, D1716).
    #[must_use]
    pub fn room_drawn(&self) -> bool {
        self.room_frame == self.frame && self.scene_frame != self.frame
    }

    /// `OracleRoomRecord`: a record of the current room pass.
    pub fn room_record(&mut self, line: String) {
        self.room.push(line);
    }

    /// The `scenedump` heads and records the dumps wrote.
    #[must_use]
    pub fn scene_dumps(&self) -> &[String] {
        &self.scene_dumps
    }

    /// `Start(script, out)`: the script's lines (each without its line
    /// end) and the `start` record.
    #[must_use]
    pub fn start(script_text: &str, script_path: &str, out_dir: &str) -> Self {
        let script: Vec<String> = script_text
            .split('\n')
            .map(|l| l.trim_end_matches(['\r', '\n']).to_string())
            .collect();
        // `fgets` reads no line after a final line end.
        let script = match script.split_last() {
            Some((last, rest)) if last.is_empty() => rest.to_vec(),
            _ => script,
        };
        let mut s = Self {
            script,
            next_line: 0,
            deferred: None,
            frame: 0,
            time: 0,
            realtime: None,
            label: None,
            wait_until: 0,
            fire_until: 0,
            wait_screen: None,
            wait_flash: None,
            wait_for: None,
            wait_near: None,
            near_since: 0,
            wait_meet: None,
            flash: (0, 0),
            done: false,
            auto_dump: None,
            last_client: u32::MAX,
            last_menu: u32::MAX,
            last_room: u32::MAX,
            dump_count: 0,
            shot_count: 0,
            session: Vec::new(),
            tree: Vec::new(),
            scene: Vec::new(),
            scene_frame: 0,
            room: Vec::new(),
            room_frame: 0,
            scene_dumps: Vec::new(),
            fade: None,
            last_fade: None,
            hud_gate: None,
            last_hud_gate: None,
            destroys: Vec::new(),
            seed: None,
            ai_rows: Vec::new(),
            last_ai: std::collections::BTreeMap::new(),
            ship_watch: std::collections::BTreeMap::new(),
            ship_views: Vec::new(),
            debris_until: 0,
            psi_frames: (0, 0),
            psi_units: Vec::new(),
            body_frames: (0, 0),
            body_rows: Vec::new(),
            buzz_frames: (0, 0),
            buzz_notes: Vec::new(),
            debris_views: Vec::new(),
            players_watch: None,
            players_view: None,
            ai: Vec::new(),
        };
        let mut j = s.head("start");
        j.uint("version", 1)
            .str("script", script_path)
            .str("out", out_dir)
            .uint("lines", u32::try_from(s.script.len()).unwrap_or(u32::MAX))
            .double("frame_seconds", FRAME_SECONDS)
            .uint("seed", RAND_SEED)
            .uint("settle_frames", SETTLE_FRAMES);
        s.session.push(j.finish());
        s
    }

    fn head(&self, rec: &str) -> OracleJson {
        let mut j = OracleJson::new();
        j.uint("frame", self.frame).str("rec", rec);
        j
    }

    /// The name of the last dump, shot or `log` line since the last call,
    /// which names a scene to the tick profile's log (P6.5).
    pub fn take_label(&mut self) -> Option<String> {
        self.label.take()
    }

    /// The frame number: `TickClientFrame` calls so far.
    #[must_use]
    pub fn frame(&self) -> u32 {
        self.frame
    }

    /// The script has ended.
    #[must_use]
    pub fn done(&self) -> bool {
        self.done
    }

    /// The `tree.jsonl` lines so far.
    #[must_use]
    pub fn tree(&self) -> &[String] {
        &self.tree
    }

    /// The labels of the `destroy` lines run since the last call, in order
    /// (`OracleDestroyPending`'s queue): the client hands each to the
    /// server's [`crate::session::Session::oracle_destroy_label`] after the
    /// frame's lines, before the local server's tick, and writes its
    /// answer with [`Self::note_destroy`].
    pub fn take_destroys(&mut self) -> Vec<String> {
        std::mem::take(&mut self.destroys)
    }

    /// The seed of the last `srand` line run since the last call: the
    /// client gives it to the shared `rand` after the frame's lines, before
    /// anything of the frame draws (the C++ seeds as the line runs).
    pub fn take_seed(&mut self) -> Option<u32> {
        self.seed.take()
    }

    /// `OracleDestroyPending`'s `destroy` record: the label and the number
    /// of objects the server destroyed (-1 without a story mission, -2
    /// without the server's command).
    pub fn note_destroy(&mut self, label: &str, count: i32) {
        let mut j = self.head("destroy");
        j.str("label", label).int("count", count);
        self.session.push(j.finish());
    }

    /// `StarSysUpdate`'s `musicscan` record (PT10, oracle
    /// instrumentation): one danger scan, its scanner list's length, the
    /// first hostile's id (0 without one), the danger after it and the
    /// music state before the frame's change.
    pub fn note_music_scan(&mut self, scans: usize, hostile: u32, danger: bool, state: i32) {
        let mut j = self.head("musicscan");
        j.int("scans", i32::try_from(scans).unwrap_or(i32::MAX))
            .uint("hostile", hostile)
            .bool("danger", danger)
            .int("state", state);
        self.session.push(j.finish());
    }

    /// The `session.jsonl` lines so far.
    #[must_use]
    pub fn session(&self) -> &[String] {
        &self.session
    }

    /// `OracleForceDisplayMode`'s `display` record.
    pub fn note_display(&mut self, width: i32, height: i32, color_bits: i32, fullscreen: i32) {
        let mut j = self.head("display");
        j.int("width", width)
            .int("height", height)
            .int("color_bits", color_bits)
            .int("fullscreen", fullscreen);
        self.session.push(j.finish());
    }

    /// `OracleSeedRandom`'s `seed` record, with the server's seed and clock
    /// start (decision O53 (3)).
    pub fn note_seed(&mut self, server_seed: u32, server_clock: f64) {
        let mut j = self.head("seed");
        j.uint("seed", RAND_SEED)
            .uint("server_seed", server_seed)
            .double("server_clock", server_clock);
        self.session.push(j.finish());
    }

    /// `OracleOnIntroConfig`'s `introcfg` record: the path
    /// `LoadIntroConfigFromIni` opened, relative to the working directory
    /// `cwd` ([`run_relative_path`]), and whether it opened.
    pub fn note_intro_config(&mut self, path: &[u8], opened: bool, cwd: Option<&[u8]>) {
        let mut j = self.head("introcfg");
        j.str_bytes("path", run_relative_path(path, cwd))
            .bool("opened", opened);
        self.session.push(j.finish());
    }

    fn last_screen(&mut self, kind: &str) -> Option<&mut u32> {
        match kind {
            "client" => Some(&mut self.last_client),
            "menu" => Some(&mut self.last_menu),
            "room" => Some(&mut self.last_room),
            _ => None,
        }
    }

    /// The fade to black as the client left it before the coming frame:
    /// its level, target and colour.
    pub fn set_fade(&mut self, level: f32, target: f32, colour: [f32; 3]) {
        self.fade = Some([level, target, colour[0], colour[1], colour[2]]);
    }

    /// `OracleFade`: as a frame begins, the fade's `fade` record when it
    /// changed (the first always), in `session.jsonl`.
    fn note_fade(&mut self) {
        let Some(now) = self.fade else {
            return;
        };
        let bits = now.map(f32::to_bits);
        if self.last_fade == Some(bits) {
            return;
        }
        self.last_fade = Some(bits);
        let mut j = self.head("fade");
        j.float("level", now[0])
            .float("target", now[1])
            .float_array("colour", &now[2..]);
        self.session.push(j.finish());
    }

    /// The ships' behaviour managers as the client left them before the
    /// coming frame, in any order.
    pub fn set_ai(&mut self, rows: Vec<AiRow>) {
        self.ai_rows = rows;
    }

    /// `ai.jsonl`'s lines.
    #[must_use]
    pub fn ai(&self) -> &[String] {
        &self.ai
    }

    /// `ai.jsonl`'s lines so far, taken (`OracleRun::spill`).
    pub fn take_ai(&mut self) -> Vec<String> {
        std::mem::take(&mut self.ai)
    }

    /// `OracleAi`: as a frame begins, before the fade, an `ai` record per
    /// ship with a behaviour manager, in id order: every 15 frames, and in
    /// between when its [`AiKey`] changed.
    fn note_ai(&mut self) {
        let mut rows = std::mem::take(&mut self.ai_rows);
        rows.sort_by_key(|r| r.id);
        let periodic = self.frame.is_multiple_of(15);
        for row in rows {
            if !periodic && self.last_ai.get(&row.id) == Some(&row.key) {
                continue;
            }
            self.last_ai.insert(row.id, row.key);
            let k = row.key;
            let mut j = self.head("ai");
            j.uint("id", row.id)
                .int("behavior", k.behavior)
                .int("state_graph", k.state_graph);
            j.begin_array("directive");
            for word in k.directive {
                j.item_uint(word);
            }
            j.end_array();
            j.uint("in_sights", k.in_sights)
                .int("thrust", k.thrust.cast_signed())
                .bool("thrusters", k.thrusters)
                .float("throttle", row.throttle)
                .float_array("timers", &row.timers)
                .float_array("pos", &[row.position.x, row.position.y, row.position.z])
                .float_array("vel", &[row.velocity.x, row.velocity.y, row.velocity.z])
                .uint("target", row.target);
            self.ai.push(j.finish());
        }
    }

    /// The ships the coming frame's `shipview` records watch, in id order.
    #[must_use]
    pub fn watched_ships(&self) -> Vec<u32> {
        let next = self.time + 1;
        self.ship_watch
            .iter()
            .filter(|&(_, &last)| next <= last)
            .map(|(&id, _)| id)
            .collect()
    }

    /// The watched ships as the client left them before the coming frame,
    /// in any order.
    pub fn set_ship_views(&mut self, views: Vec<ShipView>) {
        self.ship_views = views;
    }

    /// `OracleShipViews` (PT10): as a frame begins, after the `ai`
    /// records, a `shipview` record per watched ship the client has, in id
    /// order; a watch past its last frame is dropped.
    fn note_ship_views(&mut self) {
        let time = self.time;
        self.ship_watch.retain(|_, &mut last| time <= last);
        let views = std::mem::take(&mut self.ship_views);
        let ids: Vec<u32> = self.ship_watch.keys().copied().collect();
        for id in ids {
            let Some(v) = views.iter().find(|v| v.id == id) else {
                continue;
            };
            let mut j = self.head("shipview");
            j.uint("id", id)
                .float_array("pos", &v.pos)
                .float_array("orient", &v.orient)
                .float_array("vel", &v.vel)
                .float_array("angvel_os", &v.angvel_os)
                .float("throttle", v.throttle)
                .float_array("axis_throttle", &v.axis_throttle)
                .float_array("nudge", &v.nudge)
                .int("strafe", v.strafe)
                .float("thrust_power", v.thrust_power)
                .int("movement", v.movement)
                .int("movement_check", v.movement_check)
                .uint("ivp_seed", v.ivp_seed);
            self.ai.push(j.finish());
        }
    }

    /// Whether the coming frame's start records the kind-10 objects.
    #[must_use]
    pub fn watching_psi(&self) -> bool {
        self.psi_frames.1 != 0 && self.frame <= self.psi_frames.1
    }

    /// The simulation units' PSIs the previous frame's physics ran, in
    /// order.
    pub fn set_psi_units(&mut self, units: Vec<PsiUnit>) {
        self.psi_units = units;
    }

    /// `OracleSimUnitPsi` (PT10): one `psiunit` record per simulation
    /// unit's PSI of the previous frame's physics, labelled with that
    /// frame, in `ai.jsonl`.
    fn note_psi_units(&mut self) {
        let units = std::mem::take(&mut self.psi_units);
        let frame = self.frame.wrapping_sub(1);
        let (from, until) = self.psi_frames;
        if until == 0 || frame < from || frame > until {
            return;
        }
        for (n, u) in units.into_iter().enumerate() {
            let mut j = OracleJson::new();
            j.uint("frame", frame)
                .str("rec", "psiunit")
                .uint("n", u32::try_from(n).unwrap_or(u32::MAX))
                .uint("system", u.system);
            j.begin_array("ids");
            for id in u.ids {
                j.item_uint(id);
            }
            j.end_array();
            j.bool("check", u.check)
                .int("movement", i32::from(u.movement))
                .bool("slept", u.slept)
                .int("count", i32::from(u.counter))
                .uint("seed", u.seed)
                .float_array("tlm", &u.last_motion)
                .float_array("tllm", &u.last_long_motion)
                .float_array("now", &u.now)
                .float_array("pos", &u.pos);
            self.ai.push(j.finish());
        }
    }

    /// Whether the physics of the frames about to run is noted for `solid`
    /// and `contact` records.
    #[must_use]
    pub fn watching_bodies(&self) -> bool {
        self.body_frames.1 != 0 && self.frame <= self.body_frames.1
    }

    /// The previous frame's collision states and contacts, in order.
    pub fn set_body_rows(&mut self, rows: Vec<BodyRow>) {
        self.body_rows = rows;
    }

    /// `OracleSolid` and `OracleContact` (D87): one `solid` or `contact`
    /// record per note of the previous frame's physics, labelled with that
    /// frame, in `ai.jsonl`.
    fn note_bodies(&mut self) {
        fn object(j: &mut OracleJson, prefix: &str, o: BodyObject) {
            j.int(&format!("{prefix}class"), o.class)
                .uint(&format!("{prefix}id"), o.id)
                .uint(&format!("{prefix}arch"), o.arch);
        }
        let rows = std::mem::take(&mut self.body_rows);
        let frame = self.frame.wrapping_sub(1);
        let (from, until) = self.body_frames;
        if until == 0 || frame < from || frame > until {
            return;
        }
        for row in rows {
            let mut j = OracleJson::new();
            j.uint("frame", frame);
            match row.kind {
                BodyRowKind::Solid {
                    object: o,
                    what,
                    pos,
                } => {
                    j.str("rec", "solid").str(
                        "what",
                        match what {
                            CollisionChange::On => "enable",
                            CollisionChange::Off => "disable",
                            CollisionChange::Waits => "wait",
                            CollisionChange::Solid => "convert",
                        },
                    );
                    object(&mut j, "", o);
                    j.float_array("pos", &pos);
                }
                BodyRowKind::Contact {
                    a,
                    a_part,
                    b,
                    b_part,
                    point,
                    normal,
                    vel,
                } => {
                    j.str("rec", "contact");
                    object(&mut j, "a", a);
                    j.uint("apart", a_part);
                    object(&mut j, "b", b);
                    j.uint("bpart", b_part)
                        .float_array("point", &point)
                        .float_array("normal", &normal)
                        .float_array("vel", &vel);
                }
            }
            j.uint("system", row.system);
            self.ai.push(j.finish());
        }
    }

    /// Whether the attack runs' ticks of the frames about to run are noted
    /// for `buzz` records.
    #[must_use]
    pub fn watching_buzz(&self) -> bool {
        self.buzz_frames.1 != 0 && self.frame <= self.buzz_frames.1
    }

    /// The previous frame's ticks of the attack runs, in order.
    pub fn set_buzz_notes(&mut self, notes: Vec<BuzzNote>) {
        self.buzz_notes = notes;
    }

    /// `OracleBuzz`: one `buzz` record per tick of an attack run in the
    /// previous frame, labelled with that frame, in `ai.jsonl`.
    fn note_buzz(&mut self) {
        let notes = std::mem::take(&mut self.buzz_notes);
        let frame = self.frame.wrapping_sub(1);
        let (from, until) = self.buzz_frames;
        if until == 0 || frame < from || frame > until {
            return;
        }
        for n in notes {
            let mut j = OracleJson::new();
            j.uint("frame", frame)
                .str("rec", "buzz")
                .uint("id", n.id)
                .uint("target", n.target)
                .str("graph", &String::from_utf8_lossy(&n.graph))
                .float("dt", n.dt)
                .int("from", n.state_in)
                .int("state", n.state)
                .int("style", n.style)
                .int("pass_style", n.pass_style)
                .int("result", n.result)
                .bool("fast", n.fast)
                .float("turn_distance", n.turn_distance)
                .float("pass_distance", n.pass_distance)
                .float("away", n.away)
                .float("distance", n.distance)
                .float("angle", n.angle)
                .float_array("own", &n.own.0.to_words())
                .float("own_radius", n.own.1)
                .float_array("other", &n.other.0.to_words())
                .float("other_radius", n.other.1)
                .float_array("own_at", &n.own_at.to_words())
                .float_array("other_at", &n.other_at.to_words())
                .float_array("head", &n.head);
            self.ai.push(j.finish());
        }
    }

    /// Whether the coming frame's start records the players' ships.
    #[must_use]
    pub fn watching_players(&self) -> bool {
        self.players_watch
            .as_ref()
            .is_some_and(|&(_, last)| self.time < last)
    }

    /// The client's objects as it left them before the coming frame.
    pub fn set_players_view(&mut self, view: PlayersView) {
        self.players_view = Some(view);
    }

    /// The port's `players` record (Gate G6.2), one a frame in `ai.jsonl`
    /// while a `players` line lasts.
    fn note_players(&mut self) {
        let view = self.players_view.take();
        let time = self.time;
        let Some((label, _)) = self.players_watch.clone().filter(|w| time <= w.1) else {
            self.players_watch = None;
            return;
        };
        let Some(view) = view else {
            return;
        };
        let mut j = self.head("players");
        j.str("label", &label).double("wall", view.wall_ms);
        j.begin_array("counts");
        for count in view.counts {
            for n in count {
                j.item_uint(n);
            }
        }
        j.end_array();
        j.uint("ships", u32::try_from(view.ships.len()).unwrap_or(u32::MAX));
        self.ai.push(j.finish());
        for v in view.ships {
            let mut j = self.head("playership");
            j.str("label", &label)
                .double("wall", view.wall_ms)
                .uint("id", v.id)
                .uint("player", v.player)
                .uint("arch", v.arch);
            match &v.name {
                Some(name) => j.str("name", name),
                None => j.null("name"),
            };
            j.float_array("pos", &v.pos)
                .float_array("orient", &v.orient)
                .float_array("vel", &v.vel)
                .float("hull", v.hull)
                .float("shield", v.shield)
                .bool("launching", v.launching);
            if let Some((count, place, time, since)) = v.sample {
                j.uint("samples", count)
                    .float_array("sample", &place)
                    .double("time", time)
                    .double("since", since);
            }
            self.ai.push(j.finish());
        }
    }

    pub fn watching_debris(&self) -> bool {
        self.debris_until != 0 && self.time < self.debris_until
    }

    /// The kind-10 objects as the client left them before the coming
    /// frame, in link order.
    pub fn set_debris_views(&mut self, views: Vec<DebrisView>) {
        self.debris_views = views;
    }

    /// `OracleDebrisViews` (PT48): as a frame begins, after the
    /// `shipview` records, a `debrisview` record per kind-10 object.
    fn note_debris_views(&mut self) {
        let views = std::mem::take(&mut self.debris_views);
        if self.debris_until == 0 || self.time > self.debris_until {
            return;
        }
        for v in views {
            let mut j = self.head("debrisview");
            j.int("inst", v.inst);
            if let Some(ipos) = v.ipos {
                j.float_array("ipos", &ipos);
            }
            j.float_array("pos", &v.pos)
                .float_array("orient", &v.orient)
                .float_array("vel", &v.vel)
                .float_array("damp", &v.damp);
            self.ai.push(j.finish());
        }
    }

    /// The HUD's draw gate as the client left it before the coming frame.
    pub fn set_hud_gate(&mut self, gate: HudGate) {
        self.hud_gate = Some(gate);
    }

    /// `OracleHudGate`: as a frame begins, after the fade, the HUD's draw
    /// gate's `hudgate` record when it changed (the first always), in
    /// `session.jsonl`.
    fn note_hud_gate(&mut self) {
        let Some(g) = self.hud_gate else {
            return;
        };
        let now = (g.camera, g.letterbox.to_bits(), g.cursor, g.hud, g.target);
        if self.last_hud_gate == Some(now) {
            return;
        }
        self.last_hud_gate = Some(now);
        let mut j = self.head("hudgate");
        j.str("camera", g.camera)
            .float("letterbox", g.letterbox)
            .bool("cursor", g.cursor)
            .bool("hud", g.hud)
            .int("target", g.target);
        self.session.push(j.finish());
    }

    /// `OracleNoteScreen(kind, id)`: the screen change logged; its dump due
    /// 30 frames later, replacing a pending one.
    pub fn note_screen(&mut self, kind: &str, id: u32) {
        if let Some(last) = self.last_screen(kind) {
            *last = id;
        }
        let mut j = self.head("screen");
        j.str("kind", kind).uint("id", id);
        self.session.push(j.finish());
        self.auto_dump = Some((self.time + SETTLE_FRAMES, format!("{kind}-{id}")));
    }

    /// `OracleNoteNebulaFlash`: this frame lit a nebula's lightning light,
    /// its colour's brightest byte `byte`.
    pub fn note_nebula_flash(&mut self, byte: u8) {
        self.flash = (self.frame, byte);
    }

    /// The port's own `window` record: the desktop gave the window the
    /// keyboard focus or took it, or made the program active or inactive,
    /// between the frame named and the next. No comparison reads it: it is
    /// there to tell a run that another program disturbed.
    pub fn note_window(&mut self, event: &WindowEvent) {
        let what = match event {
            WindowEvent::FocusGained => "focus",
            WindowEvent::FocusLost => "focus-lost",
            WindowEvent::Activated(true) => "active",
            WindowEvent::Activated(false) => "inactive",
            _ => return,
        };
        let mut j = self.head("window");
        j.str("event", what);
        self.session.push(j.finish());
    }

    /// `Dump(label, tree, shot, cause)`.
    fn dump(
        &mut self,
        host: &mut dyn OracleHost,
        label: &str,
        tree: bool,
        shot: bool,
        cause: &str,
    ) {
        self.dump_count += 1;
        self.label = Some(label.to_string());
        let dump = self.dump_count;
        let mut shot_name = String::new();
        if shot {
            self.shot_count += 1;
            let name = format!("shot_{:04}_{}.bmp", self.shot_count, sanitize_label(label));
            if host.take_shot(&name) {
                shot_name = name;
            }
        }
        let buttons = if tree {
            self.write_tree(host, dump, label, &shot_name)
        } else {
            Vec::new()
        };
        // The space scene the screenshot shows: the last scene's records
        // under a head that names the dump.
        if !self.scene.is_empty() {
            let mut j = self.head("scenedump");
            j.uint("dump", dump)
                .str("label", label)
                .uint("drawn", self.scene_frame)
                .uint(
                    "records",
                    u32::try_from(self.scene.len()).unwrap_or(u32::MAX),
                );
            self.scene_dumps.push(j.finish());
            self.scene_dumps.extend(self.scene.iter().cloned());
        }
        // The room the screenshot shows: the last room pass's records
        // (PT49).
        if !self.room.is_empty() {
            let mut j = self.head("roomdump");
            j.uint("dump", dump)
                .str("label", label)
                .uint("drawn", self.room_frame)
                .uint(
                    "records",
                    u32::try_from(self.room.len()).unwrap_or(u32::MAX),
                );
            self.scene_dumps.push(j.finish());
            self.scene_dumps.extend(self.room.iter().cloned());
        }
        let mut j = self.head("dump");
        j.uint("dump", dump)
            .str("cause", cause)
            .str("label", label)
            .bool("tree", tree);
        if shot {
            j.str("shot", &shot_name);
        } else {
            j.null("shot");
        }
        self.session.push(j.finish());
        if tree {
            self.write_buttons(host, dump, &buttons);
        }
    }

    /// `WriteButtons(dump)` (D2034): the software cursor, then each
    /// button's state, after a tree dump's record.
    fn write_buttons(&mut self, host: &mut dyn OracleHost, dump: u32, buttons: &[ButtonState]) {
        let mut j = self.head("cursor");
        j.uint("dump", dump);
        match host.cursor() {
            Some((x, y)) => j.int("x", x).int("y", y),
            None => j.null("x").null("y"),
        };
        self.session.push(j.finish());
        for b in buttons {
            let mut j = self.head("button");
            j.uint("dump", dump);
            super::tree::button_fields(&mut j, b);
            self.session.push(j.finish());
        }
    }

    /// `WriteTree(dump, label, shot)`: the head with the latest screens,
    /// then the host's nodes; the buttons' states for the session.
    fn write_tree(
        &mut self,
        host: &mut dyn OracleHost,
        dump: u32,
        label: &str,
        shot: &str,
    ) -> Vec<ButtonState> {
        let nodes = host.tree(dump);
        let mut j = self.head("dump");
        j.uint("dump", dump)
            .str("label", label)
            .int("client", self.last_client.cast_signed())
            .int("menu", self.last_menu.cast_signed())
            .uint("room", self.last_room);
        if shot.is_empty() {
            j.null("shot");
        } else {
            j.str("shot", shot);
        }
        j.uint("roots", nodes.roots).uint(
            "nodes",
            u32::try_from(nodes.nodes.len()).unwrap_or(u32::MAX),
        );
        self.tree.push(j.finish());
        self.tree.extend(nodes.nodes);
        nodes.buttons
    }

    /// `Quit(why)`: the script ends and the client enters state 1.
    fn quit(&mut self, host: &mut dyn OracleHost, why: &str) {
        self.done = true;
        host.set_pending_state(1);
        let mut j = self.head("quit");
        j.str("why", why);
        self.session.push(j.finish());
    }

    /// `Execute(command, rest)`: true when the line ran; the note says why
    /// not.
    fn execute(
        &mut self,
        host: &mut dyn OracleHost,
        command: &str,
        rest: &str,
    ) -> Result<String, String> {
        match command {
            "wait" => {
                let frames = parse_unsigned(rest).ok_or("bad frame count")?;
                self.wait_until = self.time.wrapping_add(frames);
            }
            "waitscreen" => {
                let (kind, tail) = first_word(rest);
                let (id, frames) = first_word(tail);
                let usage = || "usage: waitscreen client|menu|room <id> <frames>".to_string();
                if self.last_screen(kind).is_none() {
                    return Err(usage());
                }
                let id = parse_unsigned(id).ok_or_else(usage)?;
                let frames = parse_unsigned(frames).ok_or_else(usage)?;
                self.wait_screen = Some((
                    kind.to_string(),
                    id,
                    self.time.wrapping_add(frames),
                    self.next_line,
                ));
            }
            // D1724: a frame's tick, whatever was waited for before.
            "waitframe" => {
                self.wait_until = parse_unsigned(rest).ok_or("usage: waitframe <frame>")?;
            }
            // D1724: a nebula's lightning, for the next line's dump.
            "waitflash" => {
                let frames = parse_unsigned(rest).ok_or("usage: waitflash <frames>")?;
                self.wait_flash = Some((self.time.wrapping_add(frames), self.next_line));
            }
            // Port only: the client's frames take their real time.
            "realtime" => {
                self.realtime = Some(0.0);
                host.realtime();
            }
            // Gate G6.2: two clients' scripts wait for each other.
            "waitfor" => {
                let usage = || "usage: waitfor <target> <frames>".to_string();
                let (target, frames) = rest.rsplit_once(' ').ok_or_else(usage)?;
                let frames = parse_unsigned(frames).ok_or_else(usage)?;
                let target = trim(target).to_owned();
                self.wait_for = Some((target, self.time.wrapping_add(frames), self.next_line));
            }
            "waitnear" => {
                let usage = || "usage: waitnear <nickname> <metres> <frames>".to_string();
                let words: Vec<&str> = rest.split_ascii_whitespace().collect();
                let [name, metres, frames] = words[..] else {
                    return Err(usage());
                };
                let metres = parse_unsigned(metres).ok_or_else(usage)?;
                let frames = parse_unsigned(frames).ok_or_else(usage)?;
                self.near_since = self.frame;
                self.wait_near = Some((
                    neuron_core::id::create_id(name.as_bytes()),
                    f64::from(metres),
                    self.time.wrapping_add(frames),
                    self.next_line,
                ));
            }
            "meet" => {
                let usage = || "usage: meet <label> <frames>".to_string();
                let (label, frames) = first_word(rest);
                let frames = parse_unsigned(frames).ok_or_else(usage)?;
                let label = sanitize_label(label);
                host.meet(&label).ok_or("nowhere to meet")?;
                self.wait_meet = Some((label, self.time.wrapping_add(frames), self.next_line));
            }
            "dump" => self.dump(host, rest, true, true, "script"),
            "tree" => self.dump(host, rest, true, false, "script"),
            "shot" => self.dump(host, rest, false, true, "script"),
            // PT4: the last space scene's records alone.
            "scene" => self.dump(host, rest, false, false, "script"),
            "objview" => {
                // `DoObjView(label)` (PT5): one record per client object of
                // buckets 7, 9 and 10, into the layout stream.
                for o in host.obj_views() {
                    let mut j = self.head("objview");
                    j.str("label", rest)
                        .uint("bucket", o.bucket)
                        .uint("id", o.id)
                        .uint("arch", o.arch)
                        .float_array("pos", &o.pos)
                        .float_array("orient", &o.orient);
                    self.scene_dumps.push(j.finish());
                }
            }
            "contactview" => {
                // `DoContactView(label)` (PT82): one record per client
                // ship, its cached attitude class towards the player and its
                // attitude now, into the layout stream.
                for c in host.contact_views() {
                    let mut j = self.head("contactview");
                    j.str("label", rest)
                        .uint("id", c.id)
                        .int("cached", c.cached)
                        .int("countdown", c.countdown);
                    match c.attitude {
                        Some(a) => j.float("attitude", a),
                        None => j.null("attitude"),
                    };
                    self.scene_dumps.push(j.finish());
                }
                // the contact list's entries in its order (PT82).
                for e in host.contact_entries() {
                    let mut j = self.head("contactentry");
                    j.str("label", rest)
                        .int("row", e.row)
                        .int("kind", e.kind)
                        .uint("id", e.id)
                        .float("distance", e.distance);
                    self.scene_dumps.push(j.finish());
                }
            }
            "roomview" => {
                // `DoRoomView(label)` (PT4): the camera pool's active slot
                // and the player ship's instance, into the layout stream.
                let view = host.room_view().unwrap_or(RoomView {
                    slot: -1,
                    ..RoomView::default()
                });
                let mut j = self.head("roomview");
                j.str("label", rest).int("slot", view.slot);
                if let Some((pos, orient, fov)) = view.camera {
                    j.float_array("cpos", &pos)
                        .float_array("corient", &orient)
                        .float("fov", fov);
                }
                if let Some((pos, orient)) = view.ship {
                    j.float_array("ipos", &pos).float_array("iorient", &orient);
                }
                j.begin_array("clocks");
                for &clock in &view.clocks {
                    j.item_int(clock);
                }
                j.end_array();
                self.scene_dumps.push(j.finish());
            }
            // PT81: the software cursor at a surface pixel.
            "cursor" => {
                const USAGE: &str = "usage: cursor <x> <y>";
                let (x, y) = first_word(rest);
                let x = parse_unsigned(x).ok_or(USAGE)?;
                let y = parse_unsigned(y).ok_or(USAGE)?;
                return host.set_cursor(x.cast_signed(), y.cast_signed());
            }
            "command" => {
                let result = host.command(rest);
                // `DoCommand` writes its gates before the command's script
                // record.
                if result.is_ok()
                    && let Some(g) = host.take_cmd_gates()
                {
                    let mut j = self.head("cmdgates");
                    j.uint("id", g.id)
                        .bool("nnscreen", g.nn_screen)
                        .int("cursor", g.cursor)
                        .bool("paused", g.paused)
                        .bool("transition", g.transition)
                        .bool("pickblocked", g.pick_blocked)
                        .bool("focus", g.focus)
                        .bool("navmapreq", g.navmap_requested);
                    self.session.push(j.finish());
                }
                return result;
            }
            "key" => return host.key(rest),
            "click" => return host.click(rest),
            "clickat" => return host.click_at(rest),
            "clickchar" => return host.click_char(rest),
            "charpos" => return host.char_pos(),
            "row" => return host.row(rest),
            "fire" => {
                // The port's only (Gate G6.2): held for a time, so that the
                // guns fire as fast as they load at any frame rate.
                if let Some(held) = rest.strip_prefix("target ") {
                    const USAGE: &str = "usage: fire target [frames]";
                    let frames = parse_unsigned(trim(held)).ok_or(USAGE)?;
                    self.fire_until = self.time.saturating_add(frames);
                    return host.fire("target");
                }
                return host.fire(rest);
            }
            "rock" => return host.rock(rest),
            "select" => {
                if rest.is_empty() {
                    return Err("usage: select <nickname>".into());
                }
                return host.select(rest);
            }
            // PT10: the label waits for the end of `OracleFrameTick`, where
            // the client hands it to the server.
            "destroy" => {
                if rest.is_empty() {
                    return Err("usage: destroy <label>".into());
                }
                self.destroys.push(rest.to_string());
            }
            // PT10: the ship is recorded from the next frame on.
            "shipview" => {
                const USAGE: &str = "usage: shipview <id> [frames]";
                let (id, frames) = rest
                    .split_once(' ')
                    .map_or((rest, ""), |(a, b)| (a, b.trim_start()));
                // PT81: `player` is the player's ship as the line runs.
                let player = id == "player";
                let id = if player {
                    host.player_ship_id().unwrap_or(0)
                } else {
                    parse_unsigned(id).ok_or(USAGE)?
                };
                let frames = if frames.is_empty() {
                    1
                } else {
                    parse_unsigned(frames).ok_or(USAGE)?
                };
                self.ship_watch.insert(id, self.time.wrapping_add(frames));
                if player {
                    return Ok(format!("id={id}"));
                }
            }
            // PT48: recorded from the next frame on.
            "debrisview" => {
                let frames = if rest.is_empty() {
                    1
                } else {
                    parse_unsigned(rest).ok_or("usage: debrisview [frames]")?
                };
                self.debris_until = self.time.wrapping_add(frames);
            }
            // The port's (Gate G6.2): recorded from the next frame on.
            "players" => {
                const USAGE: &str = "usage: players <label> [frames]";
                let (label, frames) = first_word(rest);
                if label.is_empty() {
                    return Err(USAGE.into());
                }
                let frames = if frames.is_empty() {
                    1
                } else {
                    parse_unsigned(frames).ok_or(USAGE)?
                };
                self.players_watch = Some((label.into(), self.time.wrapping_add(frames)));
            }
            // PT10: the simulation units' PSIs of the next `frames` frames.
            "psitrace" => {
                let frames = parse_unsigned(rest).ok_or("usage: psitrace <frames>")?;
                self.psi_frames = (self.frame.wrapping_add(1), self.frame.wrapping_add(frames));
            }
            // D87: the bodies' collision states and contacts of the next
            // `frames` frames.
            "solidtrace" => {
                let frames = parse_unsigned(rest).ok_or("usage: solidtrace <frames>")?;
                self.body_frames = (self.frame.wrapping_add(1), self.frame.wrapping_add(frames));
            }
            // The attack runs' ticks of the next `frames` frames.
            "buzztrace" => {
                let frames = parse_unsigned(rest).ok_or("usage: buzztrace <frames>")?;
                self.buzz_frames = (self.frame.wrapping_add(1), self.frame.wrapping_add(frames));
            }
            "state" => host.set_pending_state(parse_unsigned(rest).ok_or("bad state id")?),
            // D1425: the client seeds its `rand` after the frame's lines.
            "srand" => {
                self.seed = Some(parse_unsigned(rest).ok_or("usage: srand <seed>")?);
            }
            // Read before the first frame ([`Self::display`]).
            "display" => {}
            "log" => self.label = Some(rest.to_string()),
            "quit" => self.quit(host, "script"),
            _ => return Err("unknown command".into()),
        }
        Ok(String::new())
    }

    /// `RunScript`: lines until one waits or the script ends.
    fn run(&mut self, host: &mut dyn OracleHost) {
        while !self.done {
            if self.time < self.wait_until {
                return;
            }
            if let Some((kind, id, deadline, line)) = self.wait_screen.clone() {
                let matched = self.last_screen(&kind).is_some_and(|last| *last == id);
                if !matched && self.time < deadline {
                    return;
                }
                self.wait_screen = None;
                let mut j = self.head("waitscreen");
                j.uint("line", u32::try_from(line).unwrap_or(u32::MAX))
                    .str("result", if matched { "matched" } else { "timeout" });
                self.session.push(j.finish());
            }
            if let Some((deadline, line)) = self.wait_flash {
                let (at, byte) = self.flash;
                let byte = if at.wrapping_add(1) == self.frame {
                    byte
                } else {
                    0
                };
                let lit = byte >= FLASH_BYTE;
                if !lit && self.time < deadline {
                    return;
                }
                self.wait_flash = None;
                let mut j = self.head("waitflash");
                j.uint("line", u32::try_from(line).unwrap_or(u32::MAX))
                    .str("result", if lit { "lit" } else { "timeout" })
                    .uint("byte", u32::from(byte));
                self.session.push(j.finish());
            }
            if let Some((target, deadline, line)) = self.wait_for.clone() {
                let shown = host.shown(&target);
                if !shown && self.time < deadline {
                    return;
                }
                self.wait_for = None;
                self.waited("waitfor", line, if shown { "shown" } else { "timeout" });
            }
            if let Some((_, metres, deadline, line)) = self.wait_near {
                if self.near_since == self.frame {
                    return;
                }
                let distance = host.distance();
                let near = distance.is_some_and(|d| d <= metres);
                if !near && self.time < deadline {
                    return;
                }
                self.wait_near = None;
                let mut j = self.head("waitnear");
                j.uint("line", u32::try_from(line).unwrap_or(u32::MAX))
                    .str("result", if near { "near" } else { "timeout" });
                match distance {
                    Some(d) => j.int("metres", neuron_core::num::trunc_to_i32(d)),
                    None => j.null("metres"),
                };
                self.session.push(j.finish());
            }
            if let Some((label, deadline, line)) = self.wait_meet.clone() {
                let met = host.meet(&label).unwrap_or(0) >= MEET_CLIENTS;
                if !met && self.time < deadline {
                    return;
                }
                self.wait_meet = None;
                self.waited("meet", line, if met { "met" } else { "timeout" });
            }
            let Some(line) = self.script.get(self.next_line).cloned() else {
                self.quit(host, "end of script");
                return;
            };
            self.next_line += 1;
            let text = trim(&line);
            if text.is_empty() || text.starts_with('#') {
                continue;
            }
            let (command, rest) = first_word(text);
            let modal_before = host.prompt_modal();
            let result = self.execute(host, command, rest);
            host.after_line();
            // A line whose call raised a prompt's modal loop does not return
            // until the loop ends: the next lines run under the prompt, in
            // the loop's frames.
            if !modal_before && host.prompt_modal() {
                self.deferred = Some((self.next_line, text.to_owned(), result));
                return;
            }
            self.push_line(self.next_line, text, &result);
        }
    }

    /// The record of a wait that ended.
    fn waited(&mut self, what: &str, line: usize, result: &str) {
        let mut j = self.head(what);
        j.uint("line", u32::try_from(line).unwrap_or(u32::MAX))
            .str("result", result);
        self.session.push(j.finish());
    }

    /// The object a `waitnear` line waits to come near to.
    #[must_use]
    pub fn near_wanted(&self) -> Option<u32> {
        self.wait_near.map(|w| w.0)
    }

    /// A line's `script` record.
    fn push_line(&mut self, line: usize, text: &str, result: &Result<String, String>) {
        let mut j = self.head("script");
        j.uint("line", u32::try_from(line).unwrap_or(u32::MAX))
            .str("text", text)
            .bool("ok", result.is_ok());
        let (Ok(note) | Err(note)) = result;
        if !note.is_empty() {
            j.str("note", note);
        }
        self.session.push(j.finish());
    }

    /// The modal loop a line raised has ended: the line returns, its record
    /// is written at this frame, and the frame's script goes on
    /// (`RunScript`'s loop after the call).
    pub fn resume_after_modal(&mut self, host: &mut dyn OracleHost) {
        let Some((line, text, result)) = self.deferred.take() else {
            return;
        };
        self.push_line(line, &text, &result);
        self.run(host);
    }

    /// Whether a dump may take a screenshot in one of the next `frames`
    /// ticks (port only, D1295): the screen dump due by then, or a `dump`
    /// or `shot` line the script may reach by then. Conservative: a
    /// pending `waitscreen` may match at the next tick, and the lines a
    /// `wait` does not hold back run as early as they can. A screenshot
    /// reads the frame drawn before its tick, so the client draws a frame
    /// only when this is true.
    #[must_use]
    pub fn shot_within(&self, frames: u32) -> bool {
        // After `realtime` a slow frame counts for several.
        let frames = if self.realtime.is_some() {
            frames.saturating_mul(SLOW_FRAME)
        } else {
            frames
        };
        let last = self.time.saturating_add(frames);
        if self.auto_dump.as_ref().is_some_and(|(due, _)| *due <= last) {
            return true;
        }
        if self.done {
            return false;
        }
        // The tick at which the next line may run at the earliest.
        let mut at = self.time.saturating_add(1).max(self.wait_until);
        for line in self.script.iter().skip(self.next_line) {
            if at > last {
                return false;
            }
            let text = trim(line);
            if text.is_empty() || text.starts_with('#') {
                continue;
            }
            let (command, rest) = first_word(text);
            match command {
                "dump" | "shot" | "scene" => return true,
                "wait" => {
                    if let Some(n) = parse_unsigned(rest) {
                        at = at.saturating_add(n);
                    }
                }
                "waitframe" => {
                    if let Some(n) = parse_unsigned(rest) {
                        at = at.max(n);
                    }
                }
                "quit" => return false,
                _ => {}
            }
        }
        false
    }

    /// The size of the script's `display <width> <height>` line, which the
    /// client reads before its first frame.
    #[must_use]
    pub fn display(&self) -> Option<(u32, u32)> {
        let size = self.script.iter().find_map(|line| {
            let (word, rest) = first_word(line.trim());
            (word == "display").then_some(rest)
        })?;
        let (width, height) = first_word(size);
        Some((parse_unsigned(width)?, parse_unsigned(height)?))
    }

    /// Whether a line with `command` comes before the script's next wait
    /// (the client prepares what such a line reads only then).
    #[must_use]
    pub fn upcoming(&self, command: &str) -> bool {
        for line in self.script.iter().skip(self.next_line) {
            let (word, _) = first_word(line.trim());
            if word == command {
                return true;
            }
            if matches!(
                word,
                "wait"
                    | "waitframe"
                    | "waitscreen"
                    | "waitflash"
                    | "waitfor"
                    | "waitnear"
                    | "meet"
                    | "quit"
            ) {
                return false;
            }
        }
        false
    }

    /// The waits' time for this frame: one more, or after `realtime` the
    /// whole thirtieths of a second the frame's time completes.
    fn count_time(&mut self, host: &mut dyn OracleHost) {
        let Some(rest) = self.realtime else {
            self.time = self.frame;
            return;
        };
        let passed = rest + host.frame_seconds() / FRAME_SECONDS;
        self.realtime = Some(passed.fract());
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let whole = passed as u32;
        self.time = self.time.saturating_add(whole);
    }

    /// `OracleFrameTick`: the frame counted, a due screen dump, then the
    /// script.
    pub fn frame_tick(&mut self, host: &mut dyn OracleHost) {
        self.frame += 1;
        self.count_time(host);
        super::trace::set_frame(self.frame);
        self.note_ai();
        self.note_ship_views();
        self.note_debris_views();
        self.note_players();
        self.note_psi_units();
        self.note_bodies();
        self.note_buzz();
        self.note_fade();
        self.note_hud_gate();
        if let Some((due, label)) = self.auto_dump.clone()
            && self.time >= due
        {
            self.auto_dump = None;
            self.dump(host, &label, true, true, "screen");
        }
        if self.time < self.fire_until {
            let _ = host.fire("target");
        }
        self.run(host);
    }
}

/// `OracleParseCommandLine`: `+oracle` as a whole token in any case, then
/// the script and output paths. `None` without it; `Err` when a path is
/// missing (the C++ ends with exit code 3).
pub fn parse_command_line<S: AsRef<str>>(tokens: &[S]) -> Option<Result<(String, String), ()>> {
    let at = tokens
        .iter()
        .position(|t| t.as_ref().eq_ignore_ascii_case("+oracle"))?;
    match (tokens.get(at + 1), tokens.get(at + 2)) {
        (Some(script), Some(out)) => {
            Some(Ok((script.as_ref().to_string(), out.as_ref().to_string())))
        }
        _ => Some(Err(())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u32, behavior: i32, throttle: f32) -> AiRow {
        AiRow {
            id,
            key: AiKey {
                behavior,
                state_graph: 2,
                directive: [0, 0, 15],
                in_sights: 0,
                thrust: 4,
                thrusters: false,
            },
            timers: [1.0, 0.0, 0.0],
            throttle,
            position: Vector::new(1.0, 0.0, 0.0),
            velocity: Vector::ZERO,
            target: 0,
        }
    }

    /// Every ship at the first frame, in id order; then only a ship whose
    /// key changed (a throttle alone does not count) until the 15th frame,
    /// which writes every ship again.
    #[test]
    fn ai_records_come_on_change_and_every_15_frames() {
        let mut s = OracleScript::start("wait 100\n", "t.txt", "out");
        let mut host = Host::default();
        s.set_ai(vec![row(16, 6, 1.0), row(15, 6, 1.0)]);
        s.frame_tick(&mut host);
        assert_eq!(s.ai().len(), 2);
        assert!(s.ai()[0].contains("\"id\":15"), "{}", s.ai()[0]);
        assert_eq!(
            s.ai()[1],
            r#"{"frame":1,"rec":"ai","id":16,"behavior":6,"state_graph":2,"directive":[0,0,15],"in_sights":0,"thrust":4,"thrusters":false,"throttle":"3f800000","timers":["3f800000","00000000","00000000"],"pos":["3f800000","00000000","00000000"],"vel":["00000000","00000000","00000000"],"target":0}"#
        );
        for frame in 2..15 {
            let behavior = if frame == 5 { 7 } else { 6 };
            s.set_ai(vec![row(15, 6, 0.5), row(16, behavior, 1.0)]);
            s.frame_tick(&mut host);
        }
        // Frame 5's new behaviour of 16, then frame 6's return to 6.
        assert_eq!(s.ai().len(), 4);
        s.set_ai(vec![row(15, 6, 0.5), row(16, 6, 1.0)]);
        s.frame_tick(&mut host);
        assert_eq!(s.ai().len(), 6, "frame 15 writes every ship");
    }

    /// PT10: `shipview <id> <frames>` records the ship as each of the next
    /// frames begins, after the `ai` records, and then stops; a bad line
    /// is refused.
    #[test]
    fn shipview_records_the_watched_ship_for_its_frames() {
        let mut s = OracleScript::start("shipview 0x16 2\nshipview x\nwait 100\n", "t.txt", "out");
        let mut host = Host::default();
        let view = |id| ShipView {
            id,
            pos: [1.0, 0.0, 0.0],
            orient: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            strafe: 2,
            throttle: 1.0,
            ..ShipView::default()
        };
        assert!(s.watched_ships().is_empty());
        s.frame_tick(&mut host);
        assert!(s.ai().is_empty(), "the line's own frame has begun");
        assert_eq!(s.watched_ships(), [0x16]);
        for _ in 0..3 {
            s.set_ship_views(vec![view(5), view(0x16)]);
            s.frame_tick(&mut host);
        }
        assert_eq!(s.ai().len(), 2, "{:?}", s.ai());
        assert_eq!(
            s.ai()[0],
            r#"{"frame":2,"rec":"shipview","id":22,"pos":["3f800000","00000000","00000000"],"orient":["3f800000","00000000","00000000","00000000","3f800000","00000000","00000000","00000000","3f800000"],"vel":["00000000","00000000","00000000"],"angvel_os":["00000000","00000000","00000000"],"throttle":"3f800000","axis_throttle":["00000000","00000000","00000000"],"nudge":["00000000","00000000","00000000"],"strafe":2,"thrust_power":"00000000","movement":0,"movement_check":0,"ivp_seed":0}"#
        );
        assert!(s.ai()[1].starts_with(r#"{"frame":3,"rec":"shipview","id":22,"#));
        assert!(s.watched_ships().is_empty());
        assert!(
            s.session().iter().any(|l| l.contains("usage: shipview")),
            "{:?}",
            s.session()
        );
    }

    /// PT48: `debrisview <frames>` records every kind-10 object the client
    /// hands over as each of the next frames begins, then stops.
    #[test]
    fn debrisview_records_the_kind_10_objects_for_its_frames() {
        let mut s = OracleScript::start("debrisview 2\nwait 100\n", "t.txt", "out");
        let mut host = Host::default();
        let view = |inst| DebrisView {
            inst,
            ipos: (inst >= 0).then_some([1.0, 0.0, 0.0]),
            damp: [-1.0; 4],
            ..DebrisView::default()
        };
        assert!(!s.watching_debris());
        s.frame_tick(&mut host);
        assert!(s.watching_debris());
        for _ in 0..3 {
            s.set_debris_views(vec![view(7), view(-1)]);
            s.frame_tick(&mut host);
        }
        assert_eq!(s.ai().len(), 4, "{:?}", s.ai());
        assert_eq!(
            s.ai()[0],
            r#"{"frame":2,"rec":"debrisview","inst":7,"ipos":["3f800000","00000000","00000000"],"pos":["00000000","00000000","00000000"],"orient":["00000000","00000000","00000000","00000000","00000000","00000000","00000000","00000000","00000000"],"vel":["00000000","00000000","00000000"],"damp":["bf800000","bf800000","bf800000","bf800000"]}"#
        );
        assert!(!s.ai()[1].contains("ipos"), "no instance: {}", s.ai()[1]);
        assert!(!s.watching_debris());
    }

    /// G6.2: `players <label> <frames>` records the players' ships and the
    /// object counts as each of the next frames begins, then stops.
    /// After `realtime` a wait's thirtieths follow the frames' time: three a
    /// frame at a tenth of a second, and a part left over counts later.
    #[test]
    fn realtime_waits_by_the_frames_time() {
        struct Slow(f64, u32);
        impl OracleHost for Slow {
            fn realtime(&mut self) {
                self.1 += 1;
            }
            fn frame_seconds(&mut self) -> f64 {
                self.0
            }
            fn take_shot(&mut self, _: &str) -> bool {
                true
            }
            fn tree(&mut self, _: u32) -> TreeDump {
                TreeDump::default()
            }
            fn command(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn key(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn click(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn set_pending_state(&mut self, _: u32) {}
        }
        let text = "wait 2\nrealtime\nwait 9\nlog a\nwait 3\nlog b\nwait 60\nshot c\n";
        let mut s = OracleScript::start(text, "s", "o");
        let mut host = Slow(0.1, 0);
        for frame in 1..=9 {
            if frame == 7 {
                host.0 = 0.06;
            }
            s.frame_tick(&mut host);
        }
        assert_eq!(host.1, 1);
        let at = |line: &str| {
            let said = s.session().iter().find(|l| l.contains(line)).unwrap();
            said.split(',').next().unwrap().to_owned()
        };
        // Frame 3 reads the line; 4 to 6 are three thirtieths each; 7 and 8
        // are 1.8, together three.
        assert_eq!(at("\"log a\""), "{\"frame\":6");
        assert_eq!(at("\"log b\""), "{\"frame\":8");
        assert!(!s.shot_within(1), "57 thirtieths are left");
        assert!(s.shot_within(4), "four slow frames may pass them");
    }

    #[test]
    fn fire_target_is_held_for_its_frames() {
        struct Gun(Vec<String>);
        impl OracleHost for Gun {
            fn fire(&mut self, arg: &str) -> Result<String, String> {
                self.0.push(arg.to_owned());
                Ok(String::new())
            }
            fn take_shot(&mut self, _: &str) -> bool {
                false
            }
            fn tree(&mut self, _: u32) -> TreeDump {
                TreeDump::default()
            }
            fn command(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn key(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn click(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn set_pending_state(&mut self, _: u32) {}
        }
        let shots = |text: &str| {
            let mut s = OracleScript::start(&format!("{text}\nwait 9"), "s", "o");
            let mut host = Gun(Vec::new());
            for _ in 0..8 {
                s.frame_tick(&mut host);
            }
            host.0
        };
        assert_eq!(shots("fire target 3"), ["target"; 3]);
        assert_eq!(shots("fire target"), ["target"]);
        assert_eq!(shots("fire 80"), ["80"]);
        assert!(shots("fire target far").is_empty());
    }

    #[test]
    fn the_port_waits_for_a_control_and_a_place() {
        struct There(u32);
        impl OracleHost for There {
            fn shown(&mut self, target: &str) -> bool {
                self.0 += 1;
                target == "text:Accept trade" && self.0 >= 3
            }
            fn distance(&mut self) -> Option<f64> {
                self.0 += 1;
                (self.0 > 4).then(|| 900.0 - f64::from(self.0) * 100.0)
            }
            fn take_shot(&mut self, _: &str) -> bool {
                false
            }
            fn tree(&mut self, _: u32) -> TreeDump {
                TreeDump::default()
            }
            fn command(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn key(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn click(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn set_pending_state(&mut self, _: u32) {}
        }
        let text = "waitfor text:Accept trade 9\nwaitnear Ring 200 9\nwaitfor Gone 2\n\
                    waitnear Ring 200\nwaitfor 5\n";
        let mut s = OracleScript::start(text, "s", "o");
        let mut host = There(0);
        for _ in 0..12 {
            s.frame_tick(&mut host);
            if host.0 == 4 {
                assert_eq!(s.near_wanted(), Some(neuron_core::id::create_id(b"Ring")));
            }
        }
        assert_eq!(s.near_wanted(), None);
        // The client measures before the script runs: a second wait does not
        // end by the first one's distance.
        let mut s = OracleScript::start("waitnear A 200 9\nwaitnear B 200 4", "s", "o");
        let id = neuron_core::id::create_id;
        for frame in 0..12 {
            let far = s.near_wanted() == Some(id(b"B"));
            let mut host = There(if far { 0 } else { 7 });
            s.frame_tick(&mut host);
            assert_eq!(s.near_wanted() == Some(id(b"B")), (1..5).contains(&frame));
        }
        assert!(
            s.session()
                .iter()
                .any(|l| l.contains(r#""line":2,"result":"timeout""#))
        );
        let mut s = OracleScript::start(text, "s", "o");
        let mut host = There(0);
        for _ in 0..12 {
            s.frame_tick(&mut host);
        }
        let lines = s.session().iter();
        let waits: Vec<&String> = lines.filter(|l| !l.contains(r#""rec":"script""#)).collect();
        assert!(
            waits[1..]
                .iter()
                .any(|l| l.contains(r#""rec":"waitfor","line":1,"result":"shown""#))
        );
        assert!(
            waits
                .iter()
                .any(|l| l.contains(r#""rec":"waitnear","line":2,"result":"near""#))
        );
        assert!(
            waits
                .iter()
                .any(|l| l.contains(r#""rec":"waitfor","line":3,"result":"timeout""#))
        );
        let failed = s
            .session()
            .iter()
            .filter(|l| l.contains("usage: wait"))
            .count();
        assert_eq!(failed, 2);
    }

    #[test]
    fn meet_waits_for_the_other_client() {
        struct Two(usize);
        impl OracleHost for Two {
            fn meet(&mut self, label: &str) -> Option<usize> {
                let met = if label == "space" { self.0 } else { 1 };
                (label != "nowhere").then_some(met)
            }
            fn take_shot(&mut self, _: &str) -> bool {
                false
            }
            fn tree(&mut self, _: u32) -> TreeDump {
                TreeDump::default()
            }
            fn command(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn key(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn click(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn set_pending_state(&mut self, _: u32) {}
        }
        let text = "meet space 9\nlog met\nmeet base 2\nlog alone\nmeet nowhere 5\nmeet x\n";
        let mut s = OracleScript::start(text, "s", "o");
        let mut host = Two(1);
        for frame in 1..=6 {
            host.0 = if frame == 3 { 2 } else { 1 };
            s.frame_tick(&mut host);
        }
        let lines: Vec<&String> = s.session().iter().skip(1).collect();
        assert_eq!(
            lines[..7],
            [
                r#"{"frame":1,"rec":"script","line":1,"text":"meet space 9","ok":true}"#,
                r#"{"frame":3,"rec":"meet","line":1,"result":"met"}"#,
                r#"{"frame":3,"rec":"script","line":2,"text":"log met","ok":true}"#,
                r#"{"frame":3,"rec":"script","line":3,"text":"meet base 2","ok":true}"#,
                r#"{"frame":5,"rec":"meet","line":3,"result":"timeout"}"#,
                r#"{"frame":5,"rec":"script","line":4,"text":"log alone","ok":true}"#,
                r#"{"frame":5,"rec":"script","line":5,"text":"meet nowhere 5","ok":false,"note":"nowhere to meet"}"#,
            ]
        );
        assert!(lines[7].contains("usage: meet <label> <frames>"));
    }

    #[test]
    fn players_records_the_players_ships_for_its_frames() {
        let mut s = OracleScript::start("players flight 2\nplayers\nwait 100\n", "t.txt", "out");
        let mut host = Host::default();
        assert!(!s.watching_players());
        s.frame_tick(&mut host);
        assert!(s.watching_players());
        assert!(
            s.session()
                .iter()
                .any(|l| l.contains("usage: players <label> [frames]"))
        );
        for _ in 0..3 {
            s.set_players_view(PlayersView {
                wall_ms: 1.0,
                counts: vec![[1, 2, 2], [3, 280, 140]],
                ships: vec![PlayerShipView {
                    id: 9,
                    player: 2,
                    arch: 5,
                    name: Some("Bob".into()),
                    hull: 1.0,
                    sample: Some((3, [1.0, 0.0, 0.0], 1.0, 0.0)),
                    ..PlayerShipView::default()
                }],
            });
            s.frame_tick(&mut host);
        }
        assert_eq!(s.ai().len(), 4, "{:?}", s.ai());
        assert_eq!(
            s.ai()[0],
            r#"{"frame":2,"rec":"players","label":"flight","wall":"3ff0000000000000","counts":[1,2,2,3,280,140],"ships":1}"#
        );
        assert!(
            s.ai()[1].starts_with(
                r#"{"frame":2,"rec":"playership","label":"flight","wall":"3ff0000000000000","id":9,"player":2,"arch":5,"name":"Bob","pos":"#
            ),
            "{}",
            s.ai()[1]
        );
        assert!(s.ai()[1].ends_with(r#""shield":"00000000","launching":false,"samples":3,"sample":["3f800000","00000000","00000000"],"time":"3ff0000000000000","since":"0000000000000000"}"#));
        assert!(!s.watching_players());
    }

    /// PT10: `psitrace <frames>` records each simulation unit's PSI of the
    /// next frames' physics, labelled with the frame that ran it.
    #[test]
    fn psitrace_records_the_units_of_its_frames() {
        let mut s = OracleScript::start("psitrace 2\nwait 100\n", "t.txt", "out");
        let mut host = Host::default();
        let unit = |id| PsiUnit {
            system: 5,
            ids: vec![id],
            check: id == 22,
            movement: 2,
            counter: 17,
            seed: 285_702_609,
            ..PsiUnit::default()
        };
        assert!(!s.watching_psi());
        s.frame_tick(&mut host);
        assert!(s.watching_psi());
        for _ in 0..3 {
            s.set_psi_units(vec![unit(17), unit(22)]);
            s.frame_tick(&mut host);
        }
        assert_eq!(s.ai().len(), 4, "{:?}", s.ai());
        assert_eq!(
            s.ai()[1],
            r#"{"frame":2,"rec":"psiunit","n":1,"system":5,"ids":[22],"check":true,"movement":2,"slept":false,"count":17,"seed":285702609,"tlm":["00000000","00000000"],"tllm":["00000000","00000000"],"now":["00000000","00000000"],"pos":["00000000","00000000","00000000"]}"#
        );
        assert!(s.ai()[3].starts_with(r#"{"frame":3,"#));
        assert!(!s.watching_psi());
    }

    /// PT221: a script's own window size, wherever its line stands.
    #[test]
    fn a_script_may_name_the_windows_size() {
        let of = |text: &str| OracleScript::start(text, "s", "o").display();
        assert_eq!(
            of("# display 5 5\nwait 1\n display 1600  900 \n"),
            Some((1600, 900))
        );
        assert_eq!(of("wait 1\nquit\n"), None);
    }

    /// D87: `solidtrace <frames>` records the bodies whose collisions go on
    /// or off and the contacts of the next frames' physics.
    #[test]
    fn solidtrace_records_the_states_and_contacts_of_its_frames() {
        let mut s = OracleScript::start("solidtrace 1\nwait 100\n", "t.txt", "out");
        let mut host = Host::default();
        let piece = BodyObject {
            class: 1,
            id: 0,
            arch: 9,
        };
        let ship = BodyObject {
            class: 0x503,
            id: 17,
            arch: 8,
        };
        assert!(!s.watching_bodies());
        s.frame_tick(&mut host);
        assert!(s.watching_bodies());
        for _ in 0..3 {
            s.set_body_rows(vec![
                BodyRow {
                    system: 5,
                    kind: BodyRowKind::Solid {
                        object: piece,
                        what: CollisionChange::On,
                        pos: [1.0, 0.0, 0.0],
                    },
                },
                BodyRow {
                    system: 5,
                    kind: BodyRowKind::Contact {
                        a: piece,
                        a_part: 3,
                        b: ship,
                        b_part: 4,
                        point: [0.0; 3],
                        normal: [0.0, 1.0, 0.0],
                        vel: [0.0, 0.0, -2.0],
                    },
                },
            ]);
            s.frame_tick(&mut host);
        }
        assert_eq!(
            s.ai(),
            [
                r#"{"frame":2,"rec":"solid","what":"enable","class":1,"id":0,"arch":9,"pos":["3f800000","00000000","00000000"],"system":5}"#,
                r#"{"frame":2,"rec":"contact","aclass":1,"aid":0,"aarch":9,"apart":3,"bclass":1283,"bid":17,"barch":8,"bpart":4,"point":["00000000","00000000","00000000"],"normal":["00000000","3f800000","00000000"],"vel":["00000000","00000000","c0000000"],"system":5}"#,
            ]
        );
        assert!(!s.watching_bodies());
    }

    /// `buzztrace <frames>` records the attack runs' ticks of the next
    /// frames, as the C++ client writes them.
    #[test]
    fn buzztrace_records_the_attack_runs_of_its_frames() {
        let mut s = OracleScript::start("buzztrace 1\nwait 100\n", "t.txt", "out");
        let mut host = Host::default();
        assert!(!s.watching_buzz());
        s.frame_tick(&mut host);
        assert!(s.watching_buzz());
        let at = |x| Vector::new(x, 0.0, 0.0);
        for _ in 0..3 {
            s.set_buzz_notes(vec![BuzzNote {
                id: 13,
                target: 4,
                graph: b"FIGHTER".to_vec(),
                dt: 0.5,
                state_in: 0,
                state: 1,
                style: 2,
                pass_style: 0,
                result: 0,
                fast: false,
                turn_distance: 4.0,
                pass_distance: 2.0,
                away: 0.0,
                distance: 1.0,
                angle: 0.5,
                own: (at(1.0), 1.0),
                other: (at(4.0), 1.0),
                own_at: at(0.0),
                other_at: at(2.0),
                head: [0.0; 24],
            }]);
            s.frame_tick(&mut host);
        }
        let zeros = ["\"00000000\""; 24].join(",");
        assert_eq!(
            s.ai(),
            [format!(
                r#"{{"frame":2,"rec":"buzz","id":13,"target":4,"graph":"FIGHTER","dt":"3f000000","from":0,"state":1,"style":2,"pass_style":0,"result":0,"fast":false,"turn_distance":"40800000","pass_distance":"40000000","away":"00000000","distance":"3f800000","angle":"3f000000","own":["3f800000","00000000","00000000"],"own_radius":"3f800000","other":["40800000","00000000","00000000"],"other_radius":"3f800000","own_at":["00000000","00000000","00000000"],"other_at":["40000000","00000000","00000000"],"head":[{zeros}]}}"#
            )]
        );
        assert!(!s.watching_buzz());
    }

    /// PT81: `cursor <x> <y>` reaches the host; `shipview player` watches
    /// the host's player ship and notes its id; bad lines are refused.
    #[test]
    fn cursor_and_shipview_player_reach_the_host() {
        let mut s = OracleScript::start(
            "cursor 358 0x133\ncursor 1\nshipview player 3\nwait 10\n",
            "t.txt",
            "out",
        );
        let mut host = Host::default();
        s.frame_tick(&mut host);
        assert_eq!(host.calls, ["cursor 358 307"]);
        assert_eq!(s.watched_ships(), [0x2a]);
        let session = s.session().join("\n");
        assert!(session.contains("cursor=358,307"), "{session}");
        assert!(session.contains("usage: cursor <x> <y>"), "{session}");
        assert!(session.contains("id=42"), "{session}");
    }

    #[derive(Default)]
    struct Host {
        calls: Vec<String>,
        pending: Option<u32>,
        shot_fails: bool,
        /// A click on "MULTIPLAYER" raises a prompt's modal loop.
        modal: bool,
    }

    impl OracleHost for Host {
        fn take_shot(&mut self, name: &str) -> bool {
            self.calls.push(format!("shot {name}"));
            !self.shot_fails
        }
        fn tree(&mut self, dump: u32) -> TreeDump {
            self.calls.push(format!("tree {dump}"));
            TreeDump {
                roots: 1,
                nodes: vec![format!("{{\"dump\":{dump},\"i\":0}}")],
                buttons: vec![ButtonState {
                    index: 0,
                    name: b"NavBar".to_vec(),
                    bits: 0x41,
                    bits2: 0x0e,
                    glow: true,
                    toggle: Some(1),
                    ..ButtonState::default()
                }],
            }
        }
        fn command(&mut self, nickname: &str) -> Result<String, String> {
            if nickname == "USER_CANCEL" {
                Ok(String::new())
            } else {
                Err("no such command".into())
            }
        }
        fn key(&mut self, _: &str) -> Result<String, String> {
            Ok(String::new())
        }
        fn click(&mut self, spec: &str) -> Result<String, String> {
            self.calls.push(format!("click {spec}"));
            if spec == "text:MULTIPLAYER" {
                self.modal = true;
            }
            Ok("press=1 release=0".into())
        }
        fn prompt_modal(&mut self) -> bool {
            self.modal
        }
        fn select(&mut self, nickname: &str) -> Result<String, String> {
            self.calls.push(format!("select {nickname}"));
            Ok(format!(
                "id={}",
                neuron_core::id::create_id(nickname.as_bytes())
            ))
        }
        fn set_pending_state(&mut self, id: u32) {
            self.pending = Some(id);
        }
        fn set_cursor(&mut self, x: i32, y: i32) -> Result<String, String> {
            self.calls.push(format!("cursor {x} {y}"));
            Ok(format!("cursor={x},{y}"))
        }
        fn player_ship_id(&mut self) -> Option<u32> {
            Some(0x2a)
        }
        fn take_cmd_gates(&mut self) -> Option<CmdGates> {
            Some(CmdGates {
                id: 15,
                cursor: 1,
                pick_blocked: true,
                ..CmdGates::default()
            })
        }
    }

    /// A line whose click raises a prompt's modal loop does not return until
    /// the loop ends: the next line runs in the loop's first frame, and the
    /// line's record is written when the loop has returned, at that frame,
    /// before the frame's remaining lines.
    #[test]
    fn a_line_that_raises_a_modal_loop_returns_when_it_ends() {
        let mut s = OracleScript::start(
            "click text:MULTIPLAYER\nwait 2\nlog after\nwait 9\n",
            "s",
            "o",
        );
        let mut h = Host::default();
        s.frame_tick(&mut h);
        let lines = |s: &OracleScript| {
            s.session()
                .iter()
                .filter(|l| l.contains(r#""rec":"script""#))
                .cloned()
                .collect::<Vec<_>>()
        };
        assert!(lines(&s).is_empty(), "the click has not returned");
        s.frame_tick(&mut h);
        assert_eq!(
            lines(&s),
            [r#"{"frame":2,"rec":"script","line":2,"text":"wait 2","ok":true}"#],
            "the next line runs in the loop's first frame"
        );
        s.frame_tick(&mut h);
        h.modal = false;
        s.resume_after_modal(&mut h);
        assert_eq!(
            lines(&s)[1..],
            [
                r#"{"frame":3,"rec":"script","line":1,"text":"click text:MULTIPLAYER","ok":true,"note":"press=1 release=0"}"#
            ],
            "the click's record when the loop returns; the wait holds the rest"
        );
        s.frame_tick(&mut h);
        assert!(lines(&s)[2].contains(r#""frame":4,"rec":"script","line":3,"text":"log after""#));
        // The line names its frame to the tick profile's log, once.
        assert_eq!(s.take_label().as_deref(), Some("after"));
        assert_eq!(s.take_label(), None);
    }

    /// `OracleFade`: the first frame's fade, then only a changed one,
    /// each before the frame's script.
    #[test]
    fn the_fade_is_recorded_when_it_changes() {
        let mut s = OracleScript::start("wait 3\n", "s", "o");
        let mut h = Host::default();
        s.set_fade(1.0, 0.0, [0.0; 3]);
        s.frame_tick(&mut h);
        s.frame_tick(&mut h);
        s.set_fade(0.5, 0.0, [0.0; 3]);
        s.frame_tick(&mut h);
        let fades: Vec<&String> = s
            .session()
            .iter()
            .filter(|l| l.contains(r#""rec":"fade""#))
            .collect();
        assert_eq!(
            fades,
            [
                r#"{"frame":1,"rec":"fade","level":"3f800000","target":"00000000","colour":["00000000","00000000","00000000"]}"#,
                r#"{"frame":3,"rec":"fade","level":"3f000000","target":"00000000","colour":["00000000","00000000","00000000"]}"#,
            ]
        );
    }

    /// `OracleHudGate`: after the fade, the first frame's gate, then only a
    /// changed one; the record's fields in the C++ order.
    #[test]
    fn the_hud_gate_is_recorded_when_it_changes() {
        let mut s = OracleScript::start("wait 3\n", "s", "o");
        let mut h = Host::default();
        let gate = HudGate {
            camera: "third_person",
            letterbox: 0.0,
            cursor: true,
            hud: true,
            target: 0,
        };
        s.set_fade(1.0, 0.0, [0.0; 3]);
        s.set_hud_gate(gate);
        s.frame_tick(&mut h);
        s.frame_tick(&mut h);
        s.set_hud_gate(HudGate {
            camera: "docking",
            letterbox: 1.0,
            cursor: false,
            hud: false,
            ..gate
        });
        s.frame_tick(&mut h);
        let records: Vec<&String> = s
            .session()
            .iter()
            .filter(|l| l.contains(r#""rec":"fade""#) || l.contains(r#""rec":"hudgate""#))
            .collect();
        assert_eq!(
            records,
            [
                r#"{"frame":1,"rec":"fade","level":"3f800000","target":"00000000","colour":["00000000","00000000","00000000"]}"#,
                r#"{"frame":1,"rec":"hudgate","camera":"third_person","letterbox":"00000000","cursor":true,"hud":true,"target":0}"#,
                r#"{"frame":3,"rec":"hudgate","camera":"docking","letterbox":"3f800000","cursor":false,"hud":false,"target":0}"#,
            ]
        );
    }

    #[test]
    fn command_gates_read_as_the_cpp_ones() {
        let script = "command USER_CANCEL\ncommand USER_NOPE\n";
        let mut s = OracleScript::start(script, "s", "o");
        let mut h = Host::default();
        s.frame_tick(&mut h);
        let lines = &s.session()[1..];
        // The gates come before the command's own record, and only for a
        // command that ran.
        assert_eq!(
            lines[0],
            r#"{"frame":1,"rec":"cmdgates","id":15,"nnscreen":false,"cursor":1,"paused":false,"transition":false,"pickblocked":true,"focus":false,"navmapreq":false}"#
        );
        assert_eq!(
            lines[1],
            r#"{"frame":1,"rec":"script","line":1,"text":"command USER_CANCEL","ok":true}"#
        );
        assert_eq!(
            lines[2],
            r#"{"frame":1,"rec":"script","line":2,"text":"command USER_NOPE","ok":false,"note":"no such command"}"#
        );
    }

    #[test]
    fn the_intro_config_record_is_relative_to_the_run_folder() {
        let mut s = OracleScript::start("", "s", "o");
        s.note_intro_config(
            b".\\data\\.\\data\\interface\\intro.ini",
            false,
            Some(b"C:\\run\\a"),
        );
        s.note_intro_config(
            b"c:\\RUN\\a\\data\\interface\\intro.ini",
            true,
            Some(b"C:\\run\\a"),
        );
        assert_eq!(
            &s.session()[1..],
            [
                r#"{"frame":0,"rec":"introcfg","path":".\\data\\.\\data\\interface\\intro.ini","opened":false}"#,
                r#"{"frame":0,"rec":"introcfg","path":"data\\interface\\intro.ini","opened":true}"#,
            ]
        );
        let r = |p: &'static [u8], cwd: Option<&[u8]>| run_relative_path(p, cwd);
        // A drive root keeps its own separator; a longer folder name or no
        // separator after it is not the folder.
        assert_eq!(r(b"C:\\x.ini", Some(b"C:\\")), b"x.ini");
        assert_eq!(
            r(b"C:\\run\\ab\\x.ini", Some(b"C:\\run\\a")),
            b"C:\\run\\ab\\x.ini"
        );
        assert_eq!(r(b"C:\\run", Some(b"C:\\run\\a")), b"C:\\run");
        assert_eq!(r(b"C:\\run\\a/x.ini", Some(b"C:\\run\\a")), b"x.ini");
        assert_eq!(r(b"C:\\run\\a\\x.ini", None), b"C:\\run\\a\\x.ini");
    }

    #[test]
    fn every_screenshot_is_foreseen_a_tick_ahead() {
        // Each tick's screenshots were foreseen by `shot_within(1)` before
        // it, and by `shot_within(2)` a tick earlier still; long waits and
        // the end foresee none.
        let script = "waitscreen menu 1 900\nwait 2\nshot a\ntree t\nwait 0\nwait x\ndump b\nkey 13\nwait 40\nwaitscreen room 5 3\nshot c\nwait 5\nquit\nshot never\n";
        let mut s = OracleScript::start(script, "s", "o");
        let mut h = Host::default();
        let mut foreseen = Vec::new();
        let mut shot_frames = Vec::new();
        for frame in 1..=120u32 {
            foreseen.push((s.shot_within(1), s.shot_within(2)));
            let before = h.calls.iter().filter(|c| c.starts_with("shot")).count();
            s.frame_tick(&mut h);
            if frame == 1 {
                s.note_screen("menu", 1);
            }
            let after = h.calls.iter().filter(|c| c.starts_with("shot")).count();
            if after > before {
                shot_frames.push(frame);
                let i = (frame - 1) as usize;
                assert!(foreseen[i].0, "frame {frame}: not foreseen a tick ahead");
                if i > 0 {
                    assert!(
                        foreseen[i - 1].1,
                        "frame {frame}: not foreseen two ticks ahead"
                    );
                }
            }
        }
        // `shot a` and `dump b` (frame 4), the menu's screen dump (31),
        // `shot c` when the room's wait timed out (44 + 3), and nothing
        // after the quit (52).
        assert_eq!(shot_frames, [4, 31, 47]);
        assert!(s.done());
        assert!(!s.shot_within(1000));
        // In the 40 frames' wait, nothing is foreseen but the screen dump.
        let quiet = foreseen[4..28].iter().filter(|f| f.0 || f.1).count();
        assert_eq!(quiet, 0, "{foreseen:?}");
    }

    #[test]
    fn the_start_record_reads_as_the_cpp_one() {
        let s = OracleScript::start("wait 1\r\n# c\n\nquit\n", "a\\menu_walk.txt", "out");
        assert_eq!(
            s.session(),
            [
                r#"{"frame":0,"rec":"start","version":1,"script":"a\\menu_walk.txt","out":"out","lines":4,"frame_seconds":"3fa1111111111111","seed":1330790723,"settle_frames":30}"#
            ]
        );
    }

    /// `objview` writes one record per object the host lists (PT5), and
    /// the client prepares them only when such a line comes before the
    /// next wait.
    #[test]
    fn an_obj_view_writes_each_object() {
        struct Objects;
        impl OracleHost for Objects {
            fn obj_views(&mut self) -> Vec<ObjView> {
                vec![ObjView {
                    bucket: 7,
                    id: 0x41,
                    arch: 9,
                    pos: [1.0, 2.0, 3.0],
                    orient: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                }]
            }
            fn take_shot(&mut self, _: &str) -> bool {
                false
            }
            fn tree(&mut self, _: u32) -> TreeDump {
                TreeDump::default()
            }
            fn command(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn key(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn click(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn set_pending_state(&mut self, _: u32) {}
        }
        let mut s = OracleScript::start("wait 1\nobjview fight\nwait 1\n", "s", "o");
        assert!(!s.upcoming("objview"), "behind a wait");
        s.frame_tick(&mut Objects);
        assert!(s.upcoming("objview"));
        s.frame_tick(&mut Objects);
        assert!(!s.upcoming("objview"));
        assert_eq!(s.scene_dumps().len(), 1);
        assert!(s.scene_dumps()[0].starts_with(
            r#"{"frame":2,"rec":"objview","label":"fight","bucket":7,"id":65,"arch":9,"pos":["#
        ));
    }

    /// `contactview` writes one record per ship the host lists (PT82):
    /// its cached attitude class and countdown, and its attitude now, or
    /// null when that failed; then one per contact list entry, in order.
    #[test]
    fn a_contact_view_writes_each_ship() {
        struct Ships;
        impl OracleHost for Ships {
            fn contact_views(&mut self) -> Vec<ContactView> {
                vec![
                    ContactView {
                        id: 0x41,
                        cached: -1,
                        countdown: 3,
                        attitude: Some(-1.0),
                    },
                    ContactView {
                        id: 0x42,
                        cached: 0,
                        countdown: -1,
                        attitude: None,
                    },
                ]
            }
            fn contact_entries(&mut self) -> Vec<ContactEntryView> {
                vec![ContactEntryView {
                    row: 0,
                    kind: 2,
                    id: 0x41,
                    distance: 1.5,
                }]
            }
            fn take_shot(&mut self, _: &str) -> bool {
                false
            }
            fn tree(&mut self, _: u32) -> TreeDump {
                TreeDump::default()
            }
            fn command(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn key(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn click(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn set_pending_state(&mut self, _: u32) {}
        }
        let mut s = OracleScript::start(
            "contactview scan
wait 1
",
            "s",
            "o",
        );
        assert!(s.upcoming("contactview"));
        s.frame_tick(&mut Ships);
        assert_eq!(
            s.scene_dumps(),
            [
                r#"{"frame":1,"rec":"contactview","label":"scan","id":65,"cached":-1,"countdown":3,"attitude":"bf800000"}"#,
                r#"{"frame":1,"rec":"contactview","label":"scan","id":66,"cached":0,"countdown":-1,"attitude":null}"#,
                r#"{"frame":1,"rec":"contactentry","label":"scan","row":0,"kind":2,"id":65,"distance":"3fc00000"}"#,
            ]
        );
    }

    /// `roomview` writes the camera pool's active slot and the ship's
    /// instance (PT4); outside a base only the slot, -1.
    #[test]
    fn a_room_view_writes_the_active_camera_and_the_ship() {
        struct Viewed;
        impl OracleHost for Viewed {
            fn room_view(&mut self) -> Option<RoomView> {
                Some(RoomView {
                    slot: 3,
                    camera: Some((
                        [1.0, 2.0, 3.0],
                        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                        20.0,
                    )),
                    ship: Some((
                        [4.0, 5.0, 6.0],
                        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                    )),
                    clocks: vec![1234, -1],
                })
            }
            fn take_shot(&mut self, _: &str) -> bool {
                false
            }
            fn tree(&mut self, _: u32) -> TreeDump {
                TreeDump::default()
            }
            fn command(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn key(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn click(&mut self, _: &str) -> Result<String, String> {
                Ok(String::new())
            }
            fn set_pending_state(&mut self, _: u32) {}
        }
        let mut s = OracleScript::start("roomview pad\nwait 1\nroomview gone\n", "s", "o");
        s.frame_tick(&mut Viewed);
        s.frame_tick(&mut Host::default());
        let lines = s.scene_dumps();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(
            lines[0].starts_with(r#"{"frame":1,"rec":"roomview","label":"pad","slot":3,"cpos":["#),
            "{}",
            lines[0]
        );
        assert!(lines[0].contains(r#""fov":"#) && lines[0].contains(r#""iorient":["#));
        assert!(
            lines[0].ends_with(r#","clocks":[1234,-1]}"#),
            "{}",
            lines[0]
        );
        assert!(
            lines[1].ends_with(r#""label":"gone","slot":-1,"clocks":[]}"#),
            "{}",
            lines[1]
        );
    }

    /// A dump writes the last space scene's records under a `scenedump`
    /// head naming the dump and the frame they were drawn in; a dump with
    /// no scene writes none (the escorts' draw, D1435).
    #[test]
    fn a_dump_writes_the_last_scenes_records() {
        let script = "dump before\nwait 2\ndump in-space\n";
        let mut s = OracleScript::start(script, "s", "o");
        let mut h = Host::default();
        s.frame_tick(&mut h); // frame 1: the first dump, then wait 2
        assert!(s.scene_dumps().is_empty());
        s.frame_tick(&mut h); // frame 2
        s.scene_begin();
        s.scene_record("{\"rec\":\"spacecam\"}".into());
        s.scene_record("{\"rec\":\"spaceobj\"}".into());
        s.frame_tick(&mut h); // frame 3: the second dump
        assert_eq!(
            s.scene_dumps(),
            [
                r#"{"frame":3,"rec":"scenedump","dump":2,"label":"in-space","drawn":2,"records":2}"#,
                r#"{"rec":"spacecam"}"#,
                r#"{"rec":"spaceobj"}"#,
            ]
        );
    }

    /// PT49: a dump writes the last room pass's records under a
    /// `roomdump` head after the space scene's.
    #[test]
    fn a_dump_writes_the_last_room_passs_records() {
        let script = "wait 2\ndump in-room\n";
        let mut s = OracleScript::start(script, "s", "o");
        let mut h = Host::default();
        s.frame_tick(&mut h); // frame 1: wait 2
        s.frame_tick(&mut h); // frame 2
        s.scene_begin();
        s.scene_record("{\"rec\":\"spacecam\"}".into());
        s.room_begin();
        assert!(!s.room_drawn(), "a space scene takes the particle draws");
        s.room_record("{\"rec\":\"roomobjlight\"}".into());
        s.frame_tick(&mut h); // frame 3: the dump
        assert!(!s.room_drawn(), "no room in this frame yet");
        s.room_begin();
        assert!(s.room_drawn(), "a room alone takes them");
        assert_eq!(
            s.scene_dumps(),
            [
                r#"{"frame":3,"rec":"scenedump","dump":1,"label":"in-room","drawn":2,"records":1}"#,
                r#"{"rec":"spacecam"}"#,
                r#"{"frame":3,"rec":"roomdump","dump":1,"label":"in-room","drawn":2,"records":1}"#,
                r#"{"rec":"roomobjlight"}"#,
            ]
        );
    }

    /// `scene` writes the last space scene's records under its dump head
    /// with neither tree nor screenshot, and makes the port draw before it
    /// as a screenshot does (PT4).
    #[test]
    fn a_scene_line_writes_the_scene_alone() {
        let script = "wait 2\nscene launch-5\n";
        let mut s = OracleScript::start(script, "s", "o");
        let mut h = Host::default();
        assert!(s.shot_within(3), "the frames before it are drawn");
        s.frame_tick(&mut h); // frame 1: wait 2
        s.frame_tick(&mut h); // frame 2
        s.scene_begin();
        s.scene_record("{\"rec\":\"spaceobj\"}".into());
        s.frame_tick(&mut h); // frame 3: the scene line
        assert_eq!(
            s.scene_dumps(),
            [
                r#"{"frame":3,"rec":"scenedump","dump":1,"label":"launch-5","drawn":2,"records":1}"#,
                r#"{"rec":"spaceobj"}"#,
            ]
        );
        assert!(
            s.session()
                .iter()
                .any(|l| l.contains(r#""rec":"dump""#) && l.contains(r#""tree":false,"shot":null"#)),
            "{:?}",
            s.session()
        );
    }

    /// D1425: an `srand` line keeps its seed for the client, once.
    #[test]
    fn an_srand_line_keeps_its_seed_for_the_client() {
        let mut s = OracleScript::start("srand\nsrand 0x10\nwait 1\n", "s", "o");
        let mut h = Host::default();
        s.frame_tick(&mut h);
        assert_eq!((s.take_seed(), s.take_seed()), (Some(16), None));
        assert!(s.session()[1].contains(r#""ok":false,"note":"usage: srand <seed>""#));
        assert!(s.session()[2].contains(r#""text":"srand 0x10","ok":true"#));
    }

    #[test]
    fn a_destroy_line_queues_its_label_for_the_server() {
        let script = "destroy\ndestroy pirates\ndestroy lbl two\nwait 1\n";
        let mut s = OracleScript::start(script, "s", "o");
        let mut h = Host::default();
        s.frame_tick(&mut h);
        // The labels in order; the queue empties when taken.
        assert_eq!(s.take_destroys(), ["pirates", "lbl two"]);
        assert!(s.take_destroys().is_empty());
        s.note_destroy("pirates", 6);
        s.note_destroy("lbl two", -1);
        assert_eq!(
            s.session()[1..],
            [
                r#"{"frame":1,"rec":"script","line":1,"text":"destroy","ok":false,"note":"usage: destroy <label>"}"#,
                r#"{"frame":1,"rec":"script","line":2,"text":"destroy pirates","ok":true}"#,
                r#"{"frame":1,"rec":"script","line":3,"text":"destroy lbl two","ok":true}"#,
                r#"{"frame":1,"rec":"script","line":4,"text":"wait 1","ok":true}"#,
                r#"{"frame":1,"rec":"destroy","label":"pirates","count":6}"#,
                r#"{"frame":1,"rec":"destroy","label":"lbl two","count":-1}"#,
            ]
        );
        // The destroy records are compared with the C++ ones.
        let compared = super::super::compare::session_records(s.session());
        assert_eq!(
            compared
                .lines
                .iter()
                .filter(|l| l.contains(r#""rec":"destroy""#))
                .count(),
            2
        );
    }

    /// PT10: the danger scan's `musicscan` record, data only (the session
    /// comparison leaves it out).
    #[test]
    fn a_music_scan_writes_its_record() {
        let mut s = OracleScript::start("wait 1\n", "s", "o");
        let mut h = Host::default();
        s.frame_tick(&mut h);
        s.note_music_scan(12, 0x24, true, 3);
        assert_eq!(
            s.session().last().map(String::as_str),
            Some(
                r#"{"frame":1,"rec":"musicscan","scans":12,"hostile":36,"danger":true,"state":3}"#
            )
        );
        let compared = super::super::compare::session_records(s.session());
        assert!(!compared.lines.iter().any(|l| l.contains("musicscan")));
    }

    /// `DoSelect`: a nickname goes to the host, whose note gives the id;
    /// none is a usage error the host never sees.
    #[test]
    fn a_select_line_hands_its_nickname_to_the_host() {
        let script = "select\nselect he01_Trade_Lane_Ring_34\nwait 1\n";
        let mut s = OracleScript::start(script, "s", "o");
        let mut h = Host::default();
        s.frame_tick(&mut h);
        assert_eq!(h.calls, ["select he01_Trade_Lane_Ring_34"]);
        let id = neuron_core::id::create_id(b"he01_Trade_Lane_Ring_34");
        assert_eq!(
            s.session()[1..3],
            [
                r#"{"frame":1,"rec":"script","line":1,"text":"select","ok":false,"note":"usage: select <nickname>"}"#.to_string(),
                format!(
                    r#"{{"frame":1,"rec":"script","line":2,"text":"select he01_Trade_Lane_Ring_34","ok":true,"note":"id={id}"}}"#
                ),
            ]
        );
    }

    /// The desktop's changes to the window are in the session's log.
    #[test]
    fn the_windows_focus_is_recorded() {
        let mut s = OracleScript::start("wait 9\n", "s", "o");
        s.frame_tick(&mut Host::default());
        let before = s.session().len();
        for event in [
            WindowEvent::Activated(false),
            WindowEvent::FocusLost,
            WindowEvent::Resized {
                width: 1,
                height: 1,
            },
            WindowEvent::Activated(true),
            WindowEvent::FocusGained,
        ] {
            s.note_window(&event);
        }
        assert_eq!(
            s.session()[before..],
            [
                r#"{"frame":1,"rec":"window","event":"inactive"}"#,
                r#"{"frame":1,"rec":"window","event":"focus-lost"}"#,
                r#"{"frame":1,"rec":"window","event":"active"}"#,
                r#"{"frame":1,"rec":"window","event":"focus"}"#,
            ]
        );
    }

    /// D1724: `waitflash` goes on in the frame after a bright flash, whose
    /// scene the next line's dump shows; a faint one is passed over.
    #[test]
    fn a_wait_for_a_flash_dumps_the_frame_that_drew_it() {
        let mut s = OracleScript::start(
            "waitflash 20\ndump flash\nwaitframe 5\nwaitflash 2\n",
            "s",
            "o",
        );
        let mut h = Host::default();
        s.frame_tick(&mut h); // frame 1: waits
        s.note_nebula_flash(63);
        s.frame_tick(&mut h); // frame 2: too faint
        s.frame_tick(&mut h); // frame 3: none
        s.note_nebula_flash(64);
        s.frame_tick(&mut h); // frame 4: the dump
        s.frame_tick(&mut h); // frame 5: the second wait
        s.frame_tick(&mut h);
        s.frame_tick(&mut h); // frame 7: given up
        let kept: Vec<_> = s
            .session()
            .iter()
            .filter(|l| l.contains("\"rec\":\"waitflash\"") || l.contains("\"rec\":\"dump\""))
            .map(|l| l.split(",\"cause\"").next().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(
            kept,
            [
                r#"{"frame":4,"rec":"waitflash","line":1,"result":"lit","byte":64}"#,
                r#"{"frame":4,"rec":"dump","dump":1"#,
                r#"{"frame":7,"rec":"waitflash","line":4,"result":"timeout","byte":0}"#,
            ]
        );
    }

    #[test]
    fn waits_dumps_and_screens_follow_the_frames() {
        let script = "waitscreen menu 1 900\nwait 2\ndump main menu!\nclick text:LOAD GAME\ncommand USER_NOPE\nbogus\nstate 0x6\n";
        let mut s = OracleScript::start(script, "s", "o");
        let mut h = Host::default();
        s.frame_tick(&mut h); // frame 1: waits for the menu
        s.note_screen("menu", 1);
        s.frame_tick(&mut h); // frame 2: matched, then wait 2
        s.frame_tick(&mut h); // frame 3
        s.frame_tick(&mut h); // frame 4: dump and the rest, then the end
        let lines = &s.session()[1..];
        // A line is logged after it ran: the wait for the screen at frame 1.
        assert_eq!(
            lines[0],
            r#"{"frame":1,"rec":"script","line":1,"text":"waitscreen menu 1 900","ok":true}"#
        );
        assert_eq!(
            lines[1],
            r#"{"frame":1,"rec":"screen","kind":"menu","id":1}"#
        );
        assert_eq!(
            lines[2],
            r#"{"frame":2,"rec":"waitscreen","line":1,"result":"matched"}"#
        );
        assert_eq!(
            lines[3],
            r#"{"frame":2,"rec":"script","line":2,"text":"wait 2","ok":true}"#
        );
        assert_eq!(
            lines[4],
            r#"{"frame":4,"rec":"dump","dump":1,"cause":"script","label":"main menu!","tree":true,"shot":"shot_0001_main_menu_.bmp"}"#
        );
        // The tree dump's cursor (none without a window) and buttons
        // (`WriteButtons`, D2034).
        assert_eq!(
            lines[5],
            r#"{"frame":4,"rec":"cursor","dump":1,"x":null,"y":null}"#
        );
        assert_eq!(
            lines[6],
            r#"{"frame":4,"rec":"button","dump":1,"i":0,"name":"NavBar","bits":65,"bits2":14,"spin":false,"blink":false,"phase":false,"montage":0,"colour":false,"glow":true,"toggle":1}"#
        );
        assert_eq!(
            lines[8],
            r#"{"frame":4,"rec":"script","line":4,"text":"click text:LOAD GAME","ok":true,"note":"press=1 release=0"}"#
        );
        assert_eq!(
            lines[9],
            r#"{"frame":4,"rec":"script","line":5,"text":"command USER_NOPE","ok":false,"note":"no such command"}"#
        );
        assert_eq!(
            lines[10],
            r#"{"frame":4,"rec":"script","line":6,"text":"bogus","ok":false,"note":"unknown command"}"#
        );
        assert_eq!(
            lines[12],
            r#"{"frame":4,"rec":"quit","why":"end of script"}"#
        );
        assert!(s.done());
        // `state 0x6` queued state 6, then the end of the script state 1.
        assert_eq!(h.pending, Some(1));
        assert_eq!(h.calls[..2], ["shot shot_0001_main_menu_.bmp", "tree 1"]);
        // The tree's head: the latest screens (-1 and 4294967295 before the
        // first), the shot, and the host's nodes after it.
        assert_eq!(
            s.tree(),
            [
                r#"{"frame":4,"rec":"dump","dump":1,"label":"main menu!","client":-1,"menu":1,"room":4294967295,"shot":"shot_0001_main_menu_.bmp","roots":1,"nodes":1}"#,
                r#"{"dump":1,"i":0}"#
            ]
        );
    }

    #[test]
    fn a_screen_dumps_itself_thirty_frames_later_and_a_timeout_is_logged() {
        let mut s = OracleScript::start("waitscreen room 5 3\n", "s", "o");
        let mut h = Host {
            shot_fails: true,
            ..Host::default()
        };
        s.note_screen("client", 6);
        for _ in 0..29 {
            s.frame_tick(&mut h);
        }
        let lines = s.session();
        assert!(
            lines
                .iter()
                .any(|l| l == r#"{"frame":4,"rec":"waitscreen","line":1,"result":"timeout"}"#)
        );
        assert_eq!(
            lines.last().map(String::as_str),
            Some(r#"{"frame":4,"rec":"quit","why":"end of script"}"#)
        );
        // The script is done, but the frame still counts and the screen's dump
        // comes at frame 30 (30 after frame 0), with a failed screenshot written as "".
        let mut done = s.clone();
        assert!(done.done());
        done.frame_tick(&mut h);
        let session = done.session();
        assert_eq!(
            session[session.len() - 3],
            r#"{"frame":30,"rec":"dump","dump":1,"cause":"screen","label":"client-6","tree":true,"shot":""}"#
        );
    }

    #[test]
    fn numbers_and_labels_read_as_the_cpp_helpers() {
        assert_eq!(parse_unsigned("030"), Some(30));
        assert_eq!(parse_unsigned("0x1F"), Some(31));
        assert_eq!(parse_unsigned("-1"), Some(u32::MAX));
        assert_eq!(parse_unsigned("99999999999"), Some(u32::MAX));
        assert_eq!(parse_unsigned("1x"), None);
        assert_eq!(parse_unsigned(""), None);
        assert_eq!(sanitize_label(""), "dump");
        assert_eq!(sanitize_label("a b/c.d"), "a_b_c.d");
        assert_eq!(
            parse_command_line(&["x", "+ORACLE", "s.txt", "out"]),
            Some(Ok(("s.txt".into(), "out".into())))
        );
        assert_eq!(parse_command_line(&["+oracle", "s.txt"]), Some(Err(())));
        assert_eq!(parse_command_line::<&str>(&["+W"]), None);
    }
}
