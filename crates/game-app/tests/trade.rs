//! The trade between two players (`game_app::neuronet::trade`, P6.1) on the
//! original data in `outdir/`: the window's rows, the quantity, the offers,
//! the info card and what goes to the server.

#[path = "support/interface.rs"]
mod interface;

use std::sync::Arc;

use game_app::neuronet::trade::book::{self, Mode, Room, Side, TradeBook};
use game_app::neuronet::{self, trade};
use game_sim::data::config::{DataConfig, GameData};
use game_sim::data::equip_desc::EquipDesc;
use game_sim::protocol::CommonMessage;
use game_sim::protocol::common::PlayerTrade;
use neuron_client::engine::Engine;
use neuron_client::render::ff::device::RecordingBackend;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::tree::{ACTIVE, NodeId, Property, QuadHost, Ui, VISIBLE};
use neuron_core::id::create_id;
use neuron_core::vfs::Host;

/// A cargo with a volume of 1 each, and one that does not combine.
const GOOD: &[u8] = b"commodity_gold";
const GUN: &[u8] = b"li_gun01_mark01";

fn game_data() -> Option<Arc<GameData>> {
    let top = interface::data_dir().join("..");
    let install = Host::new(top);
    let config = DataConfig::read(&install, b"OutpostFrontier.ini")?;
    let mut data = GameData::new();
    data.load(&Host::new(interface::data_dir()), &config, None);
    Some(Arc::new(data))
}

fn item(data: &GameData, name: &[u8], id: u16, count: i32) -> EquipDesc {
    EquipDesc {
        arch_id: create_id(name),
        id,
        count,
        ..EquipDesc::new(&data.strings)
    }
}

/// A trade of a player with 1000 credits, 30 gold and a gun, in a hold of
/// 40, with one whose hold has room for 12.
fn book(data: &Arc<GameData>) -> TradeBook {
    let mounted = EquipDesc {
        equipped: 1,
        ..item(data, GUN, 9, 1)
    };
    let cargo = vec![mounted, item(data, GOOD, 3, 30), item(data, GUN, 4, 1)];
    let mut book = TradeBook::new(Arc::clone(data), cargo, 1000);
    let room = |hold, free| Room {
        hold,
        free,
        limits: (10, 10),
        left: (10, 10),
        ..Room::default()
    };
    book.my_room = Some(room(40.0, 10.0));
    book.begin_with(Some(room(25.0, 12.0)));
    book
}

fn sent(book: &mut TradeBook) -> Vec<PlayerTrade> {
    std::mem::take(&mut book.outbox)
        .into_iter()
        .filter_map(|m| match m {
            CommonMessage::PlayerTrade(t) => Some(t),
            _ => None,
        })
        .collect()
}

#[test]
fn an_offer_moves_the_cargo_and_tells_the_server() {
    let Some(data) = game_data() else { return };
    let mut b = book(&data);
    // The credits come first; what is mounted is left out.
    let mine: Vec<_> = b.list(Side::Mine).items.iter().map(|i| i.id).collect();
    assert_eq!(mine, [0, 3, 4]);
    let gold = (create_id(GOOD), 3);
    assert!(b.pick(Side::Mine, gold));
    // As much as the other ship has room for.
    assert_eq!((b.mode, b.range, b.quantity), (Mode::Quantity, (0, 12), 12));
    b.set_quantity(5);
    b.accept_quantity();
    assert_eq!(b.mode, Mode::Browse);
    assert_eq!(b.list(Side::Offer).get(gold).unwrap().count, 5);
    assert_eq!(b.list(Side::Mine).get(gold).unwrap().count, 25);
    let out = sent(&mut b);
    assert_eq!(
        (out[0].action, out[0].equip_arch_id, out[0].equip_count),
        (0x08, gold.0, 5)
    );
    // Both holds as the trade would leave them.
    assert!((b.their_hold_used() - 18.0).abs() < 1e-6);
    // The offer is asked for what stays in it.
    assert!(b.pick(Side::Offer, gold));
    assert_eq!((b.range, b.quantity), ((0, 5), 5));
    b.set_quantity(2);
    b.accept_quantity();
    assert_eq!(b.list(Side::Offer).get(gold).unwrap().count, 2);
    assert_eq!(b.list(Side::Mine).get(gold).unwrap().count, 28);
    let out = sent(&mut b);
    assert_eq!((out[0].action, out[0].equip_count), (0x10, 3));
}

#[test]
fn credits_are_offered_as_a_sum() {
    let Some(data) = game_data() else { return };
    let mut b = book(&data);
    assert!(b.pick(Side::Mine, (0, 0)));
    assert_eq!(b.range, (0, 1000));
    b.set_quantity(400);
    b.accept_quantity();
    assert!(b.pick(Side::Mine, (0, 0)));
    b.accept_quantity();
    let money: Vec<_> = sent(&mut b).iter().map(|t| (t.action, t.money)).collect();
    assert_eq!(money, [(4, 400), (4, 1000)]);
    assert!(b.list(Side::Mine).get((0, 0)).is_none(), "all offered");
    assert!(b.pick(Side::Offer, (0, 0)));
    b.set_quantity(0);
    b.accept_quantity();
    assert_eq!(sent(&mut b)[0].money, 0);
    assert!(b.list(Side::Offer).items.is_empty());
    assert_eq!(b.list(Side::Mine).credits, 1000);
}

#[test]
fn a_full_ship_takes_nothing_and_its_own_offer_makes_room() {
    let Some(data) = game_data() else { return };
    let mut b = book(&data);
    let gold = (create_id(GOOD), 3);
    if let Some(room) = b.their_room.as_mut() {
        room.free = 0.0;
    }
    assert!(b.pick(Side::Mine, gold));
    assert_eq!(b.mode, Mode::Browse, "nothing fits");
    assert!(std::mem::take(&mut b.no_room_voice));
    let theirs = PlayerTrade {
        action: 0x08,
        equip_arch_id: gold.0,
        equip_count: 4,
        equip_health: 1.0,
        equip_id: 7,
        ..PlayerTrade::default()
    };
    b.their_item(&theirs);
    assert!(b.pick(Side::Mine, gold));
    assert_eq!(b.range, (0, 4));
    // It is taken back while the quantity is asked: nothing fits again.
    let _ = b.their_item_back(&theirs);
    assert_eq!(b.mode, Mode::Browse);
    assert!(b.no_room_voice);
}

/// The open window over [`book`].
struct Window {
    engine: Engine<RecordingBackend>,
    id: NodeId,
}

impl Window {
    fn open(data: &Arc<GameData>) -> Option<Self> {
        let (mut engine, _) = interface::interface()?;
        let ui = engine.ui_mut().expect("the UI manager");
        neuronet::register(&mut ui.factory);
        let names: [Vec<u16>; 2] = ["Me", "Ada"].map(|n| n.encode_utf16().collect());
        let id = trade::open(ui, book(data), (&names[0], &names[1]))?;
        let mut window = Self { engine, id };
        window.frame();
        Some(window)
    }

    fn ui(&mut self) -> &mut Ui {
        self.engine.ui_mut().expect("the UI manager")
    }

    fn frame(&mut self) {
        let ui = self.ui();
        ui.update_all(1.0 / 30.0);
        ui.draw_all(&mut QuadHost::default());
    }

    /// The children whose name begins with `name`, in their order.
    fn all(&mut self, name: &str) -> Vec<NodeId> {
        let id = self.id;
        let ui = self.ui();
        let children = ui.node(id).unwrap().children().to_vec();
        let mut found: Vec<_> = children
            .into_iter()
            .filter(|&c| ui.node(c).unwrap().name().starts_with(name.as_bytes()))
            .collect();
        found.sort_by_key(|&c| ui.node(c).unwrap().name().to_vec());
        found
    }

    /// The shown controls that stand on one spot, by twos. Left out are the
    /// scroll bars, whose parts have the places, and an item's icon, which
    /// lies on its frame.
    fn at_one_place(&mut self) -> Vec<String> {
        let mut places: Vec<([f32; 2], String)> = Vec::new();
        let mut double = Vec::new();
        for id in self.all("") {
            let ui = self.ui();
            let node = ui.node(id).unwrap();
            let name = String::from_utf8_lossy(node.name()).into_owned();
            if node.flags & VISIBLE == 0
                || name.contains("ScrollBar")
                || name.starts_with("IconMesh")
            {
                continue;
            }
            let Some(control) = ui.win_control(id) else {
                continue;
            };
            let at = [
                node.position.x + control.offset.x,
                node.position.y + control.offset.y,
            ];
            let same = |p: &[f32; 2]| (p[0] - at[0]).hypot(p[1] - at[1]) < 0.001;
            if let Some((_, other)) = places.iter().find(|(p, _)| same(p)) {
                double.push(format!("{other} and {name}"));
            }
            places.push((at, name));
        }
        assert!(places.len() > 20, "{} controls", places.len());
        double
    }

    fn one(&mut self, name: &str) -> NodeId {
        self.all(name)[0]
    }

    fn click(&mut self, from: NodeId) {
        let id = self.id;
        let property = Property::FromChild {
            msg: 0x26,
            from,
            value: 0,
        };
        self.ui().property(id, property);
    }

    fn shown(&mut self, id: NodeId) -> bool {
        self.ui().node(id).unwrap().flags & VISIBLE != 0
    }

    fn text(&mut self, id: NodeId) -> String {
        let text = &self.ui().widget::<TextControlWidget>(id).unwrap().text.text;
        let units = text.text().unwrap_or_default();
        let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end])
    }

    fn book(&mut self) -> &mut TradeBook {
        trade::book(self.ui()).expect("the trade")
    }
}

#[test]
fn the_window_shows_the_cargo_and_asks_for_a_quantity() {
    let Some(data) = game_data() else { return };
    let Some(mut w) = Window::open(&data) else {
        return;
    };
    let (mine, theirs) = (w.one("PlayerName"), w.one("TargetName"));
    assert_eq!((w.text(mine), w.text(theirs)), ("Me".into(), "Ada".into()));
    // The rows' windows by name: the quantity's row first, then the other
    // player's five, the player's and the offer's.
    let counts = w.all("ItemCount");
    let frames = w.all("IconFrame");
    assert_eq!((counts.len(), frames.len()), (16, 16));
    let player = 6;
    let shown: Vec<_> = (player..player + 5).map(|n| w.shown(frames[n])).collect();
    assert_eq!(shown, [true, true, true, false, false]);
    let texts: Vec<_> = (player..player + 3).map(|n| w.text(counts[n])).collect();
    assert_eq!(texts, ["1000", "30", "1"]);
    let accept = w.one("AcceptTradeFrame");
    let quantity = w.one("QuantFrame");
    assert!(w.shown(accept) && !w.shown(quantity));

    w.click(frames[player + 1]);
    assert!(!w.shown(accept) && w.shown(quantity));
    let number = w.one("QuantText");
    assert!(w.text(number).starts_with("12"));
    w.book().set_quantity(5);
    let ok = w.one("QuantAccept");
    w.click(ok);
    assert_eq!(w.text(counts[player + 1]), "25");
    assert_eq!(w.text(counts[11]), "5", "the offer's first row");
    assert!(w.shown(accept) && !w.shown(quantity));

    // "Accept trade" is the player's at once; a change takes it back.
    w.click(accept);
    assert_eq!(w.book().accepted, (false, true));
    trade::change(w.ui(), TradeBook::changed);
    w.frame();
    assert_eq!(w.book().accepted, (false, false));
}

#[test]
fn the_question_button_shows_the_item_on_a_card() {
    let Some(data) = game_data() else { return };
    let Some(mut w) = Window::open(&data) else {
        return;
    };
    let theirs = PlayerTrade {
        action: 0x08,
        equip_arch_id: create_id(GOOD),
        equip_count: 4,
        equip_health: 1.0,
        equip_id: 7,
        ..PlayerTrade::default()
    };
    trade::change(w.ui(), |b| b.their_item(&theirs));
    w.frame();
    let questions = w.all("InfoCard");
    assert_eq!(questions.len(), 10, "no card for the offer");
    let card = w.one("TICFrame");
    assert!(!w.shown(card));
    w.click(questions[0]);
    assert!(w.shown(card));
    let title = w.one("TICTitle");
    assert!(!w.text(title).is_empty());
    // The item goes: so does its card.
    trade::their_item_back(w.ui(), &theirs);
    w.frame();
    assert!(!w.shown(card));
}

#[test]
fn closing_gives_the_trade_up_and_the_server_ends_it() {
    let Some(data) = game_data() else { return };
    let Some(mut w) = Window::open(&data) else {
        return;
    };
    let close = w.one("TradeClose");
    w.click(close);
    assert_eq!(w.book().outbox, [book::terminate()]);
    assert_eq!(w.ui().node(close).unwrap().flags & ACTIVE, 0);
    let id = w.id;
    trade::close(w.ui(), id);
    w.frame();
    assert!(trade::find(w.ui()).is_none());
}

/// PT140: the window's controls stand at the hardpoints of its background, a
/// compound file, whose root part has them (`NnTrade::GetHardpointTransform`
/// asks the instance's archetype).
#[test]
fn the_controls_stand_at_the_backgrounds_hardpoints() {
    let Some(data) = game_data() else { return };
    let Some(mut w) = Window::open(&data) else {
        return;
    };
    let children = w.all("");
    let ui = w.ui();
    let mut at_hardpoints = 0;
    for child in children {
        let Some(c) = ui.win_control(child).filter(|c| !c.hardpoint.is_empty()) else {
            continue;
        };
        let [name, hardpoint] = [ui.node(child).unwrap().name(), &c.hardpoint]
            .map(|n| String::from_utf8_lossy(n).into_owned());
        assert!(c.attached, "{name} at {hardpoint}");
        at_hardpoints += 1;
    }
    assert!(at_hardpoints > 25, "{at_hardpoints}");
    // The other player's five rows, the player's and the offer's, by name
    // (the quantity's row is the first).
    let frames = w.all("IconFrame");
    let x = |w: &mut Window, n: usize| w.ui().win_control(frames[n]).unwrap().offset.x;
    let (theirs, mine, offer) = (x(&mut w, 1), x(&mut w, 6), x(&mut w, 11));
    assert!(
        mine < offer - 0.3 && offer < theirs - 0.3,
        "{mine} {offer} {theirs}"
    );
    let y = |w: &mut Window, n: usize| w.ui().win_control(frames[n]).unwrap().offset.y;
    assert!(y(&mut w, 7) < y(&mut w, 6) - 0.05, "a row below the other");
}

/// PT140 again, in each state of the window: the lists, the quantity's
/// question, an offer on each side, and a card.
#[test]
fn no_two_controls_share_a_place() {
    let Some(data) = game_data() else { return };
    let Some(mut w) = Window::open(&data) else {
        return;
    };
    let none: [String; 0] = [];
    assert_eq!(w.at_one_place(), none, "the lists");
    let mine = w.all("IconFrame")[7];
    w.click(mine);
    w.frame();
    assert_eq!(w.at_one_place(), none, "the quantity");
    let accept = w.one("QuantAccept");
    w.click(accept);
    let theirs = PlayerTrade {
        action: 0x08,
        equip_arch_id: create_id(GOOD),
        equip_count: 4,
        equip_health: 1.0,
        equip_id: 7,
        ..PlayerTrade::default()
    };
    trade::change(w.ui(), |b| b.their_item(&theirs));
    w.frame();
    assert_eq!(w.at_one_place(), none, "the offers");
    let accept = w.one("AcceptTradeFrame");
    w.click(accept);
    w.frame();
    assert_eq!(w.at_one_place(), none, "accepted");
    let question = w.all("InfoCard")[0];
    w.click(question);
    w.frame();
    assert_eq!(w.at_one_place(), none, "the card");
}
