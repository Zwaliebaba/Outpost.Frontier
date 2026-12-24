//! The commodity-by-base price table of the NeuroNet inventory
//! (`commodity_by_base.cpp`, the factory class "NN_CommodityByBase"): one
//! line per known base with the selected commodity's price there, whether
//! the base sells it, the base's and its system's names, sortable by
//! column, 13 lines at a time under a scroll bar.
//!
//! The own inventory's trade-route button makes it (`NN_Inventory`'s
//! 0x26 on `TradeRouteButton`: `NnMainButtonOnModalOpen`, then
//! `WinFactoryCreate("NN_CommodityByBase", "NN_CommodityByBase", 0,
//! archetype)`, no parent): [`open`].
//!
//! The port: the three tables (`BuildCommodityByBaseRows` over the game
//! data and the player's visit flags: [`build_rows`];
//! `SortCommodityByBaseRows`: [`sort_rows`]), `IsCommodityByBaseListedName`,
//! the construction and `Create`, `RefreshRows`, `SetProperty`'s scroll,
//! sort, close and row clicks, `Update`'s colours and closes, `OnEvent`'s
//! close. A row click's `NavMapRequestFocus` waits for the bar, which opens
//! the navigation map on it.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use game_sim::data::config::GameData;
use neuron_client::ui::children::{
    ButtonInit, TextInit, create_button_control, create_text_control, create_ui_scroll,
};
use neuron_client::ui::control::{WinControl, base, cursor_ray_inline};
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::pulse::palette;
use neuron_client::ui::tree::{DrawHost, NodeId, Payload, Property, Ui, Widget};
use neuron_core::catalog::TextCatalogs;
use neuron_core::math::{Matrix, Vector};

use super::arrival_text::{char_upper, ids_text};
use super::news::delete_self;
use super::repair::format_grouped_number;

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_CommodityByBase";
const CLASS_NAME: &str = "NN_CommodityByBase";

/// The visible lines.
pub const LINES: usize = 13;

const WINDOW_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\CHAR_infowindow.cmp";
const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\x.3db";
const SELECT_SOUND: &[u8] = b"ui_select_item";

/// The event the window registers: 0xf (`USER_CANCEL`), which closes it.
pub const EVENT_CANCEL: u32 = 0xf;
/// The command the close button posts (`HudPostCommand(0x66, 0)`).
pub const COMMAND_CLOSED: u32 = 0x66;

/// The scratch buffers' capacity (`G_NnTextScratchCapacity`).
const SCRATCH_CHARS: usize = 0x1000;

/// `L"???"`, every name lookup's miss.
const UNKNOWN_NAME: &str = "???";

/// The title's ids, " - " and the commodity's name follow.
const IDS_TITLE: u32 = 0x3d5;
/// The "sells" column: yes and no.
const IDS_SELLS: u32 = 0x3d9;
const IDS_DOES_NOT_SELL: u32 = 0x3da;

fn bits(b: u32) -> f32 {
    f32::from_bits(b)
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// `IsCommodityByBaseListedName`: false for ids 0 and the ten base-name
/// ids the table never lists.
#[must_use]
pub fn is_listed_name(ids: i32) -> bool {
    !matches!(
        ids,
        0x3fc27
            | 0x3fc2e
            | 0x3fc28
            | 0xeb41
            | 0
            | 0xeb3f
            | 0x300ea
            | 0x30052
            | 0x3009c
            | 0x3009d
            | 0x300bf
    )
}

/// One row (`FCommodityByBaseRow`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Row {
    /// The base's space object (the key of the player's visit map).
    pub space_object: u32,
    /// `ftol` of the market price, or of the good's price.
    pub price: i32,
    /// The base sells the good.
    pub base_sells: bool,
}

/// The three tables (`G_CommodityByBaseRows`, `G_CommodityByBaseBaseNames`,
/// `G_CommodityByBaseSystemNames`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub rows: Vec<Row>,
    pub base_names: BTreeMap<u32, Vec<u16>>,
    pub system_names: BTreeMap<u32, Vec<u16>>,
}

impl Table {
    /// The base's name under `space_object`, or "???".
    #[must_use]
    pub fn base_name(&self, space_object: u32) -> Vec<u16> {
        name_or_unknown(&self.base_names, space_object)
    }

    /// The system's name under `space_object`, or "???".
    #[must_use]
    pub fn system_name(&self, space_object: u32) -> Vec<u16> {
        name_or_unknown(&self.system_names, space_object)
    }
}

fn name_or_unknown(names: &BTreeMap<u32, Vec<u16>>, key: u32) -> Vec<u16> {
    names
        .get(&key)
        .cloned()
        .unwrap_or_else(|| UNKNOWN_NAME.encode_utf16().collect())
}

/// `_wcsicmp` in the "C" locale: `A`..`Z` folded to lower case, the units
/// compared unsigned.
fn wcsicmp(a: &[u16], b: &[u16]) -> Ordering {
    let fold = |u: u16| {
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&u) {
            u + 0x20
        } else {
            u
        }
    };
    let mut ia = a.iter().copied().map(fold);
    let mut ib = b.iter().copied().map(fold);
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x != y => return x.cmp(&y),
            _ => {}
        }
    }
}

/// `AppendCommodityTradeReport`'s lines over `table`, already sorted by
/// price (`SortCommodityByBaseRows(1)`): each row as a line break, the
/// price with the ids 0x2140 prefix, a space, the base's and the system's
/// names (or "???") joined by ", ", ids 0x3e5 when the base sells the good
/// and ids 0x3dd on the first row.
#[must_use]
pub fn trade_report_lines(table: &Table, catalogs: Option<&TextCatalogs>) -> Vec<Vec<u16>> {
    let ids_text = |ids: u32| {
        let mut buffer = vec![0u16; 0x1000];
        let n = catalogs.map_or(0, |c| c.string_with_card_fallback_into(ids, &mut buffer));
        buffer.truncate(n);
        buffer
    };
    let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    table
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let mut line = units("\n");
            line.extend(super::repair::format_grouped_number_in(
                catalogs, row.price, -1,
            ));
            line.extend(units(" "));
            line.extend(table.base_name(row.space_object));
            line.extend(units(", "));
            line.extend(table.system_name(row.space_object));
            if row.base_sells {
                line.extend(ids_text(0x3e5));
            }
            if index == 0 {
                line.extend(ids_text(0x3dd));
            }
            line
        })
        .collect()
}

/// `BuildCommodityByBaseRows(arch_id)`: one row for every base of the
/// universe (in id order) with a space object, a system and a listed name,
/// whose space object the player knows (`visit_flags(space_object)` ORed
/// with the base's own visit byte has bit 4), with the good's price there:
/// the market entry's (sold unless its maximum inventory is 0), else the
/// good list's price (not sold), else 0 and sold. The names under the
/// space object, each the first time it is seen.
pub fn build_rows(
    data: &GameData,
    catalogs: Option<&TextCatalogs>,
    arch_id: u32,
    visit_flags: &dyn Fn(u32) -> u8,
) -> Table {
    let mut table = Table::default();
    let good_id = data.goods.arch_to_good(arch_id);
    for base in data.universe.bases.values() {
        let space_object = base.space_object;
        let Some(system) = data.universe.systems.get(&base.system) else {
            continue;
        };
        if space_object == 0 {
            continue;
        }
        if !is_listed_name(base.strid_name) {
            continue;
        }
        let visit = visit_flags(space_object) | base.space_object_visit;
        if visit & 4 == 0 {
            continue;
        }
        table.system_names.entry(space_object).or_insert_with(|| {
            ids_text(catalogs, system.strid_name.cast_unsigned(), SCRATCH_CHARS)
        });
        table
            .base_names
            .entry(space_object)
            .or_insert_with(|| ids_text(catalogs, base.strid_name.cast_unsigned(), SCRATCH_CHARS));
        let Some(base_data) = data.bases.base(base.nickname_id) else {
            continue;
        };
        let (price, base_sells) = match base_data.market.get(&good_id) {
            Some(entry) => (
                neuron_core::num::trunc_to_i32(f64::from(entry.price)),
                entry.max_inventory != 0,
            ),
            None => match data.goods.find_by_archetype(arch_id) {
                Some(good) => (neuron_core::num::trunc_to_i32(f64::from(good.price)), false),
                None => (0, true),
            },
        };
        table.rows.push(Row {
            space_object,
            price,
            base_sells,
        });
    }
    table
}

/// `SortCommodityByBaseRows(column)`: bubble passes over neighbours until
/// one swaps nothing. 1: price, highest first, then base name; 2: base
/// name; 3: system name, then price, then base name; 4: selling bases
/// first, then price. Any other column leaves the rows.
pub fn sort_rows(table: &mut Table, column: i32) {
    if !(1..=4).contains(&column) || table.rows.len() < 2 {
        return;
    }
    let by_name = |t: &Table, a: &Row, b: &Row| {
        wcsicmp(&t.base_name(a.space_object), &t.base_name(b.space_object)) == Ordering::Greater
    };
    loop {
        let mut sorted = true;
        for index in 0..table.rows.len() - 1 {
            let (a, b) = (table.rows[index], table.rows[index + 1]);
            let swap = match column {
                2 => by_name(table, &a, &b),
                1 => match a.price.cmp(&b.price) {
                    Ordering::Greater => false,
                    Ordering::Less => true,
                    Ordering::Equal => by_name(table, &a, &b),
                },
                3 => match wcsicmp(
                    &table.system_name(a.space_object),
                    &table.system_name(b.space_object),
                ) {
                    Ordering::Greater => true,
                    Ordering::Less => false,
                    Ordering::Equal => match a.price.cmp(&b.price) {
                        Ordering::Greater => false,
                        Ordering::Less => true,
                        Ordering::Equal => by_name(table, &a, &b),
                    },
                },
                _ => {
                    if a.base_sells && !b.base_sells {
                        false
                    } else if !a.base_sells && b.base_sells {
                        true
                    } else {
                        a.price < b.price
                    }
                }
            };
            if swap {
                table.rows.swap(index, index + 1);
                sorted = false;
            }
        }
        if sorted {
            return;
        }
    }
}

/// What the window reads.
#[derive(Clone, Debug, Default)]
pub struct CommodityByBaseInput {
    /// `Create`'s data: the commodity's archetype.
    pub arch_id: u32,
    /// The equipment archetype's name ids (`Archetype::GetEquipment(arch_id)
    /// ->IdsName`), `None` for archetype 0 or no equipment.
    pub equipment_name_ids: Option<i32>,
    /// The tables `Create` builds ([`build_rows`]), unsorted.
    pub table: Table,
}

/// One visible line's four text controls.
#[derive(Clone, Copy, Debug, Default)]
pub struct LineControls {
    pub price: Option<NodeId>,
    pub buy_sell: Option<NodeId>,
    pub base: Option<NodeId>,
    pub system: Option<NodeId>,
}

impl LineControls {
    fn all(&self) -> [Option<NodeId>; 4] {
        [self.base, self.price, self.system, self.buy_sell]
    }
}

/// The window (`NnCommodityByBase`'s `WinControl` face and its state).
#[derive(Default)]
pub struct NnCommodityByBase {
    pub control: WinControl,
    pub input: CommodityByBaseInput,
    /// `+0x330`.
    pub arch_id: u32,
    pub close_button: Option<NodeId>,
    pub price_title: Option<NodeId>,
    pub base_title: Option<NodeId>,
    pub system_title: Option<NodeId>,
    pub buy_sell_title: Option<NodeId>,
    pub scroll: Option<NodeId>,
    /// `+0x34c`, 0 none.
    pub sort_column: i32,
    /// `+0x350`.
    pub first_row: i32,
    pub lines: [LineControls; LINES],
    /// The tables (the reference's globals).
    pub table: Table,
}

#[derive(Default)]
struct Made {
    close_button: Option<NodeId>,
    titles: [Option<NodeId>; 4],
    lines: [LineControls; LINES],
    scroll: Option<NodeId>,
}

#[allow(clippy::too_many_arguments)]
fn text(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    style: &[u8],
    position: Vector,
    width: f32,
    ids: u32,
    corner_anchor: bool,
) -> Option<NodeId> {
    create_text_control(
        ui,
        id,
        name,
        &TextInit {
            style: Some(style),
            position,
            width,
            height: bits(0x3cf5_c28f),
            ids,
            justification: 0,
            corner_anchor,
            ..TextInit::default()
        },
    )
}

/// The control's own hit test (slot 4) with `ray`.
fn hit(ui: &mut Ui, node: NodeId, ray: Vector) -> bool {
    ui.with_widget(node, false, |w, ui| w.hit_test(ui, node, ray))
}

fn prop(ui: &mut Ui, node: Option<NodeId>, property: Property<'_>) {
    if let Some(n) = node {
        ui.property(n, property);
    }
}

/// The columns' x and widths: price, buy/sell, base, system.
const PRICE_X: u32 = 0xbec7_ae14;
const BUY_SELL_X: u32 = 0xbe8b_4396;
const BASE_X: u32 = 0xbdca_c083;
const SYSTEM_X: u32 = 0x3e34_3958;
const NARROW: u32 = 0x3dcc_cccd;
const BASE_WIDTH: u32 = 0x3e85_1eb8;
const SYSTEM_WIDTH: u32 = 0x3e4c_cccd;

impl NnCommodityByBase {
    /// `NN_CommodityByBase::NN_CommodityByBase` with its input.
    #[must_use]
    pub fn new(input: CommodityByBaseInput) -> Self {
        Self {
            input,
            ..Self::default()
        }
    }

    /// `Create`'s controls: the title, the close button, the four column
    /// titles, 13 lines and the scroll bar; each title and line control
    /// gets `SetProperty(0x24, 1, 0)`.
    fn build(ui: &mut Ui, id: NodeId, title_text: &[u16]) -> Made {
        let mut made = Made::default();
        let title = create_text_control(
            ui,
            id,
            b"CommodityByBaseTitle",
            &TextInit {
                style: Some(b"PageHeader"),
                position: v(bits(0xbed5_8106), bits(0x3e84_1893), 0.0),
                width: bits(0x3f56_45a2),
                height: bits(0x3d75_c28f),
                ids: 0,
                justification: 1,
                tooltip: 0,
                corner_anchor: true,
                ..TextInit::default()
            },
        );
        prop(ui, title, Property::SetText(Some(title_text)));
        made.close_button = create_button_control(
            ui,
            id,
            b"CommodityByBaseCloseButton",
            Some(CLOSE_MESH),
            &ButtonInit {
                sound: Some(SELECT_SOUND),
                position: v(bits(0x3ecd_4fdf), bits(0x3e72_b021), 0.0),
                half_extents: v(bits(0x3c93_74bc), bits(0x3c93_74bc), 0.0),
                tooltip: 0x409,
                ..ButtonInit::default()
            },
        );
        let title_y = bits(0x3e42_8f5c);
        let titles: [(&[u8], u32, u32, u32); 4] = [
            (b"CommodityByBasePriceTitle", PRICE_X, NARROW, 0x3d6),
            (b"CommodityByBaseBaseTitle", BASE_X, BASE_WIDTH, 0x3cc),
            (b"CommodityByBaseSystemTitle", SYSTEM_X, SYSTEM_WIDTH, 0x3cd),
            (b"CommodityByBaseBuySellTitle", BUY_SELL_X, NARROW, 0x3d8),
        ];
        for (slot, (name, x, width, ids)) in titles.into_iter().enumerate() {
            let t = text(
                ui,
                id,
                name,
                b"SubHeader",
                v(bits(x), title_y, 0.0),
                bits(width),
                ids,
                true,
            );
            prop(ui, t, Property::Other(0x24, 1, 0));
            made.titles[slot] = t;
        }
        let top = bits(0x3e1c_ac08);
        let step = bits(0x3cf5_c28f);
        for (line, slot) in made.lines.iter_mut().enumerate() {
            let y = (f64::from(top) - line as f64 * f64::from(step)) as f32;
            let mut make = |name: String, x: u32, width: u32| {
                let t = text(
                    ui,
                    id,
                    name.as_bytes(),
                    b"ItemName",
                    v(bits(x), y, 0.0),
                    bits(width),
                    0,
                    true,
                );
                prop(ui, t, Property::Other(0x24, 1, 0));
                t
            };
            let controls = LineControls {
                price: make(format!("CommodityByBasePrice{line}"), PRICE_X, NARROW),
                buy_sell: make(format!("CommodityByBuySellPrice{line}"), BUY_SELL_X, NARROW),
                base: make(format!("CommodityByBaseBase{line}"), BASE_X, BASE_WIDTH),
                system: make(
                    format!("CommodityByBaseSystem{line}"),
                    SYSTEM_X,
                    SYSTEM_WIDTH,
                ),
            };
            *slot = controls;
        }
        made.scroll = create_ui_scroll(
            ui,
            id,
            b"CommodityByBaseScroll",
            v(bits(0x3ec8_3127), bits(0x3e6d_9168), bits(0xbfa4_dd2f)),
            bits(0x3c9b_a5e3),
            bits(0x3ecf_df3b),
            0,
            5,
            3,
            false,
        );
        made
    }

    /// The title: ids 0x3d5, then " - " and the equipment's name, upper
    /// case.
    fn title_text(&self, ui: &Ui) -> Vec<u16> {
        let catalogs = ui.catalogs.as_deref();
        let mut out = ids_text(catalogs, IDS_TITLE, SCRATCH_CHARS);
        if self.arch_id != 0
            && let Some(ids) = self.input.equipment_name_ids
        {
            out.extend(" - ".encode_utf16());
            out.extend(ids_text(catalogs, ids.cast_unsigned(), SCRATCH_CHARS));
        }
        char_upper(&out)
    }

    /// `RefreshRows`: line `i` shows row `first_row + i`, past the end all
    /// four hidden (`Flags & 0xfc`); shown (`| 3`) with the price, the
    /// "sells" ids, the base's and the system's names. The scroll bar
    /// hidden while the rows fit, else shown with the range `(0, count -
    /// 13 + 2)`.
    pub fn refresh_rows(&self, ui: &mut Ui) {
        let count = self.table.rows.len() as i32;
        for (line, controls) in self.lines.iter().enumerate() {
            let row = self.first_row + line as i32;
            if row >= count {
                for c in controls.all() {
                    if let Some(n) = c.and_then(|c| ui.node_mut(c)) {
                        n.flags &= 0xfc;
                    }
                }
                continue;
            }
            for c in controls.all() {
                if let Some(n) = c.and_then(|c| ui.node_mut(c)) {
                    n.flags |= 3;
                }
            }
            let Some(&data) = usize::try_from(row)
                .ok()
                .and_then(|r| self.table.rows.get(r))
            else {
                continue;
            };
            let price = format_grouped_number(ui, data.price, -1);
            prop(ui, controls.price, Property::SetText(Some(&price)));
            let ids = if data.base_sells {
                IDS_SELLS
            } else {
                IDS_DOES_NOT_SELL
            };
            prop(
                ui,
                controls.buy_sell,
                Property::Other(0x1e, ids as usize, 0),
            );
            let base = self.table.base_name(data.space_object);
            prop(ui, controls.base, Property::SetText(Some(&base)));
            let system = self.table.system_name(data.space_object);
            prop(ui, controls.system, Property::SetText(Some(&system)));
        }
        let extra = count - LINES as i32;
        if extra <= 0 {
            prop(ui, self.scroll, Property::Inactive(true));
            if let Some(n) = self.scroll.and_then(|s| ui.node_mut(s)) {
                n.flags &= 0xfd;
            }
            return;
        }
        prop(ui, self.scroll, Property::Inactive(false));
        if let Some(n) = self.scroll.and_then(|s| ui.node_mut(s)) {
            n.flags |= 2;
        }
        prop(ui, self.scroll, Property::ScrollRange(0, extra + 2));
    }

    fn titles(&self) -> [Option<NodeId>; 4] {
        [
            self.price_title,
            self.base_title,
            self.system_title,
            self.buy_sell_title,
        ]
    }

    /// `CommodityByBaseMustClose`: in a base a service's window or a moving
    /// navigation bar, in space no player's ship; a mission message, trade
    /// or scanner window, an open panel of the NeuroNet bar, a NeuroNet
    /// screen, the server's tick held, the letterbox, the cursor hidden.
    fn must_close(ui: &mut Ui) -> bool {
        if ui.services.docked() {
            if crate::base::nav_services::has_service_window(ui)
                || crate::base::nav_services::bar_is_animating(ui)
            {
                return true;
            }
        } else if !ui.services.player_ship() {
            return true;
        }
        for name in [
            b"NeuroNetMissionMessage".as_slice(),
            b"NN_Trade",
            b"NN_Scanner",
        ] {
            if ui.find_by_name(name).is_some() {
                return true;
            }
        }
        let bar = ui.find_by_name(super::main_button::CLASS);
        super::main_button::has_active_panel(ui, bar)
            || ui.services.nn_screen_up()
            || ui.services.server_tick_paused()
            || ui.services.letterbox_visible()
            || !ui.cursor_drawn
    }

    /// `Update`'s colours: each visible column title idle, the sorted
    /// column's amber, one under the cursor the pulse; each visible line
    /// (tested on its base name) idle or, under the cursor, the pulse.
    fn colour(&self, ui: &mut Ui) {
        let ray = cursor_ray_inline(ui);
        let visible = |ui: &Ui, n: NodeId| ui.node(n).is_some_and(|n| n.flags & 1 != 0);
        for (column, title) in (1..).zip(self.titles()) {
            let Some(t) = title else { continue };
            if !visible(ui, t) {
                continue;
            }
            let colour = if self.sort_column == column {
                palette::AMBER
            } else if hit(ui, t, ray) {
                ui.pulse.blend()
            } else {
                palette::IDLE
            };
            ui.property(t, Property::Colour(colour.to_le_bytes(), true));
        }
        for controls in &self.lines {
            let Some(b) = controls.base else { continue };
            if !visible(ui, b) {
                continue;
            }
            let hit = [
                controls.base,
                controls.buy_sell,
                controls.price,
                controls.system,
            ]
            .into_iter()
            .flatten()
            .any(|c| hit(ui, c, ray));
            let colour = if hit { ui.pulse.blend() } else { palette::IDLE };
            for c in [
                controls.base,
                controls.buy_sell,
                controls.price,
                controls.system,
            ] {
                prop(ui, c, Property::Colour(colour.to_le_bytes(), true));
            }
        }
    }
}

impl Widget for NnCommodityByBase {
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
    /// `NN_CommodityByBase::Create`: the archetype, first row 0, no sort
    /// column; the mesh and its half extents; the controls; the tables
    /// sorted by price and shown; event 0xf; the offset {0, 0.076, -1.288}
    /// at its position; then `Win3D::Create` with the window's parent.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        self.arch_id = self.input.arch_id;
        self.first_row = 0;
        self.sort_column = 0;
        let _ = base::set_mesh(ui, id, &mut self.control, WINDOW_MESH, b"");
        let _ = self.control.half_extents_from_mesh();
        let title = self.title_text(ui);
        let mut made = Made::default();
        ui.lend(id, self, |ui| made = Self::build(ui, id, &title));
        self.close_button = made.close_button;
        [
            self.price_title,
            self.base_title,
            self.system_title,
            self.buy_sell_title,
        ] = made.titles;
        self.lines = made.lines;
        self.scroll = made.scroll;
        self.table = self.input.table.clone();
        if self.sort_column != 1 {
            self.sort_column = 1;
            sort_rows(&mut self.table, 1);
        }
        self.refresh_rows(ui);
        ui.services.register_event(id, EVENT_CANCEL);
        base::set_offset(ui, id, self, v(0.0, bits(0x3d9b_a5e3), bits(0xbfa4_dd2f)));
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        self.set_position(ui, id, position);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: `Event::Handler`'s (the registration dropped), then
    /// `WinControl`'s.
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        ui.services.unregister_event(id, EVENT_CANCEL);
        base::on_delete(ui, id, &mut self.control);
    }
    /// `NN_CommodityByBase::Update`: closed when it may not stand, else the
    /// children updated and the colours.
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if Self::must_close(ui) {
            ui.lend(id, self, |ui| delete_self(ui, id));
            return;
        }
        ui.base_update(id);
        self.colour(ui);
    }
    /// `NN_CommodityByBase` has no `Draw` of its own: `WinControl::Draw`,
    /// the table's frame mesh `Create` set (`commodity_by_base.cpp:394`),
    /// then the children.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        base::draw(ui, id, &self.control, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `NN_CommodityByBase::SetProperty`: the scroll bar's 0x3e moves the
    /// first row; a click (0x26, or 0x3e from another control) on the
    /// close button closes and posts 0x66, on a column title sorts by it
    /// (answering 0), on a line's control closes and makes the row's space
    /// object the navigation map's pending focus (`NavMapRequestFocus`).
    /// Anything else answers 0.
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        let from = match property {
            Property::ScrollChanged(from, value) => {
                if Some(from) == self.scroll {
                    self.first_row = value;
                    self.refresh_rows(ui);
                    return 1;
                }
                from
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } => from,
            _ => return 0,
        };
        if Some(from) == self.close_button {
            ui.lend(id, self, |ui| delete_self(ui, id));
            ui.post_command(COMMAND_CLOSED);
            return 1;
        }
        if let Some(column) = (1..)
            .zip(self.titles())
            .find(|&(_, t)| t == Some(from))
            .map(|(c, _)| c)
        {
            if self.sort_column != column {
                self.sort_column = column;
                sort_rows(&mut self.table, column);
            }
            self.refresh_rows(ui);
            return 0;
        }
        if let Some(line) = self
            .lines
            .iter()
            .position(|controls| controls.all().contains(&Some(from)))
        {
            // The row's space object, read before the close; then it becomes
            // the navigation map's pending focus (`NavMapRequestFocus(id, 0)`,
            // which the client resolves).
            let object = usize::try_from(self.first_row + line as i32)
                .ok()
                .and_then(|row| self.table.rows.get(row))
                .map(|row| row.space_object);
            ui.lend(id, self, |ui| delete_self(ui, id));
            if let Some(object) = object {
                ui.request(crate::client::ClientRequest::NavMapRequestFocus(object));
            }
            return 1;
        }
        0
    }
}

/// `WINFACTORY<NN_CommodityByBase>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || {
        Box::new(NnCommodityByBase::new(CommodityByBaseInput::default()))
    });
}

/// `WinFactoryCreate("NN_CommodityByBase", "NN_CommodityByBase", 0,
/// archetype)`: the window made with no parent, reading `input`.
pub fn open(ui: &mut Ui, input: CommodityByBaseInput) -> Option<NodeId> {
    let id = ui.create(
        Box::new(NnCommodityByBase::new(input)),
        Some(CLASS_NAME),
        None,
        &mut Payload::None,
    )?;
    if let Some(n) = ui.node_mut(id) {
        n.set_name(Some(CLASS));
    }
    Some(id)
}

/// `NN_CommodityByBase::OnEvent` (the `Event::Handler` face): nothing
/// while the mouse pick is blocked (`pick_blocked`), else 0xf closes the
/// window; any other event is not taken.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32, pick_blocked: bool) -> bool {
    if pick_blocked || msg != EVENT_CANCEL {
        return false;
    }
    delete_self(ui, id);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(rows: &[(u32, i32, bool, &str, &str)]) -> Table {
        let mut t = Table::default();
        for &(id, price, sells, base, system) in rows {
            t.rows.push(Row {
                space_object: id,
                price,
                base_sells: sells,
            });
            t.base_names.insert(id, base.encode_utf16().collect());
            t.system_names.insert(id, system.encode_utf16().collect());
        }
        t
    }

    fn order(t: &Table) -> Vec<u32> {
        t.rows.iter().map(|r| r.space_object).collect()
    }

    /// A line's click closes the window and makes the row's space object
    /// the navigation map's pending focus (`NavMapRequestFocus(id, 0)`).
    #[test]
    fn a_line_click_asks_for_the_rows_focus() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        register(&mut ui.factory);
        let mut table = Table::default();
        for space_object in [0x11, 0x22] {
            table.rows.push(Row {
                space_object,
                ..Row::default()
            });
        }
        let id = open(
            &mut ui,
            CommodityByBaseInput {
                table,
                ..CommodityByBaseInput::default()
            },
        )
        .expect("the window");
        let line = ui
            .widget::<NnCommodityByBase>(id)
            .and_then(|w| w.lines[1].base)
            .expect("line 1");
        ui.property(
            id,
            Property::FromChild {
                msg: 0x26,
                from: line,
                value: 0,
            },
        );
        let mut asked = Vec::new();
        ui.drain_requests(&mut |_, r| {
            if let Ok(r) = r.downcast::<crate::client::ClientRequest>()
                && let crate::client::ClientRequest::NavMapRequestFocus(object) = *r
            {
                asked.push(object);
            }
        });
        assert_eq!(asked, [0x22]);
    }

    /// The client as the window's closes ask it.
    #[derive(Clone, Default)]
    struct Client(std::rc::Rc<std::cell::Cell<(bool, bool, bool)>>);

    impl neuron_client::ui::services::UiServices for Client {
        fn docked(&mut self) -> bool {
            self.0.get().0
        }
        fn player_ship(&mut self) -> bool {
            self.0.get().1
        }
        fn nn_screen_up(&mut self) -> bool {
            self.0.get().2
        }
    }

    /// PT174: the table goes when a service of the base opens, with a panel
    /// of the NeuroNet bar and with a NeuroNet screen.
    #[test]
    fn the_table_closes_for_another_window() {
        let mut ui = Ui::new(neuron_client::ui::widescreen::Surface::new(1024, 768));
        neuron_client::ui::controls::register(&mut ui.factory);
        crate::neuronet::register(&mut ui.factory);
        crate::base::nav_bar::register(&mut ui.factory);
        ui.cursor_drawn = true;
        let client = Client::default();
        ui.services = Box::new(client.clone());
        let stays = |ui: &mut Ui| {
            let id = open(ui, CommodityByBaseInput::default()).expect("the window");
            ui.with_widget(id, (), |w, ui| w.update(ui, id));
            let stays = ui.contains(id);
            if stays {
                ui.delete_tree(id);
            }
            stays
        };
        client.0.set((true, false, false));
        assert!(stays(&mut ui), "docked");
        client.0.set((true, false, true));
        assert!(!stays(&mut ui), "a NeuroNet screen");
        client.0.set((false, false, false));
        assert!(!stays(&mut ui), "in space without a ship");
        client.0.set((true, false, false));
        let bar = crate::base::nav_bar::ensure(&mut ui).expect("the bar");
        let slide = |ui: &mut Ui, on: bool| {
            let nav = ui.widget_mut::<crate::base::nav_bar::NavBar>(bar);
            nav.unwrap().mover.active = on;
        };
        slide(&mut ui, true);
        assert!(!stays(&mut ui), "the bar moves");
        slide(&mut ui, false);
        let repair = crate::neuronet::repair::open(&mut ui).expect("the repair window");
        assert!(!stays(&mut ui), "a service's window");
        ui.delete_tree(repair);
        assert!(stays(&mut ui));
        let mut main = None;
        super::super::main_button::system_init(&mut ui, &mut main, true, true);
        let main = main.expect("the NeuroNet bar");
        assert!(stays(&mut ui));
        let button = ui.children(main).first().copied();
        let panel = ui.widget_mut::<super::super::main_button::NnMainButton>(main);
        panel.unwrap().open_button = button;
        assert!(!stays(&mut ui), "an open panel");
    }

    #[test]
    fn the_listed_names_leave_out_the_eleven() {
        for ids in [
            0, 0x3fc27, 0x3fc2e, 0x3fc28, 0xeb41, 0xeb3f, 0x300ea, 0x30052, 0x3009c, 0x3009d,
            0x300bf,
        ] {
            assert!(!is_listed_name(ids), "{ids:#x}");
        }
        assert!(is_listed_name(1));
    }

    #[test]
    fn the_sorts_follow_the_reference() {
        let rows = [
            (1, 10, false, "beta", "Zeta"),
            (2, 30, true, "Alpha", "zeta"),
            (3, 30, false, "alpha2", "Eta"),
            (4, 5, true, "Gamma", "eta"),
        ];
        let mut t = table(&rows);
        sort_rows(&mut t, 1);
        assert_eq!(order(&t), [2, 3, 1, 4]);
        sort_rows(&mut t, 2);
        assert_eq!(order(&t), [2, 3, 1, 4]);
        sort_rows(&mut t, 3);
        assert_eq!(order(&t), [3, 4, 2, 1]);
        sort_rows(&mut t, 4);
        assert_eq!(order(&t), [2, 4, 3, 1]);
        let before = order(&t);
        sort_rows(&mut t, 5);
        assert_eq!(order(&t), before);
    }

    #[test]
    fn a_missing_name_reads_unknown() {
        let t = Table::default();
        assert_eq!(t.base_name(7), "???".encode_utf16().collect::<Vec<_>>());
    }

    /// The trade report's lines: a line break, the price, the base's and
    /// the system's names ("???" when unnamed), without catalogs no ids
    /// texts.
    #[test]
    fn the_trade_report_lists_each_row() {
        let mut table = Table {
            rows: vec![
                Row {
                    space_object: 1,
                    price: 1250,
                    base_sells: true,
                },
                Row {
                    space_object: 2,
                    price: 7,
                    base_sells: false,
                },
            ],
            ..Table::default()
        };
        table.base_names.insert(1, "Base".encode_utf16().collect());
        table.system_names.insert(1, "Sys".encode_utf16().collect());
        let lines = trade_report_lines(&table, None);
        let text: Vec<String> = lines.iter().map(|l| String::from_utf16_lossy(l)).collect();
        assert_eq!(text, ["\n1,250 Base, Sys", "\n7 ???, ???"]);
    }
}
