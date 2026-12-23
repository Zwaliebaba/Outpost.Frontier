//! The player's group (`nn_group_control.cpp`'s state and messages): its
//! members, the invitations that wait for an answer and the lines the
//! group's own channel gives the chat.
//!
//! The state is the chat's ([`Chat`]); the window that shows it is
//! [`super::group_control`].

use std::rc::Rc;

use game_sim::protocol::common::{ChatMsg, CommonMessage};
use neuron_client::text::rdl::{RdlNode, RenderDisplayList};
use neuron_core::catalog::TextCatalogs;

use crate::neuronet::trade::book as trade;

use super::state::{Chat, GROUP_CONTROL, NONE, append_ids_text, player_chat_id, rounded};

/// The group's commands (`FNnGroupWireMessage::Opcode`, 0 to 2) of a
/// client.
pub mod command {
    /// Invite the player.
    pub const INVITE: u32 = 0;
    /// Leave the group.
    pub const LEAVE: u32 = 1;
    /// Join the player's group.
    pub const JOIN: u32 = 2;
}

/// How long an invitation waits, in milliseconds (`0x4e20`).
const REQUEST_AGE_MS: i32 = 20_000;

/// The notices' style, on the lines whose text has none of its own.
const NOTICE_STYLE: u16 = 0x3EA8;

/// The texts, in `kNnGroupText` order: style (0 for none), IDS, the debug
/// text of a missing entry.
const TEXTS: [(u16, u32, &str); 25] = [
    (0x828b, 0x60020, "DEBUG - Leave Group"),
    (
        0,
        0x60064,
        "DEBUG - You have received a group invitation from:",
    ),
    (
        0,
        0x6006f,
        "DEBUG - You have received a trade request from:",
    ),
    (0x828b, 0x60013, "DEBUG - Accept"),
    (0x828b, 0x6001a, "DEBUG - Decline"),
    (0x828b, 0x60014, "DEBUG - Accept Trade"),
    (0x828b, 0x6001b, "DEBUG - Decline Trade"),
    (
        0x9ca4,
        0x6006d,
        "DEBUG - There are no outstanding group invitations.",
    ),
    (0x3ea8, 0x60065, "DEBUG - Group invitation sent to:"),
    (
        0x3ea8,
        0x60067,
        "DEBUG - You have joined into a group with:",
    ),
    (0x3ea8, 0x60066, "DEBUG - New group member:"),
    (0x3ea8, 0x60069, "DEBUG - You have left your group."),
    (0x3ea8, 0x60068, "DEBUG - A group member has left:"),
    (
        0x3ea8,
        0x60060,
        "DEBUG - You must abort or complete your mission.",
    ),
    (
        0x3ea8,
        0x60061,
        "DEBUG - A player failed to join your group due to already being involved in a mission: ",
    ),
    (
        0x3ea8,
        0x6005b,
        "DEBUG - You cannot invite yourself to join a group.",
    ),
    (0x3ea8, 0x60059, "DEBUG - Your group is full."),
    (
        0x3ea8,
        0x6005a,
        "DEBUG - You cannot invite a player already in your group.",
    ),
    (0x3ea8, 0x6005e, "DEBUG - You cannot join your own group."),
    (
        0x3ea8,
        0x60062,
        "DEBUG - You have not received an invitation to this group:",
    ),
    (
        0x3ea8,
        0x6005d,
        "DEBUG - You are already a member of this group:",
    ),
    (
        0x3ea8,
        0x6005c,
        "DEBUG - Sorry, but this group is now full:",
    ),
    (
        0x3ea8,
        0x6005f,
        "DEBUG - You cannot leave your group because you are not in a group.",
    ),
    (0x3ea8, 0x60051, "DEBUG - A player has died:"),
    (0, 0x60012, "DEBUG - ATTENTION REQUIRED"),
];

/// The texts' places in [`TEXTS`].
pub(super) mod text {
    pub const LEAVE: usize = 0;
    pub const INVITE_FROM: usize = 1;
    pub const TRADE_FROM: usize = 2;
    pub const ACCEPT: usize = 3;
    pub const DECLINE: usize = 4;
    pub const ACCEPT_TRADE: usize = 5;
    pub const DECLINE_TRADE: usize = 6;
    pub const NO_INVITATIONS: usize = 7;
    pub const INVITE_SENT: usize = 8;
    pub const JOINED: usize = 9;
    pub const NEW_MEMBER: usize = 10;
    pub const LEFT: usize = 11;
    pub const MEMBER_LEFT: usize = 12;
    pub const ABORT_MISSION: usize = 13;
    pub const JOIN_FAILED_MISSION: usize = 14;
    pub const CANNOT_INVITE_SELF: usize = 15;
    pub const GROUP_FULL: usize = 16;
    pub const ALREADY_IN_YOUR_GROUP: usize = 17;
    pub const CANNOT_JOIN_OWN: usize = 18;
    pub const NOT_INVITED: usize = 19;
    pub const ALREADY_MEMBER: usize = 20;
    pub const GROUP_NOW_FULL: usize = 21;
    pub const NOT_IN_GROUP: usize = 22;
    pub const PLAYER_DIED: usize = 23;
    pub const ATTENTION: usize = 24;
}

/// `LoadGroupText` of every text: the style node, if any, then the IDS
/// text (or the debug text).
pub(super) fn load_texts(catalogs: Option<&TextCatalogs>) -> Vec<Rc<RenderDisplayList>> {
    TEXTS
        .iter()
        .map(|&(style, ids, debug)| {
            let mut list = RenderDisplayList::new();
            if style != 0 {
                list.push(RdlNode::Style(style));
            }
            append_ids_text(catalogs, &mut list, ids, debug);
            Rc::new(list)
        })
        .collect()
}

/// An invitation to a group or a trade (`FNnGroupRequest`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub timestamp_ms: i32,
    /// The player's chat address.
    pub from: u32,
    /// The ship that asks for a trade; 0 for an invitation to a group.
    pub ship: u32,
}

/// `NnGroupSendWireMessage`: a command to the server's group channel.
#[must_use]
pub fn message(command: u32, player: u32) -> CommonMessage {
    let mut data = command.to_le_bytes().to_vec();
    data.extend_from_slice(&(player & 0xFFFF).to_le_bytes());
    CommonMessage::ChatMsg(ChatMsg {
        data,
        target_id: GROUP_CONTROL,
        field_04: 0,
    })
}

/// What a message of the group's channel says, by its opcode: the text, and
/// whether the player's name follows. `None` for one with nothing to say.
const fn line(opcode: u32) -> Option<(usize, bool)> {
    Some(match opcode {
        3 => (text::INVITE_SENT, true),
        4 => (text::INVITE_FROM, true),
        5 => (text::JOINED, true),
        6 => (text::NEW_MEMBER, true),
        7 => (text::LEFT, false),
        8 => (text::MEMBER_LEFT, true),
        9 => (text::CANNOT_INVITE_SELF, false),
        0xA => (text::GROUP_FULL, false),
        0xB => (text::ALREADY_IN_YOUR_GROUP, true),
        0xC => (text::CANNOT_JOIN_OWN, false),
        0xD => (text::NOT_INVITED, true),
        0xE => (text::ALREADY_MEMBER, true),
        0xF => (text::JOIN_FAILED_MISSION, true),
        0x10 => (text::GROUP_NOW_FULL, true),
        0x12 => (text::NOT_IN_GROUP, false),
        0x14 => (text::PLAYER_DIED, true),
        _ => return None,
    })
}

impl Chat {
    fn requests_changed(&mut self) {
        self.group_generation = self.group_generation.wrapping_add(1);
    }

    /// `HandleInviteMessage`: a message of the group's channel, eight bytes
    /// with an opcode and a player. The members and the invitations follow
    /// it, and the chat gets its line; one about a player the client does
    /// not know has none.
    pub fn group_message(&mut self, data: &[u8]) {
        let (words, []) = data.as_chunks::<4>() else {
            return;
        };
        let &[opcode, payload] = words else {
            return;
        };
        let (opcode, payload) = (u32::from_le_bytes(opcode), u32::from_le_bytes(payload));
        self.store.make_room(self.now_ms);
        let player = player_chat_id(payload);
        match opcode {
            4 => {
                if self
                    .requests
                    .iter()
                    .any(|r| r.from == player && r.ship == 0)
                {
                    return;
                }
                self.requests.push_back(Request {
                    timestamp_ms: rounded(self.now_ms),
                    from: player,
                    ship: 0,
                });
            }
            5 => {
                self.requests.retain(|r| r.from == NONE || r.ship != 0);
                self.group.insert(player);
            }
            6 => {
                if player != NONE {
                    self.requests.retain(|r| r.from != player || r.ship != 0);
                }
                self.group.insert(player);
            }
            7 => {
                self.group.clear();
                self.left_group = true;
            }
            8 => {
                self.group.remove(&player);
            }
            _ => {}
        }
        if matches!(opcode, 4..=8) {
            self.requests_changed();
        }
        // The full number against the player's own.
        let line = if opcode == 0xF && payload == self.connection {
            Some((text::ABORT_MISSION, false))
        } else {
            line(opcode)
        };
        let Some((text, named)) = line else { return };
        let mut body = RenderDisplayList::new();
        if opcode == 4 {
            body.push(RdlNode::Style(NOTICE_STYLE));
        }
        if let Some(text) = self.group_texts.get(text) {
            body.push(RdlNode::Ref(Rc::clone(text)));
        }
        if named {
            let Some(name) = self.table.name(player) else {
                return;
            };
            body.nodes.extend(name.nodes.iter().cloned());
        }
        self.post(body);
    }

    /// `UpdateInactive`: the invitations older than twenty seconds, from the
    /// oldest, gone.
    pub fn expire_requests(&mut self) {
        let now = rounded(self.now_ms);
        let mut changed = false;
        while let Some(first) = self.requests.front()
            && now.wrapping_sub(first.timestamp_ms).cast_unsigned() > REQUEST_AGE_MS.cast_unsigned()
        {
            if first.from != NONE && first.ship != 0 {
                self.outbox.push(trade::stop_request(first.from));
            }
            self.requests.pop_front();
            changed = true;
        }
        if changed {
            self.requests_changed();
        }
    }

    /// `AddTradeRequest`: the player `from` asks for a trade from its ship,
    /// unless the ship asked already. The chat gets a line when it knows
    /// the player.
    pub fn trade_request(&mut self, from: u32, ship: u32) {
        if self.requests.iter().any(|r| r.ship != 0 && r.ship == ship) {
            return;
        }
        let from = player_chat_id(from);
        self.requests.push_back(Request {
            timestamp_ms: rounded(self.now_ms),
            from,
            ship,
        });
        self.requests_changed();
        self.store.make_room(self.now_ms);
        let prefix = self.group_texts.get(text::TRADE_FROM).cloned();
        let nodes = [RdlNode::Style(NOTICE_STYLE)].into_iter();
        self.named_line(nodes.chain(prefix.map(RdlNode::Ref)).collect(), from);
    }

    /// `ChatGroupTradeRequestRemoved`: the ship asks no more.
    pub fn trade_request_gone(&mut self, ship: u32) {
        let at = self
            .requests
            .iter()
            .position(|r| r.ship != 0 && r.ship == ship);
        if let Some(at) = at {
            self.requests.remove(at);
            self.requests_changed();
        }
    }

    /// A line of `nodes` and the player's name; none for a player the chat
    /// does not know.
    pub fn named_line(&mut self, mut nodes: Vec<RdlNode>, player: u32) {
        if let Some(name) = self.table.name(player_chat_id(player)) {
            nodes.extend(name.nodes.iter().cloned());
            self.post(RenderDisplayList { nodes });
        }
    }

    /// The oldest invitation answered: accepted, the server is asked to
    /// join its player's group, or the client to begin the trade
    /// ([`Chat::accepted_trades`]); declined, a trade's player hears it and
    /// a group's only goes. False without one.
    pub fn answer_request(&mut self, accept: bool) -> bool {
        let Some(request) = self.requests.pop_front() else {
            return false;
        };
        match (accept, request.ship) {
            (true, 0) => self.outbox.push(message(command::JOIN, request.from)),
            (true, ship) => self.accepted_trades.push((request.from, ship)),
            (false, 0) => {}
            (false, _) => self.outbox.push(trade::stop_request(request.from)),
        }
        self.requests_changed();
        true
    }

    /// The Leave button.
    pub fn leave_group(&mut self) {
        self.outbox.push(message(command::LEAVE, self.connection));
    }
}

#[cfg(test)]
mod tests {
    use super::super::state::SYSTEM;
    use super::*;

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    fn chat() -> Chat {
        let mut chat = Chat::new(None);
        chat.connection = 2;
        for (player, name) in [(2, "Me"), (5, "Ada"), (6, "Ben")] {
            chat.player_joined(&units(name), player, false);
        }
        chat
    }

    fn wire(opcode: u32, player: u32) -> Vec<u8> {
        [opcode.to_le_bytes(), player.to_le_bytes()].concat()
    }

    /// The text of the newest line, its references followed.
    fn last(chat: &Chat) -> String {
        fn text(list: &RenderDisplayList, out: &mut String) {
            for node in &list.nodes {
                match node {
                    RdlNode::Text(t) | RdlNode::TextPtr(t) => {
                        out.push_str(&String::from_utf16_lossy(t));
                    }
                    RdlNode::Ref(l) => text(l, out),
                    _ => {}
                }
            }
        }
        let nodes = &chat.store.all.display.nodes;
        let mut out = String::new();
        if let Some(RdlNode::Ref(body)) = nodes.iter().rev().nth(1) {
            text(body, &mut out);
        }
        out
    }

    #[test]
    fn an_invitation_waits_twenty_seconds_and_once_for_a_player() {
        let mut chat = chat();
        chat.group_message(&wire(4, 5));
        assert!(last(&chat).ends_with("invitation from:Ada"));
        chat.group_message(&wire(4, 5));
        assert_eq!((chat.requests.len(), chat.store.len()), (1, 1));
        chat.now_ms = 20_999;
        chat.expire_requests();
        assert_eq!(chat.requests.len(), 1);
        chat.now_ms = 21_000;
        chat.expire_requests();
        assert!(chat.requests.is_empty());
    }

    #[test]
    fn a_trade_request_waits_beside_the_invitations() {
        let mut chat = chat();
        chat.group_message(&wire(4, 5));
        chat.trade_request(5, 77);
        chat.trade_request(5, 77);
        assert_eq!(chat.requests.len(), 2);
        assert!(last(&chat).ends_with("trade request from:Ada"));
        // Joining a group leaves the trade.
        chat.group_message(&wire(5, 5));
        assert_eq!(chat.requests.len(), 1);
        assert!(chat.answer_request(true));
        assert_eq!(chat.accepted_trades, [(5, 77)]);
        // Declined, or grown old, its player hears of it.
        for old in [false, true] {
            chat.trade_request(6, 78);
            if old {
                chat.now_ms = 60_000;
                chat.expire_requests();
            } else {
                chat.answer_request(false);
            }
            assert_eq!(chat.outbox.pop(), Some(trade::stop_request(6)));
            assert!(chat.requests.is_empty());
        }
        chat.trade_request(6, 78);
        chat.trade_request_gone(78);
        assert!(chat.requests.is_empty());
    }

    #[test]
    fn an_accepted_invitation_asks_to_join_and_joining_drops_the_others() {
        let mut chat = chat();
        chat.group_message(&wire(4, 5));
        chat.group_message(&wire(4, 6));
        assert!(chat.answer_request(true));
        assert_eq!(chat.outbox, [message(command::JOIN, 5)]);
        chat.group_message(&wire(5, 5));
        assert!(chat.requests.is_empty(), "Ben's too");
        assert!(chat.group.contains(&5));
        assert!(!chat.answer_request(true));
    }

    #[test]
    fn members_come_and_go_with_a_line() {
        let mut chat = chat();
        chat.group_message(&wire(6, 5));
        chat.group_message(&wire(6, 6));
        assert!(last(&chat).ends_with("New group member:Ben"));
        chat.group_message(&wire(8, 6));
        assert!(last(&chat).ends_with("has left:Ben"));
        assert_eq!(chat.group.iter().copied().collect::<Vec<_>>(), [5]);
        chat.group_message(&wire(7, 2));
        assert!(chat.group.is_empty() && chat.left_group);
        // Its own mission stops the player; another's is named.
        chat.group_message(&wire(0xF, 2));
        assert!(last(&chat).ends_with("complete your mission."));
        chat.group_message(&wire(0xF, 5));
        assert!(last(&chat).ends_with("in a mission: Ada"));
        // Nothing for a stranger, a command or a short message.
        let lines = chat.store.len();
        for data in [wire(3, 9), wire(0, 5), vec![3, 0, 0, 0]] {
            chat.group_message(&data);
        }
        assert_eq!(chat.store.len(), lines);
        assert_eq!(chat.target, SYSTEM);
    }
}
