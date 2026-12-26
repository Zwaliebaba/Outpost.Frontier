//! The HUD's comm (`hud_comm.cpp`): the two inboxes the server's comm
//! messages land in (`ClientSendComm`, `G_CommInboxPlayer`,
//! `G_CommInboxOther`), and the receiver's two slots that take a message
//! from each, play its voice lines one after another and tell the single-
//! player server when a message ends or is dropped (`HUD_Receiver::UpdateSlot`,
//! `Dispatch`, `MaxVoicePriority`, `CommCancelled`; `FCommChannel::TickVoice`,
//! `Cancel`; `FCommVoice::Play`, `PlayLine`).
//!
//! What a slot reads of the world and plays goes through a [`CommHost`]:
//! the voice profiles' messages and priorities, the sound sources, the
//! objects' positions and the player's id. The comm's duck (`G_CommDuck`,
//! `PushCommDuck`, `FCommDuck::Release`) fades channel B's lines down while
//! a ducking line plays, and a positional line pans by its speaker's place
//! in the listener's frame (`FCommVoice::Pan`). The talking head's body
//! (`Appearance`'s character from the speaker's costume, posed and advanced
//! each window tick) is made through the host and drawn by the receiver.

use std::collections::VecDeque;

use game_sim::object::ObjHandle;
use neuron_core::math::Vector;

/// `kCommInboxCapacity`.
pub const INBOX_CAPACITY: usize = 16;

/// `kLineRetrySeconds`: how long a line that would not play holds the
/// slot.
pub const LINE_RETRY_SECONDS: f32 = 3.0;

/// UI sound slot 0x2c, the talking head's chirp.
pub const TALKING_HEAD_SOUND: u32 = 0x2c;

/// `kPanPitchLimit`: a speaker this steeply above or below is not panned.
const PAN_PITCH_LIMIT: f32 = 0.174_532_94;
/// `kPanMinDistance`.
const PAN_MIN_DISTANCE: f64 = 0.1;
/// `kPanRangeScale` (1/180).
const PAN_RANGE_SCALE: f64 = 0.005_555_555_555_555_556;
/// `kPanFloorScale`.
const PAN_FLOOR_SCALE: f64 = 0.01;
/// `kPanScale`.
const PAN_SCALE: f64 = 100.0;

/// The `[Ducking]` and dialogue values the comm reads (`GetClientCommDuck*`,
/// `GetClientDialoguePan*`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CommSound {
    pub duck_down_by: f32,
    pub duck_down_time: f32,
    pub duck_up_time: f32,
    pub pan_range: f32,
    pub pan_factor: f32,
}

impl Default for CommSound {
    /// The sound configuration's defaults.
    fn default() -> Self {
        let c = neuron_client::audio::client::config::SoundConfig::default();
        CommSound::from(&c)
    }
}

impl From<&neuron_client::audio::client::config::SoundConfig> for CommSound {
    fn from(c: &neuron_client::audio::client::config::SoundConfig) -> Self {
        CommSound {
            duck_down_by: c.comm_down_by,
            duck_down_time: c.comm_down_time,
            duck_up_time: c.comm_up_time,
            pan_range: c.dialogue_pan_range,
            pan_factor: c.dialogue_pan_factor,
        }
    }
}

/// `FCommDuck` (`G_CommDuck`): the decibels channel B's lines are ducked
/// by, fading toward the target while the fade runs (-1: none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CommDuck {
    pub current_db: f32,
    pub target_db: f32,
    pub fade_remaining: f32,
    pub ref_count: u32,
}

impl Default for CommDuck {
    /// `{0, 0, -1, 0}`, as the receiver resets it.
    fn default() -> Self {
        CommDuck {
            current_db: 0.0,
            target_db: 0.0,
            fade_remaining: -1.0,
            ref_count: 0,
        }
    }
}

impl CommDuck {
    /// `PushCommDuck`'s duck part: the first push fades down.
    fn push(&mut self, sound: &CommSound) {
        if self.ref_count == 0 {
            self.target_db = sound.duck_down_by;
            self.fade_remaining = sound.duck_down_time;
        }
        self.ref_count += 1;
    }

    /// `FCommDuck::Release`: the last release fades back up.
    fn release(&mut self, sound: &CommSound) {
        self.ref_count = self.ref_count.wrapping_sub(1);
        if self.ref_count == 0 {
            self.target_db = 0.0;
            self.fade_remaining = sound.duck_up_time;
        }
    }

    /// `ClientSoundFadeDb(current, target, dt, &fade, &current)`.
    fn fade(&mut self, dt: f32) {
        let _ = fade_db(
            self.current_db,
            self.target_db,
            dt,
            &mut self.fade_remaining,
            &mut self.current_db,
        );
    }
}

/// `ClientSoundFadeDb`: a running fade (`remaining` not below 0) moves
/// `out` from `from` toward `to` in power ratio by `dt / remaining` of the
/// way, ending on `to` (and `remaining` -1) when its time is up; at or
/// below 2.5e-10 the result is -96 dB. False when no fade runs.
pub fn fade_db(from: f32, to: f32, dt: f32, remaining: &mut f32, out: &mut f32) -> bool {
    if *remaining < 0.0 {
        return false;
    }
    let new_remaining = f64::from(*remaining) - f64::from(dt);
    *remaining = new_remaining as f32;
    if new_remaining.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        *remaining = -1.0;
        *out = to;
        return true;
    }
    let k = f64::from(0.230_258_51_f32);
    let from = (f64::from(from) * k).exp();
    let to = (f64::from(to) * k).exp();
    let linear = from + (to - from) * (f64::from(dt) / (new_remaining + f64::from(dt)));
    if linear.partial_cmp(&f64::from(2.511_89e-10_f32)) != Some(std::cmp::Ordering::Greater) {
        *out = -96.0;
        return true;
    }
    *out = (linear.log10() * 10.0) as f32;
    true
}

/// `FCommVoice::Pan`: the pan of a speaker at `(x, y, z)` in the
/// listener's frame. None (0) for a speaker steeply above or below, or
/// within 0.1 of the listener's axis; otherwise the factor times the sine
/// of the bearing scaled to the pan range, over its cosine (floored at a
/// hundredth of the factor), times 100.
#[must_use]
pub fn pan(x: f32, y: f32, z: f32, sound: &CommSound) -> f32 {
    let planar = (f64::from(x) * f64::from(x) + f64::from(y) * f64::from(y)).sqrt();
    let distance = planar as f32;
    if (f64::from(z) * f64::from(PAN_PITCH_LIMIT)).abs() > planar {
        return 0.0;
    }
    if f64::from(distance) <= PAN_MIN_DISTANCE {
        return 0.0;
    }
    let inverse = 1.0 / f64::from(distance);
    let normal_x = (f64::from(x) * inverse) as f32;
    let mut normal_y = f64::from(y) * inverse;
    if normal_y < 0.0 {
        normal_y = -normal_y;
    }
    let angle =
        (-f64::from(normal_x)).atan2(normal_y) * (f64::from(sound.pan_range) * PAN_RANGE_SCALE);
    let factor = sound.pan_factor;
    let neg_sin = (-angle.sin()) as f32;
    let mut cosine = angle.cos();
    let floor = (f64::from(factor) * PAN_FLOOR_SCALE) as f32;
    if cosine < f64::from(floor) {
        cosine = f64::from(floor);
    }
    (f64::from(factor) * f64::from(neg_sin) * PAN_SCALE / cosine) as f32
}

/// `CommResult`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommResult {
    /// `SUCCESS` (0).
    #[default]
    Success,
    /// `CANCELLED`.
    Cancelled,
}

/// `kAdvanceStep`: the body's longest step.
const ADVANCE_STEP: f32 = 0.2;

/// A channel's body pose (`SpeakerRotate`, `MaleOffset`, `FemaleOffset`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortraitPose {
    pub rotate: neuron_core::math::Matrix,
    pub male: Vector,
    pub female: Vector,
}

impl Default for PortraitPose {
    fn default() -> Self {
        Self {
            rotate: neuron_core::math::Matrix::from_rows([[0.0; 3]; 3]),
            male: Vector::ZERO,
            female: Vector::ZERO,
        }
    }
}

/// A speaker's costume (`Costume`): the four part ids and the accessories.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommCostume {
    pub parts: [u32; 4],
    pub accessories: Vec<u32>,
}

impl CommCostume {
    /// No part and no accessory.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.parts == [0; 4] && self.accessories.is_empty()
    }
}

/// `FCommMessage`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommMessage {
    pub sender: u32,
    pub receiver: u32,
    pub costume: CommCostume,
    pub voice: u32,
    /// The caption's string id (the comm type).
    pub caption_ids: u32,
    /// Up to 16 voice message ids.
    pub text_ids: Vec<u32>,
    /// The play order's string id (0 for the given order).
    pub permutation_ids: u32,
    pub attenuation: f32,
    pub linger: f32,
    pub result: CommResult,
}

impl CommMessage {
    /// `LastTextId`: the last of the message ids, 0 without one.
    #[must_use]
    pub fn last_text_id(&self) -> u32 {
        self.text_ids.last().copied().unwrap_or(0)
    }
}

/// `FCommInbox`: the waiting messages, oldest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommInbox {
    pub records: VecDeque<CommMessage>,
}

/// The two inboxes (`G_CommInboxPlayer`, `G_CommInboxOther`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommInboxes {
    pub player: CommInbox,
    pub other: CommInbox,
}

/// One body of the character cache (`FEngineCharacterBody`): its costume,
/// its model and its four animation slots (`AnimIds`, `None` for -1).
#[derive(Clone, Debug, PartialEq)]
pub struct PortraitBody {
    pub costume: CommCostume,
    pub body: neuron_client::engine::DeformableId,
    pub anims: [Option<u32>; 4],
    /// The costume's accessories (`Accessories`), one per costume
    /// accessory up to the fifth.
    pub accessories: Vec<PortraitAccessory>,
}

/// An accessory hung on a talking head's body (`FEngineCharacterBody`'s
/// `FMeshHolder`): its instance, whether it joined the body, and its
/// material library's entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PortraitAccessory {
    pub instance: Option<neuron_core::scene::InstanceId>,
    pub connected: bool,
    pub material: Option<neuron_client::engine::MaterialEntry>,
}

/// `FEngineCharacterCache::FindOrCreate`'s new body: the deformable from
/// the costume's parts (`FEngineCharacterBodyDesc`: the body from the
/// second id, the head from the first, then the hands), marked as the
/// interface's, and its accessories (`FEngineCharacterAccessoryLink::Connect`
/// on the root bone); `None` without a deformable. The parts have their
/// finest level at every setting (`SetPart`), which `SetLod` with zeros
/// draws.
pub fn make_portrait_body(
    engine: &mut dyn crate::engine_instance::InstanceEngine,
    game: &game_sim::data::config::GameData,
    costume: &CommCostume,
) -> Option<PortraitBody> {
    let ids = costume.parts;
    let costumes = &game.costumes;
    let parts = [
        costumes.find_bodypart(0, ids[1]),
        costumes.find_bodypart(1, ids[0]),
        costumes.find_bodypart(2, ids[2]),
        costumes.find_bodypart(3, ids[3]),
    ];
    let lod = crate::base::character_object::CharacterLod::build_from(
        &parts,
        game,
        Some(&mut *engine),
        false,
    );
    let body = lod.body?;
    engine.set_character_ui(body, true);
    let accessories = hang_portrait_accessories(engine, game, body, &costume.accessories);
    Some(PortraitBody {
        costume: costume.clone(),
        body,
        anims: [None; 4],
        accessories,
    })
}

/// `FindOrCreate`'s accessory loop. Each of the first five accessories
/// (the reference's `CMP i,4 / JA` lets a fifth through, into the slot
/// past the body's four holders; no shipped costume has more than one)
/// that the costume descriptions know: its mesh loaded without extra
/// material libraries, its `hardpoint` joined to the body hardpoint of
/// the root bone's tree (a warning when it does not join; the instance is
/// kept either way), then its first material library resolved into the
/// holder.
fn hang_portrait_accessories(
    engine: &mut dyn crate::engine_instance::InstanceEngine,
    game: &game_sim::data::config::GameData,
    body: neuron_client::engine::DeformableId,
    ids: &[u32],
) -> Vec<PortraitAccessory> {
    let mut out = Vec::new();
    if ids.is_empty() {
        return out;
    }
    let root = engine.character_root(body);
    let summary = engine.hardpoints(root);
    let mut reports = game_sim::data::Reports(Vec::new());
    for id in ids.iter().take(5) {
        let Some(found) = game.costumes.accessories.get(id) else {
            out.push(PortraitAccessory::default());
            continue;
        };
        let loaded = engine.load_instance(&found.mesh, None, &[], None, &mut reports);
        let parent = summary.find_name_instance(&found.character_hardpoint);
        let connected = parent.is_some()
            && engine.connect_hardpoints(
                parent,
                &found.character_hardpoint,
                loaded.instance,
                &found.accessory_hardpoint,
            ) == 0;
        if !connected {
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                &format!(
                    "cmn\\EngineCharacter.h(78) : *** WARNING: Accessory - connection failed! \
                     ({})  acc_hp='{}'  obj_hp='{}'\n",
                    String::from_utf8_lossy(&found.mesh),
                    String::from_utf8_lossy(&found.accessory_hardpoint),
                    String::from_utf8_lossy(&found.character_hardpoint),
                ),
            );
        }
        let material = found
            .materials
            .first()
            .and_then(|path| engine.resolve_material_entry(path));
        out.push(PortraitAccessory {
            instance: loaded.instance,
            connected,
            material,
        });
    }
    out
}

/// The character cache (`G_EngineCharacterCache`), by costume, and the
/// characters' animations its bodies play (`G_CharacterInfoDb`). The client
/// keeps one for the whole run, as the reference's globals are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PortraitBodies {
    pub bodies: Vec<PortraitBody>,
    pub character_info: crate::base::character_info::CharacterInfoDb,
}

impl PortraitBodies {
    /// `FEngineCharacterCache::DeleteAll` (`~HUD_Receiver`): every body's
    /// animations stopped, its accessories' instances and materials given
    /// back, then the body destroyed (`FEngineCharacterBody::Reset`). The
    /// animations' database stays.
    pub fn delete_all(&mut self, engine: &mut dyn crate::engine_instance::InstanceEngine) {
        for body in self.bodies.drain(..) {
            Self::reset(body, engine);
        }
    }

    /// One body's `Reset`.
    pub fn delete(
        &mut self,
        body: neuron_client::engine::DeformableId,
        engine: &mut dyn crate::engine_instance::InstanceEngine,
    ) {
        if let Some(at) = self.bodies.iter().position(|b| b.body == body) {
            Self::reset(self.bodies.remove(at), engine);
        }
    }

    fn reset(body: PortraitBody, engine: &mut dyn crate::engine_instance::InstanceEngine) {
        for handle in body.anims.into_iter().flatten() {
            engine.stop_character_motion(body.body, handle);
        }
        for accessory in body.accessories {
            if let Some(instance) = accessory.instance {
                engine.destroy_instance(instance);
            }
            if let Some(entry) = accessory.material {
                engine.release_material_entry(entry);
            }
        }
        engine.destroy_character(body.body);
    }

    /// The animations' database read, once.
    pub fn load_animations(
        &mut self,
        engine: &mut dyn crate::engine_instance::InstanceEngine,
        game: &game_sim::data::config::GameData,
    ) {
        if !self.character_info.is_loaded() {
            self.character_info
                .load(&game.costumes.animation_names, &mut |file| {
                    engine.load_character_animations(file)
                });
        }
    }
}

impl CommInboxes {
    /// `ClientSendComm`: the message joins the player's inbox when the
    /// player's ship sends or receives it, the others' otherwise; false
    /// when that inbox is full ("inbox overflow"). The message's
    /// attenuation and result start at 0.
    pub fn send(&mut self, player: Option<u32>, mut msg: CommMessage) -> bool {
        msg.text_ids.truncate(16);
        msg.attenuation = 0.0;
        msg.result = CommResult::Success;
        let inbox = if player.is_some_and(|p| p == msg.sender || p == msg.receiver) {
            &mut self.player
        } else {
            &mut self.other
        };
        if inbox.records.len() >= INBOX_CAPACITY {
            return false;
        }
        inbox.records.push_back(msg);
        true
    }

    /// `HUD_Receiver::Init`: both emptied.
    pub fn clear(&mut self) {
        self.player.records.clear();
        self.other.records.clear();
    }
}

/// A playing sound source, the host's handle.
pub type SourceId = u32;

/// What the comm reads of the client and plays.
pub trait CommHost {
    /// `GetPerfOptionSlot(5) > 0.0` (`USE_DYNAMIC_COMM_HEAD`): the talking
    /// head draws its portrait.
    fn dynamic_comm_head(&self) -> bool {
        false
    }
    /// `G_EngineCharacterCache.FindOrCreate(costume)` with
    /// `get_costume_gender(costume)`: the body, made for the interface's
    /// draw, and the gender; `None` without a body.
    fn portrait_body(
        &mut self,
        _costume: &CommCostume,
    ) -> Option<(neuron_client::engine::DeformableId, i32)> {
        None
    }
    /// `IDeformable::SetHeight`, `SetPosePos` and `SetPoseOri` on the body.
    fn pose_portrait(
        &mut self,
        _body: neuron_client::engine::DeformableId,
        _pos: [f32; 3],
        _orient: [f32; 9],
        _height: f32,
    ) {
    }
    /// `FEngineCharacterBody::Advance(dt)`: the body's animations walked.
    fn advance_portrait(&mut self, _body: neuron_client::engine::DeformableId, _dt: f32) {}
    /// `Appearance`'s two passes over the voice profile's scripts on the
    /// body, with the warm-up between them.
    fn animate_portrait(&mut self, _body: neuron_client::engine::DeformableId, _voice: u32) {}
    /// `LookupClientVoice(voice)` found a profile.
    fn has_voice(&self, voice: u32) -> bool;
    /// The profile's message `msg` (`FindMessage`) and its priority
    /// (`GetPriority`), `None` without one.
    fn message_priority(&self, voice: u32, msg: u32) -> Option<i32>;
    /// `PlayClientSoundArch` of the message's archetype with the
    /// attenuation (dB): the source, `None` when it did not start.
    fn play_line(&mut self, voice: u32, msg: u32, attenuation: f32) -> Option<SourceId>;
    /// The source's `IsFinished`.
    fn is_finished(&self, source: SourceId) -> bool;
    /// The source's length in milliseconds, 0 without one (the play-test
    /// trace).
    fn duration_ms(&self, _source: SourceId) -> u32 {
        0
    }
    /// `SetAttenuation` (dB).
    fn set_attenuation(&mut self, source: SourceId, attenuation: f32);
    /// `SetPan`.
    fn set_pan(&mut self, _source: SourceId, _pan: f32) {}
    /// The sound listener's orientation, nine rotation floats then its
    /// position (`GetClientSoundListenerObject`'s `GetOrientation`), `None`
    /// without one.
    fn listener(&self) -> Option<[f32; 12]> {
        None
    }
    /// `GetSpaceScriptCameraLatch`: a space script's camera is up.
    fn space_script_camera(&self) -> bool {
        false
    }
    /// The duck's and the pan's configuration.
    fn sound(&self) -> CommSound {
        CommSound::default()
    }
    /// The caption's names of the speaker, `None` without them.
    fn speaker_names(&self, _id: u32) -> Option<SpeakerNames> {
        None
    }
    /// `GetIdsStringWWithRawFallback` (0x100 units).
    fn ids_text(&self, _ids: u32) -> Vec<u16> {
        Vec::new()
    }
    /// `Stop` and `Release`.
    fn stop(&mut self, source: SourceId);
    /// `PushClientSoundDucking`, `PopClientSoundDucking`.
    fn push_ducking(&mut self) {}
    fn pop_ducking(&mut self) {}
    /// The play order's resource string (`GetIdsStringW`), `None` when
    /// it does not load.
    fn ids_string(&self, ids: u32) -> Option<Vec<u16>>;
    /// The object of an id (`CommObjectOf`, the client's objects): its
    /// position and radius, `None` without one.
    fn object(&self, id: u32) -> Option<(Vector, f32)>;
    /// The world's object of an id (`WatchableOf(CommObjectOf(id))`), which
    /// the channel watches: it lives on when the client lets go of it, as
    /// with a ship that goes to another system.
    fn watch(&self, id: u32) -> Option<ObjHandle>;
    /// The place of a watched object while it lives
    /// (`SimpleOfWatchable`), wherever it is.
    fn watched(&self, speaker: ObjHandle) -> Option<Vector>;
    /// The player's object id (`GetPlayerObjRW()->get_id()`), its
    /// position (the HUD's target), `None` without one.
    fn player(&self) -> Option<(u32, Vector)>;
    /// `IsLetterboxVisible`.
    fn letterbox(&self) -> bool {
        false
    }
    /// `PlayOrRewindUiSoundSlot`.
    fn play_ui_sound(&mut self, _slot: u32) {}
    /// The comm's constants (`CommConstants`).
    fn constants(&self) -> CommConstants;
    /// The oracle's `commdispatch` record of a message `Dispatch` took
    /// (PT20); nothing by default.
    fn dispatched(&mut self, _record: DispatchRecord) {}
}

/// How `HUD_Receiver::Dispatch` took a message, for the oracle's
/// `commdispatch` record (PT20).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DispatchRecord {
    /// The player's slot (A) or the others' (B).
    pub player_slot: bool,
    pub sender: u32,
    pub receiver: u32,
    pub voice: u32,
    pub caption: u32,
    /// `invalid`, `cancelled`, `chatter`, `head` or `noportrait`.
    pub way: &'static str,
    pub no_costume: bool,
    /// `IsLetterboxVisible` as the branch read it.
    pub letterbox: bool,
}

/// The constants the slots read (`COMM_*`, `CHATTER_*`, `WALLA_*`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CommConstants {
    pub conflict_priority_cutoff: i32,
    pub walla_priority_cutoff: i32,
    pub player_far_dist: f32,
    pub player_far_dist_atten: f32,
    pub chatter_max_dist: f32,
    pub chatter_start_atten: f32,
    pub chatter_max_dist_atten: f32,
    pub walla_max_dist: f32,
    pub walla_start_atten: f32,
    pub walla_max_dist_atten: f32,
}

/// One queued line (`FCommLine`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CommLine {
    msg: u32,
    source: Option<SourceId>,
}

/// `FCommChannel` with its `FCommVoice` base, without the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommChannel {
    lines: Vec<CommLine>,
    cursor: usize,
    voice: u32,
    /// The watched speaker (`Speaker`), and whether it is watched
    /// (`bWatchSpeaker`).
    speaker: u32,
    watch_speaker: bool,
    /// The speaker's object in the world, which the watch follows.
    watched: Option<ObjHandle>,
    timer: f32,
    ducking: bool,
    attenuation: f32,
    pub duck_db: f32,
    positional: bool,
    pub linger: f32,
    was_busy: bool,
    /// What `CommComplete` reports.
    complete: (u32, u32, u32),
    /// `bNoPortrait`: `Appearance` found the portrait detail off.
    pub no_portrait: bool,
    /// `Body`: the speaker's body the talking head draws (the character
    /// cache's, `G_EngineCharacterCache.FindOrCreate`), `None` without one.
    pub body: Option<neuron_client::engine::DeformableId>,
    /// `SpeakerRotate`, `MaleOffset`, `FemaleOffset`: the body's pose, the
    /// receiver's for channel A, zero for channel B.
    pub pose: PortraitPose,
    /// The talking head's window (`FCommWindow`'s `bOpen`,
    /// `bOpenRequest`, `bCloseRequest`; its layout and draw are D1115's).
    pub window_open: bool,
    pub window_open_request: bool,
    pub window_close_request: bool,
    /// `FCommWindow::OpenFraction` as the last tick left it (1 open, 0
    /// closed).
    pub window_fraction: f32,
    /// The last tick ran past its open test, so the window's `Layout` (and
    /// the camera's viewport) is due with [`Self::window_fraction`].
    pub window_layout_due: bool,
    /// The caption control (`CommText`) exists.
    caption: bool,
    /// What the receiver does to the caption control, in order.
    pub caption_ops: Vec<CaptionOp>,
}

/// A change to the comm's caption control (`CommText`, a "TextControl"
/// under the receiver), which the receiver's window applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptionOp {
    /// `Win3DDeleteTree(CommText)`.
    Delete,
    /// `WinFactoryCreate("CommText", "TextControl", receiver)`, shown and
    /// set up (`Init`, multi-line, the HUD's chrome colour), with its text
    /// when there is one (`SetText`).
    Create(Option<Vec<u16>>),
    /// `CloseWindow`: hidden (flags without 3).
    Hide,
}

/// What the caption reads of the speaker (`Appearance`'s name lines).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpeakerNames {
    /// `GetShipPilotName` (a ship's `get_pilot_name`), `None` or empty
    /// without one.
    pub pilot: Option<Vec<u16>>,
    /// A ship's `get_group_name`, `None` for another object.
    pub group_ids: Option<u32>,
    /// `GetObjectIdsName`.
    pub object_ids: u32,
}

/// `Appearance`'s caption text: the speaker's pilot name, its group's name
/// (a ship), else the object's name; then the message's name ids while
/// fewer than two lines; `None` with no line.
#[must_use]
pub fn caption_text(
    speaker: Option<&SpeakerNames>,
    name_ids: u32,
    ids: &mut dyn FnMut(u32) -> Vec<u16>,
) -> Option<Vec<u16>> {
    let newline = u16::from(b'\n');
    let mut text = Vec::new();
    let mut lines = 0;
    if let Some(s) = speaker {
        if let Some(pilot) = s.pilot.as_ref().filter(|p| !p.is_empty()) {
            text.extend_from_slice(pilot);
            lines = 1;
        }
        if let Some(group) = s.group_ids.filter(|&g| g != 0) {
            if lines > 0 {
                text.push(newline);
            }
            text.extend(ids(group));
            lines += 1;
        }
        if lines == 0 && s.object_ids != 0 {
            text.extend(ids(s.object_ids));
            lines = 1;
        }
    }
    if name_ids != 0 && lines < 2 {
        if lines > 0 {
            text.push(newline);
        }
        text.extend(ids(name_ids));
        lines += 1;
    }
    (lines > 0).then_some(text)
}

/// `IServer::CommComplete`'s arguments: the sender, the receiver, the
/// last message id and the result (`SUCCESS` 0, `CANCELLED` 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommCompleted {
    pub sender: u32,
    pub receiver: u32,
    pub msg: u32,
    pub result: CommResult,
}

impl CommCompleted {
    /// `FLPACKET_CLIENT_COMMCOMPLETE`.
    #[must_use]
    pub fn packet(&self) -> game_sim::protocol::to_server::CommComplete {
        game_sim::protocol::to_server::CommComplete {
            field_00: self.sender,
            field_04: self.receiver,
            field_08: self.msg,
            field_0c: match self.result {
                CommResult::Success => 0,
                CommResult::Cancelled => 2,
            },
        }
    }
}

#[cfg(test)]
impl CommChannel {
    /// The watched speaker, as a message's `play` sets it (tests).
    pub(crate) fn set_speaker_for_test(&mut self, speaker: u32) {
        self.speaker = speaker;
    }
}

impl CommChannel {
    /// `StopLines`, `DropDucking`, `ResetState` (the cursor is kept).
    fn stop_voice(&mut self, host: &mut dyn CommHost) {
        for line in self.lines.drain(..) {
            if let Some(s) = line.source {
                host.stop(s);
            }
        }
        if self.ducking {
            host.pop_ducking();
            self.ducking = false;
        }
        self.speaker = 0;
        self.watched = None;
        self.timer = 0.0;
        self.attenuation = 0.0;
        self.duck_db = 0.0;
        self.watch_speaker = true;
        self.positional = true;
    }

    /// `~FCommChannel`: the lines' sources stopped and released, the ducking
    /// let go.
    fn end(&mut self, sound: &mut dyn crate::audio::SoundCalls) {
        for source in self.lines.drain(..).filter_map(|line| line.source) {
            sound.release_source(neuron_client::audio::client::SourceKey(source));
        }
        if std::mem::take(&mut self.ducking) {
            sound.pop_ducking();
        }
    }

    /// `FCommChannel::Reset` (and `PlayNoPortrait`'s head): the voice
    /// stopped, the portrait flag cleared.
    pub fn reset(&mut self, host: &mut dyn CommHost) {
        self.delete_caption();
        self.stop_voice(host);
        self.was_busy = false;
        self.complete = (0, 0, 0);
        self.body = None;
        self.no_portrait = false;
    }

    /// `FCommVoice::Play`: the lines in the play order (the permutation
    /// string's numbers, else the given order), each with its profile
    /// message; the sender watched; the first line played.
    pub fn play(
        &mut self,
        host: &mut dyn CommHost,
        msg: &CommMessage,
        duck: bool,
        positional: bool,
    ) {
        self.complete = (0, 0, 0);
        self.attenuation = msg.attenuation;
        self.positional = positional;
        self.voice = msg.voice;
        for line in self.lines.drain(..) {
            if let Some(s) = line.source {
                host.stop(s);
            }
        }
        let count = msg.text_ids.len();
        let order: Vec<i64> = if msg.permutation_ids != 0 {
            host.ids_string(msg.permutation_ids)
                .map(|text| permutation(&text))
                .unwrap_or_default()
        } else {
            (0..count as i64).collect()
        };
        let mut last = 0;
        for (index, &part) in order.iter().enumerate().take(count) {
            let _ = index;
            // A negative index reads below the ids in the reference
            // (D2015); it is skipped here.
            let Ok(part) = usize::try_from(part) else {
                continue;
            };
            let Some(&id) = msg.text_ids.get(part) else {
                continue;
            };
            if host.message_priority(msg.voice, id).is_none() {
                continue;
            }
            self.lines.push(CommLine {
                msg: id,
                source: None,
            });
            last = id;
        }
        if self.lines.is_empty() {
            return;
        }
        self.complete = (msg.sender, msg.receiver, last);
        self.speaker = msg.sender;
        self.watched = (msg.sender != 0).then(|| host.watch(msg.sender)).flatten();
        self.watch_speaker = msg.sender != 0;
        self.timer = 0.0;
        self.cursor = 0;
        self.play_line(host, 0);
        if duck {
            host.push_ducking();
            self.ducking = true;
        }
    }

    /// `FCommVoice::PlayLine`: the line's source at the attenuation and
    /// duck; one that does not start holds the slot for 3 s.
    fn play_line(&mut self, host: &mut dyn CommHost, index: usize) {
        let atten = (f64::from(self.attenuation) + f64::from(self.duck_db)) as f32;
        let Some(line) = self.lines.get(index).copied() else {
            return;
        };
        match host.play_line(self.voice, line.msg, atten) {
            Some(source) => {
                host.set_attenuation(source, atten);
                self.lines[index].source = Some(source);
                let ms = host.duration_ms(source);
                neuron_core::diag::play_trace::line(|| {
                    format!(
                        "client comm line {index} ({:#x}) started, source {source}, {ms} ms",
                        line.msg
                    )
                });
            }
            None => {
                self.timer = LINE_RETRY_SECONDS;
                neuron_core::diag::play_trace::line(|| {
                    format!(
                        "client comm line {index} ({:#x}) did not start: {LINE_RETRY_SECONDS} s retry",
                        line.msg
                    )
                });
            }
        }
    }

    /// `FCommChannel::TickVoice`: the lines advance as each finishes (a
    /// gone speaker or no lines stops them); then the slot stays busy while
    /// the speaker is watched and there, or the window is open, or the
    /// linger runs. The single-player server hears when it stops being
    /// busy. True when the slot is free.
    pub fn tick(
        &mut self,
        host: &mut dyn CommHost,
        dt: f32,
        single_player: bool,
        completed: &mut Vec<CommCompleted>,
    ) -> bool {
        let speaker_gone =
            |host: &dyn CommHost, s: Option<ObjHandle>| s.and_then(|h| host.watched(h)).is_none();
        if (self.watch_speaker && speaker_gone(host, self.watched)) || self.lines.is_empty() {
            self.stop_voice(host);
        } else {
            let current = self.lines[self.cursor];
            let mut pan_value = 0.0;
            if !host.space_script_camera()
                && self.positional
                && let (Some(speaker), Some(view)) =
                    (self.watched.and_then(|h| host.watched(h)), host.listener())
            {
                pan_value = speaker_pan(speaker, &view, &host.sound());
            }
            let atten = (f64::from(self.duck_db) + f64::from(self.attenuation)) as f32;
            if let Some(s) = current.source {
                host.set_pan(s, pan_value);
                host.set_attenuation(s, atten);
            }
            if current.source.is_some_and(|s| host.is_finished(s)) {
                neuron_core::diag::play_trace::line(|| {
                    format!(
                        "client comm line {} ({:#x}) finished",
                        self.cursor, current.msg
                    )
                });
                self.cursor += 1;
                if self.cursor == self.lines.len() {
                    self.stop_voice(host);
                } else {
                    self.play_line(host, self.cursor);
                }
            } else if self.timer > 0.0 {
                self.timer = (f64::from(self.timer) - f64::from(dt)) as f32;
                if self.timer < 0.0 {
                    neuron_core::diag::play_trace::line(|| {
                        format!(
                            "client comm line {} ({:#x}): the retry ran out, the voice stops",
                            self.cursor, current.msg
                        )
                    });
                    self.stop_voice(host);
                }
            }
        }
        let mut busy = self.window_open && !self.window_close_request;
        if !self.watch_speaker || !speaker_gone(host, self.watched) {
            busy = true;
        } else if !busy {
            if self.linger > 0.0 {
                self.linger = (f64::from(self.linger) - f64::from(dt)) as f32;
            }
            busy = self.linger > 0.0;
        }
        if self.was_busy {
            if !busy {
                self.was_busy = false;
                if single_player {
                    completed.push(self.completed(CommResult::Success));
                }
            }
        } else if busy {
            self.was_busy = true;
        }
        !busy
    }

    /// `FCommChannel::Cancel`: the server told (single player), the voice
    /// stopped.
    pub fn cancel(
        &mut self,
        host: &mut dyn CommHost,
        single_player: bool,
        completed: &mut Vec<CommCompleted>,
    ) {
        if self.window_open && !self.window_close_request {
            self.close_window();
        }
        if single_player {
            completed.push(self.completed(CommResult::Cancelled));
        }
        self.stop_voice(host);
    }

    /// `CloseWindow`.
    fn close_window(&mut self) {
        self.window_open_request = false;
        self.window_close_request = true;
        self.body = None;
        if self.caption {
            self.caption_ops.push(CaptionOp::Hide);
        }
    }

    /// `Win3DDeleteTree(CommText)` when there is one.
    fn delete_caption(&mut self) {
        if self.caption {
            self.caption_ops.push(CaptionOp::Delete);
            self.caption = false;
        }
    }

    /// `Appearance`: the caption deleted, the voice stopped, the speaker
    /// watched, the window opening; without the portrait detail the channel
    /// has no portrait (`bNoPortrait`), with it the speaker's body posed and
    /// its voice's animations played; the caption made with the
    /// speaker's and the message's names.
    fn appearance(
        &mut self,
        host: &mut dyn CommHost,
        speaker: u32,
        name_ids: u32,
        costume: &CommCostume,
        voice: u32,
    ) {
        self.delete_caption();
        self.stop_voice(host);
        self.body = None;
        self.was_busy = false;
        self.complete = (0, 0, 0);
        self.speaker = speaker;
        self.watched = host.watch(speaker);
        self.window_open_request = true;
        self.window_close_request = false;
        self.window_open = true;
        self.no_portrait = !host.dynamic_comm_head();
        // The head above detail level 0: the speaker's body, posed by its
        // gender's offset (a male's for any other, with a warning) and the
        // speaker's rotation, its height the offset's.
        if !self.no_portrait
            && let Some((body, gender)) = host.portrait_body(costume)
        {
            self.body = Some(body);
            let offset = match gender {
                1 => self.pose.male,
                2 => self.pose.female,
                _ => {
                    neuron_core::diag::dump(
                        neuron_core::diag::DumpFlags::WARNING,
                        "Client\\Space\\HUD_Comm.cpp(1315) : *** WARNING: Invalid gender for comm \
                         appearance\n",
                    );
                    self.pose.male
                }
            };
            let m = self.pose.rotate.m;
            let orient = [
                m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
            ];
            host.pose_portrait(body, [offset.x, offset.y, offset.z], orient, offset.y);
            host.animate_portrait(body, voice);
        }
        // The caption: the speaker's names while it is there, then the
        // message's.
        let names = host.object(speaker).and(host.speaker_names(speaker));
        let text = caption_text(names.as_ref(), name_ids, &mut |ids| host.ids_text(ids));
        self.caption_ops.push(CaptionOp::Create(text));
        self.caption = true;
    }

    /// `FCommChannel::WindowTick`: an open window takes its open request
    /// (fully open) or close request (shut), its layout is due
    /// ([`Self::window_layout_due`], which the receiver's window runs), the
    /// body advances by the frame's time, and one whose watched speaker is
    /// gone starts closing.
    pub fn window_tick(&mut self, host: &mut dyn CommHost, dt: f32) {
        self.window_layout_due = false;
        if !self.window_open {
            return;
        }
        if self.window_open_request {
            self.window_fraction = 1.0;
            self.window_open_request = false;
        } else if self.window_close_request {
            self.window_fraction = 0.0;
            self.window_close_request = false;
            self.window_open = false;
        }
        self.window_layout_due = true;
        if !self.window_open {
            return;
        }
        // The body advanced by the frame's time in steps of 0.2 at most.
        if let Some(body) = self.body
            && dt > 0.0
        {
            let mut remaining = dt;
            loop {
                let step = if remaining < ADVANCE_STEP {
                    remaining
                } else {
                    ADVANCE_STEP
                };
                host.advance_portrait(body, step);
                let left = f64::from(remaining) - f64::from(step);
                remaining = left as f32;
                #[allow(clippy::neg_cmp_op_on_partial_ord)]
                if !(left > 0.0) {
                    break;
                }
            }
        }
        if self.watch_speaker
            && self.watched.and_then(|h| host.watched(h)).is_none()
            && !self.window_close_request
        {
            self.close_window();
        }
    }

    fn completed(&self, result: CommResult) -> CommCompleted {
        CommCompleted {
            sender: self.complete.0,
            receiver: self.complete.1,
            msg: self.complete.2,
            result,
        }
    }
}

/// The play order's numbers (`wcstol` after spaces, tabs and commas).
fn permutation(text: &[u16]) -> Vec<i64> {
    let s = String::from_utf16_lossy(text);
    let mut out = Vec::new();
    let mut rest = s.as_str();
    loop {
        rest = rest.trim_start_matches([' ', '\t', ',']);
        let digits = rest
            .char_indices()
            .take_while(|&(i, c)| c.is_ascii_digit() || (i == 0 && (c == '-' || c == '+')))
            .count();
        let Ok(v) = rest[..digits].parse::<i64>() else {
            break;
        };
        out.push(v);
        rest = &rest[digits..];
    }
    out
}

/// `FCommSlot`: an inbox's slot, its channel and the priority playing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommSlot {
    pub channel: CommChannel,
    pub priority: i32,
    pub active: bool,
    pub deferred: bool,
}

/// The speaker in the listener's frame (the view's columns, `y` negated),
/// then [`pan`].
fn speaker_pan(speaker: Vector, view: &[f32; 12], sound: &CommSound) -> f32 {
    let dx = f64::from((f64::from(speaker.x) - f64::from(view[9])) as f32);
    let dy = f64::from((f64::from(speaker.y) - f64::from(view[10])) as f32);
    let dz = f64::from((f64::from(speaker.z) - f64::from(view[11])) as f32);
    let v = |i: usize| f64::from(view[i]);
    let x = (dz * v(6) + dy * v(3) + dx * v(0)) as f32;
    let y = (-(dz * v(7) + dy * v(4) + dx * v(1))) as f32;
    let z = (dz * v(8) + dy * v(5) + dx * v(2)) as f32;
    pan(x, y, z, sound)
}

/// The receiver's two slots: A over the player's inbox (with the talking
/// head), B over the others'; and the comm's duck.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommSlots {
    pub a: CommSlot,
    pub b: CommSlot,
    pub duck: CommDuck,
}

impl CommSlots {
    /// The two channels' watched speakers (`ChannelB.Speaker`, then
    /// `ChannelA.Speaker`), 0 for none: what `HudCommIsWatchedObjectId`
    /// compares an object's id with.
    #[must_use]
    pub fn watched_ids(&self) -> [u32; 2] {
        [self.b.channel.speaker, self.a.channel.speaker]
    }

    /// `~HUD_Receiver`'s two channels: what still plays ends with the HUD.
    pub fn end(&mut self, sound: &mut dyn crate::audio::SoundCalls) {
        for slot in [&mut self.b, &mut self.a] {
            slot.channel.end(sound);
        }
    }
}

/// `HudCommIsWatchedObjectId(id)` over [`CommSlots::watched_ids`].
#[must_use]
pub fn is_watched_object_id(watched: [u32; 2], id: u32) -> bool {
    id != 0 && watched.contains(&id)
}

/// The host the slots run over: the client's, with `PushCommDuck` and
/// `FCommDuck::Release` keeping the comm's duck beside the sound's ducking.
struct DuckHost<'a> {
    inner: &'a mut dyn CommHost,
    duck: &'a mut CommDuck,
}

impl CommHost for DuckHost<'_> {
    fn dynamic_comm_head(&self) -> bool {
        self.inner.dynamic_comm_head()
    }
    fn portrait_body(
        &mut self,
        costume: &CommCostume,
    ) -> Option<(neuron_client::engine::DeformableId, i32)> {
        self.inner.portrait_body(costume)
    }
    fn pose_portrait(
        &mut self,
        body: neuron_client::engine::DeformableId,
        pos: [f32; 3],
        orient: [f32; 9],
        height: f32,
    ) {
        self.inner.pose_portrait(body, pos, orient, height);
    }
    fn advance_portrait(&mut self, body: neuron_client::engine::DeformableId, dt: f32) {
        self.inner.advance_portrait(body, dt);
    }
    fn animate_portrait(&mut self, body: neuron_client::engine::DeformableId, voice: u32) {
        self.inner.animate_portrait(body, voice);
    }
    fn has_voice(&self, voice: u32) -> bool {
        self.inner.has_voice(voice)
    }
    fn message_priority(&self, voice: u32, msg: u32) -> Option<i32> {
        self.inner.message_priority(voice, msg)
    }
    fn play_line(&mut self, voice: u32, msg: u32, attenuation: f32) -> Option<SourceId> {
        self.inner.play_line(voice, msg, attenuation)
    }
    fn is_finished(&self, source: SourceId) -> bool {
        self.inner.is_finished(source)
    }
    fn duration_ms(&self, source: SourceId) -> u32 {
        self.inner.duration_ms(source)
    }
    fn set_attenuation(&mut self, source: SourceId, attenuation: f32) {
        self.inner.set_attenuation(source, attenuation);
    }
    fn set_pan(&mut self, source: SourceId, pan: f32) {
        self.inner.set_pan(source, pan);
    }
    fn listener(&self) -> Option<[f32; 12]> {
        self.inner.listener()
    }
    fn space_script_camera(&self) -> bool {
        self.inner.space_script_camera()
    }
    fn sound(&self) -> CommSound {
        self.inner.sound()
    }
    fn speaker_names(&self, id: u32) -> Option<SpeakerNames> {
        self.inner.speaker_names(id)
    }
    fn ids_text(&self, ids: u32) -> Vec<u16> {
        self.inner.ids_text(ids)
    }
    fn stop(&mut self, source: SourceId) {
        self.inner.stop(source);
    }
    fn push_ducking(&mut self) {
        self.inner.push_ducking();
        let sound = self.inner.sound();
        self.duck.push(&sound);
    }
    fn pop_ducking(&mut self) {
        self.inner.pop_ducking();
        let sound = self.inner.sound();
        self.duck.release(&sound);
    }
    fn ids_string(&self, ids: u32) -> Option<Vec<u16>> {
        self.inner.ids_string(ids)
    }
    fn object(&self, id: u32) -> Option<(Vector, f32)> {
        self.inner.object(id)
    }
    fn watch(&self, id: u32) -> Option<ObjHandle> {
        self.inner.watch(id)
    }
    fn watched(&self, speaker: ObjHandle) -> Option<Vector> {
        self.inner.watched(speaker)
    }
    fn player(&self) -> Option<(u32, Vector)> {
        self.inner.player()
    }
    fn letterbox(&self) -> bool {
        self.inner.letterbox()
    }
    fn play_ui_sound(&mut self, slot: u32) {
        self.inner.play_ui_sound(slot);
    }
    fn constants(&self) -> CommConstants {
        self.inner.constants()
    }
    fn dispatched(&mut self, record: DispatchRecord) {
        self.inner.dispatched(record);
    }
}

/// `MaxVoicePriority`: the highest priority of the message's lines in its
/// voice, -100 without the profile or a line.
fn max_priority(host: &dyn CommHost, msg: &CommMessage) -> i32 {
    if !host.has_voice(msg.voice) {
        return -100;
    }
    msg.text_ids
        .iter()
        .filter_map(|&id| host.message_priority(msg.voice, id))
        .fold(-100, i32::max)
}

impl CommSlots {
    /// `HUD_Receiver::Update`'s slot step for both slots (A over the
    /// player's inbox, then B); the `CommComplete`s for the server, in
    /// order.
    pub fn update(
        &mut self,
        host: &mut dyn CommHost,
        inboxes: &mut CommInboxes,
        dt: f32,
        single_player: bool,
    ) -> Vec<CommCompleted> {
        let mut completed = Vec::new();
        {
            let mut host = DuckHost {
                inner: &mut *host,
                duck: &mut self.duck,
            };
            update_slot(
                &mut self.a,
                &mut inboxes.player,
                &mut host,
                dt,
                single_player,
                true,
                &mut completed,
            );
            update_slot(
                &mut self.b,
                &mut inboxes.other,
                &mut host,
                dt,
                single_player,
                false,
                &mut completed,
            );
        }
        // The duck's fade into channel B's lines, then channel A's window.
        self.duck.fade(dt);
        self.b.channel.duck_db = self.duck.current_db;
        self.a.channel.window_tick(host, dt);
        completed
    }
}

/// `HUD_Receiver::UpdateSlot`.
fn update_slot(
    slot: &mut CommSlot,
    inbox: &mut CommInbox,
    host: &mut dyn CommHost,
    dt: f32,
    single_player: bool,
    talking_head: bool,
    completed: &mut Vec<CommCompleted>,
) {
    let finished = slot.channel.tick(host, dt, single_player, completed);
    if finished {
        slot.priority = 0;
        slot.active = false;
    }
    let Some(head) = inbox.records.front() else {
        return;
    };
    let best = max_priority(host, head);
    let cancelled = |msg: CommMessage, completed: &mut Vec<CommCompleted>| {
        if single_player {
            completed.push(CommCompleted {
                sender: msg.sender,
                receiver: msg.receiver,
                msg: msg.last_text_id(),
                result: CommResult::Cancelled,
            });
        }
    };
    // A negative-priority head drops itself under something higher.
    let mut dropped = false;
    if best < 0 && slot.active && best < slot.priority {
        if let Some(msg) = inbox.records.pop_front() {
            cancelled(msg, completed);
        }
        dropped = true;
    }
    // A negative-priority message playing is cut by anything above it.
    if slot.active && slot.priority < 0 && best > slot.priority {
        slot.channel.cancel(host, single_player, completed);
    }
    if dropped {
        return;
    }
    if finished {
        if let Some(msg) = inbox.records.pop_front() {
            dispatch(slot, msg, host, single_player, talking_head, completed);
        }
        slot.deferred = false;
    } else if best > host.constants().conflict_priority_cutoff {
        slot.deferred = true;
    } else if let Some(msg) = inbox.records.pop_front() {
        cancelled(msg, completed);
    }
}

/// `HUD_Receiver::Dispatch`: the distance attenuation against the player,
/// then someone else's chatter positional, a message to the player with a
/// costume the talking head (its window is D1115's), any other without a
/// portrait.
fn dispatch(
    slot: &mut CommSlot,
    mut msg: CommMessage,
    host: &mut dyn CommHost,
    single_player: bool,
    talking_head: bool,
    completed: &mut Vec<CommCompleted>,
) {
    neuron_core::diag::play_trace::line(|| {
        format!(
            "client comm dispatched {:#x} -> {:#x}, voice {:#x}, lines {:x?}",
            msg.sender, msg.receiver, msg.voice, msg.text_ids
        )
    });
    let record = |msg: &CommMessage, way: &'static str, letterbox: bool| DispatchRecord {
        player_slot: talking_head,
        sender: msg.sender,
        receiver: msg.receiver,
        voice: msg.voice,
        caption: msg.caption_ids,
        way,
        no_costume: msg.costume.is_empty(),
        letterbox,
    };
    if !host.has_voice(msg.voice) {
        // The message is dropped without a `CommComplete`, so a mission
        // waiting on it (`Cnd_CommComplete`) waits for good: the warning
        // names the voice in `FLSpew.txt`.
        neuron_core::diag::dump(
            neuron_core::diag::DumpFlags::WARNING,
            &format!(
                "Client\\Space\\HUD_Comm.cpp(2356) : *** WARNING: invalid VOICE id ({}) attempted to speak",
                msg.voice
            ),
        );
        let letterbox = host.letterbox();
        host.dispatched(record(&msg, "invalid", letterbox));
        return;
    }
    let c = host.constants();
    msg.attenuation = 0.0;
    let player = host.player();
    let is_player = |id: u32| player.is_some_and(|(p, _)| p == id);
    let cancel = |msg: &CommMessage, completed: &mut Vec<CommCompleted>| {
        if single_player {
            completed.push(CommCompleted {
                sender: msg.sender,
                receiver: msg.receiver,
                msg: msg.last_text_id(),
                result: msg.result,
            });
        }
    };
    if let Some((_, target)) = player
        && msg.sender != 0
    {
        let Some((at, radius)) = host.object(msg.sender) else {
            cancel(&msg, completed);
            let letterbox = host.letterbox();
            host.dispatched(record(&msg, "cancelled", letterbox));
            return;
        };
        if !is_player(msg.sender) {
            let dx = at.x - target.x;
            let dy = at.y - target.y;
            let dz = at.z - target.z;
            let length = (f64::from(dx) * f64::from(dx)
                + f64::from(dy) * f64::from(dy)
                + f64::from(dz) * f64::from(dz))
            .sqrt();
            let distance = (length - f64::from(radius)) as f32;
            if is_player(msg.receiver) {
                msg.attenuation = if c.player_far_dist > distance {
                    0.0
                } else {
                    c.player_far_dist_atten
                };
            } else {
                let (max_dist, start, max_atten) =
                    if max_priority(host, &msg) > c.walla_priority_cutoff {
                        (
                            c.chatter_max_dist,
                            c.chatter_start_atten,
                            c.chatter_max_dist_atten,
                        )
                    } else {
                        (
                            c.walla_max_dist,
                            c.walla_start_atten,
                            c.walla_max_dist_atten,
                        )
                    };
                if f64::from(distance) <= 0.0 {
                    msg.attenuation = start;
                } else if distance > max_dist {
                    cancel(&msg, completed);
                    let letterbox = host.letterbox();
                    host.dispatched(record(&msg, "cancelled", letterbox));
                    return;
                } else {
                    msg.attenuation = ((f64::from(max_atten) - f64::from(start))
                        * (f64::from(distance) / f64::from(max_dist))
                        + f64::from(start)) as f32;
                }
            }
        }
    }
    slot.priority = max_priority(host, &msg);
    slot.active = true;
    let channel = &mut slot.channel;
    if !is_player(msg.receiver) && !is_player(msg.sender) {
        let letterbox = host.letterbox();
        host.dispatched(record(&msg, "chatter", letterbox));
        channel.reset(host);
        channel.play(host, &msg, false, true);
        channel.linger = msg.linger;
        return;
    }
    let letterbox = host.letterbox();
    if talking_head
        && is_player(msg.receiver)
        && !is_player(msg.sender)
        && !msg.costume.is_empty()
        && !letterbox
    {
        host.dispatched(record(&msg, "head", letterbox));
        channel.reset(host);
        host.play_ui_sound(TALKING_HEAD_SOUND);
        // `Appearance`: the window and the speaker's body.
        channel.appearance(host, msg.sender, msg.caption_ids, &msg.costume, msg.voice);
        channel.play(host, &msg, true, false);
        channel.linger = msg.linger;
        return;
    }
    // `PlayNoPortrait`.
    host.dispatched(record(&msg, "noportrait", letterbox));
    channel.reset(host);
    channel.play(host, &msg, false, !letterbox);
    channel.linger = msg.linger;
}

#[cfg(test)]
mod tests;

/// `HudCommPreloadCostume`: the body of each costume the server says will
/// speak (`SendServerLoadHint`) made ahead, so that its first line does not
/// wait for it; a costume without a body is reported.
pub fn preload_costumes(host: &mut dyn CommHost, costumes: &[CommCostume]) {
    for costume in costumes {
        if host.portrait_body(costume).is_none() {
            let [head, body, ..] = costume.parts.map(u32::cast_signed);
            neuron_core::diag::dump(
                neuron_core::diag::DumpFlags::WARNING,
                &format!(
                    "Client\\Space\\HUD_Comm.cpp(281) : *** WARNING: Failed to load costume \
                     {body}/{head}\n"
                ),
            );
        }
    }
}

/// `FEngineCharacterBody::Advance(dt)`: the body walked by `dt` (its
/// `AnimRate` 1); with nothing left on its list every slot emptied.
pub fn advance_portrait_body(
    engine: &mut dyn crate::engine_instance::InstanceEngine,
    portraits: &mut PortraitBodies,
    body: neuron_client::engine::DeformableId,
    dt: f32,
) {
    engine.walk_character(body, dt);
    if engine.character_list_count(body) == Some(0)
        && let Some(p) = portraits.bodies.iter_mut().find(|p| p.body == body)
    {
        p.anims = [None; 4];
    }
}

/// `Appearance`'s animations of the voice profile's `scripts` on the body:
/// each named one played from the first free slot (from the start, no
/// blend), the body advanced by 0.1, every animation stopped
/// (`StopAnimations`: `DestroyAll`), then each played again looping with a
/// blend of 0.3. An animation the database does not know, or that does not
/// start, is reported (`EngineCharacter.h`'s warning); a script without a
/// free slot is not played.
pub fn animate_portrait_body(
    engine: &mut dyn crate::engine_instance::InstanceEngine,
    portraits: &mut PortraitBodies,
    body: neuron_client::engine::DeformableId,
    scripts: &[Vec<u8>],
) {
    use neuron_client::engine::DeformablePlay;
    let looping = DeformablePlay {
        blend: 0.3,
        ..DeformablePlay::character(true)
    };
    let first = DeformablePlay::character(false);
    animate_body(engine, portraits, body, scripts, &first, &looping);
}

/// [`animate_portrait_body`]'s course with the two plays: `first` for the
/// settling, `then` from there on.
pub fn animate_body(
    engine: &mut dyn crate::engine_instance::InstanceEngine,
    portraits: &mut PortraitBodies,
    body: neuron_client::engine::DeformableId,
    scripts: &[Vec<u8>],
    first: &neuron_client::engine::DeformablePlay,
    then: &neuron_client::engine::DeformablePlay,
) {
    use neuron_client::engine::DeformablePlay;
    let play_all = |engine: &mut dyn crate::engine_instance::InstanceEngine,
                    portraits: &mut PortraitBodies,
                    play: &DeformablePlay| {
        for name in scripts.iter().filter(|n| !n.is_empty()) {
            let Some(p) = portraits.bodies.iter_mut().find(|p| p.body == body) else {
                return;
            };
            let Some(slot) = p.anims.iter().position(Option::is_none) else {
                continue;
            };
            let handle = portraits
                .character_info
                .acquire(neuron_core::id::create_id(name))
                .and_then(|(animations, script)| {
                    engine.play_character_motion(body, animations, &script, play)
                });
            match handle {
                Some(h) => p.anims[slot] = Some(h),
                None => neuron_core::diag::dump(
                    neuron_core::diag::DumpFlags::WARNING,
                    &format!(
                        "cmn\\EngineCharacter.h(503) : *** WARNING: failed to play character \
                         animation '{}'\n",
                        String::from_utf8_lossy(name)
                    ),
                ),
            }
        }
    };
    play_all(engine, portraits, first);
    // `kAppearanceWarmUp` in steps of `kAdvanceStep`: one step of 0.1.
    let mut remaining = APPEARANCE_WARM_UP;
    loop {
        let step = remaining.min(ADVANCE_STEP);
        advance_portrait_body(engine, portraits, body, step);
        let left = f64::from(remaining) - f64::from(step);
        remaining = left as f32;
        if left <= 0.0 {
            break;
        }
    }
    if let Some(p) = portraits.bodies.iter_mut().find(|p| p.body == body) {
        for slot in &mut p.anims {
            if let Some(h) = slot.take() {
                engine.stop_character_motion(body, h);
            }
        }
    }
    play_all(engine, portraits, then);
}

/// `kAppearanceWarmUp`: the pose's settle before the looping animations.
const APPEARANCE_WARM_UP: f32 = 0.1;

/// The client's comm host over its sound layer, the shared world's
/// objects and the interface.
pub struct ClientComm<'a> {
    pub sound: &'a mut dyn crate::audio::SoundCalls,
    pub world: Option<&'a game_sim::object::World>,
    pub objects: &'a crate::objects::ClientObjects,
    pub player: Option<(u32, Vector)>,
    pub letterbox: bool,
    pub ui_sounds: Vec<u32>,
    pub ids: &'a dyn Fn(u32) -> Vec<u16>,
    /// `GetPerfOptionSlot(5) > 0.0`.
    pub dynamic_comm_head: bool,
    /// The sound listener (the active space camera): its orientation and
    /// position.
    pub listener: Option<[f32; 12]>,
    /// `GetSpaceScriptCameraLatch`: a scene's camera has the view.
    pub script_camera: bool,
    /// `GetIdsStringWWithRawFallback(ids, buffer, 0x100)`.
    pub ids_text: &'a dyn Fn(u32) -> Vec<u16>,
    /// The messages dispatched this update, for the oracle (PT20).
    pub dispatches: Vec<DispatchRecord>,
    /// The engine's instance calls the talking head's body is made and
    /// posed with, `None` without an engine.
    pub instances: Option<&'a mut dyn crate::engine_instance::InstanceEngine>,
    /// The costumes' data (single player's world), `None` without it.
    pub game: Option<&'a game_sim::data::config::GameData>,
    /// The character cache's bodies (`G_EngineCharacterCache`), by costume,
    /// kept until the HUD goes ([`PortraitBodies::delete_all`]).
    pub portraits: &'a mut PortraitBodies,
}

impl CommHost for ClientComm<'_> {
    fn portrait_body(
        &mut self,
        costume: &CommCostume,
    ) -> Option<(neuron_client::engine::DeformableId, i32)> {
        let game = self.game?;
        let mut reports = game_sim::data::Reports(Vec::new());
        let gender =
            crate::base::character_object::costume_gender(game, &costume.parts, &mut reports);
        if let Some(p) = self.portraits.bodies.iter().find(|p| &p.costume == costume) {
            return Some((p.body, gender));
        }
        let engine = self.instances.as_deref_mut()?;
        let made = make_portrait_body(engine, game, costume)?;
        let body = made.body;
        self.portraits.bodies.push(made);
        Some((body, gender))
    }
    fn pose_portrait(
        &mut self,
        body: neuron_client::engine::DeformableId,
        pos: [f32; 3],
        orient: [f32; 9],
        height: f32,
    ) {
        if let Some(engine) = self.instances.as_deref_mut() {
            engine.set_character_pose(body, Some(&pos), Some(&orient), Some(height));
        }
    }
    fn advance_portrait(&mut self, body: neuron_client::engine::DeformableId, dt: f32) {
        if let Some(engine) = self.instances.as_deref_mut() {
            advance_portrait_body(engine, self.portraits, body, dt);
        }
    }
    fn animate_portrait(&mut self, body: neuron_client::engine::DeformableId, voice: u32) {
        let scripts = self.sound.voice_scripts(voice);
        let (Some(engine), Some(game)) = (self.instances.as_deref_mut(), self.game) else {
            return;
        };
        self.portraits.load_animations(engine, game);
        animate_portrait_body(engine, self.portraits, body, &scripts);
    }
    fn dispatched(&mut self, record: DispatchRecord) {
        self.dispatches.push(record);
    }
    fn dynamic_comm_head(&self) -> bool {
        self.dynamic_comm_head
    }
    fn has_voice(&self, voice: u32) -> bool {
        self.sound.has_voice(voice)
    }
    fn message_priority(&self, voice: u32, msg: u32) -> Option<i32> {
        self.sound.voice_priority(voice, msg)
    }
    fn play_line(&mut self, voice: u32, msg: u32, attenuation: f32) -> Option<SourceId> {
        self.sound
            .play_voice_line(voice, msg, attenuation)
            .map(|k| k.0)
    }
    fn is_finished(&self, source: SourceId) -> bool {
        self.sound
            .source_finished(neuron_client::audio::client::SourceKey(source))
    }
    fn duration_ms(&self, source: SourceId) -> u32 {
        self.sound
            .source_duration_ms(neuron_client::audio::client::SourceKey(source))
    }
    fn set_attenuation(&mut self, source: SourceId, attenuation: f32) {
        self.sound
            .set_source_attenuation(neuron_client::audio::client::SourceKey(source), attenuation);
    }
    fn set_pan(&mut self, source: SourceId, pan: f32) {
        self.sound
            .set_source_pan(neuron_client::audio::client::SourceKey(source), pan);
    }
    fn listener(&self) -> Option<[f32; 12]> {
        self.listener
    }
    fn space_script_camera(&self) -> bool {
        self.script_camera
    }
    fn sound(&self) -> CommSound {
        CommSound::from(&self.sound.sound_config())
    }
    /// A ship's pilot name (`GetShipPilotName`: `CShip::get_pilot_name`,
    /// its reputation vibe's display name from `Vibe::GetName`, none
    /// without the vibe), its group name (`CShip::get_group_name`: its own
    /// group name id, else its vibe's affiliation's name,
    /// `Reputation::get_name`) and its archetype's `ids_name`; any other
    /// `CEqObj` (`CommObjectOf`'s class test), a solar such as a docking
    /// ring, has no pilot or group line and its own name
    /// (`GetObjectIdsName`).
    fn speaker_names(&self, id: u32) -> Option<SpeakerNames> {
        let world = self.world?;
        let h = self.objects.find(id, 0).and_then(|(_, o)| o.handle)?;
        let o = world.get(h)?;
        if !o.is(game_sim::object::class::EQ_OBJ) {
            return None;
        }
        let Some(ship) = o.as_ship() else {
            return Some(SpeakerNames {
                pilot: None,
                group_ids: None,
                object_ids: super::target_view::object_ids_name(world, h),
            });
        };
        let object_ids = world
            .data()
            .archetypes
            .ships
            .get(&o.archetype)
            .map_or(0, |a| a.eq_obj.root.ids_name.cast_unsigned());
        let (vibes, reputation) = world.vibe_store();
        let vibe = o.as_equipped().map(|e| e.vibe);
        let pilot = vibe
            .and_then(|v| vibes.name(v))
            .map(|(_, _, display)| display);
        let group_ids = match ship.group_name_id {
            0 => vibe.map_or(0, |v| match vibes.affiliation(v, false) {
                (0, group) => reputation.get_name(group),
                _ => 0,
            }),
            id => id,
        };
        Some(SpeakerNames {
            pilot,
            group_ids: Some(group_ids),
            object_ids,
        })
    }
    fn ids_text(&self, ids: u32) -> Vec<u16> {
        (self.ids_text)(ids)
    }
    fn stop(&mut self, source: SourceId) {
        self.sound
            .release_source(neuron_client::audio::client::SourceKey(source));
    }
    fn push_ducking(&mut self) {
        self.sound.push_ducking();
    }
    fn pop_ducking(&mut self) {
        self.sound.pop_ducking();
    }
    fn ids_string(&self, ids: u32) -> Option<Vec<u16>> {
        let s = (self.ids)(ids);
        (!s.is_empty()).then_some(s)
    }
    fn object(&self, id: u32) -> Option<(Vector, f32)> {
        if id == 0 {
            return None;
        }
        let world = self.world?;
        let h = self.objects.find(id, 0).and_then(|(_, o)| o.handle)?;
        let o = world.get(h)?;
        Some((o.engine.position, world.centered_radius(h)?.0))
    }
    fn watch(&self, id: u32) -> Option<ObjHandle> {
        let h = self.objects.find(id, 0).and_then(|(_, o)| o.handle)?;
        self.watched(h).map(|_| h)
    }
    fn watched(&self, speaker: ObjHandle) -> Option<Vector> {
        let world = self.world?;
        // A ship that dies speaks on until the client lets go of it.
        let o = world.get(world.client_handle(speaker))?;
        Some(o.engine.position)
    }
    fn player(&self) -> Option<(u32, Vector)> {
        self.player
    }
    fn letterbox(&self) -> bool {
        self.letterbox
    }
    fn play_ui_sound(&mut self, slot: u32) {
        self.ui_sounds.push(slot);
    }
    fn constants(&self) -> CommConstants {
        let c = self
            .world
            .map(|w| w.data().constants.comm.clone())
            .unwrap_or_default();
        CommConstants {
            conflict_priority_cutoff: c.comm_conflict_priority_cutoff,
            walla_priority_cutoff: c.walla_priority_cutoff,
            player_far_dist: c.comm_player_far_dist,
            player_far_dist_atten: c.comm_player_far_dist_atten,
            chatter_max_dist: c.chatter_max_dist,
            chatter_start_atten: c.chatter_start_atten,
            chatter_max_dist_atten: c.chatter_max_dist_atten,
            walla_max_dist: c.walla_max_dist,
            walla_start_atten: c.walla_start_atten,
            walla_max_dist_atten: c.walla_max_dist_atten,
        }
    }
}
