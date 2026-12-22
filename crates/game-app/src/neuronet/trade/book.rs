//! The state of a trade between two players (`nn_trade.cpp`,
//! `trade_equip_list.cpp`), without its window: the three lists of items,
//! what each ship has room for, the item whose quantity is asked and what
//! goes to the server.
//!
//! The reference keeps pointers to the lists' items; here an item is named
//! by its archetype and id ([`Key`]), which a list holds once.

use std::collections::BTreeMap;
use std::sync::Arc;

use game_sim::data::config::GameData;
use game_sim::data::equip_desc::{EquipDesc, list};
use game_sim::data::loadout::add_equipment_item;
use game_sim::protocol::common::{CommonMessage, PlayerTrade};
use neuron_core::id::create_id;
use neuron_core::num::trunc_to_i32;

/// `kUnlimitedAmmo`: what a limit of -1 becomes.
const UNLIMITED: i32 = 50_000_000;
/// The room of a ship whose hold is not known.
const UNKNOWN_ROOM: f64 = 1000.0;
/// The rows a list shows.
pub const ROWS: usize = 5;

/// An item: its archetype (0 for the credits) and its id.
pub type Key = (u32, u16);

/// The three lists (`TargetList`, `CenterList`, `PlayerList`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// What the other player offers.
    Theirs = 0,
    /// What the player offers.
    Offer = 1,
    /// What the player carries.
    Mine = 2,
}

/// `CTradeEquipList` without its rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TradeList {
    /// The items; the credits have archetype 0.
    pub items: Vec<EquipDesc>,
    /// `+0x58`, the credits' template's count.
    pub credits: i32,
    /// `TopIndex`.
    pub top: i32,
    /// `SelectedItem`: the item on the list's info card.
    pub card: Option<Key>,
    /// `bSelectMode`: the info card is open.
    pub select_mode: bool,
}

impl TradeList {
    /// `find_equipment_item` by the whole key.
    #[must_use]
    pub fn get(&self, key: Key) -> Option<&EquipDesc> {
        self.items.iter().find(|i| (i.arch_id, i.id) == key)
    }

    /// The last value of the list's scroll bar.
    #[must_use]
    pub fn scroll_range(&self) -> i32 {
        i32::try_from(self.items.len().saturating_sub(ROWS)).unwrap_or(i32::MAX)
    }
}

/// What a ship has room for, read of it each frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Room {
    /// The archetype's `hold_size`.
    pub hold: f64,
    /// `get_cargo_hold_remaining`.
    pub free: f64,
    /// `NanobotLimit`, `ShieldBatteryLimit` (-1 for none).
    pub limits: (i32, i32),
    /// `get_repair_kit_capacity_remaining`,
    /// `get_shield_battery_capacity_remaining`.
    pub left: (i32, i32),
    /// `get_ammo_capacity_remaining` of the archetypes in the lists.
    pub ammo: BTreeMap<u32, i32>,
}

/// The window's `Mode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// 1: before the window is set up.
    #[default]
    Closed,
    /// 2: the offer is shown.
    Browse,
    /// 3: how many of an item is asked.
    Quantity,
}

/// The trade.
#[derive(Clone, Debug)]
pub struct TradeBook {
    data: Arc<GameData>,
    lists: [TradeList; 3],
    pub mode: Mode,
    /// The player's equipment, of which its hold's use is counted.
    equipment: Vec<EquipDesc>,
    pub my_room: Option<Room>,
    pub their_room: Option<Room>,
    /// The hold the other player's ship had when the trade began.
    their_hold: f64,
    /// `SelectedLine`'s list and `SelectedItem`.
    pub picked: Option<(Side, Key)>,
    /// The quantity's range and value (`QuantityBar`), and what the number
    /// shows (`Quantity`).
    pub range: (i32, i32),
    pub quantity: i32,
    /// A digit was typed since the quantity was asked.
    typed: bool,
    /// `NanobotsOffered`, `BatteriesOffered`.
    offered: (i32, i32),
    /// Whether each side accepted: the other player, the player.
    pub accepted: (bool, bool),
    /// What goes to the server.
    pub outbox: Vec<CommonMessage>,
    /// `insufficient_cargo_space` was asked of the voice queue.
    pub no_room_voice: bool,
}

fn trade(action: u8) -> PlayerTrade {
    PlayerTrade {
        action,
        ..PlayerTrade::default()
    }
}

/// `IServer::RequestTrade(player)`: a trade asked of the player, or its own
/// request accepted.
#[must_use]
pub fn request(player: u32) -> CommonMessage {
    CommonMessage::PlayerTrade(PlayerTrade {
        target_player: player,
        ..trade(0x20)
    })
}

/// `IServer::StopTradeRequest(player)`: the player's request turned down.
#[must_use]
pub fn stop_request(player: u32) -> CommonMessage {
    CommonMessage::PlayerTrade(PlayerTrade {
        target_player: player,
        ..trade(0x80)
    })
}

/// `IServer::TerminateTrade(session, 0)`: the trade given up.
#[must_use]
pub fn terminate() -> CommonMessage {
    CommonMessage::PlayerTrade(trade(0x02))
}

impl TradeBook {
    /// A trade over what the player carries: its credits first, then the
    /// cargo that is neither mounted nor a mission's (`Rebuild`).
    #[must_use]
    pub fn new(data: Arc<GameData>, equipment: Vec<EquipDesc>, credits: i32) -> Self {
        let mut mine = TradeList::default();
        let carried = equipment.iter().filter(|i| i.equipped == 0 && !i.mission);
        mine.items.extend(carried);
        let mut book = Self {
            data,
            lists: [TradeList::default(), TradeList::default(), mine],
            mode: Mode::Closed,
            equipment,
            my_room: None,
            their_room: None,
            their_hold: 0.0,
            picked: None,
            range: (0, 100),
            quantity: 0,
            typed: false,
            offered: (0, 0),
            accepted: (false, false),
            outbox: Vec::new(),
            no_room_voice: false,
        };
        if credits != 0 {
            let line = book.credits_line(credits);
            let mine = &mut book.lists[Side::Mine as usize];
            mine.items.insert(0, line);
            mine.credits = credits;
        }
        book.mode = Mode::Browse;
        book
    }

    /// `CreditsTemplate` with a count.
    fn credits_line(&self, count: i32) -> EquipDesc {
        EquipDesc {
            count,
            ..EquipDesc::new(&self.data.strings)
        }
    }

    #[must_use]
    pub fn list(&self, side: Side) -> &TradeList {
        &self.lists[side as usize]
    }

    pub fn list_mut(&mut self, side: Side) -> &mut TradeList {
        &mut self.lists[side as usize]
    }

    #[must_use]
    pub fn data(&self) -> &GameData {
        &self.data
    }

    /// The archetypes whose ammunition room the ships are asked for.
    #[must_use]
    pub fn archetypes(&self) -> Vec<u32> {
        let items = self.lists.iter().flat_map(|l| &l.items);
        items.map(|i| i.arch_id).filter(|&a| a != 0).collect()
    }

    /// The other player's ship as the trade begins (`SetTarget`).
    pub fn begin_with(&mut self, room: Option<Room>) {
        self.their_hold = room.as_ref().map_or(0.0, |r| r.hold);
        self.their_room = room;
    }

    /// The row's button is lit: its item is the one whose quantity is asked
    /// or the one on its list's info card (the item's selection mark).
    #[must_use]
    pub fn marked(&self, side: Side, item: Key) -> bool {
        self.picked == Some((side, item)) || self.list(side).card == Some(item)
    }

    fn occupied(&self, items: &[EquipDesc]) -> f64 {
        items
            .iter()
            .map(|i| {
                let arch = self.data.archetypes.equipment.get(&i.arch_id);
                i.cargo_space_occupied(&self.data.strings, arch.map(|a| a.volume))
            })
            .sum()
    }

    /// `PlayerCargoUsed`: the player's hold as the trade would leave it.
    #[must_use]
    pub fn my_hold_used(&self) -> f64 {
        self.occupied(&self.equipment) - self.occupied(&self.list(Side::Offer).items)
            + self.occupied(&self.list(Side::Theirs).items)
    }

    /// `TargetCargoUsed`: the other player's hold as the trade would leave
    /// it.
    #[must_use]
    pub fn their_hold_used(&self) -> f64 {
        let free = self.their_room.as_ref().map_or(0.0, |r| r.free);
        (self.their_hold - free) - self.occupied(&self.list(Side::Theirs).items)
            + self.occupied(&self.list(Side::Offer).items)
    }

    /// How much of each hold is used, from 0 to 1 (`Draw`'s two bars; the
    /// player's hold is `hold`).
    #[must_use]
    pub fn hold_shares(&self) -> (f64, f64) {
        let share = |used: f64, hold: f64| {
            if used > 1e-5 {
                (used / hold).min(1.0)
            } else {
                0.0
            }
        };
        let hold = self.my_room.as_ref().map_or(0.0, |r| r.hold);
        (
            share(self.my_hold_used(), hold),
            share(self.their_hold_used(), self.their_hold),
        )
    }

    /// `CTradeEquipList::SetMoney`: the list's credits, whose line goes at
    /// 0 and comes at the end otherwise.
    pub fn set_money(&mut self, side: Side, count: i32) {
        let new = self.credits_line(count);
        let list = &mut self.lists[side as usize];
        match list.items.iter_mut().find(|i| i.arch_id == 0) {
            Some(_) if count == 0 => list.items.retain(|i| i.arch_id != 0),
            Some(line) => line.count = count,
            None if count != 0 => list.items.push(new),
            None => {}
        }
        list.credits = count;
    }

    /// `add_equipment_item` of a line on a list, merged with one of its kind
    /// when they combine.
    fn add(&mut self, side: Side, item: &EquipDesc) {
        let combinable = self.data.goods.arch_is_combinable(item.arch_id);
        let items = &mut self.lists[side as usize].items;
        if add_equipment_item(items, item, combinable, &self.data.strings).is_err() {
            items.push(*item);
        }
    }

    fn remove(&mut self, side: Side, item: Key, count: i32) {
        let items = &mut self.lists[side as usize].items;
        let _ = list::remove_equipment_item(items, item.1, count);
        self.forget_gone();
    }

    /// The picked item and the cards' items that left their lists.
    fn forget_gone(&mut self) {
        if let Some((side, item)) = self.picked
            && self.list(side).get(item).is_none()
        {
            self.picked = None;
        }
    }

    /// `AddTargetItem`: the other player offered an item. A quantity that
    /// is asked follows what there is room for now.
    pub fn their_item(&mut self, item: &PlayerTrade) {
        let line = EquipDesc {
            arch_id: item.equip_arch_id,
            count: item.equip_count,
            health: item.equip_health,
            id: item.equip_id,
            ..EquipDesc::new(&self.data.strings)
        };
        self.add(Side::Theirs, &line);
        self.ask_again();
    }

    /// `RemoveTargetItem`: the other player took an item back. The card of
    /// an item that went closes; answers whether one did.
    pub fn their_item_back(&mut self, item: &PlayerTrade) -> bool {
        self.remove(
            Side::Theirs,
            (item.equip_arch_id, item.equip_id),
            item.equip_count,
        );
        let theirs = self.list(Side::Theirs);
        // The reference also closes the card of an item of which some stays.
        let closes = theirs
            .card
            .is_some_and(|c| theirs.get(c).is_none() || c == (item.equip_arch_id, item.equip_id));
        if closes {
            let theirs = self.list_mut(Side::Theirs);
            theirs.card = None;
            theirs.select_mode = false;
        }
        self.ask_again();
        closes
    }

    fn ask_again(&mut self) {
        if self.mode == Mode::Quantity {
            self.ask_quantity(true);
        }
    }

    /// A row of the player's cargo or its offer pressed: how many of the
    /// item. False when it is the one asked already.
    pub fn pick(&mut self, side: Side, item: Key) -> bool {
        if self.picked == Some((side, item)) {
            return false;
        }
        self.picked = Some((side, item));
        self.mode = Mode::Quantity;
        self.ask_quantity(false);
        true
    }

    /// `SetMode(3)`, and 4 (`again`): the range the item's quantity has. The
    /// most is what is there and, from the player's cargo, what the other
    /// ship takes; with no room at all the question goes.
    fn ask_quantity(&mut self, again: bool) {
        let Some((side, item)) = self.picked else {
            self.mode = Mode::Browse;
            return;
        };
        let count = self.list(side).get(item).map_or(0, |i| i.count);
        let most = if side == Side::Mine {
            self.their_most(item.0, count)
        } else {
            count
        };
        self.range = (0, count.min(most));
        if again {
            self.no_room_voice |= self.quantity > most;
        } else {
            self.typed = false;
        }
        self.set_quantity(most);
        if most < 1 {
            self.no_room_voice = true;
            self.close_quantity();
        }
    }

    /// How many units of an archetype the other ship takes, `count` for one
    /// that fills no hold.
    fn their_most(&self, arch: u32, count: i32) -> i32 {
        let limit = |limit: i32, left: i32, offered: i32| {
            let has = limit.wrapping_sub(left);
            let limit = if limit == -1 { UNLIMITED } else { limit };
            limit.wrapping_sub(has).wrapping_sub(offered)
        };
        let room = self.their_room.clone().unwrap_or_default();
        let ammo = |room: &Room| room.ammo.get(&arch).copied().unwrap_or(-1);
        let most = if arch == battery_arch() {
            limit(room.limits.1, room.left.1, self.offered.1)
        } else if arch == nanobot_arch() {
            limit(room.limits.0, room.left.0, self.offered.0)
        } else if self.my_room.as_ref().is_some_and(|r| ammo(r) > -1) {
            // Ammunition: less what is offered already.
            let offer = &self.list(Side::Offer).items;
            let offered = list::find_matching_cargo(offer, &self.data.goods, arch, 1, 1.0)
                .map_or(0, |at| offer[at].count);
            ammo(&room).wrapping_sub(offered)
        } else {
            let unit = EquipDesc {
                arch_id: arch,
                ..self.credits_line(1)
            };
            let volume = self.occupied(&[unit]);
            if volume == 0.0 {
                return count;
            }
            let free = if self.their_hold == 0.0 {
                UNKNOWN_ROOM
            } else {
                self.their_hold - self.their_hold_used()
            };
            trunc_to_i32(free / volume)
        };
        most.max(0)
    }

    /// `SetQuantity`: the number, within the range.
    pub fn set_quantity(&mut self, quantity: i32) {
        let (least, most) = self.range;
        self.quantity = quantity.min(most).max(least);
    }

    /// The keypad (`KeyEvent`): Backspace, or a digit after the number's.
    /// They act as the key goes `up`. The first digit is to replace the
    /// number, but the key's way down already counts as typed, so in the
    /// reference, as here, it follows the number too. Whether the key was
    /// one of them.
    pub fn key(&mut self, key: u32, up: bool) -> bool {
        if self.mode != Mode::Quantity {
            return false;
        }
        let taken = match key {
            8 => {
                if up {
                    self.quantity /= 10;
                }
                true
            }
            0x30..=0x39 => {
                if up {
                    if !self.typed {
                        self.quantity = 0;
                    }
                    let digit = key.cast_signed() - 0x30;
                    let number = self.quantity.wrapping_mul(10).wrapping_add(digit);
                    if (self.range.0..=self.range.1).contains(&number) {
                        self.quantity = number;
                    }
                }
                true
            }
            _ => false,
        };
        self.typed = true;
        taken
    }

    /// The question goes: accepted before, or cancelled.
    pub fn close_quantity(&mut self) {
        self.picked = None;
        self.mode = Mode::Browse;
    }

    /// The accept button of the quantity: from the player's cargo so many
    /// are added to the offer, from the offer so many stay in it.
    pub fn accept_quantity(&mut self) {
        if let Some((side, item)) = self.picked {
            let value = self.quantity;
            match (item.0 == 0, side) {
                (true, Side::Offer) => {
                    let offer = self.list(Side::Offer).credits;
                    if value < offer {
                        self.move_money(value - offer);
                    }
                }
                (true, _) if value != 0 => self.move_money(value),
                (false, Side::Offer) => self.take_back(item, value),
                (false, _) if value != 0 => self.offer(item, value),
                _ => {}
            }
        }
        self.close_quantity();
    }

    /// Credits into the offer, or out of it, and the offer's sum sent.
    fn move_money(&mut self, more: i32) {
        let offer = self.list(Side::Offer).credits.wrapping_add(more);
        self.set_money(Side::Offer, offer);
        let mine = self.list(Side::Mine).credits.wrapping_sub(more);
        self.set_money(Side::Mine, mine);
        self.outbox.push(CommonMessage::PlayerTrade(PlayerTrade {
            money: offer,
            ..trade(0x04)
        }));
    }

    fn send_item(&mut self, action: u8, item: &EquipDesc) {
        self.outbox.push(CommonMessage::PlayerTrade(PlayerTrade {
            equip_arch_id: item.arch_id,
            equip_count: item.count,
            equip_health: item.health,
            equip_id: item.id,
            ..trade(action)
        }));
    }

    fn offer(&mut self, item: Key, count: i32) {
        let Some(line) = self.list(Side::Mine).get(item) else {
            return;
        };
        let moved = EquipDesc { count, ..*line };
        self.send_item(0x08, &moved);
        if item.0 == battery_arch() {
            self.offered.1 = self.offered.1.wrapping_add(count);
        } else if item.0 == nanobot_arch() {
            self.offered.0 = self.offered.0.wrapping_add(count);
        }
        self.add(Side::Offer, &moved);
        self.remove(Side::Mine, item, count);
    }

    fn take_back(&mut self, item: Key, stays: i32) {
        let Some(line) = self.list(Side::Offer).get(item) else {
            return;
        };
        let back = line.count.wrapping_sub(stays);
        if back <= 0 {
            return;
        }
        let moved = EquipDesc {
            count: back,
            ..*line
        };
        if item.0 == battery_arch() {
            self.offered.1 = stays;
        } else if item.0 == nanobot_arch() {
            self.offered.0 = stays;
        }
        self.send_item(0x10, &moved);
        self.remove(Side::Offer, item, back);
        self.add(Side::Mine, &moved);
    }

    /// "Accept trade": the player's text at once, the rest is the server's.
    pub fn accept(&mut self) {
        self.accepted.1 = true;
        self.outbox.push(CommonMessage::PlayerTrade(PlayerTrade {
            accepted: true,
            ..trade(0x40)
        }));
    }

    /// The offers changed: neither side has accepted.
    pub fn changed(&mut self) {
        self.accepted = (false, false);
    }
}

/// `G_NanobotArchId`.
fn nanobot_arch() -> u32 {
    create_id(crate::hud::status::NANOBOT_ARCH)
}

/// `G_ShieldBatteryArchId`.
fn battery_arch() -> u32 {
    create_id(crate::hud::status::SHIELD_BATTERY_ARCH)
}

/// `SetQuantity`'s text: the number with a comma before every third digit
/// from the right.
#[must_use]
pub fn grouped(number: i32) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i != 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}
