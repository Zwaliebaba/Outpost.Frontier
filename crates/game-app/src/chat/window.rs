//! The chat's message window ("MsgWin", `chat_init.cpp`): the recent
//! messages over the game's screens, outside single player.
//!
//! `ChatCreateMsgWin` makes it at the menu's multiplayer choice,
//! `ChatShowMsgWin` shows and hides it, `ChatDestroyMsgWin` drops it at a
//! single-player start. [`find`] tells it from the chat panel's history,
//! which is the same class under another name.

use std::rc::Rc;

use neuron_client::ui::controls::msg_win::{ChatSnapshot, MsgWin, MsgWinFeed};
use neuron_client::ui::tree::{ACTIVE, NodeId, Payload, Ui, VISIBLE};
use neuron_core::math::Vector;

use super::state::{ChatHandle, SYSTEM, WindowCall};
use super::text_input;

/// The class and the window's name.
pub const CLASS: &[u8] = b"MsgWin";

/// `ChatCreateMsgWin`'s place and size, and the place beside the trade
/// window (`ChatPlaceMsgWinForTrade(1)`).
const PLACE: ([f32; 3], (f32, f32)) = ([-0.51, 0.25, -1.0], (1.0, 0.39));
const TRADE_PLACE: ([f32; 3], (f32, f32)) = ([-0.275, 0.045, -1.0], (0.56, 0.39));

/// What a message window shows of the chat: every message, or the recent
/// ones.
pub(super) struct Feed {
    pub chat: ChatHandle,
    pub all: bool,
}

impl MsgWinFeed for Feed {
    /// The recent messages age. (The affiliation notices are the client's,
    /// [`super::state::Chat::affiliation_changed`].)
    fn tick(&mut self, _ui: &mut Ui) {
        self.chat.borrow_mut().age();
    }
    fn snapshot(&self) -> Option<ChatSnapshot> {
        let chat = self.chat.borrow();
        Some(if self.all {
            chat.store.all.clone()
        } else {
            chat.store.recent.clone()
        })
    }
}

/// `G_ChatMsgWin`.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_name(CLASS)
}

/// The window's `Flags |= 3` or `&= 0xFC`.
pub(super) fn set_shown(ui: &mut Ui, shown: bool) {
    if let Some(n) = find(ui).and_then(|id| ui.node_mut(id)) {
        if shown {
            n.flags |= ACTIVE | VISIBLE;
        } else {
            n.flags &= !(ACTIVE | VISIBLE);
        }
    }
}

fn place(ui: &mut Ui, id: NodeId, ([x, y, z], (width, height)): ([f32; 3], (f32, f32))) {
    ui.set_position(id, Vector::new(x, y, z));
    if let Some(w) = ui.widget_mut::<MsgWin>(id) {
        w.win.base.set_norm_size(width, height);
    }
}

/// `ChatCreateMsgWin`: the window of the recent messages, shown, aligned to
/// the bottom, without a frame or a scroll bar; nothing when there is one.
fn create(ui: &mut Ui, chat: &ChatHandle) {
    if find(ui).is_some() {
        return;
    }
    let Some(id) = ui.create_by_class(Some(CLASS), CLASS, None, &mut Payload::None) else {
        return;
    };
    place(ui, id, PLACE);
    if let Some(w) = ui.widget_mut::<MsgWin>(id) {
        w.bind(Box::new(Feed {
            chat: Rc::clone(chat),
            all: false,
        }));
        w.win.base.draw_frame = false;
        w.win.base.set_align_mode(3);
        w.win.base.set_auto_scrollbar(false);
    }
    set_shown(ui, true);
}

/// The windows' part of the calls the chat took since the last time, in
/// their order.
pub fn sync(ui: &mut Ui, chat: &ChatHandle) {
    let calls = std::mem::take(&mut chat.borrow_mut().calls);
    for call in calls {
        match call {
            WindowCall::Create => create(ui, chat),
            WindowCall::Destroy => {
                if let Some(id) = find(ui) {
                    ui.delete_tree(id);
                }
            }
            WindowCall::Show(show) => set_shown(ui, show),
            WindowCall::Reset => {
                set_shown(ui, false);
                text_input::set_open(ui, chat, false);
                text_input::follow_target(ui, SYSTEM);
            }
        }
    }
}

/// `ChatPlaceMsgWinForTrade`: beside the trade window, or back.
pub fn place_for_trade(ui: &mut Ui, trading: bool) {
    if let Some(id) = find(ui) {
        place(ui, id, if trading { TRADE_PLACE } else { PLACE });
    }
}
