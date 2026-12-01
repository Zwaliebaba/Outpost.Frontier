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
//! objects' positions and the player's id. The talking head (the window,
//! `Appearance`, the portrait's draw), the static, the pan and the duck's
//! fade come with the HUD's draw (D1115).

use std::collections::VecDeque;

use neuron_core::math::Vector;

/// `kCommInboxCapacity`.
pub const INBOX_CAPACITY: usize = 16;

/// `kLineRetrySeconds`: how long a line that would not play holds the
/// slot.
pub const LINE_RETRY_SECONDS: f32 = 3.0;

/// UI sound slot 0x2c, the talking head's chirp.
pub const TALKING_HEAD_SOUND: u32 = 0x2c;

/// `CommResult`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CommResult {
    /// `SUCCESS` (0).
    #[default]
    Success,
    /// `CANCELLED`.
    Cancelled,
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
    /// `SetAttenuation` (dB).
    fn set_attenuation(&mut self, source: SourceId, attenuation: f32);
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
        self.timer = 0.0;
        self.attenuation = 0.0;
        self.duck_db = 0.0;
        self.watch_speaker = true;
        self.positional = true;
    }

    /// `FCommChannel::Reset` (and `PlayNoPortrait`'s head): the voice
    /// stopped, the portrait flag cleared.
    pub fn reset(&mut self, host: &mut dyn CommHost) {
        self.stop_voice(host);
        self.was_busy = false;
        self.complete = (0, 0, 0);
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
            }
            None => self.timer = LINE_RETRY_SECONDS,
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
        let speaker_gone = |host: &dyn CommHost, s: u32| host.object(s).is_none();
        if (self.watch_speaker && speaker_gone(host, self.speaker)) || self.lines.is_empty() {
            self.stop_voice(host);
        } else {
            let current = self.lines[self.cursor];
            let atten = (f64::from(self.duck_db) + f64::from(self.attenuation)) as f32;
            if let Some(s) = current.source {
                host.set_attenuation(s, atten);
            }
            if current.source.is_some_and(|s| host.is_finished(s)) {
                self.cursor += 1;
                if self.cursor == self.lines.len() {
                    self.stop_voice(host);
                } else {
                    self.play_line(host, self.cursor);
                }
            } else if self.timer > 0.0 {
                self.timer = (f64::from(self.timer) - f64::from(dt)) as f32;
                if self.timer < 0.0 {
                    self.stop_voice(host);
                }
            }
        }
        let mut busy = self.window_open && !self.window_close_request;
        if !self.watch_speaker || !speaker_gone(host, self.speaker) {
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
    }

    /// `Appearance`'s window half: the voice stopped, the speaker watched,
    /// the window opening; without the portrait detail the channel has no
    /// portrait (`bNoPortrait`; the body with it is D1115's).
    fn appearance(&mut self, host: &mut dyn CommHost, speaker: u32) {
        self.stop_voice(host);
        self.was_busy = false;
        self.complete = (0, 0, 0);
        self.speaker = speaker;
        self.window_open_request = true;
        self.window_close_request = false;
        self.window_open = true;
        self.no_portrait = !host.dynamic_comm_head();
    }

    /// `FCommChannel::WindowTick` without the body: an open window takes
    /// its open request (fully open) or close request (shut), its layout is
    /// due ([`Self::window_layout_due`], which the receiver's window runs),
    /// and one whose watched speaker is gone starts closing.
    pub fn window_tick(&mut self, host: &dyn CommHost) {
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
        if self.watch_speaker && host.object(self.speaker).is_none() && !self.window_close_request {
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

/// The receiver's two slots: A over the player's inbox (with the talking
/// head), B over the others'.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommSlots {
    pub a: CommSlot,
    pub b: CommSlot,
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
        update_slot(
            &mut self.a,
            &mut inboxes.player,
            host,
            dt,
            single_player,
            true,
            &mut completed,
        );
        update_slot(
            &mut self.b,
            &mut inboxes.other,
            host,
            dt,
            single_player,
            false,
            &mut completed,
        );
        // The duck's fade into channel B's duck (D1115), then channel A's
        // window.
        self.a.channel.window_tick(host);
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
    if !host.has_voice(msg.voice) {
        // "invalid VOICE id attempted to speak".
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
        channel.reset(host);
        host.play_ui_sound(TALKING_HEAD_SOUND);
        // `Appearance`: the window (its portrait is D1115's).
        channel.appearance(host, msg.sender);
        channel.play(host, &msg, true, false);
        channel.linger = msg.linger;
        return;
    }
    // `PlayNoPortrait`.
    channel.reset(host);
    channel.play(host, &msg, false, !letterbox);
    channel.linger = msg.linger;
}

#[cfg(test)]
mod tests;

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
}

impl CommHost for ClientComm<'_> {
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
    fn set_attenuation(&mut self, source: SourceId, attenuation: f32) {
        self.sound
            .set_source_attenuation(neuron_client::audio::client::SourceKey(source), attenuation);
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
        Some((o.engine.position, o.engine.radius))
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
