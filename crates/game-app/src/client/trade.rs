//! The client's part of a trade between players (P6.1): the server's
//! trade messages applied to the group window's requests and the trade
//! window, the two ships read for the trade each frame, and what the
//! player asked sent to the server.

use game_sim::object::{ObjHandle, World};
use game_sim::protocol::common::{CommonMessage, PlayerTrade};
use neuron_client::text::rdl::{RdlNode, RenderDisplayList, load_ids};
use neuron_client::ui::tree::Ui;
use neuron_core::id::create_id;
use neuron_core::time::Clock;

use super::{ClientCore, ToServer};
use crate::hud::target::{self, HudTarget};
use crate::neuronet::main_button;
use crate::neuronet::trade;
use crate::neuronet::trade::book::{self, Room, TradeBook};
use crate::receiver::own_objects::descriptions;

/// The notice of a trade the player asked for (`HudTarget`'s `StyleList`):
/// its style and its text.
const REQUESTED: (u16, u32) = (0x3EA8, 0x60070);

/// What a ship has room for, with the ammunition of `archetypes`.
fn room(world: &World, ship: ObjHandle, archetypes: &[u32]) -> Option<Room> {
    let ships = &world.data().archetypes.ships;
    let arch = ships.get(&world.get(ship)?.archetype)?;
    let ammo = |&a: &u32| Some((a, world.ammo_capacity_remaining(ship, a)?));
    Some(Room {
        hold: f64::from(arch.hold_size),
        free: world.cargo_hold_remaining(ship)?,
        limits: (arch.nanobot_limit, arch.shield_battery_limit),
        left: (
            world.repair_kit_capacity_remaining(ship)?,
            world.shield_battery_capacity_remaining(ship)?,
        ),
        ammo: archetypes.iter().filter_map(ammo).collect(),
    })
}

/// A chat name's text.
fn plain(name: &RenderDisplayList) -> Vec<u16> {
    let text = name.nodes.iter().map(|n| match n {
        RdlNode::Text(t) | RdlNode::TextPtr(t) => t.as_slice(),
        _ => &[],
    });
    text.collect::<Vec<_>>().concat()
}

impl<C: Clock> ClientCore<'_, C> {
    fn own_ship(&self) -> Option<ObjHandle> {
        let receiver = &self.link.as_ref()?.receiver;
        let (_, object) = receiver.objects.find(receiver.player.character_id, 1)?;
        object.handle
    }

    /// Before the interface's update: the server's trade messages, in
    /// order, then the open trade's view of the two ships.
    pub(super) fn sync_trade(&mut self, ui: &mut Ui) {
        let Some(link) = self.link.as_mut() else {
            return;
        };
        for message in std::mem::take(&mut link.receiver.player.trades) {
            self.trade_message(ui, &message);
        }
        let player = self.own_ship();
        let (Some(book), Some(session)) = (trade::book(ui), self.session.as_deref()) else {
            return;
        };
        let world = session.world_ref();
        let archetypes = book.archetypes();
        book.my_room = player.and_then(|p| room(world, p, &archetypes));
        let partner = self.trade_partner.and_then(|id| world.find(id));
        book.their_room = partner.and_then(|p| room(world, p, &archetypes));
    }

    /// One of `SendCommonPlayerTrade*`.
    fn trade_message(&mut self, ui: &mut Ui, m: &PlayerTrade) {
        let theirs = self
            .link
            .as_ref()
            .is_some_and(|l| l.receiver.player.character_id != m.target_player);
        match m.action {
            0x01 => self.begin_trade(ui, m.target_player),
            0x02 => {
                if let Some(window) = trade::find(ui) {
                    if m.reason == 1 {
                        self.sync_traded_cargo();
                    }
                    trade::close(ui, window);
                }
                self.trade_partner = None;
                self.chat.borrow_mut().trade_requested = false;
            }
            0x40 => trade::change(ui, |b| {
                let side = if theirs {
                    &mut b.accepted.0
                } else {
                    &mut b.accepted.1
                };
                *side = m.accepted;
            }),
            0x04 | 0x08 | 0x10 => {
                trade::change(ui, |b| {
                    match m.action {
                        0x04 if theirs => b.set_money(book::Side::Theirs, m.money),
                        0x08 if theirs => b.their_item(m),
                        _ => {}
                    }
                    b.changed();
                });
                if m.action == 0x10 && theirs {
                    trade::their_item_back(ui, m);
                }
            }
            0x20 => {
                if let Some(owner) = self.trade_asker(m.target_player, true) {
                    self.chat.borrow_mut().trade_request(owner, m.target_player);
                }
            }
            0x80 => {
                if self.trade_asker(m.target_player, false).is_some() {
                    self.chat.borrow_mut().trade_request_gone(m.target_player);
                }
                self.chat.borrow_mut().trade_requested = false;
            }
            _ => {}
        }
    }

    /// The ship `id` marked as one whose player asks for a trade, or not;
    /// its owner. `None` for a ship the client does not have.
    fn trade_asker(&mut self, id: u32, asks: bool) -> Option<u32> {
        let (_, object) = self.link.as_ref()?.receiver.objects.find(id, 1)?;
        let world = self.session.as_deref_mut()?.world();
        let object = world.get_mut(object.handle?)?;
        let owner = object.simple.owner_player;
        object.as_ship_mut()?.asks_for_trade = asks;
        Some(owner)
    }

    /// `SendCommonPlayerTradeInitiateTrade`: the bar's panel closed, the
    /// trade window opened with the ship `id`, whose own request goes.
    fn begin_trade(&mut self, ui: &mut Ui, id: u32) {
        main_button::on_modal_open(ui);
        let (Some(link), Some(session)) = (self.link.as_ref(), self.session.as_deref_mut()) else {
            return;
        };
        let world = session.world();
        let player = &link.receiver.player;
        let equipment = descriptions(world, &player.equipment);
        let credits = player.credits.cast_signed();
        let mut book = TradeBook::new(world.data_arc(), equipment, credits);
        let partner = world.find(id);
        book.begin_with(partner.and_then(|p| room(world, p, &[])));
        let owner = partner
            .and_then(|p| world.get(p))
            .map_or(0, |o| o.simple.owner_player);
        let mine = link.receiver.login.selected.as_ref();
        let mine = mine.map(|s| s.name.clone()).unwrap_or_default();
        let theirs = {
            let chat = self.chat.borrow();
            let id = crate::chat::state::player_chat_id(owner);
            chat.table.name(id).map(|n| plain(n)).unwrap_or_default()
        };
        self.trade_partner = Some(id);
        let _ = trade::open(ui, book, (&mine, &theirs));
        self.chat.borrow_mut().trade_request_gone(id);
    }

    /// The end of a trade that was made: the player's ship's cargo becomes
    /// the player's equipment list's (`CEqObj::sync_cargo`).
    fn sync_traded_cargo(&mut self) {
        let ship = self.own_ship();
        if let (Some(ship), Some(link), Some(session)) =
            (ship, self.link.as_ref(), self.session.as_deref_mut())
        {
            let world = session.world();
            let list = descriptions(world, &link.receiver.player.equipment);
            world.sync_cargo(ship, &list);
        }
    }

    /// After the interface's update: the trade the player asked its
    /// target's owner for, one it accepted in the group window, one that is
    /// given up because the target changed or is too far, and what the
    /// trade window leaves.
    pub(super) fn send_trade(&mut self, ui: &mut Ui) {
        let mut out: Vec<CommonMessage> = Vec::new();
        let panel = ui
            .find_by_name(target::NAME)
            .and_then(|t| ui.widget_mut::<HudTarget>(t));
        let (asked, withdrawn) = panel.map_or((false, false), |t| {
            (
                std::mem::take(&mut t.pending_trade),
                std::mem::take(&mut t.withdraw_trade),
            )
        });
        if withdrawn && (self.chat.borrow().trade_requested || trade::find(ui).is_some()) {
            // `WithdrawTrade`: the reference names the player itself.
            out.push(book::stop_request(self.chat.borrow().connection));
            out.push(book::terminate());
            self.chat.borrow_mut().trade_requested = false;
        }
        if asked {
            out.extend(self.ask_for_trade(ui));
        }
        let accepted = std::mem::take(&mut self.chat.borrow_mut().accepted_trades);
        for (player, ship) in accepted {
            out.extend(self.accept_trade(player, ship));
        }
        if let Some(book) = trade::book(ui) {
            out.append(&mut book.outbox);
            if std::mem::take(&mut book.no_room_voice) {
                let line = create_id(b"insufficient_cargo_space");
                self.nn_voice_requests.push((line, false));
            }
        }
        if let Some(link) = self.link.as_mut() {
            for message in out {
                link.send(ToServer::Common(message));
            }
        }
    }

    /// `HudTarget::OnEvent(0xCA)`: the owner of the ship's target asked for
    /// a trade, unless one was asked already, with a line in the chat.
    fn ask_for_trade(&mut self, ui: &Ui) -> Option<CommonMessage> {
        if self.chat.borrow().trade_requested {
            return None;
        }
        let world = self.session.as_deref()?.world_ref();
        let target = world.inspect(self.own_ship()?)?.ship?.target?;
        let owner = world.get(target)?.simple.owner_player;
        if owner == 0 {
            return None;
        }
        let mut chat = self.chat.borrow_mut();
        chat.trade_requested = true;
        let mut line = RenderDisplayList::new();
        line.push(RdlNode::Style(REQUESTED.0));
        if let Some(catalogs) = ui.catalogs.as_deref()
            && load_ids(&mut line, catalogs, REQUESTED.1)
        {
            line.remove_last_paragraph();
        }
        chat.named_line(line.nodes, owner);
        Some(book::request(owner))
    }

    /// The group window's "accept trade": the asking ship targeted, then
    /// its player asked back, which begins the trade.
    fn accept_trade(&mut self, player: u32, ship: u32) -> Option<CommonMessage> {
        let own = self.own_ship()?;
        let (_, object) = self.link.as_ref()?.receiver.objects.find(ship, 1)?;
        let other = object.handle?;
        let world = self.session.as_deref_mut()?.world();
        let _ = crate::player_target::set_target(
            world,
            own,
            Some(other),
            crate::player_target::SUBOBJ_ID_NONE,
        );
        Some(book::request(player))
    }
}
