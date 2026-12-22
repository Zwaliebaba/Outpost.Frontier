//! The trade between two players (`nn_trade.cpp`, `trade_equip_list.cpp`,
//! the factory class "NN_Trade"): what the player carries on one side, what
//! the other player offers on the other, and the player's offer between
//! them. A row pressed asks for a quantity; "accept trade" waits for the
//! other player's.
//!
//! The window opens when the server begins the trade
//! (`SendCommonPlayerTradeInitiateTrade`) and closes when it ends it. Its
//! state and rules are the [`book`]'s; the client reads the two ships for
//! it each frame ([`refresh`]) and sends what it leaves.

pub mod book;

use neuron_client::text::rdl::{RdlNode, RenderDisplayList, load_ids};
use neuron_client::ui::children::{
    ButtonInit, StaticInit, TextInit, create_button_control, create_static_control,
    create_text_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::button::ButtonWidget;
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::controls::scroll_control::{PartId, ScrollControlWidget};
use neuron_client::ui::factory::Factory;
use neuron_client::ui::immediate::{capability, primitive, render_state};
use neuron_client::ui::message::{KeyMods, MouseButton};
use neuron_client::ui::tree::{
    ACTIVE, DrawHost, MeshPass, NodeId, Payload, Property, Ui, VISIBLE, Widget,
};
use neuron_core::math::{Matrix, Vector};

use super::cargo_bar::CargoBar;
use super::ship_view::{ShipViewControl, ShipViewInit, create_ship_view_control};
use book::{Key, Mode, ROWS, Side, TradeBook, grouped};

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_Trade";
const CLASS_NAME: &str = "NN_Trade";

macro_rules! mesh {
    ($name:literal) => {
        concat!("interface\\multiplayer\\trade\\", $name).as_bytes()
    };
}

const BACKGROUND: &[u8] = mesh!("TRADE_background.cmp");
const TITLE_BOX: &[u8] = mesh!("TRADE_tradetitlebox.3db");
const TITLE_ARROW: &[u8] = mesh!("TRADE_transactiondirection.3db");
const CARGO_FULL: &[u8] = mesh!("TRADE_cargofull.3db");
const CARGO_EMPTY: &[u8] = mesh!("TRADE_cargoempty.3db");
const QUANTITY_BOX: &[u8] = mesh!("TRADE_quantitybox.3db");
const EXECUTE: &[u8] = mesh!("TRADE_executetransaction.3db");
const CLOSE: &[u8] = mesh!("TRADE_closeinterfacex.3db");
const QUANTITY_BAR: &[u8] = mesh!("TRADE_quantityscrollbar.3db");
const RIGHT_ARROW: &[u8] = mesh!("TRADE_rightarrow.3db");
const LEFT_ARROW: &[u8] = mesh!("TRADE_leftarrow.3db");
const QUANTITY_HANDLE: &[u8] = mesh!("TRADE_quantityscrollhandle.3db");
const ACCEPT_TRADE: &[u8] = mesh!("TRADE_accepttradebox.3db");
const INFO_FRAME: &[u8] = mesh!("TRADE_infoframe.3db");
const ITEM_VIEW: &[u8] = mesh!("TRADE_item_view.3db");
const ITEM_INFO: &[u8] = mesh!("TRADE_plyr_item_info.3db");
const QUESTION: &[u8] = mesh!("TRADE_question.3db");
const DOWN_ARROW: &[u8] = mesh!("TRADE_down_arrow.3db");
const UP_ARROW: &[u8] = mesh!("TRADE_up_arrow.3db");
const SCROLL_HANDLE: &[u8] = mesh!("TRADE_scrollhandle.3db");
const INVENTORY_BAR: &[u8] = mesh!("TRADE_inventoryscrollbar.3db");
const CREDITS_ICON: &[u8] = b"equipment\\models\\commodities\\nn_icons\\COMMOD_credits.3db";

/// `G_NnTradeOffsetY`.
const OFFSET_Y: f32 = -0.257;
/// Where the client opens the window (`SendCommonPlayerTradeInitiateTrade`).
const PLACE: [f32; 3] = [0.0, 0.35, -1.4];

const RED: [u8; 4] = [0xFF, 0, 0, 0xC0];
const GREEN: [u8; 4] = [0, 0xFF, 0, 0xC0];

/// The texts: accepted, not accepted, the credits, and which way a quantity
/// goes.
const IDS_ACCEPTED: i32 = 0x759;
const IDS_NOT_ACCEPTED: i32 = 0x75A;
const IDS_CREDITS: i32 = 0x476;
const IDS_ADD: i32 = 0x757;
const IDS_KEEP: i32 = 0x758;
/// The info text's style.
const CARD_STYLE: u16 = 0xD801;

/// The hardpoints of a list: its rows, its scroll bar and the bar's parts.
struct ListPlace {
    rows: &'static [u8],
    bar: &'static [u8],
    up: &'static [u8],
    down: &'static [u8],
    thumb_top: &'static [u8],
    thumb_bottom: &'static [u8],
    /// The rows have a "?" button.
    card: bool,
    /// The rows light up under the mouse.
    highlight: bool,
}

/// The lists in [`Side`]'s order.
const LISTS: [ListPlace; 3] = [
    ListPlace {
        rows: b"hp_target_inventory_list",
        bar: b"hp_target_scroll_bar",
        up: b"hp_target_scroll_up",
        down: b"hp_target_scroll_down",
        thumb_top: b"hp_target_thumb_top",
        thumb_bottom: b"hp_target_thumb_bottom",
        card: true,
        highlight: false,
    },
    ListPlace {
        rows: b"hp_center_inventory_list",
        bar: b"hp_center_scroll_bar",
        up: b"hp_center_scroll_up",
        down: b"hp_center_scroll_down",
        thumb_top: b"hp_center_thumb_top",
        thumb_bottom: b"hp_center_thumb_down",
        card: false,
        highlight: true,
    },
    ListPlace {
        rows: b"hp_player_inventory_list",
        bar: b"hp_player_scroll_bar",
        up: b"hp_player_scroll_up",
        down: b"hp_player_scroll_down",
        thumb_top: b"hp_player_scroll_thumb_top",
        thumb_bottom: b"hp_player_scroll_thumb_bottom",
        card: true,
        highlight: true,
    },
];
const SIDES: [Side; 3] = [Side::Theirs, Side::Offer, Side::Mine];

/// `CTradeEquipListLine`'s windows and the item it shows.
#[derive(Clone, Copy, Debug, Default)]
struct Line {
    question: Option<NodeId>,
    info: Option<NodeId>,
    icon_frame: Option<NodeId>,
    icon: Option<NodeId>,
    name: Option<NodeId>,
    count: Option<NodeId>,
    health: Option<NodeId>,
    item: Option<Key>,
}

/// An info card: the frame, the close button, the turning model, the item's
/// name and its text.
#[derive(Clone, Copy, Debug, Default)]
struct Card {
    frame: Option<NodeId>,
    close: Option<NodeId>,
    model: Option<NodeId>,
    title: Option<NodeId>,
    text: Option<NodeId>,
}

/// The window's children.
#[derive(Clone, Debug, Default)]
struct Children {
    title_frame: Option<NodeId>,
    title_arrow: Option<NodeId>,
    title: Option<NodeId>,
    my_name: Option<NodeId>,
    their_name: Option<NodeId>,
    my_accepted: Option<NodeId>,
    their_accepted: Option<NodeId>,
    my_hold: Option<NodeId>,
    their_hold: Option<NodeId>,
    quantity_line: Line,
    quantity_title: Option<NodeId>,
    quantity_frame: Option<NodeId>,
    quantity_text: Option<NodeId>,
    quantity_accept: Option<NodeId>,
    quantity_cancel: Option<NodeId>,
    quantity_bar: Option<NodeId>,
    accept: Option<NodeId>,
    accept_text: Option<NodeId>,
    /// The other player's and the player's.
    cards: [Card; 2],
    close: Option<NodeId>,
    rows: [Vec<Line>; 3],
    bars: [Option<NodeId>; 3],
}

/// `NnTrade`.
#[derive(Default)]
pub struct NnTrade {
    pub control: WinControl,
    pub book: Option<TradeBook>,
    children: Children,
    /// The caret of the quantity: the time since it changed and whether it
    /// shows (`G_NnTradeCaretTimer`, `G_bNnTradeCaretShown`).
    caret: (f32, bool),
    /// The window's children asked for something to be shown again.
    stale: bool,
    /// The HUD's panels that were open when the window opened.
    collapsed: Vec<&'static [u8]>,
}

fn v(x: f32, y: f32) -> Vector {
    Vector::new(x, y, 0.0)
}

fn add(a: Vector, b: Vector) -> Vector {
    Vector::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn property(ui: &mut Ui, id: Option<NodeId>, property: Property<'_>) {
    if let Some(id) = id {
        ui.property(id, property);
    }
}

/// `SetProperty(1, ..)`.
fn hide(ui: &mut Ui, id: Option<NodeId>, hidden: bool) {
    property(ui, id, Property::Hidden(hidden));
}

fn text(ui: &mut Ui, id: Option<NodeId>, text: &str) {
    let text: Vec<u16> = text.encode_utf16().collect();
    property(ui, id, Property::SetText(Some(&text)));
}

/// `SetProperty(0x1e, ids)`.
fn text_ids(ui: &mut Ui, id: Option<NodeId>, ids: i32) {
    property(ui, id, Property::Other(0x1E, ids as usize, 0));
}

fn extents_from_mesh(ui: &mut Ui, id: Option<NodeId>) -> Vector {
    let control = id.and_then(|id| ui.win_control_mut(id));
    control.map_or(Vector::ZERO, |c| {
        let _ = c.half_extents_from_mesh();
        c.half_extents
    })
}

/// A scroll bar's part: its mesh, its hardpoint, its mouse size and whether
/// the mesh is only for the mouse.
type Part<'a> = (PartId, &'a [u8], &'a [u8], Vector, bool);

/// Makes the window's children, whose names the reference numbers.
struct Maker<'u> {
    ui: &'u mut Ui,
    window: NodeId,
    number: u32,
}

impl Maker<'_> {
    /// `FormatTradeWidgetName`.
    fn name(&mut self, base: &str) -> Vec<u8> {
        let name = format!("{base}-{:06}", self.number);
        self.number += 1;
        name.into_bytes()
    }

    fn hardpoint(&self, name: &[u8]) -> Vector {
        let window = self.ui.win_control(self.window);
        window.map_or(Vector::ZERO, |w| w.hardpoint_transform(name).1.translation)
    }

    fn fixed(&mut self, name: &str, mesh: &[u8], init: &StaticInit<'_>) -> Option<NodeId> {
        let name = self.name(name);
        create_static_control(self.ui, self.window, &name, Some(mesh), init)
    }

    /// A button with one mesh, its hit box the mesh's.
    fn button(&mut self, name: &str, mesh: &[u8], init: ButtonInit<'_>) -> Option<NodeId> {
        let name = self.name(name);
        let init = ButtonInit {
            mesh2: Some(mesh),
            no_z_enable: true,
            ..init
        };
        let id = create_button_control(self.ui, self.window, &name, Some(mesh), &init);
        extents_from_mesh(self.ui, id);
        id
    }

    fn text(&mut self, name: &str, init: &TextInit<'_>) -> Option<NodeId> {
        let name = self.name(name);
        create_text_control(self.ui, self.window, &name, init)
    }

    /// `CTradeEquipListLine::Init`: a row at `at`.
    fn line(&mut self, at: Vector, card: bool) -> Line {
        let base = add(at, v(0.029, 0.0));
        let question = if card {
            let position = add(base, v(0.119, 0.021));
            let id = self.button(
                "InfoCard",
                QUESTION,
                ButtonInit {
                    position,
                    ..ButtonInit::default()
                },
            );
            if let Some(n) = id.and_then(|id| self.ui.node_mut(id)) {
                n.hit_priority = 1000;
            }
            hide(self.ui, id, true);
            id
        } else {
            None
        };
        let frame = |position| ButtonInit {
            position,
            no_mesh_render: 1,
            ..ButtonInit::default()
        };
        let info = self.button("InfoFrame", ITEM_INFO, frame(base));
        let at = add(base, v(-0.175, 0.0));
        let icon_frame = self.button("IconFrame", ITEM_VIEW, frame(at));
        if let Some(b) = icon_frame.and_then(|b| self.ui.widget_mut::<ButtonWidget>(b)) {
            b.button.glow = true;
        }
        let icon = self.fixed(
            "IconMesh",
            ITEM_VIEW,
            &StaticInit {
                offset: at,
                no_wire_render: true,
                render_to_window: true,
                no_clear_render: true,
                force_radius: 100,
                ..StaticInit::default()
            },
        );
        extents_from_mesh(self.ui, icon);
        let name = self.text(
            "ItemName",
            &TextInit {
                style: Some(b"ItemName"),
                position: add(base, v(-0.01, 0.0)),
                width: 0.23,
                height: 0.066,
                ..TextInit::default()
            },
        );
        let count = self.text(
            "ItemCount",
            &TextInit {
                style: Some(b"ItemName"),
                position: add(base, v(0.03, -0.01)),
                width: 0.19,
                height: 0.025,
                justification: 2,
                ..TextInit::default()
            },
        );
        let health = self.name("CargoBar");
        let health = self.ui.create_by_class(
            Some(&health),
            super::cargo_bar::CLASS.as_bytes(),
            Some(self.window),
            &mut Payload::None,
        );
        if let Some(bar) = health.and_then(|h| self.ui.widget_mut::<CargoBar>(h)) {
            bar.control.half_extents = v(0.0264, 0.0032);
            bar.control.offset = add(base, v(-0.176, -0.0272));
            bar.horizontal = true;
            bar.capacity = 100.0;
            bar.used = 100.0;
            bar.color = [0, 0xC8, 0, 0xFF];
        }
        // The border off.
        property(self.ui, health, Property::Other(0x19, 0x10000, 0));
        Line {
            question,
            info,
            icon_frame,
            icon,
            name,
            count,
            health,
            item: None,
        }
    }

    /// A `ScrollControl` over the window's hardpoints: the back, the button
    /// towards the end, the one towards the start and the thumb, each a
    /// mesh with its hardpoint and mouse size.
    fn scroll(
        &mut self,
        name: &str,
        parts: [Part<'_>; 3],
        thumb: (&[u8], &[u8], &[u8], Vector),
        range: (i32, i32, i32),
    ) -> Option<NodeId> {
        let name = self.name(name);
        let id = self.ui.create_by_class(
            Some(&name),
            b"ScrollControl",
            Some(self.window),
            &mut Payload::None,
        )?;
        self.ui.with_widget(id, (), |w, ui| {
            let Some(w) = w.as_any_mut().downcast_mut::<ScrollControlWidget>() else {
                return;
            };
            for (part, mesh, hardpoint, mouse, no_mesh) in parts {
                let hardpoint = Some(hardpoint);
                let at = Vector::ZERO;
                w.scroll
                    .init_part(ui, id, part, Some(mesh), at, hardpoint, mouse, no_mesh);
            }
            let (mesh, first, last, mouse) = thumb;
            w.scroll.init_thumb(
                ui,
                id,
                Some(mesh),
                Vector::ZERO,
                Vector::ZERO,
                Some(first),
                Some(last),
                mouse,
                false,
                range,
                false,
                false,
            );
        });
        Some(id)
    }

    /// `CTradeEquipList`'s rows and bar.
    fn list(&mut self, place: &ListPlace) -> (Vec<Line>, Option<NodeId>) {
        let mut at = self.hardpoint(place.rows);
        let mut rows = vec![self.line(at, place.card)];
        let info = rows[0].info.and_then(|i| self.ui.win_control(i));
        let height = info.map_or(0.0, |c| c.half_extents.y + c.half_extents.y);
        for _ in 1..ROWS {
            at.y -= height;
            rows.push(self.line(at, place.card));
        }
        let arrow = v(0.012, 0.009);
        let bar = self.scroll(
            "ScrollBar",
            [
                (PartId::Back, INVENTORY_BAR, place.bar, v(0.01, 0.14), true),
                (PartId::Next, DOWN_ARROW, place.down, arrow, false),
                (PartId::Prev, UP_ARROW, place.up, arrow, false),
            ],
            (
                SCROLL_HANDLE,
                place.thumb_top,
                place.thumb_bottom,
                v(0.01, 0.018),
            ),
            (0, 0, ROWS as i32),
        );
        (rows, bar)
    }

    /// An info card, hidden: `side` "PIC" or "TIC".
    fn card(&mut self, prefix: &str, points: [&[u8]; 4], at: [Vector; 5]) -> Card {
        let frame = self.fixed(
            &format!("{prefix}Frame"),
            INFO_FRAME,
            &StaticInit {
                offset: at[0],
                hardpoint: Some(points[0]),
                zclear: true,
                no_mesh_render: true,
                no_clear_render: true,
                ..StaticInit::default()
            },
        );
        let close = self.button(
            &format!("{prefix}Close"),
            CLOSE,
            ButtonInit {
                position: at[1],
                hardpoint: Some(points[1]),
                ..ButtonInit::default()
            },
        );
        let name = self.name(&format!("{prefix}Model"));
        let model = create_ship_view_control(
            self.ui,
            self.window,
            &name,
            &ShipViewInit {
                rot_speed: [0.0, 0.0, 30.0],
                offset: [at[2].x, at[2].y, at[2].z],
                ypr: [0.0, 270.0, 0.0],
                view_size: [0.13, -0.047, 0.0],
                ..ShipViewInit::default()
            },
        );
        let attach = self.hardpoint(points[2]);
        if let Some(m) = model.and_then(|m| self.ui.widget_mut::<ShipViewControl>(m)) {
            m.attach_pos = [attach.x, attach.y, attach.z];
        }
        let title = self.text(
            &format!("{prefix}Title"),
            &TextInit {
                style: Some(b"SubHeader"),
                position: at[3],
                hardpoint: Some(points[3]),
                width: 0.255,
                height: 0.01,
                ..TextInit::default()
            },
        );
        property(self.ui, title, Property::Other(0x22, 0, 1));
        for id in [frame, close, model, title] {
            hide(self.ui, id, true);
        }
        let name = self.name(&format!("{prefix}Info"));
        let text = self
            .ui
            .create_by_class(Some(&name), b"RichTextWin", frame, &mut Payload::None);
        if let Some(text) = text {
            self.ui.with_widget(text, (), |w, ui| {
                if let Some(w) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                    w.base.set_norm_size_in(ui, text, 0.23, 0.205);
                    w.base.set_attach_offset(ui, text, at[4]);
                }
            });
            set_shown(self.ui, text, false);
        }
        Card {
            frame,
            close,
            model,
            title,
            text,
        }
    }

    /// `NnTrade::Create`'s children, in its order.
    #[allow(clippy::too_many_lines)]
    fn children(&mut self) -> Children {
        let mut c = Children {
            title_frame: self.fixed(
                "TitleFrame",
                TITLE_BOX,
                &StaticInit {
                    hardpoint: Some(b"hp_title_frame"),
                    no_z_enable: true,
                    zclear: true,
                    no_mesh_render: true,
                    no_clear_render: true,
                    ..StaticInit::default()
                },
            ),
            ..Children::default()
        };
        hide(self.ui, c.title_frame, true);
        let solid = |hardpoint: &'static [u8]| StaticInit {
            hardpoint: Some(hardpoint),
            no_z_enable: true,
            zclear: true,
            no_wire_render: true,
            no_clear_render: true,
            ..StaticInit::default()
        };
        c.title_arrow = self.fixed("TitleArrow", TITLE_ARROW, &solid(b"hp_title_arrow"));
        let caption =
            |style: &'static [u8], point: &'static [u8], size: (f32, f32), ids| TextInit {
                style: Some(style),
                hardpoint: Some(point),
                width: size.0,
                height: size.1,
                ids,
                justification: 1,
                ..TextInit::default()
            };
        c.title = self.text(
            "TitleText",
            &caption(b"PageHeader", b"hp_title_text", (0.172, 0.051), 0x754),
        );
        let name = (0.415, 0.039);
        c.my_name = self.text(
            "PlayerName",
            &caption(b"TradePlayerName", b"hp_player_name", name, 0),
        );
        c.their_name = self.text(
            "TargetName",
            &caption(b"TradePlayerName", b"hp_target_name", name, 0),
        );
        let accepted = (0.415, 0.029);
        c.my_accepted = self.text(
            "PlayerAcceptedText",
            &caption(b"SubHeader", b"hp_player_accepted", accepted, 0),
        );
        c.their_accepted = self.text(
            "TargetAcceptedText",
            &caption(b"SubHeader", b"hp_target_accepted", accepted, 0),
        );
        c.my_hold = self.hold(
            "Player",
            solid(b"hp_player_cargo_capacity"),
            b"hp_player_cargo_text",
        );
        c.their_hold = self.hold(
            "Target",
            solid(b"hp_target_cargo_capacity"),
            b"hp_traget_cargo_text",
        );
        let row = add(
            self.hardpoint(LISTS[Side::Offer as usize].rows),
            v(0.015, -0.032),
        );
        c.quantity_line = self.line(row, false);
        c.quantity_title = self.text(
            "QuantTitTxt",
            &caption(b"ItemName", b"hp_quantity_title", (0.415, 0.051), 0),
        );
        c.quantity_frame = self.fixed(
            "QuantFrame",
            QUANTITY_BOX,
            &StaticInit {
                hardpoint: Some(b"hp_quantity_number_frame"),
                no_z_enable: true,
                zclear: true,
                no_mesh_render: true,
                no_clear_render: true,
                ..StaticInit::default()
            },
        );
        let size = extents_from_mesh(self.ui, c.quantity_frame);
        c.quantity_text = self.text(
            "QuantText",
            &TextInit {
                position: v(0.0, 0.01),
                ..caption(
                    b"ItemName",
                    b"hp_quantity_number_frame",
                    (size.x + size.x, size.y),
                    0,
                )
            },
        );
        let at = |hardpoint: &'static [u8], no_mesh_render| ButtonInit {
            hardpoint: Some(hardpoint),
            no_mesh_render,
            ..ButtonInit::default()
        };
        c.quantity_accept = self.button("QuantAccept", EXECUTE, at(b"hp_center_add_accept", 0));
        c.quantity_cancel = self.button("QuantReject", CLOSE, at(b"hp_center_add_cancel", 0));
        let none = Vector::ZERO;
        c.quantity_bar = self.scroll(
            "QuantScrollBar",
            [
                (
                    PartId::Back,
                    QUANTITY_BAR,
                    b"hp_center_quantity_bar",
                    none,
                    true,
                ),
                (
                    PartId::Next,
                    RIGHT_ARROW,
                    b"hp_center_quantity_right",
                    none,
                    false,
                ),
                (
                    PartId::Prev,
                    LEFT_ARROW,
                    b"hp_center_quantity_left",
                    none,
                    false,
                ),
            ],
            (
                QUANTITY_HANDLE,
                b"hp_center_quantity_thumb_left",
                b"hp_center_quantity_thumb_right",
                none,
            ),
            (0, 100, 1),
        );
        if let Some(w) = c
            .quantity_bar
            .and_then(|b| self.ui.widget_mut::<ScrollControlWidget>(b))
        {
            let extents = |mesh: &Option<Box<dyn neuron_client::ui::control::ControlMesh>>| {
                let b = mesh.as_ref().and_then(|m| m.aabb());
                b.map_or(Vector::ZERO, |b| Vector::new(b[0], b[2], 0.0))
            };
            for part in [&mut w.scroll.back, &mut w.scroll.next, &mut w.scroll.prev] {
                part.mouse_size = extents(&part.mesh);
            }
            w.scroll.thumb_mouse = extents(&w.scroll.thumb);
        }
        c.accept = self.button(
            "AcceptTradeFrame",
            ACCEPT_TRADE,
            at(b"hp_center_trade_accept", 1),
        );
        let size = extents_from_mesh(self.ui, c.accept);
        c.accept_text = self.text(
            "AcceptTradeText",
            &caption(
                b"ButtonText",
                b"hp_center_trade_accept",
                (size.x + size.x, size.y + size.y),
                0x756,
            ),
        );
        let mine = self.card(
            "PIC",
            [
                b"hp_player_infocard_center",
                b"hp_player_infocard_close",
                b"hp_player_infocard_model",
                b"hp_player_infocard_itemname",
            ],
            [
                v(0.002, -0.007),
                none,
                none,
                v(0.095, 0.0125),
                v(-0.124, 0.0325),
            ],
        );
        let theirs = self.card(
            "TIC",
            [
                b"hp_target_infocard_center",
                b"hp_target_infocard_close",
                b"hp_target_infocard_model",
                b"hp_target_infocard_itemname",
            ],
            [
                v(0.01, -0.007),
                v(0.01, 0.0),
                v(0.01, 0.0),
                v(0.105, 0.0125),
                v(-0.117, 0.0325),
            ],
        );
        c.cards = [theirs, mine];
        c.close = self.button("TradeClose", CLOSE, at(b"hp_tradecancel", 0));
        // The other player's list, the player's, then the offer.
        for side in [Side::Theirs, Side::Mine, Side::Offer] {
            let (rows, bar) = self.list(&LISTS[side as usize]);
            c.rows[side as usize] = rows;
            c.bars[side as usize] = bar;
        }
        c
    }

    /// A hold's bars and its caption: the full one hidden, which the draw
    /// shades and shows. Answers the full one.
    fn hold(&mut self, who: &str, bar: StaticInit<'_>, caption: &[u8]) -> Option<NodeId> {
        let name = format!("{who}CargoBarFull");
        let full = self.fixed(&name, CARGO_FULL, &bar);
        let size = extents_from_mesh(self.ui, full);
        property(self.ui, full, Property::Colours(RED, RED));
        self.text(
            &format!("{who}CargoText"),
            &TextInit {
                style: Some(b"SubHeader"),
                hardpoint: Some(caption),
                width: size.x + size.x,
                height: 0.051,
                ids: 0x755,
                justification: 1,
                ..TextInit::default()
            },
        );
        self.fixed(&name, CARGO_EMPTY, &bar);
        hide(self.ui, full, true);
        full
    }
}

fn set_shown(ui: &mut Ui, id: NodeId, shown: bool) {
    if let Some(n) = ui.node_mut(id) {
        if shown {
            n.flags |= ACTIVE | VISIBLE;
        } else {
            n.flags &= !(ACTIVE | VISIBLE);
        }
    }
}

impl Line {
    /// The windows `Hide` hides (the "?" button aside).
    fn windows(&self) -> [Option<NodeId>; 6] {
        [
            self.icon_frame,
            self.icon,
            self.info,
            self.health,
            self.name,
            self.count,
        ]
    }

    /// `Show`, or `Hide`; the "?" button is hidden either way.
    fn show(&self, ui: &mut Ui, shown: bool) {
        for window in self.windows() {
            hide(ui, window, !shown);
        }
        hide(ui, self.question, true);
    }

    fn button_bits(ui: &mut Ui, id: Option<NodeId>, f: impl FnOnce(&mut u8, &mut u8)) {
        if let Some(b) = id.and_then(|id| ui.widget_mut::<ButtonWidget>(id)) {
            f(&mut b.button.bits, &mut b.button.bits2);
        }
    }

    /// `SetHighlight`: whether the frames light up under the mouse.
    fn highlight(&self, ui: &mut Ui, on: bool) {
        for frame in [self.icon_frame, self.info] {
            Self::button_bits(ui, frame, |_, bits2| {
                *bits2 = (*bits2 & !0x0C) | if on { 0x0C } else { 0 };
            });
        }
    }

    /// The row's draw layer: 2 for a marked item, 1 under the mouse.
    fn lift(&self, ui: &mut Ui) {
        let mut bits = 0;
        Self::button_bits(ui, self.icon_frame, |b, _| bits = *b);
        let layer = if bits & 0x40 != 0 {
            2
        } else {
            u32::from(bits & 1)
        };
        let windows = [
            self.icon_frame,
            self.icon,
            self.info,
            self.health,
            self.count,
            self.question,
        ];
        for window in windows {
            if let Some(n) = window.and_then(|w| ui.node_mut(w)) {
                n.draw_layer = layer;
            }
        }
    }

    /// `SetItem`.
    fn set_item(&mut self, ui: &mut Ui, book: &TradeBook, side: Side, item: Key) {
        let Some(entry) = book.list(side).get(item).copied() else {
            return;
        };
        self.show(ui, true);
        for window in [self.icon_frame, self.icon] {
            property(ui, window, Property::Inactive(false));
        }
        let health = if item.0 == 0 {
            property(ui, self.icon, Property::Mesh(CREDITS_ICON, b""));
            text_ids(ui, self.name, IDS_CREDITS);
            0.0
        } else {
            let look = Look::of(book, item.0, false);
            if !look.mesh.is_empty() {
                let mesh = Property::Mesh(&look.mesh, &look.material);
                property(ui, self.icon, mesh);
            }
            text_ids(ui, self.name, look.name);
            let whole = neuron_core::num::trunc_to_i32(f64::from(entry.health) * 100.0);
            whole as f32
        };
        if let Some(bar) = self.health.and_then(|h| ui.widget_mut::<CargoBar>(h)) {
            bar.used = health;
        }
        text(ui, self.count, &entry.count.to_string());
        self.item = Some(item);
        let marked = book.marked(side, item);
        for frame in [self.icon_frame, self.info] {
            Self::button_bits(ui, frame, |bits, _| {
                *bits = (*bits & !0x40) | if marked { 0x40 } else { 0 };
            });
        }
        self.lift(ui);
    }

    /// `Refresh`'s rows past the list's end.
    fn clear(&mut self, ui: &mut Ui) {
        property(ui, self.icon, Property::Mesh(ITEM_VIEW, b""));
        text_ids(ui, self.name, 0);
        text_ids(ui, self.count, 0);
        self.item = None;
        self.show(ui, false);
    }
}

/// `GetTradeItemVisuals`: an item's icon (or its shop model), its material
/// file and its texts.
struct Look {
    mesh: Vec<u8>,
    material: Vec<u8>,
    name: i32,
    info: i32,
}

impl Look {
    fn of(book: &TradeBook, arch: u32, shop_model: bool) -> Self {
        let data = book.data();
        let string = |s| data.strings.get(s).to_vec();
        let equipment = data.archetypes.equipment.get(&arch);
        let first_material = || {
            let files = equipment.and_then(|e| e.root.material_paths.first());
            files.map(|&(f, _)| string(f)).unwrap_or_default()
        };
        let Some(good) = data.goods.find_by_archetype(arch) else {
            return Self {
                mesh: equipment
                    .map(|e| string(e.root.da_archetype))
                    .unwrap_or_default(),
                material: first_material(),
                name: equipment.map_or(0, |e| e.root.ids_name),
                info: equipment.map_or(0, |e| e.root.ids_info),
            };
        };
        let icon = string(good.item_icon);
        let (mesh, material) = if !icon.is_empty() && !shop_model {
            (icon, Vec::new())
        } else {
            let library = string(good.material_library);
            let material = if library.is_empty() {
                first_material()
            } else {
                library
            };
            (string(good.shop_archetype), material)
        };
        Self {
            mesh,
            material,
            name: good.ids_name,
            info: good.ids_info,
        }
    }
}

impl NnTrade {
    /// The window shows its book again: `Refresh(-1)` of the lists,
    /// `SetMode`'s windows, the quantity, the accepted texts and the cards'
    /// buttons.
    fn show(&mut self, ui: &mut Ui) {
        self.stale = false;
        let Some(book) = self.book.take() else {
            return;
        };
        let asked = book.mode == Mode::Quantity;
        let c = &mut self.children;
        for (id, ids) in [
            (c.their_accepted, book.accepted.0),
            (c.my_accepted, book.accepted.1),
        ] {
            text_ids(ui, id, if ids { IDS_ACCEPTED } else { IDS_NOT_ACCEPTED });
            set_text_colour(ui, id, if ids { GREEN } else { RED });
        }
        for id in [
            c.quantity_title,
            c.quantity_frame,
            c.quantity_text,
            c.quantity_accept,
            c.quantity_cancel,
        ] {
            hide(ui, id, !asked);
        }
        let single = |(side, item)| {
            side == Side::Mine && book.list(side).get(item).is_some_and(|i| i.count == 1)
        };
        let no_bar = !asked || book.picked.is_some_and(single);
        hide(ui, c.quantity_bar, no_bar);
        for id in [c.accept, c.accept_text] {
            hide(ui, id, asked);
        }
        if let (true, Some((side, item))) = (asked, book.picked) {
            c.quantity_line.set_item(ui, &book, side, item);
            // Its windows are the row's own; the quantity's has no list.
            let ids = if side == Side::Mine {
                IDS_ADD
            } else {
                IDS_KEEP
            };
            text_ids(ui, c.quantity_title, ids);
            if let Some(w) = c
                .quantity_bar
                .and_then(|b| ui.widget_mut::<ScrollControlWidget>(b))
            {
                (w.scroll.min_range, w.scroll.max_range) = book.range;
            }
            property(ui, c.quantity_bar, Property::ScrollValue(book.quantity));
        } else {
            c.quantity_line.show(ui, false);
        }
        self.book = Some(book);
        self.show_quantity(ui);
        for side in SIDES {
            self.show_list(ui, side);
        }
    }

    /// `SetQuantity`'s text, without the caret.
    fn show_quantity(&mut self, ui: &mut Ui) {
        if let Some(book) = &self.book {
            text(ui, self.children.quantity_text, &grouped(book.quantity));
        }
    }

    /// `CTradeEquipList::Refresh(-1)` and the bar's range.
    fn show_list(&mut self, ui: &mut Ui, side: Side) {
        let Some(book) = self.book.as_mut() else {
            return;
        };
        let at = side as usize;
        let hidden = side == Side::Offer && book.mode == Mode::Quantity;
        let range = book.list(side).scroll_range();
        let top = book.list(side).top.min(range);
        book.list_mut(side).top = top;
        let bar = self.children.bars[at];
        if let Some(w) = bar.and_then(|b| ui.widget_mut::<ScrollControlWidget>(b))
            && w.scroll.max_range != range
        {
            // Without the bar's own notice of its value, which the list has.
            w.scroll.max_range = range;
            property(ui, bar, Property::ScrollValue(top));
        }
        hide(ui, bar, hidden);
        let first = usize::try_from(top).unwrap_or(0);
        let items: Vec<Key> = book
            .list(side)
            .items
            .iter()
            .skip(first)
            .map(|i| (i.arch_id, i.id))
            .collect();
        let select = book.list(side).select_mode;
        for (n, line) in self.children.rows[at].iter_mut().enumerate() {
            let Some(&item) = items.get(n) else {
                line.clear(ui);
                continue;
            };
            line.set_item(ui, book, side, item);
            if select {
                // Beside the info card: the frame, the icon and the bar only,
                // the credits' dead.
                line.show(ui, false);
                for window in [line.icon_frame, line.icon, line.health] {
                    hide(ui, window, false);
                }
                if item.0 == 0 {
                    for window in [line.icon_frame, line.icon] {
                        property(ui, window, Property::Inactive(true));
                    }
                }
            }
            line.highlight(ui, select || LISTS[at].highlight);
            if hidden {
                line.show(ui, false);
            }
        }
    }

    /// `ShowInfoCard`: a list's card opened on the item it is to show, or
    /// closed.
    fn show_card(&mut self, ui: &mut Ui, side: Side) {
        let Some(book) = self.book.as_ref() else {
            return;
        };
        let card = match side {
            Side::Theirs => self.children.cards[0],
            Side::Mine => self.children.cards[1],
            Side::Offer => return,
        };
        let item = book.list(side).card;
        for id in [card.frame, card.close, card.model, card.title] {
            hide(ui, id, item.is_none());
        }
        let look = item.map(|item| Look::of(book, item.0, true));
        let mut nodes = RenderDisplayList::new();
        if let Some(look) = &look {
            if let Some(model) = card.model.filter(|_| !look.mesh.is_empty()) {
                let materials: Vec<Vec<u8>> = (!look.material.is_empty())
                    .then(|| look.material.clone())
                    .into_iter()
                    .collect();
                ui.with_widget(model, (), |w, ui| {
                    if let Some(m) = w.as_any_mut().downcast_mut::<ShipViewControl>() {
                        m.load_mesh(ui, &look.mesh, &materials, false, None);
                    }
                });
            }
            text_ids(ui, card.title, look.name);
            nodes.push(RdlNode::Style(CARD_STYLE));
            if let Some(catalogs) = ui.catalogs.clone() {
                load_ids(&mut nodes, &catalogs, look.info.cast_unsigned());
            }
        }
        let Some(text) = card.text else { return };
        ui.with_widget(text, (), |w, ui| {
            if let Some(w) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                if look.is_some() {
                    w.clear_content();
                    w.append_content(&nodes);
                }
                w.base.show_scroll_bar_v(ui, text, look.is_some());
            }
        });
        set_shown(ui, text, look.is_some());
    }

    /// A list's card closed: the item's mark goes with it.
    fn close_card(&mut self, ui: &mut Ui, side: Side) {
        if let Some(book) = self.book.as_mut() {
            let list = book.list_mut(side);
            list.card = None;
            list.select_mode = false;
        }
        self.show_card(ui, side);
        self.show(ui);
    }

    /// The row a button belongs to.
    fn row_of(&self, id: NodeId) -> Option<(Side, Line)> {
        let id = Some(id);
        SIDES.into_iter().find_map(|side| {
            let rows = &self.children.rows[side as usize];
            let row = rows
                .iter()
                .find(|r| r.icon_frame == id || r.info == id || r.question == id);
            row.map(|r| (side, *r))
        })
    }

    /// A row pressed: its item's quantity asked, or, by the "?" button or
    /// while the list's card is open, its item on the card.
    fn row_pressed(&mut self, ui: &mut Ui, side: Side, line: Line, question: bool) {
        let (Some(item), Some(book)) = (line.item, self.book.as_mut()) else {
            return;
        };
        if question || book.list(side).select_mode {
            let list = book.list_mut(side);
            list.card = Some(item);
            list.select_mode = true;
            self.show_card(ui, side);
        } else if side == Side::Theirs || !book.pick(side, item) {
            return;
        }
        self.show(ui);
    }

    /// The mouse over a row's button, or off it (0x2C, 0x2D): both frames
    /// look alike and the row is lifted.
    fn hovered(&mut self, ui: &mut Ui, from: NodeId, over: bool) {
        let Some((_, line)) = self.row_of(from) else {
            return;
        };
        if line.question == Some(from) {
            return;
        }
        let mut lit = 0;
        Line::button_bits(ui, Some(from), |bits, _| lit = *bits & 4);
        for frame in [line.icon_frame, line.info] {
            Line::button_bits(ui, frame, |bits, _| {
                *bits = (*bits & !5) | lit | u8::from(over);
            });
        }
        line.lift(ui);
    }

    /// A click (0x26).
    fn clicked(&mut self, ui: &mut Ui, from: NodeId) {
        let id = Some(from);
        let c = &self.children;
        if id == c.close {
            property(ui, id, Property::Inactive(true));
            if let Some(book) = self.book.as_mut() {
                book.outbox.push(book::terminate());
            }
        } else if id == c.cards[0].close {
            self.close_card(ui, Side::Theirs);
        } else if id == c.cards[1].close {
            self.close_card(ui, Side::Mine);
        } else if id == c.quantity_accept || id == c.quantity_cancel {
            let accept = id == c.quantity_accept;
            if let Some(book) = self.book.as_mut() {
                if accept {
                    book.accept_quantity();
                } else {
                    book.close_quantity();
                }
            }
            self.show(ui);
        } else if id == c.accept {
            if let Some(book) = self.book.as_mut() {
                book.accept();
            }
            self.show(ui);
        } else if let Some((side, line)) = self.row_of(from) {
            self.row_pressed(ui, side, line, line.question == id);
        }
    }

    /// `BlinkQuantityCaret`: a '|' after the quantity, every other half
    /// second.
    fn blink(&mut self, ui: &mut Ui) {
        let timer = ui.frame_time + f64::from(self.caret.0);
        self.caret.0 = timer as f32;
        if timer > 0.5 {
            self.caret = (0.0, !self.caret.1);
        }
        let Some(book) = self.book.as_ref() else {
            return;
        };
        let mut number = grouped(book.quantity);
        if self.caret.1 {
            number.push('|');
        }
        text(ui, self.children.quantity_text, &number);
    }

    /// `DrawCargoFill`: a hold's bar, dark right of the used share.
    fn draw_hold(ui: &Ui, host: &mut dyn DrawHost, bar: Option<NodeId>, share: f64) {
        let Some(control) = bar.and_then(|b| ui.win_control(b)) else {
            return;
        };
        let Some(mesh) = control.mesh.as_ref() else {
            return;
        };
        let (half_x, half_y) = (control.half_extents.x, control.half_extents.y);
        let used = f64::from(half_x) * share;
        let x = (used + used - f64::from(half_x)) as f32;
        if let Some(imm) = host.immediate() {
            imm.set_render_state(render_state::ZENABLE, 1);
            imm.set_render_state(render_state::ZFUNC, 8);
            imm.set_render_state(render_state::ZWRITEENABLE, 1);
            imm.bind_modelview(&mesh.transform());
            imm.disable(capability::TEXTURE_2D);
            imm.enable(capability::BLEND);
            imm.set_blend_func(2, 4);
            imm.color4ubv([0, 0, 0, 0x0A]);
            imm.begin(primitive::QUADS);
            imm.vertex(half_x, half_y, 0.0);
            imm.vertex(half_x, -half_y, 0.0);
            imm.vertex(x, -half_y, 0.0);
            imm.vertex(x, half_y, 0.0);
            imm.end();
            imm.set_render_state(render_state::ZFUNC, 4);
        }
        host.submit_mesh(mesh.as_ref(), MeshPass::Render { flags: 0 });
        if let Some(imm) = host.immediate() {
            imm.disable(capability::BLEND);
        }
    }
}

/// `TextColour`, the bytes R, G, B, A.
fn set_text_colour(ui: &mut Ui, id: Option<NodeId>, rgba: [u8; 4]) {
    use neuron_client::ui::controls::text_control::TextControlWidget;
    if let Some(t) = id.and_then(|id| ui.widget_mut::<TextControlWidget>(id)) {
        t.text.text_colour = u32::from_le_bytes(rgba);
    }
}

impl Widget for NnTrade {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn win_control(&self) -> Option<&WinControl> {
        Some(&self.control)
    }
    fn win_control_mut(&mut self) -> Option<&mut WinControl> {
        Some(&mut self.control)
    }
    fn hit_test(&mut self, ui: &mut Ui, id: NodeId, ray: Vector) -> bool {
        base::hit_test(ui, id, &self.control, ray)
    }
    fn set_position(&mut self, ui: &mut Ui, id: NodeId, position: Vector) {
        base::set_position(ui, id, &mut self.control, position);
    }
    fn set_orientation(&mut self, ui: &mut Ui, id: NodeId, orientation: Matrix) {
        base::set_orientation(ui, id, &mut self.control, orientation);
    }
    /// `NnTrade::Create`: the background and the children, which
    /// [`open`] fills.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        if !ui.base_create(id, parent) {
            return false;
        }
        self.control.offset = v(0.0, OFFSET_Y);
        self.control.flat_hardpoints = true;
        base::set_mesh(ui, id, &mut self.control, BACKGROUND, b"");
        let _ = self.control.half_extents_from_mesh();
        let mut children = Children::default();
        ui.lend(id, self, |ui| {
            let mut maker = Maker {
                ui,
                window: id,
                number: 0,
            };
            children = maker.children();
        });
        self.children = children;
        self.caret = (0.0, true);
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = 1;
        }
        true
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
    }
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if self.stale {
            self.show(ui);
        }
        ui.base_update(id);
    }
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        host.flush_before_overlay();
        self.blink(ui);
        base::draw(ui, id, &self.control, host);
        if let Some(book) = &self.book {
            let (mine, theirs) = book.hold_shares();
            Self::draw_hold(ui, host, self.children.my_hold, mine);
            Self::draw_hold(ui, host, self.children.their_hold, theirs);
        }
    }
    fn key_event(&mut self, ui: &mut Ui, _id: NodeId, key: u32, mods: &mut KeyMods) -> bool {
        let Some(book) = self.book.as_mut() else {
            return false;
        };
        if mods.0 & (KeyMods::UP | KeyMods::DOWN) == 0 {
            return false;
        }
        let taken = book.key(key, mods.0 & KeyMods::UP != 0);
        if taken {
            let quantity = book.quantity;
            property(
                ui,
                self.children.quantity_bar,
                Property::ScrollValue(quantity),
            );
            self.show_quantity(ui);
        }
        taken
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `SetProperty`: a hover, a click or a bar's value; everything else
    /// answers 0 without `WinControl`.
    fn property(&mut self, ui: &mut Ui, _id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::FromChild {
                msg: msg @ (0x2C | 0x2D),
                from,
                ..
            } => self.hovered(ui, from, msg == 0x2C),
            Property::FromChild {
                msg: 0x26, from, ..
            } => self.clicked(ui, from),
            Property::ScrollChanged(from, value) => {
                if Some(from) == self.children.quantity_bar {
                    if let Some(book) = self.book.as_mut() {
                        book.set_quantity(value);
                    }
                    self.show_quantity(ui);
                } else if let Some(side) = SIDES
                    .into_iter()
                    .find(|&s| self.children.bars[s as usize] == Some(from))
                    && let Some(book) = self.book.as_mut()
                    && book.list(side).top != value
                {
                    book.list_mut(side).top = value;
                    self.show_list(ui, side);
                }
            }
            _ => {}
        }
        0
    }
}

/// `WINFACTORY<NN_Trade>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnTrade::default()));
}

/// `G_NnTrade`.
#[must_use]
pub fn find(ui: &Ui) -> Option<NodeId> {
    ui.find_by_name(CLASS)
}

/// The HUD's status or target panel opened or collapsed (`Slot12`) when it
/// is not `expanded` yet; whether it moved.
fn expand_panel(ui: &mut Ui, name: &[u8], expanded: bool) -> bool {
    use crate::hud::{status, target};
    let Some(id) = ui.find_by_name(name) else {
        return false;
    };
    ui.with_widget(id, false, |w, ui| {
        let any = w.as_any_mut();
        if let Some(s) = any.downcast_mut::<status::HudStatus>() {
            let moves = s.state.expanded != expanded;
            if moves {
                s.state.slot12(ui);
            }
            return moves;
        }
        any.downcast_mut::<target::HudTarget>().is_some_and(|t| {
            let moves = t.expanded != expanded;
            if moves {
                t.slot12(ui);
            }
            moves
        })
    })
}

/// `SendCommonPlayerTradeInitiateTrade`'s window: made at its place over
/// `book` with the two pilots' names, the HUD's status and target panels
/// collapsed and the chat's window beside it.
pub fn open(ui: &mut Ui, book: TradeBook, names: (&[u16], &[u16])) -> Option<NodeId> {
    if let Some(open) = find(ui) {
        close(ui, open);
    }
    let id = ui.create_by_class(Some(CLASS), CLASS, None, &mut Payload::None)?;
    let [x, y, z] = PLACE;
    ui.set_position(id, Vector::new(x, y, z));
    set_shown(ui, id, true);
    let mut collapsed = Vec::new();
    for name in [crate::hud::status::NAME, crate::hud::target::NAME] {
        if expand_panel(ui, name, false) {
            collapsed.push(name);
        }
    }
    ui.with_widget(id, (), |w, ui| {
        if let Some(w) = w.as_any_mut().downcast_mut::<NnTrade>() {
            w.collapsed = collapsed;
            w.book = Some(book);
            property(ui, w.children.my_name, Property::SetText(Some(names.0)));
            property(ui, w.children.their_name, Property::SetText(Some(names.1)));
            w.show(ui);
        }
    });
    crate::chat::window::place_for_trade(ui, true);
    Some(id)
}

/// The window's 0xEF02: the panels and the chat's window back, the window
/// gone.
pub fn close(ui: &mut Ui, id: NodeId) {
    let collapsed = ui
        .widget_mut::<NnTrade>(id)
        .map(|w| std::mem::take(&mut w.collapsed));
    for name in collapsed.unwrap_or_default() {
        expand_panel(ui, name, true);
    }
    crate::chat::window::place_for_trade(ui, false);
    ui.delete_tree(id);
}

/// `f` on the open trade, which is shown again at its next update.
pub fn change(ui: &mut Ui, f: impl FnOnce(&mut TradeBook)) {
    if let Some(w) = find(ui).and_then(|id| ui.widget_mut::<NnTrade>(id))
        && let Some(book) = w.book.as_mut()
    {
        f(book);
        w.stale = true;
    }
}

/// The other player took an item back; the card that showed it closes.
pub fn their_item_back(ui: &mut Ui, item: &game_sim::protocol::common::PlayerTrade) {
    let Some(id) = find(ui) else { return };
    ui.with_widget(id, (), |w, ui| {
        if let Some(w) = w.as_any_mut().downcast_mut::<NnTrade>()
            && w.book.as_mut().is_some_and(|b| b.their_item_back(item))
        {
            w.show_card(ui, Side::Theirs);
        }
    });
    change(ui, |_| {});
}

/// The open trade's book, for the client to read the ships and send what it
/// leaves.
pub fn book(ui: &mut Ui) -> Option<&mut TradeBook> {
    let id = find(ui)?;
    ui.widget_mut::<NnTrade>(id)?.book.as_mut()
}
