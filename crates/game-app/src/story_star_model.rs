//! The story star's data model (`nn_story_star.cpp`'s cdecl functions):
//! the history of the player's objectives and log entries
//! (`G_StoryStarHistory`, newest first), the objectives waiting for the
//! banner (`G_StoryStarPending`), the objective kept aside
//! (`G_StoryStarLastObjective`), the idle time and the rank-up.
//!
//! The port: `StoryStarOnMissionMessage` (the server's
//! `SendServerSetMissionMessage`, slot 70), `StoryStarPushPending`,
//! `StoryStarAddHistory`, `StoryStarPruneHistory`, `StoryStarLoadHistory`
//! (`SendCommonSetMissionLog`, slot 97), `StoryStarResolveIds`,
//! `StoryStarReset`, `StoryStarRequeueLastObjective`,
//! `StoryStarForgetLastObjective` and `StoryStarSetRankUp`, over a
//! [`StoryStarHost`] for what they read and do outside the lists. The
//! texts they compare are formatted with their resolved values
//! (`FormatFmtStrMadLib`, `neuronet::mad_lib`). The banner window is
//! `neuronet::mission_objective`; `StoryStarTick` is the client's.

use std::collections::VecDeque;

use game_sim::data::config::GameData;
use game_sim::data::vibe::Vibes;
use game_sim::protocol::fmtstr::{FmtStr, FmtValue};

/// The objective kept aside and never queued (`kIdsDeferredObjective`).
pub const IDS_DEFERRED_OBJECTIVE: u32 = 0x549c;
/// The rank-up banner (`kIdsRankUp`).
pub const IDS_RANK_UP: u32 = 0x3d3;
/// The heading of a type-0 message whose own template is 1.
const IDS_OBJECTIVE_HEADING: u32 = 0x412;
/// The heading of types 1 and 3.
const IDS_MISSION_HEADING: u32 = 0x4cf;

/// The tags `StoryStarResolveIds` replaces: system, base, good, reputation
/// instance, faction and zone.
const RESOLVED_TAGS: [u16; 6] = [0x53, 0x42, 0x47, 0x52, 0x46, 0x5a];
/// A navigation marker becomes this tag, carrying its second dword.
const TAG_MARKER_ID: u16 = 0x4d;

/// What the data model reads and does outside its lists.
pub trait StoryStarHost {
    /// `SinglePlayer()`.
    fn single_player(&self) -> bool;
    /// `IsLetterboxVisible()`.
    fn letterbox_visible(&mut self) -> bool;
    /// `FormatFmtStrMadLib(text, buffer, capacity, true)`: the text as
    /// shown.
    fn format(&mut self, text: &FmtStr) -> Vec<u16>;
    /// `KnowledgeMapRevealFmtStr(text)`: the places it names marked known.
    fn reveal(&mut self, text: &FmtStr);
    /// `StoryStarResolveIds`' lookup of one value by its tag (`'S'` a
    /// system's `strid_name`, `'B'` a base's, `'G'` a good's `ids_name`,
    /// `'R'` a reputation instance's first name's template, `'F'` a
    /// faction's name, `'Z'` a zone's name). `None` leaves the value as it
    /// is (an unknown zone); a missing system, base, good, instance or
    /// faction answers `Some(0)`.
    fn resolve(&mut self, tag: u16, id: u32) -> Option<u32>;
    /// `IServer::SetMissionLog(connection, block)` with a packed block
    /// (`PackMissionLogData`).
    fn send_mission_log(&mut self, block: Vec<u8>);
    /// `G_MissionObjectiveWindow != nullptr`.
    fn banner_up(&mut self) -> bool;
    /// The banner unlinked and deleted with its subtree; its destructor
    /// reads whether the queue is empty then.
    fn close_banner(&mut self, pending_empty: bool);
}

/// What `StoryStarOnMissionMessage` asks of the client at its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissionLogOpen {
    /// Nothing.
    No,
    /// Types 0 and 5: the mission log comes up (the client's letterbox,
    /// cursor, story star panel and bar steps).
    Open,
}

/// The data model (`nn_story_star.cpp`'s globals).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoryStar {
    /// `G_StoryStarHistory`, newest first.
    pub history: VecDeque<FmtStr>,
    /// `G_StoryStarPending`, the banner's queue, front first.
    pub pending: VecDeque<FmtStr>,
    /// `G_StoryStarLastObjective` and `G_bStoryStarHasLastObjective`.
    pub last_objective: FmtStr,
    pub has_last_objective: bool,
    /// `G_StoryStarIdleTime`.
    pub idle_time: f32,
    /// `G_StoryStarRankUp`.
    pub rank_up: i32,
    /// `G_bNnStoryStarKeepPending`.
    pub keep_pending: bool,
    /// Counts the history's changes, for the panels' copies.
    pub history_generation: u32,
}

/// `PackMissionLogData(type, text, buffer, max)`: the type, then for type 0
/// a count of 0, for type 1 a count of 1 and the flattened text; any other
/// type writes only its own dword and an undefined count (here 0). A text
/// that does not flatten adds nothing.
#[must_use]
pub fn pack_mission_log(kind: i32, text: Option<&FmtStr>) -> Vec<u8> {
    let mut out = kind.to_le_bytes().to_vec();
    match (kind, text) {
        (1, Some(text)) => {
            out.extend_from_slice(&1i32.to_le_bytes());
            out.extend(text.flatten().unwrap_or_default());
        }
        _ => out.extend_from_slice(&0i32.to_le_bytes()),
    }
    out
}

/// `StoryStarResolveIds(text)`: each value's id replaced by the text id it
/// stands for (recursively into nested strings); a navigation marker
/// becomes an `'M'` value with its second dword.
pub fn resolve_ids(text: &mut FmtStr, host: &mut dyn StoryStarHost) {
    resolve_ids_with(text, &mut |tag, id| host.resolve(tag, id));
}

/// [`resolve_ids`] with the lookup of one value ([`StoryStarHost::resolve`]).
pub fn resolve_ids_with(text: &mut FmtStr, resolve: &mut dyn FnMut(u16, u32) -> Option<u32>) {
    for value in &mut text.values {
        match value {
            FmtValue::Nested { fmt, .. } => resolve_ids_with(fmt, resolve),
            FmtValue::Value { tag, value, .. } if RESOLVED_TAGS.contains(tag) => {
                if let Some(resolved) = resolve(*tag, *value) {
                    *value = resolved;
                }
            }
            FmtValue::NavMarker { flags, data } => {
                *value = FmtValue::Value {
                    tag: TAG_MARKER_ID,
                    flags: *flags,
                    value: data[1],
                };
            }
            FmtValue::Value { .. } => {}
        }
    }
}

/// `StoryStarResolveIds`' lookup of one value ([`StoryStarHost::resolve`])
/// in the game data and the vibe store (`Reputation::Vibe::GetName`; 0 for
/// a reputation instance without the store).
#[must_use]
pub fn resolve_name(data: &GameData, vibes: Option<&Vibes>, tag: u16, id: u32) -> Option<u32> {
    let bits = |v: i32| v.cast_unsigned();
    match tag {
        0x53 => Some(
            data.universe
                .systems
                .get(&id)
                .map_or(0, |s| bits(s.strid_name)),
        ),
        0x42 => Some(
            data.universe
                .bases
                .get(&id)
                .map_or(0, |b| bits(b.strid_name)),
        ),
        0x47 => Some(data.goods.find_by_id(id).map_or(0, |g| bits(g.ids_name))),
        0x52 => Some(
            vibes
                .and_then(|v| v.name(id.cast_signed()))
                .map_or(0, |(name1, _, _)| name1.mad_lib_id),
        ),
        0x46 => Some(data.reputation.get_name(id)),
        0x5a => data.universe.zones.get(&id).map(|z| bits(z.ids_name)),
        _ => None,
    }
}

/// Whether a formatted entry is a log line (its first character `'*'`).
fn is_log_line(text: &[u16]) -> bool {
    text.first() == Some(&u16::from(b'*'))
}

impl StoryStar {
    fn history_changed(&mut self) {
        self.history_generation = self.history_generation.wrapping_add(1);
    }

    /// `StoryStarSetRankUp(rank)`.
    pub fn set_rank_up(&mut self, rank: i32) {
        self.rank_up = rank;
    }

    /// `StoryStarForgetLastObjective`: the flag cleared, the text kept.
    pub fn forget_last_objective(&mut self) {
        self.has_last_objective = false;
    }

    /// `StoryStarRequeueLastObjective`: a remembered objective, with
    /// nothing pending and no banner (`banner_window`, found by name),
    /// goes to the back of the queue again.
    pub fn requeue_last_objective(&mut self, banner_window: bool) {
        if !self.has_last_objective || !self.pending.is_empty() || banner_window {
            return;
        }
        self.pending.push_back(self.last_objective.clone());
    }

    /// The lists' part of `StoryStarReset` and of types 2 and 3: unless
    /// pending entries are kept, the queue and the remembered objective
    /// go; the banner goes in any case.
    pub fn reset(&mut self, host: &mut dyn StoryStarHost) {
        if !self.keep_pending {
            self.pending.clear();
            self.has_last_objective = false;
        }
        if host.banner_up() {
            host.close_banner(self.pending.is_empty());
        }
    }

    /// `StoryStarOnMissionMessage(text, type)`:
    /// - 0xa prunes the history;
    /// - 0 queues and records a heading of the message's own template (0x412
    ///   for template 1) without its values, or the message itself when its
    ///   template is 0;
    /// - 1 does the same with 0x4cf for template 1;
    /// - 2 and 3 reset the queue and the banner first; 3 then queues the
    ///   heading 0x4cf and records the message and the heading, 2 queues
    ///   and records the message;
    /// - 5 records the message; 7 queues it, 8 records it, 9 does both; the
    ///   others do nothing.
    ///
    /// Types 0 and 5 then bring the mission log up.
    pub fn on_mission_message(
        &mut self,
        text: &FmtStr,
        kind: u32,
        host: &mut dyn StoryStarHost,
    ) -> MissionLogOpen {
        if kind == 0xa {
            self.prune_history(host);
            return MissionLogOpen::No;
        }
        if kind <= 3 {
            let heading = match kind {
                0 if text.mad_lib_id == 1 => IDS_OBJECTIVE_HEADING,
                1 if text.mad_lib_id == 1 => IDS_MISSION_HEADING,
                0 | 1 => text.mad_lib_id,
                _ => {
                    self.reset(host);
                    if kind == 3 { IDS_MISSION_HEADING } else { 0 }
                }
            };
            if heading == 0 {
                self.push_pending(text, host);
                self.add_history(Some(text), host);
            } else {
                let heading = FmtStr::new(heading);
                self.push_pending(&heading, host);
                if kind >= 2 {
                    self.add_history(Some(text), host);
                }
                self.add_history(Some(&heading), host);
            }
        } else if kind == 5 {
            self.add_history(Some(text), host);
        } else {
            if kind == 7 || kind == 9 {
                self.push_pending(text, host);
            }
            if kind == 8 || kind == 9 {
                self.add_history(Some(text), host);
            }
            return MissionLogOpen::No;
        }
        if kind == 0 || kind == 5 {
            MissionLogOpen::Open
        } else {
            MissionLogOpen::No
        }
    }

    /// `StoryStarPushPending(text)`: the deferred objective is only
    /// remembered; under the letterbox the queue starts over; a copy goes
    /// to the back, its places revealed and its ids resolved, and is
    /// dropped again when it reads as the entry before it.
    pub fn push_pending(&mut self, text: &FmtStr, host: &mut dyn StoryStarHost) {
        if text.mad_lib_id == IDS_DEFERRED_OBJECTIVE {
            self.last_objective = text.clone();
            self.has_last_objective = true;
            return;
        }
        if host.letterbox_visible() {
            self.pending.clear();
        }
        let had_previous = !self.pending.is_empty();
        let mut added = text.clone();
        host.reveal(text);
        resolve_ids(&mut added, host);
        if had_previous {
            let previous = self.pending.back().map(|p| host.format(p));
            if previous == Some(host.format(&added)) {
                return;
            }
        }
        self.pending.push_back(added);
    }

    /// `StoryStarAddHistory(text)`: nothing without a text; a deferred
    /// objective at the front is replaced; a copy goes in front with its
    /// ids resolved, dropped again unsent when it reads as the newest
    /// entry that is not a log line; in single player the new entry goes
    /// to the server (type 1).
    pub fn add_history(&mut self, text: Option<&FmtStr>, host: &mut dyn StoryStarHost) {
        let Some(text) = text else {
            return;
        };
        if self
            .history
            .front()
            .is_some_and(|f| f.mad_lib_id == IDS_DEFERRED_OBJECTIVE)
        {
            self.history.pop_front();
            self.history_changed();
        }
        let mut newest = None;
        for entry in &self.history {
            let shown = host.format(entry);
            if !is_log_line(&shown) {
                newest = Some(shown);
                break;
            }
        }
        let mut added = text.clone();
        resolve_ids(&mut added, host);
        if newest.is_some_and(|n| n == host.format(&added)) {
            return;
        }
        if host.single_player() {
            host.send_mission_log(pack_mission_log(1, Some(&added)));
        }
        self.history.push_front(added);
        self.history_changed();
    }

    /// `StoryStarPruneHistory`: in single player the server's copy cleared
    /// (type 0); every entry that is not a log line goes; in single player
    /// the rest re-sent oldest first (type 1); the banner goes unless it
    /// shows the rank-up; the queue empties.
    pub fn prune_history(&mut self, host: &mut dyn StoryStarHost) {
        let single = host.single_player();
        if single {
            host.send_mission_log(pack_mission_log(0, None));
        }
        let before = self.history.len();
        let mut kept = VecDeque::with_capacity(before);
        for entry in std::mem::take(&mut self.history) {
            if is_log_line(&host.format(&entry)) {
                kept.push_back(entry);
            }
        }
        self.history = kept;
        if self.history.len() != before {
            self.history_changed();
        }
        if single {
            for entry in self.history.iter().rev() {
                host.send_mission_log(pack_mission_log(1, Some(entry)));
            }
        }
        if host.banner_up()
            && self
                .pending
                .front()
                .is_some_and(|f| f.mad_lib_id != IDS_RANK_UP)
        {
            host.close_banner(false);
        }
        self.pending.clear();
    }

    /// `StoryStarLoadHistory(data, size)`: the history replaced by the
    /// block's records in order; unless pending entries are kept, the
    /// queue and the remembered objective go too.
    pub fn load_history(&mut self, data: &[u8]) {
        self.history = crate::neuronet::story_star::load_history(data).into();
        self.history_changed();
        if !self.keep_pending {
            self.pending.clear();
            self.has_last_objective = false;
        }
    }
}

#[cfg(test)]
mod tests;
