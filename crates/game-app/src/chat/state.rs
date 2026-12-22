//! The chat's state (`chat_init.cpp`): the message store with its two
//! snapshots, the table of channels and players, the system names and the
//! input line's target.
//!
//! The reference's globals (`G_ChatMessageStore`, `G_ChatChannelTable`,
//! `G_ChatInputTarget`, ...) are one [`Chat`], which the client and the
//! chat's windows share as a [`ChatHandle`]. What a window submits
//! (`IChatServer::SubmitChat`) waits in [`Chat::outbox`] until the client
//! sends it, in the same frame.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use game_sim::protocol::common::{ChatMsg, CommonMessage};
use game_sim::protocol::rdl::{RdlRecord, read_records, write_records};
use neuron_client::text::rdl::{
    Position, RdlNode, RenderDisplayList, TextAttributes, load_ids, load_ids_text,
};
use neuron_client::ui::controls::msg_win::ChatSnapshot;
use neuron_core::catalog::TextCatalogs;

/// The chat addresses (`CHAT_ID`): a player id or a channel number in the
/// low word, 1 in byte 2 for a channel.
pub const NONE: u32 = 0;
/// Every player.
pub const UNIVERSE: u32 = 0x0001_0000;
/// The player's system.
pub const SYSTEM: u32 = 0x0001_0001;
/// The space around the player.
pub const LOCAL: u32 = 0x0001_0002;
/// The player's group.
pub const GROUP: u32 = 0x0001_0003;
/// The group's own messages (invitations, joins, leaves).
pub const GROUP_CONTROL: u32 = 0x0001_0004;

/// `ChatIdForPlayer`.
#[must_use]
pub const fn player_chat_id(player: u32) -> u32 {
    player & 0xFFFF
}

/// Byte 2 is set: a channel, not a player.
#[must_use]
pub const fn is_channel(id: u32) -> bool {
    (id >> 16) & 0xFF != 0
}

/// `kChatMessageStoreCapacity`, `kChatMessageStoreMaxCount`,
/// `kChatMessageStoreMaxAgeMs`.
const CAPACITY: usize = 0x20;
const MAX_COUNT: i32 = 0x20;
const MAX_AGE_MS: i32 = 10_000;

/// `kChatNoticeStyle`: what every notice opens with.
const NOTICE_STYLE: u16 = 0x3EA8;

/// `G_ChatSendBuffer`'s size.
const SEND_BUFFER: usize = 0x400;

/// The clock in whole seconds (`ChatNowMsRounded`).
pub(super) const fn rounded(ms: i32) -> i32 {
    ms / 1000 * 1000
}

/// `FChatMessageEntry`.
#[derive(Clone, Debug)]
struct Entry {
    body: Rc<RenderDisplayList>,
    timestamp_ms: i32,
}

/// `FChatMessageStore`: the messages, oldest first, with the snapshot of
/// all of them and the one of the recent ones. The reference keeps 32
/// entries in a pool; here a message over the limit drops the oldest.
#[derive(Clone, Debug, Default)]
pub struct MessageStore {
    active: VecDeque<Entry>,
    /// `+0x18`: every message.
    pub all: ChatSnapshot,
    /// `+0x28`: the messages of the last ten seconds.
    pub recent: ChatSnapshot,
    /// `+0x38`: the stamp of the oldest recent message, or the clock.
    last_clock_ms: i32,
}

fn lines<'a>(entries: impl Iterator<Item = &'a Entry>) -> Rc<RenderDisplayList> {
    let mut list = RenderDisplayList::new();
    for entry in entries {
        list.push(RdlNode::Ref(Rc::clone(&entry.body)));
        list.push(RdlNode::Paragraph);
    }
    Rc::new(list)
}

impl MessageStore {
    /// How many messages there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.active.len()
    }

    /// Whether there is no message.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    /// `Acquire`, the body, then `ChatCommitEntries`: a message of now.
    /// With 32 there, the oldest goes first, and both snapshots are made
    /// anew for that too.
    fn post(&mut self, body: RenderDisplayList, now_ms: i32) {
        self.make_room(now_ms);
        self.active.push_back(Entry {
            body: Rc::new(body),
            timestamp_ms: rounded(now_ms),
        });
        self.rebuild_all();
        self.rebuild_recent(now_ms);
    }

    /// `Acquire`'s first step: `RecycleOldest` when the pool is empty.
    pub(super) fn make_room(&mut self, now_ms: i32) {
        if self.active.len() >= CAPACITY {
            self.active.pop_front();
            self.rebuild_all();
            self.rebuild_recent(now_ms);
        }
    }

    /// `RebuildAll`.
    fn rebuild_all(&mut self) {
        self.all.display = lines(self.active.iter());
        self.all.generation = self.all.generation.wrapping_add(1);
    }

    /// `RebuildRecent`: from the newest back while a message is no older
    /// than ten seconds; nothing changes when none is recent and none was.
    fn rebuild_recent(&mut self, now_ms: i32) {
        let now = rounded(now_ms);
        self.last_clock_ms = now;
        let mut kept = 0;
        for entry in self.active.iter().rev() {
            let age = now.wrapping_sub(entry.timestamp_ms).cast_unsigned();
            if MAX_AGE_MS.cast_unsigned() < age || MAX_COUNT < kept {
                break;
            }
            self.last_clock_ms = entry.timestamp_ms;
            kept += 1;
        }
        let kept = usize::try_from(kept).unwrap_or(0);
        if kept == 0 && self.recent.display.element_count() == 0 && self.recent_is_empty() {
            return;
        }
        self.recent.display = lines(self.active.iter().skip(self.active.len() - kept));
        self.recent.generation = self.recent.generation.wrapping_add(1);
    }

    fn recent_is_empty(&self) -> bool {
        self.recent.display.nodes.is_empty()
    }

    /// `MsgWin::Update`'s ageing: the recent messages made anew when the
    /// oldest of them passed ten seconds.
    fn age(&mut self, now_ms: i32) {
        let age = rounded(now_ms)
            .wrapping_sub(self.last_clock_ms)
            .cast_unsigned();
        if age > MAX_AGE_MS.cast_unsigned() {
            self.rebuild_recent(now_ms);
        }
    }

    /// `DiscardAll`.
    fn discard_all(&mut self, now_ms: i32) {
        self.active.clear();
        self.rebuild_all();
        self.rebuild_recent(now_ms);
    }
}

/// `FChatPlayerInfo`: what the player list shows of a player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlayerInfo {
    /// `+0x0`: the group's id, 0 for none.
    pub group: u32,
    /// `+0x4`.
    pub rank: u32,
    /// `+0x8`.
    pub system: u32,
}

/// `FChatChannelTable`: the names and the player details by chat address.
/// The reference walks the names from the highest address down
/// ([`ChannelTable::walk`]).
#[derive(Clone, Debug, Default)]
pub struct ChannelTable {
    names: BTreeMap<u32, Rc<RenderDisplayList>>,
    info: BTreeMap<u32, PlayerInfo>,
    /// `+0x14`: moves on with every change.
    pub generation: i32,
}

impl ChannelTable {
    /// `AddChannel`: the name under `id`, its details zeroed.
    pub fn add(&mut self, id: u32, name: RenderDisplayList) {
        self.names.insert(id, Rc::new(name));
        self.info.insert(id, PlayerInfo::default());
        self.generation = self.generation.wrapping_add(1);
    }

    /// `ChatPlayerLeft`'s second half.
    fn remove(&mut self, id: u32) {
        if self.names.remove(&id).is_some() {
            self.info.remove(&id);
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// `RemovePlayerChannels`: the channels and [`NONE`] stay.
    fn remove_players(&mut self) {
        let stays = |id: &u32| is_channel(*id) || *id == NONE;
        let gone: Vec<u32> = self.names.keys().copied().filter(|id| !stays(id)).collect();
        for id in gone {
            self.names.remove(&id);
            self.info.remove(&id);
        }
        self.generation = self.generation.wrapping_add(1);
    }

    /// `FindName`.
    #[must_use]
    pub fn name(&self, id: u32) -> Option<&Rc<RenderDisplayList>> {
        self.names.get(&id)
    }

    /// `FindPlayerInfo`, or zeroes.
    #[must_use]
    pub fn info(&self, id: u32) -> PlayerInfo {
        self.info.get(&id).copied().unwrap_or_default()
    }

    /// The addresses and names in the map's order, from the highest down.
    pub fn walk(&self) -> impl DoubleEndedIterator<Item = (u32, &Rc<RenderDisplayList>)> {
        self.names.iter().rev().map(|(&id, name)| (id, name))
    }

    fn set_info(&mut self, player: u32, f: impl FnOnce(&mut PlayerInfo)) {
        if let Some(info) = self.info.get_mut(&player_chat_id(player)) {
            f(info);
            self.generation = self.generation.wrapping_add(1);
        }
    }
}

/// A call to the chat's windows that waits for the interface
/// ([`super::window::sync`]): most of its callers have none at hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowCall {
    /// `ChatCreateMsgWin`.
    Create,
    /// `ChatDestroyMsgWin`.
    Destroy,
    /// `ChatShowMsgWin`.
    Show(bool),
    /// `ChatResetMultiplayerState`'s windows.
    Reset,
}

/// The four notices' openings.
#[derive(Clone, Debug, Default)]
struct Prefixes {
    new_player: Rc<RenderDisplayList>,
    departing_player: Rc<RenderDisplayList>,
    new_affiliation: Rc<RenderDisplayList>,
    lost_affiliation: Rc<RenderDisplayList>,
}

/// The chat's state.
#[derive(Clone, Debug, Default)]
pub struct Chat {
    pub store: MessageStore,
    pub table: ChannelTable,
    /// `G_ChatInputTarget`.
    pub target: u32,
    /// `G_bChatMsgWinWanted`.
    pub window_wanted: bool,
    /// `GetPlayerConnectionId`.
    pub connection: u32,
    /// What the windows are still to be told.
    pub(super) calls: Vec<WindowCall>,
    /// `NnGroupControl::GroupMembers`: the group, by chat address.
    pub group: BTreeSet<u32>,
    /// `NnGroupControl::Requests`: the invitations without an answer, the
    /// oldest first.
    pub requests: VecDeque<super::group::Request>,
    /// Moves on with every change of the two.
    pub group_generation: i32,
    /// The trades the player accepted, for the client to begin: the player
    /// and its ship.
    pub accepted_trades: Vec<(u32, u32)>,
    /// `G_bTradeRequested`: the player asked for a trade.
    pub trade_requested: bool,
    /// The player was taken out of its group: a ship in formation leaves it
    /// (the client's, which clears this).
    pub left_group: bool,
    pub(super) group_texts: Vec<Rc<RenderDisplayList>>,
    /// What the windows submitted since the client last looked.
    pub outbox: Vec<CommonMessage>,
    /// The systems' name ids (`ISystem::GetStridName`), for the names
    /// `ChatGetSystemName` keeps in [`Chat::system_names`].
    pub systems: BTreeMap<u32, u32>,
    system_names: BTreeMap<u32, Rc<RenderDisplayList>>,
    prefixes: Prefixes,
    /// The clock in milliseconds (`clock()`), set by the client each frame.
    pub now_ms: i32,
}

/// The chat as the client and its windows share it.
pub type ChatHandle = Rc<RefCell<Chat>>;

fn prefix(catalogs: Option<&TextCatalogs>, ids: u32, debug: &str) -> Rc<RenderDisplayList> {
    let mut list = RenderDisplayList::new();
    list.push(RdlNode::Style(NOTICE_STYLE));
    append_ids_text(catalogs, &mut list, ids, debug);
    Rc::new(list)
}

/// `LoadIdsTextIntoRdl` with the reference's debug text.
pub(super) fn append_ids_text(
    catalogs: Option<&TextCatalogs>,
    list: &mut RenderDisplayList,
    ids: u32,
    debug: &str,
) {
    let debug: Vec<u16> = debug.encode_utf16().collect();
    if let Some(c) = catalogs {
        load_ids_text(list, c, ids, Some(&debug));
    } else {
        list.push(RdlNode::Text(debug));
    }
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// The node [`BinaryRDLReader`](game_sim::protocol::rdl) makes of a record.
fn node(record: RdlRecord) -> RdlNode {
    match record {
        RdlRecord::Attributes { attrs, mask } => {
            RdlNode::Attributes(TextAttributes::new(attrs, mask, 0))
        }
        RdlRecord::Text(text) => RdlNode::Text(text),
        RdlRecord::Position {
            rel_h,
            rel_v,
            pos_v,
            pos_h,
        } => RdlNode::Position(Position {
            rel_h,
            rel_v,
            pos_h,
            pos_v,
        }),
        RdlRecord::Paragraph => RdlNode::Paragraph,
        RdlRecord::Style(style) => RdlNode::Style(style),
    }
}

/// The records `BinaryRDLWriter::write_buffer` writes of a list, a
/// referenced list's in its place.
fn records(list: &RenderDisplayList, out: &mut Vec<RdlRecord>) {
    for node in &list.nodes {
        match node {
            RdlNode::Attributes(a) => out.push(RdlRecord::Attributes {
                attrs: a.attrs,
                mask: a.mask,
            }),
            RdlNode::Text(text) | RdlNode::TextPtr(text) => {
                out.push(RdlRecord::Text(text.clone()));
            }
            RdlNode::Position(p) => out.push(RdlRecord::Position {
                rel_h: p.rel_h,
                rel_v: p.rel_v,
                pos_v: p.pos_v,
                pos_h: p.pos_h,
            }),
            RdlNode::Paragraph => out.push(RdlRecord::Paragraph),
            RdlNode::Style(style) => out.push(RdlRecord::Style(*style)),
            RdlNode::Ref(inner) => records(inner, out),
            _ => {}
        }
    }
}

impl Chat {
    /// `ChatInit`'s state: the target [`SYSTEM`], the four notices'
    /// openings and the three channels' names (the group's, the system's
    /// and the console's), each only when its text is there.
    #[must_use]
    pub fn new(catalogs: Option<&TextCatalogs>) -> Self {
        let mut chat = Self {
            target: SYSTEM,
            prefixes: Prefixes {
                new_player: prefix(catalogs, 0x60052, "DEBUG - New player:"),
                departing_player: prefix(catalogs, 0x60053, "DEBUG - Departing player:"),
                new_affiliation: prefix(catalogs, 0x6004F, "DEBUG - New affiliation:"),
                lost_affiliation: prefix(catalogs, 0x60050, "DEBUG - Lost affiliation:"),
            },
            group_texts: super::group::load_texts(catalogs),
            ..Self::default()
        };
        for (id, ids) in [(SYSTEM, 0x6003D), (GROUP, 0x60036), (NONE, 0x60035)] {
            let mut name = RenderDisplayList::new();
            if catalogs.is_some_and(|c| load_ids(&mut name, c, ids)) {
                chat.table.add(id, name);
            }
        }
        chat
    }

    /// The client's address.
    #[must_use]
    pub const fn own(&self) -> u32 {
        player_chat_id(self.connection)
    }

    /// `ChatDispatchIncoming` for a chat text: one line of it, or nothing
    /// when it does not decode. (The group's messages, from
    /// [`GROUP_CONTROL`], are the group window's.)
    pub fn receive(&mut self, data: &[u8]) {
        // The message takes its entry before it is read, so the oldest one
        // goes even when it is thrown away.
        self.store.make_room(self.now_ms);
        let (records, ok) = read_records(data);
        if !ok {
            return;
        }
        let body = RenderDisplayList {
            nodes: records.into_iter().map(node).collect(),
        };
        self.post(body);
    }

    /// A line of the client's own (`ChatAcquireEntry`, the text,
    /// `ChatCommitEntries`).
    pub fn post(&mut self, body: RenderDisplayList) {
        self.store.post(body, self.now_ms);
    }

    fn notice(&mut self, prefix: &Rc<RenderDisplayList>, name: impl IntoIterator<Item = RdlNode>) {
        let mut body = RenderDisplayList::new();
        body.push(RdlNode::Ref(Rc::clone(prefix)));
        body.nodes.extend(name);
        self.post(body);
    }

    /// `ChatPlayerJoined`: the player's name in the table, and a line
    /// unless it was there before the client.
    pub fn player_joined(&mut self, name: &[u16], player: u32, notify: bool) {
        let mut label = RenderDisplayList::new();
        label.push(RdlNode::Text(name.to_vec()));
        self.table.add(player_chat_id(player), label);
        if notify {
            let prefix = Rc::clone(&self.prefixes.new_player);
            self.notice(&prefix, [RdlNode::Text(name.to_vec())]);
        }
    }

    /// `ChatPlayerLeft`: a line with the player's name, which then leaves
    /// the table; nothing for a player the table does not have.
    pub fn player_left(&mut self, player: u32, notify: bool) {
        let id = player_chat_id(player);
        let Some(name) = self.table.name(id).cloned() else {
            return;
        };
        if notify {
            let prefix = Rc::clone(&self.prefixes.departing_player);
            self.notice(&prefix, name.nodes.iter().cloned());
        }
        self.table.remove(id);
    }

    /// `ChatSetPlayerInfoField0`.
    pub fn set_player_group(&mut self, player: u32, group: u32) {
        self.table.set_info(player, |info| info.group = group);
    }

    /// `ChatSetPlayerRank`.
    pub fn set_player_rank(&mut self, player: u32, rank: u32) {
        self.table.set_info(player, |info| info.rank = rank);
    }

    /// `ChatSetPlayerInfoField8`.
    pub fn set_player_system(&mut self, player: u32, system: u32) {
        self.table.set_info(player, |info| info.system = system);
    }

    /// `MsgWin::Update`'s two notices: the affiliation the player lost and
    /// the one it has, by name.
    pub fn affiliation_changed(&mut self, lost: Option<&[u16]>, new: Option<&[u16]>) {
        if let Some(name) = lost {
            let prefix = Rc::clone(&self.prefixes.lost_affiliation);
            self.notice(&prefix, [RdlNode::Text(name.to_vec())]);
        }
        if let Some(name) = new {
            let prefix = Rc::clone(&self.prefixes.new_affiliation);
            self.notice(&prefix, [RdlNode::Text(name.to_vec())]);
        }
    }

    /// `MsgWin::Update`'s ageing of the recent messages.
    pub fn age(&mut self) {
        self.store.age(self.now_ms);
    }

    /// `ChatGetSystemName`: the system's name, "????" without one, kept.
    pub fn system_name(
        &mut self,
        catalogs: Option<&TextCatalogs>,
        system: u32,
    ) -> Rc<RenderDisplayList> {
        if let Some(name) = self.system_names.get(&system) {
            return Rc::clone(name);
        }
        let mut name = RenderDisplayList::new();
        let loaded = self
            .systems
            .get(&system)
            .zip(catalogs)
            .is_some_and(|(&ids, c)| load_ids(&mut name, c, ids));
        if !loaded {
            name.nodes.clear();
            name.push(RdlNode::TextPtr(units("????")));
        }
        let name = Rc::new(name);
        self.system_names.insert(system, Rc::clone(&name));
        name
    }

    /// The input line's Enter: its text to [`Chat::target`], when it fits
    /// the send buffer.
    pub fn submit(&mut self, target: u32, text: &RenderDisplayList) {
        let mut list = Vec::new();
        records(text, &mut list);
        let (data, ok) = write_records(&list, SEND_BUFFER);
        if ok {
            self.outbox.push(CommonMessage::ChatMsg(ChatMsg {
                data,
                target_id: target,
                field_04: 0,
            }));
        }
    }

    /// `ChatTextInputDisplay::NextTarget`: the target below `target` (the
    /// Down key).
    #[must_use]
    pub fn next_target(&self, target: u32) -> u32 {
        let own = self.own();
        let ids = || self.table.walk().map(|(id, _)| id);
        let next = if target == SYSTEM {
            ids()
                .find(|&id| !is_channel(id) && id != own)
                .unwrap_or(SYSTEM)
        } else if target == GROUP {
            SYSTEM
        } else if self.table.name(target).is_some() {
            ids()
                .skip_while(|&id| id != target)
                .skip(1)
                .find(|&id| id != own)
                .unwrap_or(GROUP)
        } else {
            NONE
        };
        self.without_empty_group(next)
    }

    /// `ChatTextInputDisplay::PrevTarget` (the Up key).
    #[must_use]
    pub fn previous_target(&self, target: u32) -> u32 {
        let own = self.own();
        let last_player = |ids: &mut dyn Iterator<Item = u32>| {
            ids.take_while(|&id| !is_channel(id))
                .find(|&id| id != own)
                .unwrap_or(SYSTEM)
        };
        let mut up = self.table.walk().rev().map(|(id, _)| id);
        let previous = if target == SYSTEM && !self.group.is_empty() {
            GROUP
        } else if target == GROUP || target == SYSTEM {
            last_player(&mut up)
        } else if self.table.name(target).is_some() {
            last_player(&mut up.skip_while(|&id| id != target).skip(1))
        } else {
            SYSTEM
        };
        self.without_empty_group(previous)
    }

    /// The group's channel only with a group.
    fn without_empty_group(&self, target: u32) -> u32 {
        if target == GROUP && self.group.is_empty() {
            SYSTEM
        } else {
            target
        }
    }

    /// `ChatCreateMsgWin`: the message window made and shown.
    pub fn create_window(&mut self) {
        self.calls.push(WindowCall::Create);
    }

    /// `ChatDestroyMsgWin`.
    pub fn destroy_window(&mut self) {
        self.calls.push(WindowCall::Destroy);
    }

    /// `ChatShowMsgWin`.
    pub fn show_window(&mut self, show: bool) {
        self.window_wanted = show;
        self.calls.push(WindowCall::Show(show));
    }

    /// `ChatResetMultiplayerState` (`ChatResetForConnect` after a login and
    /// for another character, `ChatResetForDisconnect` when a connection is
    /// given up; the caller leaves it out in single player): no group, no
    /// players, no messages, the target the system's channel, the window
    /// not wanted and the input line closed.
    pub fn reset(&mut self) {
        self.group.clear();
        self.requests.clear();
        self.group_generation = self.group_generation.wrapping_add(1);
        self.table.remove_players();
        self.window_wanted = false;
        self.store.discard_all(self.now_ms);
        self.target = SYSTEM;
        self.outbox.clear();
        self.calls.push(WindowCall::Reset);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(t: &str) -> RenderDisplayList {
        RenderDisplayList {
            nodes: vec![RdlNode::Text(units(t))],
        }
    }

    fn chat() -> Chat {
        let mut chat = Chat {
            target: SYSTEM,
            connection: 2,
            ..Chat::default()
        };
        for (id, name) in [(SYSTEM, "System"), (GROUP, "Group"), (NONE, "Console")] {
            chat.table.add(id, text(name));
        }
        chat
    }

    #[test]
    fn a_message_stays_recent_for_ten_seconds() {
        let mut chat = chat();
        let (data, _) = write_records(&[RdlRecord::Style(7), RdlRecord::Text(units("hi"))], 0x400);
        chat.now_ms = 1900;
        chat.receive(&data);
        assert_eq!(chat.store.recent.generation, 1);
        assert_eq!(
            chat.store.recent.display.nodes,
            [
                RdlNode::Ref(Rc::new(RenderDisplayList {
                    nodes: vec![RdlNode::Style(7), RdlNode::Text(units("hi"))],
                })),
                RdlNode::Paragraph,
            ]
        );
        // Stamped 1000: recent up to 11999, gone at 12000.
        chat.now_ms = 11_999;
        chat.age();
        assert_eq!(chat.store.recent.generation, 1);
        chat.now_ms = 12_000;
        chat.age();
        assert_eq!(chat.store.recent.generation, 2);
        assert!(chat.store.recent.display.nodes.is_empty());
        assert_eq!(chat.store.all.display.nodes.len(), 2);
        // None recent and none before: nothing to make anew.
        chat.now_ms = 30_000;
        chat.age();
        assert_eq!(chat.store.recent.generation, 2);
    }

    #[test]
    fn the_thirty_third_message_drops_the_oldest() {
        let mut chat = chat();
        for i in 0..33 {
            chat.post(text(&i.to_string()));
        }
        assert_eq!(chat.store.len(), 32);
        assert_eq!(
            chat.store.all.display.nodes[0],
            RdlNode::Ref(Rc::new(text("1")))
        );
    }

    #[test]
    fn a_message_that_does_not_decode_is_dropped() {
        let mut chat = chat();
        chat.receive(&[9, 0, 0, 0, 4, 0, 0, 0, 1, 2, 3, 4]);
        assert!(chat.store.is_empty());
    }

    #[test]
    fn players_come_and_go_with_a_notice() {
        let mut chat = chat();
        let before = chat.table.generation;
        chat.player_joined(&units("Ada"), 5, false);
        assert!(chat.store.is_empty());
        chat.player_joined(&units("Ben"), 6, true);
        assert_eq!(chat.store.len(), 1);
        chat.set_player_rank(6, 12);
        chat.set_player_group(6, 3);
        chat.set_player_system(6, 99);
        assert_eq!(
            chat.table.info(6),
            PlayerInfo {
                group: 3,
                rank: 12,
                system: 99,
            }
        );
        assert_eq!(chat.table.generation, before + 5);
        chat.player_left(6, true);
        assert_eq!(chat.store.len(), 2);
        assert!(chat.table.name(6).is_none());
        chat.player_left(6, true);
        assert_eq!(chat.store.len(), 2);
    }

    #[test]
    fn up_and_down_walk_the_players_and_skip_the_player_and_an_empty_group() {
        let mut chat = chat();
        for (player, name) in [(2, "Me"), (5, "Ada"), (6, "Ben")] {
            chat.player_joined(&units(name), player, false);
        }
        // Down: the system, then the players from the highest id, the
        // console, and the system again (the group is empty).
        let mut at = SYSTEM;
        let mut seen = Vec::new();
        for _ in 0..4 {
            at = chat.next_target(at);
            seen.push(at);
        }
        assert_eq!(seen, [6, 5, NONE, SYSTEM]);
        // Up goes back the same way.
        seen.clear();
        for _ in 0..4 {
            at = chat.previous_target(at);
            seen.push(at);
        }
        assert_eq!(seen, [NONE, 5, 6, SYSTEM]);
        // With a group, its channel lies between the console and the system.
        chat.group.insert(5);
        assert_eq!(chat.next_target(NONE), GROUP);
        assert_eq!(chat.next_target(GROUP), SYSTEM);
        assert_eq!(chat.previous_target(SYSTEM), GROUP);
        assert_eq!(chat.previous_target(GROUP), NONE);
    }

    #[test]
    fn a_reset_keeps_the_channels_only() {
        let mut chat = chat();
        chat.player_joined(&units("Ada"), 5, true);
        chat.group.insert(5);
        chat.target = 5;
        chat.window_wanted = true;
        chat.reset();
        let ids: Vec<u32> = chat.table.walk().map(|(id, _)| id).collect();
        assert_eq!(ids, [GROUP, SYSTEM, NONE]);
        assert!(chat.store.is_empty() && chat.group.is_empty() && !chat.window_wanted);
        assert_eq!(chat.target, SYSTEM);
    }

    #[test]
    fn a_line_is_sent_with_its_style() {
        let mut chat = chat();
        let mut line = RenderDisplayList::new();
        line.push(RdlNode::Ref(Rc::new(RenderDisplayList {
            nodes: vec![RdlNode::Style(0xD801)],
        })));
        line.push(RdlNode::Text(units("hello")));
        chat.submit(SYSTEM, &line);
        let Some(CommonMessage::ChatMsg(sent)) = chat.outbox.pop() else {
            panic!("no message");
        };
        assert_eq!(sent.target_id, SYSTEM);
        assert_eq!(
            read_records(&sent.data).0,
            [RdlRecord::Style(0xD801), RdlRecord::Text(units("hello")),]
        );
    }
}
