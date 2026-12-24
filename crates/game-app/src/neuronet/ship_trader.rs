//! The ship dealer of a base (`nn_ship_trader.cpp`, the factory class
//! "NN_ShipTrader"): at most three ships the base's market sells (market
//! category 3, the ship packages), each with its icon, name, class and
//! price, and the player's current ship; picking one shows it in the 3D
//! view with its three info panes.
//!
//! The navigation bar's dealer tab makes it (`WinFactoryCreate` with no
//! parent, [`open`]); `Create` needs the market's ships, so the window is
//! made with its [`ShipTraderInput`] already set. [`market_ship_rows`]
//! reads the ships of the client's market (`base::market`:
//! `ClientMarketCollectCategory`, `ClientMarketGetPrice`).
//!
//! The port so far: `Create`, `RefreshRows`, `Update`, `Draw`'s state (the
//! row layers and the two frame columns), `SetProperty`'s row clicks and
//! hover, `SelectRow` without the ship in the view, the single player's
//! rank refresh request, the cancel handler and the closes through the
//! navigation bar (`OnEvent`, `KeyEvent`, the cancel button, property
//! 0x4e), and the buy button and the double click, which close the window
//! and ask the client to open the ship dealer with the row's market order
//! (`NavBarOpenDealer`, [`crate::base::nav_services::open_ship_dealer`]).
//! The 3D view's ship is [`super::ship_view`]'s.

use neuron_client::text::rdl::{RdlNode, RenderDisplayList, load_ids};
use neuron_client::ui::children::{
    ButtonInit, StaticInit, TextInit, WireButtonInit, create_button_control, create_rich_text_win,
    create_static_control, create_text_control, create_wire_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::rich_text_win::RichTextWin;
use neuron_client::ui::controls::text_control::TextControlWidget;
use neuron_client::ui::controls::wire::join_column;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::{KeyMods, MouseButton};
use neuron_client::ui::tree::{DrawHost, NodeId, PICKABLE, Payload, Property, Ui, Widget};
use neuron_core::math::{Matrix, Vector};
use neuron_core::num::trunc_to_i32;

use game_sim::data::config::GameData;
use game_sim::data::goods::GoodCategory;

use crate::base::market::{self as client_market, ClientMarket};

use super::arrival_text::{char_upper, format_strings, ids_text};
use super::repair::format_grouped_number;
use super::ship_view::{self, ShipViewControl, ShipViewInit};

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_ShipTrader";
const CLASS_NAME: &str = "NN_ShipTrader";

/// The rows.
pub const ROWS: usize = 3;

const BACKGROUND_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\INV_biginforcard.cmp";
const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\X.3db";
const WELCOME_LINE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\partitionline.3db";
const SELECT_SOUND: &[u8] = b"ui_select_item";
/// The current ship's frames' sound (the reference's spelling).
const ITEM_SELECT_SOUND: &[u8] = b"ui_item_select";

/// `G_ShipTraderClassIds`: the class captions of `ShipClass` 0..3.
pub const CLASS_IDS: [i32; 4] = [0x39b, 0x39c, 0x39d, 0x39e];
/// The credits line's prefix ("CREDITS $").
const IDS_CREDITS: i32 = 0x476;
/// The title's format, the dealer's word and the welcome text.
const IDS_TITLE_FORMAT: u32 = 0x477;
const IDS_DEALER: u32 = 0x48d;
const IDS_WELCOME_HELP: u32 = 0x485;
/// "Not enough", the rank and the reputation lines.
const IDS_TOO_EXPENSIVE: u32 = 0x49a;
const IDS_RANK_TOO_LOW: u32 = 0x61b;
const IDS_REPUTATION: u32 = 0x61c;
/// The style of the info panes' text.
const INFO_STYLE: u16 = 0x9ca4;
/// `G_NnTextScratchCapacity`.
const SCRATCH_CHARS: usize = 0x1000;

/// One ship the market sells (`FClientMarketGood` with what `Create`
/// reads of its package, hull and ship).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShipRow {
    /// The market entry's good.
    pub good_id: u32,
    /// Whether the good is known (`GoodList::find_by_id`).
    pub package: bool,
    /// `Archetype::Ship::IdsName`, 0 without a package.
    pub ids_name: i32,
    /// `ShipClass`, 0..3 (anything else 0).
    pub ship_class: i32,
    /// The hull's market price plus the package's addons.
    pub price: i32,
    /// The ship good's `ItemIcon`, when there is a ship good.
    pub icon: Option<Vec<u8>>,
    /// `ClientMarketGetMinLevel`, `ClientMarketGetMinRep`.
    pub min_level: f32,
    pub min_rep: f32,
    /// `IdsInfo1..3`: the three info panes.
    pub info_ids: [i32; 3],
    /// The hull's ship archetype (`HullGoodId`'s `ShipArchId`), 0 without
    /// one.
    pub ship_arch_id: u32,
    /// The package's addons (`AddonLow`) as the view's items: each one's
    /// archetype and hardpoint.
    pub addons: Vec<(u32, Option<Vec<u8>>)>,
}

/// The player's current ship.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurrentShip {
    pub ids_name: i32,
    /// `ShipClass`, 0..3 (anything else 0).
    pub ship_class: i32,
    /// The ship good's `ItemIcon`.
    pub icon: Option<Vec<u8>>,
    /// `NnShipResaleValue(arch, 1)`.
    pub resale: i32,
    pub info_ids: [i32; 3],
    /// The ship archetype (`GetPlayerShipArchetype`).
    pub ship_arch_id: u32,
    /// The player's equipment (`GetPlayerEquipDescList`) as the view's
    /// items: each one's archetype and hardpoint.
    pub equipment: Vec<(u32, Option<Vec<u8>>)>,
}

/// The view's items: each one's archetype and hardpoint.
pub type ViewItems = Vec<(u32, Option<Vec<u8>>)>;

/// What the window reads (the reference's globals and the market).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShipTraderInput {
    /// The market's ships in its key order, every one of them
    /// ([`market_ship_rows`]).
    pub rows: Vec<ShipRow>,
    /// `GetPlayerCredits`.
    pub credits: i32,
    /// `None` without a ship archetype (`GetPlayerShipArchetypeId` 0) or
    /// when the archetype is unknown.
    pub current_ship: Option<CurrentShip>,
    /// Whether the player has a ship archetype at all (the header line).
    pub has_ship_archetype: bool,
    /// The credits, the loadout's and the ship's resale values.
    pub worth: i32,
    /// `GetPlayerRankLevel`.
    pub rank_level: i32,
    /// `SinglePlayer()`.
    pub single_player: bool,
    /// `NnDealer::GetBaseFactionFeeling`.
    pub base_feeling: f32,
    /// `GetClientCurrentBaseStridName`, 0 for none.
    pub base_name_ids: i32,
    /// The view's models of the rows' and the current ship's archetypes
    /// (`LoadShip`), by archetype; the client loads them
    /// ([`ShipTraderInput::ship_arch_ids`]).
    pub models: std::collections::BTreeMap<u32, std::rc::Rc<super::ship_hardpoints::ShipModel>>,
}

impl ShipTraderInput {
    /// The ship archetypes the view can show: the rows' hulls and the
    /// current ship's.
    #[must_use]
    pub fn ship_arch_ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self
            .rows
            .iter()
            .take(ROWS)
            .map(|r| r.ship_arch_id)
            .chain(self.current_ship.as_ref().map(|c| c.ship_arch_id))
            .filter(|&a| a != 0)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

/// The client market's ships (`ClientMarketCollectCategory(market, .., 3)`
/// over the base's `market`, `base::market`): the entries in stock whose
/// good is a ship package, in key order, with what `Create` reads of each
/// and its price (`ClientMarketGetPrice`).
#[must_use]
pub fn market_ship_rows(data: &GameData, market: &ClientMarket) -> Vec<ShipRow> {
    let archetypes = &data.archetypes;
    let mut rows = Vec::new();
    for (&good_id, entry) in market {
        if entry.stock <= 0 {
            continue;
        }
        let Some(package) = data.goods.find_by_id(entry.info.good_id) else {
            continue;
        };
        if package.category != GoodCategory::Ship {
            continue;
        }
        let mut row = ShipRow {
            good_id,
            package: true,
            min_level: entry.info.min_level,
            min_rep: entry.info.min_rep,
            ..ShipRow::default()
        };
        // The hull and its ship (the reference tests neither: D1145).
        if let Some(hull) = data.goods.find_by_id(package.hull_good_id)
            && let Some(ship) = archetypes.ships.get(&hull.ship_arch_id)
        {
            row.ship_class = if (0..4).contains(&ship.ship_class) {
                ship.ship_class
            } else {
                0
            };
            row.ids_name = ship.eq_obj.root.ids_name;
            row.info_ids = [ship.ids_info1, ship.ids_info2, ship.ids_info3];
            row.ship_arch_id = hull.ship_arch_id;
            row.addons = package
                .addon_low
                .iter()
                .map(|a| {
                    let item = crate::base::equip_visuals::LoadoutItem::from_desc(a, data);
                    (a.arch_id, item.hardpoint)
                })
                .collect();
            let mut price = trunc_to_i32(f64::from(client_market::price(market, hull.id)));
            for addon in &package.addon_low {
                let good = data.goods.arch_to_good(addon.arch_id);
                if good & 0x3fff_ffff == 0 {
                    continue;
                }
                let unit = trunc_to_i32(
                    f64::from(client_market::price(market, good)) * f64::from(addon.health),
                );
                price = price.wrapping_add(addon.count.wrapping_mul(unit));
            }
            row.price = price;
            row.icon = data
                .goods
                .find_by_ship_arch(hull.ship_arch_id)
                .map(|g| data.strings.get(g.item_icon).to_vec());
        }
        rows.push(row);
    }
    rows
}

/// What `NN_ShipTrader::Create` reads of the client's globals, from the
/// inventory's input (the client's state, [`super::inventory::InventoryInput`])
/// and the game data: the market's ship rows; the credits; the current
/// ship's name, class, the ship good's icon, its trade-in
/// (`NnShipResaleValue(arch, 1)`) and info lines when its archetype is
/// known; the worth (`GetPlayerCredits` plus `NnLoadoutResaleValue(list,
/// null, null)` plus the ship's trade-in); the rank, single player, the
/// base's feeling and name. Out of a base there are no rows, so the
/// window's `Create` fails as the reference's does without ships.
#[must_use]
pub fn ship_trader_input(
    data: &GameData,
    inventory: &super::inventory::InventoryInput,
) -> ShipTraderInput {
    let market = inventory.market.as_deref();
    let arch = inventory.ship_arch_id;
    let current_ship = (arch != 0)
        .then(|| data.archetypes.ships.get(&arch))
        .flatten()
        .map(|ship| CurrentShip {
            ids_name: ship.eq_obj.root.ids_name,
            ship_class: if (0..4).contains(&ship.ship_class) {
                ship.ship_class
            } else {
                0
            },
            icon: data
                .goods
                .find_by_ship_arch(arch)
                .map(|g| data.strings.get(g.item_icon).to_vec()),
            resale: inventory.ship_trade_in,
            info_ids: [ship.ids_info1, ship.ids_info2, ship.ids_info3],
            ship_arch_id: arch,
            equipment: super::inventory::equipment_items(&inventory.loadout),
        });
    let loadout = market.map_or(0, |m| {
        super::inventory::loadout_resale_value(&inventory.loadout, None, None, m)
    });
    ShipTraderInput {
        rows: market.map_or_else(Vec::new, |m| market_ship_rows(data, &m.market)),
        credits: inventory.credits,
        current_ship,
        has_ship_archetype: arch != 0,
        worth: inventory
            .credits
            .wrapping_add(loadout)
            .wrapping_add(inventory.ship_trade_in),
        rank_level: inventory.rank_level,
        single_player: inventory.single_player,
        base_feeling: inventory.base_feeling,
        base_name_ids: inventory.base_name_ids,
        models: std::collections::BTreeMap::new(),
    }
}

fn prop(ui: &mut Ui, id: Option<NodeId>, property: Property<'_>) {
    if let Some(id) = id {
        ui.property(id, property);
    }
}

fn hide(ui: &mut Ui, id: Option<NodeId>, hidden: bool) {
    prop(ui, id, Property::Hidden(hidden));
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// `a - b` evaluated in double and stored as a float.
fn sub(a: f32, b: f32) -> f32 {
    (f64::from(a) - f64::from(b)) as f32
}

#[allow(clippy::too_many_arguments)]
fn text(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    style: &[u8],
    position: Vector,
    size: (f32, f32),
    ids: i32,
    justification: i32,
    corner_anchor: bool,
) -> Option<NodeId> {
    create_text_control(
        ui,
        id,
        name,
        &TextInit {
            style: Some(style),
            position,
            width: size.0,
            height: size.1,
            ids: ids.cast_unsigned(),
            justification,
            corner_anchor,
            ..TextInit::default()
        },
    )
}

fn wire(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    sound: &[u8],
    position: Vector,
    half: Vector,
) -> Option<NodeId> {
    create_wire_button_control(
        ui,
        id,
        name,
        &WireButtonInit {
            sound: Some(sound),
            position,
            half_extents: half,
            ..WireButtonInit::default()
        },
    )
}

/// An item icon: a static control with no wire, colouring or clear and
/// rendered to the window, radius 0x50, not pickable.
fn icon(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    mesh: &[u8],
    position: Vector,
    half: Vector,
) -> Option<NodeId> {
    let made = create_static_control(
        ui,
        id,
        name,
        Some(mesh),
        &StaticInit {
            offset: position,
            half_extents: half,
            no_wire_render: true,
            no_coloring: true,
            render_to_window: true,
            no_clear_render: true,
            force_radius: 0x50,
            ..StaticInit::default()
        },
    );
    if let Some(n) = made.and_then(|i| ui.node_mut(i)) {
        n.flags &= !PICKABLE;
    }
    made
}

/// The text control idiom after the welcome lines and the error line: the
/// label's string goes multi-line (its layout dropped) unless it already
/// is.
fn make_multi_line(ui: &mut Ui, id: Option<NodeId>) {
    if let Some(t) = id.and_then(|i| ui.widget_mut::<TextControlWidget>(i)) {
        t.text.text.set_multi_line(true);
    }
}

/// The window (`NN_ShipTrader`'s `WinControl` face and its state).
pub struct NnShipTrader {
    pub control: WinControl,
    /// What the window reads; set before `Create`.
    pub input: ShipTraderInput,
    pub cancel_button: Option<NodeId>,
    pub name_frames: [Option<NodeId>; ROWS],
    pub name_icon_frames: [Option<NodeId>; ROWS],
    /// Only with a ship good.
    pub ship_meshes: [Option<NodeId>; ROWS],
    pub ship_names: [Option<NodeId>; ROWS],
    pub ship_prices: [Option<NodeId>; ROWS],
    pub ship_view: Option<NodeId>,
    pub info_facts: Option<NodeId>,
    pub info_stats: Option<NodeId>,
    pub info_values: Option<NodeId>,
    pub buy_button: Option<NodeId>,
    pub view_name: Option<NodeId>,
    pub view_class: Option<NodeId>,
    pub buy_text: Option<NodeId>,
    pub player_cash: Option<NodeId>,
    pub welcome_text: Option<NodeId>,
    pub welcome_line: Option<NodeId>,
    pub welcome_help: Option<NodeId>,
    pub error_help: Option<NodeId>,
    /// `+0x3a4`.
    pub player_worth: i32,
    pub row_prices: [i32; ROWS],
    /// Whether the row's package good is known.
    pub row_packages: [bool; ROWS],
    pub row_good_ids: [u32; ROWS],
    /// The market's ships, at most three.
    pub row_count: usize,
    /// `+0x3d0`: -1 none, -2 the current ship.
    pub selected: i32,
    /// `+0x3d4`.
    pub hovered: i32,
    pub current_ship_button: Option<NodeId>,
    pub current_ship_frame: Option<NodeId>,
    pub current_ship_mesh: Option<NodeId>,
    /// `+0x3e4`.
    pub drag_start: bool,
    pub current_ship_class: i32,
    pub row_ship_classes: [i32; ROWS],
    pub base_feeling: f32,
    /// 0 buyable, 1 rank too low (single player), 2 reputation.
    pub row_status: [i32; ROWS],
    pub row_required_levels: [i32; ROWS],
    /// The row's market order.
    pub row_indices: [i32; ROWS],
    /// The rank level `RefreshRows` used.
    pub rank_level: i32,
    pub row_mesh_paths: [Option<Vec<u8>>; ROWS],
    pub row_name_ids: [i32; ROWS],
    pub row_info_ids: [[i32; 3]; ROWS],
    pub row_class_texts: [Option<NodeId>; ROWS],
}

impl Default for NnShipTrader {
    /// `NN_ShipTrader::NN_ShipTrader`: the constructor writes no member;
    /// `Create` sets them.
    fn default() -> Self {
        Self::new(ShipTraderInput::default())
    }
}

impl NnShipTrader {
    /// The window with its input, before `Create`.
    #[must_use]
    pub fn new(input: ShipTraderInput) -> Self {
        Self {
            control: WinControl::default(),
            input,
            cancel_button: None,
            name_frames: [None; ROWS],
            name_icon_frames: [None; ROWS],
            ship_meshes: [None; ROWS],
            ship_names: [None; ROWS],
            ship_prices: [None; ROWS],
            ship_view: None,
            info_facts: None,
            info_stats: None,
            info_values: None,
            buy_button: None,
            view_name: None,
            view_class: None,
            buy_text: None,
            player_cash: None,
            welcome_text: None,
            welcome_line: None,
            welcome_help: None,
            error_help: None,
            player_worth: 0,
            row_prices: [0; ROWS],
            row_packages: [false; ROWS],
            row_good_ids: [0; ROWS],
            row_count: 0,
            selected: -1,
            hovered: -1,
            current_ship_button: None,
            current_ship_frame: None,
            current_ship_mesh: None,
            drag_start: true,
            current_ship_class: 0,
            row_ship_classes: [0; ROWS],
            base_feeling: 0.0,
            row_status: [0; ROWS],
            row_required_levels: [0; ROWS],
            row_indices: [0; ROWS],
            rank_level: 0,
            row_mesh_paths: [None, None, None],
            row_name_ids: [0; ROWS],
            row_info_ids: [[0; 3]; ROWS],
            row_class_texts: [None; ROWS],
        }
    }

    /// `Create`'s controls, in its order.
    #[allow(clippy::too_many_lines)]
    fn create_controls(&mut self, ui: &mut Ui, id: NodeId) {
        self.cancel_button = create_button_control(
            ui,
            id,
            b"ShipTraderCancelButton",
            Some(CLOSE_MESH),
            &ButtonInit {
                sound: Some(SELECT_SOUND),
                position: v(1.25, -0.04, 0.0),
                half_extents: v(0.02, 0.02, 0.0),
                tooltip: 0x2148,
                ..ButtonInit::default()
            },
        );
        let rows = self.input.rows.clone();
        self.row_count = rows.len().min(ROWS);
        for (row, ship) in rows.iter().take(ROWS).enumerate() {
            let step = f64::from(row as u8) * f64::from(0.068f32);
            self.row_good_ids[row] = ship.good_id;
            self.row_packages[row] = ship.package;
            self.row_ship_classes[row] = 0;
            let mut name_ids = 0;
            let mut price = 0;
            if ship.package {
                self.row_ship_classes[row] = ship.ship_class;
                name_ids = ship.ids_name;
                price = ship.price;
                if let Some(mesh) = &ship.icon {
                    let y = (f64::from(0.13f32) - step) as f32;
                    self.ship_meshes[row] = icon(
                        ui,
                        id,
                        format!("ShipTraderShipMesh{row}").as_bytes(),
                        mesh,
                        v(0.277, y, -1.288),
                        v(0.036, 0.041, 0.0),
                    );
                    self.row_mesh_paths[row] = Some(mesh.clone());
                }
            }
            self.row_info_ids[row] = ship.info_ids;
            // The row's offset, stored as a float first.
            let row_step = step as f32;
            let frame_y = sub(-0.2, row_step);
            self.name_icon_frames[row] = wire(
                ui,
                id,
                format!("ShipTraderShipNameIconFrame{row}").as_bytes(),
                SELECT_SOUND,
                v(0.916, frame_y, 0.0),
                v(0.035, 0.0335, 0.0),
            );
            self.name_frames[row] = wire(
                ui,
                id,
                format!("ShipTraderShipNameFrame{row}").as_bytes(),
                SELECT_SOUND,
                v(1.098, frame_y, 0.0),
                v(0.138, 0.034, 0.0),
            );
            self.ship_names[row] = text(
                ui,
                id,
                format!("ShipTraderShipName{row}").as_bytes(),
                b"ItemName",
                v(0.97, sub(-0.167, row_step), 0.0),
                (0.264, 0.03),
                name_ids,
                0,
                true,
            );
            self.row_name_ids[row] = name_ids;
            let class_y = sub(-0.195, row_step);
            let class = CLASS_IDS[self.row_ship_classes[row] as usize & 3];
            self.row_class_texts[row] = text(
                ui,
                id,
                format!("ShipTraderShipClass{row}").as_bytes(),
                b"ItemName",
                v(0.97, class_y, 0.0),
                (0.15, 0.03),
                class,
                0,
                true,
            );
            // The price: made with the name's ids, then given the price.
            self.ship_prices[row] = text(
                ui,
                id,
                format!("ShipTraderShipPrice{row}").as_bytes(),
                b"ItemName",
                v(1.078, class_y, 0.0),
                (0.153, 0.03),
                name_ids,
                2,
                true,
            );
            let price_text = format_grouped_number(ui, price, -1);
            prop(
                ui,
                self.ship_prices[row],
                Property::SetText(Some(&price_text)),
            );
            self.row_prices[row] = price;
        }
        self.ship_view = ship_view::create_ship_view_control(
            ui,
            id,
            b"ShipTrader3DShip",
            &ShipViewInit {
                rot_speed: [0.0; 3],
                offset: [0.005, 0.078, -1.288],
                ypr: [0.0; 3],
                view_size: [0.18, -0.162, 0.0],
                show_rect: false,
                show_wire: false,
                rect_color: 0xffff_dc0c,
                wire_color: 0xffff_ffff,
            },
        );
        self.view_name = text(
            ui,
            id,
            b"ShipTraderViewName",
            b"PageHeader",
            v(0.647, -0.031, 0.0),
            (0.367, 0.03),
            0,
            1,
            false,
        );
        self.view_class = text(
            ui,
            id,
            b"ShipTraderViewClass",
            b"SubHeader",
            v(0.647, -0.07, 0.0),
            (0.367, 0.03),
            0,
            1,
            false,
        );
        self.buy_button = create_wire_button_control(
            ui,
            id,
            b"ShipTraderBuyButton",
            &WireButtonInit {
                sound: Some(SELECT_SOUND),
                position: v(0.642, -0.472, 0.0),
                half_extents: v(0.15, 0.026, 0.0),
                tooltip: 0x325,
                ..WireButtonInit::default()
            },
        );
        self.buy_text = text(
            ui,
            id,
            b"ShipTraderBuytext",
            b"ButtonText",
            v(0.64, -0.465, 0.0),
            (0.198, 0.03),
            0x39a,
            1,
            false,
        );
        self.info_facts = create_rich_text_win(
            ui,
            id,
            b"ShipInfoCard_Facts",
            0.4,
            0.2,
            v(-0.42, -0.164, -1.0),
            true,
        );
        self.info_stats = create_rich_text_win(
            ui,
            id,
            b"ShipInfoCard_Stats",
            0.24,
            0.2,
            v(0.01, -0.164, -1.0),
            true,
        );
        self.info_values = create_rich_text_win(
            ui,
            id,
            b"ShipInfoCard_Values",
            0.14,
            0.2,
            v(0.27, -0.164, -1.0),
            true,
        );
        self.player_cash = text(
            ui,
            id,
            b"PlayerCash",
            b"Normal",
            v(0.23, -0.137, 0.0),
            (0.413, 0.03),
            0,
            1,
            false,
        );
        let cash = format_grouped_number(ui, self.input.credits, IDS_CREDITS);
        prop(ui, self.player_cash, Property::SetText(Some(&cash)));
        // The title (not kept).
        let _ = text(
            ui,
            id,
            b"ShipTraderTitle",
            b"PageHeader",
            v(1.07, -0.085, 0.0),
            (0.422, 0.03),
            0x460,
            1,
            false,
        );
        self.create_current_ship(ui, id);
        hide(ui, self.ship_view, true);
        hide(ui, self.buy_button, true);
        hide(ui, self.buy_text, true);
        hide(ui, self.view_name, true);
        hide(ui, self.view_class, true);
        self.welcome_text = text(
            ui,
            id,
            b"WelcomeText",
            b"SubHeader",
            v(0.645, -0.061, 0.0),
            (0.37, 0.06),
            0,
            1,
            false,
        );
        make_multi_line(ui, self.welcome_text);
        self.welcome_line = create_static_control(
            ui,
            id,
            b"WelcomeLine",
            Some(WELCOME_LINE_MESH),
            &StaticInit {
                offset: v(0.0, 0.159, -1.288),
                no_wire_render: true,
                no_clear_render: true,
                ..StaticInit::default()
            },
        );
        self.welcome_help = text(
            ui,
            id,
            b"WelcomeHelp",
            b"Normal",
            v(0.657, -0.217, 0.0),
            (0.35, 0.06),
            IDS_WELCOME_HELP.cast_signed(),
            0,
            false,
        );
        make_multi_line(ui, self.welcome_help);
        let base_name_ids = self.input.base_name_ids;
        if base_name_ids != 0 {
            let catalogs = ui.catalogs.clone();
            let catalogs = catalogs.as_deref();
            let dealer = ids_text(catalogs, IDS_DEALER, 0x40);
            let base_name = ids_text(catalogs, base_name_ids.cast_unsigned(), 0x40);
            let format = ids_text(catalogs, IDS_TITLE_FORMAT, 0x3f);
            let title = char_upper(&format_strings(&format, &[&base_name, &dealer]));
            prop(ui, self.welcome_text, Property::SetText(Some(&title)));
        }
        self.error_help = text(
            ui,
            id,
            b"ErrorHelp",
            b"Normal",
            v(0.657, -0.438, 0.0),
            (0.37, 0.06),
            IDS_TOO_EXPENSIVE.cast_signed(),
            0,
            false,
        );
        hide(ui, self.error_help, true);
        make_multi_line(ui, self.error_help);
        prop(ui, self.error_help, Property::Colour([0xff; 4], true));
    }

    /// The player's current ship: the header with a ship archetype; its
    /// icon, frames, name, class and resale price with a known one.
    fn create_current_ship(&mut self, ui: &mut Ui, id: NodeId) {
        self.current_ship_button = None;
        self.current_ship_frame = None;
        if !self.input.has_ship_archetype {
            return;
        }
        let _ = text(
            ui,
            id,
            b"ShipTraderCurrentShipText",
            b"PageHeader",
            v(0.235, -0.085, 0.0),
            (0.41, 0.03),
            0x62e,
            1,
            false,
        );
        let Some(ship) = self.input.current_ship.clone() else {
            return;
        };
        if let Some(mesh) = &ship.icon {
            self.current_ship_mesh = icon(
                ui,
                id,
                b"ShipTraderCurrentShipMesh",
                mesh,
                v(-0.557, 0.13, -1.288),
                v(0.035, 0.041, 0.0),
            );
        }
        self.current_ship_button = wire(
            ui,
            id,
            b"ShipTraderCurrentShip",
            ITEM_SELECT_SOUND,
            v(0.082, -0.2, 0.0),
            v(0.035, 0.0335, 0.0),
        );
        self.current_ship_frame = wire(
            ui,
            id,
            b"ShipTraderCurrentShipFrame",
            ITEM_SELECT_SOUND,
            v(0.264, -0.2, 0.0),
            v(0.138, 0.034, 0.0),
        );
        let _ = text(
            ui,
            id,
            b"ShipTraderCurrentShipName",
            b"ItemName",
            v(0.135, -0.167, 0.0),
            (0.26, 0.03),
            ship.ids_name,
            0,
            true,
        );
        self.current_ship_class = if (0..4).contains(&ship.ship_class) {
            ship.ship_class
        } else {
            0
        };
        let _ = text(
            ui,
            id,
            b"ShipTraderCurrentShipClass",
            b"ItemName",
            v(0.135, -0.198, 0.0),
            (0.146, 0.03),
            CLASS_IDS[self.current_ship_class as usize],
            0,
            true,
        );
        let price = text(
            ui,
            id,
            b"ShipTraderCurrentShipPrice",
            b"ItemName",
            v(0.258, -0.198, 0.0),
            (0.14, 0.03),
            1,
            2,
            true,
        );
        let value = format_grouped_number(ui, ship.resale, -1);
        prop(ui, price, Property::SetText(Some(&value)));
    }

    /// `NN_ShipTrader::RefreshRows`: each row's status from the rank level
    /// and the base's feeling, the rows sorted by status (a bubble sort),
    /// the row controls refilled, a locked row dimmed.
    pub fn refresh_rows(&mut self, ui: &mut Ui) {
        let level = self.input.rank_level;
        self.rank_level = level;
        let n = self.row_count;
        for row in 0..n {
            let good = self.row_good_ids[row];
            let market = self.input.rows.iter().find(|r| r.good_id == good);
            let min_level = market.map_or(0.0, |r| r.min_level);
            let min_rep = market.map_or(-1.0, |r| r.min_rep);
            self.row_indices[row] = row as i32;
            self.row_status[row] = 0;
            self.row_required_levels[row] = trunc_to_i32(f64::from(min_level));
            if (0..0x3e7).contains(&level) && f64::from(level) < f64::from(min_level) {
                if self.input.single_player {
                    self.row_status[row] = 1;
                }
                continue;
            }
            if min_rep > self.base_feeling {
                self.row_status[row] = 2;
            }
        }
        let mut sorted = false;
        while !sorted {
            sorted = true;
            for row in 0..n.saturating_sub(1) {
                if self.row_status[row] <= self.row_status[row + 1] {
                    continue;
                }
                self.row_status.swap(row, row + 1);
                self.row_required_levels.swap(row, row + 1);
                self.row_ship_classes.swap(row, row + 1);
                self.row_prices.swap(row, row + 1);
                self.row_packages.swap(row, row + 1);
                self.row_good_ids.swap(row, row + 1);
                self.row_mesh_paths.swap(row, row + 1);
                self.row_name_ids.swap(row, row + 1);
                self.row_info_ids.swap(row, row + 1);
                self.row_indices.swap(row, row + 1);
                sorted = false;
            }
        }
        for row in 0..n {
            // A row without a ship good has no icon control (D1145).
            if let (Some(mesh), Some(path)) = (self.ship_meshes[row], &self.row_mesh_paths[row]) {
                let path = path.clone();
                ui.property(mesh, Property::Mesh(&path, b""));
            }
            let name = self.row_name_ids[row].cast_unsigned() as usize;
            prop(ui, self.ship_names[row], Property::Other(0x1e, name, 0));
            let class = CLASS_IDS[self.row_ship_classes[row] as usize & 3].cast_unsigned() as usize;
            prop(
                ui,
                self.row_class_texts[row],
                Property::Other(0x1e, class, 0),
            );
            let price = format_grouped_number(ui, self.row_prices[row], -1);
            prop(ui, self.ship_prices[row], Property::SetText(Some(&price)));
            let locked = self.row_status[row] != 0;
            let frame = [0x80, 0x80, 0x80, 0xff];
            prop(ui, self.name_frames[row], Property::Colour(frame, locked));
            prop(
                ui,
                self.name_icon_frames[row],
                Property::Colour(frame, locked),
            );
            let text = [0xc0, 0xc0, 0xc0, 0xff];
            prop(ui, self.ship_names[row], Property::Colour(text, locked));
            prop(
                ui,
                self.row_class_texts[row],
                Property::Colour(text, locked),
            );
            prop(ui, self.ship_prices[row], Property::Colour(text, locked));
        }
    }

    /// `Draw`'s state: every child at layer 0, the hovered row's frames at
    /// 1 and the selected row's at 2; the two frame columns joined.
    fn draw_state(&self, ui: &mut Ui, id: NodeId) {
        let row_frames = |row: i32| -> Vec<NodeId> {
            usize::try_from(row)
                .ok()
                .filter(|&r| r < ROWS)
                .map(|r| {
                    [self.name_frames[r], self.name_icon_frames[r]]
                        .into_iter()
                        .flatten()
                        .collect()
                })
                .unwrap_or_default()
        };
        let hovered = row_frames(self.hovered);
        let selected = row_frames(self.selected);
        for child in ui.children(id) {
            let control = ui.is_win_control(child);
            let mut layer = 0;
            if control && hovered.contains(&child) {
                layer = 1;
            }
            if control && selected.contains(&child) {
                layer = 2;
            }
            if let Some(n) = ui.node_mut(child) {
                n.draw_layer = layer;
            }
        }
        let n = self.row_count;
        for column in [&self.name_frames, &self.name_icon_frames] {
            let ids: Vec<NodeId> = column[..n].iter().flatten().copied().collect();
            if ids.len() == n {
                join_column(ui, &ids);
            }
        }
    }

    /// One of the three info panes: scrolled to the top, its content the
    /// style 0x9ca4 and the ids' text.
    fn fill_pane(ui: &mut Ui, pane: Option<NodeId>, ids: i32, auto_scrollbar: bool) {
        let Some(pane) = pane else { return };
        let mut list = RenderDisplayList::new();
        list.push(RdlNode::Style(INFO_STYLE));
        if let Some(c) = ui.catalogs.clone() {
            let _ = load_ids(&mut list, &c, ids.cast_unsigned());
        }
        ui.with_widget(pane, (), |w, ui| {
            if let Some(r) = w.as_any_mut().downcast_mut::<RichTextWin>() {
                r.base.set_scroll_origin(ui, 0, 0);
                r.clear_content();
                r.append_content(&list);
                if !auto_scrollbar {
                    r.base.set_auto_scrollbar(false);
                }
            }
        });
    }

    /// The reference indexes the row arrays with the selection even when it
    /// is -2, reading the dwords 8 bytes before each array (D1145): the
    /// status is then the third row's class, the required level the second
    /// row's status, and the price a control pointer (an address above any
    /// worth).
    fn status_of(&self, row: i32) -> (i32, i32, Option<i32>) {
        match usize::try_from(row) {
            Ok(r) if r < ROWS => (
                self.row_status[r],
                self.row_required_levels[r],
                Some(self.row_prices[r]),
            ),
            _ => (self.row_ship_classes[2], self.row_status[1], None),
        }
    }

    /// `ShipView->LoadShip(ship, true, false)` and `LoadEquipment(items)`:
    /// the archetype's model and the items on its hardpoints; nothing for
    /// an archetype without a model.
    fn load_view(&self, ui: &mut Ui, arch: u32, items: &[(u32, Option<Vec<u8>>)]) {
        let (Some(id), Some(model)) = (self.ship_view, self.input.models.get(&arch).cloned())
        else {
            return;
        };
        ui.with_widget(id, (), |w, ui| {
            if let Some(view) = w.as_any_mut().downcast_mut::<ShipViewControl>() {
                view.load_ship(ui, arch, &model.mesh, &model.materials, true, None);
                view.load_equipment_models(ui, items, &model.attachments);
                view.equipment_shown = true;
            }
        });
    }

    /// The ship and the addons of row `r`'s package (`RowPackages[Row]`),
    /// wherever the sort put it.
    fn row_ship(&self, r: usize) -> Option<(u32, ViewItems)> {
        let good = self.row_good_ids[r];
        let row = self.input.rows.iter().find(|s| s.good_id == good)?;
        Some((row.ship_arch_id, row.addons.clone()))
    }

    /// `NN_ShipTrader::SelectRow` (`row` 0..2, or -2 for the current ship).
    pub fn select_row(&mut self, ui: &mut Ui, row: i32) {
        self.selected = row;
        for index in 0..self.row_count {
            let checked = usize::from(index as i32 == row);
            prop(
                ui,
                self.name_frames[index],
                Property::Other(0xc, checked, 0),
            );
            prop(
                ui,
                self.name_icon_frames[index],
                Property::Other(0xc, checked, 0),
            );
        }
        if self.selected == -2 {
            prop(ui, self.current_ship_button, Property::Other(0xc, 1, 0));
            prop(ui, self.current_ship_frame, Property::Other(0xc, 1, 0));
        } else if self.current_ship_button.is_some() {
            prop(ui, self.current_ship_button, Property::Other(0xc, 0, 0));
            prop(ui, self.current_ship_frame, Property::Other(0xc, 0, 0));
        }
        hide(ui, self.ship_view, false);
        hide(ui, self.buy_button, false);
        hide(ui, self.buy_text, false);
        hide(ui, self.view_name, false);
        hide(ui, self.view_class, false);
        hide(ui, self.welcome_text, true);
        hide(ui, self.welcome_line, true);
        hide(ui, self.welcome_help, true);
        let mut info = [0; 3];
        // The ship in the view (`LoadShip(ship, true, false)`) with the
        // package's addons or the player's equipment (`LoadEquipment`).
        let mut shown: Option<(u32, ViewItems)> = None;
        if self.selected != -2 {
            let r = usize::try_from(row).unwrap_or(0).min(ROWS - 1);
            if self.row_packages[r] {
                shown = self.row_ship(r);
                let name = self.row_name_ids[r].cast_unsigned() as usize;
                prop(ui, self.view_name, Property::Other(0x1e, name, 0));
                let class = CLASS_IDS[self.row_ship_classes[r] as usize & 3];
                prop(
                    ui,
                    self.view_class,
                    Property::Other(0x1e, class as usize, 0),
                );
                info = self.row_info_ids[r];
            }
        } else if let Some(ship) = self.input.current_ship.clone() {
            prop(
                ui,
                self.view_name,
                Property::Other(0x1e, ship.ids_name as usize, 0),
            );
            let class = CLASS_IDS[self.current_ship_class as usize & 3];
            prop(
                ui,
                self.view_class,
                Property::Other(0x1e, class as usize, 0),
            );
            info = ship.info_ids;
            shown = Some((ship.ship_arch_id, ship.equipment.clone()));
        }
        if let Some((arch, items)) = shown {
            self.load_view(ui, arch, &items);
        }
        Self::fill_pane(ui, self.info_facts, info[0], true);
        Self::fill_pane(ui, self.info_stats, info[1], false);
        Self::fill_pane(ui, self.info_values, info[2], false);
        // The view's angle, for the object and the drag.
        if let Some(view) = self
            .ship_view
            .and_then(|v| ui.widget_mut::<ShipViewControl>(v))
        {
            let ypr = [162.581, -71.6442, 0.0];
            view.set_object_ypr(ypr);
            view.set_drag_ypr(ypr);
        }
        let (status, level, price) = self.status_of(self.selected);
        let refuse = |ui: &mut Ui, this: &Self| {
            hide(ui, this.error_help, false);
            hide(ui, this.buy_button, true);
            hide(ui, this.buy_text, true);
        };
        if status == 1 {
            let catalogs = ui.catalogs.clone();
            let format = ids_text(catalogs.as_deref(), IDS_RANK_TOO_LOW, SCRATCH_CHARS);
            let line = format_number(&format, level);
            prop(ui, self.error_help, Property::SetText(Some(&line)));
            refuse(ui, self);
        } else if status == 2 {
            prop(
                ui,
                self.error_help,
                Property::Other(0x1e, IDS_REPUTATION as usize, 0),
            );
            refuse(ui, self);
        } else if price.is_none_or(|p| p > self.player_worth) {
            prop(
                ui,
                self.error_help,
                Property::Other(0x1e, IDS_TOO_EXPENSIVE as usize, 0),
            );
            refuse(ui, self);
        } else {
            hide(ui, self.error_help, true);
            hide(ui, self.buy_button, false);
            hide(ui, self.buy_text, false);
        }
        if self.selected == -2 {
            hide(ui, self.buy_button, true);
            hide(ui, self.buy_text, true);
            hide(ui, self.error_help, true);
        }
    }

    /// The row whose name frame or icon frame is `from`.
    fn row_of(&self, from: NodeId) -> Option<usize> {
        (0..self.row_count)
            .find(|&r| self.name_frames[r] == Some(from) || self.name_icon_frames[r] == Some(from))
    }

    /// `SetProperty`'s cases for the window's children.
    fn child_property(&mut self, ui: &mut Ui, msg: i32, from: NodeId) -> isize {
        match msg {
            0x26 => {
                if let Some(row) = self.row_of(from) {
                    self.select_row(ui, row as i32);
                    return 1;
                }
                if Some(from) == self.current_ship_button || Some(from) == self.current_ship_frame {
                    self.select_row(ui, -2);
                    return 1;
                }
                // (The cancel and buy buttons: `property`.)
                0
            }
            0x2c | 0x2d => {
                if Some(from) == self.current_ship_button {
                    prop(ui, self.current_ship_frame, Property::Other(msg, 0, 0));
                    return 0;
                }
                if Some(from) == self.current_ship_frame {
                    prop(ui, self.current_ship_button, Property::Other(msg, 0, 0));
                    return 0;
                }
                for row in 0..self.row_count {
                    let frame = self.name_frames[row];
                    let icon = self.name_icon_frames[row];
                    if Some(from) != frame && Some(from) != icon {
                        continue;
                    }
                    if Some(from) != frame {
                        prop(ui, frame, Property::Other(msg, 0, 0));
                    }
                    if Some(from) != icon {
                        prop(ui, icon, Property::Other(msg, 0, 0));
                    }
                    self.hovered = if msg == 0x2c { row as i32 } else { -1 };
                }
                0
            }
            // (The double click's purchase: `property`.)
            _ => 0,
        }
    }
}

/// `swprintf` of the rank line's format with one `%d`; any other `%` is
/// copied as text, `%%` is a percent sign.
pub(crate) fn format_number(format: &[u16], value: i32) -> Vec<u16> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut used = false;
    while i < format.len() {
        let unit = format[i];
        if unit == u16::from(b'%') && i + 1 < format.len() {
            let next = format[i + 1];
            if next == u16::from(b'd') && !used {
                out.extend(value.to_string().encode_utf16());
                used = true;
                i += 2;
                continue;
            }
            if next == u16::from(b'%') {
                out.push(next);
                i += 2;
                continue;
            }
        }
        out.push(unit);
        i += 1;
    }
    out
}

impl Widget for NnShipTrader {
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
    /// `NN_ShipTrader::Create`: nothing without a ship in the market;
    /// otherwise the background with its fixed half extents and hit
    /// offset, every control, the player's worth, the draw layer 100, the
    /// offset (-0.64, 0.33, -1.288) and the position, the rows' status,
    /// then `Win3D::Create`.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        if self.input.rows.is_empty() {
            return false;
        }
        self.hovered = -1;
        self.selected = -1;
        self.drag_start = true;
        let _ = base::set_mesh(ui, id, &mut self.control, BACKGROUND_MESH, b"");
        self.control.half_extents = v(0.66, 0.64, 0.0);
        self.control.hit_offset = v(0.64, -0.27, 0.0);
        // The controls are made into a scratch window while this one is back
        // in its node, then their nodes and the rows' data taken over.
        let mut made = NnShipTrader::new(self.input.clone());
        ui.lend(id, self, |ui| made.create_controls(ui, id));
        made.control = std::mem::take(&mut self.control);
        *self = made;
        self.player_worth = self.input.worth;
        if let Some(n) = ui.node_mut(id) {
            n.draw_layer = 100;
        }
        base::set_offset(ui, id, self, v(-0.64, 0.33, -1.288));
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        self.set_position(ui, id, position);
        self.base_feeling = self.input.base_feeling;
        // `HudMessageQueueRequestRankRefresh` in single player: the level is
        // unknown until the answer comes ([`refresh_rank`]).
        if self.input.single_player {
            ui.request(crate::client::ClientRequest::RequestRankRefresh);
            // The level is pending (-1) from here on, and locks no row.
            self.input.rank_level = -1;
        }
        self.refresh_rows(ui);
        // The cancel handler, then `Win3D::Create`.
        ui.services.push_cancel_handler(id, 0);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: `WinControl`'s, then `Event::Handler`'s (off the
    /// cancel stack).
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
        ui.services.remove_cancel_handler(id, 0);
    }
    /// `NN_ShipTrader::Update`: the children, then the rows again when the
    /// rank level moved.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        ui.base_update(id);
        if self.input.rank_level != self.rank_level {
            self.refresh_rows(ui);
        }
    }
    /// `NN_ShipTrader::Draw` (`nn_ship_trader.cpp:604`): the layers and the
    /// columns, `WinControl::Draw` (:628): the background mesh `Create` set
    /// (:132), then the children; then the view's drag (:631): with the
    /// mouse over the view, a held button (`GetClientMouseButtons() & 3`)
    /// turns the ship (`DragRotate`), the first frame starting the drag;
    /// otherwise the next drag starts afresh.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        self.draw_state(ui, id);
        base::draw(ui, id, &self.control, host);
        let Some(view_id) = self.ship_view else {
            return;
        };
        let ray = ui.mouse_ray();
        let start = self.drag_start;
        let mut over = false;
        let buttons = ui.services.mouse_buttons();
        ui.with_widget(view_id, (), |w, ui| {
            if w.hit_test(ui, view_id, ray) {
                over = true;
                if buttons & 3 != 0
                    && let Some(view) = w.as_any_mut().downcast_mut::<ShipViewControl>()
                {
                    view.drag_rotate(ui, start);
                }
            }
        });
        if over {
            self.drag_start = buttons & 3 == 0;
        }
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `NN_ShipTrader::KeyEvent`: Escape going down closes the window
    /// through the navigation bar ([`close`]); the key is not taken.
    fn key_event(&mut self, ui: &mut Ui, id: NodeId, key: u32, mods: &mut KeyMods) -> bool {
        if mods.0 & KeyMods::DOWN != 0 && key == 0x1b {
            ui.lend(id, self, |ui| close(ui, id));
        }
        false
    }
    /// `NN_ShipTrader::SetProperty`: nothing reaches `WinControl`'s. The
    /// cancel button (answering 1) and property 0x4e (answering 0) close
    /// the window through the navigation bar ([`close`]).
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.cancel_button.is_some() && Some(from) == self.cancel_button => {
                ui.lend(id, self, |ui| close(ui, id));
                1
            }
            // The buy button: the selected row's market order, the window
            // closed, the NavBar opens the ship dealer with it
            // (`NavBarOpenDealer`).
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.buy_button.is_some() && Some(from) == self.buy_button => {
                let index = usize::try_from(self.selected)
                    .ok()
                    .and_then(|row| self.row_indices.get(row))
                    .copied();
                ui.lend(id, self, |ui| {
                    close_window(ui, id);
                    if let Some(index) = index {
                        ui.request(crate::client::ClientRequest::OpenShipDealer(index));
                    }
                });
                1
            }
            // A double click buys a row the player can afford and is not
            // locked out of: the service closed, the dealer tab shown, the
            // window closed and the ship dealer opened with the row's order.
            Property::FromChild {
                msg: 0x27, from, ..
            } => {
                let Some(row) = self.row_of(from) else {
                    return 0;
                };
                if self.row_prices[row] > self.player_worth || self.row_status[row] != 0 {
                    return 0;
                }
                let index = self.row_indices[row];
                ui.lend(id, self, |ui| {
                    close(ui, id);
                    ui.request(crate::client::ClientRequest::OpenShipDealer(index));
                });
                1
            }
            Property::Other(0x4e, _, _) => {
                ui.lend(id, self, |ui| close(ui, id));
                0
            }
            Property::FromChild { msg, from, .. } => self.child_property(ui, msg, from),
            _ => 0,
        }
    }
}

/// The closes of `OnEvent`, `KeyEvent`, the cancel button and property
/// 0x4e: `NavBarCloseService(false)`, `NavBarShowDealerTab`, then `Close`
/// (every child's tree deleted, `Destroy`, the window deleted).
fn close(ui: &mut Ui, id: NodeId) {
    crate::base::nav_services::close_open_service(ui, false);
    crate::base::nav_services::show_dealer_tab(ui);
    close_window(ui, id);
}

/// `NN_ShipTrader::Close`: every child's tree deleted, `Destroy`, the
/// window deleted.
fn close_window(ui: &mut Ui, id: NodeId) {
    for child in ui.children(id) {
        ui.delete_tree(child);
    }
    ui.destroy(id);
    ui.delete(id);
}

/// `NN_ShipTrader::OnEvent` (the `Event::Handler` face): `USER_CANCEL`
/// (0x10, which the cancel stack sends) closes the window ([`close`]); any
/// other event is not taken.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> bool {
    if msg != 0x10 {
        return false;
    }
    close(ui, id);
    true
}

/// The open windows read the client's rank level each frame, as `Update`
/// reads `GetPlayerRankLevel`: the server's answer to `Create`'s request
/// refreshes the rows.
pub fn refresh_rank(ui: &mut Ui, level: i32) {
    let windows: Vec<NodeId> = ui
        .registered()
        .filter(|&id| ui.widget::<NnShipTrader>(id).is_some())
        .collect();
    for id in windows {
        if let Some(window) = ui.widget_mut::<NnShipTrader>(id) {
            window.input.rank_level = level;
        }
    }
}

/// `WINFACTORY<NN_ShipTrader>`: the factory's window has no input, so its
/// `Create` fails as the reference's does at a base without ships.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnShipTrader::default()));
}

/// `WinFactoryCreate("NN_ShipTrader", "NN_ShipTrader", 0, 0)` with the
/// window's input: `None` when the market has no ship.
pub fn open(ui: &mut Ui, input: ShipTraderInput) -> Option<NodeId> {
    let id = ui.create(
        Box::new(NnShipTrader::new(input)),
        Some(CLASS_NAME),
        None,
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn the_rank_line_takes_one_number() {
        assert_eq!(
            format_number(&w("Rank %d needed, 100%% sure, %d"), 7),
            w("Rank 7 needed, 100% sure, %d")
        );
    }

    #[test]
    fn the_current_ships_status_reads_before_the_arrays() {
        let window = NnShipTrader {
            row_status: [0, 2, 1],
            row_ship_classes: [3, 0, 1],
            row_required_levels: [4, 5, 6],
            row_prices: [10, 20, 30],
            ..NnShipTrader::default()
        };
        assert_eq!(window.status_of(1), (2, 5, Some(20)));
        // -2: the third row's class, the second row's status, an address.
        assert_eq!(window.status_of(-2), (1, 2, None));
    }

    #[test]
    fn a_row_locked_by_rank_sorts_after_the_buyable_ones() {
        let rows = vec![
            ShipRow {
                good_id: 1,
                package: true,
                min_level: 5.0,
                price: 100,
                ..ShipRow::default()
            },
            ShipRow {
                good_id: 2,
                package: true,
                price: 200,
                ..ShipRow::default()
            },
        ];
        let mut window = NnShipTrader::new(ShipTraderInput {
            rows: rows.clone(),
            single_player: true,
            ..ShipTraderInput::default()
        });
        window.row_count = 2;
        window.row_good_ids = [1, 2, 0];
        window.row_prices = [100, 200, 0];
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        window.refresh_rows(&mut ui);
        assert_eq!(window.row_status[..2], [0, 1]);
        assert_eq!(window.row_good_ids[..2], [2, 1]);
        assert_eq!(window.row_prices[..2], [200, 100]);
        assert_eq!(window.row_indices[..2], [1, 0]);
        assert_eq!(window.row_required_levels[..2], [0, 5]);
    }

    /// PT173: the view shows the ship of the row picked, also after a
    /// locked row was sorted behind it.
    #[test]
    fn the_view_shows_the_sorted_rows_ship() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        neuron_client::ui::controls::register(&mut ui.factory);
        super::super::register(&mut ui.factory);
        let row = |good_id, min_level| ShipRow {
            good_id,
            package: true,
            min_level,
            ship_arch_id: 100 + good_id,
            ..ShipRow::default()
        };
        let input = ShipTraderInput {
            rows: vec![row(1, 5.0), row(2, 0.0)],
            single_player: true,
            ..ShipTraderInput::default()
        };
        let id = open(&mut ui, input).expect("the window");
        refresh_rank(&mut ui, 1);
        ui.with_widget(id, (), |w, ui| w.update(ui, id));
        let w = ui.widget::<NnShipTrader>(id).unwrap();
        assert_eq!(w.row_good_ids[..2], [2, 1]);
        assert_eq!(w.row_ship(0).map(|(arch, _)| arch), Some(102));
        assert_eq!(w.row_ship(1).map(|(arch, _)| arch), Some(101));
    }

    /// The cancel stack's pushes and removals.
    #[derive(Default)]
    struct Cancels(std::rc::Rc<std::cell::RefCell<Vec<String>>>);
    impl neuron_client::ui::services::UiServices for Cancels {
        fn push_cancel_handler(&mut self, _: NodeId, _: u32) {
            self.0.borrow_mut().push("push".into());
        }
        fn remove_cancel_handler(&mut self, _: NodeId, _: u32) {
            self.0.borrow_mut().push("remove".into());
        }
    }

    fn opened(ui: &mut Ui) -> NodeId {
        open(
            ui,
            ShipTraderInput {
                rows: vec![ShipRow {
                    good_id: 1,
                    package: true,
                    price: 100,
                    ..ShipRow::default()
                }],
                single_player: true,
                ..ShipTraderInput::default()
            },
        )
        .expect("the window")
    }

    /// PT228: nothing is locked by level before the answer to the window's
    /// request; then the rows above the level are, and go behind the others
    /// with their required level. A selected row shows its own ship, and
    /// the buy button only when it is not locked.
    #[test]
    fn the_levels_answer_locks_and_sorts_the_open_rows() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        crate::neuronet::register(&mut ui.factory);
        let row = |good_id: u32, min_level: f32| ShipRow {
            good_id,
            package: true,
            price: 100,
            min_level,
            min_rep: -1.0,
            ship_arch_id: 10 * good_id,
            ..ShipRow::default()
        };
        let model = |arch: u32| {
            let model = crate::neuronet::ship_hardpoints::ShipModel {
                ship_arch_id: arch,
                ..Default::default()
            };
            (arch, std::rc::Rc::new(model))
        };
        let input = ShipTraderInput {
            rows: vec![row(1, 13.0), row(2, 0.0), row(3, 4.0)],
            models: [10, 20, 30].map(model).into_iter().collect(),
            rank_level: 0,
            worth: 1000,
            single_player: true,
            ..ShipTraderInput::default()
        };
        let id = open(&mut ui, input).expect("the window");
        let state = |ui: &Ui| {
            let w = ui.widget::<NnShipTrader>(id).unwrap();
            let rows = |a: [i32; ROWS]| a[..3].to_vec();
            let goods = w.row_good_ids[..3].to_vec();
            (
                goods,
                rows(w.row_status),
                rows(w.row_required_levels),
                rows(w.row_indices),
            )
        };
        let unlocked = (vec![1, 2, 3], vec![0; 3], vec![13, 0, 4], vec![0, 1, 2]);
        assert_eq!(state(&ui), unlocked);
        // Not answered yet, then a level no one can have.
        for level in [-1, 0x3e7] {
            refresh_rank(&mut ui, level);
            ui.update_all(0.01);
            assert_eq!(state(&ui), unlocked, "{level}");
        }
        refresh_rank(&mut ui, 4);
        ui.update_all(0.01);
        let sorted = (vec![2, 3, 1], vec![0, 0, 1], vec![0, 4, 13], vec![1, 2, 0]);
        assert_eq!(state(&ui), sorted);
        for (row, arch) in [(0, 20), (1, 30), (2, 10)] {
            ui.with_widget(id, (), |w, ui| {
                let w = w.as_any_mut().downcast_mut::<NnShipTrader>().unwrap();
                w.select_row(ui, row);
            });
            let w = ui.widget::<NnShipTrader>(id).unwrap();
            let view = w.ship_view.and_then(|v| ui.widget::<ShipViewControl>(v));
            assert_eq!(view.map(|v| v.ship_arch_id), Some(arch), "row {row}");
            let buy = w.buy_button.and_then(|b| ui.node(b)).unwrap();
            assert_eq!(buy.is(neuron_client::ui::tree::VISIBLE), row != 2);
        }
    }

    /// In multiplayer the server knows no level (-1 all bits) and none is
    /// asked for; no ship is locked by it.
    #[test]
    fn no_ship_is_locked_by_level_in_multiplayer() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let input = ShipTraderInput {
            rows: vec![ShipRow {
                good_id: 1,
                package: true,
                min_level: 13.0,
                min_rep: -1.0,
                ..ShipRow::default()
            }],
            ..ShipTraderInput::default()
        };
        let id = open(&mut ui, input).expect("the window");
        for level in [-1, 0, 5] {
            refresh_rank(&mut ui, level);
            ui.update_all(0.01);
            let w = ui.widget::<NnShipTrader>(id).unwrap();
            assert_eq!((w.rank_level, w.row_status[0]), (level, 0));
        }
        let mut asked = 0;
        ui.drain_requests(&mut |_, _| asked += 1);
        assert_eq!(asked, 0);
    }

    /// `Create` asks for the rank in single player and pushes the cancel
    /// handler; the cancel button, Escape, property 0x4e and `USER_CANCEL`
    /// each close the window, which leaves the cancel stack.
    #[test]
    fn the_window_asks_for_the_rank_and_closes_four_ways() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let cancels = Cancels::default();
        let log = cancels.0.clone();
        ui.services = Box::new(cancels);
        let id = opened(&mut ui);
        let mut requests = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<crate::client::ClientRequest>() {
                requests.push(*r);
            }
        });
        assert_eq!(requests, [crate::client::ClientRequest::RequestRankRefresh]);
        assert_eq!(*log.borrow(), ["push"]);

        let cancel = ui
            .widget::<NnShipTrader>(id)
            .and_then(|w| w.cancel_button)
            .expect("the cancel button");
        let answer = ui.property(
            id,
            Property::FromChild {
                msg: 0x26,
                from: cancel,
                value: 0,
            },
        );
        assert_eq!(answer, 1);
        assert!(!ui.contains(id) && !ui.contains(cancel), "cancelled");
        assert_eq!(*log.borrow(), ["push", "remove"]);

        let id = opened(&mut ui);
        let taken = ui.with_widget(id, false, |w, ui| {
            w.key_event(ui, id, 0x1b, &mut KeyMods(KeyMods::DOWN))
        });
        assert!(!taken, "Escape is not taken");
        assert!(!ui.contains(id), "Escape closes");

        let id = opened(&mut ui);
        let taken = ui.with_widget(id, false, |w, ui| {
            w.key_event(ui, id, 0x1b, &mut KeyMods(KeyMods::UP))
        });
        assert!(!taken && ui.contains(id), "a release does nothing");
        assert_eq!(ui.property(id, Property::Other(0x4e, 0, 0)), 0);
        assert!(!ui.contains(id), "closed from outside");

        let id = opened(&mut ui);
        assert!(!on_event(&mut ui, id, 0x0f));
        assert!(on_event(&mut ui, id, 0x10));
        assert!(!ui.contains(id), "USER_CANCEL closes");
    }

    /// The buy button and a double click on an affordable, unlocked row
    /// close the window and ask the client for the ship dealer with the
    /// row's market order (`NavBarOpenDealer`); a row the player cannot
    /// afford or is locked out of buys nothing.
    #[test]
    fn the_buy_opens_the_ship_dealer_with_the_rows_order() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        let opened_dealers = |ui: &mut Ui| {
            let mut asked = Vec::new();
            ui.drain_requests(&mut |_, r| {
                if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                    && let crate::client::ClientRequest::OpenShipDealer(i) = *r
                {
                    asked.push(i);
                }
            });
            asked
        };
        let id = opened(&mut ui);
        let _ = opened_dealers(&mut ui);
        let buy = ui
            .widget::<NnShipTrader>(id)
            .and_then(|w| w.buy_button)
            .expect("the buy button");
        if let Some(w) = ui.widget_mut::<NnShipTrader>(id) {
            w.selected = 0;
            w.row_indices[0] = 4;
        }
        let click = |msg: i32, from: NodeId| Property::FromChild {
            msg,
            from,
            value: 0,
        };
        assert_eq!(ui.property(id, click(0x26, buy)), 1);
        assert!(!ui.contains(id), "the window closes");
        assert_eq!(opened_dealers(&mut ui), [4]);

        let id = opened(&mut ui);
        let _ = opened_dealers(&mut ui);
        let frame = ui
            .widget::<NnShipTrader>(id)
            .and_then(|w| w.name_frames[0])
            .expect("the row's frame");
        if let Some(w) = ui.widget_mut::<NnShipTrader>(id) {
            w.player_worth = 50;
            w.row_indices[0] = 2;
        }
        assert_eq!(ui.property(id, click(0x27, frame)), 0, "too dear");
        if let Some(w) = ui.widget_mut::<NnShipTrader>(id) {
            w.player_worth = 1000;
            w.row_status[0] = 1;
        }
        assert_eq!(ui.property(id, click(0x27, frame)), 0, "locked");
        assert!(ui.contains(id) && opened_dealers(&mut ui).is_empty());
        if let Some(w) = ui.widget_mut::<NnShipTrader>(id) {
            w.row_status[0] = 0;
        }
        assert_eq!(ui.property(id, click(0x27, frame)), 1);
        assert!(!ui.contains(id));
        assert_eq!(opened_dealers(&mut ui), [2]);
    }
}
