//! The repair window of a base (`nn_repair.cpp`, the factory class
//! "NN_Repair"): nine rows over the list of what the player can have
//! repaired (the hull, the damaged collision groups and the damaged
//! equipment), each with a check box, an icon, its name, its price and a
//! health bar; the checked rows' total is charged by the OK button.
//!
//! The navigation bar's repair tab makes it ([`open`]: `WinFactoryCreate`
//! with no parent, placed at (0, 0, -1.1) by property 0x42).
//!
//! The port so far: the construction (`NN_Repair::NN_Repair`, `Create`),
//! `Update` and the list it rebuilds (`PopulateList`, `RefreshRows`,
//! `ShowTotalCost`, `ShowPlayerCash`) over a [`RepairInput`] its owner sets,
//! `Draw`'s state (the OK button against the credits, the row layers, the
//! three frame columns), `SetProperty`'s hover, check box, scroll, move
//! and row and toggle clicks, the closes of the cancel stack (`OnEvent`),
//! the cancel button and property 0x4e, and [`player_needs_repair`]. Left
//! for the NeuroNet's base services (D1140): the close out of the base and
//! the OK button's repair (`DoRepair` and its voice line).

use std::collections::BTreeMap;

use game_sim::data::archetype::equipment::Equipment;
use game_sim::protocol::records::{CollisionGroup, EquipRecord};
use neuron_client::ui::children::{
    ButtonInit, StaticInit, TextInit, WireButtonInit, create_button_control, create_static_control,
    create_text_control, create_toggle_button_control, create_ui_scroll,
    create_wire_button_control,
};
use neuron_client::ui::control::{WinControl, base};
use neuron_client::ui::controls::wire::join_column;
use neuron_client::ui::factory::Factory;
use neuron_client::ui::message::MouseButton;
use neuron_client::ui::tree::{DrawHost, NodeId, PICKABLE, Payload, Property, Ui, Widget};
use neuron_core::math::{Matrix, Vector};
use neuron_core::num::trunc_to_i32;

use super::cargo_bar::{self, CargoBarInit};

/// The factory class and the window's name.
pub const CLASS: &[u8] = b"NN_Repair";
const CLASS_NAME: &str = "NN_Repair";

/// The rows.
pub const ROWS: usize = 9;

const BACKGROUND_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\repair_bakgrnd.cmp";
const CLOSE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\X.3db";
const CHECK_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\check.3db";
/// The icon of a row without one.
pub const BLACK_BOX_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\repairblackbox.3db";
const CHECK_TOGGLE_MESH: &[u8] = b"Interface\\NeuroNet\\Inventory\\checktoggle.3db";
const SELECT_SOUND: &[u8] = b"ui_select_item";

/// The credits line's prefix ("CREDITS $").
pub const IDS_CREDITS: i32 = 0x476;
/// The hull's name, and a collision group's without the ship archetype.
pub const IDS_HULL: i32 = 0x428;
pub const IDS_COLLISION_GROUP: i32 = 0x429;

/// `G_NnPaletteArgb_679bac` (the bytes 3b bf 1d ff), the health bars' two
/// colours.
const PALETTE_ARGB: u32 = 0xff1d_bf3b;

/// What a row repairs (`FRepairItem::Kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepairKind {
    Hull,
    CollisionGroup,
    Equipment,
}

/// One row of the list (`FRepairItem`).
#[derive(Clone, Debug, PartialEq)]
pub struct RepairItem {
    pub kind: RepairKind,
    /// `CollisionGroupDesc::Id` or `EquipDesc::Id`, 0 for the hull.
    pub id: u16,
    pub name_ids: i32,
    /// Credits.
    pub cost: i32,
    /// `ftol(health * 100)`.
    pub health_percent: i32,
    /// Equipment only.
    pub icon_mesh: Option<Vec<u8>>,
    pub icon_material: Option<Vec<u8>>,
    pub selected: bool,
}

/// A collision group of the player's ship (`CollisionGroupDesc`) with what
/// the ship archetype says of it (`Ship::get_group_by_id`: the name of its
/// type through `HudCollisionGroupTypeIds`, its hit points).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepairGroup {
    pub id: u16,
    pub health: f32,
    pub name_ids: i32,
    pub hit_points: f32,
}

/// An item of the player's equipment (`EquipDesc`) with what the game data
/// says of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RepairEquipment {
    pub id: u16,
    pub health: f32,
    pub count: i32,
    /// `ShipViewEquipmentHpClass`: class 1 is never repaired.
    pub hp_class: i32,
    /// The archetype's `ids_name`; `None` for an unknown archetype.
    pub ids_name: Option<i32>,
    /// `ClientMarketGetPrice` at the market of the base the player is in.
    pub price: u32,
    /// The icon: the good's item icon; else its shop model with the
    /// archetype companion's first material; without a good the
    /// archetype's model with that material.
    pub icon_mesh: Option<Vec<u8>>,
    pub icon_material: Option<Vec<u8>>,
}

/// The player's state the window reads (the reference's globals).
#[derive(Clone, Debug, PartialEq)]
pub struct RepairInput {
    /// `GetPlayerCredits`.
    pub credits: i32,
    /// `GetPlayerHealthScale`, the hull's health.
    pub health: f32,
    /// The ship archetype's `HitPts`; `None` without a ship archetype.
    pub ship_hit_points: Option<f32>,
    /// The base's `ShipRepairCost` (`BaseData +0x0c`).
    pub repair_scale: f32,
    pub collision_groups: Vec<RepairGroup>,
    pub equipment: Vec<RepairEquipment>,
    /// `GetPlayerEquipRevision`, `GetPlayerCollisionRevision`.
    pub equip_revision: u32,
    pub collision_revision: u32,
    /// `GetClientLocationCurrentBase() != 0`: the player is in a base.
    pub docked: bool,
}

impl Default for RepairInput {
    /// An undamaged player with no ship, no credits and no equipment.
    fn default() -> Self {
        Self {
            credits: 0,
            health: 1.0,
            ship_hit_points: None,
            repair_scale: 0.0,
            collision_groups: Vec::new(),
            equipment: Vec::new(),
            equip_revision: 0,
            collision_revision: 0,
            docked: true,
        }
    }
}

/// The player's state the window reads, as the client keeps it: the
/// credits, the hull's health and the collision groups (the selected
/// character's record), the equipment and the two revisions, the ship
/// archetype's hit points and its groups' types and hit points, the base's
/// `ShipRepairCost` and the prices at its market, each item's name, hp
/// class and icon (`PopulateList`'s reads).
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn repair_input(
    data: &game_sim::data::config::GameData,
    market: Option<&crate::base::market::ClientMarket>,
    base_id: u32,
    ship_arch: u32,
    credits: u32,
    health: f32,
    groups: &[CollisionGroup],
    equipment: &[EquipRecord],
    revisions: (u32, u32),
) -> RepairInput {
    let ship = data
        .archetypes
        .ships
        .get(&ship_arch)
        .filter(|_| ship_arch != 0);
    let repair_scale = data
        .bases
        .bases
        .iter()
        .find(|b| b.base_id == base_id)
        .map_or(0.0, |b| b.ship_repair_cost);
    let all = &data.archetypes.equipment;
    let string = |c: game_sim::data::string_cache::CacheString| {
        let s = data.strings.get(c);
        (!s.is_empty()).then(|| s.to_vec())
    };
    let first_material =
        |e: &Equipment| e.root.material_paths.first().and_then(|&(p, _)| string(p));
    RepairInput {
        credits: credits.cast_signed(),
        health,
        ship_hit_points: ship.map(|s| s.eq_obj.root.hit_pts),
        repair_scale,
        collision_groups: groups
            .iter()
            .map(|g| {
                let group =
                    ship.and_then(|s| s.eq_obj.collision_groups.iter().find(|c| c.id == g.id));
                RepairGroup {
                    id: g.id,
                    health: g.health,
                    name_ids: group.map_or(0, |c| {
                        crate::hud::target_view::collision_group_type_ids(c.group_type)
                            .cast_signed()
                    }),
                    #[allow(clippy::cast_precision_loss)]
                    hit_points: group.map_or(0.0, |c| c.hit_pts as f32),
                }
            })
            .collect(),
        equipment: equipment
            .iter()
            .map(|r| {
                let arch = all.get(&r.arch_id);
                let good = data.goods.find_by_archetype(r.arch_id);
                let price = match (market, good) {
                    (Some(m), Some(g)) => {
                        trunc_to_i32(f64::from(crate::base::market::price(m, g.id))).cast_unsigned()
                    }
                    _ => 0,
                };
                let (icon_mesh, icon_material) = match (good, arch) {
                    (Some(g), _) => match string(g.item_icon) {
                        Some(icon) => (Some(icon), None),
                        None => (string(g.shop_archetype), arch.and_then(first_material)),
                    },
                    (None, Some(e)) => (string(e.root.da_archetype), first_material(e)),
                    (None, None) => (None, None),
                };
                RepairEquipment {
                    id: r.id,
                    health: r.health,
                    count: r.count,
                    hp_class: equipment_hp_class(r.arch_id, all),
                    ids_name: arch.map(|e| e.root.ids_name),
                    price,
                    icon_mesh,
                    icon_material,
                }
            })
            .collect(),
        equip_revision: revisions.0,
        collision_revision: revisions.1,
        docked: base_id != 0,
    }
}

/// What `DoRepair` asks of the client: the checked items' total, paid
/// (`ReqPlayerSpendCashbaseline`), the hull to full health
/// (`ReqPlayerHullStatusbaseline(1)`), and the ids of the collision groups
/// and items set to full health in copies of the player's lists, which
/// are sent when one changed (`ReqPlayerCollisionGroupsbaseline`,
/// `ReqPlayerEquipmentbaseline`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepairOrder {
    pub total: i32,
    pub hull: bool,
    pub groups: Vec<u16>,
    pub equipment: Vec<u16>,
}

/// `DoRepair`'s server calls for `order` over the player's lists: the
/// total paid, the hull (once per checked hull row), and each list with
/// every entry of a checked id at 1.0, when one did.
#[must_use]
pub fn repair_messages(
    order: &RepairOrder,
    groups: &[CollisionGroup],
    equipment: &[EquipRecord],
) -> Vec<game_sim::protocol::ClientMessage> {
    use game_sim::protocol::ClientMessage;
    use game_sim::protocol::to_server::{
        ReqChangeCash, ReqCollisionGroups, ReqEquipment, ReqHullStatus,
    };
    let mut out = vec![ClientMessage::ReqChangeCash(ReqChangeCash {
        value: order.total.wrapping_neg(),
    })];
    if order.hull {
        out.push(ClientMessage::ReqHullStatus(ReqHullStatus { value: 1.0 }));
    }
    let mut groups = groups.to_vec();
    let mut groups_changed = false;
    for g in &mut groups {
        if order.groups.contains(&g.id) {
            g.health = 1.0;
            groups_changed = true;
        }
    }
    let mut records = crate::receiver::player_equipment::request_records(equipment);
    let mut equipment_changed = false;
    for r in &mut records {
        if order.equipment.contains(&r.id) {
            r.health = 1.0;
            equipment_changed = true;
        }
    }
    if groups_changed {
        out.push(ClientMessage::ReqCollisionGroups(ReqCollisionGroups {
            groups,
        }));
    }
    if equipment_changed {
        out.push(ClientMessage::ReqEquipment(ReqEquipment { records }));
    }
    out
}

/// `(1 - health) * hit points * scale`, truncated (the reference keeps the
/// product on the FPU; the double product truncates the same).
fn damage_cost(health: f32, hit_points: f32, scale: f32) -> i32 {
    trunc_to_i32((1.0 - f64::from(health)) * f64::from(hit_points) * f64::from(scale))
}

/// `ftol(health * 100)`.
fn percent(health: f32) -> i32 {
    trunc_to_i32(f64::from(health) * 100.0)
}

/// The collision groups' test: the health's bits against 1.0's, not the
/// value.
fn is_one_bits(value: f32) -> bool {
    value.to_bits() == 0x3f80_0000
}

/// `PopulateList`'s list.
#[must_use]
pub fn repair_list(input: &RepairInput) -> Vec<RepairItem> {
    let mut items = Vec::new();
    let scale = input.repair_scale;
    let health = input.health;
    let hull_cost = input
        .ship_hit_points
        .map_or(0, |hit_points| damage_cost(health, hit_points, scale));
    // A damaged hull is listed with at least 1 (a negative cost is
    // dropped); an undamaged one only for a positive cost.
    let (add_hull, hull_cost) = if health != 1.0 && hull_cost == 0 {
        (true, 1)
    } else {
        (hull_cost > 0, hull_cost)
    };
    if add_hull {
        items.push(RepairItem {
            kind: RepairKind::Hull,
            id: 0,
            name_ids: IDS_HULL,
            cost: hull_cost,
            health_percent: percent(health),
            icon_mesh: None,
            icon_material: None,
            selected: true,
        });
    }
    for group in &input.collision_groups {
        if is_one_bits(group.health) {
            continue;
        }
        let (name_ids, mut cost) = if input.ship_hit_points.is_some() {
            (
                group.name_ids,
                damage_cost(group.health, group.hit_points, scale),
            )
        } else {
            (IDS_COLLISION_GROUP, 0)
        };
        if cost == 0 {
            cost = 1;
        }
        items.push(RepairItem {
            kind: RepairKind::CollisionGroup,
            id: group.id,
            name_ids,
            cost,
            health_percent: percent(group.health),
            icon_mesh: None,
            icon_material: None,
            selected: true,
        });
    }
    for item in &input.equipment {
        if item.hp_class == 1 {
            continue;
        }
        // 30% of the market price (0.3f widened), scaled by the damage and
        // the count, stored as a float.
        let price1 = item.price.cast_signed();
        let price2 = trunc_to_i32(f64::from(price1.cast_unsigned()) * f64::from(0.3f32));
        let cost_f = (f64::from(price2.cast_unsigned())
            * (1.0 - f64::from(item.health))
            * f64::from(item.count)) as f32;
        let Some(ids_name) = item.ids_name.filter(|&n| n != 0) else {
            continue;
        };
        if item.health == 1.0 {
            continue;
        }
        let mut cost = trunc_to_i32(f64::from(cost_f));
        if cost == 0 {
            cost = 1;
        }
        items.push(RepairItem {
            kind: RepairKind::Equipment,
            id: item.id,
            name_ids: ids_name,
            cost,
            health_percent: percent(item.health),
            icon_mesh: item.icon_mesh.clone(),
            icon_material: item.icon_material.clone(),
            selected: true,
        });
    }
    items
}

/// `NN_Repair::PlayerNeedsRepair`: a damaged hull, a collision group whose
/// health is not exactly 1.0, or a damaged item of any hp class but 1.
#[must_use]
pub fn player_needs_repair(input: &RepairInput) -> bool {
    input.health != 1.0
        || input
            .collision_groups
            .iter()
            .any(|g| !is_one_bits(g.health))
        || input
            .equipment
            .iter()
            .any(|e| e.health != 1.0 && e.hp_class != 1)
}

/// `ShipViewEquipmentHpClass`'s class of an equipment archetype: 0 for an
/// unknown archetype, 1 for hp type 0, 4 for a weapon's (4, 0xa, 0xd), the
/// hp type itself for any other. (The weapon and shield it also hands
/// back are not read here.)
#[must_use]
pub fn equipment_hp_class(arch_id: u32, all: &BTreeMap<u32, Equipment>) -> i32 {
    let Some(equipment) = all.get(&arch_id) else {
        return 0;
    };
    match super::market::hp_type(equipment, all) {
        0 => 1,
        4 | 0xa | 0xd => 4,
        hp => hp.cast_signed(),
    }
}

/// `NN_Repair::PlayerNeedsRepair` over the player's state as the client
/// keeps it: the health scale, the collision group list and the equipment
/// list, with the game's equipment archetypes for the hp classes.
#[must_use]
pub fn player_state_needs_repair(
    health: f32,
    groups: &[CollisionGroup],
    equipment: &[EquipRecord],
    all: &BTreeMap<u32, Equipment>,
) -> bool {
    health != 1.0
        || groups.iter().any(|g| !is_one_bits(g.health))
        || equipment
            .iter()
            .any(|e| e.health != 1.0 && equipment_hp_class(e.arch_id, all) != 1)
}

/// `FormatGroupedNumber(out, value, prefix_ids)`: the prefix's text (0x2140
/// for a negative id, none for 0), then the value in groups of three
/// digits separated by commas; "0" for 0, nothing more for a negative
/// value.
#[must_use]
pub fn format_grouped_number(ui: &Ui, value: i32, prefix_ids: i32) -> Vec<u16> {
    format_grouped_number_in(ui.catalogs.as_deref(), value, prefix_ids)
}

/// [`format_grouped_number`] over the string tables `catalogs`.
#[must_use]
pub fn format_grouped_number_in(
    catalogs: Option<&neuron_core::catalog::TextCatalogs>,
    value: i32,
    prefix_ids: i32,
) -> Vec<u16> {
    let ids = if prefix_ids < 0 {
        Some(0x2140)
    } else if prefix_ids != 0 {
        Some(prefix_ids.cast_unsigned())
    } else {
        None
    };
    let mut out = Vec::new();
    if let (Some(ids), Some(c)) = (ids, catalogs) {
        let mut buffer = [0u16; 0xff];
        let n = c.string_with_card_fallback_into(ids, &mut buffer);
        out.extend_from_slice(&buffer[..n]);
    }
    if value == 0 {
        out.push(u16::from(b'0'));
        return out;
    }
    let mut value = value;
    let mut divisor = 1_000_000;
    let mut started = false;
    loop {
        if value >= divisor || started {
            let group = value / divisor;
            let text = if started {
                format!("{group:03}")
            } else {
                format!("{group}")
            };
            out.extend(text.encode_utf16());
            if divisor > 1 {
                out.push(u16::from(b','));
            }
            value -= group * divisor;
            started = true;
        }
        divisor /= 1000;
        if divisor <= 0 {
            break;
        }
    }
    out
}

/// The window (`NN_Repair`'s `WinControl` face and its state).
pub struct NnRepair {
    pub control: WinControl,
    /// What the window reads of the player; its owner sets it.
    pub input: RepairInput,
    /// `+0x330`.
    pub items: Vec<RepairItem>,
    /// `+0x340`: the item in row 0.
    pub scroll_offset: i32,
    pub ok_button: Option<NodeId>,
    pub cancel_button: Option<NodeId>,
    pub check_boxes: [Option<NodeId>; ROWS],
    pub check_box_frames: [Option<NodeId>; ROWS],
    pub icon_frames: [Option<NodeId>; ROWS],
    pub small_icons: [Option<NodeId>; ROWS],
    pub text_areas: [Option<NodeId>; ROWS],
    pub item_names: [Option<NodeId>; ROWS],
    pub item_prices: [Option<NodeId>; ROWS],
    pub item_damages: [Option<NodeId>; ROWS],
    pub scroll: Option<NodeId>,
    pub toggle_checks: Option<NodeId>,
    pub total_cost: Option<NodeId>,
    pub repair_text: Option<NodeId>,
    pub player_cash: Option<NodeId>,
    pub not_enough_cash: Option<NodeId>,
    /// `+0x484`: the row under the mouse.
    pub hovered: Option<usize>,
    /// `+0x488`, `+0x48c`, `+0x490`: what the list was built from (the
    /// revisions start at -1, the health at -1.0).
    pub equip_revision: u32,
    pub collision_revision: u32,
    pub health_scale: f32,
}

impl Default for NnRepair {
    /// `NN_Repair::NN_Repair`.
    fn default() -> Self {
        Self {
            control: WinControl::default(),
            input: RepairInput::default(),
            items: Vec::new(),
            scroll_offset: 0,
            ok_button: None,
            cancel_button: None,
            check_boxes: [None; ROWS],
            check_box_frames: [None; ROWS],
            icon_frames: [None; ROWS],
            small_icons: [None; ROWS],
            text_areas: [None; ROWS],
            item_names: [None; ROWS],
            item_prices: [None; ROWS],
            item_damages: [None; ROWS],
            scroll: None,
            toggle_checks: None,
            total_cost: None,
            repair_text: None,
            player_cash: None,
            not_enough_cash: None,
            hovered: None,
            equip_revision: u32::MAX,
            collision_revision: u32::MAX,
            health_scale: -1.0,
        }
    }
}

fn prop(ui: &mut Ui, id: Option<NodeId>, property: Property<'_>) {
    if let Some(id) = id {
        ui.property(id, property);
    }
}

fn v(x: f32, y: f32, z: f32) -> Vector {
    Vector::new(x, y, z)
}

/// The children `Create` makes, in its order.
#[derive(Default)]
struct Children {
    ok_button: Option<NodeId>,
    repair_text: Option<NodeId>,
    cancel_button: Option<NodeId>,
    check_boxes: [Option<NodeId>; ROWS],
    check_box_frames: [Option<NodeId>; ROWS],
    icon_frames: [Option<NodeId>; ROWS],
    small_icons: [Option<NodeId>; ROWS],
    text_areas: [Option<NodeId>; ROWS],
    item_names: [Option<NodeId>; ROWS],
    item_prices: [Option<NodeId>; ROWS],
    item_damages: [Option<NodeId>; ROWS],
    scroll: Option<NodeId>,
    toggle_checks: Option<NodeId>,
    player_cash: Option<NodeId>,
    total_cost: Option<NodeId>,
    not_enough_cash: Option<NodeId>,
}

#[allow(clippy::too_many_arguments)]
fn text(
    ui: &mut Ui,
    id: NodeId,
    name: &[u8],
    style: &[u8],
    position: Vector,
    size: (f32, f32),
    ids: u32,
    justification: i32,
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
            ids,
            justification,
            ..TextInit::default()
        },
    )
}

fn wire(ui: &mut Ui, id: NodeId, name: &[u8], position: Vector, half: Vector) -> Option<NodeId> {
    create_wire_button_control(
        ui,
        id,
        name,
        &WireButtonInit {
            sound: Some(SELECT_SOUND),
            position,
            half_extents: half,
            ..WireButtonInit::default()
        },
    )
}

impl Children {
    #[allow(clippy::too_many_lines)]
    fn create(ui: &mut Ui, id: NodeId) -> Self {
        let mut made = Self {
            ok_button: create_wire_button_control(
                ui,
                id,
                b"RepairOkButton",
                &WireButtonInit {
                    sound: Some(b"ui_execute_transaction"),
                    position: v(0.0, -0.204, 0.0),
                    half_extents: v(0.133, 0.026, 0.0),
                    tooltip: 0x438,
                    ..WireButtonInit::default()
                },
            ),
            ..Self::default()
        };
        prop(ui, made.ok_button, Property::Hidden(true));
        made.repair_text = text(
            ui,
            id,
            b"RepairText",
            b"ButtonText",
            v(0.0, -0.216, 0.0),
            (0.265, 0.06),
            0x427,
            1,
        );
        prop(ui, made.repair_text, Property::Hidden(true));
        made.cancel_button = create_button_control(
            ui,
            id,
            b"RepairCancelButton",
            Some(CLOSE_MESH),
            &ButtonInit {
                sound: Some(SELECT_SOUND),
                position: v(0.22, 0.231, 0.0),
                half_extents: v(0.02, 0.02, 0.0),
                tooltip: 0x2148,
                ..ButtonInit::default()
            },
        );
        // Nine rows, 0.0282 apart: the step is the row times 0.0282f
        // stored as a float, and each row coordinate a float constant less
        // the step, stored as a float.
        let small = v(0.014, 0.014, 0.0);
        for row in 0..ROWS {
            let step = (f64::from(row as u8) * f64::from(0.0282f32)) as f32;
            let less = |c: f32| (f64::from(c) - f64::from(step)) as f32;
            let check_y = less(0.14);
            let row_y = less(0.141);
            let damage_y = less(0.13);
            made.check_boxes[row] = create_toggle_button_control(
                ui,
                id,
                format!("RepairCheckBox{row}").as_bytes(),
                Some(CHECK_MESH),
                &ButtonInit {
                    mesh2: Some(BLACK_BOX_MESH),
                    sound: Some(SELECT_SOUND),
                    position: v(-0.215, check_y, 0.0),
                    half_extents: small,
                    no_color_change: 1,
                    tooltip: 0x43a,
                    ..ButtonInit::default()
                },
            );
            made.check_box_frames[row] = wire(
                ui,
                id,
                format!("RepairCheckBoxFrame{row}").as_bytes(),
                v(-0.215, check_y, 0.0),
                small,
            );
            made.icon_frames[row] = wire(
                ui,
                id,
                format!("RepairIconFrames{row}").as_bytes(),
                v(-0.176, row_y, 0.0),
                small,
            );
            let icon = create_static_control(
                ui,
                id,
                format!("RepairSmallIcons{row}").as_bytes(),
                Some(BLACK_BOX_MESH),
                &StaticInit {
                    offset: v(-0.176, row_y, -1.1),
                    half_extents: small,
                    no_wire_render: true,
                    render_to_window: true,
                    no_clear_render: true,
                    force_radius: 0x6e,
                    ..StaticInit::default()
                },
            );
            // Not pickable.
            if let Some(n) = icon.and_then(|i| ui.node_mut(i)) {
                n.flags &= !PICKABLE;
            }
            made.small_icons[row] = icon;
            made.text_areas[row] = wire(
                ui,
                id,
                format!("RepairTextArea{row}").as_bytes(),
                v(0.02, row_y, 0.0),
                v(0.171, 0.014, 0.0),
            );
            made.item_names[row] = text(
                ui,
                id,
                format!("RepairItemName{row}").as_bytes(),
                b"ItemName",
                v(-0.01, row_y, 0.0),
                (0.27, 0.03),
                0x3f6,
                0,
            );
            made.item_prices[row] = text(
                ui,
                id,
                format!("RepairItemPrice{row}").as_bytes(),
                b"ItemName",
                v(0.136, row_y, 0.0),
                (0.105, 0.03),
                0x40e,
                2,
            );
            made.item_damages[row] = cargo_bar::create(
                ui,
                id,
                format!("RepairItemDamage{row}").as_bytes(),
                b"",
                &CargoBarInit {
                    offset: v(-0.176, damage_y, 0.001),
                    half_extents: v(0.014, 0.002, 0.0),
                    horizontal: true,
                    tooltip2_ids: 0x43c,
                    color: PALETTE_ARGB,
                    highlight_color: PALETTE_ARGB,
                    ..CargoBarInit::default()
                },
            );
            prop(
                ui,
                made.item_damages[row],
                Property::Other(0x19, 0x10000, 0),
            );
        }
        made.scroll = create_ui_scroll(
            ui,
            id,
            b"RepairScroll",
            v(0.19, 0.14, -1.0),
            0.018,
            0.23,
            0,
            5,
            9,
            false,
        );
        text(
            ui,
            id,
            b"RepairList",
            b"PageHeader",
            v(0.01, 0.233, 0.0),
            (0.483, 0.03),
            0x4a8,
            1,
        );
        made.toggle_checks = create_button_control(
            ui,
            id,
            b"RepairToggleChecks",
            Some(CHECK_TOGGLE_MESH),
            &ButtonInit {
                sound: Some(SELECT_SOUND),
                position: v(-0.215, -0.13, 0.0),
                half_extents: v(0.02, 0.02, 0.0),
                tooltip: 0x439,
                ..ButtonInit::default()
            },
        );
        made.player_cash = text(
            ui,
            id,
            b"RepairPlayerCash",
            b"Normal",
            v(0.005, 0.192, 0.0),
            (0.488, 0.03),
            0,
            1,
        );
        text(
            ui,
            id,
            b"RepairTotalCostText",
            b"Normal",
            v(-0.067, -0.13, 0.0),
            (0.15, 0.03),
            0x4a9,
            0,
        );
        made.total_cost = text(
            ui,
            id,
            b"RepairTotalCost",
            b"Normal",
            v(0.12, -0.13, 0.0),
            (0.15, 0.03),
            0,
            2,
        );
        made.not_enough_cash = text(
            ui,
            id,
            b"RepairNotEnoughCash",
            b"Normal",
            v(0.005, -0.195, 0.0),
            (0.488, 0.03),
            0x4aa,
            1,
        );
        prop(ui, made.not_enough_cash, Property::Hidden(true));
        made
    }
}

impl NnRepair {
    /// The checked items' cost.
    #[must_use]
    pub fn selected_total(&self) -> i32 {
        self.items
            .iter()
            .filter(|i| i.selected)
            .fold(0i32, |t, i| t.wrapping_add(i.cost))
    }

    /// `DoRepair`: nothing when the checked items cost more than the
    /// player has (a signed compare); else the order asked of the client
    /// ([`crate::client::ClientRequest::Repair`], [`repair_messages`]) and
    /// the credits shown again.
    fn do_repair(&self, ui: &mut Ui) {
        let total = self.selected_total();
        if self.input.credits < total {
            return;
        }
        let mut order = RepairOrder {
            total,
            ..RepairOrder::default()
        };
        for item in self.items.iter().filter(|i| i.selected) {
            match item.kind {
                RepairKind::Hull => order.hull = true,
                RepairKind::CollisionGroup => order.groups.push(item.id),
                RepairKind::Equipment => order.equipment.push(item.id),
            }
        }
        ui.request(crate::client::ClientRequest::Repair(order));
        self.show_player_cash(ui);
    }

    /// `ShowTotalCost`: `%d` of the total into the total's text.
    fn show_total_cost(&self, ui: &mut Ui) {
        let text: Vec<u16> = self.selected_total().to_string().encode_utf16().collect();
        prop(ui, self.total_cost, Property::SetText(Some(&text)));
    }

    /// `ShowPlayerCash`: the credits grouped after the 0x476 prefix.
    fn show_player_cash(&self, ui: &mut Ui) {
        let text = format_grouped_number(ui, self.input.credits, IDS_CREDITS);
        prop(ui, self.player_cash, Property::SetText(Some(&text)));
    }

    /// `PopulateList`: the list and the scroll range (`-1` for an empty
    /// list).
    fn populate_list(&mut self, ui: &mut Ui) {
        self.items = repair_list(&self.input);
        let last = (self.items.len() as i32).wrapping_sub(1);
        prop(ui, self.scroll, Property::ScrollRange(0, last));
    }

    /// `RefreshRows`: the rows from the scroll offset filled, the rest
    /// hidden and cleared.
    fn refresh_rows(&self, ui: &mut Ui) {
        let mut row = 0;
        let mut index = self.scroll_offset;
        while let Some(item) = usize::try_from(index).ok().and_then(|i| self.items.get(i)) {
            prop(ui, self.item_names[row], Property::Inactive(false));
            prop(ui, self.item_prices[row], Property::Inactive(false));
            prop(ui, self.check_boxes[row], Property::Inactive(false));
            prop(ui, self.check_box_frames[row], Property::Inactive(false));
            prop(ui, self.icon_frames[row], Property::Inactive(false));
            prop(ui, self.small_icons[row], Property::Hidden(false));
            prop(ui, self.text_areas[row], Property::Inactive(false));
            prop(ui, self.item_damages[row], Property::Hidden(false));
            prop(
                ui,
                self.item_names[row],
                Property::Other(0x1e, item.name_ids.cast_unsigned() as usize, 0),
            );
            let price: Vec<u16> = item.cost.to_string().encode_utf16().collect();
            prop(ui, self.item_prices[row], Property::SetText(Some(&price)));
            prop(
                ui,
                self.check_boxes[row],
                Property::Other(0x30, usize::from(item.selected), 0),
            );
            match &item.icon_mesh {
                None => prop(
                    ui,
                    self.small_icons[row],
                    Property::Mesh(BLACK_BOX_MESH, b""),
                ),
                Some(mesh) => {
                    let material = item.icon_material.clone().unwrap_or_default();
                    prop(ui, self.small_icons[row], Property::Mesh(mesh, &material));
                }
            }
            let percent = item.health_percent;
            prop(
                ui,
                self.item_damages[row],
                Property::Other(0x40, 100, percent.cast_unsigned() as usize),
            );
            let colour: u32 = if percent >= 0x46 {
                0xff30_c24b
            } else if percent >= 0x1e {
                0xff26_eaf5
            } else {
                0xff26_26ff
            };
            prop(
                ui,
                self.item_damages[row],
                Property::Other(0x3f, colour as usize, 0),
            );
            row += 1;
            if row >= ROWS {
                return;
            }
            index += 1;
        }
        for row in row..ROWS {
            prop(ui, self.item_names[row], Property::Other(0x1e, 0, 0));
            prop(ui, self.item_names[row], Property::Inactive(true));
            prop(ui, self.item_prices[row], Property::Other(0x1e, 0, 0));
            prop(ui, self.item_prices[row], Property::Inactive(true));
            prop(ui, self.check_boxes[row], Property::Inactive(true));
            prop(ui, self.check_box_frames[row], Property::Inactive(true));
            prop(ui, self.icon_frames[row], Property::Inactive(true));
            prop(ui, self.text_areas[row], Property::Inactive(true));
            prop(ui, self.item_damages[row], Property::Hidden(true));
            prop(ui, self.check_boxes[row], Property::Other(0x30, 0, 0));
            prop(ui, self.small_icons[row], Property::Hidden(true));
        }
    }

    /// `Update`'s rebuild: nothing while the revisions and the hull's
    /// health are the ones the list was built from.
    fn rebuild_if_changed(&mut self, ui: &mut Ui) {
        if self.equip_revision == self.input.equip_revision
            && self.collision_revision == self.input.collision_revision
            && self.input.health == self.health_scale
        {
            return;
        }
        self.equip_revision = self.input.equip_revision;
        self.collision_revision = self.input.collision_revision;
        self.health_scale = self.input.health;
        self.populate_list(ui);
        self.refresh_rows(ui);
        self.show_total_cost(ui);
        self.show_player_cash(ui);
    }

    /// `Draw`'s state: with nothing checked the OK button, its caption and
    /// the "not enough cash" line hidden; otherwise that line shows exactly
    /// when the total is over the credits and the button and caption when
    /// it is not. Every child at layer 0x64, the hovered row's frames at
    /// 0x65; the three frame columns joined.
    fn draw_state(&self, ui: &mut Ui, id: NodeId) {
        let total = self.selected_total();
        let over = total != 0 && total > self.input.credits;
        let hide_ok = total == 0 || over;
        prop(ui, self.not_enough_cash, Property::Hidden(!over));
        prop(ui, self.ok_button, Property::Hidden(hide_ok));
        prop(ui, self.repair_text, Property::Hidden(hide_ok));
        let lit: Vec<NodeId> = self
            .hovered
            .map(|row| {
                [
                    self.check_box_frames[row],
                    self.icon_frames[row],
                    self.text_areas[row],
                ]
                .into_iter()
                .flatten()
                .collect()
            })
            .unwrap_or_default();
        for child in ui.children(id) {
            let layer = if ui.is_win_control(child) && lit.contains(&child) {
                0x65
            } else {
                0x64
            };
            if let Some(n) = ui.node_mut(child) {
                n.draw_layer = layer;
            }
        }
        for column in [&self.icon_frames, &self.text_areas, &self.check_box_frames] {
            let ids: Vec<NodeId> = column.iter().flatten().copied().collect();
            if ids.len() == ROWS {
                join_column(ui, &ids);
            }
        }
    }

    /// The row whose frame, icon frame, text area or check box is `from`.
    fn row_of(&self, from: NodeId) -> Option<usize> {
        (0..ROWS).find(|&row| {
            [
                self.check_box_frames[row],
                self.icon_frames[row],
                self.text_areas[row],
                self.check_boxes[row],
            ]
            .contains(&Some(from))
        })
    }

    /// Property 0x30 from a check box: `value == 0` checks its item; an
    /// item past the list is ignored. Then the total.
    fn check_box_changed(&mut self, ui: &mut Ui, from: NodeId, value: i32) {
        for row in 0..ROWS {
            if self.check_boxes[row] != Some(from) {
                continue;
            }
            let index = (self.scroll_offset as u32).wrapping_add(row as u32) as usize;
            if let Some(item) = self.items.get_mut(index) {
                item.selected = value == 0;
            }
        }
        self.show_total_cost(ui);
    }

    /// `SetProperty`'s cases for the window's children.
    fn child_property(&mut self, ui: &mut Ui, msg: i32, from: NodeId, value: i32) {
        match msg {
            0x2c | 0x2d => {
                let Some(row) = self.row_of(from) else { return };
                if msg == 0x2c {
                    self.hovered = Some(row);
                } else if self.hovered == Some(row) {
                    self.hovered = None;
                }
                // The row's other controls hear the same message.
                for other in [
                    self.check_box_frames[row],
                    self.check_boxes[row],
                    self.icon_frames[row],
                    self.text_areas[row],
                ] {
                    if other != Some(from) {
                        prop(ui, other, Property::Other(msg, 0, 0));
                    }
                }
            }
            0x30 => self.check_box_changed(ui, from, value),
            0x26 => {
                // An icon frame or a text area toggles its row's check box:
                // its state read, written back (0x30 flips), and the window
                // told.
                for row in 0..ROWS {
                    if self.icon_frames[row] != Some(from) && self.text_areas[row] != Some(from) {
                        continue;
                    }
                    let Some(check) = self.check_boxes[row] else {
                        return;
                    };
                    let mut state = 0;
                    ui.property(check, Property::GetToggleState(&mut state));
                    ui.property(check, Property::Other(0x30, state as usize, 0));
                    self.check_box_changed(ui, check, i32::from(state == 0));
                    return;
                }
                if Some(from) == self.toggle_checks {
                    for item in &mut self.items {
                        item.selected = !item.selected;
                    }
                    self.refresh_rows(ui);
                    self.show_total_cost(ui);
                }
                // The OK button: `DoRepair` and the "repair_complete"
                // voice line. (The cancel button: `property`.)
                if Some(from) == self.ok_button {
                    self.do_repair(ui);
                    ui.request(crate::client::ClientRequest::NnVoice(
                        neuron_core::id::create_id(b"repair_complete"),
                    ));
                }
            }
            _ => {}
        }
    }
}

impl Widget for NnRepair {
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
    /// `NN_Repair::Create`: the background and its half extents, every
    /// control, the credits, then `Win3D::Create`. The list is filled by
    /// the first update.
    fn create(
        &mut self,
        ui: &mut Ui,
        id: NodeId,
        parent: Option<NodeId>,
        _payload: &mut Payload<'_>,
    ) -> bool {
        let _ = base::set_mesh(ui, id, &mut self.control, BACKGROUND_MESH, b"");
        let _ = self.control.half_extents_from_mesh();
        let mut made = Children::default();
        ui.lend(id, self, |ui| made = Children::create(ui, id));
        self.ok_button = made.ok_button;
        self.repair_text = made.repair_text;
        self.cancel_button = made.cancel_button;
        self.check_boxes = made.check_boxes;
        self.check_box_frames = made.check_box_frames;
        self.icon_frames = made.icon_frames;
        self.small_icons = made.small_icons;
        self.text_areas = made.text_areas;
        self.item_names = made.item_names;
        self.item_prices = made.item_prices;
        self.item_damages = made.item_damages;
        self.scroll = made.scroll;
        self.toggle_checks = made.toggle_checks;
        self.player_cash = made.player_cash;
        self.total_cost = made.total_cost;
        self.not_enough_cash = made.not_enough_cash;
        self.show_player_cash(ui);
        ui.services.push_cancel_handler(id, 0);
        ui.base_create(id, parent)
    }
    fn destroy(&mut self, ui: &mut Ui, id: NodeId) {
        base::destroy(ui, id, &mut self.control);
    }
    /// The destructors: `WinControl`'s, then `Event::Handler`'s
    /// (`HudDestroyEventHandler`: off the cancel stack).
    fn on_delete(&mut self, ui: &mut Ui, id: NodeId) {
        base::on_delete(ui, id, &mut self.control);
        ui.services.remove_cancel_handler(id, 0);
    }
    /// `NN_Repair::Update`: `Win3D::Update`, then the list rebuilt when the
    /// player's equipment, collision groups or hull moved; out of a base
    /// the window takes itself apart (`DeleteSelf`, no bar).
    fn update(&mut self, ui: &mut Ui, id: NodeId) {
        if !self.input.docked {
            ui.lend(id, self, |ui| delete_self(ui, id));
            return;
        }
        ui.base_update(id);
        self.rebuild_if_changed(ui);
    }
    /// `NN_Repair::Draw` (`nn_repair.cpp:730`): nothing while the HUD blocks
    /// the mouse (the pause menu, a location on its way); the buttons, the layers and the columns, then
    /// `WinControl::Draw` (:770): the background mesh `Create` set (:157),
    /// then the children.
    fn draw(&mut self, ui: &mut Ui, id: NodeId, host: &mut dyn DrawHost) {
        if crate::hud::contact_list::mouse_pick_blocked(ui) {
            return;
        }
        self.draw_state(ui, id);
        base::draw(ui, id, &self.control, host);
    }
    fn mouse_event(&mut self, ui: &mut Ui, id: NodeId, event: MouseButton) -> bool {
        base::mouse_event(ui, id, self, event)
    }
    fn broadcast(&mut self, ui: &mut Ui, id: NodeId, msg: u32, _a: u32, _b: u32) -> bool {
        base::broadcast(ui, id, self, msg)
    }
    /// `NN_Repair::SetProperty`: every message answers 0 and none reaches
    /// `NN_Repair::SetProperty`: every message answers 0 and none reaches
    /// `WinControl`'s. Property 0x4e (closed from outside) and the cancel
    /// button take the window apart: its flags' two low bits cleared, off
    /// its parent, then `DeleteSelf`; the cancel button closes the
    /// navigation bar's service tab first (`NavBarCloseService(false)`).
    fn property(&mut self, ui: &mut Ui, id: NodeId, property: Property<'_>) -> isize {
        match property {
            Property::Other(0x4e, _, _) => {
                ui.lend(id, self, |ui| take_apart(ui, id, false));
            }
            Property::FromChild {
                msg: 0x26, from, ..
            } if self.cancel_button.is_some() && Some(from) == self.cancel_button => {
                ui.lend(id, self, |ui| take_apart(ui, id, true));
            }
            Property::FromChild { msg, from, value } => self.child_property(ui, msg, from, value),
            Property::ScrollChanged(from, value) if Some(from) == self.scroll => {
                self.scroll_offset = value;
                self.refresh_rows(ui);
            }
            _ => {}
        }
        0
    }
}

/// `WINFACTORY<NN_Repair>`.
pub fn register(factory: &mut Factory) {
    factory.register(CLASS_NAME, || Box::new(NnRepair::default()));
}

/// Property 0x42: the window moved to `target` (`SetOffset`, then
/// `SetPosition` at its position) and UI sound slot 2 played.
pub fn place(ui: &mut Ui, id: NodeId, target: Vector) {
    ui.with_widget(id, (), |w, ui| {
        base::set_offset(ui, id, w, target);
        let position = ui.node(id).map_or(Vector::ZERO, |n| n.position);
        w.set_position(ui, id, position);
    });
    ui.services.play_or_rewind_ui_sound_slot(2);
}

/// The navigation bar's repair tab (`NavBar`, button type 0xc): the window
/// made with no parent and placed at (0, 0, -1.1).
pub fn open(ui: &mut Ui) -> Option<NodeId> {
    let id = ui.create_by_class(Some(CLASS), CLASS, None, &mut Payload::None)?;
    place(ui, id, Vector::new(0.0, 0.0, f32::from_bits(0xbf8c_cccd)));
    Some(id)
}

/// The owner's input for the window `id` (the player's state), applied at
/// its next update.
pub fn set_input(ui: &mut Ui, id: NodeId, input: RepairInput) {
    if let Some(w) = ui.widget_mut::<NnRepair>(id) {
        w.input = input;
    }
}

/// The client's state for the open repair window, each frame (the
/// reference's window reads its globals).
pub fn refresh_input(ui: &mut Ui, input: &RepairInput) {
    if let Some(id) = ui.find_by_name(CLASS) {
        set_input(ui, id, input.clone());
    }
}

/// `NN_Repair::OnEvent` (the `Event::Handler` face): `USER_CANCEL`'s close
/// (0x10, which the cancel stack sends) hides the window, takes it off its
/// parent, closes the navigation bar's service tab (`NavBarCloseService(false)`)
/// and deletes it with its children (`DeleteSelf`); any other event is not
/// taken.
pub fn on_event(ui: &mut Ui, id: NodeId, msg: u32) -> bool {
    if msg != 0x10 {
        return false;
    }
    take_apart(ui, id, true);
    true
}

/// The closes of `OnEvent`, the cancel button and property 0x4e: the
/// window's flags' two low bits cleared, the window off its parent
/// (`Win3DReparent(this, nullptr)`), the navigation bar's service tab
/// closed when `nav_bar` (`NavBarCloseService(false)`), then `DeleteSelf`.
fn take_apart(ui: &mut Ui, id: NodeId, nav_bar: bool) {
    if let Some(node) = ui.node_mut(id) {
        node.flags &= 0xfc;
    }
    ui.reparent(id, None);
    if nav_bar {
        crate::base::nav_services::close_open_service(ui, false);
    }
    delete_self(ui, id);
}

/// `DeleteSelf`: every child's tree deleted (the next sibling read first),
/// then `Destroy` (slot 10) and the window deleted.
fn delete_self(ui: &mut Ui, id: NodeId) {
    for child in ui.children(id) {
        ui.delete_tree(child);
    }
    ui.destroy(id);
    ui.delete(id);
}

#[cfg(test)]
mod tests;
